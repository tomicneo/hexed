//! PE resources: which one the cursor is in, and the string or message inside it.
//!
//! The resource directory already explains these bytes. Without it, the rows of an icon
//! or the entries of a string table would come out as "records".
use super::{Input, Insight, Suggestion};
use crate::re::image::Image;
use std::{cell::Cell, ops::Range};

const NAMES: [&str; 25] = [
    "", "Cursor", "Bitmap", "Icon", "Menu", "Dialog", "String table", "Font directory", "Font", "Accelerators", "Raw data", "Message table", "Cursor group", "", "Icon group", "", "Version info", "Dialog include", "", "Plug and Play", "VxD",
    "Animated cursor", "Animated icon", "HTML", "Manifest",
];
/// Directory bytes read. Real directories are a few tens of kilobytes.
const DIRECTORY: u64 = 512 << 10;
/// Most directory entries looked at, over all levels: tables may point back at each other.
const ENTRIES: usize = 16384;

pub struct Found {
    pub insight: Insight,
    /// The format is documented, so guessing at its layout would only mislead.
    pub settled: bool,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

/// File range of the resource directory.
fn directory(input: &Input, img: &Image) -> Option<Range<u64>> {
    let nt = u32_at(&input.snap.slice(0x3C..0x40), 0)? as u64;
    let h = input.snap.slice(nt + 24..nt + 24 + 136);
    let at = if u16_at(&h, 0)? == 0x20B { 112 } else { 96 };
    let (rva, size) = (u32_at(&h, at + 16)?, u32_at(&h, at + 20)?);
    let start = img.va_to_offset(img.base.checked_add(rva as u64)?).filter(|_| rva != 0 && size >= 16)?;
    Some(start..start.checked_add(size as u64)?.min(input.snap.len()))
}

/// A number, or the text of a named entry.
#[derive(Clone, Copy)]
struct Id(u32);

impl Id {
    fn text(self, dir: &[u8]) -> String {
        if self.0 >> 31 == 0 {
            return self.0.to_string();
        }
        let at = (self.0 & 0x7FFF_FFFF) as usize;
        let n = u16_at(dir, at).unwrap_or(0).min(48) as usize;
        let units: Vec<u16> = (0..n).filter_map(|i| u16_at(dir, at + 2 + i * 2)).collect();
        String::from_utf16_lossy(&units)
    }

    fn known(self) -> Option<&'static str> {
        NAMES.get(self.0 as usize).copied().filter(|n| !n.is_empty())
    }
}

struct Leaf {
    kind: Id,
    name: Id,
    language: u32,
    data: Range<u64>,
}

impl Leaf {
    fn title(&self, dir: &[u8]) -> String {
        match self.kind.known() {
            Some(k) => format!("{k} {}", self.name.text(dir)),
            None => format!("{} resource {}", self.kind.text(dir), self.name.text(dir)),
        }
    }
}

/// Entries of one directory table: identifier and offset.
fn entries(dir: &[u8], at: usize) -> impl Iterator<Item = (Id, u32)> + '_ {
    let n = u16_at(dir, at.saturating_add(12)).unwrap_or(0) as usize + u16_at(dir, at.saturating_add(14)).unwrap_or(0) as usize;
    (0..n).map_while(move |i| Some((Id(u32_at(dir, at + 16 + i * 8)?), u32_at(dir, at + 20 + i * 8)?)))
}

/// The resource whose data or directory entry holds the cursor.
fn leaf(img: &Image, dir: &[u8], start: u64, cursor: u64) -> Option<(Leaf, Option<u64>)> {
    const TABLE: u32 = 1 << 31;
    let left = Cell::new(ENTRIES);
    let table = |at: u32, tables: bool| {
        let counted = entries(dir, (at & !TABLE) as usize).take_while(|_| left.replace(left.get().saturating_sub(1)) > 0);
        counted.filter(move |e| (e.1 & TABLE != 0) == tables)
    };
    for (kind, names) in table(0, true) {
        for (name, languages) in table(names, true) {
            for (language, at) in table(languages, false) {
                let (rva, size) = (u32_at(dir, at as usize)?, u32_at(dir, at as usize + 4)?);
                let entry = start + at as u64;
                let listed = (entry..entry + 16).contains(&cursor).then_some(entry);
                let Some(o) = img.va_to_offset(img.base.wrapping_add(rva as u64)) else { continue };
                let data = o..o.saturating_add(size as u64);
                if listed.is_some() || data.contains(&cursor) {
                    return Some((Leaf { kind, name, language: language.0, data }, listed));
                }
            }
        }
    }
    None
}

