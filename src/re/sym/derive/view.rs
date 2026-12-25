//! The file as it sits in memory, and the parts of a PE header the detectors need.
use super::{super::Code, api};
use crate::re::image::{Arch, Image, Symbol, SymbolKind};
use std::{borrow::Cow, collections::HashMap};

/// A mapped piece of the file.
pub struct Part<'a> {
    pub va: u64,
    /// End in memory; past the file's bytes it reads as zero.
    pub end: u64,
    pub off: u64,
    pub data: Cow<'a, [u8]>,
    pub exec: bool,
    pub write: bool,
}

impl Part<'_> {
    pub fn file_end(&self) -> u64 {
        self.va + self.data.len() as u64
    }
}

pub struct View<'a> {
    pub image: Option<&'a Image>,
    pub arch: Arch,
    pub ptr: usize,
    pub base: u64,
    pub pe: bool,
    /// By address, not overlapping.
    pub parts: Vec<Part<'a>>,
}

/// Hostile files can map the same bytes thousands of times, or claim to be enormous.
const MAX_BYTES: u64 = 1 << 30;
/// Nothing is this close to the end of the address space, so that adding any 32-bit offset
/// to an address in the image cannot overflow.
const TOP: u64 = u64::MAX - (1 << 34);

impl<'a> View<'a> {
    pub fn new(code: &Code<'a>) -> Option<Self> {
        let image = code.image?;
        let arch = if code.arch == Arch::Other { image.arch } else { code.arch };
        if image.big_endian || image.base > TOP {
            return None;
        }
        let mut list: Vec<_> = image.sections.iter().filter(|s| s.va != 0 && s.size.max(s.vsize) > 0).collect();
        list.sort_by_key(|s| s.va);
        let mut parts: Vec<Part> = vec![];
        let (mut files, mut total): (Vec<(u64, u64)>, u64) = (vec![], 0);
        for s in list.into_iter().take(4096) {
            let Some(end) = s.va.checked_add(s.vsize.max(1)).filter(|&e| e <= TOP) else { continue };
            // ELF gives thread-local and note sections addresses that repeat others.
            if parts.last().is_some_and(|p| p.end > s.va) {
                continue;
            }
            let size = s.size.min(s.vsize);
            let from = (s.offset, s.offset.saturating_add(size));
            let again = size > 0 && files.iter().any(|f| f.0 < from.1 && from.0 < f.1);
            total = total.saturating_add(size);
            let data = if again || total > MAX_BYTES { Cow::Borrowed(&[][..]) } else { code.snap.slice(from.0..from.1) };
            files.push(from);
            parts.push(Part { va: s.va, end, off: s.offset, data, exec: s.exec, write: s.write });
        }
        Some(Self { image: Some(image), arch, ptr: arch.ptr_size(), base: image.base, pe: image.format.starts_with("PE"), parts })
    }

    /// Bytes that belong to no known format, taken as code at address 0.
    pub fn raw(code: &Code<'a>, arch: Arch) -> Self {
        let data = code.snap.all();
        let part = Part { va: 0, end: data.len() as u64, off: 0, data, exec: true, write: true };
        Self { image: None, arch, ptr: arch.ptr_size(), base: 0, pe: true, parts: vec![part] }
    }

