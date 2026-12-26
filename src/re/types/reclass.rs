//! Reads the files of ReClass.NET and of the older tools it comes from.
//!
//! In them a class is a row of nodes, each as long as its type, and nothing is ever aligned. So the bytes are
//! laid out here the same way, and `emit` finds what a compiler has to be told for that.
use super::*;
use crate::{core::inspect::unseen, re::know::Object};
use std::borrow::Cow;

/// The largest file, and what may come out of one that is packed.
const FILE: usize = 16 << 20;
const UNPACKED: usize = 64 << 20;
const NODES: usize = 200_000;
/// What stands in the elements. ReClass writes up to nine things of a node.
const ATTRS: usize = 2_000_000;
const DEPTH: usize = 64;
/// More bytes than any class has.
const LARGEST: u64 = 1 << 28;

pub struct Imported {
    /// C declarations.
    pub source: String,
    pub objects: Vec<Object>,
    /// Whether they are for 64-bit programs, if the file says.
    pub wide: Option<bool>,
    pub left_out: Vec<String>,
}

/// `taken` tells which names are used already.
pub fn read(bytes: &[u8], ptr: u8, taken: &dyn Fn(&str) -> bool) -> Result<Imported, String> {
    let known = Types { libs: vec![Arc::new(TypeLib::new("", ptr))] };
    Ok(open(bytes)?.written(&known, &|_| Way::Rename, taken).0)
}

/// What to do with a class whose name something else has already.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    /// It comes with its own name, whoever has it.
    Take,
    /// It gets another one, if its own is not free.
    Rename,
    /// What is there already is meant wherever it is spoken of.
    LeaveOut,
}

/// The classes of a file, not yet written in C.
pub struct File {
    pub wide: Option<bool>,
    pub entries: Vec<Entry>,
    left_out: Vec<String>,
}

/// A class or an enum.
pub struct Entry {
    /// As C can have it. No two are the same.
    pub name: String,
    /// As the file has it.
    title: String,
    /// What the file calls it when it speaks of it.
    id: String,
    note: String,
    /// Where one of it is, as ReClass writes it.
    address: String,
    pub what: Body,
}

pub enum Body {
    Class(Vec<Node>),
    Enum { size: u8, flags: bool, signed: bool, values: Vec<(String, u64)> },
}

pub struct Node {
    name: String,
    note: String,
    is: Is,
}

enum Is {
    Plain(Type),
    /// A number as wide as a pointer.
    Wide(bool),
    /// Bytes with nothing known of them.
    Hex(u8),
    Bytes(u32),
    Pointer(Option<Box<Node>>),
    /// By what the file calls it.
    Class(String),
    Enum(String),
    Array(u32, Box<Node>),
    Call,
    Table(Vec<String>),
    Union(Vec<Node>),
    /// The code itself, whose length only ReClass knows.
    Code,
    /// What it is called there, and its size if that is known.
    Unknown(String, Option<u32>),
}

/// Read a file of any of these tools.
pub fn open(bytes: &[u8]) -> Result<File, String> {
    if bytes.len() > FILE {
        return Err(format!("The file is larger than {} MB", FILE >> 20));
    }
    let data = if bytes.starts_with(b"PK") { Cow::Owned(unpacked(bytes)?) } else { Cow::Borrowed(bytes) };
    let said = text(&data);
    let (comments, root) = xml(&said)?;
    let mut file = File { wide: None, entries: vec![], left_out: vec![] };
    if root.name == "reclass" {
        file.new_form(&root)?;
    } else if root.name == "ReClass" {
        file.old_form(&root, &comments)?;
    } else {
        return Err("This is no file of ReClass".into());
    }
    // Two of one name are two, and both can be told apart in what is written.
    let mut used: HashSet<String> = parse::builtins(8).map(|b| b.0.into()).collect();
    let mut next = HashMap::new();
    for e in &mut file.entries {
        let base = Some(emit::yours(&e.title)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Class_1".into());
        e.name = numbered(base, &mut next, &|n| used.contains(n));
        used.insert(e.name.clone());
    }
    Ok(file)
}

/// This name, or with the next number behind it if somebody has it.
fn numbered(base: String, next: &mut HashMap<String, u32>, taken: &dyn Fn(&str) -> bool) -> String {
    let mut name = base.clone();
    while taken(&name) {
        let n = next.entry(base.clone()).or_insert(1);
        *n += 1;
        name = format!("{base}_{n}");
    }
    name
}

// ---- packed files

/// The text in a ZIP. Its directory at the end is believed for where things are, never for how large they become.
fn unpacked(b: &[u8]) -> Result<Vec<u8>, String> {
    let damaged = || "The file is damaged".to_string();
    let two = |at: usize| b.get(at..at.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let four = |at: usize| b.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let end = (b.len().saturating_sub(22 + 0xFFFF)..=b.len().checked_sub(22).ok_or_else(damaged)?).rev().find(|&at| b[at..].starts_with(b"PK\x05\x06")).ok_or_else(damaged)?;
    let mut at = four(end + 16).ok_or_else(damaged)?;
    let mut found = None;
    for _ in 0..two(end + 10).unwrap_or(0) {
        if b.get(at..).is_none_or(|r| !r.starts_with(b"PK\x01\x02")) {
            return Err(damaged());
        }
        let lengths = [28, 30, 32].map(|n| two(at + n));
        let [Some(name), Some(extra), Some(comment)] = lengths else { return Err(damaged()) };
        let called = b.get(at + 46..at + 46 + name).ok_or_else(damaged)?;
        if called.eq_ignore_ascii_case(b"Data.xml") {
            found = Some(at);
            break;
        }
        at += 46 + name + extra + comment;
    }
    let at = found.ok_or("This is no file of ReClass")?;
    let [Some(flags), Some(method)] = [8, 10].map(|n| two(at + n)) else { return Err(damaged()) };
    let [Some(sum), Some(size), Some(local)] = [16, 20, 42].map(|n| four(at + n)) else { return Err(damaged()) };
    if flags & 1 != 0 {
        return Err("The file has a password".into());
    }
    if b.get(local..).is_none_or(|r| !r.starts_with(b"PK\x03\x04")) {
        return Err(damaged());
    }
    let [Some(name), Some(extra)] = [26, 28].map(|n| two(local + n)) else { return Err(damaged()) };
    let from = local + 30 + name + extra;
    let data = from.checked_add(size).and_then(|till| b.get(from..till)).ok_or_else(damaged)?;
    let out = match method {
        0 => data.to_vec(),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, UNPACKED).map_err(|e| match e.status {
            miniz_oxide::inflate::TINFLStatus::HasMoreOutput => format!("There are more than {} MB in the file", UNPACKED >> 20),
            _ => damaged(),
        })?,
        _ => return Err("The file is packed in a way that is not known here".into()),
    };
    if crc32fast::hash(&out) as usize != sum { Err(damaged()) } else { Ok(out) }
}

fn text(b: &[u8]) -> Cow<'_, str> {
    let wide = |b: &[u8], one: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| one([c[0], c[1]])).collect::<Vec<_>>());
    match b {
        [0xFF, 0xFE, b @ ..] => wide(b, u16::from_le_bytes).into(),
        [0xFE, 0xFF, b @ ..] => wide(b, u16::from_be_bytes).into(),
        [0xEF, 0xBB, 0xBF, b @ ..] => String::from_utf8_lossy(b),
        b => String::from_utf8_lossy(b),
    }
}