fn insight(id: &'static str, title: String, detail: String, range: Range<u64>, action: Option<(&str, Suggestion)>) -> Insight {
    Insight { id, title, detail, range: Some(range), confidence: 0.98, action: action.map(|(l, s)| (l.into(), s)) }
}

fn quote(units: &[u16]) -> String {
    let s: String = String::from_utf16_lossy(units).trim_end().chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let short: String = s.chars().take(60).collect();
    format!("\"{short}{}\"", if s.chars().count() > 60 { "…" } else { "" })
}

pub fn detect(input: &Input) -> Option<Found> {
    let img = input.image.filter(|i| i.format.starts_with("PE"))?;
    let len = input.snap.len();
    let at = input.selection.as_ref().map_or(input.cursor, |s| s.start);
    let range = directory(input, img)?;
    // Nearly every cursor position leaves here.
    if !range.contains(&at) && img.section_at(at)?.offset != img.section_at(range.start)?.offset {
        return None;
    }
    let dir = input.snap.slice(range.start..range.end.min(range.start + DIRECTORY));
    let (leaf, listed) = leaf(img, &dir, range.start, at)?;
    let data = leaf.data.start..leaf.data.end.min(len);
    if data.start >= data.end {
        return None;
    }
    let title = leaf.title(&dir);
    if let Some(entry) = listed {
        let detail = format!("Directory entry, {} bytes at {:X}, language {}", data.end - data.start, data.start, leaf.language);
        let e = insight("resource", title, detail, entry..entry + 16, Some(("Go to data", Suggestion::Goto(data.start))));
        return Some(Found { insight: e, settled: true });
    }
    let id = leaf.kind.0;
    let b = input.snap.slice(data.start..data.end.min(data.start + 128));
    let inner = match id {
        6 => string(input, &leaf, at),
        11 => message(input, &data, at),
        _ => None,
    };
    if let Some(insight) = inner {
        return Some(Found { insight, settled: true });
    }
    let what = match id {
        1..=3 => picture(&b, id),
        12 | 14 => u16_at(&b, 4).map(|n| format!("{n} image{} to choose from", if n == 1 { "" } else { "s" })),
        16 => version(&b),
        _ => None,
    };
    let base = format!("{} bytes, language {}", data.end - data.start, leaf.language);
    let detail = what.map_or(base.clone(), |w| format!("{w}; {base}"));
    let settled = leaf.kind.known().is_some_and(|_| id != 10);
    Some(Found { insight: insight("resource", title, detail, data.clone(), Some(("Select resource", Suggestion::Select(data)))), settled })
}

/// Size and depth of an icon, cursor or bitmap.
fn picture(b: &[u8], id: u32) -> Option<String> {
    // Cursors start with their hotspot.
    let b = if id == 1 { b.get(4..)? } else { b };
    if b.starts_with(b"\x89PNG") {
        let be = |i: usize| b.get(i..i + 4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]));
        return Some(format!("PNG, {}×{}", be(16)?, be(20)?));
    }
    let (size, w, h, bits) = (u32_at(b, 0)?, u32_at(b, 4)?, u32_at(b, 8)? as i32, u16_at(b, 14)?);
    // Icons store the colours and the mask as one image of double height.
    let h = h.unsigned_abs() / if id == 2 { 1 } else { 2 };
    (matches!(size, 40 | 108 | 124) && (1..=16384).contains(&w) && (1..=16384).contains(&h)).then(|| format!("{w}×{h}, {bits} bits per pixel"))
}

