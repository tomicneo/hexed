//! Windows minidumps as an `Image`: memory by address, modules and threads by name.
use super::{
    image::{self, Arch, Image, Index, Region, Section, Symbol, SymbolKind},
    types::{Mark, Type, recognise::{array, exception_name, known, named, pe_module}},
};
use crate::core::{buffer::Snapshot, inspect, jobs::Token};
use std::{collections::HashMap, ops::Range};

/// Exported names kept in total. A browser with 300 modules has some 200,000.
const NAMES: usize = 400_000;
/// Entries read from any one list.
const MANY: usize = 1 << 17;

/// Bytes with checked little-endian access.
#[derive(Clone, Copy)]
struct Data<'a>(&'a [u8]);

impl<'a> Data<'a> {
    fn get(self, at: u64, len: u64) -> Option<&'a [u8]> {
        self.0.get(usize::try_from(at).ok()?..usize::try_from(at.checked_add(len)?).ok()?)
    }
    fn u16(self, at: u64) -> Option<u16> {
        Some(u16::from_le_bytes(self.get(at, 2)?.try_into().ok()?))
    }
    fn u32(self, at: u64) -> Option<u32> {
        Some(u32::from_le_bytes(self.get(at, 4)?.try_into().ok()?))
    }
    fn u64(self, at: u64) -> Option<u64> {
        Some(u64::from_le_bytes(self.get(at, 8)?.try_into().ok()?))
    }
    /// A counted UTF-16 string.
    fn string(self, at: u64) -> Option<String> {
        let b = self.get(at + 4, (self.u32(at)? as u64).min(0x8000))?;
        Some(String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
    }
}

struct Memory {
    va: u64,
    size: u64,
    offset: u64,
}

struct Module {
    base: u64,
    size: u64,
    /// File name without its folder.
    name: String,
}

struct Thread {
    id: u32,
    teb: u64,
    stack: Range<u64>,
    /// Size and offset.
    context: (u64, u64),
}

/// Offsets of the streams and what they say.
struct Dump {
    /// Kind, size, offset.
    streams: Vec<(u32, u64, u64)>,
    arch: Arch,
    memory: Vec<Memory>,
    modules: Vec<Module>,
    threads: Vec<Thread>,
}

/// Entries of a list whose count comes first. Some writers align the entries to 8 bytes.
fn list(d: Data, at: u64, len: u64, each: u64) -> (u64, u64) {
    let n = d.u32(at).unwrap_or(0) as u64;
    let first = if len == 8 + n * each { 8 } else { 4 };
    (at + first, n.min(len.saturating_sub(first) / each).min(MANY as u64))
}

