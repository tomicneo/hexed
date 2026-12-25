//! Where functions begin and end, from unwind data when there is any.
use super::trace::Env;
use crate::re::{
    disasm::{Flow, bitness},
    image::Arch,
};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind};
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Func {
    /// File offsets.
    pub range: Range<u64>,
    pub va: u64,
    /// Start address of the function this out-of-line part belongs to.
    pub parent: Option<u64>,
    pub how: &'static str,
    pub confidence: f32,
}

/// What the PE headers say about the parts we need.
#[derive(Default, Clone)]
pub struct Pe {
    pub base: u64,
    dirs: [(u32, u32); 16],
    pub cookie: u64,
    pub guard_check: [u64; 2],
    pub guard_dispatch: [u64; 2],
    pub kernel: bool,
    /// Delay-loaded modules, sorted by import slots: slots, names, module name.
    delayed: std::cell::OnceCell<Vec<[u32; 3]>>,
}

pub fn pe(env: &Env) -> Option<Pe> {
    let img = env.image.filter(|i| i.format.starts_with("PE"))?;
    let nt = env.u32_at(0x3C)? as u64;
    let head = env.snap.slice(nt..nt + 24 + 240);
    let wide = img.format == "PE32+";
    let at = 24 + if wide { 112 } else { 96 };
    let mut p = Pe { base: img.base, ..Default::default() };
    p.kernel = img.facts.iter().any(|f| f.0 == "Subsystem" && f.1.starts_with("native")) && img.symbols.iter().take(4000).any(|s| s.detail.eq_ignore_ascii_case("ntoskrnl.exe") || s.name == "KeBugCheckEx");
    for (n, d) in p.dirs.iter_mut().enumerate() {
        let b = head.get(at + n * 8..at + n * 8 + 8)?;
        *d = (u32::from_le_bytes(b[..4].try_into().ok()?), u32::from_le_bytes(b[4..].try_into().ok()?));
    }
    if let Some(cfg) = p.dir(env, 10) {
        let size = env.u32_at(cfg.start).unwrap_or(0) as u64;
        let get = |o: u64| if o + if wide { 8 } else { 4 } > size { 0 } else if wide { env.u64_at(cfg.start + o).unwrap_or(0) } else { env.u32_at(cfg.start + o).unwrap_or(0) as u64 };
        if wide {
            p.cookie = get(0x58);
            p.guard_check = [get(0x70), get(0x118)];
            p.guard_dispatch = [get(0x78), get(0x120)];
        } else {
            p.cookie = get(0x3C);
            p.guard_check = [get(0x48), get(0x48)];
            p.guard_dispatch = [get(0x4C), get(0x4C)];
        }
    }
    Some(p)
}

impl Pe {
    /// File range of a data directory.
    pub fn dir(&self, env: &Env, n: usize) -> Option<Range<u64>> {
        let (rva, size) = self.dirs[n];
        let at = (rva != 0).then(|| env.offset(self.base.wrapping_add(rva as u64))).flatten()?;
        Some(at..at + size as u64)
    }

    /// Name behind a delay-loaded import slot, which the import list leaves out.
    pub fn delayed(&self, env: &Env, slot: u64) -> Option<(String, String)> {
        let rva = u32::try_from(slot.checked_sub(self.base)?).ok()?;
        let all = self.delayed.get_or_init(|| {
            let Some(d) = self.dir(env, 13) else { return vec![] };
            let b = env.snap.slice(d.start..d.end.min(d.start + 1024 * 32));
            let word = |e: &[u8], i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
            let mut v: Vec<[u32; 3]> = b.chunks_exact(32).map(|e| [word(e, 12), word(e, 16), word(e, 4)]).take_while(|e| e[0] != 0).collect();
            v.sort_unstable();
            v
        });
        let [iat, names, dll] = *all.get(all.partition_point(|e| e[0] <= rva).checked_sub(1)?)?;
        let (delta, ptr) = (rva - iat, env.arch.ptr_size() as u32);
        if delta % ptr != 0 || delta > 0x4000 {
            return None;
        }
        let at = env.offset(self.base.wrapping_add(names as u64))?;
        // The table ends with a null entry; do not run past it.
        for i in 0..=delta / ptr {
            if env.u32_at(at + (i * ptr) as u64)? == 0 {
                return None;
            }
        }
        let hint = env.u32_at(at + delta as u64)?;
        if hint >> 31 == 1 {
            return None;
        }
        let text = |rva: u64| -> Option<String> {
            let o = env.offset(self.base.wrapping_add(rva))?;
            let b = env.snap.slice(o..o + 128);
            let n = b.iter().position(|&c| c == 0)?;
            (n > 1 && b[..n].iter().all(u8::is_ascii_graphic)).then(|| b[..n].iter().map(|&c| c as char).collect())
        };
        Some((text(hint as u64 + 2)?, text(dll as u64).unwrap_or_default()))
    }
}

