//! Whole-file survey: what each stretch of the file holds, and what is odd about the file.
//!
//! The file is cut where something certain ends (sections, media with a parsed length),
//! each piece is measured in blocks, and the cheapest labelling with a price on every
//! change of kind is taken. That price is what keeps the regions large.
use super::{FileModel, Insight, Region, RegionKind, Suggestion};
use crate::{
    core::{buffer::Snapshot, jobs::Token, stats},
    re::{
        image::{Arch, Image, Section},
        scan,
    },
};
use RegionKind as K;
use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic as M};
use rayon::prelude::*;
use std::{collections::HashMap, ops::Range, sync::Arc};

/// Smallest block. Larger files use larger blocks so that there are at most `MAX_BLOCKS`.
const UNIT: u64 = 512;
const MAX_BLOCKS: u64 = 1 << 17;
/// Most bytes read from one block, which bounds the work on huge files.
const SAMPLE: u64 = 4096;
/// Raw blobs are searched for code and pointers in this much of their start.
const RAW_WINDOW: u64 = 64 << 20;
/// Price of changing kind between neighbouring blocks, against at most `MAX_COST` per block.
const SWITCH: f32 = 4.0;
const MAX_COST: f32 = 4.0;

pub fn model(snap: &Snapshot, image: Option<&Arc<Image>>, token: &Token) -> FileModel {
    if snap.is_empty() {
        return FileModel::default();
    }
    let found = scan::scan(snap, token);
    let mut insights = vec![];
    let (mut isa, mut arch, mut pointers) = (Isa::Unknown, None, None);
    match image {
        Some(img) => {
            isa = Isa::of(img, snap);
            match managed(snap, img) {
                Some((note, native)) => {
                    insights.push(note);
                    // Bytecode has no instruction statistics worth using here.
                    isa = if native { isa } else { Isa::Bytecode };
                }
                None => {
                    if let Some((other, note)) = foreign_code(snap, img, token) {
                        // Files that hold both kinds on purpose keep what the header says.
                        isa = if no_code(img) || isa == Isa::Unknown { other } else { isa };
                        insights.extend(note);
                    }
                }
            }
            pointers = Pointers::of(img);
        }
        None => {
            let head = snap.slice(0..RAW_WINDOW);
            let (guess, base) = rayon::join(|| guess_isa(&head, token), || guess_base(&head, token));
            if let Some(g) = guess {
                isa = g.isa;
                arch = g.isa.arch().map(|a| (a, g.confidence));
                insights.push(g.insight());
            }
            // Without code, pointers from zero are just file offsets.
            if let Some(b) = base.filter(|b| b.base != 0 || arch.is_some()) {
                pointers = Some(Pointers { ranges: vec![b.base..b.base.saturating_add(snap.len())], wide: b.wide, big_endian: b.big_endian });
                insights.push(b.insight());
            }
        }
    }
    let regions = regions(snap, image.map(|i| &**i), &found, isa, pointers.as_ref(), token);
    if token.cancelled() {
        return FileModel::default();
    }
    match image {
        Some(img) => image_insights(snap, img, &regions, &found, &mut insights),
        None => blob_insights(snap, &regions, &mut insights),
    }
    FileModel { regions, arch, insights }
}

fn insight(id: &'static str, title: impl Into<String>, detail: impl Into<String>, range: Option<Range<u64>>, confidence: f32, action: Option<(&str, Suggestion)>) -> Insight {
    Insight { id, title: title.into(), detail: detail.into(), range, confidence, action: action.map(|(l, s)| (l.into(), s)) }
}

fn size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} bytes"),
        1024..0x10_0000 => format!("{} KB", n >> 10),
        _ => format!("{:.1} MB", n as f64 / 1048576.0),
    }
}

// ---------------------------------------------------------------- instruction sets

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Isa {
    X86,
    X64,
    Arm,
    Thumb,
    Arm64,
    RiscV,
    /// .NET intermediate language.
    Bytecode,
    Unknown,
}

impl Isa {
    fn label(self) -> &'static str {
        ["x86", "x64", "ARM", "Thumb", "ARM64", "RISC-V", "IL", ""][self as usize]
    }

    fn arch(self) -> Option<Arch> {
        Some(match self {
            Isa::X86 => Arch::X86,
            Isa::X64 => Arch::X64,
            Isa::Arm | Isa::Thumb => Arch::Arm,
            Isa::Arm64 => Arch::Arm64,
            Isa::RiscV | Isa::Bytecode | Isa::Unknown => return None,
        })
    }

    fn of(img: &Image, snap: &Snapshot) -> Isa {
        match img.arch {
            _ if img.big_endian => Isa::Unknown,
            Arch::X86 => Isa::X86,
            Arch::X64 => Isa::X64,
            Arch::Arm64 => Isa::Arm64,
            Arch::Arm => {
                // The header does not say which of the two encodings the code uses.
                let largest = img.sections.iter().filter(|s| s.exec).max_by_key(|s| s.size);
                let code = largest.map(|s| snap.slice(s.offset..s.offset.saturating_add(s.size.min(1 << 20)))).unwrap_or_default();
                let count = |isa| (0..code.len()).step_by(CHUNK).map(|a| Calls::count(isa, &code, a..(a + CHUNK).min(code.len()))).filter(|c| c.convincing()).map(|c| c.landed).sum::<u32>();
                match (count(Isa::Arm), count(Isa::Thumb)) {
                    (0, 0) => Isa::Unknown,
                    (a, t) if a > t => Isa::Arm,
                    _ => Isa::Thumb,
                }
            }
            Arch::Other => Isa::Unknown,
        }
    }
}

/// Little-endian reads that give 0 outside the data.
fn h16(b: &[u8], at: usize) -> u32 {
    b.get(at..).and_then(|s| s.first_chunk()).map_or(0, |s| u16::from_le_bytes(*s) as u32)
}

fn w32(b: &[u8], at: usize) -> u32 {
    b.get(at..).and_then(|s| s.first_chunk()).map_or(0, |s| u32::from_le_bytes(*s))
}

/// Direct calls whose target lies in the file, and how many of those land where a function
/// plausibly starts. Calls are relative, so this needs no load address, and data does not
/// survive it: a random displacement lands on a prologue about once in a hundred.
#[derive(Clone, Copy, Default, Debug)]
pub struct Calls {
    pub total: u32,
    pub landed: u32,
}

const CHUNK: usize = 64 << 10;

impl Calls {
    pub fn count(isa: Isa, b: &[u8], at: Range<usize>) -> Calls {
        let mut c = Calls::default();
        let mut call = |from: usize, rel: i64, ok: &dyn Fn(usize) -> bool| {
            let t = from as i64 + rel;
            // A call to the next instruction is a way to read the program counter.
            if t >= 0 && (t as usize) + 4 <= b.len() && rel.unsigned_abs() > 8 {
                c.total += 1;
                c.landed += ok(t as usize) as u32;
            }
        };
        let sext = |v: u32, bits: u32| ((v << (32 - bits)) as i32 >> (32 - bits)) as i64;
        let words = || (at.start.next_multiple_of(4)..at.end.saturating_sub(3)).step_by(4);
        let halves = || (at.start.next_multiple_of(2)..at.end.saturating_sub(3)).step_by(2);
        match isa {
            Isa::X86 | Isa::X64 => {
                for i in memchr::memchr_iter(0xE8, &b[at.clone()]).map(|i| i + at.start) {
                    if i + 5 <= b.len() {
                        call(i + 5, w32(b, i + 1) as i32 as i64, &|t| x86_start(b, t));
                    }
                }
            }
            Isa::Arm64 => words().for_each(|i| {
                let w = w32(b, i);
                if w >> 26 == 0x25 {
                    call(i, sext(w, 26) * 4, &|t| a64_start(b, t));
                }
            }),
            Isa::Arm => words().for_each(|i| {
                let w = w32(b, i);
                if w >> 24 == 0xEB {
                    call(i, 8 + sext(w, 24) * 4, &|t| {
                        let p = w32(b, t.wrapping_sub(4));
                        w32(b, t) >> 16 == 0xE92D || p == 0xE12F_FF1E || p >> 24 == 0xEA || (p >> 16 == 0xE8BD && p & 0x8000 != 0)
                    });
                }
            }),
            Isa::Thumb => halves().for_each(|i| {
                let (a, d) = (h16(b, i), h16(b, i + 2));
                if a >> 11 == 0x1E && d & 0xD000 == 0xD000 {
                    let s = a >> 10 & 1;
                    let bit = |n: u32| !(d >> n & 1 ^ s) & 1;
                    let v = s << 24 | bit(13) << 23 | bit(11) << 22 | (a & 0x3FF) << 12 | (d & 0x7FF) << 1;
                    call(i, 4 + sext(v, 25), &|t| {
                        let (n, p) = (h16(b, t), h16(b, t.wrapping_sub(2)));
                        n >> 8 == 0xB5 || n == 0xE92D || p == 0x4770 || p >> 8 == 0xBD
                    });
                }
            }),
            Isa::RiscV => halves().for_each(|i| {
                let w = w32(b, i);
                if w & 0xFFF == 0x0EF {
                    let v = (w >> 31) << 20 | (w >> 12 & 0xFF) << 12 | (w >> 20 & 1) << 11 | (w >> 21 & 0x3FF) << 1;
                    call(i, sext(v, 21), &|t| {
                        let n = h16(b, t);
                        n & 0xFF83 == 0x7101 || n & 0xFF83 == 0x1101 || h16(b, t.wrapping_sub(2)) == 0x8082
                    });
                }
            }),
            Isa::Bytecode | Isa::Unknown => {}
        }
        c
    }

    fn convincing(self) -> bool {
        self.landed >= 4 && self.landed * 3 >= self.total
    }
}

fn x86_start(b: &[u8], t: usize) -> bool {
    let before = |n: usize| t.checked_sub(n).map(|i| b[i]);
    let pad = matches!(before(1), Some(0xC3 | 0xCC | 0x90)) || before(3) == Some(0xC2) || before(5) == Some(0xE9);
    // Linkers align functions to 16. By chance that is one target in sixteen.
    pad || t % 16 == 0 || [&[0x55, 0x8B, 0xEC][..], &[0x8B, 0xFF, 0x55], &[0x55, 0x48, 0x89], &[0x48, 0x83, 0xEC], &[0x48, 0x89, 0x5C], &[0x40, 0x53], &[0xF3, 0x0F, 0x1E]].iter().any(|p| b[t..].starts_with(p))
}

