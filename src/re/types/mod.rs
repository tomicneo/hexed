//! C types with fixed layouts, and which type sits where in the file.
use super::{image::Image, template::Node};
use crate::core::buffer::Snapshot;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

pub mod emit;
pub mod parse;
pub mod read;
pub mod reclass;
pub mod recognise;
pub mod win32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prim {
    /// Size in bytes, signedness.
    Int(u8, bool),
    /// An unsigned number best read in hex: flags, handles, sizes of masks.
    Hex(u8),
    Bool(u8),
    /// 4 or 8.
    Float(u8),
    /// One character of 1, 2 or 4 bytes. Arrays of these are text.
    Char(u8),
    Guid,
    /// 100 ns ticks since 1601.
    FileTime,
    /// Seconds since 1970 in 4 or 8 bytes.
    UnixTime(u8),
    /// 32-bit offset from the image base.
    Rva,
    /// 32-bit offset from the start of the file.
    FileOffset,
    Void,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Type {
    Prim(Prim),
    /// A struct, union, enum or alias, by name.
    Named(Arc<str>),
    /// Takes the pointer size of the library it is in.
    Pointer(Box<Type>),
    Array(Box<Type>, u32),
    /// A function; only ever behind a pointer or an offset.
    Function,
    /// A number of so many bytes that leads to the type: `RVA(char[])`, `SELF(void())`.
    Offset(Anchor, u8, Box<Type>),
    /// As long as fields of the struct around it say: `WORD[NumberOfNames]`. What stands in the
    /// brackets is kept as written; see `count`.
    Counted(Box<Type>, Arc<str>),
    /// A `LIST_ENTRY` whose neighbours are this field of that struct.
    List(Arc<str>, Arc<str>),
}

impl Type {
    /// `RVA(to)`.
    pub fn rva(to: Type) -> Type {
        Type::Offset(Anchor::Module, 4, Box::new(to))
    }
    /// Text up to its end: `char[]`, `WCHAR[]`.
    pub fn text(unit: u8) -> Type {
        Type::Array(Box::new(Type::Prim(Prim::Char(unit))), 0)
    }
}

/// What an offset counts from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    /// Nothing: it is an address.
    Address,
    /// The start of the module it is in.
    Module,
    /// The start of the file, or of the program inside of it.
    File,
    /// The start of the directory it is in, or of the section without one, as in resources.
    Root,
    /// The start of the array it is in, as in the jump tables of Clang and GCC.
    Table,
    /// The start of the struct it is a field of.
    Struct,
    /// Its own place.
    Itself,
}

/// How offsets are written, with what they count from and their size in bytes.
pub const OFFSETS: [(&str, Anchor, u8); 11] = [
    ("RVA", Anchor::Module, 4),
    ("VA32", Anchor::Address, 4),
    ("VA64", Anchor::Address, 8),
    ("FILEOFFSET", Anchor::File, 4),
    ("FILEOFFSET64", Anchor::File, 8),
    ("ROOT", Anchor::Root, 4),
    ("ROOT16", Anchor::Root, 2),
    ("TABLE", Anchor::Table, 4),
    ("OFFSET", Anchor::Struct, 4),
    ("OFFSET16", Anchor::Struct, 2),
    ("SELF", Anchor::Itself, 4),
];