    pub fn part(&self, va: u64) -> Option<&Part<'a>> {
        let p = &self.parts[self.parts.partition_point(|p| p.va <= va).checked_sub(1)?];
        (va < p.end).then_some(p)
    }

    /// Everything from `va` to the end of its section's bytes in the file.
    pub fn tail(&self, va: u64) -> Option<&[u8]> {
        let p = self.part(va)?;
        p.data.get((va - p.va) as usize..).filter(|b| !b.is_empty())
    }

    pub fn bytes(&self, va: u64, n: usize) -> Option<&[u8]> {
        self.tail(va)?.get(..n)
    }

    pub fn u16(&self, va: u64) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(va, 2)?.try_into().ok()?))
    }
    pub fn u32(&self, va: u64) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(va, 4)?.try_into().ok()?))
    }
    pub fn word(&self, va: u64) -> Option<u64> {
        self.bytes(va, self.ptr).map(|b| word(b, self.ptr))
    }
    /// The address a 32-bit offset from the image base stands for.
    pub fn rva(&self, va: u64) -> Option<u64> {
        self.u32(va).filter(|&v| v != 0).map(|v| self.base.wrapping_add(v as u64))
    }

    pub fn off(&self, va: u64) -> Option<u64> {
        let p = self.part(va)?;
        (va < p.file_end()).then_some(p.off + (va - p.va))
    }

    pub fn is_code(&self, va: u64) -> bool {
        self.part(va).is_some_and(|p| p.exec && va < p.file_end())
    }
    pub fn is_data(&self, va: u64) -> bool {
        self.part(va).is_some_and(|p| !p.exec && va >= self.base + 0x40)
    }

    /// Whether `va` can hold constants. The linker often puts those of 32-bit programs
    /// among the code.
    pub fn is_constant(&self, va: u64) -> bool {
        self.part(va).is_some_and(|p| (!p.exec || self.arch == Arch::X86) && !p.write && va < p.file_end() && va >= self.base + 0x40)
    }

    /// NUL-terminated printable text of 1 to `max` bytes.
    pub fn text(&self, va: u64, max: usize) -> Option<&str> {
        let b = self.tail(va)?;
        let n = memchr::memchr(0, &b[..b.len().min(max + 1)])?;
        let s = std::str::from_utf8(&b[..n]).ok()?;
        (n > 0 && !s.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))).then_some(s)
    }

    pub fn wide(&self, va: u64, max: usize) -> Option<String> {
        let b = self.tail(va)?;
        let u: Vec<u16> = b.chunks_exact(2).take(max + 1).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        let s = String::from_utf16(&u).ok()?;
        (!u.is_empty() && u.len() <= max && !s.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))).then_some(s)
    }
}

/// A name for a function imported by number.
pub fn ordinal(dll: &str, n: u16) -> String {
    let stem = dll.rsplit_once('.').map_or(dll, |d| d.0);
    api::by_number(&stem.to_lowercase(), n).map_or_else(|| format!("{stem}_{n}"), str::to_string)
}

pub fn word(b: &[u8], ptr: usize) -> u64 {
    if ptr == 8 { u64::from_le_bytes(b[..8].try_into().unwrap()) } else { u32::from_le_bytes(b[..4].try_into().unwrap()) as u64 }
}

/// A function the exception tables describe, or a detached piece of one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span {
    pub start: u64,
    pub end: u64,
    /// Continues another function: not a place anyone calls.
    pub piece: bool,
}

/// What PE data directories say about names and code.
#[derive(Default)]
pub struct Headers {
    /// Sorted, not overlapping.
    pub spans: Vec<Span>,
    /// Delay-loaded imports: slot, name, library.
    pub delayed: Vec<Symbol>,
    /// Exact names for addresses the headers point at.
    pub names: Vec<(u64, &'static str, &'static str)>,
    pub tls_callbacks: Vec<u64>,
    /// Functions listed as valid targets of indirect calls, and exception handlers.
    pub targets: Vec<u64>,
    pub cookie: Option<u64>,
}

impl Headers {
    pub fn read(view: &View) -> Self {
        let mut h = Self::default();
        if view.image.is_some() && view.pe {
            h.pe(view);
        }
        h
    }

    fn pe(&mut self, view: &View) -> Option<()> {
        let nt = view.base + view.u32(view.base + 0x3C)? as u64;
        let plus = view.u16(nt + 24)? == 0x20B;
        let count = view.u32(nt + if plus { 132 } else { 116 })?;
        let dir = |i: u32| -> Option<(u64, u64)> {
            let at = nt + if plus { 136 } else { 120 } + i as u64 * 8;
            let r = (view.rva(at)?, view.u32(at + 4)? as u64);
            (i < count && r.1 > 0).then_some(r)
        };
        if let Some((va, size)) = dir(3) {
            self.exceptions(view, va, size);
        }
        if let Some((va, _)) = dir(9) {
            self.tls(view, va);
        }
        if let Some((va, _)) = dir(10) {
            self.load_config(view, va);
        }
        if let Some((va, size)) = dir(13) {
            self.delay(view, va, size);
        }
        Some(())
    }

