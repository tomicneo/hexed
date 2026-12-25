//! Addresses: pointers, RVAs, vtables, import slots and jump tables.
use super::{super::code, Input, Insight, Suggestion, Win, insight, is_pe, literal};
use crate::{
    core::buffer::Snapshot,
    re::{
        image::{Arch, Image, Section, SymbolKind},
        links,
        types::Anchor,
    },
};
use std::ops::Range;

/// Numbers of data directories.
const EXCEPTIONS: usize = 3;
const LOAD_CONFIG: usize = 10;

/// Most entries walked in each direction.
const MAX: usize = 1024;

pub fn detect(input: &Input, w: &Win, out: &mut Vec<Insight>) {
    let Some(img) = input.image.map(|i| &**i) else { return };
    let c = Ctx { input, w, img };
    // The loader's own tables say what is in them, wherever the linker put them.
    if c.inside(EXCEPTIONS) {
        out.extend(c.unwind());
        return;
    }
    if let Some(i) = c.guard() {
        out.push(i);
        return;
    }
    let before = out.len();
    out.extend(c.imports().or_else(|| c.pointers()));
    if out.len() == before && w.mapped {
        out.extend(c.relocation().or_else(|| c.descriptor()).or_else(|| c.jump_table()).or_else(|| c.rvas()));
    }
}

struct Ctx<'a, 'b> {
    input: &'a Input<'b>,
    w: &'a Win<'b>,
    img: &'a Image,
}

fn section(img: &Image, va: u64) -> Option<&Section> {
    img.sections.iter().find(|s| s.va != 0 && s.name != "headers" && va >= s.va && va - s.va < s.vsize)
}

/// Extend `[slot, slot + n)` over neighbours that satisfy `ok`.
fn run(w: &Win, slot: usize, n: usize, ok: impl Fn(u64) -> bool) -> Range<usize> {
    let good = |i: usize| w.uint(i, n, w.le).is_some_and(&ok);
    if !good(slot) {
        return slot..slot;
    }
    let up = (1..=MAX).take_while(|k| slot.checked_sub(k * n).is_some_and(good)).count();
    let down = (0..MAX).take_while(|k| good(slot + k * n)).count();
    slot - up * n..slot + down * n
}

impl Ctx<'_, '_> {
    /// RVAs covered by data directory `n` of a PE file.
    fn directory(&self, n: usize) -> Option<Range<u64>> {
        let (img, snap) = (self.img, self.input.snap);
        if !img.format.starts_with("PE") {
            return None;
        }
        let at = read(snap, 0x3C, 4, true)? + 24 + if img.format == "PE32+" { 112 } else { 96 } + n as u64 * 8;
        let (rva, size) = (read(snap, at, 4, true)?, read(snap, at + 4, 4, true)?);
        (rva != 0 && size != 0).then(|| rva..rva + size)
    }

    /// RVA of the cursor.
    fn here(&self) -> Option<u64> {
        self.img.offset_to_va(self.w.off(self.w.cur))?.checked_sub(self.img.base)
    }

    fn inside(&self, directory: usize) -> bool {
        self.directory(directory).zip(self.here()).is_some_and(|(d, h)| d.contains(&h))
    }

