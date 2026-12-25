//! A module in memory against its file.
use super::image::{self, Arch, Image};
use crate::core::{buffer::Snapshot, jobs::Token};
use std::ops::Range;

const CHUNK: usize = 1 << 20;
const PAGE: u32 = 0x1000;
/// Differences closer than this read as one change, as they do between two files.
const GAP: u32 = 8;

/// By rva, sorted.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Differences {
    /// Changed by the program itself.
    pub theirs: Vec<Range<u32>>,
    /// Changed by the user or by hexed.
    pub yours: Vec<Range<u32>>,
    /// Whether code is among `theirs`.
    pub code: bool,
}

impl Differences {
    /// Whether the program has put something else there than its file has.
    pub fn theirs_at(&self, rva: u32) -> bool {
        self.theirs.get(self.theirs.partition_point(|r| r.end <= rva)).is_some_and(|r| r.start <= rva)
    }
}

struct Part {
    /// Where it is in memory, and in the file.
    rvas: Range<u32>,
    offset: u64,
    size: u32,
    exec: bool,
    /// Plain variables, which are there to be changed, and sections of Windows' own files that Windows
    /// fills in: jumps to what suits the processor, and tables that it protects afterwards.
    data: bool,
}

/// A file as the loader puts it into memory.
pub struct Mapped {
    file: Snapshot,
    /// The address it wants to be at.
    base: u64,
    parts: Vec<Part>,
    /// Where the loader adds the slide, sorted.
    moved: Vec<(u32, u8)>,
    /// What the loader fills in by itself, sorted: pointers to imports, and to the checks of control
    /// flow guard.
    filled: Vec<Range<u32>>,
}

impl Mapped {
    pub fn new(file: &Snapshot, image: &Image) -> Self {
        let rva = |va: u64| u32::try_from(va.wrapping_sub(image.base)).ok();
        let part = |s: &image::Section| {
            let start = rva(s.va)?;
            let data = if s.exec { s.name == "fothk" } else { s.write || s.name == ".mrdata" };
            Some(Part { rvas: start..start.checked_add(u32::try_from(s.vsize).ok()?)?, offset: s.offset, size: s.size.min(u32::MAX as u64) as u32, exec: s.exec, data })
        };
        let parts = image.sections.iter().filter_map(part).filter(|p| !p.rvas.is_empty()).collect();
        let mut m = Self { file: file.clone(), base: image.base, parts, moved: vec![], filled: vec![] };
        m.moved = image::relocations(&|at, out| m.raw(at, out));
        // The loader writes down in the headers where it has put the module.
        if let Some(optional) = m.u32(0x3C).and_then(|pe| pe.checked_add(24)) {
            m.moved.push(if m.wide(optional) { (optional + 24, 8) } else { (optional + 28, 4) });
        }
        m.moved.sort_unstable();
        m.filled = m.imports().into_iter().chain(m.guards()).collect();
        m.filled.sort_by_key(|r| r.start);
        m
    }

    /// The bytes of the file by rva, without relocation. Returns how many follow without a gap.
    fn raw(&self, rva: u64, out: &mut [u8]) -> usize {
        let Some(p) = u32::try_from(rva).ok().and_then(|rva| self.part(rva)) else { return 0 };
        let at = rva - p.rvas.start as u64;
        // A section goes on to the end of its last page.
        let end = (p.rvas.end - p.rvas.start).next_multiple_of(PAGE) as u64;
        let n = out.len().min((end - at) as usize);
        let there = n.min((p.size as u64).saturating_sub(at) as usize);
        let b = self.file.slice(p.offset + at..p.offset + at + there as u64);
        out[..b.len()].copy_from_slice(&b);
        // The rest of it is not in the file.
        out[b.len()..n].fill(0);
        n
    }

    fn part(&self, rva: u32) -> Option<&Part> {
        self.parts.iter().find(|p| rva >= p.rvas.start && ((rva - p.rvas.start) as u64) < ((p.rvas.end - p.rvas.start) as u64).next_multiple_of(PAGE as u64))
    }

    fn u32(&self, rva: u32) -> Option<u32> {
        let mut b = [0; 4];
        (self.raw(rva as u64, &mut b) == 4).then(|| u32::from_le_bytes(b))
    }

    fn wide(&self, optional: u32) -> bool {
        self.u32(optional).is_some_and(|m| m as u16 == 0x20B)
    }

    /// Rva and size of a data directory, and whether the file is a 64-bit one.
    fn directory(&self, index: u32) -> Option<(u32, u32, bool)> {
        let optional = self.u32(0x3C)?.checked_add(24)?;
        let wide = self.wide(optional);
        let at = optional + if wide { 112 } else { 96 } + index * 8;
        Some((self.u32(at)?, self.u32(at + 4)?, wide)).filter(|d| d.0 != 0)
    }