// ---- XML

/// It points into the text, or a small file would take twenty times its size.
#[derive(Default)]
struct Element<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, Cow<'a, str>)>,
    inner: Vec<Element<'a>>,
}

impl<'a> Element<'a> {
    /// An attribute, empty if it is not there.
    fn get(&self, name: &str) -> &str {
        self.attrs.iter().find(|a| a.0.eq_ignore_ascii_case(name)).map_or("", |a| &a.1)
    }
    fn number(&self, name: &str) -> Option<u32> {
        self.get(name).trim().parse().ok()
    }
    fn all<'b>(&'b self, name: &'b str) -> impl Iterator<Item = &'b Element<'a>> {
        self.inner.iter().filter(move |e| e.name.eq_ignore_ascii_case(name))
    }
}

/// The elements of a text, and the comments in front of the first. What stands between elements says nothing here.
fn xml(s: &str) -> Result<(Vec<&str>, Element<'_>), String> {
    let damaged = || "The file is damaged".to_string();
    let many = |n: usize| format!("There are more than {n} things in the file");
    let (mut comments, mut stack, mut count, mut attrs) = (vec![], Vec::<Element>::new(), 0, 0);
    let mut rest = s;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        // Past the end of something, with what is in it.
        let over = |open: usize, end: &str| rest.get(open..).and_then(|r| r.split_once(end)).ok_or_else(damaged);
        if rest.starts_with("!--") {
            let (text, after) = over(3, "-->")?;
            if stack.is_empty() && comments.len() < 16 {
                comments.push(text.trim());
            }
            rest = after;
        } else if rest.starts_with("![CDATA[") {
            rest = over(8, "]]>")?.1;
        } else if rest.starts_with('?') {
            rest = over(1, "?>")?.1;
        } else if rest.starts_with('!') {
            // They can make a small file endless, or lead out of it.
            return Err("The file declares things of its own, which is not read here".into());
        } else if rest.starts_with('/') {
            let (name, after) = over(1, ">")?;
            rest = after;
            let done = stack.pop().filter(|e| e.name == name.trim()).ok_or_else(damaged)?;
            match stack.last_mut() {
                Some(e) => e.inner.push(done),
                None => return Ok((comments, done)),
            }
        } else {
            count += 1;
            if count > NODES {
                return Err(many(NODES));
            }
            if stack.len() >= DEPTH {
                return Err("The file is nested too deeply".into());
            }
            let (e, closed, after) = tag(rest, ATTRS - attrs)?.ok_or_else(|| many(ATTRS))?;
            attrs += e.attrs.len();
            rest = after;
            match stack.last_mut() {
                _ if !closed => stack.push(e),
                Some(outer) => outer.inner.push(e),
                None => return Ok((comments, e)),
            }
        }
    }
    Err(if stack.is_empty() { "This is no file of ReClass".into() } else { damaged() })
}