/// The number of elements `rule` asks for, such as `Count` or `(SizeOfBlock - 8) / 2`.
/// `field` gives the value of a field. Plain arithmetic from left to right, `*` and `/` first.
pub fn count(rule: &str, field: &dyn Fn(&str) -> Option<u64>) -> Option<u64> {
    fn term(s: &mut &str, field: &dyn Fn(&str) -> Option<u64>, depth: u8) -> Option<u64> {
        *s = s.trim_start();
        if let Some(rest) = s.strip_prefix('(') {
            *s = rest;
            let v = sum(s, field, depth.checked_sub(1)?)?;
            *s = s.trim_start().strip_prefix(')')?;
            return Some(v);
        }
        let end = s.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(s.len());
        let (word, rest) = s.split_at(end);
        *s = rest;
        word.parse().ok().or_else(|| field(word))
    }
    fn product(s: &mut &str, field: &dyn Fn(&str) -> Option<u64>, depth: u8) -> Option<u64> {
        let mut v = term(s, field, depth)?;
        loop {
            *s = s.trim_start();
            if let Some(rest) = s.strip_prefix('*') {
                *s = rest;
                v = v.checked_mul(term(s, field, depth)?)?;
            } else if let Some(rest) = s.strip_prefix('/') {
                *s = rest;
                v = v.checked_div(term(s, field, depth)?)?;
            } else {
                return Some(v);
            }
        }
    }
    fn sum(s: &mut &str, field: &dyn Fn(&str) -> Option<u64>, depth: u8) -> Option<u64> {
        let mut v = product(s, field, depth)?;
        loop {
            *s = s.trim_start();
            if let Some(rest) = s.strip_prefix('+') {
                *s = rest;
                v = v.checked_add(product(s, field, depth)?)?;
            } else if let Some(rest) = s.strip_prefix('-') {
                *s = rest;
                v = v.checked_sub(product(s, field, depth)?)?;
            } else {
                return Some(v);
            }
        }
    }
    let mut s = rule;
    sum(&mut s, field, 16).filter(|_| s.trim().is_empty())
}

#[derive(Clone, PartialEq, Debug)]
pub struct Field {
    /// Empty for an anonymous struct or union, whose fields read as the parent's.
    pub name: Arc<str>,
    pub ty: Type,
    pub offset: u32,
    /// First bit and width, for bitfields.
    pub bits: Option<(u8, u8)>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Struct(Vec<Field>),
    Union(Vec<Field>),
    /// `flags` are combined with `|`. Underlying integer is `Def::size` bytes.
    Enum { flags: bool, values: Vec<(Arc<str>, u64)> },
    Alias(Type),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Def {
    pub name: Arc<str>,
    pub kind: Kind,
    pub size: u32,
    pub align: u32,
}

/// Types that belong together and share a pointer size.
#[derive(Clone, Debug, Default)]
pub struct TypeLib {
    /// Shown to the user: "Win32", "game.pdb", "Yours".
    pub name: String,
    /// 4 or 8.
    pub ptr: u8,
    pub defs: Vec<Def>,
    /// Which number stands for which variant of an enum of Rust: `Option<u32>::Variant0::DISCR_EXACT`.
    pub tags: HashMap<Arc<str>, u64>,
    /// Enums whose numbers have a sign, as far as somebody says so.
    pub signed: HashSet<Arc<str>>,
    index: HashMap<Arc<str>, u32>,
}

impl TypeLib {
    pub fn new(name: impl Into<String>, ptr: u8) -> Self {
        Self { name: name.into(), ptr, ..Default::default() }
    }
    /// Adds a type, replacing one of the same name.
    pub fn insert(&mut self, def: Def) {
        match self.index.get(&def.name) {
            Some(&i) => self.defs[i as usize] = def,
            None => {
                self.index.insert(def.name.clone(), self.defs.len() as u32);
                self.defs.push(def);
            }
        }
    }
    pub fn get(&self, name: &str) -> Option<&Def> {
        self.index.get(name).map(|&i| &self.defs[i as usize])
    }
}

/// Every type in reach, most trusted library first: the user's, the PDB's, then Win32.
#[derive(Clone, Debug, Default)]
pub struct Types {
    pub libs: Vec<Arc<TypeLib>>,
}

impl Types {
    pub fn get(&self, name: &str) -> Option<&Def> {
        self.libs.iter().find_map(|l| l.get(name))
    }
    /// Whether the numbers of an enum are known to have a sign.
    pub fn signed(&self, name: &str) -> bool {
        self.libs.iter().find(|l| l.get(name).is_some()).is_some_and(|l| l.signed.contains(name))
    }
    pub fn ptr(&self) -> u8 {
        self.libs.first().map_or(8, |l| l.ptr)
    }

    /// Follow aliases to something with a shape of its own.
    pub fn strip<'a>(&'a self, mut ty: &'a Type) -> &'a Type {
        for _ in 0..32 {
            match ty {
                Type::Named(n) => match self.get(n) {
                    Some(Def { kind: Kind::Alias(t), .. }) => ty = t,
                    _ => break,
                },
                _ => break,
            }
        }
        ty
    }