fn a64_start(b: &[u8], t: usize) -> bool {
    let (n, p) = (w32(b, t), w32(b, t.wrapping_sub(4)));
    let frame = n & 0xFFC0_03E0 == 0xA980_03E0 || n & 0xFFE0_0FE0 == 0xF800_0FE0 || n & 0xFF80_03FF == 0xD100_03FF;
    let guard = matches!(n, 0xD503_233F | 0xD503_237F | 0xD503_245F);
    // Return, padding, trap or tail jump just before.
    frame || guard || matches!(p, 0xD65F_03C0 | 0xD65F_0BFF | 0xD65F_0FFF | 0xD503_201F) || p >> 26 == 5 || p >> 21 == 0x6A1 || p & 0xFFFF_FC1F == 0xD61F_0000
}

struct Guess {
    isa: Isa,
    confidence: f32,
    calls: Calls,
    vectors: Option<(u32, u32)>,
}

/// Which instruction set a blob without a header holds, from calls that land on functions.
fn guess_isa(b: &[u8], token: &Token) -> Option<Guess> {
    let chunks = b.len().div_ceil(CHUNK);
    let mut best: Vec<(Isa, Calls)> = [Isa::X64, Isa::Arm, Isa::Thumb, Isa::Arm64, Isa::RiscV]
        .into_par_iter()
        .map(|isa| {
            let sum = (0..chunks)
                .into_par_iter()
                .filter(|_| !token.cancelled())
                .map(|i| Calls::count(isa, b, i * CHUNK..((i + 1) * CHUNK).min(b.len())))
                .filter(|c| c.convincing())
                .reduce(Calls::default, |a, b| Calls { total: a.total + b.total, landed: a.landed + b.landed });
            (isa, sum)
        })
        .collect();
    best.sort_by_key(|(_, c)| std::cmp::Reverse(c.landed));
    let vectors = vector_table(b);
    let (mut isa, calls) = best[0];
    if calls.landed < 8 || calls.landed < best[1].1.landed * 3 {
        return vectors.map(|v| Guess { isa: Isa::Thumb, confidence: 0.85, calls: Calls::default(), vectors: Some(v) });
    }
    if isa == Isa::X64 {
        // Both share the call opcode; 64-bit code is dense with REX.W moves.
        let count = |p: [u8; 2]| memchr::memmem::find_iter(b, &p).count();
        let rex = count([0x48, 0x8B]) + count([0x48, 0x89]) + count([0x48, 0x8D]);
        // `mov ebp, esp` in either encoding, which opens most 32-bit functions.
        let frames = count([0x8B, 0xEC]) + count([0x89, 0xE5]);
        if rex < calls.landed as usize / 2 || rex < frames * 2 {
            isa = Isa::X86;
        }
    }
    let confidence = 0.8 + 0.17 * ramp(calls.landed as f32, 8.0, 60.0);
    Some(Guess { isa, confidence, calls, vectors: vectors.filter(|_| isa == Isa::Thumb) })
}

impl Guess {
    fn insight(&self) -> Insight {
        let label = self.isa.label();
        let detail = match self.vectors {
            Some((sp, reset)) => format!("Starts with a Cortex-M vector table: stack {sp:08X}, reset {reset:08X}"),
            None => format!("{} of {} relative calls land on a function start", self.calls.landed, self.calls.total),
        };
        let action = self.isa.arch().map(|a| ("Disassemble as this", Suggestion::SetArch(a)));
        insight("survey.arch", format!("{label} code without a header"), detail, None, self.confidence, action)
    }
}

/// A .NET assembly, and whether it carries native code as well.
fn managed(snap: &Snapshot, img: &Image) -> Option<(Insight, bool)> {
    let at = directory(snap, img, 14)?.start;
    let h = snap.slice(at..at + 72);
    if w32(&h, 0) != 72 {
        return None;
    }
    let (il_only, precompiled) = (w32(&h, 16) & 1 != 0, w32(&h, 64) != 0);
    let (title, detail) = match (il_only, precompiled) {
        (_, true) => (".NET assembly with precompiled code", "The CLR header lists a native image next to the bytecode"),
        (true, _) => (".NET assembly", "The CLR header marks it as bytecode only, so disassembling it as machine code is meaningless"),
        _ => (".NET assembly mixed with native code", "The CLR header does not claim bytecode only, as with C++/CLI"),
    };
    Some((insight("survey.managed", title, detail, Some(at..at + 72), 0.97, Some(("Go to CLR header", Suggestion::Goto(at)))), precompiled || !il_only))
}

/// Code of another instruction set than the header names, as in ARM64EC or coprocessor firmware.
fn foreign_code(snap: &Snapshot, img: &Image, token: &Token) -> Option<(Isa, Option<Insight>)> {
    let whole = Section { name: "the file".into(), size: snap.len(), ..Default::default() };
    // A firmware container may not mark any section as code.
    let s = if no_code(img) { &whole } else { img.sections.iter().filter(|s| s.exec && s.size > 0).max_by_key(|s| s.size)? };
    let range = s.offset..s.offset.saturating_add(s.size);
    let g = guess_isa(&snap.slice(s.offset..range.end.min(s.offset.saturating_add(RAW_WINDOW))), token)?;
    let note = g.isa.arch().filter(|&a| a != img.arch && g.calls.landed >= 60).map(|arch| {
        let detail = format!("{} of {} relative calls land on a function start when read as {}", g.calls.landed, g.calls.total, g.isa.label());
        let title = format!("Header says {}, but {} holds {} code", img.arch.label(), s.name, g.isa.label());
        insight("survey.foreign", title, detail, Some(range), 0.9, Some(("Disassemble as this", Suggestion::SetArch(arch))))
    });
    Some((g.isa, note))
}

/// Initial stack pointer and reset handler, if the blob starts with a Cortex-M vector table.
fn vector_table(b: &[u8]) -> Option<(u32, u32)> {
    let w: Vec<u32> = (0..16).map(|i| w32(b, i * 4)).collect();
    let handlers: Vec<u32> = w[1..].iter().copied().filter(|&v| v != 0).collect();
    let near = |v: u32| v & 1 == 1 && v >> 20 == w[1] >> 20;
    // Slots 7 to 10 and 13 are reserved, so real tables leave some of them empty.
    let reserved = w[7..11].iter().any(|&v| v == 0);
    (b.len() >= 256 && w[0] >> 21 == 0x2000_0000 >> 21 && w[0] % 4 == 0 && w[1] != 0 && handlers.len() >= 5 && handlers.iter().all(|&v| near(v)) && reserved).then_some((w[0], w[1]))
}

// ---------------------------------------------------------------- load address

struct Base {
    base: u64,
    wide: bool,
    big_endian: bool,
    votes: usize,
    runner_up: usize,
}

impl Base {
    fn insight(&self) -> Insight {
        let confidence = 0.8 + 0.15 * ramp(self.votes as f32, 16.0, 100.0);
        let detail = format!("{} {}-bit values hit the start of a string at this base, {} at the next best", self.votes, if self.wide { 64 } else { 32 }, self.runner_up);
        if self.base == 0 {
            return insight("survey.base", "Addresses in here equal file offsets", detail, None, confidence, None);
        }
        insight("survey.base", format!("Loads at {:08X}", self.base), detail, None, confidence, Some(("Copy address", Suggestion::Copy(format!("0x{:08X}", self.base)))))
    }
}

/// Load address of a raw image: the base at which the most pointers hit a string start.
fn guess_base(b: &[u8], token: &Token) -> Option<Base> {
    let b = &b[..b.len().min(16 << 20)];
    let mut starts: Vec<u32> = vec![];
    let mut i = 0;
    while i < b.len() {
        let n = b[i..].iter().take_while(|&&c| matches!(c, 0x20..0x7F | 9 | 10 | 13)).count();
        if n >= 5 && b.get(i + n) == Some(&0) && (i == 0 || b[i - 1] == 0) {
            starts.push(i as u32);
        }
        i += n + 1;
    }
    if starts.len() < 12 || token.cancelled() {
        return None;
    }
    thin(&mut starts, 20_000);
    let mut buckets: Vec<Vec<u32>> = vec![vec![]; 4096];
    // Real strings spread over their pages. A crowded offset would only multiply the votes.
    for &s in &starts {
        let b = &mut buckets[s as usize & 0xFFF];
        if b.len() < 32 {
            b.push(s);
        }
    }
    let attempt = |wide: bool, big_endian: bool| {
        let step = if wide { 8 } else { 4 };
        let mut words: Vec<u64> = b
            .par_chunks_exact(step)
            .map(|c| match (wide, big_endian) {
                (true, _) => u64::from_le_bytes(c.try_into().unwrap_or_default()),
                (_, false) => u32::from_le_bytes(c.try_into().unwrap_or_default()) as u64,
                _ => u32::from_be_bytes(c.try_into().unwrap_or_default()) as u64,
            })
            .filter(|&v| v >= 0x1000 && v < 1 << 48 && (!wide || v > u32::MAX as u64 / 4) && !v.to_le_bytes()[..4].iter().all(|c| (0x20..0x7F).contains(c)))
            .collect();
        if token.cancelled() {
            return None;
        }
        words.par_sort_unstable();
        words.dedup();
        thin(&mut words, 200_000);
        let mut bases: Vec<u64> = words.par_iter().flat_map_iter(|&p| buckets[p as usize & 0xFFF].iter().filter_map(move |&s| p.checked_sub(s as u64))).collect();
        if token.cancelled() {
            return None;
        }
        bases.par_sort_unstable();
        let (mut first, mut second) = ((0, 0), 0);
        for g in bases.chunk_by(|a, b| a == b) {
            if g.len() > first.1 {
                second = first.1;
                first = (g[0], g.len());
            } else {
                second = second.max(g.len());
            }
        }
        let clear = if first.1 >= 100 { second * 3 } else { second * 5 };
        (first.1 >= 16 && first.1 >= clear).then_some(Base { base: first.0, wide, big_endian, votes: first.1, runner_up: second })
    };
    // The low halves of 64-bit pointers vote for a truncated base, so prefer the full one.
    let wide = attempt(true, false);
    let narrow = [attempt(false, false), attempt(false, true)].into_iter().flatten().max_by_key(|b| (b.base != 0, b.votes));
    match (wide, narrow) {
        (Some(w), Some(n)) if n.base != 0 && n.votes > w.votes && (n.base != w.base & 0xFFFF_FFFF || n.votes > w.votes * 2) => Some(n),
        (w, n) => w.or(n),
    }
}

/// Keep at most `n` items, spread evenly.
fn thin<T: Copy>(v: &mut Vec<T>, n: usize) {
    if v.len() > n {
        let step = v.len() as f64 / n as f64;
        *v = (0..n).map(|i| v[(i as f64 * step) as usize]).collect();
    }
}

// ---------------------------------------------------------------- blocks