/// What stands between `<` and `>`, whether it is closed by itself, and the rest. `None` with more than `most` in it.
fn tag(s: &str, most: usize) -> Result<Option<(Element<'_>, bool, &str)>, String> {
    let damaged = || "The file is damaged".to_string();
    let word = |s: &str| s.find(|c: char| c.is_whitespace() || matches!(c, '/' | '>' | '=' | '<' | '"' | '\'')).unwrap_or(s.len());
    let (name, mut rest) = s.split_at(word(s));
    if name.is_empty() {
        return Err(damaged());
    }
    let mut e = Element { name, ..Default::default() };
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix('>') {
            return Ok(Some((e, false, after)));
        }
        if let Some(after) = rest.strip_prefix("/>") {
            return Ok(Some((e, true, after)));
        }
        let (name, after) = rest.split_at(word(rest));
        let value = after.trim_start().strip_prefix('=').map(str::trim_start).filter(|_| !name.is_empty()).ok_or_else(damaged)?;
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\'')).ok_or_else(damaged)?;
        let (value, after) = value[1..].split_once(quote).ok_or_else(damaged)?;
        if e.attrs.len() == most {
            return Ok(None);
        }
        e.attrs.push((name, decoded(value)?));
        rest = after;
    }
}

fn decoded(s: &str) -> Result<Cow<'_, str>, String> {
    if !s.contains('&') {
        return Ok(s.into());
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let (name, after) = after.split_once(';').ok_or("The file is damaged")?;
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let n = name.strip_prefix('#').ok_or("The file declares things of its own, which is not read here")?;
                let n = if let Some(hex) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(hex, 16) } else { n.parse() };
                n.ok().and_then(char::from_u32).ok_or("The file is damaged")?
            }
        });
        rest = after;
    }
    out.push_str(rest);
    Ok(out.into())
}

// ---- both forms

/// ReClass numbers its nodes: `N00000018`. That says nothing.
fn own_name(name: &str) -> String {
    let counted = name.strip_prefix('N').is_some_and(|n| n.len() >= 4 && n.bytes().all(|b| b.is_ascii_hexdigit()));
    if counted { String::new() } else { name.trim().into() }
}

fn floats(dims: &[u32]) -> Is {
    Is::Plain(dims.iter().rev().fold(Type::Prim(Prim::Float(4)), |t, n| Type::Array(Box::new(t), *n)))
}

fn letters(unit: u8, count: u32) -> Is {
    if count == 0 { Is::Bytes(0) } else { Is::Plain(Type::Array(Box::new(Type::Prim(Prim::Char(unit))), count)) }
}

fn leads_to(is: Is) -> Is {
    Is::Pointer(Some(Box::new(Node { name: String::new(), note: String::new(), is })))
}

impl File {
    fn add(&mut self, title: &str, id: &str, note: &str, address: &str, what: Body) {
        self.entries.push(Entry { name: String::new(), title: title.into(), id: id.into(), note: note.into(), address: address.trim().into(), what });
    }

    /// That of ReClass.NET.
    fn new_form(&mut self, root: &Element) -> Result<(), String> {
        // The upper half goes up when older programs cannot read it any more.
        let version = root.number("version").unwrap_or(0x10001);
        if version >> 16 > 1 {
            return Err("This version of ReClass is not known".into());
        }
        self.wide = match root.get("type") {
            "x86" => Some(false),
            "x64" => Some(true),
            _ => None,
        };
        for e in root.all("enums").flat_map(|e| e.all("enum")) {
            let mut signed = false;
            let size = e.number("size").filter(|n| matches!(n, 1 | 2 | 4 | 8)).unwrap_or(4) as u8;
            let values = e.all("item").filter_map(|i| {
                let v = i.get("value").trim();
                let v = v.parse::<i64>().map(|n| n as u64).or_else(|_| v.parse::<u64>());
                if v.is_err() {
                    self.left_out.push(format!("{}.{}: Its value is no number", e.get("name"), i.get("name")));
                }
                let v = v.ok()?;
                signed |= (v as i64) < 0 && i.get("value").trim().starts_with('-');
                Some((i.get("name").to_string(), if size == 8 { v } else { v & ((1 << (size * 8)) - 1) }))
            });
            let values = values.collect();
            self.add(e.get("name"), e.get("name"), "", "", Body::Enum { size, flags: e.get("flags").eq_ignore_ascii_case("true"), signed, values });
        }
        for c in root.all("classes").flat_map(|e| e.all("class")) {
            let nodes = c.all("node").map(Self::node).collect();
            self.add(c.get("name"), c.get("uuid"), c.get("comment"), c.get("address"), Body::Class(nodes));
        }
        Ok(())
    }