    /// Tables of pointers to imports, those that are bound late among them.
    fn imports(&self) -> Vec<Range<u32>> {
        let mut out = vec![];
        if let Some((at, size, _)) = self.directory(12) {
            out.push(at..at.saturating_add(size));
        }
        // Where the pointers are, by what the two kinds of descriptors look like.
        for (index, len, slots) in [(1, 20, 16), (13, 32, 12)] {
            let Some((table, _, wide)) = self.directory(index) else { continue };
            for i in 0..4096 {
                let Some(at) = table.checked_add(i * len).and_then(|at| at.checked_add(slots)).and_then(|at| self.u32(at)).filter(|at| *at != 0) else { break };
                let size = if wide { 8 } else { 4 };
                let mut end = at;
                while self.u32(end).is_some_and(|v| v != 0) && end - at < 1 << 20 {
                    end += size;
                }
                out.push(at..end);
            }
        }
        out
    }

    /// Pointers that the load configuration names, for the loader to fill in.
    fn guards(&self) -> Vec<Range<u32>> {
        let Some((config, _, wide)) = self.directory(10) else { return vec![] };
        let (fields, size): (&[u32], _) = if wide { (&[0x70, 0x78, 0xD8, 0xE8, 0x118, 0x120, 0x128, 0x130, 0x138], 8) } else { (&[0x48, 0x4C, 0x84, 0x90, 0xAC, 0xB0, 0xB4, 0xB8, 0xBC], 4) };
        let has = self.u32(config).unwrap_or(0);
        let pointer = |at: u32| {
            let mut b = [0; 8];
            (self.raw(at as u64, &mut b[..size as usize]) == size as usize).then(|| u64::from_le_bytes(b))
        };
        let of = |f: &u32| u32::try_from(pointer(config.checked_add(*f)?)?.checked_sub(self.base)?).ok().filter(|at| *at != 0);
        fields.iter().filter(|f| **f + size <= has).filter_map(of).map(|at| at..at.saturating_add(size)).collect()
    }

    /// What is in memory from `rva` on when it is loaded at `base` and nobody has changed anything.
    /// Shorter at the end of a section.
    pub fn bytes(&self, rva: u32, len: usize, base: u64) -> Vec<u8> {
        // Fields can lie across either end.
        let before = rva.min(8);
        let mut b = vec![0; len + 16];
        let from = if self.part(rva).is_some_and(|p| p.rvas.start + before <= rva) { rva - before } else { rva };
        let n = self.raw(from as u64, &mut b);
        b.truncate(n);
        image::slide(&mut b, from, &self.moved, base.wrapping_sub(self.base));
        b.drain(..((rva - from) as usize).min(n));
        b.truncate(len);
        b
    }

    /// The bytes that differ, by rva. `now` is what is there from `rva` on, loaded at `base`.
    pub fn differing(&self, rva: u32, now: &[u8], base: u64) -> Vec<u32> {
        let want = self.bytes(rva, now.len(), base);
        if want == now {
            return vec![];
        }
        let mut filled = self.filled.iter().skip_while(|f| f.end <= rva).peekable();
        let mut out = vec![];
        for ((w, n), at) in want.iter().zip(now).zip(rva..) {
            if w != n {
                while filled.next_if(|f| f.end <= at).is_some() {}
                if filled.peek().is_none_or(|f| at < f.start) {
                    out.push(at);
                }
            }
        }
        out
    }

    /// Whether the file has anything there. What it has not cannot be compared.
    pub fn has(&self, rva: u32) -> bool {
        self.part(rva).is_some()
    }

    /// Give the pointers that the loader finds for control flow guard back what the file has there. A
    /// module that is loaded at `base` once more gets them from there.
    pub fn forget_guards(&self, module: &mut [u8], base: u64) {
        for r in self.guards() {
            if let Some(field) = module.get_mut(r.start as usize..r.end as usize) {
                field.copy_from_slice(&self.bytes(r.start, field.len(), base));
            }
        }
    }

    /// The headers as they are in the file.
    pub fn headers(&self, base: u64) -> Vec<u8> {
        let len = self.parts.iter().find(|p| p.rvas.start == 0).map_or(0, |p| p.rvas.end);
        self.bytes(0, len as usize, base)
    }
}

/// `memory` reads the program, in which the module is at `base`. `yours` are edits, as addresses.
///
/// Sections of plain variables are left out: a program is meant to change those.
pub fn compare(file: &Snapshot, image: &Image, memory: &dyn Fn(u64, &mut [u8]) -> usize, base: u64, yours: &[Range<u64>], token: &Token) -> Differences {
    let m = Mapped::new(file, image);
    let mut out = Differences::default();
    let mut b = vec![0; CHUNK];
    for p in m.parts.iter().filter(|p| !p.data) {
        let mut at = p.rvas.start;
        while at < p.rvas.end && !token.cancelled() {
            let n = memory(base + at as u64, &mut b[..CHUNK.min((p.rvas.end - at) as usize)]);
            for d in m.differing(at, &b[..n], base) {
                let va = base + d as u64;
                let mine = yours.iter().any(|r| r.contains(&va));
                join(if mine { &mut out.yours } else { &mut out.theirs }, d..d + 1);
                out.code |= p.exec && !mine;
            }
            at += n as u32;
            if n < b.len() && at < p.rvas.end {
                // Something is missing here. Go on behind the page.
                at = (at / PAGE + 1).saturating_mul(PAGE);
            }
        }
    }
    if image.arch == Arch::X86 {
        out.theirs.retain(|r| r.end - (r.start & !3) > 4 || m.part(r.start).is_some_and(|p| p.exec) || !leads_to_64(memory, base + (r.start & !3) as u64));
    }
    out.theirs.sort_by_key(|r| r.start);
    out.yours.sort_by_key(|r| r.start);
    out
}

