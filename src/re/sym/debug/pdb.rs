//! Reads names, types and typed globals out of a PDB.
use super::{names, types::Records};
use crate::{
    core::jobs::Token,
    re::{
        image::{Arch, Image, Section, Symbol, SymbolKind},
        sym::Source as From,
        types::{Mark, Origin, Type, TypeLib, win32},
    },
};
use pdb2::{AddressMap, FallibleIterator, PDB, PdbInternalSectionOffset, Source, SourceSlice, SourceLanguage, SourceView, SymbolData, TypeIndex};
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    fmt, io,
    sync::{
        Arc,
        atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed},
    },
};

/// Hands out parts of the file. A hostile file can list one page a million times, so it
/// also limits how much may be asked for in all.
#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    data: &'a [u8],
    left: &'a AtomicI64,
}

impl<'a> Bytes<'a> {
    /// The whole file.
    pub fn all(self) -> &'a [u8] {
        self.data
    }
}

struct View(Vec<u8>);

impl fmt::Debug for Bytes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} bytes", self.data.len())
    }
}
impl fmt::Debug for View {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}
impl SourceView<'_> for View {
    fn as_slice(&self) -> &[u8] {
        &self.0
    }
}
impl<'a> Source<'a> for Bytes<'a> {
    fn view(&mut self, slices: &[SourceSlice]) -> io::Result<Box<dyn SourceView<'a> + Send + Sync>> {
        let short = || io::Error::from(io::ErrorKind::UnexpectedEof);
        let total: usize = slices.iter().map(|s| s.size).sum();
        if total > self.data.len() || self.left.fetch_sub(total as i64, Relaxed) < total as i64 {
            return Err(short());
        }
        let mut v = Vec::with_capacity(total);
        for s in slices {
            let part = usize::try_from(s.offset).ok().and_then(|at| self.data.get(at..)?.get(..s.size));
            v.extend_from_slice(part.ok_or_else(short)?);
        }
        tame(&mut v);
        Ok(Box::new(View(v)))
    }
}

/// `pdb2` makes room for as many arguments as a list in the tables of types claims to have, which can
/// be more than there is memory. Such a list becomes an empty one.
fn tame(stream: &mut [u8]) {
    let word = |s: &[u8], at: usize| s.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    // The size of the header, and the lowest number of a type.
    let mut at = word(stream, 4) as usize;
    if !(56..=1024).contains(&at) || word(stream, 8) < 0x1000 {
        return;
    }
    while let Some(&[a, b, kind, class, ..]) = stream.get(at..) {
        let len = u16::from_le_bytes([a, b]) as usize;
        // LF_ARGLIST, LF_SUBSTR_LIST
        if matches!(u16::from_le_bytes([kind, class]), 0x1201 | 0x1604) && word(stream, at + 4) as usize > len / 4 {
            stream.iter_mut().skip(at + 4).take(4).for_each(|b| *b = 0);
        }
        at += len + 2;
    }
}

fn plain(e: pdb2::Error) -> String {
    match e {
        pdb2::Error::UnrecognizedFileFormat => "it is not a PDB".into(),
        pdb2::Error::IoError(_) | pdb2::Error::UnexpectedEof | pdb2::Error::PageReferenceOutOfRange(_) => "it is cut short or damaged".into(),
        pdb2::Error::StreamNotFound(_) | pdb2::Error::StreamNameNotFound => "parts of it are missing".into(),
        _ => "it is damaged".into(),
    }
}

/// Run a parser that may panic on nonsense.
fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("it is damaged".into()))
}

fn check(data: &[u8]) -> Result<(), String> {
    if data.starts_with(b"BSJB") {
        return Err("it is a portable .NET PDB, which describes managed code only".into());
    }
    if !data.starts_with(b"Microsoft C/C++ ") {
        return Err("it is not a PDB".into());
    }
    Ok(())
}

/// GUID and age as symbol servers spell them.
///
/// The age that has to match is the one in the debug information stream. The one next to
/// the GUID also goes up when tools such as `pdbstr` touch the file.
pub fn key(data: &[u8]) -> Result<String, String> {
    check(data)?;
    guard(|| {
        let left = AtomicI64::new(data.len() as i64 * 4 + (1 << 20));
        let mut pdb = PDB::open(Bytes { data, left: &left }).map_err(plain)?;
        let info = pdb.pdb_information().map_err(plain)?;
        let age = pdb.debug_information().ok().and_then(|d| d.age()).unwrap_or(info.age);
        Ok(format!("{:X}{age:X}", info.guid.simple()))
    })
}