    fn node(e: &Element) -> Node {
        let title = e.get("type");
        let first = || e.all("node").next().map(|n| Box::new(Self::node(n)));
        let count = e.number("count").unwrap_or(0);
        let length = e.number("length").unwrap_or(0);
        let class = || Is::Class(e.get("reference").into());
        let hollow = |is| Box::new(Node { name: String::new(), note: String::new(), is });
        let mut note = e.get("comment").to_string();
        let int = |n, signed| Is::Plain(Type::Prim(Prim::Int(n, signed)));
        let is = match title.strip_suffix("Node").unwrap_or(title) {
            "Hex8" => Is::Hex(1),
            "Hex16" => Is::Hex(2),
            "Hex32" => Is::Hex(4),
            "Hex64" => Is::Hex(8),
            "Int8" => int(1, true),
            "Int16" => int(2, true),
            "Int32" => int(4, true),
            "Int64" => int(8, true),
            "NInt" => Is::Wide(true),
            "UInt8" => int(1, false),
            "UInt16" => int(2, false),
            "UInt32" => int(4, false),
            "UInt64" => int(8, false),
            "NUInt" => Is::Wide(false),
            "Bool" => Is::Plain(Type::Prim(Prim::Bool(1))),
            "Float" => Is::Plain(Type::Prim(Prim::Float(4))),
            "Double" => Is::Plain(Type::Prim(Prim::Float(8))),
            // Any of its bits may be spoken of, but the file does not say which belong together.
            "BitField" => match e.number("bits").unwrap_or(8) {
                n @ (8 | 16 | 32 | 64) => Is::Plain(Type::Prim(Prim::Hex((n / 8) as u8))),
                n => Is::Unknown(title.into(), Some(n.div_ceil(8))),
            },
            "Vector2" => floats(&[2]),
            "Vector3" => floats(&[3]),
            "Vector4" => floats(&[4]),
            "Matrix3x3" => floats(&[3, 3]),
            "Matrix3x4" => floats(&[3, 4]),
            "Matrix4x4" => floats(&[4, 4]),
            "Utf8Text" | "UTF8Text" => letters(1, length),
            "Utf16Text" | "UTF16Text" => letters(2, length),
            "Utf32Text" | "UTF32Text" => letters(4, length),
            "Utf8TextPtr" | "UTF8TextPtr" => leads_to(Is::Plain(Type::Prim(Prim::Char(1)))),
            "Utf16TextPtr" | "UTF16TextPtr" => leads_to(Is::Plain(Type::Prim(Prim::Char(2)))),
            "Utf32TextPtr" | "UTF32TextPtr" => leads_to(Is::Plain(Type::Prim(Prim::Char(4)))),
            "Pointer" => Is::Pointer(first()),
            "Array" => first().map_or(Is::Unknown(title.into(), None), |n| Is::Array(count, n)),
            "ClassInstance" => class(),
            "ClassInstanceArray" => Is::Array(count, hollow(class())),
            "ClassPtr" => leads_to(class()),
            "ClassPtrArray" => Is::Array(count, hollow(leads_to(class()))),
            "Enum" => Is::Enum(e.get("reference").into()),
            "FunctionPtr" => {
                note = [note.as_str(), e.get("signature")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("; ");
                Is::Call
            }
            "Function" => Is::Code,
            "VirtualMethodTable" | "VMethodTable" | "VTable" | "VTablePtr" => Is::Table(e.all("method").map(|m| m.get("name").to_string()).collect()),
            "Union" => Is::Union(e.all("node").map(Self::node).collect()),
            _ => Is::Unknown(title.into(), None),
        };
        Node { name: own_name(e.get("name")), note, is }
    }

    /// That of the tools before it, which only have numbers for their types. Between two versions they changed.
    fn old_form(&mut self, root: &Element, comments: &[&str]) -> Result<(), String> {
        let classes: Vec<&Element> = root.all("Class").collect();
        // A pointer says how wide the program is.
        let fits = |table: &'static [Old]| {
            let mut wide = None;
            let ok = classes.iter().flat_map(|c| c.all("Node")).all(|n| {
                let (Some(ty), Some(size)) = (n.number("Type"), n.number("Size")) else { return false };
                match table.iter().find(|t| t.0 == ty).map(|t| t.1) {
                    Some(0) => true,
                    Some(PTR) if matches!(size, 4 | 8) && wide.is_none_or(|w| w == (size == 8)) => {
                        wide = Some(size == 8);
                        true
                    }
                    Some(PTR) => false,
                    Some(n) => n == size,
                    // One that nobody knows says nothing of the version.
                    None => ty > table.last().map_or(0, |t| t.0),
                }
            });
            ok.then_some((table, wide))
        };
        let said = comments.iter().find_map(|c| c.to_ascii_lowercase().split("reclass ").nth(1).and_then(|y| y.get(..4)?.parse::<u32>().ok()));
        let known = match said {
            Some(2011 | 2013) => fits(&OLD_2013),
            Some(2015 | 2016) => fits(&OLD_2016),
            Some(_) => None,
            None => fits(&OLD_2016).or_else(|| fits(&OLD_2013)),
        };
        let (table, wide) = known.ok_or("This version of ReClass is not known")?;
        self.wide = wide;
        for c in classes {
            let nodes = c.all("Node").map(|n| Self::old_node(n, table)).collect();
            self.add(c.get("Name"), c.get("Name"), c.get("Comment"), c.get("strOffset"), Body::Class(nodes));
        }
        Ok(())
    }

