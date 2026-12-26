//! Finds, reads and (only when asked) downloads debug information.
//!
//! Everything here is fed by files that may be hostile: the PE decides which PDB is looked
//! for, and the PDB can say anything at all.
use super::{super::image::SymbolKind, *};
use crate::re::source::{Roots, ground};
use rayon::prelude::*;
use std::{
    borrow::Cow,
    collections::HashMap,
    io::{self, Read, Write},
    ops::Deref,
    path::{Component, Path, Prefix},
};

mod fetch;
mod msvc;
mod names;
mod pdb;
mod types;

pub use fetch::{download, usable};
pub(crate) use {
    names::{compact, parts},
    pdb::{Bytes, Map, key, with},
    types::Records,
};

/// What is told of a function in assembler code, of which nobody has said what it takes.
pub const UNSAID: &str = "? (...)";

/// Readable form of a mangled name (MSVC, Itanium or Rust), or `None` if it is not one.
pub fn demangle(raw: &str) -> Option<String> {
    names::parts(raw).map(|p| p.name)
}

/// What to tell the user when the PDB they picked is for another build, in one sentence.
/// `load` uses such a file anyway, and its `Loaded::id` is then what the PDB itself says.
pub fn mismatch(state: &DebugState, wanted: Option<&PdbId>) -> Option<String> {
    let DebugState::Loaded { id: Some(id), .. } = state else { return None };
    match wanted {
        Some(w) if w.key == id.key => None,
        Some(_) => Some(format!("{} belongs to a different build, so names may be in the wrong places", id.name)),
        None => Some(format!("This file does not say which PDB it was built with, so {} may not belong to it", id.name)),
    }
}

/// The PDB this PE file asks for.
pub fn wanted(snap: &Snapshot, image: &Image) -> Option<PdbId> {
    if !image.format.starts_with("PE") {
        return None;
    }
    let bytes = |at: u64, n: u64| Some(snap.slice(at..at.checked_add(n)?)).filter(|b| b.len() as u64 == n);
    let u32_at = |at: u64| bytes(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64);
    let nt = u32_at(0x3C)?;
    // The data directories start later in 64-bit headers.
    let dirs = nt + 24 + if image.format == "PE32+" { 112 } else { 96 };
    if u32_at(dirs - 4)? <= 6 {
        return None;
    }
    let rva = |rva: u64| image.va_to_offset(image.base.checked_add(rva)?);
    let (table, size) = (rva(u32_at(dirs + 6 * 8)?)?, u32_at(dirs + 6 * 8 + 4)?);
    (0..(size / 28).min(64)).find_map(|i| {
        let e = bytes(table + i * 28, 28)?;
        let field = |at: usize| u32::from_le_bytes([e[at], e[at + 1], e[at + 2], e[at + 3]]) as u64;
        if field(12) != 2 {
            return None;
        }
        // Memory dumps keep addresses right but not file offsets.
        let len = field(16).min(0x1000);
        let at = [rva(field(20)), Some(field(24))].into_iter().flatten().find(|&at| bytes(at, 4).is_some_and(|b| *b == *b"RSDS"))?;
        let d = snap.slice(at..at + len);
        let g = d.get(4..20)?;
        let age = u32::from_le_bytes(d.get(20..24)?.try_into().unwrap());
        // Portable .NET PDBs have no age. They mark themselves in the version field.
        let age = if field(8) >> 16 == 0x504D { u32::MAX } else { age };
        let key = format!("{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}{}{age:X}", g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8..].iter().map(|b| format!("{b:02X}")).collect::<String>());
        let path = d.get(24..)?.split(|b| *b == 0).next()?;
        let path = String::from_utf8_lossy(path).into_owned();
        Some(PdbId { name: clean(&path)?, path, key })
    })
}

/// The file name in a recorded path, if it is safe to use as one: no way out of a folder,
/// no device, no alternate stream.
fn clean(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?.trim();
    let stem = name.split('.').next()?.trim_end().to_ascii_uppercase();
    let device = matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || (["COM", "LPT"].iter().any(|d| stem.strip_prefix(d).is_some_and(|n| n.chars().count() == 1)));
    let bad = |c: char| c.is_control() || "<>:\"|?*\u{FFFD}".contains(c);
    (!name.is_empty() && name.len() <= 200 && !name.starts_with('.') && !name.ends_with('.') && !device && !name.contains(bad)).then(|| name.into())
}

/// On a disk of this computer. Touching `\\host\share` tells `host` who is asking.
pub(crate) fn is_local(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => !is_mapped(d),
            _ => false,
        },
        _ => !cfg!(windows),
    }
}