fn version(b: &[u8]) -> Option<String> {
    let at = (0..b.len().saturating_sub(16)).step_by(4).find(|&i| u32_at(b, i) == Some(0xFEEF_04BD))?;
    let (hi, lo) = (u32_at(b, at + 8)?, u32_at(b, at + 12)?);
    Some(format!("File version {}.{}.{}.{}", hi >> 16, hi & 0xFFFF, lo >> 16, lo & 0xFFFF))
}

/// The numbered string under the cursor. Tables hold sixteen, each with its length in front.
fn string(input: &Input, leaf: &Leaf, cursor: u64) -> Option<Insight> {
    let block = leaf.name.0.checked_sub(1).filter(|b| *b < 4096)?;
    let mut at = leaf.data.start;
    for i in 0..16 {
        let n = u16_at(&input.snap.slice(at..at + 2), 0)? as u64;
        let end = at + 2 + n * 2;
        if end > leaf.data.end {
            return None;
        }
        if cursor < end {
            let id = block * 16 + i;
            if n == 0 {
                return Some(insight("resource.string", format!("String {id}, empty"), format!("Slot {i} of 16 in string table {}", block + 1), at..end, None));
            }
            let text = input.snap.slice(at + 2..end.min(at + 2 + 160));
            let units: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            return Some(insight("resource.string", format!("String {id} (0x{id:X})"), format!("{}, loaded by LoadString with this number", quote(&units)), at..end, Some(("Select text", Suggestion::Select(at + 2..end)))));
        }
        at = end;
    }
    None
}

