//! The headers of the Windows SDK on this computer: which declares what, and whether it can be shown.
use super::{
    declare::{self, Declaration, words},
    definition::{Definition, agrees, is_enum, reading, settle},
    text::{From, Text},
};
use crate::re::{
    sym::debug::is_local,
    types::{Def, Kind, Type, Types, parse, win32},
};
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

/// The headers that others copy from, which are those that everybody looks into.
const BASE: &[&str] = &[
    "winnt.h", "minwindef.h", "windef.h", "minwinbase.h", "winbase.h", "wingdi.h", "winuser.h", "guiddef.h", "wtypesbase.h", "wtypes.h", "oaidl.h", "objidl.h", "winsock2.h", "ws2def.h", "sspi.h", "winternl.h", "ntdef.h", "wdm.h", "ntddk.h", "ntifs.h",
];

/// A header, and what it was like when it was gone through: length and time of the last change.
struct File {
    path: PathBuf,
    state: Option<(u64, SystemTime)>,
}

impl File {
    /// Its text, with the state it is in.
    fn read(path: &Path) -> Option<(String, (u64, SystemTime))> {
        let mut file = fs::File::open(path).ok()?;
        let mut bytes = vec![];
        file.read_to_end(&mut bytes).ok()?;
        Some((Text::decode(&bytes).ok()?, (bytes.len() as u64, file.metadata().ok()?.modified().ok()?)))
    }
    fn name(&self) -> String {
        self.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
    }
}

/// What one SDK declares, by name.
#[derive(Default)]
struct Kit {
    files: Vec<File>,
    all: Vec<(u32, Declaration)>,
    names: HashMap<Box<str>, Vec<u32>>,
    /// What each name is defined as, in the order of the files: often one for each kind of processor.
    defines: HashMap<Box<str>, Vec<Box<str>>>,
}

/// All SDKs here, the newest first. Each is gone through when it is first needed, which takes a
/// second or so: ask in a background job. Nothing is written down anywhere.
#[derive(Default)]
pub struct Headers {
    kits: Vec<(PathBuf, OnceLock<Kit>)>,
    texts: Mutex<HashMap<PathBuf, Arc<Text>>>,
}

/// Why no header is shown for a type.
#[derive(Clone, PartialEq, Debug)]
pub enum Why {
    /// No header defines it.
    Missing,
    /// It is in a header, but means something else there, or cannot be read.
    Differs(String),
}

impl Headers {
    /// The SDKs where Windows Kits are installed.
    pub fn here() -> Self {
        let folder = std::env::var_os("ProgramFiles(x86)").map_or_else(|| PathBuf::from(r"C:\Program Files (x86)"), PathBuf::from);
        Self::in_folder(&folder.join(r"Windows Kits\10\Include"))
    }

    /// The SDKs in a folder, each in one named by its version.
    pub fn in_folder(folder: &Path) -> Self {
        if !is_local(folder) {
            return Self::default();
        }
        let version = |p: &Path| p.file_name()?.to_str()?.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>();
        let mut kits: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| Some((version(&e.path())?, e.path()))).collect();
        kits.sort();
        Self { kits: kits.into_iter().rev().map(|(_, p)| (p, OnceLock::new())).collect(), texts: Mutex::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.kits.is_empty()
    }

    /// What the index says holds only for the text that it was made from.
    fn text(&self, file: &File) -> Option<Arc<Text>> {
        let keep = || self.texts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = keep().get(&file.path) {
            return Some(t.clone());
        }
        let (text, _) = File::read(&file.path).filter(|t| Some(t.1) == file.state)?;
        let text = Arc::new(Text::new(file.name(), From::File { path: file.path.clone(), changed: false }, text));
        let mut texts = keep();
        // The large ones are a megabyte each.
        if texts.len() > 16 {
            texts.clear();
        }
        texts.insert(file.path.clone(), text.clone());
        Some(text)
    }

    /// The text of a header that defines a type exactly as `types` does.
    pub fn definition(&self, types: &Types, name: &str) -> Result<Definition, Why> {
        self.search(types, name, None)
    }

