//! Walks a PE file's structures. Nothing in the file is trusted: each offset and count is
//! checked against the bytes there are, and what does not fit is skipped.
use super::*;
use crate::re::{image::Arch, links::module};
use std::{borrow::Cow, collections::HashSet};

/// Marks per kind of table; real files stay far below.
const MANY: usize = 1 << 17;

/// How relative addresses lead to bytes.
enum Map<'a> {
    /// A file: section address, its size in the file, and offset.
    File(Vec<(u64, u64, u64)>),
    /// Mapped in a dump.
    Memory(&'a Image),
}

struct Pe<'a> {
    snap: &'a Snapshot,
    map: Map<'a>,
    /// File offset of the MZ header.
    start: u64,
    base: u64,
    wide: bool,
    machine: u16,
    /// The loader has been here: imports are addresses, and what it discards is gone.
    loaded: bool,
    out: Vec<Mark>,
    token: &'a Token,
}

/// Marks of the PE file at `start`.
pub fn file(snap: &Snapshot, start: u64, token: &Token) -> Vec<Mark> {
    walk(snap, start, None, token)
}

/// Marks of a module mapped at `base` in a memory dump.
pub(in crate::re) fn module(snap: &Snapshot, image: &Image, base: u64, token: &Token) -> Vec<Mark> {
    image.va_to_offset(base).map_or(vec![], |o| walk(snap, o, Some((image, base)), token))
}

/// Executables that begin in `range` and that `known` does not cover yet.
pub fn embedded(env: &Env, range: Range<u64>, known: &Marks, token: &Token) -> Vec<Mark> {
    let snap = env.snap;
    let memory = env.image.is_some_and(Image::is_memory);
    let starts: Vec<u64> = match env.image {
        // Only those that offsets can be followed in.
        Some(i) if !memory => i.programs.iter().map(|p| p.0.start).filter(|s| range.contains(s)).collect(),
        _ => memchr::memmem::find_iter(&snap.slice(range.start..range.end + 1), b"MZ").map(|i| range.start + i as u64).collect(),
    };
    let mut out = vec![];
    for at in starts {
        let seen = known.at(at).iter().any(|m| m.range.start == at && m.name == "DOS header");
        if seen || module::nt_headers(&snap.slice(at..at.saturating_add(0x2000).min(snap.len()))).is_none_or(|nt| nt < 0x40) || token.cancelled() {
            continue;
        }
        // One mapped by hand or unpacked in memory, or a whole file kept there.
        let here = env.image.filter(|_| memory && module::mapped(snap, at) != Some(false)).and_then(|i| i.offset_to_va(at).map(|va| (i, va)));
        let marks = here.map_or_else(|| file(snap, at, token), |(i, va)| self::module(snap, i, va, token));
        let name = format!("embedded executable at {at:X}");
        out.extend(marks.into_iter().map(|m| Mark { origin: Origin::Guess, confidence: 0.98, why: format!("Follows from the headers of the {name}"), ..m }));
    }
    out
}

fn walk(snap: &Snapshot, start: u64, memory: Option<(&Image, u64)>, token: &Token) -> Vec<Mark> {
    let map = memory.map_or(Map::File(vec![]), |m| Map::Memory(m.0));
    let mut p = Pe { snap, map, start, base: memory.map_or(0, |m| m.1), wide: false, machine: 0, loaded: memory.is_some(), out: vec![], token };
    p.headers();
    p.out
}

/// Marks of modules that lost their headers, from the directories found in them.
pub fn tables(snap: &Snapshot, image: &Image, token: &Token) -> Vec<Mark> {
    let wide = image.arch == Arch::X64;
    let mut p = Pe { snap, map: Map::Memory(image), start: 0, base: image.base, wide, machine: if wide { 0x8664 } else { 0x14C }, loaded: image.is_memory(), out: vec![], token };
    for r in &image.regions {
        let step = match r.name.as_str() {
            "Import directory" => Pe::imports,
            "Export directory" => Pe::exports,
            "Resource directory" => Pe::resources,
            "Exception directory" => Pe::unwind,
            _ => continue,
        };
        if let Some(va) = image.offset_to_va(r.range.start)
            && let Some(m) = image.module_of(va)
        {
            p.base = m.range.start;
            step(&mut p, va - m.range.start, r.range.end - r.range.start);
        }
    }
    p.out
}

fn printable_name(b: &[u8]) -> Option<String> {
    (!b.is_empty() && b.iter().all(|c| (0x20..0x7F).contains(c))).then(|| b.iter().map(|&c| c as char).collect())
}

