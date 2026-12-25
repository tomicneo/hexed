//! Turns typed bytes into names and values.
use super::*;
use crate::{
    core::inspect::{self, Kind as As, unix_time},
    re::links::module,
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
};

/// How the type is written in C: `UNICODE_STRING *`, `WCHAR[16]`. `parse::expr` reads it back.
pub fn name(ty: &Type) -> String {
    match ty {
        Type::Named(n) => n.to_string(),
        Type::Function => "void ()".into(),
        Type::Pointer(t) => match &**t {
            Type::Function => "void (*)()".into(),
            t => {
                let n = name(t);
                format!("{n}{}*", if n.ends_with('*') { "" } else { " " })
            }
        },
        Type::Array(..) | Type::Counted(..) => {
            let (mut t, mut dims) = (ty, String::new());
            loop {
                t = match t {
                    Type::Array(inner, 0) => {
                        dims += "[]";
                        inner
                    }
                    Type::Array(inner, n) => {
                        dims += &format!("[{n}]");
                        inner
                    }
                    Type::Counted(inner, rule) => {
                        dims += &format!("[{rule}]");
                        inner
                    }
                    t => break name(t) + &dims,
                }
            }
        }
        Type::Offset(anchor, size, to) => format!("{}({})", OFFSETS.iter().find(|o| (o.1, o.2) == (*anchor, *size)).map_or("OFFSET", |o| o.0), name(to)),
        Type::List(owner, field) => format!("LIST_ENTRY({owner}, {field})"),
        Type::Prim(p) => match *p {
            Prim::Int(n, signed) => format!("{}int{}_t", if signed { "" } else { "u" }, n as u32 * 8),
            Prim::Hex(n) => format!("hex{}", n as u32 * 8),
            Prim::Bool(1) => "bool".into(),
            Prim::Bool(2) => "VARIANT_BOOL".into(),
            Prim::Bool(_) => "BOOL".into(),
            Prim::Float(4) => "float".into(),
            Prim::Float(_) => "double".into(),
            Prim::Char(1) => "char".into(),
            Prim::Char(4) => "char32_t".into(),
            Prim::Char(_) => "wchar_t".into(),
            Prim::Guid => "GUID".into(),
            Prim::FileTime => "filetime_t".into(),
            Prim::UnixTime(4) => "time32_t".into(),
            Prim::UnixTime(_) => "time64_t".into(),
            Prim::Rva => "RVA".into(),
            Prim::FileOffset => "FILEOFFSET".into(),
            Prim::Void => "void".into(),
        },
    }
}

/// The value at `offset`, with children for structs and arrays.
pub fn node(env: &Env, field: &str, ty: &Type, offset: u64) -> Node {
    Reader::new(env.at(offset), &[]).node(field, ty, offset, 0)
}

/// The value on one line, such as `L"\\Device\\Null"` or `AMD64 (0x8664)`.
pub fn value(env: &Env, ty: &Type, offset: u64) -> String {
    Reader::new(env.at(offset), &[]).value(ty, offset, false, 0).text
}

/// The value of a field that `place` found, which may depend on the structs around it.
pub fn value_in(env: &Env, place: &Place) -> String {
    let (reader, field, at) = Reader::placed(env, place);
    match env.types.strip(&place.ty) {
        Type::List(owner, link) => reader.half(owner, link, at).text,
        _ => reader.member(&field, at, false, 0).text,
    }
}

/// Where the number in a field leads, if its type says that it leads somewhere.
pub fn lead(env: &Env, place: &Place) -> Option<Lead> {
    let (reader, field, at) = Reader::placed(env, place);
    reader.readings(&field, at, |f, raw| reader.lead(f, raw, at), |l| l.target.is_some())
}

/// The place in the file that the number in a field leads to, without saying what is there.
pub fn leads_to(env: &Env, place: &Place) -> Option<u64> {
    let (reader, field, at) = Reader::placed(env, place);
    reader.readings(&field, at, |f, raw| reader.trace(f, raw, at), |t| t.target.is_some())?.target
}

/// What is at `target`, taken for a `ty`, in a few words. `va` is its address, if it has one.
pub fn landing(env: &Env, ty: &Type, va: Option<u64>, target: Option<u64>) -> String {
    Reader::new(*env, &[]).landing(ty, va.unwrap_or(0), target, va.is_none())
}

/// The other entries of the list that the entry at `at` is in, from the next one on, and how far
/// an entry is from the start of its struct. One of them is the head, unless `at` is.
pub fn neighbours(env: &Env, owner: &str, field: &str, at: u64) -> Option<(Vec<u64>, u64)> {
    Reader::new(*env, &[]).neighbours(owner, field, at)
}

/// Where a number leads, before looking at what is there.
struct Trace {
    anchor: Anchor,
    base: u64,
    to: u64,
    target: Option<u64>,
    ty: Type,
}

/// Where a number leads.
#[derive(Clone, PartialEq, Debug)]
pub struct Lead {
    pub anchor: Anchor,
    /// What it counts from: an address, or a place in the file for what has none.
    pub base: u64,
    /// Where it leads, in the same terms.
    pub to: u64,
    /// The same as a place in the file.
    pub target: Option<u64>,
    /// What lies there, with lengths filled in.
    pub ty: Type,
    /// The field that says how many there are, and what it says.
    pub count: Option<(Range<u64>, u64)>,
    /// What to say about it in a few words. May be empty.
    pub say: String,
}

/// The innermost field of `ty` (placed at `base`) that contains `offset`. Text counts as one
/// field, and so does each half of a list entry; padding belongs to the struct around it.
pub fn place(types: &Types, ty: &Type, base: u64, offset: u64) -> Option<Place> {
    let size = types.size_of(ty);
    let rel = offset.checked_sub(base).filter(|&r| r < size)?;
    let mut found = Place { path: String::new(), ty: ty.clone(), range: 0..0, bits: None, owners: vec![], array: None };
    let (ty, range) = descend(types, ty, rel, base, &mut found, 0);
    Some(Place { ty, range: base.saturating_add(range.start)..base.saturating_add(range.end), ..found })
}

/// The fields of `ty` (placed at `base`) that touch `range`, in order and without the padding.
pub fn fields<'a>(types: &'a Types, ty: &'a Type, base: u64, range: Range<u64>) -> impl Iterator<Item = Place> + 'a {
    let mut pos = range.start.max(base);
    let end = range.end.min(base.saturating_add(types.size_of(ty)));
    std::iter::from_fn(move || {
        while pos < end {
            let p = place(types, ty, base, pos)?;
            if !composed(types, &p.ty) {
                pos = p.range.end.max(pos + 1);
                return Some(p);
            }
            pos = base + behind(types, ty, pos - base, 0);
        }
        None
    })
}

/// Whether this has fields. If `place` finds such a type, there is only padding.
fn composed(types: &Types, ty: &Type) -> bool {
    matches!(types.strip(ty), Type::Named(n) if !thunk(n) && types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_))))
}

/// Where the next field behind the padding at `rel` starts.
fn behind(types: &Types, ty: &Type, rel: u64, depth: usize) -> u64 {
    // Alternatives inside of alternatives multiply. One byte on is always right, only slow.
    if depth > 8 {
        return rel + 1;
    }
    let size = types.size_of(ty);
    match types.strip(ty) {
        Type::Array(t, _) => {
            let one = types.size_of(t);
            let start = rel.checked_div(one).unwrap_or(0) * one;
            start + behind(types, t, rel - start, depth + 1)
        }
        Type::Named(n) => {
            let Some(Def { kind: Kind::Struct(fields) | Kind::Union(fields), .. }) = types.get(n) else { return size };
            let next = |f: &Field| {
                let start = f.offset as u64;
                match rel.checked_sub(start) {
                    None => Some(start),
                    Some(rel) if rel < types.size_of(&f.ty) => Some(start + behind(types, &f.ty, rel, depth + 1)),
                    _ => None,
                }
            };
            fields.iter().filter_map(next).min().unwrap_or(size)
        }
        _ => size,
    }
}

/// An import: one number, whichever of its names it goes by.
pub(in crate::re) fn thunk(name: &str) -> bool {
    matches!(plain(name), "IMAGE_THUNK_DATA32" | "IMAGE_THUNK_DATA64")
}

fn descend(types: &Types, ty: &Type, rel: u64, base: u64, out: &mut Place, depth: usize) -> (Type, Range<u64>) {
    let whole = || (ty.clone(), 0..types.size_of(ty));
    if depth > MAX_DEPTH {
        return whole();
    }
    let inside = |t: &Type, at: u64, out: &mut Place| {
        let (ty, r) = descend(types, t, rel - at, base.saturating_add(at), out, depth + 1);
        (ty, at + r.start..at + r.end)
    };
    match types.strip(ty) {
        Type::Array(t, _) if !matches!(types.strip(t), Type::Prim(Prim::Char(_))) => {
            let size = types.size_of(t);
            let i = rel.checked_div(size).unwrap_or(0);
            out.path.push_str(&format!("[{i}]"));
            out.array = Some(base);
            inside(t, i * size, out)
        }
        Type::List(..) => {
            let p = types.ptr() as u64;
            let (name, at) = if rel < p { ("Flink", 0) } else { ("Blink", p) };
            if !out.path.is_empty() {
                out.path.push('.');
            }
            out.path.push_str(name);
            (ty.clone(), at..at + p)
        }
        Type::Named(n) if thunk(n) => whole(),
        Type::Named(n) => {
            let Some(Def { kind: Kind::Struct(fields) | Kind::Union(fields), .. }) = types.get(n) else { return whole() };
            let start = out.path.len();
            // The fields of an anonymous member are those of the struct around it.
            let owns = !matches!(out.owners.last(), Some((o, at)) if *at <= base && types.get(o).is_some_and(|d| anonymous(types, d, n, base - at, 0)));
            if owns {
                out.owners.push((n.clone(), base));
            }
            for f in fields {
                let mut span = f.offset as u64..f.offset as u64 + types.size_of(&f.ty);
                if let Some((bit, width)) = f.bits {
                    span = span.start + bit as u64 / 8..span.start + (bit as u64 + width as u64).div_ceil(8);
                }
                if !span.contains(&rel) {
                    continue;
                }
                if !f.name.is_empty() {
                    if start > 0 {
                        out.path.push('.');
                    }
                    out.path.push_str(&f.name);
                    out.bits = f.bits;
                    return if f.bits.is_some() { (f.ty.clone(), span) } else { inside(&f.ty, span.start, out) };
                }
                // An anonymous member may have a hole here that another alternative fills.
                let found = inside(&f.ty, span.start, out);
                if out.path.len() > start {
                    // Nested names were added as if they were the first ones.
                    return found;
                }
            }
            whole()
        }
        _ => whole(),
    }
}