    fn old_node(e: &Element, table: &[Old]) -> Node {
        let size = e.number("Size").unwrap_or(0);
        let ty = e.number("Type").unwrap_or(0);
        let hollow = |is| Box::new(Node { name: String::new(), note: String::new(), is });
        let class = |name: &str| Is::Class(name.into());
        let of = || e.all("Array").next().map_or("", |a| a.get("Name"));
        let prim = |p| Is::Plain(Type::Prim(p));
        let is = match table.iter().find(|t| t.0 == ty).map_or("", |t| t.2) {
            "instance" => class(e.get("Instance")),
            "hex" => Is::Hex(size as u8),
            "pointer" => leads_to(class(e.get("Pointer"))),
            "int" => prim(Prim::Int(size as u8, true)),
            "uint" => prim(Prim::Int(size as u8, false)),
            "float" => prim(Prim::Float(size as u8)),
            "text" => letters(1, size),
            "wide" => letters(2, size / 2),
            "call" => Is::Call,
            "vector" => floats(&[size / 4]),
            "matrix" => floats(&[4, 4]),
            "table" => Is::Table(e.all("Function").map(|f| f.get("Name").to_string()).collect()),
            "array" => Is::Array(e.number("Total").unwrap_or(1), hollow(class(of()))),
            "pointers" => Is::Array(e.number("Count").or_else(|| e.number("Total")).unwrap_or(1), hollow(leads_to(class(of())))),
            "text pointer" => leads_to(prim(Prim::Char(1))),
            "wide pointer" => leads_to(prim(Prim::Char(2))),
            "bits" if matches!(size, 1 | 2 | 4 | 8) => prim(Prim::Hex(size as u8)),
            "bytes" | "bits" => Is::Bytes(size),
            "code" => Is::Code,
            _ => Is::Unknown(format!("Type {ty}"), Some(size).filter(|n| *n > 0)),
        };
        Node { name: own_name(e.get("Name")), note: e.get("Comment").into(), is }
    }
}

/// A type of the older tools: its number, its size (0 for any) and what it is.
type Old = (u32, u32, &'static str);
/// As wide as a pointer.
const PTR: u32 = u32::MAX;

const OLD_2013: [Old; 27] = [
    (1, 0, "instance"), (4, 4, "hex"), (5, 2, "hex"), (6, 1, "hex"), (7, PTR, "pointer"), (8, 4, "int"), (9, 2, "int"), (10, 1, "int"),
    (11, 4, "float"), (12, 4, "uint"), (13, 2, "uint"), (14, 1, "uint"), (15, 0, "text"), (16, 0, "wide"), (17, PTR, "call"), (18, 0, "bytes"),
    (19, 8, "vector"), (20, 12, "vector"), (21, 16, "vector"), (22, 64, "matrix"), (23, PTR, "table"), (24, 0, "array"), (26, PTR, "text pointer"),
    (27, PTR, "wide pointer"), (28, 0, "bits"), (29, 8, "uint"), (30, 0, "code"),
];
const OLD_2016: [Old; 32] = [
    (1, 0, "instance"), (4, 4, "hex"), (5, 8, "hex"), (6, 2, "hex"), (7, 1, "hex"), (8, PTR, "pointer"), (9, 8, "int"), (10, 4, "int"),
    (11, 2, "int"), (12, 1, "int"), (13, 4, "float"), (14, 8, "float"), (15, 4, "uint"), (16, 2, "uint"), (17, 1, "uint"), (18, 0, "text"),
    (19, 0, "wide"), (20, PTR, "call"), (21, 0, "bytes"), (22, 8, "vector"), (23, 12, "vector"), (24, 16, "vector"), (25, 64, "matrix"),
    (26, PTR, "table"), (27, 0, "array"), (29, PTR, "text pointer"), (30, PTR, "wide pointer"), (31, 0, "bits"), (32, 8, "uint"), (33, 0, "code"),
    (34, 0, "pointers"), (35, 0, "bytes"),
];

// ---- as C

#[derive(Clone, Copy)]
enum State {
    New,
    /// Its fields are being counted, so it cannot be one of them.
    Busy,
    /// How long it is, and whether that is all of it. Else something in it has a length that nobody knows.
    Done(u32, bool),
}

struct Layout<'a> {
    file: &'a File,
    known: &'a Types,
    ptr: u8,
    ways: Vec<Way>,
    names: Vec<Arc<str>>,
    classes: HashMap<&'a str, usize>,
    enums: HashMap<&'a str, usize>,
    state: Vec<State>,
    lib: TypeLib,
    notes: HashMap<(Arc<str>, u32), Vec<String>>,
    /// Classes that do not come along, of which nothing has to be said.
    quiet: HashSet<Arc<str>>,
    left_out: Vec<String>,
}

/// What comes of a node.
enum Put {
    Field(Type, u32),
    /// The same, but it is only the beginning: nobody knows how long all of it is, and why.
    Last(Type, u32, String),
    /// It has no bytes.
    Nothing,
    /// Nobody knows how long it is, and why.
    End(String),
}

impl File {
    /// How many classes and how many enums there are.
    pub fn counts(&self) -> (usize, usize) {
        let enums = self.entries.iter().filter(|e| matches!(e.what, Body::Enum { .. })).count();
        (self.entries.len() - enums, enums)
    }