impl<'a> Pe<'a> {
    fn bytes(&self, at: u64, len: u64) -> Cow<'a, [u8]> {
        if at >= self.snap.len() { Cow::Borrowed(&[]) } else { self.snap.slice(at..at.saturating_add(len)) }
    }
    fn u16(&self, at: u64) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(at, 2).as_ref().try_into().ok()?))
    }
    fn u32(&self, at: u64) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(at, 4).as_ref().try_into().ok()?))
    }
    fn u64(&self, at: u64) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(at, 8).as_ref().try_into().ok()?))
    }
    fn word(&self, at: u64) -> Option<u64> {
        if self.wide { self.u64(at) } else { self.u32(at).map(u64::from) }
    }
    fn w(&self) -> u64 {
        if self.wide { 8 } else { 4 }
    }

    /// File offset of `rva` and how many bytes follow it without a break.
    fn find(&self, rva: u64) -> Option<(u64, u64)> {
        let (at, room) = match &self.map {
            Map::File(s) => {
                let s = s.iter().find(|s| rva >= s.0 && rva - s.0 < s.1)?;
                (self.start.checked_add(s.2 + (rva - s.0))?, s.1 - (rva - s.0))
            }
            Map::Memory(i) => {
                let va = self.base.checked_add(rva)?;
                let s = i.section_of(va)?;
                (s.offset + (va - s.va), s.size.checked_sub(va - s.va)?)
            }
        };
        let room = room.min(self.snap.len().checked_sub(at)?);
        (room > 0).then_some((at, room))
    }
    /// File offset of `rva` if `len` bytes are there.
    fn off(&self, rva: u64, len: u64) -> Option<u64> {
        self.find(rva).filter(|f| rva > 0 && len > 0 && f.1 >= len).map(|f| f.0)
    }
    fn rva(&self, va: u64) -> Option<u64> {
        va.checked_sub(self.base).filter(|r| *r > 0 && *r <= u32::MAX as u64)
    }
    /// Text at `rva` and its offset.
    fn name(&self, rva: u64) -> Option<(u64, String)> {
        let (at, room) = self.find(rva)?;
        let b = self.bytes(at, room.min(4096));
        let n = memchr::memchr(0, &b)?;
        printable_name(&b[..n]).map(|s| (at, s))
    }

    fn mark(&mut self, at: u64, len: u64, ty: Type, name: impl Into<String>) {
        if len > 0 && at.checked_add(len).is_some_and(|e| e <= self.snap.len()) {
            self.out.push(known(at..at + len, ty, name));
        }
    }
    /// Marks `n` elements at `rva`. Returns where, if they are all there.
    fn table(&mut self, rva: u64, n: u64, size: u64, ty: Type, name: impl Into<String>) -> Option<u64> {
        let at = self.off(rva, n.checked_mul(size)?)?;
        self.mark(at, n * size, if n == 1 { ty } else { array(ty, n) }, name);
        Some(at)
    }
    fn string(&mut self, at: u64, s: &str, name: &str) {
        self.mark(at, s.len() as u64 + 1, array(Type::Prim(Prim::Char(1)), s.len() as u64 + 1), name);
    }

    fn headers(&mut self) -> Option<()> {
        let s = self.start;
        let nt = s + self.u32(s + 0x3C)? as u64;
        // The two letters at the start may have been wiped.
        if *self.bytes(nt, 4) != *b"PE\0\0" {
            return None;
        }
        self.machine = self.u16(nt + 4)?;
        let (count, opt) = (self.u16(nt + 6)? as u64, self.u16(nt + 20)? as u64);
        let magic = self.u16(nt + 24)?;
        self.wide = magic == 0x20B;
        if nt >= s + 64 {
            self.mark(s, 64, named("IMAGE_DOS_HEADER"), "DOS header");
            if nt > s + 64 {
                self.rich(s + 64, nt);
            }
        }
        let full = if self.wide { 240 } else { 224 };
        let table = nt + 24 + opt;
        if magic == 0x10B || magic == 0x20B {
            let ty = if self.wide { "IMAGE_NT_HEADERS64" } else { "IMAGE_NT_HEADERS32" };
            self.mark(nt, 24 + opt.min(full), named(ty), "NT headers");
        } else {
            self.mark(nt + 4, 20, named("IMAGE_FILE_HEADER"), "File header");
            return None;
        }
        if count > 1 {
            self.mark(table, count * 40, array(named("IMAGE_SECTION_HEADER"), count), "Section headers");
        }
        let mut sections = vec![];
        for i in 0..count {
            let at = table + i * 40;
            let b = self.bytes(at, 40);
            if b.len() < 40 {
                break;
            }
            let f = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as u64;
            let n = b[..8].iter().position(|&c| c == 0).unwrap_or(8);
            let name = String::from_utf8_lossy(&b[..n]).into_owned();
            let (vsize, rva, size, raw) = (f(8), f(12), f(16), f(20));
            // Beyond the virtual size the file holds padding, which is not mapped.
            sections.push((rva, if vsize == 0 { size } else { size.min(vsize.next_multiple_of(0x1000)) }, raw));
            self.mark(at, 40, named("IMAGE_SECTION_HEADER"), format!("Section header {name}"));
        }
        let o = nt + 24;
        if !self.loaded {
            self.base = if self.wide { self.u64(o + 24)? } else { self.u32(o + 28)? as u64 };
            let headers = self.u32(o + 60)? as u64;
            sections.push((0, headers, 0));
            if module::mapped(self.snap, s) == Some(true) {
                // A module saved as it was in memory.
                sections.iter_mut().for_each(|s| s.2 = s.0);
            }
            self.map = Map::File(sections);
        }
        let symbols = (self.u32(nt + 12)? as u64, self.u32(nt + 16)? as u64);
        if symbols.0 > 0 && symbols.1 > 0 && !self.loaded {
            self.mark(s + symbols.0, symbols.1 * 18, array(named("IMAGE_SYMBOL"), symbols.1), "COFF symbol table");
            let strings = s + symbols.0 + symbols.1 * 18;
            let n = self.u32(strings).unwrap_or(0) as u64;
            self.mark(strings, n, array(Type::Prim(Prim::Char(1)), n), "COFF string table");
        }
        let dirs = o + if self.wide { 112 } else { 96 };
        let have = self.u32(dirs - 4)?.min(16) as u64;
        let steps: [(u64, fn(&mut Self, u64, u64) -> Option<()>); 13] = [
            (1, Self::imports),
            (0, Self::exports),
            (13, Self::delayed),
            (2, Self::resources),
            (3, Self::unwind),
            (4, Self::certificates),
            (5, Self::relocations),
            (6, Self::debug),
            (9, Self::tls),
            (10, Self::load_config),
            (11, Self::bound),
            (12, Self::address_table),
            (14, Self::clr),
        ];
        for (i, step) in steps {
            let at = dirs + i * 8;
            let room = nt + 24 + opt;
            if i < have && at + 8 <= room && !self.token.cancelled() {
                let (rva, size) = (self.u32(at)? as u64, self.u32(at + 4)? as u64);
                if rva != 0 {
                    step(self, rva, size);
                }
            }
        }
        Some(())
    }

    /// The DOS program, and the linker's encoded list of build tools behind it.
    fn rich(&mut self, from: u64, to: u64) {
        let b = self.bytes(from, (to - from).min(0x1000));
        let mut stub = to;
        if let Some(r) = memchr::memmem::rfind(&b, b"Rich")
            && let Some(key) = b.get(r + 4..r + 8)
        {
            let begin = (0..r / 4).map(|i| r - 4 - i * 4).find(|&i| b[i..i + 4].iter().zip(key).map(|(x, k)| x ^ k).eq(*b"DanS"));
            if let Some(i) = begin {
                stub = from + i as u64;
                let n = (r + 8 - i) as u64;
                self.mark(stub, n, array(Type::Prim(Prim::Hex(4)), n / 4), "Rich header (build tools, XORed with its last value)");
            }
        }
        let len = stub - from;
        self.mark(from, len, array(Type::Prim(Prim::Hex(1)), len), "DOS stub");
    }

    /// One table of thunks: lookups or addresses. Returns the number of entries before the empty one.
    fn thunks(&mut self, rva: u64, dll: &str, what: &str, bound: bool, names: Option<&mut HashSet<u64>>) -> Option<u64> {
        let w = self.w();
        let (at, room) = self.find(rva)?;
        let b = self.bytes(at, room.min(MANY as u64 * w));
        let value = |c: &[u8]| c.iter().rev().fold(0u64, |v, &x| v << 8 | x as u64);
        let all: Vec<u64> = b.chunks_exact(w as usize).map(value).take_while(|v| *v != 0).collect();
        let n = all.len() as u64;
        let whole = (n + 1).min(b.len() as u64 / w);
        let ty = if bound { Type::Pointer(Box::new(Type::Function)) } else { named(if self.wide { "IMAGE_THUNK_DATA64" } else { "IMAGE_THUNK_DATA32" }) };
        self.mark(at, whole * w, array(ty, whole), format!("{what}, {dll}"));
        if let Some(seen) = names {
            let by_name = named("IMAGE_IMPORT_BY_NAME");
            // The top bit means "by ordinal".
            for v in all.into_iter().filter(|v| v >> (w * 8 - 1) == 0) {
                if seen.len() < MANY && seen.insert(v)
                    && let Some((at, s)) = self.name(v + 2)
                    && at >= 2
                {
                    // Hint, name, terminator.
                    self.mark(at - 2, s.len() as u64 + 3, by_name.clone(), format!("Import {s}"));
                }
            }
        }
        Some(n)
    }

    fn imports(&mut self, rva: u64, _: u64) -> Option<()> {
        let (at, room) = self.find(rva)?;
        let mut seen = HashSet::new();
        let mut dlls = HashSet::new();
        let mut n = 0;
        while n < 4096 && (n + 1) * 20 <= room {
            let f = |i: u64| self.u32(at + n * 20 + i * 4).unwrap_or(0) as u64;
            let (look, stamp, name, iat) = (f(0), f(1), f(3), f(4));
            if name == 0 || iat == 0 {
                n += 1;
                break;
            }
            let dll = self.name(name);
            let label = dll.as_ref().map_or("?", |d| &d.1).to_string();
            self.mark(at + n * 20, 20, named("IMAGE_IMPORT_DESCRIPTOR"), format!("Imports from {label}"));
            if let Some((o, s)) = dll
                && dlls.insert(o)
            {
                self.string(o, &s, "Imported DLL");
            }
            let first = |rva| self.find(rva).and_then(|(at, _)| self.word(at));
            // Until the loader has been there, both tables hold the same.
            let bound = if look == 0 { self.loaded } else { stamp != 0 || first(look) != first(iat) };
            let detail = !self.loaded;
            if look != 0 && look != iat {
                self.thunks(look, &label, "Import lookup table", false, detail.then_some(&mut seen));
                self.thunks(iat, &label, "Import address table", bound, None);
            } else {
                self.thunks(iat, &label, "Import address table", bound, (detail && !bound).then_some(&mut seen));
            }
            n += 1;
        }
        if n > 1 {
            self.mark(at, n * 20, array(named("IMAGE_IMPORT_DESCRIPTOR"), n), "Import directory");
        }
        Some(())
    }

    fn delayed(&mut self, rva: u64, _: u64) -> Option<()> {
        let (at, room) = self.find(rva)?;
        let mut seen = HashSet::new();
        let mut n = 0;
        while n < 4096 && (n + 1) * 32 <= room {
            let f = |i: u64| self.u32(at + n * 32 + i * 4).unwrap_or(0) as u64;
            let (relative, name, handle, iat, look, unload) = (f(0) & 1 != 0, f(1), f(2), f(3), f(4), f(6));
            if name == 0 {
                n += 1;
                break;
            }
            // Old linkers stored addresses here.
            let rel = |v: u64| if relative { v } else { v.saturating_sub(self.base) };
            let (name, handle, iat, look, unload) = (rel(name), rel(handle), rel(iat), rel(look), rel(unload));
            let dll = self.name(name);
            let label = dll.as_ref().map_or("?", |d| &d.1).to_string();
            self.mark(at + n * 32, 32, named("IMAGE_DELAYLOAD_DESCRIPTOR"), format!("Delayed imports from {label}"));
            if let Some((o, s)) = dll {
                self.string(o, &s, "Delay-loaded DLL");
            }
            let detail = !self.loaded && relative;
            let count = self.thunks(look, &label, "Delay import name table", false, detail.then_some(&mut seen));
            let w = self.w();
            let pointer = Type::Pointer(Box::new(Type::Function));
            if let Some(c) = count.filter(|c| *c > 0) {
                self.table(iat, c, w, pointer.clone(), format!("Delay import address table, {label}"));
                if unload > 0 && unload != iat {
                    self.table(unload, c, w, pointer, format!("Delay import unload table, {label}"));
                }
            }
            if handle > 0 {
                self.table(handle, 1, w, Type::Prim(Prim::Hex(w as u8)), format!("Module handle of {label}"));
            }
            n += 1;
        }
        if n > 1 {
            self.mark(at, n * 32, array(named("IMAGE_DELAYLOAD_DESCRIPTOR"), n), "Delay import directory");
        }
        Some(())
    }

    fn exports(&mut self, rva: u64, _: u64) -> Option<()> {
        let at = self.off(rva, 40)?;
        let f = |i: u64| self.u32(at + i * 4).unwrap_or(0) as u64;
        let (name, funcs, names, eat, table, ords) = (f(3), f(5), f(6), f(7), f(8), f(9));
        self.mark(at, 40, named("IMAGE_EXPORT_DIRECTORY"), "Export directory");
        if let Some((o, s)) = self.name(name) {
            self.string(o, &s, "Exported DLL name");
        }
        self.table(eat, funcs, 4, Type::rva(Type::Function), "Export address table");
        self.table(ords, names, 2, Type::Prim(Prim::Int(2, false)), "Export ordinal table");
        let list = self.table(table, names, 4, Type::rva(Type::text(1)), "Export name table")?;
        if !self.loaded {
            for i in 0..names.min(MANY as u64) {
                if let Some((o, s)) = self.u32(list + i * 4).and_then(|r| self.name(r as u64)) {
                    self.string(o, &s, "Export name");
                }
            }
        }
        Some(())
    }

    fn relocations(&mut self, rva: u64, size: u64) -> Option<()> {
        let (at, room) = self.find(rva)?;
        let end = size.min(room);
        let ty = named("IMAGE_BASE_RELOCATION");
        let mut i = 0;
        // Loaders discard these after use, so in a dump they are gone or stale.
        while i + 8 <= end && !self.loaded {
            let (page, len) = (self.u32(at + i)?, self.u32(at + i + 4)? as u64);
            if len < 8 || len > end - i {
                break;
            }
            self.mark(at + i, len, ty.clone(), format!("Relocations for page {page:X}"));
            let n = (len - 8) / 2;
            self.mark(at + i + 8, n * 2, array(Type::Prim(Prim::Hex(2)), n), "Relocation entries");
            i += len.next_multiple_of(4);
        }
        Some(())
    }

    fn resources(&mut self, root: u64, _: u64) -> Option<()> {
        let mut seen = HashSet::new();
        let mut todo = vec![(0u64, 0usize, String::new())];
        while let Some((rel, depth, path)) = todo.pop() {
            if seen.len() > MANY || !seen.insert(rel) || self.token.cancelled() {
                continue;
            }
            let Some(at) = self.off(root + rel, 16) else { continue };
            let n = self.u16(at + 12)? as u64 + self.u16(at + 14)? as u64;
            if n > 0x4000 || self.off(root + rel, 16 + n * 8).is_none() {
                continue;
            }
            let what = if path.is_empty() { "Resource directory".to_string() } else { format!("Resource directory, {path}") };
            self.mark(at, 16, named("IMAGE_RESOURCE_DIRECTORY"), what);
            self.mark(at + 16, n * 8, if n == 1 { named("IMAGE_RESOURCE_DIRECTORY_ENTRY") } else { array(named("IMAGE_RESOURCE_DIRECTORY_ENTRY"), n) }, "Resource entries");
            for i in 0..n {
                let (id, to) = (self.u32(at + 16 + i * 8)? as u64, self.u32(at + 20 + i * 8)? as u64);
                let label = if id >> 31 == 1 {
                    let text = self.off(root + (id & 0x7FFF_FFFF), 2).and_then(|o| {
                        let len = self.u16(o)? as u64;
                        let b = self.bytes(o + 2, len * 2);
                        let s = String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
                        if seen.insert(1 << 40 | id) {
                            self.mark(o, 2 + len * 2, named("IMAGE_RESOURCE_DIR_STRING_U"), "Resource name");
                        }
                        Some(s)
                    });
                    text.unwrap_or_default()
                } else if depth == 0 {
                    resource_type(id).map_or_else(|| format!("type {id}"), str::to_string)
                } else if depth == 2 {
                    format!("language {id}")
                } else {
                    id.to_string()
                };
                let path = if path.is_empty() { label } else { format!("{path} {label}") };
                if to >> 31 == 1 {
                    if depth < 3 {
                        todo.push((to & 0x7FFF_FFFF, depth + 1, path));
                    }
                } else if seen.insert(1 << 41 | to)
                    && let Some(e) = self.off(root + to, 16)
                {
                    self.mark(e, 16, named("IMAGE_RESOURCE_DATA_ENTRY"), format!("Resource entry, {path}"));
                    let (rva, len) = (self.u32(e)? as u64, self.u32(e + 4)? as u64);
                    if let Some(d) = self.off(rva, len)
                        && seen.insert(1 << 42 | rva)
                    {
                        self.resource(d, len, &path);
                    }
                }
            }
        }
        Some(())
    }

    fn resource(&mut self, at: u64, len: u64, path: &str) {
        let text = path.starts_with("Manifest") || path.starts_with("HTML");
        let ty = array(Type::Prim(if text { Prim::Char(1) } else { Prim::Hex(1) }), len);
        self.mark(at, len, ty, format!("Resource, {path}"));
        if path.starts_with("Version")
            && let Some(i) = memchr::memmem::find(&self.bytes(at, len.min(256)), &0xFEEF_04BDu32.to_le_bytes())
            && i as u64 + 52 <= len
        {
            self.mark(at + i as u64, 52, named("VS_FIXEDFILEINFO"), "File version");
        }
        if (path.starts_with("Icon ") || path.starts_with("Bitmap") || path.starts_with("Cursor ")) && len >= 44 {
            let skip = if path.starts_with("Cursor") { 4 } else { 0 };
            if self.u32(at + skip) == Some(40) {
                self.mark(at + skip, 40, named("BITMAPINFOHEADER"), "Image header");
            }
        }
        if path.starts_with("Icon group") || path.starts_with("Cursor group") {
            let n = self.u16(at + 4).unwrap_or(0) as u64;
            if n > 0 && 6 + n * 14 <= len {
                self.mark(at, 6, named("GRPICONDIR"), "Icon list");
                let one = named("GRPICONDIRENTRY");
                self.mark(at + 6, n * 14, if n == 1 { one } else { array(one, n) }, "Icon sizes");
            }
        }
    }

    fn unwind(&mut self, rva: u64, size: u64) -> Option<()> {
        // ARM pack a function into 8 bytes, x64 into 12. Itanium and x86 have none.
        let (ty, each) = match self.machine {
            0x8664 => ("RUNTIME_FUNCTION", 12),
            0xAA64 => ("IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY", 8),
            0x1C4 => ("IMAGE_ARM_RUNTIME_FUNCTION_ENTRY", 8),
            _ => return None,
        };
        let n = size / each;
        let at = self.table(rva, n, each, named(ty), "Function table")?;
        if each != 12 || self.loaded {
            return None;
        }
        let b = self.bytes(at, n * 12);
        let mut infos: Vec<u32> = b.chunks_exact(12).map(|c| u32::from_le_bytes(c[8..].try_into().unwrap())).filter(|u| *u != 0).collect();
        infos.sort_unstable();
        infos.dedup();
        let (info, entry) = (named("UNWIND_INFO"), named(ty));
        // The table is in address order, so one lookup serves many.
        let (mut from, mut to, mut base) = (0u64, 0u64, 0u64);
        let mut chained = vec![];
        for (k, u) in infos.into_iter().map(u64::from).enumerate() {
            if k >= MANY || (k % 4096 == 0 && self.token.cancelled()) {
                break;
            }
            // Bit 0 marks an entry that shares another's data.
            if u & 3 != 0 {
                continue;
            }
            if !(from..to).contains(&u) {
                let Some((o, room)) = self.find(u) else { continue };
                (from, to, base) = (u, u + room, o);
            }
            let at = base + (u - from);
            let h = self.bytes(at, 4);
            if h.len() < 4 || !matches!(h[0] & 7, 1..=3) {
                continue;
            }
            let codes = 4 + (h[2] as u64).next_multiple_of(2) * 2;
            let flags = h[0] >> 3;
            // Behind the codes: a handler's address, or the entry this one continues.
            let len = codes + if flags & 4 != 0 { 12 } else if flags & 3 != 0 { 4 } else { 0 };
            if u + len > to {
                continue;
            }
            self.mark(at, len, info.clone(), "Unwind information");
            if flags & 4 == 0 {
                self.mark(at + codes, len - codes, Type::rva(Type::Function), "Exception handler");
            }
            if flags & 4 != 0 {
                chained.push(at + codes);
            }
        }
        for c in chained {
            self.mark(c, 12, entry.clone(), "Continues this function");
        }
        Some(())
    }

    /// The only directory given by file offset.
    fn certificates(&mut self, off: u64, size: u64) -> Option<()> {
        if self.loaded {
            return None;
        }
        let end = self.start.checked_add(off)?.checked_add(size)?.min(self.snap.len());
        let mut at = self.start + off;
        while at + 8 <= end {
            let len = self.u32(at)? as u64;
            if len < 8 || at + len > end {
                break;
            }
            let kind = if self.u16(at + 6)? == 2 { "Authenticode signature" } else { "Certificate" };
            self.mark(at, len, named("WIN_CERTIFICATE"), kind);
            at += len.next_multiple_of(8);
        }
        Some(())
    }

    fn debug(&mut self, rva: u64, size: u64) -> Option<()> {
        let n = (size / 28).min(256);
        let at = self.off(rva, n * 28)?;
        if n > 1 {
            self.mark(at, n * 28, array(named("IMAGE_DEBUG_DIRECTORY"), n), "Debug directory");
        }
        for i in 0..n {
            let e = at + i * 28;
            let (kind, len, rva, raw) = (self.u32(e + 12)?, self.u32(e + 16)? as u64, self.u32(e + 20)? as u64, self.u32(e + 24)? as u64);
            let what = debug_type(kind);
            self.mark(e, 28, named("IMAGE_DEBUG_DIRECTORY"), format!("Debug entry, {what}"));
            let data = if self.loaded || raw == 0 { self.off(rva, len) } else { self.start.checked_add(raw) };
            let Some(d) = data.filter(|d| len > 0 && d.saturating_add(len) <= self.snap.len()) else { continue };
            if kind == 2 && *self.bytes(d, 4) == *b"RSDS" && len > 24 {
                self.mark(d, len, named("CV_INFO_PDB70"), "PDB reference");
            } else {
                let (n, ty) = if len.is_multiple_of(4) { (len / 4, Prim::Hex(4)) } else { (len, Prim::Hex(1)) };
                self.mark(d, len, array(Type::Prim(ty), n), format!("Debug data, {what}"));
            }
        }
        Some(())
    }

    fn tls(&mut self, rva: u64, _: u64) -> Option<()> {
        let w = self.w();
        let size = 4 * w + 8;
        let at = self.off(rva, size)?;
        self.mark(at, size, named(if self.wide { "IMAGE_TLS_DIRECTORY64" } else { "IMAGE_TLS_DIRECTORY32" }), "TLS directory");
        let (from, to, index, calls) = (self.word(at)?, self.word(at + w)?, self.word(at + 2 * w)?, self.word(at + 3 * w)?);
        if let Some(r) = self.rva(index) {
            self.table(r, 1, 4, Type::Prim(Prim::Int(4, false)), "TLS index");
        }
        if let (Some(r), Some(len)) = (self.rva(from), to.checked_sub(from).filter(|l| *l > 0)) {
            self.table(r, len, 1, Type::Prim(Prim::Hex(1)), "TLS initial data");
        }
        let list = self.rva(calls)?;
        let (o, room) = self.find(list)?;
        let n = (0..(room / w).min(4096)).take_while(|i| self.word(o + i * w).is_some_and(|v| v != 0)).count() as u64;
        let whole = (n + 1).min(room / w);
        self.mark(o, whole * w, array(Type::Pointer(Box::new(Type::Function)), whole), if n == 0 { "TLS callbacks (none)" } else { "TLS callbacks" });
        Some(())
    }

    fn load_config(&mut self, rva: u64, size: u64) -> Option<()> {
        let at = self.off(rva, 4)?;
        // Old linkers leave the size to the directory entry.
        let len = match self.u32(at)? as u64 {
            0 => size,
            n => n,
        };
        self.off(rva, len.max(64))?;
        self.mark(at, len, named(if self.wide { "IMAGE_LOAD_CONFIG_DIRECTORY64" } else { "IMAGE_LOAD_CONFIG_DIRECTORY32" }), "Load configuration");
        let w = self.w();
        let get = |s: &Self, x86: u64, x64: u64| {
            let o = if s.wide { x64 } else { x86 };
            (o != 0 && o + w <= len).then(|| s.word(at + o)).flatten()
        };
        if let Some(r) = get(self, 0x3C, 0x58).and_then(|v| self.rva(v)) {
            self.table(r, 1, w, Type::Prim(Prim::Hex(w as u8)), "Security cookie");
        }
        if !self.wide
            && let (Some(r), Some(n)) = (get(self, 0x40, 0).and_then(|v| self.rva(v)), get(self, 0x44, 0))
        {
            self.table(r, n, 4, Type::rva(Type::Function), "Safe exception handlers");
        }
        for (x86, x64, name) in [(0x48, 0x70, "Control flow guard check"), (0x4C, 0x78, "Control flow guard dispatch")] {
            if let Some(r) = get(self, x86, x64).and_then(|v| self.rva(v)) {
                self.table(r, 1, w, Type::Pointer(Box::new(Type::Function)), name);
            }
        }
        let flags_at = if self.wide { 0x90 } else { 0x58 };
        let flags = if flags_at + 4 <= len { self.u32(at + flags_at)? } else { 0 };
        // Entries carry this many extra bytes.
        let each = 4 + (flags >> 28) as u64;
        let entry = match each {
            4 => Type::rva(Type::Function),
            5 => named("GUARD_FUNCTION_ENTRY"),
            n => array(Type::Prim(Prim::Hex(1)), n),
        };
        let tables = [(0x50, 0x54, 0x80, 0x88, "Control flow guard functions"), (0x68, 0x6C, 0xA0, 0xA8, "Guarded imports taken by address"), (0x70, 0x74, 0xB0, 0xB8, "Long jump targets"), (0xA4, 0xA8, 0x108, 0x110, "Exception continuation targets")];
        for (t32, n32, t64, n64, name) in tables {
            if let (Some(r), Some(n)) = (get(self, t32, t64).and_then(|v| self.rva(v)), get(self, n32, n64)) {
                self.table(r, n, each, entry.clone(), name);
            }
        }
        Some(())
    }

    fn bound(&mut self, rva: u64, size: u64) -> Option<()> {
        let at = self.off(rva, size.max(8))?;
        let mut i = 0;
        while i + 8 <= size {
            let (stamp, name, more) = (self.u32(at + i)?, self.u16(at + i + 4)? as u64, self.u16(at + i + 6)? as u64);
            if stamp == 0 && name == 0 {
                break;
            }
            let dll = self.name(rva + name).map_or("?".into(), |n| n.1);
            self.mark(at + i, 8, named("IMAGE_BOUND_IMPORT_DESCRIPTOR"), format!("Bound to {dll}"));
            i += 8;
            if more > 0 && i + more * 8 <= size {
                let one = named("IMAGE_BOUND_FORWARDER_REF");
                self.mark(at + i, more * 8, if more == 1 { one } else { array(one, more) }, format!("Forwarders of {dll}"));
            }
            i += more * 8;
        }
        Some(())
    }

    /// Covers what the import descriptors did not, such as when there are none.
    fn address_table(&mut self, rva: u64, size: u64) -> Option<()> {
        let w = self.w();
        self.table(rva, size / w, w, Type::Pointer(Box::new(Type::Function)), "Import address tables").map(|_| ())
    }

    fn clr(&mut self, rva: u64, _: u64) -> Option<()> {
        let at = self.off(rva, 72)?;
        self.mark(at, 72, named("IMAGE_COR20_HEADER"), ".NET header");
        let (meta, len) = (self.u32(at + 8)? as u64, self.u32(at + 12)? as u64);
        let m = self.off(meta, len.max(28))?;
        if *self.bytes(m, 4) == *b"BSJB" {
            self.mark(m, len, array(Type::Prim(Prim::Hex(1)), len), ".NET metadata");
            // The version string has a length of its own; 12 covers all known runtimes.
            if self.u32(m + 12)? == 12 {
                self.mark(m, 28, named("METADATA_ROOT"), ".NET metadata root");
            }
        }
        Some(())
    }
}