/// What counts as a pointer in this file.
struct Pointers {
    ranges: Vec<Range<u64>>,
    wide: bool,
    big_endian: bool,
}

impl Pointers {
    fn of(img: &Image) -> Option<Self> {
        let mut ranges: Vec<Range<u64>> = img.sections.iter().filter(|s| s.va >= 0x1000 && s.vsize > 0 && s.name != "headers").map(|s| s.va..s.va.saturating_add(s.vsize)).collect();
        ranges.sort_by_key(|r| r.start);
        ranges.dedup_by(|b, a| {
            let touch = b.start <= a.end.saturating_add(0x1000);
            if touch {
                a.end = a.end.max(b.end);
            }
            touch
        });
        let wide = img.format.ends_with("64") || img.format.ends_with('+');
        (!ranges.is_empty()).then_some(Self { ranges, wide, big_endian: img.big_endian })
    }

    fn hit(&self, v: u64) -> bool {
        let i = self.ranges.partition_point(|r| r.end <= v);
        self.ranges.get(i).is_some_and(|r| r.start <= v)
    }

    /// Share of the non-zero aligned words that point into the image.
    fn share(&self, b: &[u8], offset: u64) -> f32 {
        let step = if self.wide { 8 } else { 4 };
        let skip = (offset.next_multiple_of(step as u64) - offset) as usize;
        let (mut hits, mut used) = (0u32, 0u32);
        for c in b.get(skip..).unwrap_or_default().chunks_exact(step) {
            let mut w = [0u8; 8];
            w[..step].copy_from_slice(c);
            if self.big_endian {
                w[..step].reverse();
            }
            let v = u64::from_le_bytes(w);
            used += (v != 0) as u32;
            hits += (v != 0 && self.hit(v)) as u32;
        }
        if hits < 6 { 0.0 } else { hits as f32 / used as f32 }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Block {
    /// How far the byte histogram is from flat: 0 for random data, about 3 for code.
    pub excess: f32,
    /// Share of the most common byte.
    pub run: f32,
    pub text: f32,
    pub pointers: f32,
    pub code: f32,
    pub stride: u8,
    pub periodic: f32,
}

/// 0 for a flat histogram whatever the sample size, growing with structure.
pub(super) fn excess(h: &[u64; 256]) -> f32 {
    let n: u64 = h.iter().sum();
    let squares: f64 = h.iter().map(|&c| (c * c) as f64).sum();
    if n == 0 { 0.0 } else { ((256.0 * squares / n as f64 - n as f64 - 255.0) / n as f64) as f32 }
}

fn ramp(v: f32, lo: f32, hi: f32) -> f32 {
    ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
}

fn measure(b: &[u8], offset: u64, isa: Isa, pointers: Option<&Pointers>) -> Block {
    if b.is_empty() {
        return Block::default();
    }
    let h = stats::histogram(b);
    let mut m = Block { excess: excess(&h), run: h.iter().copied().max().unwrap_or(0) as f32 / b.len() as f32, ..Default::default() };
    // Nothing further to learn about padding or noise.
    if m.run > 0.985 || (m.excess < 0.12 && b.len() >= 256) {
        return m;
    }
    m.text = text_share(b);
    m.pointers = pointers.map_or(0.0, |p| p.share(b, offset));
    if m.text < 0.9 {
        m.code = code_score(isa, b, offset);
        (m.stride, m.periodic) = stride(b);
    }
    m
}

/// Share of the block that lies in strings, narrow or wide, not counting their padding.
fn text_share(b: &[u8]) -> f32 {
    let plain = |c: u8| matches!(c, 0x20..0x7F | 9 | 10 | 13);
    let (mut i, mut good, mut skipped) = (0, 0, 0);
    while i < b.len() {
        let mut j = i;
        while j < b.len() {
            let n = match b[j] {
                c if plain(c) => 1,
                0xC2..0xE0 => 2,
                0xE0..0xF0 => 3,
                0xF0..0xF5 => 4,
                _ => break,
            };
            if n > 1 && !b.get(j + 1..j + n).is_some_and(|t| t.iter().all(|c| c & 0xC0 == 0x80)) {
                break;
            }
            j += n;
        }
        let mut run = j - i;
        if run < 5 {
            let wide = b[i..].chunks_exact(2).take_while(|c| plain(c[0]) && c[1] == 0).count();
            run = if wide >= 4 { wide * 2 } else { 0 };
        }
        good += run;
        i += run.max(1);
        if run > 0 {
            let pad = b[i..].iter().take(8).take_while(|&&c| c == 0).count();
            skipped += pad;
            i += pad;
        }
    }
    good as f32 / (b.len() - skipped).max(1) as f32
}

/// The distance at which the block best repeats itself, and by how much it beats other distances.
fn stride(b: &[u8]) -> (u8, f32) {
    const MAX: usize = 64;
    if b.len() < 256 {
        return (0, 0.0);
    }
    let same = |s: usize| {
        let (a, z) = (&b[..b.len() - s], &b[s..]);
        let (mut eq, mut used) = (0u32, 0u32);
        for (&x, &y) in a.iter().zip(z) {
            eq += (x == y && x != 0) as u32;
            used += (x | y != 0) as u32;
        }
        eq as f32 / used.max(a.len() as u32 / 8) as f32
    };
    let m: Vec<f32> = (1..=MAX).map(same).collect();
    let mut sorted = m.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[MAX / 2];
    let top = sorted[MAX - 1];
    // Multiples of the period score alike, so take the shortest that is about as good.
    let s = m.iter().position(|&v| v >= floor + (top - floor) * 0.85).unwrap_or(0) + 1;
    (s as u8, if s < 6 { 0.0 } else { m[s - 1] - floor })
}

fn code_score(isa: Isa, b: &[u8], offset: u64) -> f32 {
    match isa {
        Isa::X86 | Isa::X64 => x86_score(isa, b),
        Isa::Arm64 => a64_score(b, offset),
        Isa::Arm => arm_score(b, offset),
        Isa::Thumb => thumb_score(b, offset),
        Isa::RiscV => riscv_score(b, offset),
        Isa::Bytecode | Isa::Unknown => 0.0,
    }
}

fn x86_score(isa: Isa, b: &[u8]) -> f32 {
    let mut dec = Decoder::new(if isa == Isa::X64 { 64 } else { 32 }, b, DecoderOptions::NONE);
    let mut i = Instruction::default();
    let (mut good, mut bad, mut all) = (0, 0, 0u32);
    while dec.can_decode() {
        dec.decode_out(&mut i);
        let n = i.len() as u32;
        all += n;
        if i.is_invalid() || i.is_privileged() || i.segment_prefix() == iced_x86::Register::ES {
            bad += n.max(1);
            continue;
        }
        match i.mnemonic() {
            M::Mov | M::Lea | M::Call | M::Jmp | M::Je | M::Jne | M::Test | M::Cmp | M::Push | M::Pop | M::Sub | M::Xor | M::And | M::Ret | M::Int3 | M::Nop | M::Movzx | M::Movsxd | M::Movsx => good += n,
            M::Add => {
                // `00 00` decodes as an add to memory.
                if b.get(i.ip() as usize) == Some(&0) { bad += n } else { good += n }
            }
            M::Movups | M::Movaps | M::Movdqu | M::Movdqa | M::Movsd | M::Movss | M::Ja | M::Jb | M::Jae | M::Jbe | M::Jg | M::Jl | M::Jge | M::Jle | M::Js | M::Jns | M::Shr | M::Shl | M::Or | M::Inc | M::Dec => good += n,
            M::Aaa | M::Aas | M::Aad | M::Aam | M::Daa | M::Das | M::Arpl | M::Bound | M::Les | M::Lds | M::Into | M::Salc | M::Loop | M::Loope | M::Loopne | M::Jecxz | M::Jrcxz | M::Enter | M::Retf | M::Iretd | M::Xlatb | M::Sahf | M::Lahf | M::Outsb | M::Outsd | M::Insb | M::Insd | M::Fbld | M::Fbstp => bad += n,
            _ => {}
        }
    }
    (good as f32 - 3.0 * bad as f32) / all.max(1) as f32
}

fn words(b: &[u8], offset: u64, step: usize) -> impl Iterator<Item = &[u8]> {
    let skip = (offset.next_multiple_of(step as u64) - offset) as usize;
    b.get(skip..).unwrap_or_default().chunks_exact(step)
}

fn a64_score(b: &[u8], offset: u64) -> f32 {
    let (mut good, mut all) = (0, 0u32);
    for c in words(b, offset, 4) {
        let w = w32(c, 0);
        all += 1;
        good += (matches!(w, 0xD65F_03C0 | 0xD503_201F | 0xD503_233F | 0xD503_23BF)
            || w >> 26 & 0x1F == 5 // b, bl
            || w >> 25 & 0x3F == 0x1A // cbz
            || w >> 25 & 0x3F == 0x1B // tbz
            || w & 0xFF00_0010 == 0x5400_0000 // b.cond
            || w & 0x1F00_0000 == 0x1000_0000 && w >> 31 == 1 // adrp
            || w & 0x1F80_0000 == 0x1100_0000 // add, sub immediate
            || w & 0x1F80_0000 == 0x1280_0000 && w >> 29 & 3 != 1 // movz, movn, movk
            || w & 0x3B00_0000 == 0x3900_0000 // load, store unsigned offset
            || w & 0x7E00_0000 == 0x2800_0000 && w >> 31 == 1 // ldp, stp
            || w & 0x7FE0_FFE0 == 0x2A00_03E0 // mov register
            || w & 0x1F20_0000 == 0x0B00_0000 // add, sub shifted register
            || w & 0x3B20_0000 == 0x3800_0000 // load, store unscaled
            || w & 0x1F80_0000 == 0x1300_0000 // bitfield
            || w & 0xFFFF_FC1F == 0xD63F_0000 // blr
            || w & 0x7FE0_0800 == 0x1A80_0000) as u32; // csel
    }
    good as f32 / all.max(1) as f32
}

fn arm_score(b: &[u8], offset: u64) -> f32 {
    let (mut good, mut all) = (0, 0u32);
    for c in words(b, offset, 4) {
        all += 1;
        good += (c[3] >> 4 == 0xE) as u32;
    }
    good as f32 / all.max(1) as f32
}

fn riscv_score(b: &[u8], offset: u64) -> f32 {
    let (mut good, mut all) = (0, 0u32);
    let mut wide = false;
    for c in words(b, offset, 2) {
        if std::mem::take(&mut wide) {
            continue;
        }
        let h = h16(c, 0);
        all += 1;
        wide = h & 3 == 3;
        // Full-width opcodes in common use; of the compressed ones, moves, loads, stores and branches.
        good += if wide { matches!(h & 0x7F, 0x13 | 0x33 | 0x03 | 0x23 | 0x63 | 0x6F | 0x67 | 0x17 | 0x37 | 0x1B | 0x3B) } else { matches!((h & 3, h >> 13), (0, 2 | 3 | 6 | 7) | (1, 0..=7) | (2, 0 | 2 | 3 | 4 | 6 | 7)) && h >> 2 != 0 } as u32;
    }
    good as f32 / all.max(1) as f32
}

fn thumb_score(b: &[u8], offset: u64) -> f32 {
    let (mut good, mut all) = (0, 0u32);
    let mut wide = false;
    for c in words(b, offset, 2) {
        if std::mem::take(&mut wide) {
            continue;
        }
        let h = h16(c, 0);
        all += 1;
        wide = h >> 11 >= 0x1D;
        good += (h == 0x4770 || matches!(h >> 8, 0xB5 | 0xBD | 0xBF | 0xD0 | 0xD1) || matches!(h >> 11, 0x04 | 0x05 | 0x09 | 0x0D | 0x0C | 0x0F | 0x1C | 0x1E) || matches!(h >> 8, 0x46 | 0x42 | 0xF8)) as u32;
    }
    good as f32 / all.max(1) as f32
}

// ---------------------------------------------------------------- embedded formats

/// Something whose first and last byte are known because its format was walked.
#[derive(Clone, Debug)]
struct Extent {
    range: Range<u64>,
    kind: K,
    label: &'static str,
}

fn be32(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn le32(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at + 4).map(|_| w32(b, at) as usize)
}

/// Length of the format that starts at `b[0]`, by following its own structure. `i` is left
/// where the walk stopped, which is what it cost.
fn walk(name: &str, b: &[u8], i: &mut usize) -> Option<(usize, K, &'static str)> {
    match name {
        "PNG image" => {
            *i = 8;
            loop {
                let n = be32(b, *i)?;
                let tag = b.get(*i + 4..*i + 8).filter(|t| t.iter().all(u8::is_ascii_alphabetic))?;
                *i = i.checked_add(n)?.checked_add(12)?;
                if tag == b"IEND" {
                    return (*i <= b.len()).then_some((*i, K::Media, "PNG"));
                }
            }
        }
        "JPEG image" => {
            *i = 2;
            loop {
                let (ff, m) = (*b.get(*i)?, *b.get(*i + 1)?);
                if ff != 0xFF {
                    return None;
                }
                *i += 2 + u16::from_be_bytes([*b.get(*i + 2)?, *b.get(*i + 3)?]) as usize;
                if m == 0xDA {
                    // Entropy-coded data: a marker other than a restart or a stuffed zero ends it.
                    loop {
                        let Some(n) = memchr::memchr(0xFF, b.get(*i..)?) else {
                            *i = b.len();
                            return None;
                        };
                        *i += n;
                        match *b.get(*i + 1)? {
                            0 | 0xD0..=0xD7 => *i += 2,
                            0xFF => *i += 1,
                            0xD9 => return Some((*i + 2, K::Media, "JPEG")),
                            _ => break,
                        }
                    }
                }
            }
        }
        "RIFF container" => {
            let n = le32(b, 4)?.checked_add(8)?;
            let label = match b.get(8..12)? {
                b"WAVE" => "WAV",
                b"AVI " => "AVI",
                _ => "WebP",
            };
            (n <= b.len()).then_some((n, K::Media, label))
        }
        "Ogg stream" => {
            while b.get(*i..*i + 4) == Some(b"OggS") {
                let n = *b.get(*i + 26)? as usize;
                let body: usize = b.get(*i + 27..*i + 27 + n)?.iter().map(|&l| l as usize).sum();
                *i += 27 + n + body;
            }
            (*i > 0 && *i <= b.len()).then_some((*i, K::Media, "Ogg"))
        }
        "GIF image" => {
            let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
            *i = 13 + table(*b.get(10)?);
            loop {
                *i += match *b.get(*i)? {
                    0x3B => return Some((*i + 1, K::Media, "GIF")),
                    0x21 => 2,
                    0x2C => 11 + table(*b.get(*i + 9)?),
                    _ => return None,
                };
                // Length-prefixed pieces up to an empty one.
                loop {
                    let n = *b.get(*i)? as usize;
                    *i += 1 + n;
                    if n == 0 {
                        break;
                    }
                }
            }
        }
        "ZIP entry" => {
            let (flags, method, packed) = (h16(b, 6), h16(b, 8), le32(b, 18)?);
            let n = 30 + h16(b, 26) as usize + h16(b, 28) as usize + packed;
            (flags & 8 == 0 && method != 0 && packed > 0 && n <= b.len()).then_some((n, K::Compressed, if flags & 1 != 0 { "encrypted ZIP" } else { "ZIP" }))
        }
        "Cabinet" => {
            let n = le32(b, 8)?;
            (n > 36 && n <= b.len()).then_some((n, K::Compressed, "Cabinet"))
        }
        "7-Zip archive" => {
            let at = |i: usize| Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?));
            let n = at(12)?.checked_add(at(20)?)?.checked_add(32)?;
            (n > 32 && n <= b.len() as u64).then_some((n as usize, K::Compressed, "7-Zip"))
        }
        "Zstandard frame" => {
            let d = *b.get(4)?;
            if d & 8 != 0 {
                return None;
            }
            let single = d >> 5 & 1;
            let content = [single, 2, 4, 8][(d >> 6) as usize];
            *i = 5 + (1 - single) as usize + [0, 1, 2, 4][(d & 3) as usize] + content as usize;
            loop {
                let h = b.get(*i..*i + 3)?;
                let h = h[0] as usize | (h[1] as usize) << 8 | (h[2] as usize) << 16;
                *i += 3 + match h >> 1 & 3 {
                    1 => 1,
                    0 | 2 if h >> 3 <= 128 << 10 => h >> 3,
                    _ => return None,
                };
                if h & 1 == 1 {
                    *i += if d & 4 != 0 { 4 } else { 0 };
                    return (*i <= b.len()).then_some((*i, K::Compressed, "Zstandard"));
                }
            }
        }
        _ => None,
    }
}