/// Whether `d` has an anonymous member of the type `name` at `offset`.
fn anonymous(types: &Types, d: &Def, name: &str, offset: u64, depth: usize) -> bool {
    let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return false };
    fields.iter().filter(|f| f.name.is_empty() && f.offset as u64 <= offset).any(|f| match types.strip(&f.ty) {
        Type::Named(n) => **n == *name && f.offset as u64 == offset || depth < 8 && types.get(n).is_some_and(|d| anonymous(types, d, name, offset - f.offset as u64, depth + 1)),
        _ => false,
    })
}

const MAX_NODES: usize = 6000;
const MAX_DEPTH: usize = 24;
/// Entries of a list that are followed.
pub const MAX_ENTRIES: usize = 4096;
/// Array elements shown before the rest is summed up.
const MAX_ITEMS: u32 = 100;
const MAX_TEXT: usize = 200;
const UNREADABLE: &str = "unreadable";

#[derive(Default)]
struct Value {
    text: String,
    target: Option<u64>,
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self { text, target: None }
    }
}
impl From<&str> for Value {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

/// Numbers whose type name says more than their size does.
#[derive(Clone, Copy, PartialEq)]
enum Sense {
    Plain,
    NtStatus,
    HResult,
    Win32,
    Net,
    Ipv4,
    Ipv6,
    Mac,
    Color,
    Address,
}

fn sense(name: &str) -> Sense {
    match name {
        "NTSTATUS" => Sense::NtStatus,
        "HRESULT" | "SCODE" => Sense::HResult,
        "WIN32_ERROR" | "LSTATUS" => Sense::Win32,
        "BE16" | "BE32" | "ETHERTYPE" => Sense::Net,
        "IPV4_ADDRESS" => Sense::Ipv4,
        "IPV6_ADDRESS" => Sense::Ipv6,
        "MAC_ADDRESS" => Sense::Mac,
        "COLORREF" => Sense::Color,
        "VA32" | "VA64" => Sense::Address,
        _ => Sense::Plain,
    }
}

/// `game::Player` for `.?AVPlayer@game@@`. None for templates and the like.
fn class_name(raw: &str) -> Option<String> {
    let body = raw.strip_prefix(".?A")?.strip_suffix("@@")?;
    let body = body.strip_prefix(['V', 'U', 'T']).or(body.strip_prefix("W4"))?;
    let plain = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !p.starts_with(|c: char| c.is_ascii_digit());
    body.split('@').all(plain).then(|| body.split('@').rev().collect::<Vec<_>>().join("::"))
}

/// What to say about a struct in one line, where the first few fields are not it.
const SUMMARY: &[(&str, &[&str])] = &[
    ("IMAGE_DOS_HEADER", &["e_magic", "e_lfanew"]),
    ("IMAGE_FILE_HEADER", &["Machine", "NumberOfSections", "TimeDateStamp", "Characteristics"]),
    ("IMAGE_OPTIONAL_HEADER32", &["Subsystem", "AddressOfEntryPoint", "ImageBase", "SizeOfImage"]),
    ("IMAGE_OPTIONAL_HEADER64", &["Subsystem", "AddressOfEntryPoint", "ImageBase", "SizeOfImage"]),
    ("IMAGE_NT_HEADERS32", &["Signature", "FileHeader"]),
    ("IMAGE_NT_HEADERS64", &["Signature", "FileHeader"]),
    ("IMAGE_SECTION_HEADER", &["Name", "VirtualAddress", "SizeOfRawData", "Characteristics"]),
    ("IMAGE_SECTION_HEADER::Misc", &["VirtualSize"]),
    ("IMAGE_IMPORT_DESCRIPTOR", &["Name", "FirstThunk"]),
    ("IMAGE_DELAYLOAD_DESCRIPTOR", &["DllNameRVA"]),
    ("IMAGE_IMPORT_BY_NAME", &["Name", "Hint"]),
    ("IMAGE_EXPORT_DIRECTORY", &["Name", "NumberOfFunctions", "NumberOfNames"]),
    ("IMAGE_DEBUG_DIRECTORY", &["Type", "SizeOfData", "PointerToRawData"]),
    ("CV_INFO_PDB70", &["PdbFileName", "Age", "Signature"]),
    ("RUNTIME_FUNCTION", &["BeginAddress", "EndAddress"]),
    ("VS_FIXEDFILEINFO", &["dwFileType", "dwFileFlags", "dwFileOS"]),
    ("RTTICompleteObjectLocator", &["pTypeDescriptor", "offset"]),
    ("RTTIBaseClassDescriptor", &["pTypeDescriptor"]),
    ("LDR_DATA_TABLE_ENTRY", &["BaseDllName", "DllBase", "SizeOfImage"]),
    ("PEB", &["ImageBaseAddress", "BeingDebugged", "OSBuildNumber"]),
    ("TEB", &["ClientId", "ProcessEnvironmentBlock", "LastErrorValue"]),
    ("RTL_USER_PROCESS_PARAMETERS", &["CommandLine", "ImagePathName"]),
    ("SYSTEM_PROCESS_INFORMATION", &["ImageName", "UniqueProcessId", "NumberOfThreads"]),
    ("OBJECT_ATTRIBUTES", &["ObjectName", "Attributes"]),
    ("RTL_CRITICAL_SECTION", &["LockCount", "RecursionCount", "OwningThread"]),
    ("EXCEPTION_RECORD", &["ExceptionCode", "ExceptionAddress", "ExceptionFlags"]),
    ("CONTEXT", &["Rip", "Rsp", "Eip", "Esp"]),
    ("WOW64_CONTEXT", &["Eip", "Esp"]),
    ("ARM64_NT_CONTEXT", &["Pc", "Sp"]),
    ("WIN32_FIND_DATAA", &["cFileName", "dwFileAttributes"]),
    ("WIN32_FIND_DATAW", &["cFileName", "dwFileAttributes"]),
    ("PROCESSENTRY32", &["szExeFile", "th32ProcessID"]),
    ("PROCESSENTRY32W", &["szExeFile", "th32ProcessID"]),
    ("MODULEENTRY32", &["szModule", "modBaseAddr"]),
    ("MODULEENTRY32W", &["szModule", "modBaseAddr"]),
    ("MEMORY_BASIC_INFORMATION", &["BaseAddress", "State", "Protect", "Type"]),
    ("WNDCLASSEXA", &["lpszClassName", "lpfnWndProc"]),
    ("WNDCLASSEXW", &["lpszClassName", "lpfnWndProc"]),
    ("WNDCLASSA", &["lpszClassName", "lpfnWndProc"]),
    ("WNDCLASSW", &["lpszClassName", "lpfnWndProc"]),
    ("LOGFONTA", &["lfFaceName", "lfHeight"]),
    ("LOGFONTW", &["lfFaceName", "lfHeight"]),
    ("BITMAPINFOHEADER", &["biWidth", "biHeight", "biBitCount"]),
    ("MINIDUMP_MODULE", &["ModuleNameRva", "BaseOfImage", "SizeOfImage"]),
    ("MINIDUMP_UNLOADED_MODULE", &["ModuleNameRva", "BaseOfImage", "SizeOfImage"]),
    ("MINIDUMP_HANDLE_DESCRIPTOR_2", &["TypeNameRva", "ObjectNameRva", "Handle"]),
    ("MINIDUMP_DIRECTORY", &["StreamType", "Location"]),
    ("CM_KEY_NODE", &["Name", "Flags"]),
    ("CM_KEY_VALUE", &["Name", "Type"]),
    ("DRIVER_OBJECT", &["DriverName", "DriverInit"]),
    ("API_SET_NAMESPACE", &["Version", "Count"]),
];

/// The data directories by number, with what each leads to. `#` is the width of the headers.
const DIRECTORIES: [(&str, &str); 16] = [
    ("Export", "RVA(IMAGE_EXPORT_DIRECTORY)"),
    ("Import", "RVA(IMAGE_IMPORT_DESCRIPTOR[Size / 20])"),
    ("Resource", "RVA(IMAGE_RESOURCE_DIRECTORY)"),
    ("Exception", "RVA(RUNTIME_FUNCTION[Size / 12])"),
    // Certificates are not mapped.
    ("Security", "FILEOFFSET(WIN_CERTIFICATE)"),
    ("Relocations", "RVA(IMAGE_BASE_RELOCATION)"),
    ("Debug", "RVA(IMAGE_DEBUG_DIRECTORY[Size / 28])"),
    ("Architecture", "RVA(void)"),
    ("Global pointer", "RVA(void)"),
    ("TLS", "RVA(IMAGE_TLS_DIRECTORY#)"),
    ("Load config", "RVA(IMAGE_LOAD_CONFIG_DIRECTORY#)"),
    ("Bound import", "RVA(IMAGE_BOUND_IMPORT_DESCRIPTOR)"),
    ("Import addresses", "RVA(VA#(void)[Size / (# / 8)])"),
    ("Delay import", "RVA(IMAGE_DELAYLOAD_DESCRIPTOR[Size / 32])"),
    ("CLR header", "RVA(IMAGE_COR20_HEADER)"),
    ("Reserved", "RVA(void)"),
];

/// What the data directory with this number leads to.
pub fn directory(types: &Types, n: usize, wide: bool) -> Option<Type> {
    parse::expr(&DIRECTORIES.get(n)?.1.replace('#', if wide { "64" } else { "32" }), types).ok()
}

/// `BaseClasses` as `base classes`.
fn words(camel: &str) -> String {
    let mut out = String::new();
    for c in camel.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// `count` of what `noun` is the plural of.
fn some(count: u64, noun: &str) -> String {
    let n = if count < 10_000 { count.to_string() } else { thousands(count) };
    let one = noun.strip_suffix("ies").map(|n| format!("{n}y")).or_else(|| noun.strip_suffix("sses").map(|n| format!("{n}ss"))).unwrap_or_else(|| noun.trim_end_matches('s').into());
    format!("{n} {}", if count == 1 { &one } else { noun })
}

/// `count` things in the words of the field that leads to them or of the one that counts them:
/// `1698 names` for `AddressOfNames`, `2 base classes` for `numBaseClasses`.
fn several(types: &Types, field: &str, rule: &str, of: &Type, count: u64) -> String {
    let told = |word: &str, before: &[&str]| before.iter().find_map(|p| word.strip_prefix(p)).filter(|w| w.ends_with('s') && w.chars().all(char::is_alphanumeric)).map(words);
    if let Some(noun) = told(field, &["AddressOf", "PointerTo", "OffsetTo"]).or_else(|| told(rule, &["NumberOf", "num"])) {
        return some(count, &noun);
    }
    let noun = match types.strip(of) {
        Type::Prim(Prim::Int(1, _) | Prim::Hex(1)) => "bytes",
        Type::Offset(_, _, t) | Type::Pointer(t) => match types.strip(t) {
            Type::Function => "functions",
            Type::Prim(Prim::Char(_)) => "strings",
            Type::Array(t, _) if matches!(types.strip(t), Type::Prim(Prim::Char(_))) => "strings",
            _ if matches!(types.strip(of), Type::Pointer(_)) => "pointers",
            _ => "offsets",
        },
        _ => return format!("{} × {}", thousands(count), name(of)),
    };
    some(count, noun)
}

/// Whether numbers of this type are read as leading somewhere. Other pointers have a shorter way.
fn leads(shape: &Type) -> bool {
    match shape {
        Type::Offset(..) | Type::Prim(Prim::Rva | Prim::FileOffset) => true,
        Type::Pointer(t) => matches!(**t, Type::Counted(..)),
        _ => false,
    }
}

/// `width` bits of `raw`, starting at `bit`.
fn cut(raw: u64, bit: u8, width: u8) -> u64 {
    raw >> bit.min(63) & if width >= 64 { u64::MAX } else { (1 << width) - 1 }
}

/// `X` for `_X` and `tagX`: PDBs only know the tag.
fn plain(name: &str) -> &str {
    name.strip_prefix("tag").or(name.strip_prefix('_')).unwrap_or(name)
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn extend(raw: u64, bits: u32) -> i64 {
    let shift = 64 - bits.clamp(1, 64);
    ((raw << shift) as i64) >> shift
}

/// The names of flags that make up a number, and what is left of it.
pub(crate) fn combined(values: &[(Arc<str>, u64)], raw: u64) -> Vec<String> {
    // Names for several bits at once go first: ALIGN_16BYTES is not 1BYTES and 8BYTES.
    let mut fits: Vec<&(Arc<str>, u64)> = values.iter().filter(|v| v.1 != 0 && raw & v.1 == v.1).collect();
    fits.sort_by_key(|v| std::cmp::Reverse(v.1.count_ones()));
    let mut left = raw;
    fits.retain(|v| {
        let new = left & v.1 != 0;
        left &= !v.1;
        new
    });
    fits.sort_by_key(|v| v.1);
    let left = (left != 0).then(|| format!("0x{left:X}"));
    fits.iter().map(|v| v.0.to_string()).chain(left).collect()
}

fn quote(text: &str, wide: bool, more: bool) -> String {
    let mut s = String::from(if wide { "L\"" } else { "\"" });
    for c in text.chars() {
        match c {
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            '"' | '\\' => s.extend(['\\', c]),
            c if c.is_control() => s.push_str(&format!("\\x{:02X}", c as u32)),
            c => s.push(c),
        }
    }
    s + if more { "…\"" } else { "\"" }
}

/// Length of the prefix all names share, up to an underscore: `IMAGE_FILE_MACHINE_`.
pub fn shared(values: &[(Arc<str>, u64)]) -> usize {
    let Some((first, rest)) = values.split_first().filter(|v| !v.1.is_empty()) else { return 0 };
    let mut n = first.0.len();
    for (v, _) in rest {
        n = first.0.bytes().take(n).zip(v.bytes()).take_while(|(a, b)| a == b).count();
    }
    let n = first.0[..n].rfind('_').map_or(0, |i| i + 1);
    if values.iter().any(|v| v.0.len() == n) { 0 } else { n }
}

fn ipv6(b: &[u8]) -> String {
    b.try_into().map_or(String::new(), |b: [u8; 16]| std::net::Ipv6Addr::from(b).to_string())
}

struct Reader<'a> {
    env: Env<'a>,
    left: Cell<usize>,
    /// The structs around what is being read, outermost first.
    owners: RefCell<Vec<(Arc<str>, u64)>>,
    /// Where the innermost array around it starts.
    array: Cell<Option<u64>>,
}

impl<'a> Reader<'a> {
    fn new(env: Env<'a>, owners: &[(Arc<str>, u64)]) -> Self {
        Self { env, left: Cell::new(MAX_NODES), owners: RefCell::new(owners.to_vec()), array: Cell::new(None) }
    }

    /// A reader for one field, the field and where it starts.
    fn placed(env: &Env<'a>, place: &Place) -> (Self, Field, u64) {
        let name = place.path.rsplit('.').next().unwrap_or_default();
        let at = place.range.start - place.bits.map_or(0, |b| b.0 as u64 / 8);
        let reader = Self::new(env.at(at), &place.owners);
        reader.array.set(place.array);
        (reader, Field { name: name.into(), ty: place.ty.clone(), offset: 0, bits: place.bits }, at)
    }

    /// `read`s the number at `at` as `field`. If that is not good, tries what else a union has there:
    /// an entry of a resource directory leads to data or to another directory.
    fn readings<T>(&self, field: &Field, at: u64, read: impl Fn(&Field, u64) -> Option<T>, good: impl Fn(&T) -> bool) -> Option<T> {
        if composed(self.env.types, &field.ty) {
            return None;
        }
        let read = |f: &Field| {
            let size = match self.env.types.strip(&f.ty) {
                // Half of it.
                Type::List(..) => self.env.types.ptr() as u64,
                t => self.env.types.size_of(t),
            };
            let raw = self.uint(at, size)?;
            read(f, f.bits.map_or(raw, |(bit, width)| cut(raw, bit, width)))
        };
        let first = read(field);
        if first.as_ref().is_some_and(&good) {
            return first;
        }
        let owner = self.owners.borrow().last().and_then(|(n, at)| Some((self.env.types.get(n)?, *at)));
        let mut others = vec![];
        if let Some((d, base)) = owner {
            self.at_place(d, base, at, 0, &mut others);
        }
        others.into_iter().filter(|f| f.name != field.name).filter_map(read).find(good).or(first)
    }

    /// The fields of `d` that start at `at`, also those in anonymous members.
    fn at_place<'t>(&'t self, d: &'t Def, base: u64, at: u64, depth: usize, out: &mut Vec<&'t Field>) {
        let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return };
        for f in fields {
            let start = base.saturating_add(f.offset as u64);
            match self.env.types.strip(&f.ty) {
                Type::Named(n) if f.name.is_empty() && f.bits.is_none() && depth < 8 => {
                    if let Some(d) = self.env.types.get(n) {
                        self.at_place(d, start, at, depth + 1, out);
                    }
                }
                _ if start == at && f.bits.is_none_or(|b| b.0 == 0) => out.push(f),
                _ => {}
            }
        }
    }