fn resource_type(id: u64) -> Option<&'static str> {
    Some(match id {
        1 => "Cursor",
        2 => "Bitmap",
        3 => "Icon",
        4 => "Menu",
        5 => "Dialog",
        6 => "String table",
        7 => "Font directory",
        8 => "Font",
        9 => "Accelerators",
        10 => "Raw data",
        11 => "Message table",
        12 => "Cursor group",
        14 => "Icon group",
        16 => "Version",
        17 => "Dialog include",
        19 => "Plug and Play",
        20 => "VxD",
        21 => "Animated cursor",
        22 => "Animated icon",
        23 => "HTML",
        24 => "Manifest",
        _ => return None,
    })
}

fn debug_type(kind: u32) -> String {
    let n = match kind {
        1 => "COFF",
        2 => "CodeView",
        3 => "FPO",
        4 => "misc",
        5 => "exception",
        6 => "fixup",
        9 => "Borland",
        12 => "VC features",
        13 => "profile-guided optimisation",
        14 => "link-time code generation",
        15 => "MPX",
        16 => "reproducible build",
        17 => "embedded portable PDB",
        19 => "PDB checksum",
        20 => "extended DLL characteristics",
        _ => return format!("type {kind}"),
    };
    n.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Marks` would quietly drop marks that cut across each other, so look at them before that.
    #[test]
    fn exact_marks_nest_in_system_files() {
        let root = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_default());
        let mut files: Vec<_> = ["System32", "SysWOW64"]
            .iter()
            .flat_map(|d| {
                let mut v: Vec<_> = std::fs::read_dir(root.join(d)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "dll" || e == "exe")).collect();
                v.sort();
                v.into_iter().step_by(17)
            })
            .collect();
        files.retain(|p| p.metadata().is_ok_and(|m| m.len() < 24 << 20));
        let bad: Vec<String> = files
            .par_iter()
            .filter_map(|p| {
                let snap = Snapshot::from_vec(std::fs::read(p).ok()?);
                let mut v = file(&snap, 0, &Token::default());
                v.sort_by_key(|m| (m.range.start, std::cmp::Reverse(m.range.end)));
                let mut open: Vec<&Mark> = vec![];
                for m in &v {
                    open.retain(|o| o.range.end > m.range.start);
                    if let Some(o) = open.iter().find(|o| o.range.end < m.range.end) {
                        return Some(format!("{p:?}: {} {:X?} and {} {:X?}", o.name, o.range, m.name, m.range));
                    }
                    open.push(m);
                }
                None
            })
            .collect();
        println!("{} files", files.len());
        assert!(bad.is_empty(), "{} of {}: {bad:#?}", bad.len(), files.len());
    }
}