/// Embedded media and archives large enough to be regions of their own.
fn extents(snap: &Snapshot, found: &[scan::Finding], token: &Token) -> Vec<Extent> {
    let mut out: Vec<Extent> = vec![];
    // Bytes that may be walked for nothing. Real files hardly touch this; many signatures in
    // front of the same bytes would otherwise read them over and over.
    let mut budget = 256usize << 20;
    for f in found.iter().filter(|f| !f.crypto) {
        if token.cancelled() || budget == 0 {
            break;
        }
        if out.last().is_some_and(|e| e.range.end > f.offset) {
            continue;
        }
        // An edited document is in pieces, and joining them for every finding would be slow.
        let first = snap.chunks(f.offset..snap.len()).next().unwrap_or_default();
        let whole = first.len() >= 1 << 20 || first.len() as u64 == snap.len() - f.offset;
        let b = if whole { first.into() } else { snap.slice(f.offset..f.offset + (1 << 20)) };
        let mut reached = 0;
        let Some((n, kind, label)) = walk(f.name, &b, &mut reached) else {
            budget = budget.saturating_sub(reached.min(b.len()));
            continue;
        };
        // Following lengths through unrelated bytes can succeed by luck. Packed data is flat.
        let middle = &b[n / 4..n - n / 4];
        if n > 2048 && excess(&stats::histogram(&middle[..middle.len().min(1 << 16)])) > 1.5 {
            continue;
        }
        let range = f.offset..f.offset + n as u64;
        match out.last_mut() {
            // Archive members follow each other directly, give or take a data descriptor.
            Some(e) if e.label == label && kind == K::Compressed && range.start - e.range.end < 64 => e.range.end = range.end,
            _ => out.push(Extent { range, kind, label }),
        }
    }
    out.retain(|e| e.range.end - e.range.start >= UNIT);
    out
}

// ---------------------------------------------------------------- segmentation

/// Kinds told apart block by block. Dense data is named afterwards from the whole region.
const STATES: [K; 7] = [K::Data, K::Code, K::Text, K::Pointers, K::Records, K::Padding, K::Compressed];

fn costs(m: &Block, exec: Option<bool>) -> [f32; 7] {
    let c = |score: f32| -score.max((-MAX_COST).exp()).ln();
    // Without a section table, code has to argue for itself.
    let (code, penalty) = match exec {
        Some(true) => (ramp(m.code, -0.2, 0.4).max(0.3), 0.5),
        Some(false) => (0.0, 0.0),
        None => (ramp(m.code, 0.55, 0.75), 0.0),
    };
    [
        c(0.3) + penalty,
        c(code),
        c(ramp(m.text, 0.5, 0.85)) + penalty,
        c(ramp(m.pointers, 0.45, 0.75)),
        c(ramp(m.periodic, 0.12, 0.35)) + penalty,
        c(ramp(m.run, 0.9, 0.985)),
        c(1.0 - ramp(m.excess, 0.15, 0.6)) + penalty,
    ]
}

/// Cheapest sequence of kinds, where every change costs `SWITCH`.
fn label_blocks(blocks: &[Block], exec: Option<bool>) -> Vec<usize> {
    const N: usize = STATES.len();
    let mut total = [0f32; N];
    let mut from: Vec<[u8; N]> = Vec::with_capacity(blocks.len());
    for m in blocks {
        let (best, low) = total.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
        let cost = costs(m, exec);
        let mut back = [0u8; N];
        for k in 0..N {
            let stay = total[k] <= low + SWITCH;
            back[k] = if stay { k } else { best } as u8;
            // Relative to the cheapest, so the sums stay small on long files.
            total[k] = if stay { total[k] - low } else { SWITCH } + cost[k];
        }
        from.push(back);
    }
    let mut k = total.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |t| t.0);
    let mut out = vec![0; blocks.len()];
    for (i, back) in from.iter().enumerate().rev() {
        out[i] = k;
        k = back[k] as usize;
    }
    out
}

/// An ELF file that marks nothing as executable.
fn no_code(img: &Image) -> bool {
    img.format.starts_with("ELF") && !img.sections.iter().any(|s| s.exec && s.size > 0)
}

/// A stretch between two certain boundaries.
struct Span<'a> {
    range: Range<u64>,
    exec: Option<bool>,
    section: Option<&'a Section>,
    fixed: Option<(K, f32, String)>,
}