    /// Runs `f` as a part of the struct `d` at `at`.
    fn within<T>(&self, d: &Def, at: u64, f: impl FnOnce() -> T) -> T {
        self.owners.borrow_mut().push((d.name.clone(), at));
        let out = f();
        self.owners.borrow_mut().pop();
        out
    }

    /// Where `raw`, found in the field at `at`, leads.
    fn lead(&self, field: &Field, raw: u64, at: u64) -> Option<Lead> {
        let env = self.env;
        let Trace { anchor, base, to: to_va, target, ty } = self.trace(field, raw, at)?;
        let owners = self.owners.borrow().clone();
        let owner = owners.last().and_then(|(n, at)| Some((env.types.get(n)?, *at)));
        let named = |name: &str| owner.and_then(|(d, at)| self.number_in(d, name, at));
        let fits = |n: &u64, size: u64| target.is_some_and(|t| n.checked_mul(size.max(1)).is_some_and(|len| len <= env.snap.len() - t));
        let mut say = String::new();
        let (ty, count) = match &ty {
            Type::Counted(of, rule) => {
                // A length that runs past the end is no length.
                let n = count(rule, &named).filter(|n| fits(n, env.types.size_of(of)));
                say = n.map_or(say, |n| several(env.types, &field.name, rule, of, n));
                (Type::Array(of.clone(), n.map_or(0, |n| n as u32)), n.map(|n| (self.source(rule, owner), n)))
            }
            // The headers have tables whose entries no type can tell, and how many there are.
            t => {
                let counter = field.name.strip_suffix("Table").map(|stem| (stem, format!("{stem}Count")));
                let n = counter.and_then(|(stem, c)| Some((stem, named(&c).filter(|n| *n > 0 && fits(n, 4))?, c)));
                if let Some((stem, n, _)) = &n {
                    let noun = &stem[stem.rfind(char::is_uppercase).unwrap_or(0)..].to_lowercase();
                    say = some(*n, &noun.strip_suffix('y').map_or_else(|| format!("{noun}s"), |y| format!("{y}ies")));
                }
                (t.clone(), n.map(|(_, n, c)| (self.source(&c, owner), n)))
            }
        };
        if say.is_empty() {
            say = match env.types.strip(&ty) {
                _ if let Type::List(owner, link) = env.types.strip(&field.ty) => self.link(owner, link, at),
                Type::Named(n) if thunk(n) => target.map(|t| self.imports(owner, at, t)).unwrap_or_default(),
                _ if anchor == Anchor::File && target.is_none() && env.image.is_some_and(Image::is_memory) => "in the file, not in memory".into(),
                _ => self.landing(&ty, to_va, target, anchor == Anchor::File),
            };
        }
        Some(Lead { anchor, base, to: to_va, target, ty, count, say })
    }