fn read(d: Data) -> Option<Dump> {
    if d.get(0, 4)? != b"MDMP" || d.u16(4)? != 0xA793 {
        return None;
    }
    let (n, dir) = (d.u32(8)?.min(1024) as u64, d.u32(12)? as u64);
    let mut streams = vec![];
    for at in (0..n).map(|i| dir + i * 12) {
        let Some(offset) = d.u32(at + 8) else { break };
        let (kind, size) = (d.u32(at)?, d.u32(at + 4)? as u64);
        if kind != 0 && d.get(offset as u64, size).is_some() {
            streams.push((kind, size, offset as u64));
        }
    }
    let find = |k: u32| streams.iter().find(|s| s.0 == k).map(|s| (s.2, s.1));
    let arch = match find(7).and_then(|s| d.u16(s.0)) {
        Some(0) => Arch::X86,
        Some(9) => Arch::X64,
        Some(12) => Arch::Arm64,
        Some(5) => Arch::Arm,
        _ => Arch::Other,
    };

    let mut memory = vec![];
    if let Some((at, len)) = find(9) {
        let (count, mut offset) = (d.u64(at)?, d.u64(at + 8)?);
        for i in 0..count.min(len.saturating_sub(16) / 16).min(MANY as u64 * 4) {
            let (va, size) = (d.u64(at + 16 + i * 16)?, d.u64(at + 24 + i * 16)?);
            memory.push(Memory { va, size, offset });
            offset = offset.saturating_add(size);
        }
    }
    if let Some((at, len)) = find(5) {
        let (at, count) = list(d, at, len, 16);
        for e in (0..count).map(|i| at + i * 16) {
            memory.push(Memory { va: d.u64(e)?, size: d.u32(e + 8)? as u64, offset: d.u32(e + 12)? as u64 });
        }
    }

    let mut modules = vec![];
    if let Some((at, len)) = find(4) {
        let (at, count) = list(d, at, len, 108);
        for e in (0..count).map(|i| at + i * 108) {
            let path = d.string(d.u32(e + 20)? as u64).unwrap_or_default();
            let name = path.rsplit(['\\', '/']).next().unwrap_or("").to_string();
            modules.push(Module { base: d.u64(e)?, size: d.u32(e + 8)? as u64, name });
        }
    }

    let mut threads = vec![];
    if let Some((at, len)) = find(3) {
        let (at, count) = list(d, at, len, 48);
        for e in (0..count).map(|i| at + i * 48) {
            let (start, size, rva) = (d.u64(e + 24)?, d.u32(e + 32)? as u64, d.u32(e + 36)? as u64);
            threads.push(Thread { id: d.u32(e)?, teb: d.u64(e + 16)?, stack: start..start.saturating_add(size), context: (d.u32(e + 40)? as u64, d.u32(e + 44)? as u64) });
            // Small dumps may list a stack here only.
            memory.push(Memory { va: start, size, offset: rva });
        }
    }

    // Overlapping ranges would make addresses ambiguous: the first one counts.
    let len = d.0.len() as u64;
    memory.retain(|m| m.va != 0 && m.size > 0 && m.va.checked_add(m.size).is_some() && m.offset < len);
    memory.sort_by_key(|m| m.va);
    let mut end = 0;
    memory.retain_mut(|m| {
        m.size = m.size.min(len - m.offset);
        let ok = m.va >= end;
        if ok {
            end = m.va + m.size;
        }
        ok
    });
    Some(Dump { streams, arch, memory, modules, threads })
}

impl Dump {
    fn stream(&self, kind: u32) -> Option<(u64, u64)> {
        self.streams.iter().find(|s| s.0 == kind).map(|s| (s.2, s.1))
    }
    fn offset(&self, va: u64) -> Option<u64> {
        let i = self.memory.partition_point(|m| m.va <= va).checked_sub(1)?;
        let m = &self.memory[i];
        (va - m.va < m.size).then(|| m.offset + (va - m.va))
    }
    fn ptr(&self) -> u64 {
        self.arch.ptr_size() as u64
    }
    fn word(&self, d: Data, va: u64) -> Option<u64> {
        let at = self.offset(va)?;
        if self.ptr() == 8 { d.u64(at) } else { d.u32(at).map(u64::from) }
    }
}

fn protection(p: u32) -> (bool, bool, bool) {
    let kind = p & 0xFF;
    (kind > 1 && kind != 0x10, matches!(kind, 4 | 8 | 0x40 | 0x80), kind >= 0x10)
}