/// Whether a pointer of a 32-bit program leads into a 64-bit module. In Windows' own files that is the way
/// into the kernel, which their code finds and writes down by itself.
fn leads_to_64(memory: &dyn Fn(u64, &mut [u8]) -> usize, pointer: u64) -> bool {
    let u32 = |at: u64| {
        let mut b = [0; 4];
        (memory(at, &mut b) == 4).then(|| u32::from_le_bytes(b) as u64)
    };
    let machine = || {
        let module = u32(pointer)? & !0xFFFF;
        u32(module).filter(|b| *b as u16 == 0x5A4D)?;
        u32(module + u32(module + 0x3C)? + 4).map(|m| m as u16)
    };
    machine() == Some(0x8664)
}

fn join(out: &mut Vec<Range<u32>>, r: Range<u32>) {
    match out.last_mut() {
        Some(l) if r.start >= l.end && r.start - l.end <= GAP => l.end = r.end,
        _ => out.push(r),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::image::{parse, tests::own_binary};

    /// What the loader makes of a file at `base`, without its imports.
    fn loaded(m: &Mapped, base: u64) -> Vec<u8> {
        let end = m.parts.iter().map(|p| p.rvas.end).max().unwrap();
        let mut all = vec![0; end.next_multiple_of(PAGE) as usize];
        for p in &m.parts {
            let b = m.bytes(p.rvas.start, p.rvas.len(), base);
            all[p.rvas.start as usize..][..b.len()].copy_from_slice(&b);
        }
        all
    }

    #[cfg(windows)]
    #[test]
    fn a_module_against_its_file() {
        let snap = Snapshot::from_vec(own_binary());
        let image = parse(&snap.all()).unwrap();
        let m = Mapped::new(&snap, &image);
        let base = 0x7FF6_1234_0000;
        let mut there = loaded(&m, base);
        assert_eq!(there[..2], *b"MZ");
        let read = |b: &[u8], va: u64, out: &mut [u8]| {
            let from = &b[((va - base) as usize).min(b.len())..];
            let n = from.len().min(out.len());
            out[..n].copy_from_slice(&from[..n]);
            n
        };
        let run = |b: &[u8], yours: &[Range<u64>]| compare(&snap, &image, &|va, out| read(b, va, out), base, yours, &Token::default());
        assert_eq!(run(&there, &[]), Differences::default());

        // Pointers to imports are not news, and neither are variables.
        let section = |name: &str| image.sections.iter().find(|s| s.name == name).map(|s| (s.va - image.base) as u32).unwrap();
        let (text, data) = (section(".text"), section(".data"));
        there[m.filled[0].start as usize] ^= 1;
        there[data as usize] ^= 1;
        assert_eq!(run(&there, &[]), Differences::default());

        // A field that is relocated differs only where it does.
        let field = m.moved.iter().find(|f| f.0 > PAGE && !m.part(f.0).unwrap().data && m.filled.iter().all(|r| !r.contains(&f.0))).unwrap().0;
        there[field as usize + 1] ^= 0x10;
        for at in [0x100, 0x105, 0x200] {
            there[(text + at) as usize] ^= 0xFF;
        }
        let of = |rva: u32| base + rva as u64..base + rva as u64 + 1;
        let d = run(&there, &[of(text + 0x200)]);
        let mut want = vec![text + 0x100..text + 0x106, field + 1..field + 2];
        want.sort_by_key(|r| r.start);
        assert_eq!(d, Differences { theirs: want, yours: vec![text + 0x200..text + 0x201], code: true });
        assert!(d.theirs_at(field + 1) && !d.theirs_at(field) && !d.theirs_at(text + 0x200));

        // What cannot be read is no difference.
        let hole = (text + 0x100) as u64 & !0xFFF;
        let d = compare(
            &snap,
            &image,
            &|va, out| match (va - base).checked_sub(hole) {
                Some(0..0x1000) => 0,
                Some(_) => read(&there, va, out),
                None => {
                    let n = out.len().min((base + hole - va) as usize);
                    read(&there, va, &mut out[..n])
                }
            },
            base,
            &[],
            &Token::default(),
        );
        assert_eq!(d.theirs, [field + 1..field + 2]);
    }
}