/// A drive letter that stands for a network share.
#[cfg(windows)]
fn is_mapped(letter: u8) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: the argument is a string that ends in a zero, which is only read.
    unsafe { GetDriveTypeW(root.as_ptr()) == 4 }
}
#[cfg(not(windows))]
fn is_mapped(_: u8) -> bool {
    false
}

/// Places inside a symbol store where a PDB can be: plain, compressed, or two levels deep.
fn in_store(store: &Path, id: &PdbId) -> [PathBuf; 3] {
    let folder = store.join(&id.name).join(&id.key);
    let start: String = id.name.chars().take(2).collect();
    [folder.join(&id.name), folder.join(packed(&id.name)), store.join(start).join(&id.name).join(&id.key).join(&id.name)]
}

/// `name.pd_`, as compressed files are called.
fn packed(name: &str) -> String {
    let mut c = name.chars();
    c.next_back();
    format!("{}_", c.as_str())
}

/// Folders named in `_NT_SYMBOL_PATH`: `srv*C:\cache*https://server;D:\symbols`.
fn symbol_path(value: &str) -> Vec<PathBuf> {
    value.split([';', '*']).map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).filter(|p| is_local(p)).collect()
}

fn candidates(id: &PdbId, path: Option<&Path>, opts: &Options, env: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(p) = path {
        let p = std::path::absolute(p).unwrap_or_else(|_| p.into());
        v.push(p.with_file_name(&id.name));
        v.push(p.with_extension("pdb"));
    }
    v.push(PathBuf::from(&id.path));
    for f in &opts.folders {
        v.push(f.join(&id.name));
        v.extend(in_store(f, id));
    }
    v.extend(opts.cache.iter().flat_map(|c| in_store(c, id)));
    for f in env {
        v.push(f.join(&id.name));
        v.extend(in_store(f, id));
    }
    let mut seen = std::collections::HashSet::new();
    v.retain(|p| is_local(p) && seen.insert(p.clone()));
    v
}

/// The contents of a file, unpacked if it was compressed.
pub(crate) enum Data {
    Mapped(memmap2::Mmap),
    Unpacked(Vec<u8>),
}

impl Deref for Data {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Data::Mapped(m) => m,
            Data::Unpacked(v) => v,
        }
    }
}

pub(crate) fn open(path: &Path, token: &Token) -> Result<Data, String> {
    let why = |e: io::Error| match e.kind() {
        io::ErrorKind::NotFound => "it does not exist".to_string(),
        io::ErrorKind::PermissionDenied => "access was denied".into(),
        _ => "it cannot be read".into(),
    };
    let file = std::fs::File::open(path).map_err(why)?;
    if file.metadata().map_err(why)?.len() == 0 {
        return Err("it is empty".into());
    }
    // SAFETY: the map lives only while the PDB is read. Windows refuses to shorten a mapped
    // file, and every read goes through bounds checks, so a change shows as damage.
    let map = unsafe { memmap2::Mmap::map(&file) }.map_err(why)?;
    if !map.starts_with(b"MSCF") {
        return Ok(Data::Mapped(map));
    }
    let mut out = vec![];
    unpack(&map, &mut out, 1 << 30, token)?;
    Ok(Data::Unpacked(out))
}