pub fn parse(data: &[u8]) -> Option<Image> {
    let d = Data(data);
    let dump = read(d)?;
    let len = data.len() as u64;

    // Access rights by region, if the dump has them: start, end, protection.
    let mut rights: Vec<(u64, u64, u32)> = vec![];
    if let Some((at, size)) = dump.stream(16) {
        let (head, each, count) = (d.u32(at)? as u64, d.u32(at + 4)? as u64, d.u64(at + 8)?);
        for e in (0..count.min(size / each.max(48))).map(|i| at + head + i * each) {
            let (Some(base), Some(len), Some(p)) = (d.u64(e), d.u64(e + 24), d.u32(e + 36)) else { break };
            rights.push((base, base.saturating_add(len), p));
        }
        rights.sort_unstable();
    }
    let mut by_base: Vec<&Module> = dump.modules.iter().collect();
    by_base.sort_by_key(|m| m.base);
    let module = |va: u64| by_base[..by_base.partition_point(|m| m.base <= va)].last().filter(|m| va - m.base < m.size).copied();
    // Section flags of modules whose headers were saved: start, end, characteristics.
    let mut parts: Vec<(u64, u64, u32)> = vec![];
    for m in &by_base {
        let Some((nt, _)) = nt_headers(d, &dump, m.base) else { continue };
        let (count, opt) = (d.u16(nt + 6)?.min(96) as u64, d.u16(nt + 20)? as u64);
        for s in (0..count).map(|i| nt + 24 + opt + i * 40) {
            let (Some(size), Some(rva), Some(flags)) = (d.u32(s + 8), d.u32(s + 12), d.u32(s + 36)) else { break };
            let start = m.base.saturating_add(rva as u64);
            parts.push((start, start.saturating_add(size as u64), flags));
        }
    }
    parts.sort_unstable();
    let cover = |v: &[(u64, u64, u32)], va: u64| v[..v.partition_point(|r| r.0 <= va)].last().filter(|r| va < r.1).map(|r| r.2);

    let mut sections: Vec<Section> = vec![];
    for m in &dump.memory {
        // One range may span several modules' sections, which differ in name and rights.
        let mut from = m.va;
        let end = m.va + m.size;
        while from < end {
            let next = |v: &[(u64, u64, u32)]| {
                let i = v.partition_point(|r| r.0 <= from);
                [i.checked_sub(1).map(|k| v[k].1), v.get(i).map(|r| r.0)].into_iter().flatten().filter(|&e| e > from).min().unwrap_or(end)
            };
            let own = module(from);
            let mut to = end.min(next(&rights));
            if own.is_some() {
                to = to.min(next(&parts));
            } else {
                to = to.min(by_base.get(by_base.partition_point(|m| m.base <= from)).map_or(end, |m| m.base));
            }
            let (name, thread) = match own {
                Some(m) => (m.name.clone(), false),
                None => match dump.threads.iter().find(|t| t.stack.contains(&from)) {
                    Some(t) => (format!("stack of {:X}", t.id), true),
                    None => ("memory".into(), false),
                },
            };
            let (read, write, exec) = match (cover(&rights, from), cover(&parts, from)) {
                (Some(p), _) => protection(p),
                (None, Some(f)) if own.is_some() => (f >> 30 & 1 == 1, f >> 31 == 1, f >> 29 & 1 == 1),
                // Dumps without headers hold little of a module but the code around each thread.
                _ => (true, thread || own.is_none(), own.is_some() && nt_headers(d, &dump, own.unwrap().base).is_none()),
            };
            let offset = m.offset + (from - m.va);
            let size = to - from;
            match sections.last_mut() {
                Some(l) if l.offset + l.size == offset && l.va + l.size == from && l.name == name && (l.read, l.write, l.exec) == (read, write, exec) => {
                    l.size += size;
                    l.vsize += size;
                }
                _ => sections.push(Section { name, offset, size, va: from, vsize: size, read, write, exec }),
            }
            from = to;
        }
    }

    let mut symbols: Vec<Symbol> = dump.modules.iter().filter(|m| m.base != 0 && !m.name.is_empty()).map(|m| Symbol { name: m.name.clone(), va: m.base, detail: "module".into(), size: m.size.min(u32::MAX as u64) as u32, ..Default::default() }).collect();
    for t in &dump.threads {
        symbols.push(Symbol { name: format!("teb_{:X}", t.id), va: t.teb, detail: format!("Thread {} ({:X})", t.id, t.id), ..Default::default() });
    }
    let peb = dump.threads.iter().find_map(|t| dump.word(d, t.teb + if dump.ptr() == 8 { 0x60 } else { 0x30 }));
    symbols.extend(peb.filter(|p| dump.offset(*p).is_some()).map(|va| Symbol { name: "peb".into(), va, detail: "Process environment block".into(), ..Default::default() }));
    for m in &dump.modules {
        if symbols.len() < NAMES {
            exports(d, &dump, m, &mut symbols);
        }
    }

    let regions = regions(&dump, len);
    let mut facts: Vec<(&'static str, String)> = vec![];
    if let Some(m) = dump.modules.first() {
        facts.push(("Program", m.name.clone()));
    }
    if let Some((at, size)) = dump.stream(15)
        && size >= 24
        && d.u32(at + 4)? & 1 != 0
    {
        facts.push(("Process", d.u32(at + 8)?.to_string()));
    }
    if let Some((at, size)) = dump.stream(6)
        && size >= 168
    {
        let (code, va) = (d.u32(at + 8)?, d.u64(at + 24)?);
        facts.push(("Exception", exception_name(code).map_or(format!("{code:X}"), |n| format!("{n} ({code:X})"))));
        let place = module(va).map_or(format!("{va:X}"), |m| format!("{}+{:X}", m.name, va - m.base));
        facts.push(("At", place));
        facts.push(("In thread", format!("{:X}", d.u32(at)?)));
        // Writing to 0 and the like: what the program touched.
        if code == 0xC000_0005 && d.u32(at + 32)? >= 2 {
            let what = ["reading", "writing"].get(d.u64(at + 40)? as usize).copied().unwrap_or("executing");
            facts.push(("While", format!("{what} {:X}", d.u64(at + 48)?)));
        }
        symbols.push(Symbol { name: "crash".into(), va, detail: "Where the exception happened".into(), ..Default::default() });
    }
    if let Some((at, size)) = dump.stream(7)
        && size >= 20
    {
        facts.push(("Windows", format!("{}.{} build {}", d.u32(at + 8)?, d.u32(at + 12)?, d.u32(at + 16)?)));
    }
    facts.push(("Threads", dump.threads.len().to_string()));
    facts.push(("Modules", dump.modules.len().to_string()));
    facts.push(("Memory", format!("{:.1} MB", dump.memory.iter().map(|m| m.size).sum::<u64>() as f64 / 1048576.0)));
    facts.push(("Written", inspect::unix_time(d.u32(20)? as i64).unwrap_or_default()));

    Some(Image {
        format: "Minidump",
        arch: dump.arch,
        big_endian: false,
        base: dump.modules.first().map_or(0, |m| m.base),
        entry: None,
        sections,
        symbols,
        regions,
        modules: by_base.iter().map(|m| image::Module { name: m.name.clone(), range: m.base..m.base.saturating_add(m.size), why: String::new() }).collect(),
        facts,
        build: None,
        programs: vec![],
        start: 0,
        relocated: None,
        names: vec![],
        index: Index::default(),
    })
}

/// File offset of a mapped module's NT headers, and whether it is 64-bit.
fn nt_headers(d: Data, dump: &Dump, base: u64) -> Option<(u64, bool)> {
    let at = dump.offset(base)?;
    let nt = d.u32(at + 0x3C)? as u64;
    let nt = (d.u16(at)? == 0x5A4D && nt < 0x1000).then(|| dump.offset(base + nt))??;
    (d.u32(nt)? == 0x4550).then_some((nt, d.u16(nt + 24)? == 0x20B))
}

fn exports(d: Data, dump: &Dump, m: &Module, out: &mut Vec<Symbol>) -> Option<()> {
    let (nt, wide) = nt_headers(d, dump, m.base)?;
    let dir = nt + 24 + if wide { 112 } else { 96 };
    let (rva, size) = (d.u32(dir)? as u64, d.u32(dir + 4)? as u64);
    let at = dump.offset(m.base.checked_add(rva).filter(|_| rva > 0)?)?;
    let f = |i: u64| d.u32(at + i * 4).map(|v| m.base.saturating_add(v as u64));
    let (funcs, names) = (d.u32(at + 20)? as u64, d.u32(at + 24)? as u64);
    let (eat, list, ords) = (f(7)?, f(8)?, f(9)?);
    for i in 0..names.min(MANY as u64) {
        if out.len() >= NAMES {
            break;
        }
        // Parts of the tables may be missing.
        let one = || {
            let ord = d.u16(dump.offset(ords + i * 2)?)? as u64;
            let func = d.u32(dump.offset(eat + ord * 4)?)? as u64;
            // Addresses inside the directory are names of functions elsewhere.
            if ord >= funcs || func == 0 || (rva..rva + size).contains(&func) {
                return None;
            }
            let s = dump.offset(m.base.checked_add(d.u32(dump.offset(list + i * 4)?)? as u64)?)?;
            let b = &d.0[s as usize..d.0.len().min(s as usize + 512)];
            let name = std::str::from_utf8(&b[..b.iter().position(|&c| c == 0)?]).ok()?;
            Some(Symbol { name: name.into(), kind: SymbolKind::Export, va: m.base + func, detail: m.name.clone(), ..Default::default() })
        };
        out.extend(one());
    }
    Some(())
}

fn stream_name(kind: u32) -> &'static str {
    match kind {
        3 => "Threads",
        4 => "Modules",
        5 => "Memory list",
        6 => "Exception",
        7 => "System information",
        8 => "Threads (extended)",
        9 => "Memory list (64-bit)",
        10 | 11 => "Comment",
        12 => "Handles",
        13 => "Function tables",
        14 => "Unloaded modules",
        15 => "Process information",
        16 => "Memory regions",
        17 => "Thread times",
        18 => "Handle operations",
        19 => "Tokens",
        21 => "System memory",
        22 => "Process memory counters",
        24 => "Thread names",
        _ => "Other stream",
    }
}