#[derive(Default)]
pub struct Contents {
    pub symbols: Vec<Symbol>,
    pub types: Option<Arc<TypeLib>>,
    pub marks: Vec<Mark>,
}

/// How much a record says about an address. Earlier ones win.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Global,
    Local,
    Thunk,
    Data,
    Public,
}

struct Name {
    va: u64,
    rank: Rank,
    name: String,
    detail: String,
    size: u32,
    raw: Option<Box<str>>,
    ty: Option<TypeIndex>,
}

/// Addresses whose names follow from another's.
struct Follow {
    va: u64,
    of: u64,
    size: u32,
    jump: bool,
}

pub struct Map<'a> {
    image: &'a Image,
    sections: &'a [Section],
    /// Set when the PDB brings its own section table, which also covers rearranged images.
    own: Option<AddressMap<'a>>,
}

impl<'a> Map<'a> {
    fn new(pdb: &mut PDB<'a, Bytes<'a>>, image: &'a Image) -> Self {
        let own = pdb.sections().ok().flatten().is_some_and(|s| !s.is_empty()).then(|| pdb.address_map().ok()).flatten();
        // The headers count as a section of the image but not of the PDB.
        let skip = image.sections.first().is_some_and(|s| s.name == "headers" && s.va == image.base) as usize;
        Self { image, sections: &image.sections[skip..], own }
    }

    pub fn va(&self, at: PdbInternalSectionOffset) -> Option<u64> {
        let va = match &self.own {
            Some(m) => self.image.base.checked_add(at.to_rva(m)?.0 as u64)?,
            None => self.sections.get((at.section as usize).checked_sub(1)?)?.va.checked_add(at.offset as u64)?,
        };
        // Absolute symbols and constants have made-up addresses.
        self.sections.iter().any(|s| s.va != 0 && va >= s.va && va - s.va < s.vsize).then_some(va)
    }
}

/// Look into a PDB for what `read` leaves out, such as lines. Threads open the source again for
/// themselves.
pub fn with<T>(data: &[u8], image: &Image, f: impl for<'a> FnOnce(&mut PDB<'a, Bytes<'a>>, Bytes<'a>, &Map<'a>) -> Result<T, String>) -> Result<T, String> {
    check(data)?;
    guard(|| {
        let left = AtomicI64::new(data.len() as i64 * 4 + (64 << 20));
        let source = Bytes { data, left: &left };
        let mut pdb = PDB::open(source).map_err(plain)?;
        let map = Map::new(&mut pdb, image);
        f(&mut pdb, source, &map)
    })
}

pub fn read(data: &[u8], name: String, image: &Image, token: &Token) -> Result<Contents, String> {
    check(data)?;
    guard(|| contents(data, name, image, token))
}

