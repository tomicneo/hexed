//! A small C-like language for overlaying structures on bytes.
//!
//! ```text
//! struct Chunk { be u32 len; char type[4]; u8 data[len]; be u32 crc; }
//! Chunk;            // applied at the cursor
//! Chunk rest[2];
//! ```
use crate::core::{
    buffer::Snapshot,
    inspect::{self, Kind},
};
use std::{collections::HashMap, ops::Range};

pub const PRESETS: &[(&str, &str)] = &[
    ("Blank", "struct Item {\n    u32 id;\n    u16 flags;\n    char name[16];\n}\n\nItem;\n"),
    (
        "PE headers",
        "struct Dos {\n    char magic[2];\n    u16 unused[29];\n    u32 e_lfanew;\n}\nstruct Coff {\n    char sig[4];\n    x16 machine;\n    u16 sections;\n    time32 built;\n    x32 symtab;\n    u32 nsyms;\n    u16 opt_size;\n    x16 flags;\n}\n\nDos dos;\n@dos.e_lfanew Coff;\n",
    ),
    (
        "ELF64 header",
        "char magic[4];\nu8 class;\nu8 data;\nu8 version;\nu8 abi;\nu8 pad[8];\nu16 type;\nx16 machine;\nu32 version2;\nx64 entry;\nx64 phoff;\nx64 shoff;\nx32 flags;\nu16 ehsize;\nu16 phentsize;\nu16 phnum;\nu16 shentsize;\nu16 shnum;\nu16 shstrndx;\n",
    ),
    (
        "PNG",
        "struct Chunk {\n    be u32 len;\n    char type[4];\n    u8 data[len];\n    be x32 crc;\n}\n\nu8 magic[8];\nChunk chunks[4];\n",
    ),
    (
        "ZIP entry",
        "x32 sig;\nu16 version;\nx16 flags;\nu16 method;\ndostime modified;\nx32 crc;\nu32 packed;\nu32 size;\nu16 name_len;\nu16 extra_len;\nchar name[name_len];\nu8 extra[extra_len];\n",
    ),
    (
        "BMP header",
        "char magic[2];\nu32 file_size;\nu32 reserved;\nx32 data_offset;\nu32 dib_size;\ni32 width;\ni32 height;\nu16 planes;\nu16 bpp;\nu32 compression;\n",
    ),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Prim {
    Kind(Kind),
    /// Unsigned, displayed as hex.
    Hex(u8),
    Char,
}

#[derive(Clone, Debug)]
enum Type {
    Prim(Prim),
    Struct(usize),
}

#[derive(Clone, Debug)]
enum Expr {
    Num(u64),
    Field(String),
}

#[derive(Clone, Debug)]
struct Decl {
    ty: Type,
    big: Option<bool>,
    name: String,
    count: Option<Expr>,
    at: Option<Expr>,
}

#[derive(Clone, Debug, Default)]
pub struct Template {
    structs: Vec<(String, Vec<Decl>)>,
    top: Vec<Decl>,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub ty: String,
    pub value: String,
    pub range: Range<u64>,
    pub children: Vec<Node>,
    /// File offset this value points to, if it is a pointer into the file.
    pub target: Option<u64>,
}

const MAX_NODES: usize = 20_000;
const MAX_DEPTH: usize = 32;

fn tokens(src: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = vec![];
    for (n, line) in src.lines().enumerate() {
        let line = line.split("//").next().unwrap_or("");
        let mut word = String::new();
        for c in line.chars().chain([' ']) {
            if c.is_alphanumeric() || matches!(c, '_' | '.') {
                word.push(c);
                continue;
            }
            if !word.is_empty() {
                out.push((n + 1, std::mem::take(&mut word)));
            }
            if !c.is_whitespace() {
                out.push((n + 1, c.to_string()));
            }
        }
    }
    out
}

struct Parser {
    toks: Vec<(usize, String)>,
    pos: usize,
    t: Template,
}

impl Parser {
    fn peek(&self) -> &str {
        self.toks.get(self.pos).map_or("", |t| &t.1)
    }
    fn next(&mut self) -> String {
        let s = self.peek().to_string();
        self.pos += 1;
        s
    }
    fn err<T>(&self, msg: impl std::fmt::Display) -> Result<T, String> {
        let line = self.toks.get(self.pos.saturating_sub(1)).or(self.toks.last()).map_or(1, |t| t.0);
        Err(format!("line {line}: {msg}"))
    }
    fn expect(&mut self, want: &str) -> Result<(), String> {
        let got = self.next();
        if got == want { Ok(()) } else { self.err(format!("expected '{want}'{}", if got.is_empty() { String::new() } else { format!(", found '{got}'") })) }
    }
    fn expr(&mut self) -> Result<Expr, String> {
        let s = self.next();
        let num = match s.strip_prefix("0x") {
            Some(h) => u64::from_str_radix(h, 16).ok(),
            None => s.parse().ok(),
        };
        match num {
            Some(n) => Ok(Expr::Num(n)),
            None if s.starts_with(|c: char| c.is_alphabetic() || c == '_') => Ok(Expr::Field(s)),
            None => self.err("expected a number or field name"),
        }
    }
    fn decl(&mut self) -> Result<Decl, String> {
        let at = if self.peek() == "@" {
            self.next();
            Some(self.expr()?)
        } else {
            None
        };
        let big = match self.peek() {
            "be" => Some(true),
            "le" => Some(false),
            _ => None,
        };
        if big.is_some() {
            self.next();
        }
        let ty = self.next();
        let ty_parsed = match prim(&ty) {
            Some(p) => Type::Prim(p),
            None => match self.t.structs.iter().position(|s| s.0 == ty) {
                Some(i) => Type::Struct(i),
                None => return self.err(format!("unknown type '{ty}'")),
            },
        };
        let name = if self.peek() == ";" { ty } else { self.next() };
        let count = if self.peek() == "[" {
            self.next();
            let e = self.expr()?;
            self.expect("]")?;
            Some(e)
        } else {
            None
        };
        self.expect(";")?;
        Ok(Decl { ty: ty_parsed, big, name, count, at })
    }
}

fn prim(s: &str) -> Option<Prim> {
    Some(match s {
        "char" => Prim::Char,
        "x8" => Prim::Hex(1),
        "x16" => Prim::Hex(2),
        "x32" => Prim::Hex(4),
        "x64" => Prim::Hex(8),
        "utf-8" | "utf-16" | "binary" => return None,
        _ => Prim::Kind(*Kind::ALL.iter().find(|k| k.label() == s)?),
    })
}

pub fn parse(src: &str) -> Result<Template, String> {
    let mut p = Parser { toks: tokens(src), pos: 0, t: Template::default() };
    while !p.peek().is_empty() {
        if p.peek() == "struct" {
            p.next();
            let name = p.next();
            p.expect("{")?;
            let mut fields = vec![];
            while p.peek() != "}" {
                if p.peek().is_empty() {
                    return p.err(format!("struct '{name}' is never closed"));
                }
                fields.push(p.decl()?);
            }
            p.next();
            if p.peek() == ";" {
                p.next();
            }
            p.t.structs.push((name, fields));
        } else {
            let d = p.decl()?;
            p.t.top.push(d);
        }
    }
    if p.t.top.is_empty() && !p.t.structs.is_empty() {
        return Err("nothing to show: add a line such as 'Item;' after the struct".into());
    }
    Ok(p.t)
}

struct Eval<'a> {
    t: &'a Template,
    snap: &'a Snapshot,
    base: u64,
    big: bool,
    nodes: usize,
}