    /// Everything in C, with the name that each entry has there. `known` are the types that are there already, `way`
    /// says for each entry what to do with it, and `taken` tells the names that no new one may have.
    pub fn written(&self, known: &Types, way: &dyn Fn(&Entry) -> Way, taken: &dyn Fn(&str) -> bool) -> (Imported, Vec<String>) {
        let ptr = known.ptr();
        let ways: Vec<Way> = self.entries.iter().map(|e| if way(e) == Way::LeaveOut && known.get(&e.name).is_none() { Way::Rename } else { way(e) }).collect();
        // Those that keep their names come first.
        let mut used: HashSet<String> = self.entries.iter().zip(&ways).filter(|(e, w)| **w != Way::Rename || !taken(&e.name)).map(|(e, _)| e.name.clone()).collect();
        let mut next = HashMap::new();
        let names = self.entries.iter().zip(&ways).map(|(e, w)| {
            if *w != Way::Rename || !taken(&e.name) {
                return e.name.as_str().into();
            }
            let name = numbered(e.name.clone(), &mut next, &|n| used.contains(n) || taken(n));
            used.insert(name.clone());
            name.as_str().into()
        });
        let names: Vec<Arc<str>> = names.collect();
        let (mut classes, mut enums) = (HashMap::new(), HashMap::new());
        for (i, e) in self.entries.iter().enumerate() {
            let all = if matches!(e.what, Body::Class(_)) { &mut classes } else { &mut enums };
            all.entry(e.id.as_str()).or_insert(i);
        }
        let mut lib = TypeLib::new("ReClass", ptr);
        for (name, signed) in [("intptr_t", true), ("uintptr_t", false)] {
            lib.insert(Def { name: name.into(), kind: Kind::Alias(Type::Prim(Prim::Int(ptr, signed))), size: ptr as u32, align: ptr as u32 });
        }
        let quiet = names.iter().zip(&ways).filter(|(_, w)| **w == Way::LeaveOut).map(|(n, _)| n.clone()).collect();
        let mut l = Layout { file: self, known, ptr, state: vec![State::New; names.len()], ways, names, classes, enums, lib, notes: HashMap::new(), quiet, left_out: self.left_out.clone() };
        for i in 0..self.entries.len() {
            l.enumeration(i);
        }
        for i in 0..self.entries.len() {
            l.class(i, 0);
        }
        let Layout { ways, names, lib, notes, mut left_out, .. } = l;
        let types = Types { libs: std::iter::once(Arc::new(lib)).chain(known.libs.iter().cloned()).collect() };
        let own = &types.libs[0];
        let roots: Vec<&str> = names.iter().zip(&ways).filter(|(_, w)| **w != Way::LeaveOut).map(|(n, _)| &**n).collect();
        let note = |class: &str, at: u32| {
            Some(notes.get(&(class.into(), at))?.join("; "))
        };
        let out = emit::declarations(&types, &roots, &note, &|n| own.get(n).is_none(), &|_| false, true);
        left_out.extend(out.left_out);
        let mut source = String::new();
        let by_name: HashMap<&str, &Entry> = names.iter().zip(&self.entries).map(|(n, e)| (&**n, e)).collect();
        for (was, name, text) in &out.all {
            if !source.is_empty() {
                source.push('\n');
            }
            if let Some(e) = by_name.get(&**was) {
                let title = (e.title != *name).then_some(&*e.title);
                for note in title.into_iter().chain([&*e.note]).map(emit::line).filter(|n| !n.is_empty()) {
                    source += &format!("// {note}\n");
                }
            }
            source += text;
        }
        let mut objects = vec![];
        for ((e, name), _) in self.entries.iter().zip(&names).zip(&ways).filter(|(_, w)| **w != Way::LeaveOut) {
            match address(&e.address) {
                Ok(Some(at)) => objects.push(Object { ty: name.to_string(), at, ..Default::default() }),
                Ok(None) => {}
                Err(why) => left_out.push(format!("{name}: {why}")),
            }
        }
        (Imported { source, objects, wide: self.wide, left_out }, names.iter().map(|n| n.to_string()).collect())
    }
}