/// The message under the cursor. Blocks list runs of numbers, and each message its size.
fn message(input: &Input, data: &Range<u64>, cursor: u64) -> Option<Insight> {
    let word = |o: u64| u32_at(&input.snap.slice(o..o + 4), 0);
    let blocks = word(data.start)?.min(4096) as usize;
    let index = input.snap.slice(data.start + 4..data.start + 4 + blocks as u64 * 12);
    // The last block that starts at or before the cursor.
    let here = (cursor - data.start) as u32;
    let (from, id) = (0..blocks).filter_map(|i| Some((u32_at(&index, i * 12 + 8)?, u32_at(&index, i * 12)?))).filter(|b| b.0 <= here).max_by_key(|b| b.0)?;
    if (from as usize) < 4 + blocks * 12 {
        return None;
    }
    let mut at = data.start + from as u64;
    for i in 0..4096u32 {
        let h = input.snap.slice(at..at + 4);
        let (size, flags) = (u16_at(&h, 0)? as u64, u16_at(&h, 2)?);
        if size < 4 || size % 4 != 0 || at + size > data.end {
            return None;
        }
        if cursor < at + size {
            let id = id.wrapping_add(i);
            let b = input.snap.slice(at + 4..at + size.min(164));
            let units: Vec<u16> = if flags & 1 != 0 { b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() } else { b.iter().map(|&c| c as u16).collect() };
            let units = units.split(|&u| u == 0).next().unwrap_or_default();
            return Some(insight("resource.message", format!("Message 0x{id:08X}"), format!("{}, found by FormatMessage with this number", quote(units)), at..at + size, Some(("Select message", Suggestion::Select(at..at + size)))));
        }
        at += size;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::buffer::Buffer, re::image};
    use std::sync::Arc;

    struct File(Buffer, Option<Arc<Image>>);

    fn open(name: &str) -> Option<File> {
        let b = std::fs::read(format!("C:/Windows/System32/{name}")).ok()?;
        let img = image::parse(&b).map(Arc::new);
        Some(File(Buffer::from_vec(b), img))
    }

    fn at(f: &File, cursor: u64) -> Option<Found> {
        detect(&Input { snap: f.0.view(), image: f.1.as_ref(), model: None, cursor, selection: None, little_endian: true, arch: image::Arch::X64, known: None })
    }

    fn rsrc(f: &File) -> Range<u64> {
        f.1.as_ref().unwrap().sections.iter().find(|s| s.name == ".rsrc").unwrap().range()
    }

    #[test]
    fn system_messages_have_their_documented_numbers() {
        let Some(f) = open("ntdll.dll") else { return };
        let (mut seen, mut checked) = (0, false);
        for o in rsrc(&f).step_by(16) {
            let Some(m) = at(&f, o).filter(|r| r.insight.id == "resource.message") else { continue };
            seen += 1;
            let start = m.insight.range.clone().unwrap().start;
            assert_eq!(at(&f, start).unwrap().insight.title, m.insight.title);
            if m.insight.title.ends_with("0xC0000005") {
                assert!(m.settled);
                // STATUS_ACCESS_VIOLATION; the placeholder survives translation.
                assert!(m.insight.detail.contains("0x%p"), "{:?}", m.insight);
                checked = true;
            }
        }
        assert!(seen > 1000 && checked, "{seen}");
    }

    #[test]
    fn strings_are_numbered_in_order() {
        for name in ["lsasrv.dll", "shell32.dll", "cmd.exe", "ws2_32.dll"] {
            let Some(f) = open(name) else { continue };
            let mut last: Option<(Range<u64>, u32)> = None;
            for o in rsrc(&f).step_by(2) {
                let Some(s) = at(&f, o).filter(|r| r.insight.id == "resource.string") else { continue };
                let number = s.insight.title[7..].split([' ', ',']).next().unwrap().parse().unwrap();
                let r = s.insight.range.unwrap();
                if let Some((p, n)) = last.filter(|l| l.0.end == r.start) {
                    assert_eq!(number, n + 1, "{name} after {p:X?}");
                }
                last = Some((r, number));
            }
        }
    }

    #[test]
    fn icons_report_their_size() {
        let Some(f) = open("notepad.exe") else { return };
        let found: Vec<Found> = rsrc(&f).step_by(64).filter_map(|o| at(&f, o)).collect();
        let icon = found.iter().find(|r| r.insight.title.starts_with("Icon ") && r.insight.detail.contains('×')).expect("an icon");
        assert!(icon.settled);
        assert!(found.iter().any(|r| r.insight.detail.starts_with("File version 1")));
    }

    #[test]
    fn silent_elsewhere() {
        let Some(mut f) = open("notepad.exe") else { return };
        let r = rsrc(&f);
        assert!((0..r.start).step_by(512).chain((r.end..f.0.len()).step_by(512)).all(|o| at(&f, o).is_none()));
        f.1 = None;
        assert!(r.step_by(512).all(|o| at(&f, o).is_none()));
    }

    #[test]
    fn damaged_directories_are_survived() {
        let Some(mut f) = open("notepad.exe") else { return };
        let r = rsrc(&f);
        let mut x = 1u64;
        for _ in 0..400 {
            x = x.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
            let o = r.start + (x >> 33) % 2048;
            f.0.overwrite(o, &[(x >> 24) as u8], false);
            at(&f, r.start + (x >> 40) % (r.end - r.start));
        }
    }

    #[test]
    fn a_directory_that_leads_back_to_itself_is_quick() {
        const SIZE: usize = 8192;
        let mut d = image::tests::own_binary();
        let word = |d: &[u8], at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize;
        let mut img = image::parse(&d).unwrap();
        let s = img.sections.iter().find(|s| s.size as usize > SIZE && !s.exec).unwrap().clone();
        let dir = word(&d, 0x3C) + 24 + 112 + 16;
        d[dir..dir + 4].copy_from_slice(&((s.va - img.base) as u32).to_le_bytes());
        d[dir + 4..dir + 8].copy_from_slice(&(SIZE as u32).to_le_bytes());
        let at = s.offset as usize;
        d[at..at + SIZE].fill(0);
        let n = (SIZE - 16) / 8;
        d[at + 14..at + 16].copy_from_slice(&(n as u16).to_le_bytes());
        for i in 0..n {
            d[at + 16 + i * 8..][..8].copy_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0x80]);
        }
        img.sections.iter_mut().filter(|x| x.offset == s.offset).for_each(|s| s.name = ".rsrc".into());
        let f = File(Buffer::from_vec(d), Some(Arc::new(img)));
        let took = (0..3).map(|_| {
            let t = std::time::Instant::now();
            at_all(&f, s.offset + 0x20);
            t.elapsed()
        });
        assert!(took.min().unwrap().as_millis() < if cfg!(debug_assertions) { 100 } else { 5 });
    }

    fn at_all(f: &File, cursor: u64) {
        at(f, cursor);
    }
}