pub fn find(env: &Env, pe: Option<&Pe>, within: &Range<u64>, offset: u64) -> Option<Func> {
    let va = env.image.map_or(Some(offset), |i| i.offset_to_va(offset))?;
    if let Some(p) = pe
        && let Some(d) = p.dir(env, 3).filter(|d| d.end - d.start >= 8)
    {
        let rva = u32::try_from(va.checked_sub(p.base)?).ok()?;
        match env.arch {
            Arch::X64 => return x64(env, p, d, within, offset, rva),
            Arch::Arm64 => return arm64(env, p, d, within, offset, rva),
            _ => {}
        }
    }
    if let Some(f) = eh_frame(env, va) {
        return Some(f);
    }
    // Nothing recorded the bounds: fall back to padding and known names.
    let mut lo = within.start;
    if let Some(l) = env.image.and_then(|i| i.locate(va)) {
        let back = l.rsplit_once('+').and_then(|(_, n)| u64::from_str_radix(n, 16).ok()).unwrap_or(0);
        lo = lo.max(offset.saturating_sub(back));
    }
    padded(env, lo..within.end, offset, va)
}

fn x64(env: &Env, p: &Pe, d: Range<u64>, within: &Range<u64>, offset: u64, rva: u32) -> Option<Func> {
    let n = (d.end - d.start) / 12;
    let entry = |i: u64| -> Option<[u32; 3]> {
        let b = env.snap.slice(d.start + i * 12..d.start + i * 12 + 12);
        let w = |k: usize| Some(u32::from_le_bytes(b.get(k..k + 4)?.try_into().ok()?));
        Some([w(0)?, w(4)?, w(8)?])
    };
    // Follow chained unwind info to the function that owns this part.
    let root = |mut e: [u32; 3]| -> u32 {
        for _ in 0..8 {
            let Some(at) = env.offset(p.base.wrapping_add(e[2] as u64)).filter(|_| e[2] & 1 == 0) else { break };
            let b = env.snap.slice(at..at + 4);
            let [flags, _, codes, _] = *b else { break };
            if flags >> 3 & 4 == 0 {
                break;
            }
            let next = at + 4 + 2 * (codes as u64 + 1 & !1);
            match (env.u32_at(next), env.u32_at(next + 4), env.u32_at(next + 8)) {
                (Some(a), Some(b), Some(c)) if a != 0 => e = [a, b, c],
                _ => break,
            }
        }
        e[0]
    };
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if entry(mid)?[0] <= rva { lo = mid + 1 } else { hi = mid }
    }
    let prev = lo.checked_sub(1).and_then(entry);
    if let Some(e) = prev.filter(|e| rva < e[1]) {
        let owner = root(e);
        let (mut start, mut end) = (e[0], e[1]);
        for i in (0..lo - 1).rev().take(64) {
            match entry(i) {
                Some(q) if q[1] == start && q[0] < start && root(q) == owner => start = q[0],
                _ => break,
            }
        }
        for i in (lo..n).take(64) {
            match entry(i) {
                Some(q) if q[0] == end && q[1] > end && root(q) == owner => end = q[1],
                _ => break,
            }
        }
        // A patched table can claim anything; the section it describes cannot be left.
        let at = offset.checked_sub((rva - start) as u64)?;
        let range = at..at + (end - start) as u64;
        if range.start < within.start || range.end > within.end {
            return None;
        }
        return Some(Func {
            range,
            va: p.base.wrapping_add(start as u64),
            parent: (start != owner).then(|| p.base.wrapping_add(owner as u64)),
            how: "unwind data",
            confidence: 0.97,
        });
    }
    // Leaf functions have no unwind data and sit between those that do.
    let lo_off = prev.map_or(within.start, |e| offset.saturating_sub((rva - e[1]) as u64));
    let hi_off = entry(lo).filter(|e| e[0] > rva).map_or(within.end, |e| offset + (e[0] - rva) as u64);
    padded(env, lo_off.max(within.start)..hi_off.min(within.end), offset, p.base.wrapping_add(rva as u64))
}