fn spans<'a>(len: u64, image: Option<&'a Image>, extents: &[Extent]) -> Vec<Span<'a>> {
    let mut cuts = vec![0, len];
    let sections: Vec<&Section> = image.map(|i| i.sections.iter().filter(|s| s.size > 0 && s.offset < len).collect()).unwrap_or_default();
    // Thousands of sections (object files) would only fragment the picture.
    let usable = sections.len() <= 2048 && !image.is_some_and(no_code);
    let sections = if sections.len() > 2048 { vec![] } else { sections };
    let end = |s: &Section| s.offset.saturating_add(s.size).min(len);
    for s in &sections {
        cuts.extend([s.offset, end(s), s.offset.saturating_add(s.vsize.max(1)).min(end(s))]);
    }
    if let Some(i) = image {
        cuts.extend(i.regions.iter().filter(|r| r.name == "Overlay" || r.name == "Certificate").flat_map(|r| [r.range.start, r.range.end]));
    }
    // A cut inside a parsed format would be an accident of overlapping views.
    cuts.retain(|&c| c <= len && !extents.iter().any(|e| e.range.start < c && c < e.range.end));
    cuts.extend(extents.iter().flat_map(|e| [e.range.start, e.range.end]));
    cuts.sort_unstable();
    cuts.dedup();
    let mut e = extents.iter().peekable();
    cuts.windows(2)
        .map(|w| {
            let range = w[0]..w[1];
            while e.peek().is_some_and(|x| x.range.end <= range.start) {
                e.next();
            }
            let fixed = e.peek().filter(|x| x.range.start <= range.start).map(|x| (x.kind, 0.97, x.label.to_string()));
            let inside = |s: &&&Section| s.offset <= range.start && range.start < end(s);
            // Views may overlap, as when a segment list stands in for sections.
            let section = sections.iter().filter(inside).min_by_key(|s| s.size).copied();
            Span { exec: image.filter(|_| usable).map(|_| section.is_some_and(|s| s.exec)), section, range, fixed }
        })
        .collect()
}

fn regions(snap: &Snapshot, image: Option<&Image>, found: &[scan::Finding], isa: Isa, pointers: Option<&Pointers>, token: &Token) -> Vec<Region> {
    let len = snap.len();
    let unit = (len / MAX_BLOCKS).next_power_of_two().max(UNIT);
    let extents = extents(snap, found, token);
    let parts: Vec<Vec<Region>> = spans(len, image, &extents)
        .into_par_iter()
        .map(|span| {
            if let Some((kind, confidence, label)) = span.fixed.clone() {
                return vec![Region { range: span.range.clone(), kind, confidence, label }];
            }
            if token.cancelled() {
                return vec![];
            }
            let Range { start, end } = span.range.clone();
            let blocks: Vec<Block> = (0..(end - start).div_ceil(unit) as usize)
                .into_par_iter()
                .with_min_len(16)
                .map(|i| {
                    if token.cancelled() {
                        return Block::default();
                    }
                    let a = start + i as u64 * unit;
                    measure(&snap.slice(a..(a + unit.min(SAMPLE)).min(end)), a, isa, pointers)
                })
                .collect();
            let kinds = label_blocks(&blocks, span.exec.map(|x| x && isa != Isa::Bytecode));
            let mut out: Vec<Region> = vec![];
            let mut at = 0;
            for g in kinds.chunk_by(|a, b| a == b) {
                if token.cancelled() {
                    return vec![];
                }
                let b = &blocks[at..at + g.len()];
                let range = start + at as u64 * unit..(start + (at + g.len()) as u64 * unit).min(end);
                at += g.len();
                describe(snap, range, STATES[g[0]], b, unit, isa, &span, found, &mut out);
            }
            trim(snap, &mut out, unit);
            out
        })
        .collect();
    let mut out: Vec<Region> = vec![];
    for r in parts.into_iter().flatten() {
        match out.last_mut() {
            Some(l) if l.kind == r.kind && l.label == r.label => {
                let (a, b) = ((l.range.end - l.range.start) as f32, (r.range.end - r.range.start) as f32);
                l.confidence = (l.confidence * a + r.confidence * b) / (a + b);
                l.range.end = r.range.end;
            }
            _ => out.push(r),
        }
    }
    out
}

/// Turn a run of equal blocks into one region, or several when the record size changes.
#[allow(clippy::too_many_arguments)]
fn describe(snap: &Snapshot, range: Range<u64>, kind: K, b: &[Block], unit: u64, isa: Isa, span: &Span, found: &[scan::Finding], out: &mut Vec<Region>) {
    let (exec, section, image) = (span.exec, span.section, span.exec.is_some());
    let mean = |f: fn(&Block) -> f32| b.iter().map(f).sum::<f32>() / b.len() as f32;
    let mut push = |range, kind, confidence: f32, label: String| out.push(Region { range, kind, confidence, label });
    match kind {
        K::Code if exec == Some(true) => push(range, kind, 0.95, isa.label().into()),
        K::Code => push(range, kind, 0.6 + 0.3 * ramp(mean(|m| m.code), 0.6, 0.85), isa.label().into()),
        K::Text => push(range, kind, 0.7 + 0.28 * ramp(mean(|m| m.text), 0.6, 0.95), String::new()),
        K::Pointers => push(range, kind, 0.7 + 0.28 * ramp(mean(|m| m.pointers), 0.5, 0.9), String::new()),
        K::Padding => {
            let v = snap.byte(range.start + (range.end - range.start) / 2).unwrap_or(0);
            push(range, kind, 0.98, format!("{v:02X}"));
        }
        K::Records => {
            let mut at = 0;
            for g in smooth(b).chunk_by(|a, b| a == b) {
                let r = range.start + at as u64 * unit..(range.start + (at + g.len()) as u64 * unit).min(range.end);
                at += g.len();
                let label = if g[0] > 0 { format!("stride {}", g[0]) } else { String::new() };
                push(r, if g[0] > 0 { K::Records } else { K::Data }, if g[0] > 0 { 0.7 } else { 0.6 }, label);
            }
        }
        // Hash sections are random by design, and a stub this short says nothing.
        K::Compressed if section.is_some_and(|s| s.name.contains("hash")) || range.end - range.start < 1024 => push(range, K::Data, 0.6, String::new()),
        K::Compressed => {
            let (mut kind, mut confidence, mut label) = name_dense(snap, &range, unit, found);
            if label == UNSURE && image && range.end - range.start < 16384 {
                // Key material and lookup tables in a program look the same as packed data.
                (kind, confidence, label) = (K::Data, 0.8, "high entropy");
            }
            push(range, kind, confidence, label.into());
        }
        _ => push(range, K::Data, 0.6, String::new()),
    }
}

/// Record size per block, taking the neighbourhood's majority. 0 where there is none.
fn smooth(b: &[Block]) -> Vec<u8> {
    let vote = |i: usize| {
        let near = &b[i.saturating_sub(4)..(i + 5).min(b.len())];
        let mut votes = HashMap::<u8, f32>::new();
        near.iter().filter(|m| m.periodic > 0.12).for_each(|m| *votes.entry(m.stride).or_default() += 1.0);
        let top = votes.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)));
        top.filter(|t| t.1 * 2.0 > near.len() as f32).map_or(0, |t| t.0)
    };
    let mut out: Vec<u8> = (0..b.len()).map(vote).collect();
    // A few blocks of another size are a coincidence, or not worth a region of their own.
    let runs: Vec<(usize, usize)> = out.chunk_by(|a, b| a == b).scan(0, |at, g| Some((std::mem::replace(at, *at + g.len()), g.len()))).collect();
    let long = |r: &&(usize, usize)| r.1 >= 6;
    for (i, &(at, n)) in runs.iter().enumerate().filter(|(_, r)| r.1 < 6) {
        let near = runs[..i].iter().rev().find(long).or_else(|| runs[i..].iter().find(long)).or_else(|| runs.iter().max_by_key(|r| r.1));
        let v = near.map_or(0, |r| out[r.0]);
        out[at..at + n].fill(v);
    }
    out
}

/// Put boundaries next to padding on the exact byte.
fn trim(snap: &Snapshot, r: &mut Vec<Region>, unit: u64) {
    for i in 1..r.len() {
        let at = r[i].range.start;
        let (lo, hi) = (at.saturating_sub(unit).max(r[i - 1].range.start), (at + unit).min(r[i].range.end));
        let b = snap.slice(lo..hi);
        let to = if r[i].kind == K::Padding {
            let v = snap.byte(r[i].range.end - 1).unwrap_or(0);
            b.iter().rposition(|&c| c != v).map_or(lo, |p| lo + p as u64 + 1)
        } else if r[i - 1].kind == K::Padding {
            let v = snap.byte(r[i - 1].range.start).unwrap_or(0);
            b.iter().position(|&c| c != v).map_or(hi, |p| lo + p as u64)
        } else {
            continue;
        };
        r[i - 1].range.end = to;
        r[i].range.start = to;
    }
    r.retain(|r| r.range.start < r.range.end);
}

const UNSURE: &str = "or encrypted";
const REPEATING: &str = "repeating blocks";
/// The P-256 generator in Montgomery form. OpenSSL and its descendants embed 150 KB of
/// multiples of it, which is as flat as ciphertext.
const P256: [u8; 16] = [0x3C, 0x14, 0xA9, 0x18, 0xD4, 0x30, 0xE7, 0x79, 0x01, 0xB6, 0xED, 0x5F, 0xFC, 0x95, 0xBA, 0x75];