fn contents(data: &[u8], name: String, image: &Image, token: &Token) -> Result<Contents, String> {
    let left = AtomicI64::new(data.len() as i64 * 8 + (64 << 20));
    let source = Bytes { data, left: &left };
    let mut pdb = PDB::open(source).map_err(plain)?;
    let dbi = pdb.debug_information().map_err(plain)?;
    let map = Map::new(&mut pdb, image);
    let x86 = image.arch == Arch::X86;
    let ptr = if x86 || image.arch == Arch::Arm { 4 } else { 8 };

    // The global stream: public names, global data and typedefs.
    let globals = pdb.global_symbols().ok();
    let (mut typedefs, mut publics, mut found, mut tags) = (vec![], vec![], vec![], HashMap::new());
    if let Some(g) = &globals {
        let mut iter = g.iter();
        while let Ok(Some(s)) = iter.next() {
            if token.cancelled() {
                return Ok(Contents::default());
            }
            match s.parse() {
                Ok(SymbolData::Public(p)) => publics.push(p),
                Ok(SymbolData::UserDefinedType(u)) => typedefs.push((u.type_index.0, u.name.to_string().into_owned())),
                Ok(SymbolData::Data(d)) => found.push(d),
                Ok(SymbolData::Constant(c)) if c.name.as_bytes().windows(8).any(|w| w == b"::DISCR_") => {
                    tags.insert(names::full(&c.name.to_string()).into(), super::types::number(c.value));
                }
                _ => {}
            }
        }
    }

    let info = pdb.type_information().ok();
    let records = info.as_ref().map(|i| Records::read(i, &typedefs, ptr, token)).unwrap_or_default();
    let data_name = |d: &pdb2::DataSymbol| {
        let name = d.name.to_string();
        (!names::junk(&name)).then_some(())?;
        Some(Name { va: map.va(d.offset)?, rank: Rank::Data, name: names::compact(&name), detail: records.text(d.type_index), size: records.size(d.type_index).min(u32::MAX as u64) as u32, raw: None, ty: Some(d.type_index) })
    };

    // Modules: procedures with sizes, static data, thunks. Threads take them one by one.
    let mut modules = vec![];
    if let Ok(mut iter) = dbi.modules() {
        while let Ok(Some(m)) = iter.next() {
            modules.push(m);
        }
    }
    let next = AtomicUsize::new(0);
    let parts: Vec<(Vec<Name>, Vec<Follow>)> = (0..rayon::current_num_threads())
        .into_par_iter()
        .with_max_len(1)
        .map(|_| {
            let (mut out, mut follow) = (vec![], vec![]);
            let Ok(mut pdb) = PDB::open(source) else { return (out, follow) };
            while let Some(m) = modules.get(next.fetch_add(1, Relaxed)) {
                if token.cancelled() {
                    break;
                }
                let Ok(Some(info)) = pdb.module_info(m) else { continue };
                let Ok(mut symbols) = info.symbols() else { continue };
                let mut assembler = false;
                while let Ok(Some(s)) = symbols.next() {
                    // Most records describe locals and lines; skip those unread.
                    // COMPILE2, COMPILE3, THUNK, SEPCODE, TRAMPOLINE, LDATA, GDATA, LPROC, GPROC, and
                    // the variants with 8-bit names, item ids or a DPC.
                    if !matches!(s.raw_kind(), 0x1116 | 0x113C | 0x1102 | 0x1132 | 0x112C | 0x110C | 0x110D | 0x110F | 0x1110 | 0x1007 | 0x1008 | 0x100A | 0x100B | 0x0206 | 0x1146 | 0x1147 | 0x1155 | 0x1156) {
                        continue;
                    }
                    let typed = !matches!(s.raw_kind(), 0x1146 | 0x1147 | 0x1156);
                    match s.parse() {
                        Ok(SymbolData::CompileFlags(c)) => assembler = c.language == SourceLanguage::Masm,
                        Ok(SymbolData::Procedure(p)) => {
                            let full = p.name.to_string();
                            if names::junk(&full) {
                                continue;
                            }
                            let Some(va) = map.va(p.offset) else { continue };
                            let name = names::compact(&full);
                            let raw = (name != full).then(|| full.into());
                            let detail = match typed && p.type_index.0 != 0 {
                                true if assembler => super::UNSAID.into(),
                                true => records.text(p.type_index),
                                false => String::new(),
                            };
                            let rank = if p.global { Rank::Global } else { Rank::Local };
                            out.push(Name { va, rank, name, detail, size: p.len, raw, ty: None });
                        }
                        Ok(SymbolData::Data(d)) => out.extend(data_name(&d)),
                        Ok(SymbolData::Thunk(t)) => {
                            let full = t.name.to_string();
                            if let Some(va) = map.va(t.offset).filter(|_| !names::junk(&full)) {
                                out.push(Name { va, rank: Rank::Thunk, name: names::compact(&full), detail: "thunk".into(), size: t.len as u32, raw: None, ty: None });
                            }
                        }
                        Ok(SymbolData::Trampoline(t)) => {
                            if let (Some(va), Some(of)) = (map.va(t.thunk), map.va(t.target)) {
                                follow.push(Follow { va, of, size: t.size as u32, jump: true });
                            }
                        }
                        Ok(SymbolData::SeparatedCode(c)) => {
                            if let (Some(va), Some(of)) = (map.va(c.offset), map.va(c.parent_offset)) {
                                follow.push(Follow { va, of, size: c.len, jump: false });
                            }
                        }
                        _ => {}
                    }
                }
            }
            (out, follow)
        })
        .collect();
    let mut follow = vec![];
    let mut all: Vec<Name> = found.par_iter().with_min_len(256).filter_map(data_name).collect();
    for (n, f) in parts {
        all.extend(n);
        follow.extend(f);
    }

    let imports: HashSet<u64> = image.symbols.iter().filter(|s| s.kind == SymbolKind::Import).map(|s| s.va).collect();
    let public = |p: &pdb2::PublicSymbol| {
        let raw = p.name.to_string();
        let va = map.va(p.offset)?;
        if names::junk(&raw) {
            return None;
        }
        // Slots of the import table are named by the headers already.
        let slot = raw.strip_prefix("__imp_");
        if slot.is_some() && imports.contains(&va) {
            return None;
        }
        let parts = names::parts(&raw);
        let (mut name, mut detail) = match parts {
            Some(p) => (p.name, p.detail),
            None => match names::pooled(&raw) {
                Some(n) => (n, "constant".into()),
                None => (slot.unwrap_or(&raw).into(), String::new()),
            },
        };
        if x86 && !raw.starts_with('?') {
            name = names::undecorate(&name).into();
        }
        if slot.is_some() {
            // Delay-loaded imports, or functions of this very file reached through a pointer.
            detail = format!("pointer to {name}");
            name.insert_str(0, "__imp_");
        }
        let raw = (*raw != *name).then(|| raw.into());
        Some(Name { va, rank: Rank::Public, name, detail, size: 0, raw, ty: None })
    };
    all.par_extend(publics.par_iter().with_min_len(256).filter(|_| !token.cancelled()).filter_map(public));
    if token.cancelled() {
        return Ok(Contents::default());
    }

    // Everything takes part, so that the order threads finished in does not show.
    let order = |n: &Name| (n.va, n.rank, n.name.len(), n.ty.map(|t| t.0), n.size);
    all.par_sort_unstable_by(|a, b| order(a).cmp(&order(b)).then_with(|| (&a.name, &a.raw).cmp(&(&b.name, &b.raw))));
    let known = win32::lib(ptr);
    let types = (info.is_some()).then(|| records.library(name, &typedefs, &known, token)).filter(|l| !l.defs.is_empty()).map(|mut l| {
        l.tags = tags;
        l
    });
    let mut out = Contents::default();
    for same in all.chunk_by_mut(|a, b| a.va == b.va) {
        if let Some(d) = same.iter().find(|n| n.ty.is_some()) {
            out.marks.extend(mark(d, &records, image));
        }
        // Identical functions are often merged by the linker, leaving several names for one.
        let mut names: Vec<&str> = same.iter().filter(|n| n.rank <= Rank::Local).map(|n| &*n.name).collect();
        names.dedup();
        let merged = names.len().saturating_sub(1);
        let mangled = same.iter_mut().filter(|n| n.rank == Rank::Public).find_map(|n| n.raw.take());
        let best = &mut same[0];
        let mut detail = names::cut(std::mem::take(&mut best.detail));
        if merged > 0 {
            let more = format!("shared with {merged} identical");
            detail = if detail.is_empty() { more } else { format!("{detail}, {more}") };
        }
        out.symbols.push(Symbol { name: std::mem::take(&mut best.name), kind: SymbolKind::Symbol, va: best.va, detail, size: best.size, source: From::Debug, raw: mangled.or(best.raw.take()) });
    }
    if !follow.is_empty() {
        // Exports of an incrementally linked file point at the jumps, which then have a name.
        let exported: HashSet<u64> = image.symbols.iter().map(|s| s.va).collect();
        let at: HashMap<u64, usize> = out.symbols.iter().enumerate().map(|(i, s)| (s.va, i)).collect();
        for f in follow {
            if let Some(&to) = at.get(&f.of).filter(|_| !at.contains_key(&f.va) && !exported.contains(&f.va)) {
                let to = &out.symbols[to];
                let (name, detail) = if f.jump { (format!("j_{}", to.name), format!("jump to {}", to.name)) } else { (format!("{}.cold", to.name), format!("rarely run part of {}", to.name)) };
                out.symbols.push(Symbol { name, detail, va: f.va, size: f.size, source: From::Debug, ..Default::default() });
            }
        }
    }
    if out.symbols.is_empty() && types.is_none() {
        return Err("it holds no names or types that hexed can read".into());
    }
    out.types = types.map(Arc::new);
    Ok(out)
}

/// Where a typed variable sits in the file, if all of it does.
fn mark(n: &Name, records: &Records, image: &Image) -> Option<Mark> {
    let len = n.size as u64;
    let last = image.va_to_offset(n.va.checked_add(len.checked_sub(1)?)?)?;
    let start = image.va_to_offset(n.va)?;
    let ty = records.ty(n.ty?);
    // Labels in hand-written code are recorded as one byte of data.
    let label = matches!(ty, Type::Prim(_)) && image.section_at(start).is_some_and(|s| s.exec);
    (last - start == len - 1 && !label).then(|| Mark { range: start..last + 1, ty, name: n.name.clone(), origin: Origin::Known, confidence: 1.0, why: String::new() })
}