fn arm64(env: &Env, p: &Pe, d: Range<u64>, within: &Range<u64>, offset: u64, rva: u32) -> Option<Func> {
    let n = (d.end - d.start) / 8;
    let begin = |i: u64| env.u32_at(d.start + i * 8);
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if begin(mid)? <= rva { lo = mid + 1 } else { hi = mid }
    }
    let mut floor = within.start;
    if let Some(i) = lo.checked_sub(1) {
        let (start, info) = (begin(i)?, env.u32_at(d.start + i * 8 + 4)?);
        let len = match info & 3 {
            0 => (env.u32_at(env.offset(p.base.wrapping_add(info as u64))?)? & 0x3_FFFF) * 4,
            _ => (info >> 2 & 0x7FF) * 4,
        };
        let at = offset.checked_sub((rva - start) as u64)?;
        if rva < start.saturating_add(len) {
            return Some(Func { range: at..at + len as u64, va: p.base.wrapping_add(start as u64), parent: None, how: "unwind data", confidence: 0.95 });
        }
        floor = at + len as u64;
    }
    let ceil = begin(lo).filter(|b| *b > rva).map_or(within.end, |b| offset + (b - rva) as u64);
    padded(env, floor.max(within.start)..ceil.min(within.end), offset, p.base.wrapping_add(rva as u64))
}

/// ELF: the sorted lookup table that the unwinder uses.
fn eh_frame(env: &Env, va: u64) -> Option<Func> {
    let img = env.image?;
    let s = img.sections.iter().find(|s| s.name == ".eh_frame_hdr")?;
    let head = env.u32_at(s.offset)?;
    // Version 1, count as udata4, table as datarel sdata4.
    if head & 0xFFFF_00FF != 0x3B03_0001 {
        return None;
    }
    let n = env.u32_at(s.offset + 8)? as u64;
    let field = |i: u64, k: u64| env.u32_at(s.offset + 12 + i * 8 + k).map(|v| s.va.wrapping_add(v as i32 as u64));
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if field(mid, 0)? <= va { lo = mid + 1 } else { hi = mid }
    }
    let i = lo.checked_sub(1)?;
    let (start, fde) = (field(i, 0)?, env.offset(field(i, 4)?)?);
    let len = env.u32_at(fde + 12)? as u64;
    if va.wrapping_sub(start) >= len {
        return None;
    }
    let at = env.offset(start)?;
    Some(Func { range: at..at + len, va: start, parent: None, how: "unwind data", confidence: 0.96 })
}

const REACH: u64 = 8192;