    /// Whether two names are of the same type.
    pub fn same(&self, a: &Arc<str>, b: &Arc<str>) -> bool {
        a == b || self.strip(&Type::Named(a.clone())) == self.strip(&Type::Named(b.clone()))
    }

    pub fn size_of(&self, ty: &Type) -> u64 {
        match ty {
            Type::Prim(p) => p.size() as u64,
            Type::Named(n) => self.get(n).map_or(0, |d| d.size as u64),
            Type::Pointer(_) => self.ptr() as u64,
            Type::Array(t, n) => self.size_of(t) * *n as u64,
            Type::Offset(_, size, _) => *size as u64,
            Type::List(..) => 2 * self.ptr() as u64,
            Type::Function | Type::Counted(..) => 0,
        }
    }
}

impl Prim {
    pub fn size(self) -> u8 {
        match self {
            Prim::Int(n, _) | Prim::Hex(n) | Prim::Bool(n) | Prim::Float(n) | Prim::Char(n) | Prim::UnixTime(n) => n,
            Prim::Guid => 16,
            Prim::FileTime => 8,
            Prim::Rva | Prim::FileOffset => 4,
            Prim::Void => 0,
        }
    }
}

/// How a mark came to be. Later variants win where marks disagree.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Origin {
    /// Looks like one. See `confidence`.
    Guess,
    /// Follows from code or data that uses it.
    Derived,
    /// It was so whenever the program ran.
    Seen,
    /// The file format or debug information says so.
    Known,
    User,
}

/// "These bytes are one of those."
#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub range: Range<u64>,
    pub ty: Type,
    /// What this one is called, such as `g_lock` or `Import directory`. May be empty.
    pub name: String,
    pub origin: Origin,
    /// 0..=1, calibrated: 0.9 should be right nine times in ten. 1 for `Known` and `User`.
    pub confidence: f32,
    /// The evidence in one line, such as "passed to InitializeCriticalSection". May be empty.
    pub why: String,
}

/// Marks by position. They may nest (a header inside headers) but not otherwise overlap.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    list: Vec<Mark>,
    /// The mark around each, so that finding all around a place takes as many steps as there are.
    around: Vec<Option<u32>>,
}

impl Marks {
    /// Sorts, and drops marks that cut across a better one.
    pub fn new(mut list: Vec<Mark>) -> Self {
        list.retain(|m| m.range.start < m.range.end);
        list.sort_by(|a, b| {
            let rank = |m: &Mark| (std::cmp::Reverse(m.origin), -m.confidence);
            a.range.start.cmp(&b.range.start).then(b.range.end.cmp(&a.range.end)).then(rank(a).partial_cmp(&rank(b)).unwrap())
        });
        list.dedup_by(|b, a| a.range == b.range);
        let mut open: Vec<Mark> = vec![];
        let mut out: Vec<Mark> = vec![];
        for m in list {
            while open.last().is_some_and(|o| o.range.end <= m.range.start) {
                out.push(open.pop().unwrap());
            }
            // `m` starts inside everything still open; it must also end inside it.
            let crosses = |o: &Mark| o.range.end < m.range.end;
            let better = |o: &Mark| (m.origin, m.confidence) > (o.origin, o.confidence);
            if open.iter().any(|o| crosses(o) && !better(o)) {
                continue;
            }
            open.retain(|o| !crosses(o));
            open.push(m);
        }
        out.append(&mut open);
        out.sort_by(|a, b| a.range.start.cmp(&b.range.start).then(b.range.end.cmp(&a.range.end)));
        let mut open: Vec<u32> = vec![];
        let around = (0..out.len())
            .map(|i| {
                while open.last().is_some_and(|&o| out[o as usize].range.end <= out[i].range.start) {
                    open.pop();
                }
                let outer = open.last().copied();
                open.push(i as u32);
                outer
            })
            .collect();
        Self { list: out, around }
    }

    pub fn all(&self) -> &[Mark] {
        &self.list
    }