    fn exceptions(&mut self, view: &View, va: u64, size: u64) {
        let step = match view.arch {
            Arch::X64 => 12,
            Arch::Arm64 => 8,
            _ => return,
        };
        let Some(t) = view.tail(va) else { return };
        let t = &t[..t.len().min(size as usize)];
        for e in t.chunks_exact(step) {
            let f = |i: usize| u32::from_le_bytes(e[i * 4..i * 4 + 4].try_into().unwrap());
            let start = view.base + f(0) as u64;
            let (end, piece) = if step == 12 {
                let flags = view.bytes(view.base + (f(2) & !3) as u64, 1).map_or(0, |b| b[0] >> 3);
                (view.base + f(1) as u64, flags & 4 != 0)
            } else if f(1) & 3 == 0 {
                (start + view.u32(view.base + f(1) as u64).map_or(0, |x| (x & 0x3FFFF) as u64 * 4), false)
            } else {
                // Packed form; value 2 marks a fragment without a prologue.
                (start + (f(1) >> 2 & 0x7FF) as u64 * 4, f(1) & 3 == 2)
            };
            if start < end && view.is_code(start) && view.is_code(end - 1) {
                self.spans.push(Span { start, end, piece });
            }
        }
        self.spans.sort_by_key(|s| s.start);
        let mut last = 0;
        self.spans.retain(|s| {
            let ok = s.start >= last;
            if ok {
                last = s.end;
            }
            ok
        });
    }

    fn tls(&mut self, view: &View, va: u64) -> Option<()> {
        let p = view.ptr as u64;
        if let Some(i) = view.word(va + 2 * p).filter(|&i| view.is_data(i)) {
            self.names.push((i, "_tls_index", "TLS directory"));
        }
        let list = view.word(va + 3 * p).filter(|&l| view.is_data(l) || view.is_constant(l))?;
        for k in 0..64 {
            let f = view.word(list + k * p).filter(|&f| view.is_code(f))?;
            self.tls_callbacks.push(f);
        }
        None
    }

    fn load_config(&mut self, view: &View, va: u64) -> Option<()> {
        let size = view.u32(va)? as u64;
        let wide = view.ptr == 8;
        let field = |x64: u64, x86: u64| {
            let at = if wide { x64 } else { x86 };
            view.word(va + at).filter(|_| at > 0 && at + view.ptr as u64 <= size)
        };
        self.names.push((va, "_load_config_used", "Load configuration directory"));
        self.cookie = field(0x58, 0x3C).filter(|&c| view.is_data(c));
        self.names.extend(self.cookie.map(|c| (c, "__security_cookie", "Load configuration directory")));
        for (x64, x86, name) in [
            (0x70, 0x48, "__guard_check_icall_fptr"),
            (0x78, 0x4C, "__guard_dispatch_icall_fptr"),
            (0x118, 0, "__guard_xfg_check_icall_fptr"),
            (0x120, 0, "__guard_xfg_dispatch_icall_fptr"),
            (0x128, 0, "__guard_xfg_table_dispatch_icall_fptr"),
            (0x130, 0, "__castguard_check_failure_os_handled_fptr"),
            (0x138, 0, "__guard_memcpy_fptr"),
        ] {
            self.names.extend(field(x64, x86).filter(|&v| view.is_data(v)).map(|v| (v, name, "Load configuration directory")));
        }
        // Exception handlers of x86 code, then control flow guard's list of functions.
        let flags = field(0x90, 0x58).unwrap_or(0) as u32;
        let extra = 4 + (flags >> 28) as u64;
        for (table, count, step) in [(field(0, 0x40), field(0, 0x44), 4), (field(0x80, 0x50), field(0x88, 0x54), extra)] {
            let (Some(t), Some(n)) = (table, count) else { continue };
            let Some(b) = view.tail(t) else { continue };
            let rvas = b.chunks_exact(step as usize).take(n.min(1 << 20) as usize);
            self.targets.extend(rvas.map(|e| view.base + u32::from_le_bytes(e[..4].try_into().unwrap()) as u64).filter(|&f| view.is_code(f)));
        }
        Some(())
    }