impl Layout<'_> {
    fn enumeration(&mut self, i: usize) {
        let Body::Enum { size, flags, signed, values } = &self.file.entries[i].what else { return };
        if self.ways[i] == Way::LeaveOut {
            return;
        }
        let kind = Kind::Enum { flags: *flags, values: values.iter().map(|(n, v)| (n.as_str().into(), *v)).collect() };
        if *signed {
            self.lib.signed.insert(self.names[i].clone());
        }
        self.lib.insert(Def { name: self.names[i].clone(), kind, size: *size as u32, align: *size as u32 });
    }

    /// Say what is not as it is in the file, unless the class stays there as a whole.
    fn say(&mut self, class: &str, name: &str, at: u32, what: String) {
        if !self.quiet.contains(class) {
            self.left_out.push(format!("{class}.{}: {what}", if name.is_empty() { format!("+{at:X}") } else { emit::line(name) }));
        }
    }

    /// The size of a class and whether that is all of it, if it can be counted from where this is asked.
    fn class(&mut self, i: usize, depth: usize) -> Option<(u32, bool)> {
        let file = self.file;
        let Body::Class(nodes) = &file.entries[i].what else { return None };
        match self.state[i] {
            State::Done(size, sure) => return Some((size, sure)),
            State::Busy => return None,
            State::New if depth > DEPTH => return None,
            State::New => self.state[i] = State::Busy,
        }
        let name = self.names[i].clone();
        let (fields, size, sure) = self.row(nodes, &name, 0, false, depth);
        self.state[i] = State::Done(size, sure);
        if self.ways[i] != Way::LeaveOut {
            // Something may point to it, so it has to be there even with nothing in it.
            self.lib.insert(Def { name, kind: Kind::Struct(fields), size: size.max(1), align: 0 });
        }
        Some((size, sure))
    }

    /// Nodes behind each other, or in a union all at the same place. With their length, and whether that is all.
    fn row(&mut self, nodes: &[Node], class: &Arc<str>, from: u32, union: bool, depth: usize) -> (Vec<Field>, u32, bool) {
        let (mut fields, mut at, mut size, mut sure) = (vec![], 0u32, 0u32, true);
        let ends = |why: String| if union { why } else { why + ", so its class ends there" };
        for n in nodes {
            // Behind that nobody knows where anything lies. In a union all begin at one place, so the others stay.
            if !sure && !union {
                break;
            }
            let place = from + at;
            let (ty, len) = match self.node(n, class, place, depth) {
                Put::Field(ty, len) => (ty, len),
                Put::Last(ty, len, why) => {
                    self.say(class, &n.name, place, ends(why));
                    sure = false;
                    (ty, len)
                }
                Put::Nothing => {
                    if !n.name.is_empty() || !n.note.trim().is_empty() {
                        self.say(class, &n.name, place, "It has no bytes, so it is left out".into());
                    }
                    continue;
                }
                Put::End(why) => {
                    self.say(class, &n.name, place, ends(why));
                    sure = false;
                    continue;
                }
            };
            if from as u64 + at as u64 + len as u64 > LARGEST {
                self.say(class, &n.name, place, ends("It is too large".into()));
                sure = false;
                continue;
            }
            // Bytes that nobody has said anything about stay unknown.
            let silent = n.name.is_empty() && n.note.trim().is_empty() && matches!(n.is, Is::Hex(_) | Is::Bytes(_));
            if !silent {
                let word = match &n.is {
                    Is::Pointer(_) => "pointer",
                    Is::Call => "call",
                    Is::Table(_) => "vtable",
                    Is::Plain(Type::Array(t, _)) if matches!(**t, Type::Prim(Prim::Char(_))) => "text",
                    _ => "field",
                };
                let name = match &n.is {
                    _ if !n.name.is_empty() => n.name.clone(),
                    Is::Table(_) if place == 0 => "vtable".into(),
                    Is::Union(_) => String::new(),
                    _ => format!("{word}_{place:X}"),
                };
                let mut note = n.note.trim().to_string();
                if let Is::Table(all) = &n.is {
                    let all: Vec<&str> = all.iter().map(|m| if own_name(m).is_empty() { "?" } else { m.as_str() }).collect();
                    if all.iter().any(|m| *m != "?") {
                        let more = if all.len() > 64 { format!(" and {} more", all.len() - 64) } else { String::new() };
                        note = [note, all[..all.len().min(64)].join(", ") + &more].into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join("; ");
                    }
                }
                if !note.is_empty() {
                    // In a union several begin at one place, and all is said of that.
                    self.notes.entry((class.clone(), place)).or_default().push(if union { format!("{name}: {note}") } else { note });
                }
                fields.push(Field { name: name.as_str().into(), ty, offset: at, bits: None });
            }
            size = size.max(at + len);
            if !union {
                at += len;
            }
        }
        (fields, size, sure)
    }

    fn bytes(&mut self, class: &str, name: &str, at: u32, len: u32, why: String) -> Put {
        self.say(class, name, at, why + ", so its bytes are there");
        Put::Field(Type::Array(Box::new(Type::Prim(Prim::Hex(1))), len), len)
    }

    /// What there is already in the place of an entry that is left out.
    fn there(&mut self, i: usize, len: u32, class: &str, name: &str, at: u32) -> Put {
        let ty = Type::Named(self.names[i].clone());
        let size = self.known.get(&self.names[i]).map_or(0, |d| d.size);
        if size == len { Put::Field(ty, len) } else { self.bytes(class, name, at, len, format!("{} has {size} bytes here and {len} in the file", self.names[i])) }
    }

    fn node(&mut self, n: &Node, class: &Arc<str>, at: u32, depth: usize) -> Put {
        let ptr = self.ptr as u32;
        match &n.is {
            Is::Plain(ty) => Put::Field(ty.clone(), self.lib_size(ty)),
            Is::Wide(signed) => Put::Field(Type::Named(if *signed { "intptr_t" } else { "uintptr_t" }.into()), ptr),
            Is::Hex(n) => Put::Field(Type::Prim(Prim::Hex(*n)), *n as u32),
            Is::Bytes(0) => Put::Nothing,
            Is::Bytes(len) => Put::Field(Type::Array(Box::new(Type::Prim(Prim::Hex(1))), *len), *len),
            Is::Call => Put::Field(Type::Pointer(Box::new(Type::Function)), ptr),
            Is::Table(_) => Put::Field(Type::Pointer(Box::new(Type::Pointer(Box::new(Type::Prim(Prim::Void))))), ptr),
            Is::Pointer(to) => {
                let to = to.as_ref().map_or(Type::Prim(Prim::Void), |n| self.target(n, 0));
                Put::Field(Type::Pointer(Box::new(to)), ptr)
            }
            Is::Class(id) => {
                let Some(&i) = self.classes.get(id.as_str()) else { return Put::End("Its class is not in the file".into()) };
                match self.class(i, depth + 1) {
                    None if matches!(self.state[i], State::Busy) => Put::End(format!("{} cannot be in itself", self.names[i])),
                    None => Put::End("It is nested too deeply".into()),
                    Some((len, false)) => {
                        let there = self.ways[i] == Way::LeaveOut;
                        let why = format!("Nobody knows how long {} is{}", self.names[i], if there { " in the file" } else { "" });
                        let len = if there { self.known.get(&self.names[i]).map_or(0, |d| d.size) } else { len };
                        if len == 0 { Put::End(why) } else { Put::Last(Type::Named(self.names[i].clone()), len, why) }
                    }
                    Some((0, _)) => Put::Nothing,
                    Some((len, _)) if self.ways[i] == Way::LeaveOut => self.there(i, len, class, &n.name, at),
                    Some((len, _)) => Put::Field(Type::Named(self.names[i].clone()), len),
                }
            }
            Is::Enum(id) => {
                let Some(&i) = self.enums.get(id.as_str()) else { return self.bytes(class, &n.name, at, 4, "Its enum is not in the file".into()) };
                let Body::Enum { size, .. } = self.file.entries[i].what else { return Put::Nothing };
                if self.ways[i] == Way::LeaveOut { self.there(i, size as u32, class, &n.name, at) } else { Put::Field(Type::Named(self.names[i].clone()), size as u32) }
            }
            Is::Array(0, _) => Put::Nothing,
            Is::Array(count, of) => match self.node(of, class, at, depth + 1) {
                Put::Field(_, len) if len as u64 * *count as u64 > LARGEST => Put::End("It is too large".into()),
                Put::Field(ty, len) => Put::Field(Type::Array(Box::new(ty), *count), len * count),
                Put::Last(ty, len, why) if *count > 1 => Put::Last(ty, len, format!("{why}. Only the first of {count} is there")),
                put => put,
            },
            Is::Union(all) => {
                let (fields, size, sure) = self.row(all, class, at, true, depth + 1);
                let why = "Nobody knows how long this union is";
                if size == 0 {
                    return if sure { Put::Nothing } else { Put::End(why.into()) };
                }
                // The name says that it is spelled out where it is.
                let name: Arc<str> = format!("{class}::union{}", self.lib.defs.len()).as_str().into();
                self.lib.insert(Def { name: name.clone(), kind: Kind::Union(fields), size, align: 0 });
                if sure { Put::Field(Type::Named(name), size) } else { Put::Last(Type::Named(name), size, why.into()) }
            }
            Is::Code => Put::End("It is code and no pointer to some".into()),
            Is::Unknown(what, Some(len)) if *len as u64 <= LARGEST => self.bytes(class, &n.name, at, *len, format!("{} is not known here", emit::line(what))),
            Is::Unknown(what, _) => Put::End(format!("{} is not known here", if what.is_empty() { "Its type".into() } else { emit::line(what) })),
        }
    }

    fn lib_size(&self, ty: &Type) -> u32 {
        match ty {
            Type::Array(t, n) => self.lib_size(t).saturating_mul(*n),
            Type::Prim(p) => p.size() as u32,
            _ => self.ptr as u32,
        }
    }

    /// What a pointer leads to, for which nobody has to know how long it is.
    fn target(&self, n: &Node, depth: usize) -> Type {
        let nothing = Type::Prim(Prim::Void);
        let to = |t: Type| Type::Pointer(Box::new(t));
        match &n.is {
            _ if depth > DEPTH => nothing,
            Is::Plain(ty) => ty.clone(),
            Is::Wide(signed) => Type::Named(if *signed { "intptr_t" } else { "uintptr_t" }.into()),
            Is::Hex(n) => Type::Prim(Prim::Hex(*n)),
            Is::Class(id) => self.classes.get(id.as_str()).map_or(nothing, |&i| Type::Named(self.names[i].clone())),
            Is::Enum(id) => self.enums.get(id.as_str()).map_or(nothing, |&i| Type::Named(self.names[i].clone())),
            Is::Pointer(n) => to(n.as_ref().map_or(nothing, |n| self.target(n, depth + 1))),
            Is::Array(_, n) => self.target(n, depth + 1),
            Is::Call => to(Type::Function),
            Is::Code => Type::Function,
            Is::Table(_) => to(to(nothing)),
            Is::Bytes(_) | Is::Union(_) | Is::Unknown(..) => nothing,
        }
    }
}