type Scope = HashMap<String, u64>;

impl Eval<'_> {
    fn value(&self, e: &Expr, scope: &Scope, d: &Decl) -> Result<u64, String> {
        match e {
            Expr::Num(n) => Ok(*n),
            Expr::Field(f) => scope.get(f).copied().ok_or_else(|| format!("'{}' uses '{f}', which has no earlier integer value", d.name)),
        }
    }

    fn fields(&mut self, decls: &[Decl], mut pos: u64, depth: usize, big: bool) -> Result<(Vec<Node>, u64, Scope), String> {
        if depth > MAX_DEPTH {
            return Err("structs are nested too deeply".into());
        }
        let mut scope = Scope::new();
        let mut out = vec![];
        for d in decls {
            if let Some(e) = &d.at {
                pos = self.base.saturating_add(self.value(e, &scope, d)?);
            }
            let big = d.big.unwrap_or(big);
            let node = match &d.count {
                None => {
                    let (n, v, inner) = self.one(d, d.name.clone(), pos, depth, big)?;
                    if let Some(v) = v {
                        scope.insert(d.name.clone(), v);
                    }
                    scope.extend(inner.into_iter().map(|(k, v)| (format!("{}.{k}", d.name), v)));
                    n
                }
                Some(e) => {
                    let count = self.value(e, &scope, d)?;
                    self.array(d, count, pos, depth, big)?
                }
            };
            pos = node.range.end;
            out.push(node);
        }
        Ok((out, pos, scope))
    }

    fn array(&mut self, d: &Decl, count: u64, pos: u64, depth: usize, big: bool) -> Result<Node, String> {
        let left = self.snap.len().saturating_sub(pos);
        if let Type::Prim(p) = &d.ty {
            let size = match p {
                Prim::Char | Prim::Kind(Kind::U8) => Some(1),
                _ => None,
            };
            // Byte and text arrays are shown as one value rather than thousands of rows.
            if size.is_some() {
                if count > left {
                    return Err(format!("'{}' runs past the end of the file", d.name));
                }
                let b = self.snap.slice(pos..pos + count.min(48));
                let value = if *p == Prim::Char {
                    let s: String = b.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
                    format!("{s:?}")
                } else {
                    b.iter().take(16).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ") + if count > 16 { " …" } else { "" }
                };
                self.nodes += 1;
                return Ok(Node { name: d.name.clone(), ty: format!("{}[{count}]", self.type_name(&d.ty)), value, range: pos..pos + count, children: vec![], target: None });
            }
        }
        if count > MAX_NODES as u64 {
            return Err(format!("'{}' has {count} elements, which is too many to show", d.name));
        }
        let (mut at, mut children) = (pos, vec![]);
        for i in 0..count {
            let (n, ..) = self.one(d, format!("[{i}]"), at, depth, big)?;
            at = n.range.end;
            children.push(n);
        }
        Ok(Node { name: d.name.clone(), ty: format!("{}[{count}]", self.type_name(&d.ty)), value: String::new(), range: pos..at, children, target: None })
    }

    fn type_name(&self, t: &Type) -> String {
        match t {
            Type::Struct(i) => self.t.structs[*i].0.clone(),
            Type::Prim(Prim::Char) => "char".into(),
            Type::Prim(Prim::Hex(n)) => format!("x{}", *n as u32 * 8),
            Type::Prim(Prim::Kind(k)) => k.label().into(),
        }
    }

    fn one(&mut self, d: &Decl, name: String, pos: u64, depth: usize, big: bool) -> Result<(Node, Option<u64>, Scope), String> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err("too many fields to show".into());
        }
        let ty = self.type_name(&d.ty);
        let past = || format!("'{}' runs past the end of the file", d.name);
        let b = self.snap.slice(pos..pos.saturating_add(16));
        let (value, len, int) = match &d.ty {
            Type::Struct(i) => {
                let t = self.t;
                let (children, end, scope) = self.fields(&t.structs[*i].1, pos, depth + 1, big)?;
                return Ok((Node { name, ty, value: String::new(), range: pos..end, children, target: None }, None, scope));
            }
            Type::Prim(Prim::Char) => (format!("{:?}", *b.first().ok_or_else(past)? as char), 1, None),
            Type::Prim(Prim::Hex(n)) => {
                let k = [Kind::U8, Kind::U16, Kind::U32, Kind::U64][n.trailing_zeros() as usize];
                let (v, len) = inspect::decode(k, &b, !big).ok_or_else(past)?;
                let v: u64 = v.parse().unwrap_or(0);
                (format!("0x{v:0w$X}", w = len * 2), len, Some(v))
            }
            Type::Prim(Prim::Kind(k)) => match inspect::decode(*k, &b, !big) {
                Some((v, len)) => {
                    let int = v.parse().ok();
                    (v, len, int)
                }
                // Fixed-size types can fail to decode (an invalid date, say) and still occupy space.
                None => {
                    let len = match k {
                        Kind::Time32 | Kind::DosTime => 4,
                        Kind::Time64 | Kind::FileTime => 8,
                        _ => return Err(past()),
                    };
                    if b.len() < len {
                        return Err(past());
                    }
                    ("invalid".into(), len, None)
                }
            },
        };
        Ok((Node { name, ty, value, range: pos..pos + len as u64, children: vec![], target: None }, int, Scope::new()))
    }
}