    fn delay(&mut self, view: &View, va: u64, size: u64) {
        let p = view.ptr as u64;
        for i in 0..(size / 32).min(1024) {
            let d = va + i * 32;
            // Bit 0: fields are offsets from the image base. Visual C++ 6 stored addresses.
            let Some(flags) = view.u32(d) else { return };
            let field = |k: u64| if flags & 1 == 1 { view.rva(d + k) } else { view.u32(d + k).map(|v| v as u64).filter(|&v| v != 0) };
            let (Some(dll), Some(slots), Some(names)) = (field(4), field(12), field(16)) else { return };
            let Some(dll) = view.text(dll, 260) else { continue };
            for k in 0..1 << 14 {
                if self.delayed.len() >= 1 << 16 {
                    return;
                }
                let Some(n) = view.word(names + k * p).filter(|&n| n != 0) else { break };
                let name = if n >> (p * 8 - 1) != 0 {
                    ordinal(dll, n as u16)
                } else {
                    let at = if flags & 1 == 1 { view.base.wrapping_add(n) } else { n };
                    let Some(s) = view.text(at.wrapping_add(2), 512) else { break };
                    s.to_string()
                };
                self.delayed.push(Symbol { name, kind: SymbolKind::Import, va: slots + k * p, detail: format!("{dll} (loaded on first use)"), size: p as u32, ..Default::default() });
            }
        }
    }

    pub fn span_at(&self, va: u64) -> Option<&Span> {
        let s = &self.spans[self.spans.partition_point(|s| s.start <= va).checked_sub(1)?];
        (va < s.end).then_some(s)
    }
}

/// Names found so far. The first detector to name an address wins, so run the surest first.
pub struct Names<'a> {
    pub list: Vec<Symbol>,
    at: HashMap<u64, u32>,
    /// Names from the file or its debug information.
    taken: HashMap<u64, &'a str>,
}

const MAX_NAMES: usize = 1 << 20;

impl<'a> Names<'a> {
    pub fn new(view: &View<'a>) -> Self {
        let taken = view.image.iter().flat_map(|i| &i.symbols).filter(|s| s.va != 0).map(|s| (s.va, s.name.as_str())).collect();
        Self { list: vec![], at: HashMap::new(), taken }
    }

    pub fn add(&mut self, va: u64, name: impl Into<String>, detail: impl Into<String>) {
        self.push(Symbol { va, name: name.into(), detail: detail.into(), ..Default::default() });
    }

    pub fn push(&mut self, mut s: Symbol) {
        if s.va == 0 || s.name.is_empty() || self.known(s.va) || self.list.len() >= MAX_NAMES {
            return;
        }
        if s.name.len() > 1024 || s.name.contains(char::is_control) {
            s.name = s.name.chars().filter(|c| !c.is_control()).take(1000).collect();
        }
        if s.raw.is_none()
            && s.name.starts_with(['?', '_'])
            && let Some(plain) = super::super::debug::demangle(&s.name)
        {
            s.raw = Some(std::mem::replace(&mut s.name, plain).into());
        }
        s.source = super::super::Source::Derived;
        self.at.insert(s.va, self.list.len() as u32);
        self.list.push(s);
    }

    pub fn known(&self, va: u64) -> bool {
        self.taken.contains_key(&va) || self.at.contains_key(&va)
    }
    pub fn name(&self, va: u64) -> Option<&str> {
        self.taken.get(&va).copied().or_else(|| self.at.get(&va).map(|&i| self.list[i as usize].name.as_str()))
    }
}