fn regions(dump: &Dump, len: u64) -> Vec<Region> {
    let mut v = vec![Region { name: "Dump header".into(), range: 0..32.min(len) }];
    v.extend(dump.streams.iter().filter(|s| s.1 > 0).map(|s| Region { name: stream_name(s.0).into(), range: s.2..s.2 + s.1 }));
    v.sort_by_key(|r| r.range.start);
    v
}

/// The dump's own structures, and those in memory whose addresses it gives.
pub fn marks(snap: &Snapshot, image: &Image, token: &Token) -> Vec<Mark> {
    let bytes = snap.all();
    let d = Data(&bytes);
    let Some(dump) = read(d) else { return vec![] };
    let mut m = Marker { d, dump: &dump, image, out: vec![] };
    m.file();
    m.process();
    let mut out = m.out;
    for module in &dump.modules {
        if token.cancelled() {
            break;
        }
        out.extend(pe_module(snap, image, module.base, token));
    }
    out
}

struct Marker<'a> {
    d: Data<'a>,
    dump: &'a Dump,
    image: &'a Image,
    out: Vec<Mark>,
}

impl Marker<'_> {
    fn mark(&mut self, at: u64, len: u64, ty: Type, name: impl Into<String>) {
        if len > 0 && self.d.get(at, len).is_some() {
            self.out.push(known(at..at + len, ty, name));
        }
    }
    fn table(&mut self, at: u64, n: u64, each: u64, ty: &str, name: &str) {
        self.mark(at, n * each, if n == 1 { named(ty) } else { array(named(ty), n) }, name);
    }
    /// A structure in the dumped memory, as far as it was saved.
    fn at_va(&mut self, va: u64, len: u64, ty: &str, name: impl Into<String>) -> Option<()> {
        let s = self.image.section_of(va)?;
        let at = self.image.va_to_offset(va)?;
        if s.va.checked_add(s.size)? - va >= len {
            self.mark(at, len, named(ty), name);
        }
        Some(())
    }
    fn word(&self, va: u64) -> Option<u64> {
        self.dump.word(self.d, va)
    }
    fn string(&mut self, at: u64, name: &str) {
        if let Some(n) = self.d.u32(at).filter(|n| at > 0 && *n < 0x1_0000) {
            // Length, text, terminator.
            self.mark(at, 4 + n as u64 + 2, named("MINIDUMP_STRING"), name);
        }
    }
    fn context(&mut self, (size, at): (u64, u64), name: String) {
        // Length, and where the flags are that say which machine it is for.
        let (len, flags, machine) = match self.dump.arch {
            Arch::X64 => (1232, 0x30, 0x10_0000),
            Arch::X86 => (716, 0, 0x1_0000),
            Arch::Arm64 => (912, 0, 0x40_0000),
            _ => return,
        };
        // Offset 0 stands for a thread whose registers could not be read. Extended state such
        // as AVX registers may follow the structure.
        if at > 0 && size >= len && self.d.u32(at + flags).is_some_and(|f| f & machine != 0) {
            self.mark(at, len, named("CONTEXT"), name);
        }
    }

    fn file(&mut self) {
        let d = self.d;
        self.mark(0, 32, named("MINIDUMP_HEADER"), "Dump header");
        let dir = d.u32(12).unwrap_or(0) as u64;
        self.table(dir, d.u32(8).unwrap_or(0).min(1024) as u64, 12, "MINIDUMP_DIRECTORY", "Stream directory");
        for &(kind, len, at) in &self.dump.streams {
            let name = stream_name(kind);
            match kind {
                3 => {
                    let (at, n) = list(d, at, len, 48);
                    self.table(at, n, 48, "MINIDUMP_THREAD", name);
                }
                4 => {
                    let (at, n) = list(d, at, len, 108);
                    self.table(at, n, 108, "MINIDUMP_MODULE", name);
                    for i in 0..n {
                        let e = at + i * 108;
                        if let Some(m) = self.dump.modules.get(i as usize) {
                            self.mark(e, 108, named("MINIDUMP_MODULE"), format!("Module {}", m.name));
                        }
                        self.string(d.u32(e + 20).unwrap_or(0) as u64, "Module path");
                        let (size, cv) = (d.u32(e + 76).unwrap_or(0) as u64, d.u32(e + 80).unwrap_or(0) as u64);
                        if size > 24 && d.get(cv, 4) == Some(b"RSDS") {
                            self.mark(cv, size, named("CV_INFO_PDB70"), "PDB reference");
                        }
                    }
                }
                5 => {
                    let (at, n) = list(d, at, len, 16);
                    self.table(at, n, 16, "MINIDUMP_MEMORY_DESCRIPTOR", name);
                }
                6 if len >= 168 => {
                    self.mark(at, 168, named("MINIDUMP_EXCEPTION_STREAM"), "Exception");
                    let ctx = (d.u32(at + 160).unwrap_or(0) as u64, d.u32(at + 164).unwrap_or(0) as u64);
                    self.context(ctx, "Registers at the exception".into());
                }
                7 if len >= 56 => {
                    self.mark(at, 56, named("MINIDUMP_SYSTEM_INFO"), name);
                    self.string(d.u32(at + 24).unwrap_or(0) as u64, "Service pack");
                }
                9 if len >= 16 => {
                    let n = d.u64(at).unwrap_or(0).min((len - 16) / 16);
                    self.table(at + 16, n, 16, "MINIDUMP_MEMORY_DESCRIPTOR64", name);
                }
                12 if len >= 16 && d.u32(at).unwrap_or(0) == 16 => self.mark(at, 16, named("MINIDUMP_HANDLE_DATA_STREAM"), name),
                15 => {
                    // The structure grew with each Windows; its first field is its size.
                    let ty = match len {
                        0..24 => continue,
                        24..44 => "MINIDUMP_MISC_INFO",
                        44..232 => "MINIDUMP_MISC_INFO_2",
                        232..832 => "MINIDUMP_MISC_INFO_3",
                        832..1364 => "MINIDUMP_MISC_INFO_4",
                        _ => "MINIDUMP_MISC_INFO_5",
                    };
                    let size = [24, 44, 232, 832, 1364].into_iter().rfind(|s| *s <= len).unwrap_or(24);
                    self.mark(at, size, named(ty), name);
                }
                16 if len >= 16 => {
                    self.mark(at, 16, named("MINIDUMP_MEMORY_INFO_LIST"), name);
                    if d.u32(at + 4) == Some(48) {
                        let n = d.u64(at + 8).unwrap_or(0).min((len - 16) / 48);
                        self.table(at + d.u32(at).unwrap_or(16) as u64, n, 48, "MINIDUMP_MEMORY_INFO", name);
                    }
                }
                17 if len >= 12 => {
                    self.mark(at, 12, named("MINIDUMP_THREAD_INFO_LIST"), name);
                    if d.u32(at + 4) == Some(64) {
                        let n = (d.u32(at + 8).unwrap_or(0) as u64).min((len - 12) / 64);
                        self.table(at + d.u32(at).unwrap_or(12) as u64, n, 64, "MINIDUMP_THREAD_INFO", name);
                    }
                }
                24 => {
                    let (at, n) = list(d, at, len, 12);
                    self.table(at, n, 12, "MINIDUMP_THREAD_NAME", name);
                }
                _ => {}
            }
        }
        for i in 0..self.dump.threads.len() {
            let t = &self.dump.threads[i];
            self.context(t.context, format!("Registers of thread {:X}", t.id));
        }
    }

    /// Thread and process blocks, and the loader's list of modules.
    fn process(&mut self) -> Option<()> {
        let wide = self.dump.ptr() == 8;
        let w = self.dump.ptr();
        for i in 0..self.dump.threads.len() {
            let (teb, id) = (self.dump.threads[i].teb, self.dump.threads[i].id);
            // It holds its own address, unless memory was damaged.
            if self.word(teb.saturating_add(6 * w)) == Some(teb) {
                self.at_va(teb, if wide { 0x1838 } else { 0x1000 }, "TEB", format!("Thread environment block of {id:X}"));
            }
        }
        let peb = self.dump.threads.iter().find_map(|t| self.word(t.teb.checked_add(12 * w)?))?;
        self.at_va(peb, if wide { 0x7D0 } else { 0x488 }, "PEB", "Process environment block");
        let params = self.word(peb + 4 * w)?;
        let size = self.dump.offset(params + 4).and_then(|o| self.d.u32(o)).unwrap_or(0) as u64;
        // The structure proper, without the strings that `Length` includes.
        self.at_va(params, size.min(if wide { 0x440 } else { 0x2A4 }), "RTL_USER_PROCESS_PARAMETERS", "Process parameters");
        let ldr = self.word(peb + 3 * w)?;
        self.at_va(ldr, if wide { 0x58 } else { 0x30 }, "PEB_LDR_DATA", "Loader data");
        let head = ldr + if wide { 0x10 } else { 0xC };
        let names: HashMap<u64, &str> = self.dump.modules.iter().map(|m| (m.base, &*m.name)).collect();
        let mut entry = self.word(head)?;
        for _ in 0..4096 {
            if entry == head || entry == 0 {
                break;
            }
            let name = self.word(entry.checked_add(6 * w)?).and_then(|b| names.get(&b)).copied().unwrap_or("a module");
            self.at_va(entry, if wide { 0x120 } else { 0xA8 }, "LDR_DATA_TABLE_ENTRY", format!("Loader entry of {name}"))?;
            entry = self.word(entry)?;
        }
        Some(())
    }
}