    /// What one half of a list entry leads to: from the head to all there are, from there on to the next.
    fn link(&self, owner: &Arc<str>, field: &str, at: u64) -> String {
        let inside = self.owners.borrow().iter().any(|o| self.env.types.same(&o.0, owner));
        let all = || Some(self.list(owner, field, at).text).filter(|t| t.contains('×'));
        if inside { None } else { all() }.unwrap_or_else(|| self.half(owner, field, at).text)
    }

    /// `13 functions of ntdll.dll`, for a list of imports at `target` that the struct `owner` leads to.
    fn imports(&self, owner: Option<(&Def, u64)>, at: u64, target: u64) -> String {
        let w = self.env.types.ptr() as u64;
        let n = (0..MAX_ENTRIES as u64).take_while(|i| self.uint(target + i * w, w).is_some_and(|v| v != 0)).count() as u64;
        let name = owner.and_then(|(d, start)| self.number_in(d, "Name", start).or_else(|| self.number_in(d, "DllNameRVA", start)));
        let library = name.zip(module::base(&self.env, at)).and_then(|(rva, base)| self.text(self.offset(base.wrapping_add(rva))?, MAX_TEXT, false));
        some(n, "functions") + &library.map_or(String::new(), |l| format!(" of {}", l.0))
    }

    /// The part of `lead` that finds the place. `ty` still has its rules for lengths.
    fn trace(&self, field: &Field, raw: u64, at: u64) -> Option<Trace> {
        let env = self.env;
        let owners = self.owners.borrow();
        let owner = owners.last().and_then(|(n, at)| Some((env.types.get(n)?, *at)));
        let directory;
        let ty = match (env.types.strip(&field.ty), &owners[..]) {
            // The only offsets whose meaning is their position.
            (Type::Prim(Prim::Rva), [.., (headers, at), (d, own)]) if plain(d) == "IMAGE_DATA_DIRECTORY" => {
                let (first, _) = self.field(env.types.get(headers)?, "DataDirectory", 0, 0)?;
                let i = own.checked_sub(at + first.offset as u64)? / 8;
                directory = self::directory(env.types, i as usize, !headers.ends_with("32"))?;
                &directory
            }
            (t, _) => t,
        };
        let (anchor, size, to) = match ty {
            Type::Offset(anchor, size, to) => (*anchor, *size, &**to),
            Type::Prim(Prim::Rva) => (Anchor::Module, 4, &Type::Prim(Prim::Void)),
            Type::Prim(Prim::FileOffset) => (Anchor::File, 4, &Type::Prim(Prim::Void)),
            Type::Pointer(to) => (Anchor::Address, env.types.ptr(), &**to),
            // Only ever one half of it: see `descend`.
            Type::List(owner, link) => {
                let (_, by) = self.field(env.types.get(owner)?, link, 0, 0)?;
                let start = at - if &*field.name == "Blink" { env.types.ptr() as u64 } else { 0 };
                let target = self.offset(raw).filter(|&t| t != start).and_then(|t| t.checked_sub(by))?;
                return Some(Trace { anchor: Anchor::Address, base: 0, to: raw.wrapping_sub(by), target: Some(target), ty: Type::Named(owner.clone()) });
            }
            Type::Named(n) if thunk(n) => {
                let top = 1u64 << if n.ends_with("64") { 63 } else { 31 };
                // By number.
                if raw == 0 || raw & top != 0 && raw & !top < 0x1_0000 {
                    return None;
                }
                let m = module::at(&env, at)?.range;
                let to = m.start.wrapping_add(raw);
                if raw < 1 << 31 && m.contains(&to) {
                    return Some(Trace { anchor: Anchor::Module, base: m.start, to, target: self.offset(to), ty: Type::Named("IMAGE_IMPORT_BY_NAME".into()) });
                }
                return Some(Trace { anchor: Anchor::Address, base: 0, to: raw, target: self.offset(raw), ty: Type::Function });
            }
            _ => return None,
        };
        // A bit beside an offset that says whether it is one: `OffsetToDirectory`, `DataIsDirectory`.
        let flag = |f: &Field| f.bits.is_some() && f.bits == field.bits.map(|b| (b.1, 1));
        if field.bits.is_some_and(|b| b.0 == 0)
            && let Some((d, base)) = owner
            && !self.beside(d, base, at, &flag).is_none_or(|v| v != 0)
        {
            return None;
        }
        if raw == 0 {
            return None;
        }
        let offset = |va| self.offset(va);
        let from = |start: u64, by: u64| match env.image.and_then(|i| i.offset_to_va(start)) {
            Some(va) => (va, va.wrapping_add(by), offset(va.wrapping_add(by))),
            None => (start, start.wrapping_add(by), Some(start.wrapping_add(by)).filter(|&o| o < env.snap.len())),
        };
        let (base, there, target) = match anchor {
            // The addresses in the headers of a program mean nothing where nobody has mapped it.
            Anchor::Address if env.image.is_none() && owners.first().is_some_and(|o| plain(&o.0).starts_with("IMAGE_")) => return None,
            Anchor::Address => (0, raw, offset(raw)),
            Anchor::Module => {
                let base = module::base(&env, at)?;
                (base, base.wrapping_add(raw), offset(base.wrapping_add(raw)))
            }
            // What a module in memory has from its file is elsewhere now.
            Anchor::File if env.image.is_some_and(|i| i.is_memory() && i.offset_to_va(at).is_some()) => (0, raw, module::loaded(&env, at, raw).and_then(offset)),
            Anchor::File => {
                let start = env.image.map_or(0, |i| i.start);
                (start, start.wrapping_add(raw), start.checked_add(raw).filter(|&o| o < env.snap.len()))
            }
            Anchor::Root => from(module::root(&env, at), raw),
            Anchor::Table => from(self.array.get()?, extend(raw, size as u32 * 8) as u64),
            // A field read on its own does not know its struct. The headers at the start of a module
            // are all that can be told then.
            Anchor::Struct => match owner {
                Some((_, start)) => from(start, raw),
                None => {
                    let start = env.image.zip(module::base(&env, at)).and_then(|(i, base)| i.va_to_offset(base));
                    from(start.filter(|s| (*s..s + 0x40).contains(&at))?, raw)
                }
            },
            Anchor::Itself => from(at, extend(raw, size as u32 * 8) as u64),
        };
        Some(Trace { anchor, base, to: there, target, ty: to.clone() })
    }

    /// The first field that a rule for a length names.
    fn source(&self, rule: &str, owner: Option<(&Def, u64)>) -> Range<u64> {
        let word = rule.split(|c: char| !c.is_alphanumeric() && c != '_').find(|w| w.starts_with(|c: char| c.is_alphabetic()));
        let found = word.zip(owner).and_then(|(w, (d, at))| self.field(d, w, at, 0));
        found.map_or(0..0, |(f, at)| at..at + self.env.types.size_of(&f.ty))
    }