    /// Marks containing `offset`, innermost first.
    fn inside_out(&self, offset: u64) -> impl Iterator<Item = &Mark> {
        let last = self.list.partition_point(|m| m.range.start <= offset).checked_sub(1);
        let out = |i: &usize| self.around[*i].map(|o| o as usize);
        std::iter::successors(last, out).map(|i| &self.list[i]).filter(move |m| offset < m.range.end)
    }

    /// Marks containing `offset`, outermost first.
    pub fn at(&self, offset: u64) -> Vec<&Mark> {
        let mut v: Vec<&Mark> = self.inside_out(offset).collect();
        v.reverse();
        v
    }

    /// The most precise mark at `offset`.
    pub fn innermost(&self, offset: u64) -> Option<&Mark> {
        self.inside_out(offset).next()
    }

    /// Marks that start behind `offset`, in order.
    pub fn behind(&self, offset: u64) -> &[Mark] {
        &self.list[self.list.partition_point(|m| m.range.start <= offset)..]
    }

    /// Where the next mark behind `offset` starts.
    pub fn after(&self, offset: u64) -> Option<u64> {
        self.behind(offset).first().map(|m| m.range.start)
    }

    /// Marks touching `range`, in order.
    pub fn within(&self, range: Range<u64>) -> impl Iterator<Item = &Mark> {
        let behind = self.behind(range.start).iter().take_while(move |m| m.range.start < range.end);
        self.at(range.start).into_iter().chain(behind)
    }
}

/// What typed values are read against.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub snap: &'a Snapshot,
    pub types: &'a Types,
    pub image: Option<&'a Image>,
    pub big_endian: bool,
}

impl Env<'_> {
    /// The same for what lies at `offset`: a program inside of the file has a map of its own.
    pub fn at(self, offset: u64) -> Self {
        Self { image: self.image.map(|i| i.inner(offset)), ..self }
    }
}

/// One field of a type, found by position.
#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    /// `FileHeader.Machine`, or `[3].Name` in an array.
    pub path: String,
    pub ty: Type,
    /// In the file.
    pub range: Range<u64>,
    /// First bit and width, for bitfields.
    pub bits: Option<(u8, u8)>,
    /// The structs around it and where they start, outermost first. Its offsets and lengths
    /// count on them.
    pub owners: Vec<(Arc<str>, u64)>,
    /// Where the array around it starts.
    pub array: Option<u64>,
}

/// Mark plus the values in it, ready to show.
pub type Tree = Vec<Node>;

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(r: Range<u64>, origin: Origin) -> Mark {
        Mark { range: r, ty: Type::Prim(Prim::Hex(1)), name: String::new(), origin, confidence: 0.5, why: String::new() }
    }

    #[test]
    fn counts() {
        let field = |n: &str| match n {
            "Named" => Some(3),
            "Ids" => Some(4),
            "SizeOfBlock" => Some(28),
            _ => None,
        };
        let n = |rule| count(rule, &field);
        assert_eq!((n("Named"), n("Named + Ids"), n("(SizeOfBlock - 8) / 2"), n("SizeOfBlock-8/2")), (Some(3), Some(7), Some(10), Some(24)));
        for bad in ["Other", "", "Named Ids", "Named - Ids", "Named / 0", "(Named", "Named)", &"(".repeat(9000)] {
            assert_eq!(n(bad), None, "{bad:.20}");
        }
    }

    #[test]
    fn marks_nest_and_the_better_one_wins() {
        let m = Marks::new(vec![mark(0..100, Origin::Known), mark(10..20, Origin::Guess), mark(15..30, Origin::Known), mark(90..110, Origin::Guess), mark(200..210, Origin::User), mark(200..210, Origin::Guess)]);
        let r: Vec<_> = m.all().iter().map(|m| m.range.clone()).collect();
        assert_eq!(r, [0..100, 15..30, 200..210]);
        assert_eq!(m.all()[2].origin, Origin::User);
        assert_eq!(m.at(16).iter().map(|m| m.range.start).collect::<Vec<_>>(), [0, 15]);
        assert_eq!(m.at(99).len(), 1);
        assert!(m.at(150).is_empty());
        assert_eq!(m.within(25..201).count(), 3);
    }
}