/// Lay the template over the bytes at `base`.
pub fn apply(t: &Template, snap: &Snapshot, base: u64, big_endian: bool) -> Result<Vec<Node>, String> {
    let mut e = Eval { t, snap, base, big: big_endian, nodes: 0 };
    let big = e.big;
    e.fields(&t.top, base, 0, big).map(|r| r.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str, data: &[u8]) -> Result<Vec<Node>, String> {
        apply(&parse(src)?, &Snapshot::from_vec(data.to_vec()), 0, false)
    }

    #[test]
    fn png_style_chunks() {
        let mut d = vec![0, 0, 0, 3];
        d.extend(b"IDATabc\x11\x22\x33\x44");
        let n = run("struct C { be u32 len; char type[4]; u8 data[len]; be x32 crc; } C c;", &d).unwrap();
        let c = &n[0].children;
        assert_eq!((c[0].value.as_str(), c[1].value.as_str(), c[2].value.as_str(), c[3].value.as_str()), ("3", "\"IDAT\"", "61 62 63", "0x11223344"));
        assert_eq!(n[0].range, 0..15);
    }

    #[test]
    fn placement_and_nested_scope() {
        let d = [4, 0, 0, 0, 0x2A, 0];
        let n = run("struct H { u32 next; } H h; @h.next u16 answer;", &d).unwrap();
        assert_eq!((n[1].value.as_str(), n[1].range.clone()), ("42", 4..6));
    }

    #[test]
    fn errors_are_helpful() {
        let e = |s, d: &[u8]| run(s, d).unwrap_err();
        assert_eq!(e("u32 a;\nwat b;", &[0; 9]), "line 2: unknown type 'wat'");
        assert!(e("u32 a", &[0; 9]).contains("expected ';'"));
        assert!(e("u64 a;", &[0; 3]).contains("past the end"));
        assert!(e("struct A { u8 x;", &[]).contains("never closed"));
        assert!(e("u8 a[n];", &[0; 9]).contains("'n'"));
        assert!(e("u8 a[99999999999];", &[0; 9]).contains("past the end"));
        assert!(e("u16 a[99999999];", &[0; 9]).contains("too many"));
    }

    #[test]
    fn presets_parse_and_pe_applies() {
        for (n, s) in PRESETS {
            assert!(parse(s).is_ok(), "{n}: {:?}", parse(s).err());
        }
        if cfg!(windows) {
            let n = run(PRESETS[1].1, &crate::re::image::tests::own_binary()).unwrap();
            assert_eq!(n[1].children[0].value, "\"PE\"");
            assert_eq!(n[1].children[1].value, "0x8664");
        }
    }
}