/// An address as ReClass writes it, `[<game.exe>+1234]+8`, as an expression of hexed. `None` if it says nothing.
fn address(text: &str) -> Result<Option<String>, &'static str> {
    // Where ReClass begins when nobody has said anything.
    let bare = text.trim_start_matches("0x").trim_start_matches('0');
    if matches!(bare, "" | "400000" | "140000000") {
        return Ok(None);
    }
    if text.len() > 512 {
        return Err("Its address cannot be read");
    }
    let (mut out, mut rest, mut module) = (String::new(), text, false);
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            let (name, after) = rest[1..].split_once('>').ok_or("Its address cannot be read")?;
            let name = name.trim();
            if name.is_empty() || name.contains(['"', '\\', '/', '<']) || name.contains(unseen) {
                return Err("Its address cannot be read");
            }
            out += &format!("\"{name}\"");
            module = true;
            rest = after;
        } else if c.is_ascii_hexdigit() {
            let digits = rest.strip_prefix("0x").unwrap_or(rest);
            let len = digits.bytes().take_while(u8::is_ascii_hexdigit).count();
            let n = u64::from_str_radix(&digits[..len], 16).map_err(|_| "Its address cannot be read")?;
            out += &format!("{n:#X}").replace("0X", "0x");
            rest = &digits[len..];
        } else if matches!(c, '+' | '-' | '*' | '[' | ']' | '(' | ')') {
            out.push(c);
            rest = &rest[1..];
        } else if c.is_whitespace() {
            rest = &rest[c.len_utf8()..];
        } else {
            return Err("Its address cannot be read");
        }
    }
    if module { Ok(Some(out)) } else { Err("Its address is one of another run") }
}
