//! Function names from the table that Go's runtime prints stack traces with. It is there
//! even in stripped programs. Covers the layouts of Go 1.2, 1.16, 1.18 and 1.20 onwards.
use super::view::{Names, Part, View};
use crate::core::jobs::Token;
use crate::re::image::Symbol;

#[derive(Default)]
pub struct Go {
    /// Start, size, name, and the source line.
    pub functions: Vec<(u64, u32, String, String)>,
    table: Option<(u64, &'static str)>,
}

const MAX: u64 = 1 << 19;

/// The table's bytes, with bounds-checked reads relative to its start.
struct Table<'a> {
    b: &'a [u8],
    ptr: usize,
}

impl<'a> Table<'a> {
    fn u32(&self, at: usize) -> Option<usize> {
        Some(u32::from_le_bytes(self.b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
    }
    fn word(&self, at: usize) -> Option<usize> {
        if self.ptr == 4 {
            return self.u32(at);
        }
        Some(u64::from_le_bytes(self.b.get(at..at.checked_add(8)?)?.try_into().ok()?) as usize)
    }
    fn text(&self, at: usize) -> Option<&'a str> {
        let b = self.b.get(at..)?;
        let b = &b[..b.len().min(4096)];
        std::str::from_utf8(&b[..memchr::memchr(0, b)?]).ok().filter(|s| !s.is_empty() && !s.contains(char::is_control))
    }
    /// First value of a sequence that maps code to numbers: a zigzag varint, counted from -1.
    fn first(&self, at: usize) -> Option<usize> {
        let mut v = 0u32;
        for (i, &c) in self.b.get(at..)?.iter().take(5).enumerate() {
            v |= (c as u32 & 0x7F) << (7 * i);
            if c < 0x80 {
                let d = if v & 1 == 1 { !(v >> 1) as i32 } else { (v >> 1) as i32 };
                return usize::try_from(d.wrapping_sub(1)).ok();
            }
        }
        None
    }
}

pub fn find(view: &View, token: &Token) -> Go {
    let named = |p: &&Part| view.image.is_some_and(|i| i.sections.iter().any(|s| s.va == p.va && s.name.contains("gopclntab")));
    let mut parts: Vec<&Part> = view.parts.iter().filter(|p| !p.exec).collect();
    parts.sort_by_key(|p| !named(p));
    for p in parts {
        for i in memchr::memmem::find_iter(&p.data, b"\xFF\xFF\xFF\0\0").filter(|&i| i > 0) {
            if token.cancelled() {
                return Go::default();
            }
            if let Some(go) = read(view, p.va + i as u64 - 1, &p.data[i - 1..]) {
                return go;
            }
        }
    }
    Go::default()
}

fn read(view: &View, va: u64, b: &[u8]) -> Option<Go> {
    let (version, ptr) = (b[0], *b.get(7)? as usize);
    if !matches!(b.get(6)?, 1 | 2 | 4) || !matches!(ptr, 4 | 8) {
        return None;
    }
    let t = Table { b, ptr };
    let field = |i: usize| t.word(8 + i * ptr);
    // Where functions are listed, what offsets in the list and to names count from, the size
    // of an entry's fields, and the address that offsets of code count from.
    let (count, list, names, wide, text, release) = match version {
        0xFB => (field(0)?, 8 + ptr, 0, ptr, 0, "1.2"),
        0xFA => (field(0)?, field(6)?, field(2)?, ptr, 0, "1.16"),
        0xF0 | 0xF1 => (field(0)?, field(7)?, field(3)?, 4, text(view, va, field(2)? as u64)?, if version == 0xF0 { "1.18" } else { "1.20" }),
        _ => return None,
    };
    if count == 0 || count as u64 > MAX {
        return None;
    }
    let get = |at: usize| if wide == 4 { t.u32(at) } else { t.word(at) };
    let base = if version == 0xFB { 0 } else { list };
    let entry = |i: usize| Some((text.wrapping_add(get(list.checked_add(i * 2 * wide)?)? as u64), get(list + (i * 2 + 1) * wide)?));
    // Functions come in order; a table that does not start so is something else.
    let mut last = 0;
    for i in 0..count.min(64) {
        let (pc, _) = entry(i)?;
        if pc < last || !view.is_code(pc) {
            return None;
        }
        last = pc;
    }
    let files = |i: usize, f: usize| -> Option<&str> {
        // Past the entry address (or its offset) and name, arguments, frame, then tables.
        let k = |n: usize| t.u32(f.checked_add(wide + n * 4)?);
        let n = if version == 0xFB { t.first(k(4)?)? } else { t.first(field(if wide == 4 && version != 0xFA { 6 } else { 5 })?.checked_add(k(4)?)?)? };
        let _ = i;
        if version == 0xFB {
            let table = t.u32(list + count * 2 * ptr + ptr)?;
            return t.text(t.u32(table.checked_add(n * 4)?)?);
        }
        let (units, paths) = if version == 0xFA { (field(3)?, field(4)?) } else { (field(4)?, field(5)?) };
        let unit = k(7)?;
        t.text(paths.checked_add(t.u32(units.checked_add(unit.checked_add(n)?.checked_mul(4)?)?)?)?)
    };
    let line = |f: usize| -> Option<usize> {
        let k = |n: usize| t.u32(f.checked_add(wide + n * 4)?);
        match version {
            0xF1 => k(8),
            0xFB => t.first(k(5)?),
            _ => t.first(field(if version == 0xFA { 5 } else { 6 })?.checked_add(k(5)?)?),
        }
    };
    let mut go = Go { functions: Vec::with_capacity(count), table: Some((va, release)) };
    for i in 0..count {
        let Some((pc, at)) = entry(i) else { break };
        let end = entry(i + 1).map_or(pc, |e| e.0);
        let Some(f) = base.checked_add(at) else { continue };
        let Some(name) = t.u32(f + wide).and_then(|n| t.text(names.checked_add(n)?)) else { continue };
        if !view.is_code(pc) {
            continue;
        }
        let source = files(i, f).map_or(String::new(), |s| line(f).filter(|&l| l > 0 && l < 1 << 24).map_or(s.to_string(), |l| format!("{s}:{l}")));
        go.functions.push((pc, end.saturating_sub(pc).min(u32::MAX as u64) as u32, name.to_string(), source));
    }
    (!go.functions.is_empty()).then_some(go)
}

/// Where code starts. Newer linkers may leave the header's copy at zero; the module data,
/// which begins with a pointer to the table, has it too.
fn text(view: &View, table: u64, header: u64) -> Option<u64> {
    if view.is_code(header) {
        return Some(header);
    }
    let p = view.ptr;
    let needle = &table.to_le_bytes()[..p];
    view.parts.iter().filter(|x| !x.exec).find_map(|x| memchr::memmem::find_iter(&x.data, needle).take(64).find_map(|i| view.word(x.va + (i + 22 * p) as u64).filter(|&t| view.is_code(t))))
}

impl Go {
    pub fn name(&self, names: &mut Names) {
        for (va, size, name, source) in &self.functions {
            let detail = if source.is_empty() { "Go's function table".to_string() } else { source.clone() };
            names.push(Symbol { va: *va, size: *size, name: name.clone(), detail, ..Default::default() });
        }
        if let Some((va, release)) = self.table {
            names.add(va, "runtime.pclntab", format!("Go's function table, in the layout of Go {release}"));
        }
    }
}