/// Unpack the one file in a cabinet, as `compress` and symbol stores make them.
fn unpack(cabinet: &[u8], out: &mut impl Write, limit: u64, token: &Token) -> Result<(), String> {
    let run = || {
        let mut c = cab::Cabinet::new(io::Cursor::new(cabinet)).map_err(|_| "it is compressed in a way hexed cannot read")?;
        let name = c.folder_entries().flat_map(|f| f.file_entries()).next().map(|f| f.name().to_string()).ok_or("it is an empty archive")?;
        let mut file = c.read_file(&name).map_err(|_| "it is compressed in a way hexed cannot read")?;
        let (mut buf, mut done) = (vec![0; 1 << 16], 0);
        loop {
            let n = file.read(&mut buf).map_err(|_| "it is a damaged archive")?;
            done += n as u64;
            if n == 0 {
                return Ok(());
            }
            if done > limit {
                return Err("it is too large once unpacked");
            }
            if token.cancelled() {
                return Err("it was cancelled");
            }
            out.write_all(&buf[..n]).map_err(|_| "it could not be written to disk")?;
        }
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or(Err("it is a damaged archive")).map_err(String::from)
}

/// Look for debug information on this computer and read it. Never touches the network.
pub fn load(snap: &Snapshot, image: &Arc<Image>, path: Option<&Path>, opts: &Options, token: &Token) -> Loaded {
    let env: Vec<PathBuf> = ["_NT_SYMBOL_PATH", "_NT_ALT_SYMBOL_PATH"].iter().filter_map(|v| std::env::var(v).ok()).flat_map(|v| symbol_path(&v)).collect();
    let mut loaded = find(snap, image, path, opts, &env, token);
    let more = in_headers(snap, image, &loaded.symbols, token);
    loaded.symbols.extend(more);
    loaded
}

fn find(snap: &Snapshot, image: &Arc<Image>, path: Option<&Path>, opts: &Options, env: &[PathBuf], token: &Token) -> Loaded {
    let id = wanted(snap, image);
    let failed = |id, why: String| Loaded { state: DebugState::Failed { id, why }, ..Default::default() };
    let file_name = |p: &Path| p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let read = |from: PathBuf, data: &[u8], id: PdbId| -> Result<Loaded, String> {
        let c = pdb::read(data, file_name(&from), image, token)?;
        let state = DebugState::Loaded { id: Some(id), from, names: c.symbols.len(), types: c.types.as_ref().map_or(0, |t| t.defs.len()) };
        Ok(Loaded { symbols: c.symbols, types: c.types, marks: c.marks, state })
    };

    if let Some(from) = &opts.chosen {
        let name = file_name(from);
        let run = || {
            let data = open(from, token)?;
            let key = pdb::key(&data)?;
            let own = match &id {
                Some(id) if id.key == key => id.clone(),
                _ => PdbId { name: name.clone(), path: from.to_string_lossy().into_owned(), key },
            };
            read(from.clone(), &data, own)
        };
        return run().unwrap_or_else(|why| failed(id.clone(), format!("{name} could not be used: {why}")));
    }

    let Some(id) = id else { return Loaded::default() };
    let mut why = None;
    // The whole project is looked through only when the usual places do not have it. Those of other
    // builds are nothing to speak of there.
    let around = std::iter::once_with(|| {
        let beside = path.and_then(|p| std::path::absolute(p).ok()?.parent().map(Path::to_path_buf));
        let roots = Roots { beside: beside.into_iter().collect(), folders: opts.grounds.clone(), ..Default::default() };
        let own = |p: &PathBuf| open(p, token).and_then(|data| pdb::key(&data)).is_ok_and(|key| key == id.key);
        ground::of(&roots).iter().flat_map(|g| g.named(&id.name)).find(own)
    });
    for from in candidates(&id, path, opts, env).into_iter().chain(around.flatten()) {
        if token.cancelled() {
            return Loaded::default();
        }
        // Not following links keeps a planted one from leading to the network.
        if !std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let result = open(&from, token).and_then(|data| {
            if pdb::key(&data)? != id.key {
                return Err("it belongs to a different build".into());
            }
            read(from.clone(), &data, id.clone())
        });
        match result {
            Ok(l) => return l,
            Err(e) => why = why.or_else(|| Some(format!("{} in {} could not be used: {e}", file_name(&from), from.parent().unwrap_or(&from).display()))),
        }
    }
    match why {
        Some(why) => failed(Some(id), why),
        None => Loaded { state: DebugState::Missing(id), ..Default::default() },
    }
}

/// Names the file itself holds but the headers' image does not show well: readable forms of
/// mangled ones, and the symbol table MinGW, Go and Clang leave in PE files.
///
/// The readable ones carry the mangled name in `raw` and replace it in `Image::with_symbols`.
fn in_headers(snap: &Snapshot, image: &Image, known: &[Symbol], token: &Token) -> Vec<Symbol> {
    let known: HashMap<(u64, &str), &str> = known.iter().filter_map(|s| Some(((s.va, s.raw.as_deref()?), &*s.name))).collect();
    let x86 = image.format.starts_with("PE") && image.arch == Arch::X86;
    let readable = |s: &Symbol| {
        let parts = names::parts(&s.name).filter(|_| !token.cancelled());
        let (name, detail) = match (known.get(&(s.va, &*s.name)).filter(|_| s.va != 0), parts) {
            // Say it the way the PDB does, or one function shows up twice.
            (Some(n), p) => (n.to_string(), p.map_or(String::new(), |p| p.detail)),
            (None, Some(p)) => (p.name, p.detail),
            (None, None) if x86 && s.name.contains('@') && names::undecorate(&s.name) != s.name => (names::undecorate(&s.name).into(), String::new()),
            _ => return None,
        };
        Some(Symbol { name, detail: if s.detail.is_empty() { detail } else { s.detail.clone() }, raw: Some(s.name.as_str().into()), ..s.clone() })
    };
    let mut out: Vec<Symbol> = image.symbols.par_iter().with_min_len(256).filter_map(readable).collect();
    if image.format.starts_with("PE") {
        let table = coff(snap, image).unwrap_or_default();
        out.extend(table.into_par_iter().with_min_len(256).map(|s| readable(&s).unwrap_or(s)).collect::<Vec<_>>());
    }
    out
}

/// The COFF symbol table of a PE file.
fn coff(snap: &Snapshot, image: &Image) -> Option<Vec<Symbol>> {
    let head = |at: u64| -> Option<u64> { Some(u32::from_le_bytes((*snap.slice(at..at + 4)).try_into().ok()?) as u64) };
    let nt = head(0x3C)?;
    let (at, count) = (head(nt + 12)?, head(nt + 16)?);
    if at == 0 || count == 0 {
        return None;
    }
    let table = snap.slice(at..at + count * 18);
    let text = at + count * 18;
    let text = snap.slice(text..text + head(text)?.min(1 << 28));
    let skip = image.sections.first().is_some_and(|s| s.name == "headers") as usize;
    let until_nul = |b: &[u8]| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(b)).into_owned();
    let mut out = vec![];
    let mut records = table.as_chunks::<18>().0.iter();
    while let Some(r) = records.next() {
        let long = |at: usize| u32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]);
        let name: Cow<[u8]> = if long(0) == 0 { Cow::Borrowed(text.get(long(4) as usize..).unwrap_or(&[])) } else { Cow::Borrowed(&r[..8]) };
        let (value, section, class) = (long(8) as u64, u16::from_le_bytes([r[12], r[13]]) as usize, r[16]);
        for _ in 0..r[17] {
            records.next();
        }
        // External and static names of things in a section; dots start section names.
        let Some(s) = section.checked_sub(1).and_then(|i| image.sections.get(i + skip)) else { continue };
        if !matches!(class, 2 | 3) || value >= s.vsize || name.first() == Some(&b'.') {
            continue;
        }
        let name = until_nul(&name[..name.len().min(4096)]);
        if names::junk(&name) || name.starts_with("__imp_") {
            continue;
        }
        let plain = if image.arch == Arch::X86 && !name.starts_with("_Z") { names::undecorate(&name) } else { &name };
        let raw = (plain != name).then(|| name.as_str().into());
        out.push((class, Symbol { name: plain.into(), kind: SymbolKind::Symbol, va: s.va + value, raw, ..Default::default() }));
    }
    // Of several names for one address, the first is kept.
    out.sort_by_key(|s| s.0);
    Some(out.into_iter().map(|s| s.1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_names_cannot_leave_the_folder() {
        for (path, want) in [
            (r"C:\build\game.pdb", Some("game.pdb")),
            ("/home/me/x.pdb", Some("x.pdb")),
            ("kernel32.pdb", Some("kernel32.pdb")),
            (r"..\..\evil.pdb", Some("evil.pdb")),
            (r"C:\a\..", None),
            ("", None),
            (r"\\host\share\", None),
            ("a.pdb:stream", None),
            ("NUL.pdb", None),
            ("com1.pdb", None),
            ("comet.pdb", Some("comet.pdb")),
            ("a\nb.pdb", None),
            ("..", None),
        ] {
            assert_eq!(clean(path).as_deref(), want, "{path:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn only_local_disks_are_searched() {
        for p in [r"\\host\share\a.pdb", r"\\?\UNC\host\share\a.pdb", r"\\.\pipe\x", "//host/share/a.pdb", "a.pdb", r"\a.pdb", "C:a.pdb", ""] {
            assert!(!is_local(Path::new(p)), "{p}");
        }
        assert!(is_local(Path::new(r"C:\a.pdb")));
        assert!(is_local(Path::new(r"\\?\C:\a.pdb")));
        let v = symbol_path(r"srv*C:\cache*\\host\sym*https://example.invalid/x;D:\more; ;cache*;symsrv*symsrv.dll*C:\other");
        assert!(v.starts_with(&[r"C:\cache".into()]) && v.ends_with(&[r"C:\other".into()]), "{v:?}");
        assert!(v.iter().all(|p| p.starts_with(r"C:\") || p.starts_with(r"D:\")), "{v:?}");

        let id = PdbId { name: "a.pdb".into(), path: r"\\evil\share\a.pdb".into(), key: "K1".into() };
        let opts = Options { chosen: None, folders: vec![r"C:\f".into(), r"\\host\f".into()], cache: Some(r"C:\c".into()), ..Default::default() };
        let v = candidates(&id, Some(Path::new(r"C:\bin\b.exe")), &opts, &[]);
        let want = [r"C:\bin\a.pdb", r"C:\bin\b.pdb", r"C:\f\a.pdb", r"C:\f\a.pdb\K1\a.pdb", r"C:\f\a.pdb\K1\a.pd_", r"C:\f\a.\a.pdb\K1\a.pdb", r"C:\c\a.pdb\K1\a.pdb", r"C:\c\a.pdb\K1\a.pd_", r"C:\c\a.\a.pdb\K1\a.pdb"];
        assert_eq!(v, want.map(PathBuf::from));
    }
}