    /// The same, if something is `told` about which file it is in.
    pub(super) fn search(&self, types: &Types, name: &str, told: Option<&str>) -> Result<Definition, Why> {
        let def = settle(types, name).ok_or(Why::Missing)?;
        // The types of a program can have a name in common with one of Windows, and a size.
        let windows = types.libs.iter().find(|l| l.get(&def.name).is_some()).is_some_and(|l| Arc::ptr_eq(l, &win32::lib(types.ptr())));
        let told = told.map(|t| t.rsplit(['/', '\\']).next().unwrap_or(t));
        let mut names = vec![name.to_string()];
        // Everything on the way through the typedefs, then the usual tags.
        let mut at = types.get(name);
        while let Some(Kind::Alias(Type::Named(n))) = at.map(|d| &d.kind) {
            if names.iter().any(|o| **o == **n) {
                break;
            }
            names.push(n.to_string());
            at = types.get(n);
        }
        for n in names.clone() {
            let bare = n.trim_start_matches('_');
            names.extend([format!("_{bare}"), bare.to_string(), format!("tag{bare}"), format!("_tag{bare}")]);
        }
        let mut seen = HashSet::new();
        names.retain(|n| seen.insert(n.clone()));
        let mut why = Why::Missing;
        for (folder, kit) in &self.kits {
            let kit = kit.get_or_init(|| Kit::read(folder));
            let mut all: Vec<u32> = self.bodies(kit, &names);
            all.retain(|d| told.is_none_or(|t| kit.file(*d).name().eq_ignore_ascii_case(t)));
            // Copies made for or by the compiler of interfaces are the last that somebody wants to see.
            all.sort_by_cached_key(|d| {
                let (name, own) = (kit.file(*d).name().to_ascii_lowercase(), &kit.all[*d as usize].1);
                (own.idl, BASE.iter().position(|b| *b == name).unwrap_or(BASE.len()))
            });
            let mut best: Option<(usize, Definition)> = None;
            for d in all {
                // Packing and macros can depend on conditions around them that are not looked at. It is
                // no guess to try both ways, because only what agrees is taken.
                for attempt in 0..4 {
                    match self.reading(kit, d, types, def, attempt, !windows) {
                        Ok((others, found)) => {
                            if best.as_ref().is_none_or(|b| others < b.0) {
                                best = Some((others, found));
                            }
                            break;
                        }
                        // The newest header has the most to say about it.
                        Err(e) if why == Why::Missing => why = Why::Differs(e),
                        Err(_) => {}
                    }
                }
                if best.as_ref().is_some_and(|b| b.0 == 0) {
                    break;
                }
            }
            if let Some((_, found)) = best {
                return Ok(found);
            }
        }
        Err(why)
    }

    /// Declarations with a body for any of the names, also through `typedef struct x Y;`.
    fn bodies(&self, kit: &Kit, names: &[String]) -> Vec<u32> {
        let named = |n: &str| kit.names.get(n).map_or(&[][..], |v| v).iter().copied();
        let mut all: Vec<u32> = names.iter().flat_map(|n| named(n)).collect();
        for d in all.clone() {
            let (file, d) = &kit.all[d as usize];
            if d.body.is_none()
                && let Some(text) = self.text(&kit.files[*file as usize])
            {
                words(text.all().get(d.range.clone()).unwrap_or(""), |w, _| all.extend(named(w)));
            }
        }
        let mut seen = HashSet::new();
        all.retain(|&d| kit.all[d as usize].1.body.is_some() && seen.insert(d));
        all
    }

    fn reading(&self, kit: &Kit, d: u32, types: &Types, def: &Def, attempt: usize, same: bool) -> Result<(usize, Definition), String> {
        let (file, d) = &kit.all[d as usize];
        let text = self.text(&kit.files[*file as usize]).ok_or("the header has changed or cannot be read")?;
        let source = text.all().get(d.range.clone()).ok_or("the header has changed")?;
        let seen = d.names.iter().filter_map(|n| Some(text.all().get(n.clone())?.to_string())).collect();
        let mut before = Before { kit, headers: self, types, attempt, seen, out: String::new(), macros: HashMap::new() };
        before.needs(source, 0);
        let d = &Declaration { pack: before.pack(d), ..d.clone() };
        let read = reading(&before.out, text.all(), d, "", &before.macros, types.ptr(), types)?;
        Ok((agrees(&read, types, def, same)?, read.place(&text, d)))
    }
}

/// Collects what a declaration needs from elsewhere in the headers, beyond what hexed knows itself.
struct Before<'a> {
    kit: &'a Kit,
    headers: &'a Headers,
    types: &'a Types,
    attempt: usize,
    seen: HashSet<String>,
    out: String,
    macros: HashMap<&'a str, &'a str>,
}