    /// Does unwind data place `va` inside a function? `None` when the file has none.
    fn recorded(&self, va: u64) -> Option<bool> {
        let d = self.directory(EXCEPTIONS).filter(|_| self.img.arch == Arch::X64)?;
        let rva = va.checked_sub(self.img.base)?;
        let at = self.img.va_to_offset(self.img.base.wrapping_add(d.start))?;
        let word = |i: u64, k: u64| read(self.input.snap, at + i * 12 + k, 4, true);
        let (mut lo, mut hi) = (0, (d.end - d.start) / 12);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if word(mid, 0)? <= rva { lo = mid + 1 } else { hi = mid }
        }
        Some(lo.checked_sub(1).and_then(|i| word(i, 4)).is_some_and(|end| rva < end))
    }

    /// What an address refers to, in a few words.
    fn describe(&self, va: u64) -> String {
        if let Some(n) = self.img.name_at(va) {
            return shorten(n);
        }
        let off = self.img.va_to_offset(va);
        let s = section(self.img, va);
        if s.is_none_or(|s| !s.exec)
            && let Some(l) = off.and_then(|o| literal(self.input, o))
        {
            return l;
        }
        match s {
            Some(s) if s.exec => {
                // Without unwind data the nearest name may belong to something else entirely,
                // and small functions that need none sit between those that have it.
                let near = self.img.locate(va).filter(|_| self.img.arch == Arch::X64 && self.recorded(va).unwrap_or(!is_pe(self.img)));
                near.map_or_else(|| format!("code at {va:X}"), |n| shorten(&n))
            }
            Some(s) if off.is_none() => format!("{va:X} in {} (zero-initialised)", s.name),
            Some(s) => format!("{va:X} in {}", s.name),
            None => format!("{va:X}"),
        }
    }

    fn count(&self, r: &Range<usize>, slot: usize, n: usize) -> String {
        super::count(self.w, r, slot, n, MAX)
    }

    fn goto(&self, va: u64) -> Option<(&'static str, Suggestion)> {
        self.img.va_to_offset(va).map(|o| ("Follow", Suggestion::Goto(o)))
    }

    /// An address this value could be, given that the image is loaded at its preferred base.
    fn is_ptr(&self, v: u64) -> bool {
        v >= 0x1_0000 && section(self.img, v).is_some_and(|s| s.name != ".rsrc" && s.name != ".reloc")
    }

    fn pointers(&self) -> Option<Insight> {
        let (w, n) = (self.w, self.img.arch.ptr_size());
        let slot = w.slot(n)?;
        // Hash buckets and version lists hold small numbers that look like low addresses.
        let index = |s: &Section| [".gnu.", ".hash", ".eh_frame"].iter().any(|p| s.name.starts_with(p));
        let v = w.uint(slot, n, w.le).filter(|&v| self.is_ptr(v) && !self.img.section_at(w.off(slot)).is_some_and(index))?;
        let at = |i: usize| w.uint(i, n, w.le).unwrap_or(0);
        if w.exec {
            // Among instructions, only a run of nearby code addresses is convincing.
            let here = w.off(slot);
            let near = |v: u64| self.img.va_to_offset(v).is_some_and(|o| o.abs_diff(here) < 0x1_0000);
            let r = run(w, slot, n, |v| self.is_ptr(v) && near(v));
            let count = r.len() / n;
            if count < 3 {
                return None;
            }
            let (id, title, sure) = match code::functions(self.img, self.input.snap, r.clone().step_by(n).map(at)) {
                true => ("layout.functions", format!("{} function pointers", self.count(&r, slot, n)), 0.93),
                false => ("layout.jumptable", format!("Jump table, {count} entries"), 0.95),
            };
            return Some(self.table(id, title, r, slot, n, v, sure));
        }
        let code = |v: u64| section(self.img, v).is_some_and(|s| s.exec);
        // Tables of functions end where data pointers begin, and the other way round.
        let r = run(w, slot, n, |p| self.is_ptr(p) && code(p) == code(v));
        let count = r.len() / n;
        let mut f = if code(v) { r.clone() } else { slot..slot };
        if let Some(name) = self.vtable(&f, n) {
            // Tables without type information may follow directly.
            let own = f.start..f.end.min(f.start + slots(&name) * n);
            if own.contains(&slot) {
                let mut i = self.table("layout.vtable", format!("vtable for {name}"), own.clone(), slot, n, v, 0.97);
                i.detail += &format!(", of at most {}", own.len() / n);
                return Some(i);
            }
            f.start = own.end;
        }
        if f.len() / n >= 3 {
            return Some(self.table("layout.functions", format!("{} function pointers", self.count(&f, slot, n)), f, slot, n, v, 0.95));
        }
        let distinct = r.clone().step_by(n).skip(1).any(|i| at(i) != at(i - n));
        if count >= 4 && distinct && !code(v) {
            let title = super::table(self.input, w, slot, w.le).filter(|(t, _)| t.size == n as u64).map_or_else(|| format!("{} pointers", self.count(&r, slot, n)), |(t, _)| t.say());
            return Some(self.table("layout.pointers", title, r, slot, n, v, 0.95));
        }
        if self.img.offset_to_va(w.off(slot)).and_then(|va| self.img.relocates(va)) == Some(false) {
            return None;
        }
        // A lone 32-bit value in range may still be an ordinary number.
        let confidence = if n == 8 { 0.97 } else if self.img.name_at(v).is_some() { 0.93 } else { 0.85 };
        if let Some(text) = self.slice(v, w.uint(slot + n, n, w.le).unwrap_or(0)) {
            let detail = format!("Address {v:X}, then a length that ends the text there");
            return Some(insight("layout.pointer", format!("String slice {text}"), detail, w.span(slot..slot + 2 * n), 0.96, self.goto(v)));
        }
        let what = self.describe(v);
        Some(insight("layout.pointer", format!("Pointer to {what}"), format!("{n}-byte address {v:X}"), w.span(slot..slot + n), confidence, self.goto(v)))
    }

    /// Text of a pointer and length pair, as Rust and Go store strings.
    fn slice(&self, va: u64, len: u64) -> Option<String> {
        let at = self.img.va_to_offset(va).filter(|_| (3..4096).contains(&len))?;
        let b = self.input.snap.slice(at..at + len + 1);
        let text = b.get(..len as usize)?;
        // A terminator would make the length redundant, and possibly unrelated.
        let ok = text.iter().all(|&c| super::textual(c)) && b.get(len as usize) != Some(&0);
        ok.then(|| format!("{:?}", shorten(&text.iter().map(|&c| c as char).collect::<String>())))
    }

    fn table(&self, id: &'static str, title: String, r: Range<usize>, slot: usize, n: usize, va: u64, confidence: f32) -> Insight {
        // A walk cut short does not know the entry's true number.
        let open = r.start < n && self.w.at > self.w.bounds.start || (slot - r.start) / n >= MAX;
        let place = if open { "This entry".into() } else { format!("Entry {}", (slot - r.start) / n) };
        let detail = format!("{place} is {}", self.describe(va));
        insight(id, title, detail, self.w.span(r), confidence, self.goto(va))
    }

    /// Class name when compiler type information precedes the functions.
    fn vtable(&self, r: &Range<usize>, n: usize) -> Option<String> {
        if r.is_empty() {
            return None;
        }
        let meta = self.w.uint(r.start.checked_sub(n)?, n, self.w.le)?;
        if is_pe(self.img) { self.msvc_name(meta) } else { self.itanium_name(meta) }
    }

    /// Name behind an MSVC "complete object locator".
    fn msvc_name(&self, locator: u64) -> Option<String> {
        let (snap, img) = (self.input.snap, self.img);
        let at = img.va_to_offset(locator)?;
        let x64 = img.arch.ptr_size() == 8;
        let d = |k: u64| read(snap, at + 4 * k, 4, true);
        // The 64-bit form is RVA based and stores its own address, which settles the matter.
        let ty = match (x64, d(0)?) {
            (true, 1) if img.base.checked_add(d(5)?) == Some(locator) => img.base.wrapping_add(d(3)?),
            (false, 0) => d(3)?,
            _ => return None,
        };
        let raw = cstr(snap, img.va_to_offset(ty)? + 2 * img.arch.ptr_size() as u64)?;
        raw.starts_with(".?A").then(|| msvc_class(&raw))
    }

    /// Name behind an Itanium ABI `std::type_info`.
    fn itanium_name(&self, info: u64) -> Option<String> {
        let (snap, n) = (self.input.snap, self.img.arch.ptr_size());
        let at = self.img.va_to_offset(info)?;
        let name = read(snap, at + n as u64, n, self.w.le)?;
        itanium_class(&cstr(snap, self.img.va_to_offset(name)?)?)
    }

    /// Import lookup and address tables: RVAs of a hint followed by the function name.
    fn imports(&self) -> Option<Insight> {
        let (w, img) = (self.w, self.img);
        if !is_pe(img) || !w.mapped || w.exec {
            return None;
        }
        let n = img.arch.ptr_size();
        let slot = w.slot(n)?;
        let name = |v: u64| -> Option<(u64, String)> {
            let at = (v >= 0x1000 && v < 1 << 31).then(|| img.va_to_offset(img.base.wrapping_add(v))).flatten()?;
            let s = cstr(self.input.snap, at + 2)?;
            (s.len() >= 3 && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"_?@$.<>".contains(&c))).then_some((at, s))
        };
        let v = w.uint(slot, n, true)?;
        let (at, s) = name(v)?;
        let r = run(w, slot, n, |v| v >> (n * 8 - 1) == 1 || name(v).is_some());
        let here = img.offset_to_va(w.off(slot))?;
        let dll = img.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.va == here).map(|s| s.detail.clone());
        // Without the loader's own table to confirm it, ask for neighbours that agree.
        if dll.is_none() && r.len() / n < 3 {
            return None;
        }
        // The names of exports look the same but for the number in front of each.
        if dll.is_none() && super::table(self.input, w, slot, w.le).is_some_and(|(t, _)| matches!(t.beside, Some(links::Beside::Exports(..)))) {
            return None;
        }
        let title = if dll.is_some() { format!("Import slot for {s}") } else { format!("Import by name: {s}") };
        let detail = format!("{}, entry {} of {}", dll.unwrap_or_else(|| "Import lookup table".into()), (slot - r.start) / n, r.len() / n);
        Some(insight("layout.import", title, detail, w.span(slot..slot + n), 0.98, Some(("Go to name", Suggestion::Goto(at)))))
    }

    /// Control flow guard tables: sorted RVAs, each followed by the same number of flag bytes.
    /// The load configuration says where they are.
    fn guard(&self) -> Option<Insight> {
        let (w, img, snap) = (self.w, self.img, self.input.snap);
        let here = self.here()?;
        let config = self.directory(LOAD_CONFIG)?;
        let at = img.va_to_offset(img.base.wrapping_add(config.start))?;
        let size = read(snap, at, 4, true)?;
        let wide = img.format == "PE32+";
        let n = if wide { 8 } else { 4 };
        // Older linkers wrote a shorter structure.
        let field = |o: u64, n: usize| read(snap, at + o, n, true).filter(|_| o + n as u64 <= size);
        let (flags, tables) = if wide { (0x90, [(0x80, 0x88), (0xB0, 0xB8), (0x108, 0x110)]) } else { (0x58, [(0x50, 0x54), (0x70, 0x74), (0xA4, 0xA8)]) };
        let stride = 4 + (field(flags, 4)? >> 28);
        let kinds = [("CFG call target", "control flow guard"), ("CFG long jump target", "long jump"), ("EH continuation target", "EH continuation")];
        for ((table, count), (kind, list)) in tables.into_iter().zip(kinds) {
            let (Some(va), Some(count)) = (field(table, n), field(count, n)) else { continue };
            let Some(delta) = va.checked_sub(img.base).and_then(|start| here.checked_sub(start)) else { continue };
            if va == 0 || delta / stride >= count {
                continue;
            }
            let i = w.cur.checked_sub((delta % stride) as usize)?;
            let to = img.base.wrapping_add(w.uint(i, 4, true)?);
            section(img, to).filter(|s| s.exec)?;
            let detail = format!("Entry {} of {count} in the {list} table", delta / stride);
            let place = self.describe(to);
            return Some(insight("layout.guard", format!("{kind} {}", place.strip_prefix("code ").unwrap_or(&place)), detail, w.span(i..i + stride as usize), 0.98, self.goto(to)));
        }
        None
    }

    /// Base relocations: a page, a block size, then 4-bit types with 12-bit offsets.
    fn relocation(&self) -> Option<Insight> {
        let (w, img, snap) = (self.w, self.img, self.input.snap);
        let sec = img.section_at(w.off(w.cur)).filter(|s| is_pe(img) && s.name == ".reloc")?;
        let (cursor, mut at) = (w.off(w.cur), sec.offset);
        for _ in 0..8192 {
            let page = read(snap, at, 4, true)?;
            let size = read(snap, at + 4, 4, true)?;
            if size < 8 || size % 2 != 0 || size > 0x4000 || page & 0xFFF != 0 {
                return None;
            }
            if cursor >= at + size {
                at += size;
                continue;
            }
            let entries = (size - 8) / 2;
            let title = format!("Relocations for {:X}", img.base.wrapping_add(page));
            if cursor < at + 8 {
                let next = ("Next block", Suggestion::Goto((at + size).min(snap.len())));
                return Some(insight("layout.reloc", title, format!("{entries} entries in this block"), at..at + size, 0.98, Some(next)));
            }
            let slot = at + (cursor - at) / 2 * 2;
            let e = read(snap, slot, 2, true)?;
            let va = img.base.wrapping_add(page + (e & 0xFFF));
            let what = match e >> 12 {
                0 => return Some(insight("layout.reloc", title, "This entry only pads the block", at..at + size, 0.98, None)),
                3 => "32-bit pointer",
                10 => "64-bit pointer",
                _ => "value",
            };
            let to = img.va_to_offset(va).and_then(|o| read(snap, o, if e >> 12 == 10 { 8 } else { 4 }, true));
            let to = to.map_or(String::new(), |t| format!(" to {}", self.describe(t)));
            return Some(insight("layout.reloc", title, format!("This entry adjusts the {what} at {va:X}{to}"), slot..slot + 2, 0.98, self.goto(va)));
        }
        None
    }

    /// Import descriptors: lookup table, two unused words, library name and address table.
    fn descriptor(&self) -> Option<Insight> {
        let (w, img) = (self.w, self.img);
        if !is_pe(img) || w.exec {
            return None;
        }
        let slot = w.slot(4)?;
        (0..5).filter_map(|k| slot.checked_sub(4 * k)).find_map(|i| {
            let f = |k: usize| w.uint(i + 4 * k, 4, true);
            let table = f(4).filter(|&v| v >= 0x1000)?;
            let name = cstr(self.input.snap, img.va_to_offset(img.base.wrapping_add(f(3).filter(|&v| v >= 0x1000)?))?)?;
            let known = [".dll", ".sys", ".exe", ".drv", ".ocx"].iter().any(|e| name.to_ascii_lowercase().ends_with(e));
            let first = img.symbols.iter().any(|s| s.kind == SymbolKind::Import && s.va == img.base.wrapping_add(table));
            (known && first).then(|| {
                let detail = format!("Its address table is at {:X}", img.base.wrapping_add(table));
                insight("layout.imports", format!("Import descriptor for {}", shorten(&name)), detail, w.span(i..i + 20), 0.98, self.goto(img.base.wrapping_add(table)).map(|(_, s)| ("Go to table", s)))
            })
        })
    }

    /// x64 exception directory: begin, end and unwind info RVAs.
    fn unwind(&self) -> Option<Insight> {
        let (w, img) = (self.w, self.img);
        let d = self.directory(EXCEPTIONS).filter(|_| img.arch == Arch::X64)?;
        let start = w.cur.checked_sub(((self.here()? - d.start) % 12) as usize)?;
        let (b, e) = (w.uint(start, 4, true)?, w.uint(start + 4, 4, true)?);
        let va = img.base.wrapping_add(b);
        // The directory may be patched, or padded with zeroes.
        if b >= e || section(img, va).is_none_or(|s| !s.exec) {
            return None;
        }
        let detail = format!("Exception directory, function {va:X}..{:X}", img.base.wrapping_add(e));
        Some(insight("layout.unwind", format!("Unwind entry for {}", self.describe(va)), detail, w.span(start..start + 12), 0.98, self.goto(va)))
    }

    fn jump_table(&self) -> Option<Insight> {
        let (w, img) = (self.w, self.img);
        let slot = w.slot(4)?;
        let v = w.uint(slot, 4, w.le)?;
        let va = |i: usize| img.offset_to_va(w.off(i));
        if w.exec {
            // MSVC keeps tables of image-relative targets right behind the function.
            if !is_pe(img) || img.arch.ptr_size() != 8 {
                return None;
            }
            let sec = section(img, va(slot)?)?;
            let rva = va(slot)?.checked_sub(img.base)?;
            let near = |t: u64| t.abs_diff(rva) < 0x8000 && t.checked_sub(sec.va.wrapping_sub(img.base)).is_some_and(|d| d < sec.vsize);
            let r = run(w, slot, 4, near);
            let at = |i: usize| w.uint(i, 4, true).unwrap_or(0);
            let varied = r.clone().step_by(4).any(|i| at(i) != v);
            let start = rva - (slot - r.start) as u64;
            // Targets inside the table itself would mean these are plain numbers.
            let inside = r.clone().step_by(4).any(|i| (start..start + r.len() as u64).contains(&at(i)));
            return (r.len() >= 16 && varied && !inside).then(|| self.table("layout.jumptable", format!("Jump table, {} entries", r.len() / 4), r, slot, 4, img.base.wrapping_add(v), 0.93));
        }
        // GCC and Clang keep them in read-only data, relative to the start of the table.
        if img.arch.ptr_size() != 8 || !(0x40..1 << 28).contains(&(v as i32 as i64).abs()) {
            return None;
        }
        if img.section_at(w.off(slot)).is_some_and(|s| s.name == ".rsrc") {
            return None;
        }
        let sext = |i: usize| w.uint(i, 4, w.le).map(|v| v as u32 as i32 as i64);
        let to = |base: usize, i: usize| Some(va(base)?.wrapping_add_signed(sext(i)?));
        let exec = |t: u64| section(img, t).is_some_and(|s| s.exec);
        let good = |base: usize, i: usize| to(base, i).is_some_and(exec);
        // The first entry is relative to itself, so walk back while that keeps working.
        let mut start = None;
        let (mut loaded, mut searches) = (false, 0);
        for k in 0..300 {
            let Some(s) = slot.checked_sub(4 * k).filter(|&s| good(s, s)) else { break };
            if good(s, slot) && self.block_start(to(s, s)?) && self.block_start(to(s, slot)?) {
                // Code that loads this very address settles it.
                if img.arch == Arch::X64 {
                    searches += 1;
                    if self.loads(to(s, slot)?, va(s)?) {
                        (start, loaded) = (Some((s, 100)), true);
                        break;
                    }
                    if searches == 48 {
                        return None;
                    }
                    continue;
                }
                // Entries around the cursor decide; those of a neighbouring table miss.
                let from = s + 4 * k.saturating_sub(12);
                let n = (0..24).take_while(|&j| good(s, from + 4 * j)).count();
                let varied = (1..n).filter(|&j| sext(from + 4 * j) != sext(from + 4 * j - 4)).count();
                let hits = (0..n).filter(|&j| to(s, from + 4 * j).is_some_and(|t| self.block_start(t))).count();
                if n >= 4 && varied >= 3 && hits * 5 >= n * 4 && start.is_none_or(|(_, best)| hits * 100 / n >= best) {
                    start = Some((s, hits * 100 / n));
                }
            }
        }
        let (s, ..) = start?;
        // Another table with its own base may follow; its entries miss under ours.
        let hit = |k: usize| to(s, s + 4 * k).is_some_and(|t| exec(t) && self.block_start(t));
        let n = (0..MAX).take_while(|&k| hit(k) || hit(k + 1) || hit(k + 2)).count();
        if s + 4 * n <= slot {
            return None;
        }
        let title = if n < 3 { "Jump table".into() } else { format!("Jump table, {n} entries") };
        Some(self.table("layout.jumptable", title, s..s + 4 * n, slot, 4, to(s, slot)?, if loaded { 0.97 } else { 0.85 }))
    }

    /// Does an instruction in the code leading up to `near` take the address of `table`?
    fn loads(&self, near: u64, table: u64) -> bool {
        let Some(o) = self.img.va_to_offset(near) else { return false };
        let from = o.saturating_sub(12 << 10);
        let code = self.input.snap.slice(from..o);
        // lea r64, [rip + disp32]
        (1..code.len().saturating_sub(5)).any(|i| {
            code[i] == 0x8D && code[i + 1] & 0xC7 == 5 && code[i - 1] & 0xFB == 0x48 && {
                let disp = i32::from_le_bytes([code[i + 2], code[i + 3], code[i + 4], code[i + 5]]);
                near.wrapping_sub(o - from).wrapping_add(i as u64 + 6).wrapping_add_signed(disp as i64) == table
            }
        })
    }

    /// Does control flow plausibly begin here because the previous block cannot fall through?
    fn block_start(&self, va: u64) -> bool {
        let Some(o) = self.img.va_to_offset(va).filter(|&o| o >= 5) else { return false };
        let b = self.input.snap.slice(o - 5..o + 4);
        if b.len() < 9 {
            return false;
        }
        // Filler between functions would accept anything.
        if matches!(b[5], 0xCC | 0x90 | 0) {
            return false;
        }
        match self.img.arch {
            Arch::X86 | Arch::X64 => b[0] == 0xE9 || b[3] == 0xEB || matches!(b[4], 0xC3 | 0xCC | 0x90) || b[3..5] == [0x0F, 0x0B] || b[3] == 0xFF && b[4] & 0xF8 == 0xE0,
            // `b`, `ret` or `br` just before.
            Arch::Arm64 => b[4] & 0xFC == 0x14 || b[3..5] == [0x5F, 0xD6] || b[3..5] == [0x1F, 0xD6],
            _ => false,
        }
    }

    /// Tables of 32-bit image-relative addresses, and single ones that hit a function exactly.
    fn rvas(&self) -> Option<Insight> {
        let (w, img) = (self.w, self.img);
        if w.exec {
            return None;
        }
        let slot = w.slot(4)?;
        let v = w.uint(slot, 4, true)?;
        // In the memory of a program these count from the module they are in.
        let module = |t: &links::Table| t.size == 4 && t.from == links::From::Anchor(Anchor::Module);
        if let Some((t, Some(to))) = super::table(self.input, w, slot, w.le).filter(|(t, _)| module(t)) {
            let place = if t.before { "This entry".into() } else { format!("Entry {}", (w.off(slot) - t.range.start) / 4) };
            let detail = format!("{place} is {}", self.describe(t.base.wrapping_add(v)));
            return Some(insight("layout.rvas", t.say(), detail, t.range, 0.93, Some(("Follow", Suggestion::Goto(to)))));
        }
        if !is_pe(img) {
            return None;
        }
        let first = img.sections.iter().filter(|s| s.va != 0 && s.name != "headers").map(|s| s.va).min()?.checked_sub(img.base)?;
        let ok = |v: u64| v >= first && section(img, img.base.wrapping_add(v)).is_some();
        if !ok(v) {
            return None;
        }
        let va = img.base.wrapping_add(v);
        let named = img.name_at(va).filter(|_| section(img, va).is_some_and(|s| s.exec))?;
        Some(insight("layout.pointer", format!("RVA of {named}"), format!("Image base plus {v:X} is exactly that function"), w.span(slot..slot + 4), 0.85, self.goto(va)))
    }
}