/// Name a region of dense data: by header, by repeated cipher blocks, or by how flat it is.
fn name_dense(snap: &Snapshot, range: &Range<u64>, unit: u64, found: &[scan::Finding]) -> (K, f32, &'static str) {
    let len = range.end - range.start;
    let near = range.start.saturating_sub(unit)..range.start + unit;
    let i = found.partition_point(|f| f.offset < near.start);
    for f in found[i..].iter().take_while(|f| f.offset < near.end) {
        let hit = match f.name {
            "gzip stream" => (K::Compressed, 0.95, "gzip"),
            "bzip2 stream" => (K::Compressed, 0.95, "bzip2"),
            "xz stream" => (K::Compressed, 0.95, "xz"),
            "7-Zip archive" => (K::Compressed, 0.9, "7-Zip"),
            "RAR archive" => (K::Compressed, 0.9, "RAR"),
            "Zstandard frame" => (K::Compressed, 0.9, "Zstandard"),
            "LZ4 frame" => (K::Compressed, 0.9, "LZ4"),
            "Cabinet" => (K::Compressed, 0.9, "Cabinet"),
            "ZIP entry" => (K::Compressed, 0.9, "ZIP"),
            "JPEG image" => (K::Media, 0.9, "JPEG"),
            "PNG image" => (K::Media, 0.9, "PNG"),
            "Ogg stream" => (K::Media, 0.9, "Ogg"),
            _ => continue,
        };
        return hit;
    }
    let head = snap.slice(near.start..near.end + 16);
    if memchr::memmem::find(&head, &P256).is_some() {
        return (K::Data, 0.95, "P-256 curve table");
    }
    let zlib = |w: &[u8]| w[0] == 0x78 && matches!(w[1], 0x01 | 0x5E | 0x9C | 0xDA) && w[2] & 6 == 4;
    let lzma = |w: &[u8]| w[0] == 0x5D && w[1] == 0 && w[2] == 0 && w[3] & 0x0F == 0 && w[4] <= 0x10 && (w[5..13] == [0xFF; 8] || (w[9..13] == [0; 4] && w[5..9] != [0; 4]));
    if head.windows(13).any(lzma) {
        return (K::Compressed, 0.93, "LZMA");
    }
    if head.windows(3).any(zlib) {
        return (K::Compressed, 0.8, "zlib");
    }
    // The first and last block may hold something else.
    let core = if len > 4 * unit { range.start + unit..range.end - unit } else { range.clone() };
    let b = snap.slice(core.start..core.end.min(core.start + (4 << 20)));
    if repeats(&b) {
        return (K::Encrypted, 0.85, REPEATING);
    }
    let n = b.len() as f32;
    let e = excess(&stats::histogram(&b));
    // Deviations from flat. Deflate and bzip2 leave a slight bias that grows with the
    // sample; LZMA and ciphers leave none, so those two cannot be told apart.
    let z = e * n / 510f32.sqrt();
    match () {
        _ if n >= 65536.0 && z > 6.0 && e < 0.04 => (K::Compressed, 0.85, ""),
        _ if n >= 8192.0 && z > 8.0 && e < 0.04 => (K::Compressed, 0.7, ""),
        _ if n >= 131072.0 && z < 4.0 => (K::Encrypted, 0.55, "or LZMA"),
        _ => (K::Compressed, 0.5, UNSURE),
    }
}

/// Equal 16-byte blocks at different places: a cipher without chaining, or a repeating key.
fn repeats(b: &[u8]) -> bool {
    let block = |i: usize| b.get(i * 16..i * 16 + 16);
    // Blocks that are themselves patterned are leftovers of the plain data around.
    let noisy = |i: usize| block(i).is_some_and(|b| (0..16).filter(|&k| b[..k].contains(&b[k])).count() <= 3);
    let mut order: Vec<u32> = (0..b.len() as u32 / 16).collect();
    order.sort_unstable_by_key(|&i| (block(i as usize), i));
    let (mut lone, mut copied) = (0, 0);
    for w in order.windows(2) {
        let (i, j) = (w[0] as usize, w[1] as usize);
        if block(i) != block(j) || !noisy(i) {
            continue;
        }
        // A longer copy repeats its neighbour too. That is a duplicated table, not a cipher.
        let next = block(i + 1) == block(j + 1) && block(i) != block(i + 1);
        let last = i > 0 && block(i - 1) == block(j - 1) && block(i) != block(i - 1);
        if next || last { copied += 1 } else { lone += 1 }
    }
    lone >= 4 && lone * 200 > order.len() && lone > copied
}

// ---------------------------------------------------------------- file-level insights

fn blob_insights(snap: &Snapshot, regions: &[Region], out: &mut Vec<Insight>) {
    let len = snap.len();
    // Only the exceptional case is news: nothing in the file has any structure at all.
    if let Some(r) = regions.iter().find(|r| (r.range.end - r.range.start) as f64 > len as f64 * 0.97)
        && r.kind == K::Encrypted
        && len >= 65536
    {
        let (title, detail) = match (r.label == REPEATING, len % 16 == 0) {
            (true, _) => ("Encrypted without chaining", "Equal 16-byte blocks repeat in otherwise random data, as ECB mode leaves them"),
            (_, true) => ("Encrypted, or LZMA without its header", "Bytes are uniformly distributed, there is no header, and the size is a multiple of 16"),
            _ => ("Encrypted, or LZMA without its header", "Bytes are uniformly distributed and there is no header"),
        };
        out.push(insight("survey.uniform", title, detail, None, 0.8, None));
    }
}

fn image_insights(snap: &Snapshot, img: &Image, regions: &[Region], found: &[scan::Finding], out: &mut Vec<Insight>) {
    let pe = img.format.starts_with("PE");
    let go = |at: u64| Some(("Go there", Suggestion::Goto(at)));
    let sections: Vec<&Section> = img.sections.iter().filter(|s| s.name != "headers").collect();
    let packer = packer(snap, &sections);
    if let Some((name, detail, at)) = &packer {
        out.push(insight("survey.packer", format!("Packed with {name}"), detail.clone(), None, 0.95, go(*at)));
    }

    for s in &sections {
        let r = s.offset..s.offset.saturating_add(s.size);
        let dense: u64 = regions
            .iter()
            .filter(|x| matches!(x.kind, K::Compressed | K::Encrypted))
            .map(|x| x.range.end.min(r.end).saturating_sub(x.range.start.max(r.start)))
            .sum();
        if s.exec && s.size >= 4096 && dense.saturating_mul(10) > s.size.min(s.vsize).saturating_mul(7) && packer.is_none() {
            out.push(insight("survey.packed", format!("Packed code in {}", s.name), format!("{}% of this executable section is random-looking data, not instructions", (dense.saturating_mul(100) / s.size).min(100)), Some(r), 0.92, go(s.offset)));
        } else if s.write && s.exec && packer.is_none() && s.name != "INIT" {
            // Old driver kits linked the discardable INIT section this way.
            let what = if s.size == 0 { "empty in the file, so its code is written at run time" } else { "its code can be changed while it runs" };
            out.push(insight("survey.wx", format!("{} is writable and executable", s.name), format!("{} at {:X}, {what}", size(s.vsize), s.va), (s.size > 0).then_some(r), 0.9, (s.size > 0).then_some(("Go there", Suggestion::Goto(s.offset)))));
        }
    }

    // Fixed-position images only: Mach-O entry points are not reliably resolved.
    if let Some(e) = img.entry.filter(|_| packer.is_none() && !img.format.starts_with("Mach")) {
        entry_insight(img, &sections, e, out);
    }
    overlay_insight(snap, img, &sections, out);
    if pe {
        timestamp_insight(snap, img, out);
    }
    let inner: Vec<&scan::Finding> = found.iter().filter(|f| f.offset >= 0x200 && f.name == "PE executable").collect();
    if let Some(f) = inner.first() {
        let place = sections.iter().find(|s| f.offset >= s.offset && f.offset - s.offset < s.size).map_or("the overlay".to_string(), |s| s.name.clone());
        let title = if inner.len() == 1 { format!("Executable embedded in {place}") } else { format!("{} executables embedded, first in {place}", inner.len()) };
        out.push(insight("survey.embedded", title, format!("A complete PE header starts at {:X}", f.offset), None, 0.93, go(f.offset)));
    }
}

/// Section names that only a packer or protector writes.
const PACKERS: &[(&str, &str)] = &[
    (".aspack", "ASPack"),
    (".adata", "ASPack"),
    (".MPRESS1", "MPRESS"),
    (".MPRESS2", "MPRESS"),
    (".petite", "Petite"),
    (".nsp0", "NsPack"),
    (".nsp1", "NsPack"),
    (".vmp0", "VMProtect"),
    (".vmp1", "VMProtect"),
    (".themida", "Themida"),
    (".winlice", "WinLicense"),
    (".enigma1", "Enigma Protector"),
    (".enigma2", "Enigma Protector"),
    ("PEC2", "PECompact"),
    ("pec1", "PECompact"),
    (".MaskPE", "MaskPE"),
    (".perplex", "Perplex"),
    (".Upack", "Upack"),
    (".yP", "Y0da Protector"),
];

fn packer(snap: &Snapshot, sections: &[&Section]) -> Option<(&'static str, String, u64)> {
    let head = snap.slice(0..4096);
    let marker = memchr::memmem::find(&head, b"UPX!");
    if let Some(s) = sections.iter().find(|s| s.name.starts_with("UPX")) {
        let detail = match marker {
            Some(_) => format!("Section {} and the UPX! marker are present, so upx -d should restore it", s.name),
            None => format!("Section {} is present but the UPX! marker is gone, so upx -d will refuse it", s.name),
        };
        return Some(("UPX", detail, marker.map_or(s.offset, |m| m as u64)));
    }
    if let Some(m) = marker.filter(|_| head.starts_with(b"\x7FELF")) {
        return Some(("UPX", "The UPX! marker follows the program headers, so upx -d should restore it".into(), m as u64));
    }
    sections.iter().find_map(|s| {
        let p = PACKERS.iter().find(|p| p.0 == s.name)?;
        Some((p.1, format!("Section {} is only written by this tool", s.name), s.offset))
    })
}

fn entry_insight(img: &Image, sections: &[&Section], entry: u64, out: &mut Vec<Insight>) {
    let holds = |s: &&&Section| (s.va..s.va.saturating_add(s.vsize.max(s.size))).contains(&entry);
    let main = sections.iter().filter(|s| s.exec).max_by_key(|s| s.vsize.max(s.size));
    let Some(s) = sections.iter().find(holds) else {
        if img.va_to_offset(entry).is_none() && !sections.is_empty() {
            out.push(insight("survey.entry", "Entry point outside every section", format!("Execution starts at {entry:X}, which no section covers"), None, 0.9, None));
        }
        return;
    };
    let at = img.va_to_offset(entry).map(|o| ("Go to entry", Suggestion::Goto(o)));
    let known = |n: &str| ["INIT", "PAGE", ".text", ".init", "LOAD"].iter().any(|p| n.starts_with(p));
    let detail = |m: &Section| format!("Execution starts at {entry:X}; most code is in {}", m.name);
    match main {
        _ if !s.exec => out.push(insight("survey.entry", format!("Entry point in {}, which is not executable", s.name), format!("Execution starts at {entry:X}"), None, 0.9, at)),
        Some(m) if m.va != s.va && !known(&s.name) => out.push(insight("survey.entry", format!("Entry point in {}, not {}", s.name, m.name), detail(m), None, 0.85, at)),
        _ => {}
    }
}

