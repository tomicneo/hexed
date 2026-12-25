//! ELF and Mach-O structures.
use super::*;

struct Reader<'a> {
    snap: &'a Snapshot,
    big: bool,
    wide: bool,
    out: Vec<Mark>,
}

impl Reader<'_> {
    fn num(&self, at: u64, n: usize) -> Option<u64> {
        if at.checked_add(n as u64)? > self.snap.len() {
            return None;
        }
        let b = self.snap.slice(at..at + n as u64);
        let add = |v: u64, x: &u8| v << 8 | *x as u64;
        Some(if self.big { b.iter().fold(0, add) } else { b.iter().rev().fold(0, add) })
    }
    /// A field at one place in 32-bit files and another in 64-bit ones.
    fn word(&self, at: u64, narrow: u64, wide: u64) -> Option<u64> {
        if self.wide { self.num(at.checked_add(wide)?, 8) } else { self.num(at.checked_add(narrow)?, 4) }
    }
    fn mark(&mut self, at: u64, len: u64, ty: Type, name: impl Into<String>) {
        if len > 0 && at.checked_add(len).is_some_and(|e| e <= self.snap.len()) {
            self.out.push(known(at..at + len, ty, name));
        }
    }
    fn table(&mut self, at: u64, n: u64, size: u64, ty: Type, name: impl Into<String>) {
        if let Some(len) = n.checked_mul(size) {
            self.mark(at, len, if n == 1 { ty } else { array(ty, n) }, name);
        }
    }
    fn text(&self, at: u64, max: u64) -> String {
        if at >= self.snap.len() {
            return String::new();
        }
        let b = self.snap.slice(at..at.saturating_add(max));
        b.iter().take_while(|c| (0x20..0x7F).contains(*c)).map(|&c| c as char).collect()
    }
}

pub fn elf(snap: &Snapshot) -> Vec<Mark> {
    let id = snap.slice(0..6);
    if id.len() < 6 || id[..4] != *b"\x7FELF" {
        return vec![];
    }
    let mut r = Reader { snap, big: id[5] == 2, wide: id[4] == 2, out: vec![] };
    sections(&mut r);
    r.out
}

fn sections(r: &mut Reader) -> Option<()> {
    let ty = |n: &str| named(&format!("Elf{}_{n}", if r.wide { 64 } else { 32 }));
    let [ehdr, phdr, shdr, sym, rel, rela, dynamic, nhdr] = ["Ehdr", "Phdr", "Shdr", "Sym", "Rel", "Rela", "Dyn", "Nhdr"].map(ty);
    let w = if r.wide { 8 } else { 4 };
    let pick = |r: &Reader, a: u64, b: u64| if r.wide { b } else { a };
    let (ph, sh) = (r.word(0, 28, 32)?, r.word(0, 32, 40)?);
    let counts = pick(r, 40, 52);
    let within = |at: u64| if at <= r.snap.len() { at } else { 0 };
    let (ph, sh) = (within(ph), within(sh));
    // Header size, then size and number of program headers, of section headers, and which holds names.
    let (pn, sn, names) = (r.num(counts + 4, 2)?, r.num(counts + 8, 2)?, r.num(counts + 10, 2)?);
    let (psize, ssize) = (pick(r, 32, 56), pick(r, 40, 64));
    let head = pick(r, 52, 64);
    r.mark(0, head, ehdr, "ELF header");
    if r.num(counts + 2, 2)? == psize && ph >= head {
        r.table(ph, pn, psize, phdr, "Program headers");
    }
    if r.num(counts + 6, 2)? != ssize || sn == 0 || sh < head {
        // No section table: the dynamic section and notes are still named by the segments.
        for i in 0..pn {
            let at = ph.checked_add(i * psize)?;
            let (kind, off, len) = (r.num(at, 4)?, r.word(at, 4, 8)?, r.word(at, 16, 32)?);
            match kind {
                2 => r.table(off, len / (2 * w), 2 * w, dynamic.clone(), "Dynamic section"),
                4 => notes(r, off, len, &nhdr),
                _ => {}
            }
        }
        return None;
    }
    r.table(sh, sn, ssize, shdr, "Section headers");
    let strings = sh.checked_add(names * ssize).and_then(|a| r.word(a, 16, 24)).unwrap_or(u64::MAX);
    let pointer = Type::Pointer(Box::new(Type::Function));
    for i in 1..sn {
        let at = sh.checked_add(i * ssize)?;
        let (Some(n), Some(kind), Some(off), Some(len)) = (r.num(at, 4), r.num(at + 4, 4), r.word(at, 16, 24), r.word(at, 20, 32)) else { break };
        let name = strings.checked_add(n).map_or(String::new(), |a| r.text(a, 64));
        let (one, size) = match kind {
            2 | 11 => (sym.clone(), pick(r, 16, 24)),
            4 => (rela.clone(), 3 * w),
            9 => (rel.clone(), 2 * w),
            6 => (dynamic.clone(), 2 * w),
            14..=16 => (pointer.clone(), w),
            // Which version each dynamic symbol has.
            0x6FFF_FFFF => (Type::Prim(Prim::Int(2, false)), 2),
            3 => (Type::Prim(Prim::Char(1)), 1),
            7 => {
                notes(r, off, len, &nhdr);
                continue;
            }
            _ => continue,
        };
        r.table(off, len / size, size, one, name);
    }
    Some(())
}

