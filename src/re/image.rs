//! One model for PE, ELF and Mach-O: sections, names and offset/VA mapping.
use super::{seen::Build, sym::Source};
use crate::core::jobs::Token;
use goblin::{Object, elf, mach, options::ParseMode, pe};
use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X86,
    X64,
    Arm,
    Arm64,
    Other,
}

impl Arch {
    pub fn label(self) -> &'static str {
        ["x86", "x64", "ARM", "ARM64", "unknown"][self as usize]
    }
    pub fn is_x86(self) -> bool {
        matches!(self, Arch::X86 | Arch::X64)
    }
    pub fn ptr_size(self) -> usize {
        if matches!(self, Arch::X64 | Arch::Arm64) { 8 } else { 4 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Section {
    pub name: String,
    pub offset: u64,
    pub size: u64,
    pub va: u64,
    pub vsize: u64,
    pub read: bool,
    pub write: bool,
    pub exec: bool,
}

impl Section {
    pub fn range(&self) -> Range<u64> {
        self.offset..self.offset.saturating_add(self.size)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SymbolKind {
    Import,
    Export,
    #[default]
    Symbol,
}

/// `library!name` as its two parts. The name can be missing while it is still typed.
pub fn qualified(text: &str) -> Option<(&str, &str)> {
    let (library, name) = text.trim().trim_matches('"').split_once('!')?;
    let plain = |c: char| c.is_alphanumeric() || "_-.+()".contains(c) || c == ' ' && library.contains('.');
    // `a!=b` is a question.
    (!library.is_empty() && library.chars().all(plain) && !name.starts_with(['=', ' '])).then_some((library, name))
}

/// Whether a module is called so, with or without the ending.
pub fn is_library(module: &str, name: &str) -> bool {
    module.eq_ignore_ascii_case(name) || module.rsplit_once('.').is_some_and(|m| m.0.eq_ignore_ascii_case(name))
}

#[derive(Clone, Debug, Default)]
pub struct Symbol {
    /// Readable name; see `raw` for the mangled one.
    pub name: String,
    pub kind: SymbolKind,
    pub va: u64,
    /// Library for imports, forwarder target for re-exports, signature or evidence otherwise.
    pub detail: String,
    /// Size in bytes, 0 if unknown.
    pub size: u32,
    pub source: Source,
    /// The mangled name, when `name` was made from one.
    pub raw: Option<Box<str>>,
}

/// A named part of the file that is not a section, such as a header.
#[derive(Clone, Debug)]
pub struct Region {
    pub name: String,
    pub range: Range<u64>,
}

/// A program or library in memory, which its own offsets count from.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Module {
    pub name: String,
    /// Addresses.
    pub range: Range<u64>,
    /// How its start was found, when no headers or lists say so.
    pub why: String,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub format: &'static str,
    pub arch: Arch,
    pub big_endian: bool,
    pub base: u64,
    pub entry: Option<u64>,
    pub sections: Vec<Section>,
    pub symbols: Vec<Symbol>,
    pub regions: Vec<Region>,
    /// In order of address. Empty where nobody made a list, as in a running program.
    pub modules: Vec<Module>,
    /// Short facts worth seeing first: mitigations, build time, PDB path.
    pub facts: Vec<(&'static str, String)>,
    /// Which build of a PE file this is. The same as `dbg::Module::build` when it is loaded.
    pub build: Option<Build>,
    /// Whole programs inside of this file, such as in a resource, with places as in this file.
    /// Offsets and addresses in them count from their own start.
    pub programs: Vec<(Range<u64>, Arc<Image>)>,
    /// Where in the file it starts. Not 0 for a program inside of another file.
    pub start: u64,
    /// Where the loader adjusts an address when the module moves, in order. None if the file
    /// does not say.
    pub relocated: Option<Arc<[u64]>>,
    /// VA to name, sorted, for labelling code.
    pub(super) names: Vec<(u64, String)>,
    pub(super) index: Index,
}

/// Section numbers in order of position, for memory dumps with their thousands of ranges.
/// Empty when there are few, or when they overlap and the first in the file has to win.
#[derive(Clone, Debug, Default)]
pub(super) struct Index {
    by_offset: Vec<u32>,
    by_va: Vec<u32>,
}

impl Index {
    fn new(sections: &[Section]) -> Self {
        let order = |place: fn(&Section) -> (u64, u64)| {
            let mut v: Vec<u32> = (0..sections.len() as u32).filter(|&i| place(&sections[i as usize]).1 > 0).collect();
            v.sort_by_key(|&i| place(&sections[i as usize]).0);
            let apart = v.windows(2).all(|w| {
                let (start, len) = place(&sections[w[0] as usize]);
                start.saturating_add(len) <= place(&sections[w[1] as usize]).0
            });
            if apart { v } else { vec![] }
        };
        if sections.len() <= 64 {
            return Self::default();
        }
        Self { by_offset: order(|s| (s.offset, s.size)), by_va: order(|s| (s.va, if s.va == 0 { 0 } else { s.vsize.max(1) })) }
    }
}

impl Image {
    /// The sections that may hold `pos`: one if there is an index, else all.
    fn near(&self, order: &[u32], start: fn(&Section) -> u64, pos: u64) -> &[Section] {
        if order.is_empty() {
            return &self.sections;
        }
        let k = order.partition_point(|&i| self.sections.get(i as usize).is_some_and(|s| start(s) <= pos));
        k.checked_sub(1).and_then(|k| self.sections.get(order[k] as usize)).map_or(&[], std::slice::from_ref)
    }

    /// Whether this is the memory of a program rather than one file.
    pub fn is_memory(&self) -> bool {
        matches!(self.format, "Minidump" | "Running program")
    }

    /// What the bytes at `offset` belong to: a program inside of this file, or this one.
    pub fn inner(&self, offset: u64) -> &Image {
        self.programs.iter().rfind(|p| p.0.contains(&offset)).map_or(self, |p| &p.1)
    }

    /// Whether the loader adjusts an address at `va`. None if the file does not say.
    pub fn relocates(&self, va: u64) -> Option<bool> {
        self.relocated.as_ref().map(|r| r.binary_search(&va).is_ok())
    }

    /// Takes over the table of relocations that is `rva` from the base.
    pub(super) fn read_relocations(&mut self, data: &[u8], rva: u64, size: u64) {
        let start = self.va_to_offset(self.base.wrapping_add(rva)).filter(|_| rva != 0);
        let table = start.and_then(|s| data.get(s as usize..s.saturating_add(size).min(data.len() as u64) as usize));
        let mut list: Vec<u64> = relocation_blocks(table.unwrap_or_default()).into_iter().map(|(r, _)| self.base.wrapping_add(r as u64)).collect();
        list.sort_unstable();
        self.relocated = (!list.is_empty()).then(|| list.into());
    }

    pub fn module_of(&self, va: u64) -> Option<&Module> {
        self.modules[..self.modules.partition_point(|m| m.range.start <= va)].last().filter(|m| va < m.range.end)
    }

    /// Sections of memory from the one that holds `va` down.
    pub fn before(&self, va: u64) -> impl Iterator<Item = &Section> {
        // Without an index there are few, or they overlap, which memory does not.
        let few = self.index.by_va.is_empty();
        let end = if few { self.sections.partition_point(|s| s.va <= va) } else { self.index.by_va.partition_point(|&i| self.sections[i as usize].va <= va) };
        (0..end).rev().map(move |i| &self.sections[if few { i } else { self.index.by_va[i] as usize }])
    }

    /// Where the memory from `va` on ends that has no gap.
    pub fn extent(&self, va: u64) -> u64 {
        let mut end = va;
        while let Some(s) = self.section_of(end) {
            end = s.va + s.vsize;
        }
        end
    }

    /// Lowest and highest mapped address.
    pub fn span(&self) -> Option<Range<u64>> {
        let of = |s: &Section| s.va..s.va.saturating_add(s.vsize);
        let order = &self.index.by_va;
        if let (Some(a), Some(b)) = (order.first(), order.last()) {
            return Some(of(self.sections.get(*a as usize)?).start..of(self.sections.get(*b as usize)?).end);
        }
        self.sections.iter().filter(|s| s.va != 0 && s.vsize > 0).map(of).reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
    }

    pub fn section_at(&self, offset: u64) -> Option<&Section> {
        self.near(&self.index.by_offset, |s| s.offset, offset).iter().find(|s| s.range().contains(&offset))
    }

    /// The section mapped at `va`, whether or not the file has bytes for it.
    pub fn section_of(&self, va: u64) -> Option<&Section> {
        self.near(&self.index.by_va, |s| s.va, va).iter().find(|s| s.va != 0 && va.checked_sub(s.va).is_some_and(|d| d < s.vsize))
    }

    /// Whether a library, with or without the ending of its name, has this symbol, or is where an import comes
    /// from. `own` is what the file is called. In the memory of a program every module is a section.
    pub fn within(&self, y: &Symbol, own: &str, library: &str) -> bool {
        let home = || if self.is_memory() { self.section_of(y.va).map_or("", |s| &s.name) } else { own };
        y.kind == SymbolKind::Import && is_library(&y.detail, library) || is_library(home(), library)
    }

    /// Up to where everything behind `offset` is in the same section as it, or in none.
    pub fn stretch(&self, offset: u64) -> u64 {
        let next = || self.sections.iter().map(|s| s.offset).filter(|&o| o > offset).min();
        self.section_at(offset).map(|s| s.range().end).or_else(next).unwrap_or(u64::MAX)
    }

    pub fn offset_to_va(&self, offset: u64) -> Option<u64> {
        self.near(&self.index.by_offset, |s| s.offset, offset).iter().find(|s| s.va != 0 && s.range().contains(&offset)).map(|s| s.va.wrapping_add(offset - s.offset))
    }

    pub fn va_to_offset(&self, va: u64) -> Option<u64> {
        self.near(&self.index.by_va, |s| s.va, va).iter().filter(|s| s.va != 0).find_map(|s| {
            let d = va.checked_sub(s.va)?;
            // Bytes past `vsize` are file padding, not mapped data.
            (d < s.size.min(s.vsize.max(1))).then_some(s.offset + d)
        })
    }

    pub fn name_at(&self, va: u64) -> Option<&str> {
        let i = self.names.partition_point(|n| n.0 < va);
        self.names.get(i).filter(|n| n.0 == va).map(|n| &*n.1)
    }

    /// The places with a name from `va` on, in order.
    pub fn named_from(&self, va: u64) -> impl Iterator<Item = u64> {
        self.names[self.names.partition_point(|n| n.0 < va)..].iter().map(|n| n.0)
    }

    /// The nearest place with a name at or before `va`.
    pub fn named_before(&self, va: u64) -> Option<&(u64, String)> {
        self.names[..self.names.partition_point(|n| n.0 <= va)].last()
    }

    /// Nearest preceding name in the same section, as `name+1C`. Functions are long, but
    /// data soon belongs to something else that merely has no name. What compilers leave about types is
    /// never larger than it has to be.
    pub fn locate(&self, va: u64) -> Option<String> {
        let (at, name) = self.named_before(va)?;
        let sec = self.section_of(va)?;
        let reach = if sec.exec { 0x10000 } else if name.contains("::RTTI_") { 1 } else { 0x100 };
        (*at >= sec.va && va - at < reach).then(|| if *at == va { name.clone() } else { format!("{name}+{:X}", va - at) })
    }

    pub fn resolve(&self, name: &str) -> Option<u64> {
        if name.eq_ignore_ascii_case("entry") {
            return self.va_to_offset(self.entry?);
        }
        if let Some(s) = self.sections.iter().find(|s| s.name.eq_ignore_ascii_case(name)) {
            return Some(s.offset);
        }
        let symbol = |same: &dyn Fn(&str) -> bool| self.symbols.iter().find(|s| same(&s.name)).map(|s| s.va);
        // The listing also names functions that are no symbols, such as `sub_1000`.
        let any = || self.names.iter().find(|n| n.1.eq_ignore_ascii_case(name)).map(|n| n.0);
        self.va_to_offset(symbol(&|n| n == name).or_else(|| symbol(&|n| n.eq_ignore_ascii_case(name))).or_else(any)?)
    }

    /// Memory of a running program.
    pub fn live(arch: Arch, base: u64, entry: Option<u64>, sections: Vec<Section>, symbols: Vec<Symbol>) -> Image {
        let empty = Image { format: "Running program", arch, big_endian: false, base, entry, sections, symbols: vec![], regions: vec![], modules: vec![], facts: vec![], build: None, programs: vec![], start: 0, relocated: None, names: vec![], index: Index::default() };
        empty.with_symbols(symbols)
    }

    /// Functions that no symbol names. The unwind table tells where they start.
    pub fn unnamed(&self) -> impl Iterator<Item = &(u64, String)> {
        self.names.iter().filter(|n| n.1.starts_with("sub_"))
    }

    /// The same image, where these names count for places that no symbol names.
    pub fn with_unnamed(mut self, names: impl IntoIterator<Item = (u64, String)>) -> Image {
        self.names.extend(names);
        self.finish()
    }

    /// The same image with more names. Where several name one address the most trusted wins,
    /// and a user's empty name removes them all.
    pub fn with_symbols(&self, extra: Vec<Symbol>) -> Image {
        let mut image = Image { symbols: Vec::with_capacity(self.symbols.len() + extra.len()), names: vec![], ..self.shallow() };
        // Readable forms of names in the headers take the place of the mangled ones.
        let mangled: std::collections::HashSet<(u64, &str)> = extra.iter().filter(|s| s.source == Source::File).filter_map(|s| Some((s.va, s.raw.as_deref()?))).collect();
        let mut all: Vec<Symbol> = self.symbols.iter().filter(|s| !mangled.contains(&(s.va, &*s.name))).cloned().collect();
        drop(mangled);
        all.extend(extra);
        all.sort_by(|a, b| a.va.cmp(&b.va).then(b.source.cmp(&a.source)));
        for s in all {
            let last = image.symbols.last().filter(|l| l.va == s.va && s.va != 0);
            // One name per address, except that different exports and imports are all worth listing.
            let repeat = last.is_some_and(|l| l.source == Source::User || s.source == Source::Derived || (s.kind == SymbolKind::Symbol) || l.name == s.name);
            if !repeat {
                image.symbols.push(s);
            } else if let Some(l) = image.symbols.last_mut() {
                // Keep what the lesser source knew and the better one did not.
                if l.kind == SymbolKind::Symbol && s.kind != SymbolKind::Symbol {
                    l.kind = s.kind;
                }
                if l.detail.is_empty() {
                    l.detail = s.detail;
                }
                l.size = l.size.max(s.size);
                l.raw = l.raw.take().or(s.raw);
            }
        }
        image.symbols.retain(|s| !s.name.is_empty());
        let had: std::collections::HashSet<u64> = self.symbols.iter().map(|s| s.va).collect();
        image.names = self.names.iter().filter(|n| !had.contains(&n.0)).cloned().collect();
        image.finish()
    }

    /// The same image with a module that no list or headers told of, and the directories in it.
    pub fn with_module(&self, m: Module, directories: Vec<Region>) -> Image {
        let mut image = self.clone();
        image.modules.retain(|o| o.range.start >= m.range.end || m.range.start >= o.range.end);
        image.modules.push(m);
        image.regions.retain(|r| directories.iter().all(|d| d.range != r.range));
        image.regions.extend(directories);
        image.modules.sort_by_key(|m| m.range.start);
        image
    }

    fn shallow(&self) -> Image {
        Image { symbols: vec![], names: vec![], ..self.clone() }
    }

    fn finish(mut self) -> Self {
        // Crafted headers can describe sections that wrap around. Cut those off here, so that
        // `offset + size` and `va + vsize` are safe everywhere else.
        for s in &mut self.sections {
            s.size = s.size.min(u64::MAX - s.offset);
            s.vsize = s.vsize.min(u64::MAX - s.va);
        }
        let mut names: Vec<(u64, String)> = self.symbols.iter().filter(|s| s.va != 0 && !s.name.is_empty()).map(|s| (s.va, s.name.clone())).collect();
        if let Some(e) = self.entry {
            names.push((e, "entry".into()));
        }
        names.append(&mut self.names);
        names.sort_by_key(|n| n.0);
        names.dedup_by_key(|n| n.0);
        self.names = names;
        self.index = Index::new(&self.sections);
        self
    }
}

/// Parse an executable. `None` when the bytes are not a recognised format.
pub fn parse(data: &[u8]) -> Option<Image> {
    parse_with(data, &Token::default())
}

/// The same for the background: a file of no known format is searched for the tables of a module,
/// which may take seconds.
pub fn parse_with(data: &[u8], token: &Token) -> Option<Image> {
    let mut image = known(data).or_else(|| super::links::bases::image(data, token))?;
    // In memory the headers of each module are all it takes.
    if !image.is_memory() {
        image.programs = super::links::module::programs(data, token);
    }
    Some(image)
}

/// An executable of a known format at the start of `data`.
pub(super) fn known(data: &[u8]) -> Option<Image> {
    // Malformed samples are normal here; a parser panic must not take the editor down.
    std::panic::catch_unwind(|| parse_inner(data)).ok().flatten().map(Image::finish)
}

fn from_pe_bytes(data: &[u8]) -> Option<Image> {
    let opts = pe::options::ParseOptions::default().with_parse_mode(ParseMode::Permissive).with_parse_resources(false);
    pe::PE::parse_with_opts(data, &opts).ok().map(|p| from_pe(&p, data))
}

fn parse_inner(data: &[u8]) -> Option<Image> {
    if data.starts_with(b"MZ") {
        return from_pe_bytes(data);
    }
    // Some programs wipe those two letters and nothing else.
    if super::links::module::nt_headers(data).is_some() {
        return from_pe_bytes(&[b"MZ", &data[2..]].concat());
    }
    if data.starts_with(b"MDMP") {
        return super::minidump::parse(data);
    }
    match Object::parse(data).ok()? {
        Object::Elf(e) => Some(from_elf(&e)),
        Object::Mach(mach::Mach::Binary(m)) => Some(from_mach(&m, 0)),
        Object::Mach(mach::Mach::Fat(f)) => {
            let arches = f.arches().ok()?;
            // Prefer a slice we can disassemble.
            let pick = arches.iter().position(|a| a.cputype() == mach::cputype::CPU_TYPE_ARM64).unwrap_or(0);
            let mach::SingleArch::MachO(m) = f.get(pick).ok()? else { return None };
            Some(from_mach(&m, arches[pick].offset as u64))
        }
        _ => None,
    }
}

/// Which build of a file a PE is. `read` answers by rva and returns how much was there, so that the
/// engine can ask the program's memory and get what the file says.
pub fn build(read: &dyn Fn(u64, &mut [u8]) -> usize) -> Option<Build> {
    let u32 = |rva: u64| {
        let mut b = [0; 4];
        (read(rva, &mut b) == 4).then(|| u32::from_le_bytes(b))
    };
    if u32(0)? as u16 != 0x5A4D {
        return None;
    }
    let pe = u32(0x3C)? as u64;
    if u32(pe)? != 0x4550 {
        return None;
    }
    let optional = pe + 24;
    let directories = optional + if u32(optional)? as u16 == 0x20B { 112 } else { 96 };
    let codeview = || {
        let (rva, size) = (u32(directories + 6 * 8)? as u64, u32(directories + 6 * 8 + 4)?);
        let entry = (0..(size / 28).min(32) as u64).map(|i| rva + i * 28).find(|e| u32(e + 12) == Some(2))?;
        let mut b = [0; 24];
        let at = u32(entry + 20).filter(|a| *a != 0)?;
        (read(at as u64, &mut b) == b.len() && b.starts_with(b"RSDS")).then(|| (b[4..20].try_into().unwrap(), u32::from_le_bytes(b[20..].try_into().unwrap())))
    };
    Some(Build { stamp: u32(pe + 8)?, size: u32(optional + 56)?, sum: u32(optional + 64)?, debug: codeview() })
}

/// Where the loader adds the slide: rva and size of each field, in the order of the table. `read` is
/// that of `build`, and the table is the same in memory and on disk.
pub fn relocations(read: &dyn Fn(u64, &mut [u8]) -> usize) -> Vec<(u32, u8)> {
    let u32 = |rva: u64| {
        let mut b = [0; 4];
        (read(rva, &mut b) == 4).then(|| u32::from_le_bytes(b))
    };
    let table = || {
        let optional = u32(0x3C)? as u64 + 24;
        let at = optional + if u32(optional)? as u16 == 0x20B { 112 } else { 96 } + 5 * 8;
        Some((u32(at)? as u64, u32(at + 4)?))
    };
    // No image can be larger than 4 GB, and a table is a small part of it.
    let Some((from, len)) = table().filter(|t| t.0 != 0 && t.1 < 64 << 20) else { return vec![] };
    let mut b = vec![0; len as usize];
    let there = read(from, &mut b);
    relocation_blocks(&b[..there])
}

/// Add `by` to the relocated fields that lie wholly in `bytes`, which begin at `rva`. `fields` are
/// sorted, as rva and size.
pub fn slide(bytes: &mut [u8], rva: u32, fields: &[(u32, u8)], by: u64) {
    let from = fields.partition_point(|f| f.0 < rva);
    for &(at, size) in &fields[from..] {
        let at = (at - rva) as usize;
        if at >= bytes.len() {
            break;
        }
        let Some(field) = bytes.get_mut(at..at + size as usize) else { continue };
        let mut v = [0; 8];
        v[..field.len()].copy_from_slice(field);
        field.copy_from_slice(&u64::from_le_bytes(v).wrapping_add(by).to_le_bytes()[..size as usize]);
    }
}

/// The entries of a table of relocations: blocks of a page, the size of the block, and entries of 4
/// bits for the kind and 12 for the place in the page.
fn relocation_blocks(mut rest: &[u8]) -> Vec<(u32, u8)> {
    let mut out = vec![];
    while let Some((head, _)) = rest.split_first_chunk::<8>() {
        let [page, size] = [0, 4].map(|i| u32::from_le_bytes(head[i..i + 4].try_into().unwrap()));
        let Some(block) = rest.get(8..size as usize) else { break };
        for e in block.chunks_exact(2).map(|e| u16::from_le_bytes([e[0], e[1]])) {
            let size = match e >> 12 {
                3 => 4,
                10 => 8,
                // Padding, or a kind that Windows does not use on these processors.
                _ => continue,
            };
            out.push((page.wrapping_add(e as u32 & 0xFFF), size));
        }
        rest = &rest[size as usize..];
    }
    out
}

fn yes(b: bool) -> String {
    if b { "yes" } else { "no" }.into()
}

fn from_pe(p: &pe::PE, data: &[u8]) -> Image {
    let at = |rva: u64| p.image_base.wrapping_add(rva);
    let coff = &p.header.coff_header;
    let arch = match coff.machine {
        0x14c => Arch::X86,
        0x8664 => Arch::X64,
        0x1c0 | 0x1c2 | 0x1c4 => Arch::Arm,
        0xaa64 => Arch::Arm64,
        _ => Arch::Other,
    };
    let len = data.len() as u64;
    let nt = p.header.dos_header.pe_pointer as u64;
    let table = nt + 24 + coff.size_of_optional_header as u64;
    let table_end = table + 40 * coff.number_of_sections as u64;

    let mut regions = vec![
        Region { name: "DOS header".into(), range: 0..0x40 },
        Region { name: "DOS stub".into(), range: 0x40..nt },
        Region { name: "NT headers".into(), range: nt..table },
        Region { name: "Section table".into(), range: table..table_end },
    ];
    regions.retain(|r| r.range.start < r.range.end && r.range.end <= len);

    let headers = p.header.optional_header.as_ref().map_or(0, |o| o.windows_fields.size_of_headers as u64);
    let mut sections = vec![];
    if headers > 0 {
        sections.push(Section { name: "headers".into(), size: headers.min(len), va: p.image_base, vsize: headers, read: true, ..Default::default() });
    }
    sections.extend(p.sections.iter().map(|s| Section {
        name: s.real_name.clone().unwrap_or_else(|| s.name().unwrap_or("?").trim_end_matches('\0').to_string()),
        offset: s.pointer_to_raw_data as u64,
        size: (s.size_of_raw_data as u64).min(len.saturating_sub(s.pointer_to_raw_data as u64)),
        va: at(s.virtual_address as u64),
        vsize: if s.virtual_size == 0 { s.size_of_raw_data } else { s.virtual_size } as u64,
        read: s.characteristics & 0x4000_0000 != 0,
        write: s.characteristics & 0x8000_0000 != 0,
        exec: s.characteristics & 0x2000_0000 != 0,
    }));

    let mut end = sections.iter().filter(|s| s.size > 0).map(|s| s.offset + s.size).max().unwrap_or(len);
    let mut facts = vec![];
    if let Some(o) = &p.header.optional_header {
        let c = o.windows_fields.dll_characteristics;
        let sub = match o.windows_fields.subsystem {
            1 => "native (driver)",
            2 => "GUI",
            3 => "console",
            10..=13 => "EFI",
            _ => "other",
        };
        facts.push(("Subsystem", sub.into()));
        facts.push(("ASLR", yes(c & 0x40 != 0)));
        facts.push(("DEP", yes(c & 0x100 != 0)));
        facts.push(("CFG", yes(c & 0x4000 != 0)));
        // For this directory alone the "RVA" is a file offset.
        let cert = o.data_directories.get_certificate_table().filter(|d| d.size > 0);
        facts.push(("Signed", yes(cert.is_some())));
        if let Some(c) = cert {
            let r = c.virtual_address as u64..c.virtual_address as u64 + c.size as u64;
            if r.start >= end && r.end <= len {
                if r.start > end {
                    regions.push(Region { name: "Overlay".into(), range: end..r.start });
                }
                end = r.end;
                regions.push(Region { name: "Certificate".into(), range: r });
            }
        }
    }
    if end < len {
        regions.push(Region { name: "Overlay".into(), range: end..len });
    }
    facts.push(("Built", crate::core::inspect::unix_time(coff.time_date_stamp as i64).unwrap_or_default()));
    if let Some(pdb) = p.debug_data.as_ref().and_then(|d| d.codeview_pdb70_debug_info.as_ref()) {
        facts.push(("PDB", String::from_utf8_lossy(pdb.filename).trim_end_matches('\0').to_string()));
    }

    let mut symbols: Vec<Symbol> = p
        .imports
        .iter()
        // Those imported by number get the name the library gives that number, if it is known.
        .map(|i| (i, i.name.strip_prefix("ORDINAL ").and_then(|n| n.parse().ok()).map(|n| super::sym::derive::ordinal(i.dll, n))))
        .map(|(i, known)| Symbol { name: known.unwrap_or_else(|| i.name.to_string()), kind: SymbolKind::Import, va: at(i.offset as u64), detail: i.dll.into(), ..Default::default() })
        .collect();
    symbols.extend(p.exports.iter().map(|e| Symbol {
        name: e.name.unwrap_or("(ordinal only)").into(),
        kind: SymbolKind::Export,
        va: if e.reexport.is_some() { 0 } else { at(e.rva as u64) },
        detail: match &e.reexport {
            Some(pe::export::Reexport::DLLName { export, lib }) => format!("{lib}.{export}"),
            Some(pe::export::Reexport::DLLOrdinal { ordinal, lib }) => format!("{lib}.#{ordinal}"),
            None => String::new(),
        },
        ..Default::default()
    }));

    // As the loader would map it.
    let build = build(&|rva, out| {
        let part = sections.iter().find_map(|s| {
            let d = at(rva).checked_sub(s.va).filter(|d| *d < s.size)?;
            data.get((s.offset + d) as usize..(s.offset + s.size) as usize)
        });
        let n = part.map_or(0, |p| p.len().min(out.len()));
        out[..n].copy_from_slice(&part.unwrap_or_default()[..n]);
        n
    });

    // x64 unwind data gives us every non-leaf function start, even without symbols.
    let mut names = vec![];
    if arch == Arch::X64 && let Some(ex) = &p.exception_data {
        // The compiler moves rarely used pieces of a function away. Those lead back to it.
        let whole = |f: &goblin::pe::exception::RuntimeFunction| !ex.get_unwind_info(*f, &p.sections).is_ok_and(|u| u.chained_info.is_some());
        names.extend(ex.functions().flatten().filter(whole).map(|f| at(f.begin_address as u64)).map(|va| (va, format!("sub_{va:X}"))));
    }

    let end = sections.iter().map(|s| s.va.saturating_add(s.vsize)).max().unwrap_or(p.image_base);
    let mut image = Image {
        format: if p.is_64 { "PE32+" } else { "PE32" },
        arch,
        big_endian: false,
        base: p.image_base,
        entry: (p.entry != 0).then(|| at(p.entry as u64)),
        sections,
        symbols,
        regions,
        modules: vec![Module { name: p.name.unwrap_or_default().into(), range: p.image_base..end.max(p.image_base), why: String::new() }],
        facts,
        build,
        programs: vec![],
        start: 0,
        relocated: None,
        names,
        index: Index::default(),
    };
    if let Some(d) = p.header.optional_header.as_ref().and_then(|o| o.data_directories.get_base_relocation_table()) {
        image.read_relocations(data, d.virtual_address as u64, d.size as u64);
    }
    image
}

fn from_elf(e: &elf::Elf) -> Image {
    use elf::{header::*, program_header::*, section_header::*, sym::*};
    let arch = match e.header.e_machine {
        EM_386 => Arch::X86,
        EM_X86_64 => Arch::X64,
        EM_ARM => Arch::Arm,
        EM_AARCH64 => Arch::Arm64,
        _ => Arch::Other,
    };
    let h = &e.header;
    let mut regions = vec![Region { name: "ELF header".into(), range: 0..h.e_ehsize as u64 }];
    let mut table = |name: &str, off: u64, n: u16, size: u16| {
        if n > 0 && off > 0 {
            regions.push(Region { name: name.into(), range: off..off.saturating_add(n as u64 * size as u64) });
        }
    };
    table("Program headers", h.e_phoff, h.e_phnum, h.e_phentsize);
    table("Section headers", h.e_shoff, h.e_shnum, h.e_shentsize);

    let mut sections: Vec<Section> = e
        .section_headers
        .iter()
        .filter(|s| s.sh_type != SHT_NULL)
        .map(|s| Section {
            name: e.shdr_strtab.get_at(s.sh_name).unwrap_or("?").into(),
            offset: s.sh_offset,
            size: if s.sh_type == SHT_NOBITS { 0 } else { s.sh_size },
            va: s.sh_addr,
            vsize: s.sh_size,
            read: s.sh_flags & SHF_ALLOC as u64 != 0,
            write: s.sh_flags & SHF_WRITE as u64 != 0,
            exec: s.sh_flags & SHF_EXECINSTR as u64 != 0,
        })
        .collect();
    if sections.is_empty() {
        // Stripped section table: fall back to loadable segments.
        sections.extend(e.program_headers.iter().filter(|p| p.p_type == PT_LOAD).enumerate().map(|(i, p)| Section {
            name: format!("LOAD{i}"),
            offset: p.p_offset,
            size: p.p_filesz,
            va: p.p_vaddr,
            vsize: p.p_memsz,
            read: p.is_read(),
            write: p.is_write(),
            exec: p.is_executable(),
        }));
    }

    let mut symbols = vec![];
    for (syms, strs, dynamic) in [(&e.dynsyms, &e.dynstrtab, true), (&e.syms, &e.strtab, false)] {
        for s in syms.iter() {
            let name = strs.get_at(s.st_name).unwrap_or("");
            if name.is_empty() || matches!(s.st_type(), STT_SECTION | STT_FILE | STT_TLS) {
                continue;
            }
            let import = s.st_shndx == 0;
            if import && !dynamic {
                continue;
            }
            let kind = if import { SymbolKind::Import } else if dynamic { SymbolKind::Export } else { SymbolKind::Symbol };
            // ARM marks Thumb functions with the low bit.
            let va = if arch == Arch::Arm && s.is_function() { s.st_value & !1 } else { s.st_value };
            symbols.push(Symbol { name: name.into(), kind, va, detail: String::new(), ..Default::default() });
        }
    }

    // Name GOT slots and PLT stubs so calls to imports read as such.
    let mut names = vec![];
    let dynname = |i: usize| e.dynsyms.get(i).and_then(|s| e.dynstrtab.get_at(s.st_name)).filter(|n| !n.is_empty()).map(|n| super::sym::debug::demangle(n).unwrap_or_else(|| n.into()));
    for r in e.pltrelocs.iter().chain(e.dynrelas.iter()) {
        if let Some(n) = dynname(r.r_sym) {
            names.push((r.r_offset, n));
        }
    }
    let find = |n: &str| sections.iter().find(|s| s.name == n);
    let stubs = match (find(".plt.sec"), find(".plt")) {
        (Some(s), _) => Some((s.va, 16)),
        (None, Some(s)) if arch == Arch::Arm64 => Some((s.va.wrapping_add(32), 16)),
        (None, Some(s)) if arch.is_x86() => Some((s.va.wrapping_add(16), 16)),
        _ => None,
    };
    if let Some((va, step)) = stubs {
        for (i, r) in e.pltrelocs.iter().enumerate() {
            if let Some(n) = dynname(r.r_sym) {
                names.push((va.wrapping_add(i as u64 * step), format!("{n}@plt")));
            }
        }
    }

    let stack = e.program_headers.iter().find(|p| p.p_type == PT_GNU_STACK);
    let relro = e.program_headers.iter().any(|p| p.p_type == PT_GNU_RELRO);
    let now = e.dynamic.as_ref().is_some_and(|d| d.info.flags & 8 != 0 || d.info.flags_1 & 1 != 0);
    let has = |n: &str| symbols.iter().any(|s| s.name.starts_with(n));
    let mut facts = vec![
        ("PIE", yes(h.e_type == ET_DYN)),
        ("NX", yes(stack.is_some_and(|p| !p.is_executable()))),
        ("RELRO", if !relro { "no" } else if now { "full" } else { "partial" }.into()),
        ("Canary", yes(has("__stack_chk_fail"))),
        ("Stripped", yes(e.syms.is_empty())),
    ];
    if let Some(i) = e.interpreter {
        facts.push(("Loader", i.into()));
    }
    if !e.libraries.is_empty() {
        facts.push(("Needs", e.libraries.join(", ")));
    }

    Image {
        format: if e.is_64 { "ELF64" } else { "ELF32" },
        arch,
        big_endian: !e.little_endian,
        base: e.program_headers.iter().filter(|p| p.p_type == PT_LOAD).map(|p| p.p_vaddr).min().unwrap_or(0),
        entry: (e.entry != 0).then_some(if arch == Arch::Arm { e.entry & !1 } else { e.entry }),
        sections,
        symbols,
        regions,
        modules: vec![],
        facts,
        build: None,
        programs: vec![],
        start: 0,
        relocated: None,
        names,
        index: Index::default(),
    }
}

fn from_mach(m: &mach::MachO, shift: u64) -> Image {
    use mach::cputype::*;
    let arch = match m.header.cputype() {
        CPU_TYPE_X86 => Arch::X86,
        CPU_TYPE_X86_64 => Arch::X64,
        CPU_TYPE_ARM => Arch::Arm,
        CPU_TYPE_ARM64 => Arch::Arm64,
        _ => Arch::Other,
    };
    let mut sections = vec![];
    let mut base = 0;
    for seg in m.segments.iter() {
        if seg.name().is_ok_and(|n| n == "__TEXT") {
            base = seg.vmaddr;
        }
        for (s, _) in seg.sections().unwrap_or_default() {
            // Zero-fill sections occupy no file space.
            let zero = matches!(s.flags & 0xFF, 1 | 0xC | 0x12);
            sections.push(Section {
                name: format!("{},{}", s.segname().unwrap_or("?"), s.name().unwrap_or("?")),
                offset: shift + s.offset as u64,
                size: if zero { 0 } else { s.size },
                va: s.addr,
                vsize: s.size,
                read: seg.initprot & 1 != 0,
                write: seg.initprot & 2 != 0,
                exec: s.flags & 0x8000_0400 != 0,
            });
        }
    }
    let mut symbols: Vec<Symbol> = m
        .imports()
        .unwrap_or_default()
        .iter()
        .map(|i| Symbol { name: i.name.into(), kind: SymbolKind::Import, va: i.address, detail: i.dylib.rsplit('/').next().unwrap_or("").into(), ..Default::default() })
        .collect();
    symbols.extend(m.exports().unwrap_or_default().iter().map(|x| Symbol { name: x.name.clone(), kind: SymbolKind::Export, va: base.wrapping_add(x.offset), detail: String::new(), ..Default::default() }));
    symbols.extend(
        m.symbols()
            .flatten()
            .filter(|(n, s)| !n.is_empty() && s.n_value != 0 && s.n_type & 0xE0 == 0)
            .map(|(n, s)| Symbol { name: n.into(), kind: SymbolKind::Symbol, va: s.n_value, detail: String::new(), ..Default::default() }),
    );
    let head = if m.is_64 { 32 } else { 28 };
    Image {
        format: if m.is_64 { "Mach-O 64" } else { "Mach-O 32" },
        arch,
        big_endian: !m.little_endian,
        base,
        entry: (m.entry != 0).then_some(if m.old_style_entry { m.entry } else { base.wrapping_add(m.entry) }),
        sections,
        symbols,
        regions: vec![
            Region { name: "Mach header".into(), range: shift..shift + head },
            Region { name: "Load commands".into(), range: shift + head..shift + head + m.header.sizeofcmds as u64 },
        ],
        modules: vec![],
        facts: vec![("PIE", yes(m.header.flags & 0x20_0000 != 0)), ("Libraries", m.libs.iter().filter(|l| **l != "self").count().to_string())],
        build: None,
        programs: vec![],
        start: 0,
        relocated: None,
        names: vec![],
        index: Index::default(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Our own test binary is a real executable that is always available.
    pub fn own_binary() -> Vec<u8> {
        std::fs::read(std::env::current_exe().unwrap()).unwrap()
    }

    #[test]
    fn parses_own_binary() {
        let img = parse(&own_binary()).expect("recognised");
        assert!(img.sections.iter().any(|s| s.exec));
        let e = img.va_to_offset(img.entry.unwrap()).unwrap();
        assert_eq!(img.offset_to_va(e), img.entry);
        assert_eq!(img.resolve("entry"), Some(e));
        assert!(img.symbols.iter().any(|s| s.kind == SymbolKind::Import && s.va != 0));
        assert_eq!(img.name_at(img.entry.unwrap()).is_some(), true);
        if cfg!(windows) {
            assert_eq!(img.format, "PE32+");
            assert_eq!(img.resolve(".text"), img.sections.iter().find(|s| s.name == ".text").map(|s| s.offset));
        }
    }

    /// Our own binary, claiming to be loaded at `base`.
    pub fn based_at(base: u64) -> Vec<u8> {
        let mut b = own_binary();
        let pe = u32::from_le_bytes(b[0x3C..0x40].try_into().unwrap()) as usize;
        b[pe + 48..pe + 56].copy_from_slice(&base.to_le_bytes());
        b
    }

    #[cfg(windows)]
    #[test]
    fn sections_that_wrap_around_are_cut_off() {
        let last = parse(&own_binary()).unwrap();
        let last = last.sections.iter().map(|s| s.va).max().unwrap() - last.base;
        for base in [0u64.wrapping_sub(last + 0x10), 0u64.wrapping_sub(last + 0x1000), 0xFFFF_FFFF_FFFF_0000] {
            let i = parse(&based_at(base)).expect("still recognised");
            assert!(i.sections.iter().all(|s| s.va.checked_add(s.vsize).is_some()));
            for s in &i.sections {
                i.offset_to_va(s.range().end.saturating_sub(1));
                i.locate(s.va);
            }
        }
    }

    #[test]
    fn many_sections_are_found_like_few() {
        let mut i = parse(&own_binary()).unwrap();
        i.sections = (0..300u64).map(|n| Section { offset: 0x1000 + (n * 7 % 300) * 0x100, size: 0x80, va: 0x7FF0_0000_0000 + n * 0x1000, vsize: 0x100, ..Default::default() }).collect();
        let slow = i.clone();
        i = i.finish();
        assert_eq!(slow.span(), i.span());
        assert_eq!((slow.index.by_va.len(), i.index.by_va.len(), i.index.by_offset.len()), (0, 300, 300));
        for k in 0..3000u64 {
            let (off, va) = (0xF00 + k * 0x2B, 0x7FEF_FFFF_F000 + k * 0x6D);
            assert_eq!(i.section_at(off).map(|s| s.va), slow.section_at(off).map(|s| s.va));
            assert_eq!(i.offset_to_va(off), slow.offset_to_va(off));
            assert_eq!(i.va_to_offset(va), slow.va_to_offset(va));
            assert_eq!(i.section_of(va).map(|s| s.va), slow.section_of(va).map(|s| s.va));
        }
    }

    #[test]
    fn survives_garbage_and_truncation() {
        assert!(parse(b"").is_none());
        assert!(parse(b"MZ").is_none());
        assert!(parse(&[0x7F, b'E', b'L', b'F', 2, 1, 1]).is_none());
        let bin = own_binary();
        for n in [0x40, 0x100, 0x200, 0x400, 0x1000, 0x5000] {
            let _ = parse(&bin[..n.min(bin.len())]);
        }
        // Flip header bytes; any answer is fine, a crash is not.
        let mut b = bin[..bin.len().min(1 << 20)].to_vec();
        for i in (0..0x400).step_by(7) {
            let old = b[i];
            b[i] ^= 0xFF;
            let _ = parse(&b);
            b[i] = old;
        }
    }
}