fn overlay_insight(snap: &Snapshot, img: &Image, sections: &[&Section], out: &mut Vec<Insight>) {
    let len = snap.len();
    let r = if img.format.starts_with("ELF") {
        let end = sections.iter().filter(|s| s.size > 0).map(|s| s.offset.saturating_add(s.size)).chain(img.regions.iter().map(|r| r.range.end)).max().unwrap_or(len);
        end..len
    } else {
        // The first overlay precedes the signature; anything after it is also outside the image.
        match img.regions.iter().filter(|r| r.name == "Overlay").max_by_key(|r| r.range.end - r.range.start) {
            Some(r) => r.range.clone(),
            None => return,
        }
    };
    if r.start >= r.end || r.end - r.start < 4096 {
        return;
    }
    let head = snap.slice(r.start..r.start + 4096);
    let tail = snap.slice(r.end.saturating_sub(4096).max(r.start)..r.end);
    let sample = stats::histogram(&head);
    if sample.iter().any(|&c| c as usize == head.len()) || coff_symbols(snap) == Some(r.start) {
        return;
    }
    let has = |b: &[u8], p: &[u8]| memchr::memmem::find(b, p).is_some();
    // Written into the host program, preceded by the offset of the bundle's header.
    const BUNDLE: [u8; 16] = [0x8B, 0x12, 0x02, 0xB9, 0x6A, 0x61, 0x20, 0x38, 0x72, 0x7B, 0x93, 0x02, 0x14, 0xD7, 0xA0, 0x32];
    let host = snap.slice(0..r.start.min(RAW_WINDOW));
    let header = memchr::memmem::find(&host, &BUNDLE).and_then(|i| host[..i].last_chunk::<8>()).map_or(0, |b| u64::from_le_bytes(*b));
    let bundle = r.contains(&header);
    let what = match () {
        _ if bundle => "a .NET single-file bundle",
        _ if sections.iter().any(|s| s.name == ".wixburn") => "a WiX installer payload",
        _ if has(&tail, b"MEI\x0C\x0B\x0A\x0B\x0E") => "a PyInstaller archive",
        _ if head.get(4..20).is_some_and(|m| has(m, b"NullsoftInst")) => "an NSIS installer",
        _ if head.starts_with(b"zlb\x1A") || head.starts_with(b"idska32\x1A") => "Inno Setup data",
        _ if head.starts_with(b"7z\xBC\xAF\x27\x1C") => "a 7-Zip archive",
        _ if head.starts_with(b"Rar!") => "a RAR archive",
        _ if head.starts_with(b"MSCF") => "a cabinet",
        _ if head.starts_with(b"PK\x03\x04") || has(&tail, b"PK\x05\x06") => "a ZIP archive",
        _ if head.starts_with(b"hsqs") => "a SquashFS image",
        _ if head.starts_with(b"MZ") => "another executable",
        _ if excess(&sample) < 0.3 && head.len() >= 1024 => "compressed or encrypted data",
        _ => "unidentified data",
    };
    out.push(insight("survey.overlay", format!("{} appended after the last section", size(r.end - r.start)), format!("Holds {what}, from {:X}; the loader ignores it", r.start), Some(r.clone()), 0.93, Some(("Go there", Suggestion::Goto(r.start)))));
}

/// File offset of the COFF symbol table that MinGW leaves behind.
fn coff_symbols(snap: &Snapshot) -> Option<u64> {
    let nt = w32(&snap.slice(0x3C..0x40), 0) as u64;
    Some(w32(&snap.slice(nt + 12..nt + 16), 0) as u64).filter(|&p| p != 0)
}

/// File range of one of the tables that the optional header points at.
fn directory(snap: &Snapshot, img: &Image, index: usize) -> Option<Range<u64>> {
    if !img.format.starts_with("PE") {
        return None;
    }
    let nt = w32(&snap.slice(0x3C..0x40), 0) as u64;
    let optional = snap.slice(nt + 24..nt + 24 + 240);
    let first = if h16(&optional, 0) == 0x20B { 112 } else { 96 };
    let (rva, bytes) = (w32(&optional, first + index * 8) as u64, w32(&optional, first + index * 8 + 4) as u64);
    let present = index < w32(&optional, first - 4) as usize && rva != 0 && bytes != 0;
    let at = img.va_to_offset(img.base.wrapping_add(rva)).filter(|_| present)?;
    Some(at..at.saturating_add(bytes))
}