fn notes(r: &mut Reader, at: u64, len: u64, ty: &Type) {
    let mut i = 0u64;
    let len = len.min(r.snap.len().saturating_sub(at));
    while i + 12 <= len {
        let (Some(name), Some(desc)) = (r.num(at + i, 4), r.num(at + i + 4, 4)) else { break };
        let whole = 12 + name.next_multiple_of(4) + desc.next_multiple_of(4);
        if whole > len - i {
            break;
        }
        let who = r.text(at + i + 12, name.min(32));
        r.mark(at + i, whole, ty.clone(), format!("Note from {who}"));
        i += whole;
    }
}

pub fn mach(snap: &Snapshot, start: u64) -> Vec<Mark> {
    let mut r = Reader { snap, big: false, wide: false, out: vec![] };
    let Some(magic) = r.num(start, 4) else { return vec![] };
    (r.big, r.wide) = match magic {
        0xFEED_FACE => (false, false),
        0xFEED_FACF => (false, true),
        0xCEFA_EDFE => (true, false),
        0xCFFA_EDFE => (true, true),
        _ => return vec![],
    };
    commands(&mut r, start);
    r.out
}

fn commands(r: &mut Reader, start: u64) -> Option<()> {
    let s = if r.wide { "_64" } else { "" };
    let head = if r.wide { 32 } else { 28 };
    r.mark(start, head, named(&format!("mach_header{s}")), "Mach header");
    let (n, total) = (r.num(start + 16, 4)?, r.num(start + 20, 4)?);
    let mut at = start + head;
    let end = at + total;
    for _ in 0..n.min(4096) {
        let (cmd, len) = (r.num(at, 4)?, r.num(at + 4, 4)?);
        if len < 8 || at + len > end {
            break;
        }
        // The top bit says the loader must understand the command.
        let (ty, size, name) = match cmd & 0x7FFF_FFFF {
            1 | 0x19 => (format!("segment_command{s}"), if r.wide { 72 } else { 56 }, format!("Segment {}", r.text(at + 8, 16))),
            2 => ("symtab_command".into(), 24, "Symbol table command".into()),
            0x1B => ("uuid_command".into(), 24, "Build UUID".into()),
            0x28 => ("entry_point_command".into(), 24, "Entry point".into()),
            0xC | 0xD | 0x18 | 0x1F | 0x20 | 0x23 => {
                let path = r.num(at + 8, 4).filter(|o| *o < len).map_or(String::new(), |o| r.text(at + o, len - o));
                ("dylib_command".into(), 24, format!("Library {path}"))
            }
            0x1D | 0x1E | 0x26 | 0x29 | 0x2B | 0x2E | 0x33 | 0x34 => ("linkedit_data_command".into(), 16, "Link-edit data".into()),
            c => ("load_command".into(), 8, format!("Load command {c:X}")),
        };
        if size > len {
            break;
        }
        r.mark(at, len, named(&ty), name);
        match cmd & 0x7FFF_FFFF {
            1 | 0x19 => {
                let (count, each) = (r.num(at + size - 8, 4)?, if r.wide { 80 } else { 68 });
                if size + count * each <= len {
                    for i in 0..count {
                        let e = at + size + i * each;
                        let name = r.text(e, 16);
                        r.mark(e, each, named(&format!("section{s}")), format!("Section {name}"));
                    }
                }
            }
            2 => {
                let (syms, count, strs, bytes) = (r.num(at + 8, 4)?, r.num(at + 12, 4)?, r.num(at + 16, 4)?, r.num(at + 20, 4)?);
                r.table(start + syms, count, if r.wide { 16 } else { 12 }, named(&format!("nlist{s}")), "Symbols");
                r.table(start + strs, bytes, 1, Type::Prim(Prim::Char(1)), "Symbol names");
            }
            _ => {}
        }
        at += len;
    }
    Some(())
}