/// Bounds from the padding compilers put between functions.
fn padded(env: &Env, limits: Range<u64>, offset: u64, va: u64) -> Option<Func> {
    if !limits.contains(&offset) {
        return None;
    }
    let from = limits.start.max(offset.saturating_sub(REACH));
    let to = limits.end.min(offset + REACH);
    let b = env.snap.slice(from..to);
    let c = (offset - from) as usize;
    if c >= b.len() {
        return None;
    }
    let va0 = va.wrapping_sub(c as u64);
    let aligned = |i: usize| (va0 + i as u64) % 16 == 0;
    let word = |i: usize| b.get(i..i + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    let arm = env.arch == Arch::Arm64;
    let pad = |i: usize| if arm { matches!(word(i & !3), Some(0 | 0xD503_201F | 0xD43E_0000 | 0xD420_0000)) } else { matches!(b[i], 0xCC | 0x90) };
    let step = if arm { 4 } else { 1 };
    let c = c / step * step;
    // Padding is a run, or one byte that ends at an alignment boundary.
    let gap = |i: usize| pad(i) && (i >= step && pad(i - step) || i + step < b.len() && pad(i + step) || aligned(i + step));
    if gap(c) {
        return None;
    }
    // Hot-patchable or framed prologue right after another function's end.
    let prologue = |i: usize| {
        !arm && aligned(i)
            && (b[i..].starts_with(&[0x8B, 0xFF, 0x55, 0x8B, 0xEC]) || b[i..].starts_with(&[0x55, 0x8B, 0xEC]) && i >= 3 && (b[i - 1] == 0xC3 || b[i - 3] == 0xC2 && b[i - 1] == 0))
    };
    // Jump tables sit between 32-bit functions, often without padding.
    let near = |i: usize| word(i).is_some_and(|w| (w as u64).abs_diff(va) < 0x1_0000);
    let table = |i: usize| env.arch == Arch::X86 && near(i) && near(i + 4) && near(i + 8);
    let back = |mut i: usize| {
        while i > 0 && !table(i - step) && !gap(i - step) && !prologue(i) {
            i -= step;
        }
        i
    };
    let mut start = back(c);
    // A start that is only the edge of the window is a guess. After a jump table come its
    // case maps, not code.
    if start == 0 && from > limits.start || start > 0 && table(start - step) {
        return None;
    }
    let mut end = flow_end(env, &b, start, va0)?;
    // Functions can follow each other without padding.
    for _ in 0..8 {
        if end > c {
            break;
        }
        start = end;
        while start < c && pad(start) {
            start += step;
        }
        end = flow_end(env, &b, start, va0)?;
    }
    if end <= c {
        return None;
    }
    // An int3 after a call that never returns looks like padding: see if the code before it
    // carries on past the cursor.
    let mut s = start;
    for _ in 0..3 {
        while s > 0 && pad(s - step) {
            s -= step;
        }
        if s == 0 || start - s > REACH as usize / 2 || table(s - step) {
            break;
        }
        s = back(s - step);
        if s == 0 && from > limits.start {
            break;
        }
        match flow_end(env, &b, s, va0) {
            Some(e) if e > c => (start, end) = (s, e),
            _ => break,
        }
    }
    Some(Func { range: from + start as u64..from + end as u64, va: va0 + start as u64, parent: None, how: "padding and control flow", confidence: 0.8 })
}

/// Index just past a function that starts at `start`: the first point that nothing falls
/// through to and no earlier branch goes beyond.
fn flow_end(env: &Env, b: &[u8], start: usize, va0: u64) -> Option<usize> {
    let mut far = start;
    let mut reach = |t: u64, now: usize| {
        let i = t.wrapping_sub(va0) as usize;
        // A jump to the start of another function is a tail call.
        if i > now && i < b.len() && !(b[i - 1] == 0xCC && env.arch != Arch::Arm64) {
            far = far.max(i);
        }
        far
    };
    if env.arch == Arch::Arm64 {
        for i in (start..b.len().saturating_sub(3)).step_by(4) {
            let w = u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
            let (flow, to) = super::arm64::flow(w, va0 + i as u64);
            let far = if to != 0 && flow != Flow::Call { reach(to, i) } else { reach(0, i) };
            match flow {
                Flow::Invalid => return None,
                Flow::Jump | Flow::Ret if far < i + 4 => return Some(i + 4),
                _ => {}
            }
        }
        return None;
    }
    let mut d = Decoder::with_ip(bitness(env.arch), &b[start..], va0.wrapping_add(start as u64), DecoderOptions::NONE);
    let mut i = Instruction::default();
    let mut odd = 0;
    while d.can_decode() {
        d.decode_out(&mut i);
        let next = start + d.position();
        odd += super::x86::odd(&i, true) as u32;
        // Padding is followed by data as well; compilers never begin a function with F1.
        if i.is_invalid() || odd > 2 || next == start + 1 && i.mnemonic() == Mnemonic::Int1 {
            return None;
        }
        let near = matches!(i.op0_kind(), OpKind::NearBranch32 | OpKind::NearBranch64);
        let mut far = reach(0, 0);
        let ends = match i.flow_control() {
            FlowControl::ConditionalBranch if near => {
                reach(i.near_branch_target(), next - 1);
                false
            }
            FlowControl::UnconditionalBranch if near => {
                far = reach(i.near_branch_target(), next - 1);
                true
            }
            FlowControl::IndirectBranch => {
                let at = i.memory_displacement64();
                if env.arch == Arch::X86 && i.memory_index_scale() == 4 && at != 0 {
                    let targets = (0..256).map_while(|k| env.u32_at(env.offset(at + k * 4)?)).map(u64::from).take_while(|t| t.wrapping_sub(va0) < b.len() as u64);
                    for t in targets {
                        far = reach(t, next - 1);
                    }
                }
                true
            }
            FlowControl::Return | FlowControl::Exception => true,
            FlowControl::Interrupt => matches!(i.mnemonic(), Mnemonic::Int3) || i.mnemonic() == Mnemonic::Int && i.immediate8() == 0x29,
            _ => false,
        };
        if ends && far < next {
            return Some(next);
        }
    }
    None
}

#[cfg(test)]
pub fn padded_for_test(env: &Env, limits: Range<u64>, offset: u64) -> Option<Func> {
    padded(env, limits, offset, env.image?.offset_to_va(offset)?)
}