impl Before<'_> {
    fn pack(&self, d: &Declaration) -> u8 {
        if self.attempt % 2 == 0 { d.pack } else { 8 }
    }

    fn needs(&mut self, source: &str, depth: usize) {
        if depth > 6 || self.out.len() > 1 << 20 {
            return;
        }
        let mut names = vec![];
        words(source, |w, _| if w.len() > 1 && !w.as_bytes()[0].is_ascii_digit() && super::text::is_word(w.as_bytes()[0]) { names.push(w) });
        for n in names {
            if self.seen.contains(n) {
                continue;
            }
            self.seen.insert(n.into());
            if self.types.get(n).is_some() || parse::builtins(self.types.ptr()).any(|b| b.0 == n) {
                continue;
            }
            if let Some((n, values)) = self.kit.defines.get_key_value(n) {
                let value = &values[(self.attempt / 2).min(values.len() - 1)];
                // What the value is made of comes first.
                self.needs(value, depth + 1);
                if value.is_empty() || value.contains("ALIGN") {
                    self.macros.insert(n, value);
                } else {
                    self.out += &format!("#define {n} {value}\n");
                }
            } else if let Some(&d) = self.kit.names.get(n).and_then(|v| v.iter().find(|d| self.kit.all[**d as usize].1.body.is_some()).or(v.first())) {
                let (file, d) = &self.kit.all[d as usize];
                let Some(text) = self.headers.text(&self.kit.files[*file as usize]) else { continue };
                let Some(own) = text.all().get(d.range.clone()) else { continue };
                self.needs(own, depth + 1);
                self.out += &format!("#pragma pack({})\n{own}\n", self.pack(d));
            }
        }
    }
}

impl Kit {
    fn file(&self, d: u32) -> &File {
        &self.files[self.all[d as usize].0 as usize]
    }

    fn read(folder: &Path) -> Self {
        // Those for programs before those for drivers. `cppwinrt` and `winrt` declare no structures of C.
        let mut files = vec![];
        for part in ["um", "shared", "km", "ucrt"] {
            let mut found: Vec<PathBuf> = walk(&folder.join(part), 0);
            found.sort();
            files.extend(found);
        }
        // `windows.*.h` are made from the metadata of the Windows Runtime and are most of the bytes.
        files.retain(|f| f.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.to_ascii_lowercase().starts_with("windows.") || n.eq_ignore_ascii_case("windows.h")));
        type Found = ((u64, SystemTime), Vec<(Declaration, Vec<Box<str>>)>, Vec<(Box<str>, Box<str>)>);
        let read = |f: &PathBuf| -> Option<Found> {
            let (text, state) = File::read(f)?;
            let (all, defines) = declare::declarations(&text);
            let named = |mut d: Declaration| {
                let mut names: Vec<Box<str>> = d.names.iter().map(|n| text[n.clone()].into()).collect();
                d.idl |= names.iter().any(|n| n.starts_with("__MIDL_"));
                // Arrays are measured with them.
                if let Some(b) = d.body.clone().filter(|_| is_enum(&text, &d)) {
                    names.extend(declare::constants(&text, b).into_iter().map(Box::from));
                }
                (d, names)
            };
            Some((state, all.into_iter().map(named).collect(), defines.into_iter().map(|(n, v)| (n.into(), v.into())).collect()))
        };
        let found: Vec<_> = files.par_iter().map(read).collect();
        let mut out = Self { files: files.into_iter().zip(&found).map(|(path, f)| File { path, state: f.as_ref().map(|f| f.0) }).collect(), ..Self::default() };
        for (file, (_, all, defines)) in found.into_iter().enumerate().filter_map(|(i, f)| Some((i, f?))) {
            for (d, names) in all {
                for n in names {
                    out.names.entry(n).or_default().push(out.all.len() as u32);
                }
                out.all.push((file as u32, d));
            }
            for (n, v) in defines {
                let values = out.defines.entry(n).or_default();
                if values.len() < 4 && !values.contains(&v) {
                    values.push(v);
                }
            }
        }
        out
    }
}

fn walk(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = e.path();
        match e.file_type() {
            // Links are not followed.
            Ok(t) if t.is_dir() && depth < 4 => out.extend(walk(&path, depth + 1)),
            Ok(t) if t.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("h")) => out.push(path),
            _ => {}
        }
    }
    out
}