/// Most functions the vtable of a class is believed to have. Functions that follow without
/// type information of their own belong to something else: in 28,000 tables of Windows files
/// these limits claim one slot in a hundred too many.
fn slots(class: &str) -> usize {
    let own = class.strip_prefix("std::");
    match own {
        _ if class == "type_info" => 1,
        Some(n) if ["exception", "error", "bad_", "failure"].iter().any(|w| n.contains(w)) => 2,
        Some(_) => 8,
        None if class.ends_with("@std@@") => 8,
        None => 64,
    }
}

fn read(snap: &Snapshot, at: u64, n: usize, le: bool) -> Option<u64> {
    let b = snap.slice(at..at.saturating_add(n as u64));
    (b.len() == n).then(|| super::uint(&b, le)).flatten()
}

fn cstr(snap: &Snapshot, at: u64) -> Option<String> {
    let b = snap.slice(at..at.saturating_add(512));
    let n = b.iter().position(|&c| c == 0)?;
    b[..n].iter().all(|&c| super::printable(c)).then(|| b[..n].iter().map(|&c| c as char).collect())
}

/// `.?AVInner@Outer@@` to `Outer::Inner`. Templates stay decorated rather than half decoded.
fn msvc_class(raw: &str) -> String {
    let body = raw.get(4..).unwrap_or(raw).trim_end_matches('@');
    if body.contains('?') || body.contains("@@") {
        return shorten(raw);
    }
    shorten(&body.split('@').rev().collect::<Vec<_>>().join("::"))
}