    /// The bits of another field in the same unit as the one at `at`.
    fn beside(&self, d: &Def, base: u64, at: u64, is: &dyn Fn(&Field) -> bool) -> Option<u64> {
        let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return None };
        fields.iter().find_map(|f| {
            let place = base + f.offset as u64;
            match self.env.types.strip(&f.ty) {
                Type::Named(n) if f.name.is_empty() && f.bits.is_none() => self.beside(self.env.types.get(n)?, place, at, is),
                _ if place == at && is(f) => self.uint(at, self.env.types.size_of(&f.ty)).zip(f.bits).map(|(raw, (bit, width))| cut(raw, bit, width)),
                _ => None,
            }
        })
    }

    /// What is at the end of an offset, in a few words.
    fn landing(&self, ty: &Type, va: u64, target: Option<u64>, file: bool) -> String {
        let types = self.env.types;
        let text = |t: u64, size: u8| self.quoted(t, MAX_TEXT, size);
        let char = |t: &Type| if let Type::Prim(Prim::Char(n)) = types.strip(t) { Some(*n) } else { None };
        let say = match (types.strip(ty), target) {
            // Names belong to addresses, and this is none.
            (Type::Prim(Prim::Void), _) if file => None,
            (t @ (Type::Function | Type::Prim(Prim::Void)), _) => self.pointee(va, Some(t), false).0,
            (Type::Prim(Prim::Char(n)), Some(t)) => text(t, *n),
            (Type::Array(of, _), Some(t)) if let Some(n) = char(of) => text(t, n),
            (Type::Named(n), Some(t)) if plain(n) == "IMAGE_IMPORT_BY_NAME" => text(t + 2, 1),
            (Type::Named(n), Some(t)) => types.get(n).and_then(|d| self.known(d, t, true)).map(|v| v.text).filter(|t| !t.is_empty()).or_else(|| Some(n.to_string())),
            (t @ (Type::Pointer(_) | Type::Offset(..)), Some(at)) => match self.value(t, at, true, 1).text {
                v if v.is_empty() || v == "0" || v == "null" => Some("null".into()),
                v => Some(format!("{} to {v}", if matches!(t, Type::Pointer(_) | Type::Offset(Anchor::Address, ..)) { "pointer" } else { "offset" })),
            },
            (t @ Type::Prim(_), Some(at)) => Some(self.value(t, at, true, 1).text),
            (t, Some(_)) => Some(name(t)),
            _ => None,
        };
        say.unwrap_or_default()
    }

    /// The value of a number that leads somewhere.
    fn led(&self, field: &Field, raw: u64, at: u64, brief: bool) -> Value {
        if raw == 0 {
            return if let Type::Pointer(_) = self.env.types.strip(&field.ty) { "null" } else { "0" }.into();
        }
        let hex = format!("0x{raw:X}");
        match self.lead(field, raw, at) {
            Some(l) if l.say.is_empty() => Value { text: hex, target: l.target },
            Some(l) => Value { text: if brief { l.say } else { format!("{hex} → {}", l.say) }, target: l.target },
            None => hex.into(),
        }
    }

    /// Where an address is in the file. Without an image the two are the same.
    fn offset(&self, va: u64) -> Option<u64> {
        self.env.image.map_or(Some(va), |i| i.va_to_offset(va)).filter(|&o| o < self.env.snap.len())
    }

    /// See the function of that name. Bounded, and only as far as each leads back to the one before.
    fn neighbours(&self, owner: &str, field: &str, at: u64) -> Option<(Vec<u64>, u64)> {
        let p = self.env.types.ptr() as u64;
        let (_, link) = self.field(self.env.types.get(owner)?, field, 0, 0)?;
        let (mut out, mut here) = (vec![], at);
        while out.len() < MAX_ENTRIES {
            let next = self.offset(self.uint(here, p)?).filter(|&n| n != at && n >= link);
            let Some(next) = next.filter(|&n| self.uint(n.saturating_add(p), p).and_then(|v| self.offset(v)) == Some(here)) else { break };
            out.push(next);
            here = next;
        }
        Some((out, link))
    }

    fn list(&self, owner: &Arc<str>, field: &str, at: u64) -> Value {
        // From an entry the others are as many: itself is not counted, but the head is.
        match self.neighbours(owner, field, at) {
            Some((v, _)) if v.is_empty() => if self.uint(at, 8) == Some(0) { "0" } else { "empty" }.into(),
            Some((v, link)) => {
                let more = if v.len() == MAX_ENTRIES { "more than " } else { "" };
                Value { text: format!("{more}{} × {owner}", thousands(v.len() as u64)), target: Some(v[0] - link) }
            }
            None => UNREADABLE.into(),
        }
    }

    /// One of the two pointers of a list entry, which leads to the struct that the neighbour is in.
    fn half(&self, owner: &Arc<str>, field: &str, at: u64) -> Value {
        let link = self.env.types.get(owner).and_then(|d| self.field(d, field, 0, 0)).map_or(0, |f| f.1);
        let Some(raw) = self.uint(at, self.env.types.ptr() as u64) else { return UNREADABLE.into() };
        let target = self.offset(raw).and_then(|t| t.checked_sub(link));
        let what = target.map_or(String::new(), |t| self.value(&Type::Named(owner.clone()), t, true, 1).text);
        Value { text: if what.is_empty() { format!("0x{raw:X}") } else { format!("0x{raw:X} → {what}") }, target }
    }

    fn bytes(&self, at: u64, n: u64) -> Option<Cow<'a, [u8]>> {
        let end = at.checked_add(n).filter(|&e| e <= self.env.snap.len())?;
        Some(if n == 0 { Cow::Borrowed(&[]) } else { self.env.snap.slice(at..end) })
    }

    fn uint(&self, at: u64, size: u64) -> Option<u64> {
        let b = self.bytes(at, size.min(8))?;
        let push = |v: u64, &b: &u8| v << 8 | b as u64;
        Some(if self.env.big_endian { b.iter().fold(0, push) } else { b.iter().rev().fold(0, push) })
    }

    /// Text at `at`: up to a NUL or `max` characters.
    fn text(&self, at: u64, max: usize, wide: bool) -> Option<(String, bool)> {
        let size = if wide { 2 } else { 1 };
        if at >= self.env.snap.len() {
            return None;
        }
        let take = max.min(MAX_TEXT + 1) * size;
        let end = at.saturating_add(take as u64).min(self.env.snap.len());
        let b = self.env.snap.slice(at..end);
        let (s, n) = if wide {
            let le = !self.env.big_endian;
            let units: Vec<u16> = b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).take_while(|&c| c != 0).collect();
            (String::from_utf16_lossy(&units), units.len())
        } else {
            let b = &b[..b.iter().position(|&b| b == 0).unwrap_or(b.len())];
            // Not everything is UTF-8; fall back to one character per byte.
            (std::str::from_utf8(b).map_or_else(|e| if e.error_len().is_none() { String::from_utf8_lossy(b).into_owned() } else { b.iter().map(|&b| b as char).collect() }, String::from), b.len())
        };
        if n > MAX_TEXT {
            return Some((s.chars().take(MAX_TEXT).collect(), true));
        }
        Some((s, false))
    }

    /// A string of characters of `unit` bytes.
    fn quoted(&self, at: u64, max: usize, unit: u8) -> Option<String> {
        if unit < 4 {
            return self.text(at, max, unit == 2).map(|(s, more)| quote(&s, unit == 2, more));
        }
        let all = (0..max.min(MAX_TEXT + 1) as u64).map_while(|i| self.uint(at + 4 * i, 4)).take_while(|c| *c != 0);
        let s: String = all.map(|c| char::from_u32(c as u32).unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
        let more = s.chars().count() > MAX_TEXT;
        (at < self.env.snap.len()).then(|| quote(&s.chars().take(MAX_TEXT).collect::<String>(), false, more))
    }

    /// A string that starts at `at` and is clearly meant to be one.
    fn preview(&self, at: u64) -> Option<String> {
        let good = |s: &str| s.chars().count() >= 4 && s.chars().all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'));
        let (s, more) = self.text(at, MAX_TEXT, false)?;
        // Bytes above 0x7F are only text if they are valid UTF-8.
        if good(&s) && s.is_ascii() {
            return Some(quote(&s, false, more));
        }
        let (s, more) = self.text(at, MAX_TEXT, true)?;
        (good(&s) && s.chars().filter(|c| c.is_ascii()).count() * 4 >= s.chars().count() * 3).then(|| quote(&s, true, more))
    }

    /// Name or contents of what is at `va`, for after the arrow. The section alone says little,
    /// so `brief` leaves it out.
    fn pointee(&self, va: u64, to: Option<&Type>, brief: bool) -> (Option<String>, Option<u64>) {
        let Some(image) = self.env.image else { return (None, None) };
        let target = image.va_to_offset(va);
        let section = || image.sections.iter().find(|s| s.va != 0 && va >= s.va && va - s.va < s.vsize.max(s.size));
        let exact = || image.name_at(va).map(String::from);
        let near = || section().filter(|s| s.exec).and_then(|_| image.locate(va));
        let place = || section().filter(|s| !brief && !s.name.is_empty()).map(|s| s.name.clone());
        let to = to.map(|t| self.env.types.strip(t));
        let say = match (to, target) {
            (Some(Type::Prim(Prim::Char(n))), Some(t)) => self.quoted(t, MAX_TEXT, *n),
            (Some(Type::Function), _) => exact().or_else(near).or_else(place),
            (Some(Type::Named(n)), Some(t)) if matches!(plain(n), "UNICODE_STRING" | "STRING" | "TypeDescriptor") => {
                let text = self.env.types.get(n).and_then(|d| self.known(d, t, true)).map(|v| v.text);
                text.or_else(exact).or_else(place)
            }
            (None | Some(Type::Prim(Prim::Void)), Some(t)) => {
                let code = section().is_some_and(|s| s.exec);
                exact().or_else(|| if code { None } else { self.preview(t) }).or_else(near).or_else(place)
            }
            _ => exact().or_else(near).or_else(place),
        };
        (say, target)
    }

    fn pointer(&self, va: u64, to: Option<&Type>, brief: bool) -> Value {
        if va == 0 {
            return "null".into();
        }
        let (say, target) = self.pointee(va, to, brief);
        let text = match say {
            Some(s) if brief => s,
            Some(s) => format!("0x{va:X} → {s}"),
            None => format!("0x{va:X}"),
        };
        Value { text, target }
    }

    fn number(raw: u64, bits: u32, signed: bool, brief: bool) -> String {
        let v = extend(raw, bits);
        let dec = if signed { v.to_string() } else { raw.to_string() };
        let small = if signed { v.unsigned_abs() < 10 && v >= 0 } else { raw < 10 };
        if brief || small { dec } else { format!("{dec} (0x{raw:X})") }
    }

    fn enumeration(def: &Def, raw: u64, brief: bool) -> String {
        let Kind::Enum { flags, values } = &def.kind else { return String::new() };
        let cut = shared(values);
        let number = || if def.size == 4 && raw >= 0xFFFF_0000 { (raw as u32 as i32).to_string() } else if raw < 10 { raw.to_string() } else { format!("0x{raw:X}") };
        if let Some((n, _)) = values.iter().find(|v| v.1 == raw) {
            return if brief || *flags { n[cut..].into() } else { format!("{} ({})", &n[cut..], number()) };
        }
        if !*flags || raw == 0 {
            return number();
        }
        combined(values, raw).iter().map(|n| if n.starts_with("0x") { n.as_str() } else { &n[cut..] }).collect::<Vec<_>>().join(" | ")
    }

    /// `raw` holds the value of `p`, already in the right byte order.
    fn prim(&self, p: Prim, sense: Sense, raw: u64, bits: u32, brief: bool) -> Value {
        let coded = |name: Option<&str>| -> Value {
            let hex = if raw < 10 { raw.to_string() } else { format!("0x{raw:X}") };
            match name {
                Some(n) if brief => n.into(),
                Some(n) => format!("{n} ({hex})").into(),
                None => hex.into(),
            }
        };
        match sense {
            Sense::NtStatus => return coded(win32::ntstatus(raw as u32)),
            Sense::HResult => return coded(win32::hresult(raw as u32)),
            Sense::Win32 => return coded(win32::error(raw as u32)),
            Sense::Color => return format!("#{:02X}{:02X}{:02X}", raw & 255, raw >> 8 & 255, raw >> 16 & 255).into(),
            Sense::Address => return self.pointer(raw, None, brief),
            Sense::Net => return Self::number(raw, bits, false, brief).into(),
            _ => {}
        }
        match p {
            Prim::Int(n, signed) => {
                // Addresses are often declared as plain 64-bit numbers.
                if n == 8 && bits == 64 && self.lands(raw) {
                    return self.pointer(raw, None, brief);
                }
                Self::number(raw, bits, signed, brief).into()
            }
            Prim::Hex(n) => {
                if n == 8 && self.lands(raw) {
                    return self.pointer(raw, None, brief);
                }
                if raw < 10 { raw.to_string() } else { format!("0x{raw:X}") }.into()
            }
            Prim::Bool(_) => match raw {
                0 => "false".into(),
                1 => "true".into(),
                0xFFFF if bits == 16 => "true".into(),
                _ => format!("true (0x{raw:X})").into(),
            },
            Prim::Float(4) => inspect::decode(As::F32, &(raw as u32).to_le_bytes(), true).map_or_else(String::new, |v| v.0).into(),
            Prim::Float(_) => inspect::decode(As::F64, &raw.to_le_bytes(), true).map_or_else(String::new, |v| v.0).into(),
            Prim::Char(_) => match char::from_u32(raw as u32).filter(|c| !c.is_control()) {
                Some(c) => format!("'{c}' (0x{raw:X})").into(),
                None if raw < 10 => raw.to_string().into(),
                None => format!("0x{raw:X}").into(),
            },
            Prim::FileTime => match raw {
                0 => "0".into(),
                0x7FFF_FFFF_FFFF_FFFF | u64::MAX => "never".into(),
                _ => inspect::decode(As::FileTime, &raw.to_le_bytes(), true).map_or_else(|| Self::number(raw, 64, true, brief), |v| v.0).into(),
            },
            Prim::UnixTime(n) => {
                let t = raw as i64;
                // Reproducible builds store a hash here, which mostly looks like a far future.
                match unix_time(t).filter(|_| (1..2_524_608_000).contains(&t)) {
                    Some(date) => date.into(),
                    None if raw == 0 => "0".into(),
                    None if n == 4 && raw != u32::MAX as u64 => format!("0x{raw:X} (not a date)").into(),
                    None => format!("0x{raw:X}").into(),
                }
            }
            Prim::Guid | Prim::Void | Prim::Rva | Prim::FileOffset => Value::default(),
        }
    }

    fn lands(&self, va: u64) -> bool {
        self.env.image.is_some_and(|i| va >= 0x10000 && va > i.base && i.va_to_offset(va).is_some())
    }

    fn guid(&self, at: u64, brief: bool) -> Option<String> {
        let b = self.bytes(at, 16)?;
        let text = inspect::decode(As::Guid, &b, !self.env.big_endian)?.0;
        let raw: [u8; 16] = b[..].try_into().ok()?;
        Some(match win32::guid(&raw) {
            Some(n) if brief => n.into(),
            Some(n) => format!("{{{text}}} ({n})"),
            None if raw == [0; 16] => "{0}".into(),
            None => format!("{{{text}}}"),
        })
    }

    /// Follows aliases, noting the first name that means something.
    fn strip<'t>(&'t self, ty: &'t Type) -> (&'t Type, Sense) {
        let (mut ty, mut s) = (ty, Sense::Plain);
        for _ in 0..32 {
            let Type::Named(n) = ty else { break };
            if s == Sense::Plain {
                s = sense(n);
            }
            match self.env.types.get(n) {
                Some(Def { kind: Kind::Alias(t), .. }) => ty = t,
                _ => break,
            }
        }
        (ty, s)
    }

    fn value(&self, ty: &Type, at: u64, brief: bool, depth: usize) -> Value {
        let types = self.env.types;
        let (shape, sense) = self.strip(ty);
        let size = types.size_of(shape);
        let end = at.checked_add(size);
        let whole = end.is_some_and(|e| e <= self.env.snap.len());
        match shape {
            Type::Prim(Prim::Void) | Type::Function | Type::Counted(..) => Value::default(),
            Type::Prim(_) | Type::Pointer(_) | Type::Offset(..) | Type::List(..) if !whole => UNREADABLE.into(),
            _ if leads(shape) => self.led(&Field { name: "".into(), ty: shape.clone(), offset: 0, bits: None }, self.uint(at, size).unwrap_or(0), at, brief),
            Type::Prim(Prim::Guid) => self.guid(at, brief).unwrap_or_default().into(),
            Type::Prim(p) => {
                let raw = match sense {
                    Sense::Net | Sense::Ipv4 => self.bytes(at, size).map_or(0, |b| b.iter().fold(0, |v, &b| v << 8 | b as u64)),
                    _ => self.uint(at, size).unwrap_or(0),
                };
                if sense == Sense::Ipv4 {
                    return std::net::Ipv4Addr::from(raw as u32).to_string().into();
                }
                self.prim(*p, sense, raw, size as u32 * 8, brief)
            }
            Type::Pointer(t) => self.pointer(self.uint(at, size).unwrap_or(0), Some(t), brief),
            Type::Array(t, n) => self.array(t, *n, at, sense, brief, depth),
            Type::Offset(..) => Value::default(),
            Type::List(owner, field) => self.list(owner, field, at),
            Type::Named(n) => match types.get(n) {
                Some(d) if matches!(d.kind, Kind::Enum { .. }) => {
                    if !whole {
                        return UNREADABLE.into();
                    }
                    let raw = match sense {
                        Sense::Net => self.bytes(at, size).map_or(0, |b| b.iter().fold(0, |v, &b| v << 8 | b as u64)),
                        _ => self.uint(at, size).unwrap_or(0),
                    };
                    Self::enumeration(d, raw, brief).into()
                }
                Some(_) if at >= self.env.snap.len() => UNREADABLE.into(),
                Some(d) => {
                    let mut v = self.within(d, at, || self.known(d, at, brief).unwrap_or_else(|| self.summary(d, at, depth).into()));
                    if !whole {
                        v.text = if v.text.is_empty() { "cut off by the end of the file".into() } else { format!("{} (cut off)", v.text) };
                    }
                    v
                }
                None => Value::default(),
            },
        }
    }

    fn array(&self, t: &Type, n: u32, at: u64, sense: Sense, brief: bool, depth: usize) -> Value {
        let types = self.env.types;
        let (el, _) = self.strip(t);
        if let Type::Prim(Prim::Char(size)) = el {
            // A one-element array at the end of a struct is how C89 spelled a flexible one.
            let max = if n <= 1 { MAX_TEXT + 1 } else { n as usize };
            if n > 1 && at >= self.env.snap.len() {
                return UNREADABLE.into();
            }
            return self.quoted(at, max, *size).map_or(UNREADABLE.into(), Into::into);
        }
        let count = |what: &str| -> Value { format!("{} {what}{}", thousands(n as u64), if n == 1 { "" } else { "s" }).into() };
        if n == 0 {
            return "".into();
        }
        if at >= self.env.snap.len() {
            return UNREADABLE.into();
        }
        if let Type::Prim(Prim::Int(1, _) | Prim::Hex(1)) = el {
            let Some(b) = self.bytes(at, (n as u64).min(32)) else { return UNREADABLE.into() };
            match sense {
                Sense::Ipv6 => return ipv6(&b).into(),
                Sense::Mac => return b.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-").into(),
                _ => {}
            }
            let show = b.len().min(if brief { 8 } else { 32 });
            let zero = n <= 65536 && self.bytes(at, n as u64).is_some_and(|b| b.iter().all(|&b| b == 0));
            if zero && n > 8 {
                return format!("{} zero bytes", thousands(n as u64)).into();
            }
            let hex: Vec<String> = b[..show].iter().map(|b| format!("{b:02X}")).collect();
            let more = if (show as u32) < n { format!(" … ({} bytes)", thousands(n as u64)) } else { String::new() };
            return (hex.join(" ") + &more).into();
        }
        let scalar = matches!(el, Type::Prim(_) | Type::Pointer(_) | Type::Offset(..)) || matches!(el, Type::Named(n) if types.get(n).is_some_and(|d| matches!(d.kind, Kind::Enum { .. })));
        if !scalar || depth > 1 {
            return count("item");
        }
        let size = types.size_of(el);
        let zero = n > 4 && size * n as u64 <= 65536 && self.bytes(at, size * n as u64).is_some_and(|b| b.iter().all(|&b| b == 0));
        if zero {
            return format!("{} zeros", thousands(n as u64)).into();
        }
        let around = self.array.replace(Some(at));
        let mut parts: Vec<String> = (0..n.min(6)).map(|i| self.value(t, at.saturating_add(i as u64 * size), true, depth + 1).text).collect();
        if n > 6 {
            parts.push(format!("… {} in all", thousands(n as u64)));
        }
        self.array.set(around);
        parts.join(", ").into()
    }

    /// A direct field, or one of an anonymous member.
    fn field<'t>(&'t self, d: &'t Def, name: &str, base: u64, depth: usize) -> Option<(&'t Field, u64)> {
        let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return None };
        if let Some(f) = fields.iter().find(|f| *f.name == *name) {
            return Some((f, base.saturating_add(f.offset as u64)));
        }
        if depth > 8 {
            return None;
        }
        fields.iter().filter(|f| f.name.is_empty()).find_map(|f| match self.env.types.strip(&f.ty) {
            Type::Named(n) => self.field(self.env.types.get(n)?, name, base.saturating_add(f.offset as u64), depth + 1),
            _ => None,
        })
    }

    fn number_in(&self, d: &Def, field: &str, at: u64) -> Option<u64> {
        let (f, at) = self.field(d, field, at, 0)?;
        self.uint(at, self.env.types.size_of(&f.ty))
    }

    /// Structs that mean one thing: a string, a date, an address.
    fn known(&self, d: &Def, at: u64, brief: bool) -> Option<Value> {
        // Nothing below runs past this, so nothing below overflows.
        at.checked_add(d.size as u64 + 64)?;
        let types = self.env.types;
        let name = plain(&d.name);
        let get = |f: &str| self.number_in(d, f, at);
        if let Some(rest) = d.name.strip_prefix("std::") {
            return self.std(d, rest, at, brief);
        }
        Some(match name {
            "UNICODE_STRING" | "STRING" | "STRING32" | "STRING64" | "UNICODE_STRING32" | "UNICODE_STRING64" => {
                let (length, room, buffer) = (get("Length")?, get("MaximumLength")?, get("Buffer")?);
                let (f, _) = self.field(d, "Buffer", at, 0)?;
                let wide = name.starts_with("UNICODE") || matches!(types.strip(&f.ty), Type::Pointer(t) if matches!(types.strip(t), Type::Prim(Prim::Char(2))));
                if length == 0 {
                    return Some("empty".into());
                }
                let target = self.env.image.and_then(|i| i.va_to_offset(buffer));
                let chars = length as usize / if wide { 2 } else { 1 };
                match target.filter(|_| length <= room) {
                    Some(t) => {
                        let (s, more) = self.text(t, chars, wide)?;
                        Value { text: quote(&s, wide, more), target }
                    }
                    None if length > room => format!("not valid: length {length} of {room}").into(),
                    None => format!("{length} bytes at 0x{buffer:X}").into(),
                }
            }
            "GUID" | "IID" | "CLSID" if d.size == 16 => self.guid(at, brief)?.into(),
            "FILETIME" if d.size == 8 => self.prim(Prim::FileTime, Sense::Plain, self.uint(at, 8)?, 64, brief),
            "LARGE_INTEGER" => Self::number(self.uint(at, 8)?, 64, true, brief).into(),
            "ULARGE_INTEGER" => Self::number(self.uint(at, 8)?, 64, false, brief).into(),
            "LUID" => {
                let (low, high) = (get("LowPart")?, get("HighPart")?);
                if high == 0 { format!("0x{low:X}") } else { format!("0x{high:X}:{low:X}") }.into()
            }
            "SYSTEMTIME" | "TIME_FIELDS" => {
                let v: Vec<u64> = (0..8).map(|i| self.uint(at.saturating_add(i * 2), 2)).collect::<Option<_>>()?;
                // SYSTEMTIME has the weekday third.
                let v = if name == "SYSTEMTIME" { [v[0], v[1], v[3], v[4], v[5], v[6], v[7]] } else { [v[0], v[1], v[2], v[3], v[4], v[5], v[6]] };
                if v == [0; 7] {
                    return Some("0".into());
                }
                if v[0] == 0 {
                    // How time zones say when summer time starts.
                    return Some(format!("every year: month {}, week {}, weekday {}, {:02}:{:02}", v[1], v[2], self.uint(at + 4, 2)?, v[3], v[4]).into());
                }
                let ok = (1..=12).contains(&v[1]) && (1..=31).contains(&v[2]) && v[3] < 24 && v[4] < 60 && v[5] < 61 && v[6] < 1000;
                if !ok {
                    return Some("not a date".into());
                }
                let ms = if v[6] > 0 { format!(".{:03}", v[6]) } else { String::new() };
                format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}{ms}", v[0], v[1], v[2], v[3], v[4], v[5]).into()
            }
            "IN_ADDR" | "in_addr" if d.size == 4 => std::net::Ipv4Addr::from(<[u8; 4]>::try_from(&*self.bytes(at, 4)?).ok()?).to_string().into(),
            "IN6_ADDR" | "in6_addr" if d.size == 16 => ipv6(&self.bytes(at, 16)?).into(),
            "SOCKADDR_IN" | "sockaddr_in" if d.size == 16 => {
                let b = self.bytes(at, 8)?;
                format!("{}.{}.{}.{}:{}", b[4], b[5], b[6], b[7], u16::from_be_bytes([b[2], b[3]])).into()
            }
            "SOCKADDR_IN6" | "SOCKADDR_IN6_LH" | "sockaddr_in6" if d.size == 28 => {
                let b = self.bytes(at, 24)?;
                format!("[{}]:{}", ipv6(&b[8..24]), u16::from_be_bytes([b[2], b[3]])).into()
            }
            "SID" => {
                let head = self.bytes(at, 8)?;
                let count = head[1] as u64;
                if head[0] != 1 || count > 15 {
                    return Some("not valid".into());
                }
                let authority = head[2..].iter().fold(0u64, |v, &b| v << 8 | b as u64);
                let parts: Option<Vec<String>> = (0..count).map(|i| self.uint(at + 8 + i * 4, 4).map(|v| format!("-{v}"))).collect();
                format!("S-1-{authority}{}", parts?.concat()).into()
            }
            "IMAGE_THUNK_DATA32" | "IMAGE_THUNK_DATA64" => {
                let raw = self.uint(at, d.size as u64)?;
                match self.trace(&Field { name: "".into(), ty: Type::Named(d.name.clone()), offset: 0, bits: None }, raw, at) {
                    _ if raw == 0 => "end of list".into(),
                    None => format!("ordinal {}", raw & 0xFFFF).into(),
                    Some(t) if t.anchor == Anchor::Module => Value { text: self.landing(&t.ty, t.to, t.target, false), target: t.target },
                    Some(_) => self.pointer(raw, None, brief),
                }
            }
            "TypeDescriptor" => {
                let (_, at) = self.field(d, "name", at, 0)?;
                let (s, _) = self.text(at, MAX_TEXT, false)?;
                class_name(&s).unwrap_or_else(|| quote(&s, false, false)).into()
            }
            "MINIDUMP_STRING" => {
                let (s, more) = self.text(at + 4, self.uint(at, 4)? as usize / 2, true)?;
                quote(&s, true, more).into()
            }
            "MINIDUMP_LOCATION_DESCRIPTOR" => {
                let (size, rva) = (get("DataSize")?, get("Rva")?);
                if size == 0 {
                    return Some("none".into());
                }
                Value { text: format!("{} bytes at 0x{rva:X}", thousands(size)), target: Some(rva).filter(|&r| r > 0 && r < self.env.snap.len()) }
            }
            "IMAGE_DATA_DIRECTORY" => {
                let (rva, size) = (get("VirtualAddress")?, get("Size")?);
                if rva == 0 && size == 0 {
                    return Some("none".into());
                }
                let (f, at) = self.field(d, "VirtualAddress", at, 0)?;
                Value { text: format!("0x{rva:X}, {} bytes", thousands(size)), target: self.lead(f, rva, at).and_then(|l| l.target) }
            }
            _ => return None,
        })
    }

    fn std(&self, d: &Def, rest: &str, at: u64, brief: bool) -> Option<Value> {
        let p = self.env.types.ptr() as u64;
        let target = |va| self.env.image.and_then(|i| i.va_to_offset(va));
        let is = |plain: &str, full: &str| rest == plain || rest.starts_with(full);
        let wide = is("wstring", "basic_string<wchar_t,");
        if (wide || is("string", "basic_string<char,")) && d.size as u64 == 16 + 2 * p {
            let (size, room) = (self.uint(at + 16, p)?, self.uint(at + 16 + p, p)?);
            let inline = if wide { 8 } else { 16 };
            if size > room || room < inline - 1 {
                return Some("not a valid string".into());
            }
            let n = size.min(MAX_TEXT as u64 + 1) as usize;
            let start = if room < inline { Some(at) } else { target(self.uint(at, p)?) };
            return Some(match start {
                Some(_) if n == 0 => quote("", wide, false).into(),
                Some(t) => {
                    let (s, more) = self.text(t, n, wide)?;
                    Value { text: quote(&s, wide, more), target: (room >= inline).then_some(t) }
                }
                None => format!("{size} characters at 0x{:X}", self.uint(at, p)?).into(),
            });
        }
        if is("vector", "vector<") && d.size as u64 == 3 * p {
            let (first, last, end) = (self.uint(at, p)?, self.uint(at + p, p)?, self.uint(at + 2 * p, p)?);
            return Some(match last.checked_sub(first) {
                Some(0) => "empty".into(),
                Some(n) if last <= end => Value { text: format!("{} bytes at 0x{first:X}", thousands(n)), target: target(first) },
                _ => "not a valid vector".into(),
            });
        }
        if is("string_view", "basic_string_view<char,") || is("wstring_view", "basic_string_view<wchar_t,") {
            let wide = is("wstring_view", "basic_string_view<wchar_t,");
            let (va, n) = (self.uint(at, p)?, self.uint(at + p, p)?);
            let v = self.pointer(va, None, brief);
            return Some(match v.target {
                Some(t) if n > 0 => self.text(t, n.min(MAX_TEXT as u64 + 1) as usize, wide).map(|(s, more)| Value { text: quote(&s, wide, more), target: Some(t) })?,
                _ => v,
            });
        }
        None
    }

    /// The few fields that tell one of these from another.
    fn summary(&self, d: &Def, at: u64, depth: usize) -> String {
        if depth > 2 {
            return String::new();
        }
        let name = plain(&d.name);
        let mut parts: Vec<String> = vec![];
        let mut length = 0;
        if (1..=65536).contains(&d.size) && self.bytes(at, d.size as u64).is_some_and(|b| b.iter().all(|&b| b == 0)) {
            return "all zero".into();
        }
        if let Some((_, fields)) = SUMMARY.iter().find(|s| s.0 == name) {
            for f in *fields {
                let Some((f, at)) = self.field(d, f, at, 0) else { continue };
                let v = self.member(f, at, true, depth + 1).text;
                // What a text says needs no label.
                let bare = v.starts_with(['"', 'L']) && v.ends_with('"') || matches!(self.env.types.strip(&f.ty), Type::Named(_)) && depth == 0 && parts.len() == 1 && &*f.name == "FileHeader";
                parts.push(if bare || v.is_empty() { v } else { format!("{} {v}", f.name) });
            }
            parts.retain(|p| !p.is_empty());
            return parts.join(", ");
        }
        let mut steps = 0;
        self.each(d, at, 0, &mut |f, at| {
            steps += 1;
            let dull = ["Reserved", "reserved", "Spare", "Padding", "Unused", "pad", "cb", "__"].iter().any(|p| f.name.starts_with(p)) || steps == 1 && matches!(&*f.name, "Size" | "Length" | "cbSize" | "dwSize" | "nLength" | "dwLength");
            if parts.len() >= 4 || length > 90 || steps > 64 {
                return false;
            }
            let shape = self.env.types.strip(&f.ty);
            let scalar = match shape {
                Type::Prim(_) | Type::Pointer(_) | Type::Offset(..) => true,
                Type::Array(t, _) => matches!(self.env.types.strip(t), Type::Prim(Prim::Char(_))),
                Type::Named(n) => match self.env.types.get(n) {
                    Some(d) if matches!(d.kind, Kind::Enum { .. }) => true,
                    Some(d) => self.known(d, at, true).is_some(),
                    None => false,
                },
                Type::Function | Type::Counted(..) | Type::List(..) => false,
            };
            if dull || !scalar {
                return true;
            }
            let v = self.member(f, at, true, depth + 1).text;
            if matches!(&*v, "" | "0" | "null" | "false" | "\"\"" | "L\"\"" | "empty" | "{0}" | UNREADABLE) {
                return true;
            }
            let v: String = if v.chars().count() > 60 { v.chars().take(59).chain(['…']).collect() } else { v };
            let part = format!("{} {v}", f.name);
            length += part.len();
            parts.push(part);
            true
        });
        parts.join(", ")
    }

    /// Fields in order, with anonymous members dissolved. Only the first alternative of those.
    fn each(&self, d: &Def, at: u64, depth: usize, with: &mut dyn FnMut(&Field, u64) -> bool) -> bool {
        let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return true };
        let union = matches!(d.kind, Kind::Union(_));
        for f in fields.iter().take(if union { 1 } else { usize::MAX }) {
            let at = at.saturating_add(f.offset as u64);
            let go = match self.env.types.strip(&f.ty) {
                Type::Named(n) if f.name.is_empty() && depth < 8 => self.env.types.get(n).is_none_or(|d| self.each(d, at, depth + 1, with)),
                _ => with(f, at),
            };
            if !go {
                return false;
            }
        }
        true
    }

    /// The type of an array at the end that is as long as a field before it says:
    /// `DWORD Count; ENTRY Entries[1];`. None if there is no such field or it makes no sense.
    fn counted(&self, d: &Def, fields: &[Field], base: u64) -> Option<Type> {
        let types = self.env.types;
        let (last, before) = fields.split_last()?;
        let Type::Array(item, 0 | 1) = types.strip(&last.ty) else { return None };
        let size = types.size_of(item);
        let text = matches!(types.strip(item), Type::Prim(Prim::Char(_)));
        let struct_name = plain(&d.name);
        let by = before.iter().rev().filter(|f| f.bits.is_none() && matches!(types.strip(&f.ty), Type::Prim(Prim::Int(..)))).find(|f| {
            let n = f.name.to_ascii_lowercase();
            match struct_name {
                "SYSTEM_PROCESS_INFORMATION" => &*f.name == "NumberOfThreads",
                _ if text => n == "namelen" || n == "dwstreamnamesize" || n.ends_with("length") && !n.contains("data") && !n.contains("value"),
                _ if size == 1 => n == "datalength",
                _ => n.contains("count") || n.starts_with("num") || matches!(&*n, "ncatchabletypes" | "cdims" | "dwnumentries" | "palnumentries"),
            }
        })?;
        let mut n = self.uint(base.checked_add(by.offset as u64)?, types.size_of(&by.ty))?;
        // Lengths of text are in bytes, but for these.
        if text && !matches!(struct_name, "SYMBOL_INFO" | "SYMBOL_INFOW" | "IMAGE_RESOURCE_DIR_STRING_U" | "IMAGE_RESOURCE_DIRECTORY_STRING") {
            n /= size;
        }
        let end = n.checked_mul(size)?.checked_add(base)?.checked_add(last.offset as u64)?;
        // One character would read as "up to the NUL".
        (end <= self.env.snap.len() && !(text && n < 2)).then(|| Type::Array(item.clone(), n as u32))
    }

    /// The value of a field, which may be a few bits.
    fn member(&self, f: &Field, at: u64, brief: bool, depth: usize) -> Value {
        let types = self.env.types;
        let (shape, sense) = self.strip(&f.ty);
        let raw = self.uint(at, types.size_of(shape));
        let Some((bit, width)) = f.bits else {
            return match raw {
                Some(raw) if leads(shape) => self.led(f, raw, at, brief),
                _ => self.value(&f.ty, at, brief, depth),
            };
        };
        let Some(raw) = raw else { return UNREADABLE.into() };
        let raw = cut(raw, bit, width);
        match shape {
            _ if leads(shape) => self.led(f, raw, at, brief),
            Type::Named(n) => types.get(n).map_or_else(Value::default, |d| Self::enumeration(d, raw, brief).into()),
            Type::Prim(p @ (Prim::Int(..) | Prim::Hex(_) | Prim::Bool(_))) => self.prim(*p, sense, raw, width as u32, brief),
            _ => Self::number(raw, width as u32, false, brief).into(),
        }
    }

    /// The type's name; one made up for an unnamed struct only says what it is.
    fn label(&self, ty: &Type, field: &str) -> String {
        let mut core = ty;
        while let Type::Array(t, _) | Type::Pointer(t) | Type::Offset(_, _, t) | Type::Counted(t, _) = core {
            core = t;
        }
        let full = name(ty);
        match core {
            Type::Named(n) if n.rsplit_once("::").is_some_and(|(_, last)| last == field || last.starts_with("<unnamed") || last.starts_with("<anonymous")) => {
                let word = match self.env.types.get(n).map(|d| &d.kind) {
                    Some(Kind::Union(_)) => "union",
                    Some(Kind::Enum { .. }) => "enum",
                    _ => "struct",
                };
                full.replacen(&**n, word, 1)
            }
            _ => full,
        }
    }

    fn node(&self, field: &str, ty: &Type, at: u64, depth: usize) -> Node {
        self.left.set(self.left.get().saturating_sub(1));
        let types = self.env.types;
        let v = self.member(&Field { name: field.into(), ty: ty.clone(), offset: 0, bits: None }, at, false, 0);
        let clamp = |v: u64| v.min(self.env.snap.len());
        let mut node = Node { name: field.into(), ty: self.label(ty, field), value: v.text, target: v.target, range: clamp(at)..clamp(at.saturating_add(types.size_of(ty))), children: vec![] };
        if depth >= MAX_DEPTH {
            return node;
        }
        match types.strip(ty) {
            // Two halves of a number that is already shown.
            Type::Named(n) if matches!(plain(n), "LARGE_INTEGER" | "ULARGE_INTEGER") => {}
            Type::Named(n) => {
                if let Some(d) = types.get(n) {
                    self.within(d, at, || self.members(d, at, depth, &mut node.children));
                }
            }
            Type::Array(t, n) => self.items(t, *n, at, depth, &mut node),
            Type::List(owner, field) => self.ends(owner, field, at, &mut node.children),
            _ => {}
        }
        node
    }

    fn items(&self, t: &Type, n: u32, at: u64, depth: usize, node: &mut Node) {
        let types = self.env.types;
        let clamp = |v: u64| v.min(self.env.snap.len());
        let shape = types.strip(t);
        let size = types.size_of(t);
        match shape {
            Type::Prim(Prim::Char(c)) => {
                // Flexible text is as long as it turns out to be.
                if n <= 1
                    && *c < 4
                    && let Some((s, false)) = self.text(at, MAX_TEXT, *c == 2)
                {
                    let len = if *c == 2 { (s.encode_utf16().count() as u64 + 1) * 2 } else { s.len() as u64 + 1 };
                    node.range.end = clamp(at + len);
                }
                return;
            }
            // Shown as a hex dump.
            Type::Prim(Prim::Int(1, _) | Prim::Hex(1)) => return,
            _ => {}
        }
        let directories = matches!(shape, Type::Named(n) if plain(n) == "IMAGE_DATA_DIRECTORY");
        let mut shown = 0;
        let around = self.array.replace(Some(at));
        while shown < n.min(MAX_ITEMS) && self.left.get() > 0 {
            let start = at.saturating_add(shown as u64 * size);
            // One unreadable element says enough.
            if shown > 0 && start >= self.env.snap.len() {
                break;
            }
            let label = match DIRECTORIES.get(shown as usize) {
                Some((d, _)) if directories => format!("[{shown}] {d}"),
                _ => format!("[{shown}]"),
            };
            node.children.push(self.node(&label, t, start, depth + 1));
            shown += 1;
        }
        self.array.set(around);
        if shown < n {
            let rest = at.saturating_add(shown as u64 * size);
            node.children.push(Node { name: format!("… {} more", thousands((n - shown) as u64)), range: clamp(rest)..clamp(at.saturating_add(n as u64 * size)), ..Default::default() });
        }
    }

    fn members(&self, d: &Def, at: u64, depth: usize, out: &mut Vec<Node>) {
        let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return };
        let types = self.env.types;
        let base = at;
        for (i, f) in fields.iter().enumerate() {
            if self.left.get() == 0 {
                out.push(Node { name: format!("… {} more", thousands((fields.len() - i) as u64)), ..Default::default() });
                return;
            }
            let at = at.saturating_add(f.offset as u64);
            if f.name.is_empty()
                && depth < MAX_DEPTH
                && let Type::Named(n) = types.strip(&f.ty)
                && let Some(d) = types.get(n).filter(|d| !matches!(d.kind, Kind::Enum { .. }))
            {
                self.members(d, at, depth + 1, out);
                continue;
            }
            if let Some((bit, width)) = f.bits {
                self.left.set(self.left.get().saturating_sub(1));
                let v = self.member(f, at, false, 0);
                let clamp = |v: u64| v.min(self.env.snap.len());
                let span = if self.env.big_endian { 0..types.size_of(&f.ty) } else { bit as u64 / 8..(bit as u64 + width as u64).div_ceil(8) };
                out.push(Node { name: f.name.to_string(), ty: format!("{} : {width}", self.label(&f.ty, &f.name)), value: v.text, target: v.target, range: clamp(at.saturating_add(span.start))..clamp(at.saturating_add(span.end)), children: vec![] });
                continue;
            }
            let counted = match types.strip(&f.ty) {
                Type::Counted(of, rule) => {
                    let n = count(rule, &|name| self.number_in(d, name, base)).filter(|n| n.checked_mul(types.size_of(of)).is_some_and(|len| len <= self.env.snap.len().saturating_sub(at)));
                    Some(Type::Array(of.clone(), n.unwrap_or(0) as u32))
                }
                _ if i + 1 == fields.len() => self.counted(d, fields, base),
                _ => None,
            };
            out.push(self.node(&f.name, counted.as_ref().unwrap_or(&f.ty), at, depth + 1));
        }
    }

    /// The two ends of a list entry, each leading to the struct it is in.
    fn ends(&self, owner: &Arc<str>, field: &str, at: u64, out: &mut Vec<Node>) {
        let p = self.env.types.ptr() as u64;
        for (i, name) in ["Flink", "Blink"].into_iter().enumerate() {
            let at = at.saturating_add(i as u64 * p);
            if at.saturating_add(p) > self.env.snap.len() {
                return;
            }
            let v = self.half(owner, field, at);
            out.push(Node { name: name.into(), ty: format!("{owner} *"), value: v.text, target: v.target, range: at..at + p, children: vec![] });
        }
    }
}