fn timestamp_insight(snap: &Snapshot, img: &Image, out: &mut Vec<Insight>) {
    let nt = w32(&snap.slice(0x3C..0x40), 0) as u64;
    let stamp = w32(&snap.slice(nt + 8..nt + 12), 0);
    let range = Some(nt + 8..nt + 12);
    let table = directory(snap, img, 6).map(|r| snap.slice(r.start..r.end.min(r.start + 28 * 32))).unwrap_or_default();
    // Debug entry 16 marks a reproducible build, where the field holds a hash of the content.
    let hash = table.chunks_exact(28).any(|e| w32(e, 12) == 16);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(u64::MAX, |d| d.as_secs());
    let plausible = (0x2F00_0000..now + 86400).contains(&(stamp as u64));
    let date = crate::core::inspect::unix_time(stamp as i64).unwrap_or_default();
    let (title, detail, confidence) = match () {
        _ if hash && plausible => ("Build date is a hash, not a date", format!("Reproducible build: {date} is derived from the file's content"), 0.95),
        _ if hash || stamp == 0 || stamp == u32::MAX || plausible => return,
        _ if stamp == 0x2A42_5E19 => ("Linked by Delphi", "The build date is the constant 1992-06-19 that its linker writes".into(), 0.95),
        _ if (stamp as u64) > now => ("Build date is in the future", format!("{date} with no sign of a reproducible build, so it was forged or overwritten"), 0.85),
        _ => ("Build date predates the PE format", format!("{date} with no sign of a reproducible build, so it was forged or overwritten"), 0.85),
    };
    out.push(insight("survey.timestamp", title, detail, range, confidence, None));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::image::{self, tests::own_binary};

    fn noise(n: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect()
    }

    fn raw(v: Vec<u8>) -> FileModel {
        let len = v.len() as u64;
        covered(model(&Snapshot::from_vec(v), None, &Token::default()), len)
    }

    fn covered(m: FileModel, len: u64) -> FileModel {
        let mut at = 0;
        for r in &m.regions {
            assert!(r.range.start == at && r.range.end > at, "{:?}", m.regions);
            at = r.range.end;
        }
        assert_eq!(at, len);
        m
    }

    fn with_image(v: Vec<u8>, edit: impl Fn(&mut Image)) -> FileModel {
        let mut img = image::parse(&v).expect("recognised");
        edit(&mut img);
        let len = v.len() as u64;
        covered(model(&Snapshot::from_vec(v), Some(&Arc::new(img)), &Token::default()), len)
    }

    fn has<'a>(m: &'a FileModel, id: &str) -> Option<&'a Insight> {
        m.insights.iter().find(|i| i.id == id)
    }

    /// Functions of `body` words, each calling one of the others through `call`.
    fn functions(count: usize, words: usize, head: u32, tail: u32, fill: u32, call: impl Fn(i64) -> u32) -> Vec<u8> {
        let mut out = vec![];
        for f in 0..count {
            for w in 0..words {
                let other = f * 7 % count;
                let rel = (other * words) as i64 - (f * words + w) as i64;
                let v = match w {
                    0 => head,
                    3 => call(rel * 4),
                    w if w == words - 1 => tail,
                    w => fill + ((w as u32) << 5),
                };
                out.extend(v.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn tiny_inputs() {
        assert!(model(&Snapshot::from_vec(vec![]), None, &Token::default()).regions.is_empty());
        for n in [1, 2, 3, 5, 15, 63, 257, 511, 513, 1025] {
            raw(vec![0xE8; n]);
            raw(noise(n, n as u64));
            raw(b"PK\x03\x04\x89PNG\r\n\x1A\n\x28\xB5\x2F\xFD\xFF\xD8\xFF____JFIFGIF89a".iter().copied().cycle().take(n).collect());
        }
    }

    #[test]
    fn regions_have_exact_padding_edges() {
        let mut v = b"The quick brown fox jumps over the lazy dog.\n".repeat(300);
        let text = v.len() as u64;
        v.resize(v.len() + 9000, 0);
        let pad = v.len() as u64;
        v.extend((1..3000u32).flat_map(|i| [i.wrapping_mul(2_654_435_761), 7, i, 0xAA55].map(u32::to_le_bytes).concat()));
        let m = raw(v);
        let got: Vec<_> = m.regions.iter().map(|r| (r.range.start, r.kind)).collect();
        assert_eq!(got, [(0, K::Text), (text, K::Padding), (pad, K::Records)]);
        assert_eq!(m.regions[2].label, "stride 16");
        assert!(m.insights.is_empty() && m.arch.is_none());
    }

    #[test]
    fn random_data_is_one_region_without_claims() {
        for (i, n) in [700, 5000, 70_000, 400_000].into_iter().enumerate() {
            let m = raw(noise(n, 77 + i as u64));
            assert_eq!(m.regions.len(), 1, "{:?}", m.regions);
            assert!(m.arch.is_none() && m.insights.iter().all(|i| i.id == "survey.uniform"));
        }
        // Too small to say anything about; large enough to call it uniform.
        assert!(raw(noise(5000, 3)).insights.is_empty());
        assert_eq!(raw(noise(400_000, 3)).regions[0].kind, K::Encrypted);
    }

    #[test]
    fn cipher_without_chaining() {
        let blocks: Vec<Vec<u8>> = (0..40).map(|i| noise(16, 1000 + i * 77)).collect();
        let order = noise(8192, 5);
        let v: Vec<u8> = order.iter().enumerate().flat_map(|(i, &k)| if k % 3 == 0 { blocks[k as usize % 40].clone() } else { noise(16, i as u64 * 99 + 12345) }).collect();
        assert!(repeats(&v));
        // The same table twice is a copy, not a cipher.
        let table = noise(65536, 9);
        assert!(!repeats(&[table.clone(), table].concat()));
        assert!(!repeats(&noise(1 << 20, 4)));
    }

    #[test]
    fn walks_embedded_formats() {
        let chunk = |tag: &[u8], body: &[u8]| [&(body.len() as u32).to_be_bytes()[..], tag, body, &[1, 2, 3, 4]].concat();
        let png = [&b"\x89PNG\r\n\x1A\n"[..], &chunk(b"IHDR", &[0; 13]), &chunk(b"IDAT", &noise(20_000, 8)), &chunk(b"IEND", &[])].concat();
        let mut v = vec![0; 4096];
        v.extend(&png);
        v.resize(v.len() + 5000, 0);
        let m = raw(v);
        let r = m.regions.iter().find(|r| r.kind == K::Media).expect("found");
        assert_eq!((r.range.clone(), &*r.label), (4096..4096 + png.len() as u64, "PNG"));
        // Truncated or lying lengths are not believed.
        assert!(walk("PNG image", &png[..5000], &mut 0).is_none());
        assert!(walk("Zstandard frame", &[0x28, 0xB5, 0x2F, 0xFD, 0x20, 0, 0xFF, 0xFF, 0xFF], &mut 0).is_none());
        assert_eq!(walk("Zstandard frame", &[0x28, 0xB5, 0x2F, 0xFD, 0x20, 1, 9, 0, 0, 5], &mut 0).map(|w| w.0), Some(10));
    }

    #[test]
    fn architectures_from_calls() {
        let a64 = functions(200, 24, 0xA9BF_7BFD, 0xD65F_03C0, 0x9100_0000, |d| 0x9400_0000 | (d / 4) as u32 & 0x3FF_FFFF);
        let arm = functions(200, 24, 0xE92D_4010, 0xE8BD_8010, 0xE280_0000, |d| 0xEB00_0000 | ((d - 8) / 4) as u32 & 0xFF_FFFF);
        let thumb = functions(200, 20, 0x4604_B510, 0xBD10_2000, 0x6820_2001, |d| {
            let d = (d - 4) as u32;
            let s = d >> 31;
            let j = |n: u32| (d >> n & 1 ^ 1 ^ s) & 1;
            (0xF000 | s << 10 | d >> 12 & 0x3FF) | (0xD000 | j(23) << 13 | j(22) << 11 | d >> 1 & 0x7FF) << 16
        });
        let riscv = functions(200, 24, 0xE406_1141, 0x8082_0141, 0x0005_0513, |d| {
            let d = d as u32;
            (d >> 20 & 1) << 31 | (d >> 1 & 0x3FF) << 21 | (d >> 11 & 1) << 20 | (d >> 12 & 0xFF) << 12 | 0xEF
        });
        for (code, isa) in [(a64, Isa::Arm64), (arm, Isa::Arm), (thumb, Isa::Thumb), (riscv, Isa::RiscV)] {
            let g = guess_isa(&code, &Token::default()).map(|g| g.isa);
            assert_eq!(g, Some(isa));
            let m = raw(code);
            assert_eq!(m.arch.map(|a| a.0), isa.arch());
            assert_eq!(m.regions.iter().map(|r| r.kind).collect::<Vec<_>>(), [K::Code], "{isa:?}");
        }
    }

    #[test]
    fn real_code_without_its_header() {
        let v = own_binary();
        let img = image::parse(&v).expect("recognised");
        let s = img.sections.iter().filter(|s| s.exec).max_by_key(|s| s.size).expect("code");
        let m = raw(v[s.offset as usize..(s.offset + s.size) as usize].to_vec());
        assert_eq!(m.arch.map(|a| a.0), Some(img.arch));
        let code: u64 = m.regions.iter().filter(|r| r.kind == K::Code).map(|r| r.range.end - r.range.start).sum();
        assert!(code * 10 > s.size * 8, "{code} of {}", s.size);
    }

    #[test]
    fn load_address_from_strings() {
        let build = |base: u32, big: bool| {
            let mut v = vec![0u8; 4];
            let mut at = vec![];
            for i in 0..80 {
                at.push(v.len() as u32);
                v.extend(format!("message number {i} {}", "x".repeat(i * 7 % 23)).bytes().chain([0]));
            }
            v.resize(v.len().next_multiple_of(4), 0);
            v.extend(at.iter().flat_map(|a| if big { (a + base).to_be_bytes() } else { (a + base).to_le_bytes() }));
            v
        };
        for big in [false, true] {
            let b = guess_base(&build(0x0800_4000, big), &Token::default()).expect("found");
            assert_eq!((b.base, b.big_endian), (0x0800_4000, big));
        }
        let mut lost = build(0x0800_4000, false);
        let n = lost.len();
        lost[n - 320..].copy_from_slice(&noise(320, 6));
        assert!(guess_base(&lost, &Token::default()).is_none());
        assert!(guess_base(&noise(1 << 20, 2), &Token::default()).is_none());
    }

    #[test]
    fn cortex_m_vectors() {
        let mut w = vec![0u32; 64];
        w[0] = 0x2000_5000;
        for (i, v) in [(1, 0x0800_0131), (2, 0x0800_0141), (3, 0x0800_0143), (4, 0x0800_0145), (5, 0x0800_0147), (11, 0x0800_0149), (15, 0x0800_014D)] {
            w[i] = v;
        }
        let bytes = |w: &[u32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        assert_eq!(vector_table(&bytes(&w)), Some((0x2000_5000, 0x0800_0131)));
        w[4] = 0x0800_0144;
        assert_eq!(vector_table(&bytes(&w)), None);
    }

    #[test]
    fn ordinary_executable_is_quiet() {
        let v = own_binary();
        let m = with_image(v.clone(), |_| {});
        for id in ["survey.packed", "survey.packer", "survey.wx", "survey.entry", "survey.overlay", "survey.foreign", "survey.embedded", "survey.managed"] {
            assert!(has(&m, id).is_none(), "{:?}", has(&m, id));
        }
        let img = image::parse(&v).expect("recognised");
        let text = img.sections.iter().find(|s| s.exec).expect("code");
        let r = m.region_at(text.offset).expect("covered");
        assert_eq!((r.kind, r.range.start), (K::Code, text.offset));
    }

    #[test]
    fn odd_executables() {
        let v = own_binary();
        let at = |i: &Image| i.sections.iter().position(|s| s.exec).expect("code");
        let m = with_image(v.clone(), |i| {
            let k = at(i);
            i.sections[k].write = true;
        });
        assert!(has(&m, "survey.wx").is_some());

        let m = with_image(v.clone(), |i| {
            let k = at(i);
            i.sections[k].name = "UPX1".into();
            i.sections[k].write = true;
        });
        assert_eq!(has(&m, "survey.packer").map(|i| &*i.title), Some("Packed with UPX"));
        assert!(has(&m, "survey.wx").is_none(), "the packer already explains it");

        let m = with_image(v.clone(), |i| {
            let data = i.sections.iter().find(|s| !s.exec && s.name != "headers" && s.va != 0 && s.size > 0).expect("data").va;
            i.entry = Some(data);
        });
        assert!(has(&m, "survey.entry").is_some_and(|i| i.title.contains("not executable")));

        let mut packed = v.clone();
        let img = image::parse(&v).expect("recognised");
        let s = &img.sections[at(&img)];
        packed[s.offset as usize..(s.offset + s.size) as usize].copy_from_slice(&noise(s.size as usize, 42));
        assert!(has(&with_image(packed, |_| {}), "survey.packed").is_some());

        if img.format.starts_with("PE") {
            let start = v.len() as u64;
            let mut long = v.clone();
            long.extend(b"7z\xBC\xAF\x27\x1C\0\x04".iter().chain(&noise(30_000, 1)));
            let m = with_image(long, |_| {});
            let i = has(&m, "survey.overlay").expect("overlay");
            assert!(i.detail.contains("7-Zip") && i.range == Some(start..start + 30_008), "{i:?} {start:X}");

            // A future build date is only odd when the build is not reproducible.
            let nt = w32(&v, 0x3C) as usize;
            let mut late = v.clone();
            late[nt + 8..nt + 12].copy_from_slice(&0xF000_0000u32.to_le_bytes());
            let debug = nt + 24 + 112 + 48;
            late[debug..debug + 8].fill(0);
            assert_eq!(has(&with_image(late, |_| {}), "survey.timestamp").map(|i| &*i.title), Some("Build date is in the future"));
        }
    }

    #[test]
    fn damaged_headers_do_not_panic() {
        let v = own_binary();
        let mut b = v[..v.len().min(300_000)].to_vec();
        for i in (0..0x400).step_by(5) {
            let old = b[i];
            b[i] ^= 0xFF;
            if let Some(img) = image::parse(&b) {
                covered(model(&Snapshot::from_vec(b.clone()), Some(&Arc::new(img)), &Token::default()), b.len() as u64);
            }
            b[i] = old;
        }
    }

    #[test]
    fn cancelled_work_returns_nothing() {
        let token = Token::default();
        let stop = stopped();
        assert!(stop.cancelled() && !token.cancelled());
        assert!(model(&Snapshot::from_vec(noise(1 << 20, 1)), None, &stop).regions.is_empty());
    }

    fn stopped() -> Token {
        let job = crate::core::jobs::Job::spawn(|| {}, |_| ());
        let stop = job.token.clone();
        drop(job);
        stop
    }

    fn seconds(v: Vec<u8>) -> f32 {
        let snap = Snapshot::from_vec(v);
        let t = std::time::Instant::now();
        model(&snap, None, &Token::default());
        t.elapsed().as_secs_f32()
    }

    #[test]
    fn many_signatures_before_the_same_bytes_are_quick() {
        // Every signature leads into the same megabytes of empty chunks.
        let mut d = vec![];
        for _ in 0..3000 {
            d.extend(b"\x89PNG\r\n\x1A\n");
            d.extend(48_000u32.to_be_bytes());
            d.extend(b"IHDR");
        }
        d.extend(b"\0\0\0\0IDAT\0\0\0\0".repeat(350_000));
        let (snap, all) = (Snapshot::from_vec(d), Token::default());
        let found = scan::scan(&snap, &all);
        assert_eq!(found.len(), 3000);
        let t = std::time::Instant::now();
        assert!(extents(&snap, &found, &all).is_empty());
        assert!(t.elapsed().as_secs_f32() < if cfg!(debug_assertions) { 4.0 } else { 1.0 }, "{:?}", t.elapsed());
        // The longest steps stop by themselves after a cancel.
        let stop = stopped();
        let took = (0..3).map(|_| {
            let t = std::time::Instant::now();
            extents(&snap, &found, &stop);
            t.elapsed()
        });
        assert!(took.min().unwrap().as_millis() < 10);
        // Chunk names are letters, so zeroes are not walked at all.
        let mut reached = 0;
        assert!(walk("PNG image", &[&b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR"[..], &[0; 4000]].concat(), &mut reached).is_none() && reached < 100, "{reached}");
    }

    #[test]
    fn crowded_strings_do_not_multiply_the_votes() {
        // A string at the start of every page, and values that could all point to any of them.
        let mut d = vec![0xFF; 1024 << 12];
        d.chunks_mut(4096).enumerate().for_each(|(p, page)| {
            page[..16].copy_from_slice(b"\0\0\0\0\0\0\0\0string\0\0");
            page[16..].chunks_mut(4).take(390).enumerate().for_each(|(i, w)| w.copy_from_slice(&((0x1000 + (p * 390 + i) as u32) << 12 | 8).to_le_bytes()));
        });
        let t = seconds(d.clone()).min(seconds(d));
        assert!(t < if cfg!(debug_assertions) { 1.2 } else { 0.5 }, "{t}");
    }

    #[test]
    fn a_flood_of_signatures_is_bounded() {
        let snap = Snapshot::from_vec(b"\x1BLua".repeat(1 << 20));
        assert!(scan::scan(&snap, &Token::default()).len() <= 20_000);
    }
}