/// `N5Outer5InnerE` to `Outer::Inner`.
fn itanium_class(raw: &str) -> Option<String> {
    let raw = raw.trim_start_matches('*');
    let mut rest = raw.strip_prefix('N').unwrap_or(raw);
    let mut parts = vec![];
    while rest.starts_with(|c: char| c.is_ascii_digit()) {
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        let n: usize = rest[..digits].parse().ok()?;
        parts.push(rest.get(digits..digits.checked_add(n)?)?);
        rest = &rest[digits + n..];
    }
    match rest {
        _ if parts.is_empty() => None,
        "" | "E" => Some(shorten(&parts.join("::"))),
        // Template arguments follow.
        _ => Some(shorten(raw)),
    }
}

fn shorten(s: &str) -> String {
    if s.chars().count() > 60 { s.chars().take(59).chain(['…']).collect() } else { s.into() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn class_names() {
        assert_eq!(super::msvc_class(".?AVInner@Outer@@"), "Outer::Inner");
        assert_eq!(super::msvc_class(".?AV?$vec@H@std@@"), ".?AV?$vec@H@std@@");
        assert_eq!(super::itanium_class("N5Outer5InnerE").as_deref(), Some("Outer::Inner"));
        assert_eq!(super::itanium_class("3Foo").as_deref(), Some("Foo"));
        assert_eq!(super::itanium_class("99Foo"), None);
        assert_eq!(super::itanium_class("i"), None);
    }
}
