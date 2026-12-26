//! What rows a class has. Only those that are seen are made.
//!
//! A plan is a list of blocks: one row that stands for itself, or many of the same kind of which only the
//! number is known until somebody asks for one. So a class with a megabyte of unknown bytes costs as much
//! as one with ten fields.
//!
//! Which rows there are does not depend on what is in memory. Where it would, such as for the bytes behind
//! a `void *`, that is settled once when the row is unfolded: `Plan::loose` says what there is to settle,
//! and `Tree::more` keeps it.
use super::{
    draw,
    keys::Do,
    model::{Key, Pane},
};
use crate::re::{
    know::Object,
    source::amend::{At, Class, Piece, What, Yours},
    types::{self, Def, Field, Kind, Prim, Type, Types, read},
};
use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
    sync::{Arc, OnceLock},
};

/// Bytes shown where nobody knows how many belong together.
pub const RAW: usize = 0x80;
/// Elements of an array that are shown at first, and that are added with each step.
const FIRST: usize = 100;
const STEP: usize = 1000;
/// The most rows, and the deepest.
const MOST: usize = 200_000;
const DEEP: u8 = 60;
/// Elements of an array whose length stands in the object itself.
const COUNTED: u64 = 1000;
/// Functions of a table.
pub(super) const TABLE: usize = 512;

/// Said of what is known from a PDB or from Windows.
pub const THEIRS: &str = "Copy it to your types first";
const ELEMENT: &str = "It is one of many. Change the array instead";
/// Said of what a pointer leads to, if that is no class.
const BEHIND: &str = "It has the type of the pointer that leads here. Change that instead";
/// Said of the functions of a table, which are named wherever they are seen.
pub(super) const CALL: &str = "Only the name of the function can be changed here";
const ABOVE: &str = "It is open above already";
const NOTHING: &str = "There is nothing to change here";

pub struct Tree<'a> {
    pub types: &'a Types,
    pub class: &'a dyn Fn(&str) -> Option<Arc<Class>>,
    pub open: &'a HashSet<Key>,
    /// By the row that is unfolded: how many elements of an array are shown, how many bytes behind a
    /// `void *`. Under the empty key the bytes of `Root::Raw`. What was settled of a table and of a class is
    /// kept `beside` the row, since the pointer may be to something else later.
    pub more: &'a HashMap<Key, usize>,
    pub widths: &'a HashMap<Key, u8>,
}

/// What the rows are of.
#[derive(Clone, PartialEq, Debug)]
pub enum Root {
    /// An object of a class. Without an address only its fields are known.
    Class { name: Arc<str>, va: Option<u64> },
    /// So many bytes that nobody has said anything about.
    Raw { va: u64, size: u64 },
}

/// What a row shows, which says how it is drawn and what can be done with it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Shown {
    Field,
    Unknown,
    Gap,
    Base,
    Table,
    /// A structure, a union or an array, with a summary.
    Group,
    Pointer,
    /// A pointer to a function.
    Call,
    Bits,
    /// This address and class are open above already.
    Again,
    /// So many more elements that are not shown.
    More(usize),
    /// The limits are reached.
    Full,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub key: Key,
    pub depth: u8,
    pub what: Shown,
    /// The class that `at` is about. Empty for bytes of which there is none.
    pub class: Arc<str>,
    pub at: At,
    pub offset: u32,
    /// Nothing below a pointer that leads nowhere.
    pub va: Option<u64>,
    pub ty: Type,
    pub bits: Option<(u8, u8)>,
    pub name: Arc<str>,
    pub comment: Arc<str>,
    pub locked: Option<&'static str>,
    /// The pointer it was reached by, for raw rows below a `void *`.
    pub from: Option<(Arc<str>, At)>,
}

impl Row {
    /// For what is said about the class itself.
    pub(super) fn nobody() -> Self {
        let at = At { offset: 0, len: 0, name: String::new() };
        let (key, class, name, comment) = Default::default();
        Self { key, depth: 0, what: Shown::Full, class, at, offset: 0, va: None, ty: Type::Prim(Prim::Void), bits: None, name, comment, locked: None, from: None }
    }

    /// Whether there is something below it to unfold.
    pub fn opens(&self, types: &Types) -> bool {
        match self.what {
            Shown::Base | Shown::Table | Shown::Again => true,
            // The members of one without a name are there anyway.
            Shown::Group => !self.name.is_empty(),
            Shown::Pointer => leads(types, &self.ty) != Leads::Text,
            _ => false,
        }
    }

    /// Whether its type is written in place, and called after the class and the field.
    fn made_up(&self) -> bool {
        matches!(&self.ty, Type::Named(n) if n.split_once("::").is_some_and(|(class, name)| (class, name) == (&*self.class, &*self.name)))
    }

    /// How its type is written in its column.
    pub fn written(&self, types: &Types) -> String {
        match (self.what, self.bits) {
            (Shown::Unknown, _) => "unknown".into(),
            (Shown::Gap, _) if self.at.len == 1 => "1 byte".into(),
            (Shown::Gap, _) => format!("{} bytes", self.at.len),
            (Shown::Base, _) => "base".into(),
            (Shown::More(_) | Shown::Full, _) => String::new(),
            // The name that this has is one that reading the text made up.
            (Shown::Group, _) if self.name.is_empty() || self.made_up() => if matches!(types.strip(&self.ty), Type::Named(n) if types.get(n).is_some_and(|d| matches!(d.kind, Kind::Union(_)))) { "union" } else { "struct" }.into(),
            (_, Some((_, n))) => format!("{} : {n}", read::name(&self.ty)),
            _ => read::name(&self.ty),
        }
    }
}

/// What is behind a pointer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Leads {
    /// The text is all there is to see.
    Text,
    Class,
    /// Bytes of which nothing is known.
    Raw,
    /// Pointers of which nothing is known, such as a table of functions.
    Table,
    One,
}

fn leads(types: &Types, ty: &Type) -> Leads {
    let Type::Pointer(to) = types.strip(ty) else { return Leads::Raw };
    match types.strip(to) {
        Type::Prim(Prim::Char(_)) | Type::Function => Leads::Text,
        Type::Prim(Prim::Void) => Leads::Raw,
        Type::Pointer(t) if matches!(types.strip(t), Type::Prim(Prim::Void) | Type::Function) => Leads::Table,
        t if group(types, t) => Leads::Class,
        // One that is only declared.
        t if types.size_of(t) == 0 => Leads::Raw,
        _ => Leads::One,
    }
}

fn group(types: &Types, ty: &Type) -> bool {
    matches!(types.strip(ty), Type::Named(n) if types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_))))
}

fn shown(types: &Types, ty: &Type) -> Shown {
    match types.strip(ty) {
        Type::Pointer(to) if *types.strip(to) == Type::Function => Shown::Call,
        Type::Pointer(_) => Shown::Pointer,
        Type::Array(each, n) if *n > 0 && !matches!(types.strip(each), Type::Prim(Prim::Char(_))) => Shown::Group,
        Type::Counted(..) => Shown::Group,
        t if group(types, t) => Shown::Group,
        _ => Shown::Field,
    }
}

/// The last part of the name of a class, as its base is called.
fn last(ty: &Type) -> &str {
    let Type::Named(n) = ty else { return "" };
    let end = n.find('<').unwrap_or(n.len());
    n[..end].rfind("::").map_or(n, |i| &n[i + 2..])
}

/// A class of a PDB or of Windows, for which there is no text.
pub fn of_def(types: &Types, name: &str, locked: &'static str) -> Option<Arc<Class>> {
    let Type::Named(name) = types.strip(&Type::Named(name.into())).clone() else { return None };
    let d = types.get(&name)?;
    let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return None };
    let union = matches!(d.kind, Kind::Union(_));
    Some(Arc::new(Class { name: name.to_string(), size: d.size, align: d.align, union, packed: false, range: 0..0, pieces: pieces(types, d, fields, 0, 0), locked: Some(locked) }))
}

fn pieces(types: &Types, d: &Def, fields: &[Field], base: u32, depth: u8) -> Vec<Piece> {
    let union = matches!(d.kind, Kind::Union(_));
    let piece = |what, offset, size, ty, name: &str| Piece { what, offset, size, ty, bits: None, name: name.into(), comment: String::new(), decl: 0..0, inner: vec![], locked: None };
    let gap = |from: u32, to: u32| piece(What::Gap, base.saturating_add(from), to - from, Type::Array(Box::new(Type::Prim(Prim::Int(1, false))), to - from), "");
    let mut sorted: Vec<&Field> = fields.iter().collect();
    sorted.sort_by_key(|f| (f.offset, f.bits.map_or(0, |b| b.0)));
    let (mut out, mut end) = (vec![], 0u32);
    for f in sorted {
        if f.offset > end && !union {
            out.push(gap(end, f.offset));
        }
        let size = types.size_of(&f.ty).min(u32::MAX as u64) as u32;
        end = end.max(f.offset.saturating_add(size));
        let whole = group(types, &f.ty);
        let what = match &*f.name {
            "__vfptr" => What::Table,
            // A base has the name of its type.
            n if whole && !union && !n.is_empty() && n == last(&f.ty) => What::Base,
            _ => What::Field,
        };
        let mut p = Piece { bits: f.bits, ..piece(what, base.saturating_add(f.offset), size, f.ty.clone(), &f.name) };
        if f.name.is_empty()
            && let Type::Named(n) = types.strip(&f.ty)
            && let Some(d) = types.get(n)
            && let Kind::Struct(fields) | Kind::Union(fields) = &d.kind
            && depth < 8
        {
            p.inner = pieces(types, d, fields, p.offset, depth + 1);
        }
        out.push(p);
    }
    if end < d.size && !union {
        out.push(gap(end, d.size));
    }
    out
}

/// The parts of a class, or of a structure that is written out in one.
#[derive(Clone)]
enum Parts {
    Class(Arc<Class>),
    Inner(Arc<[Piece]>),
}

impl std::ops::Deref for Parts {
    type Target = [Piece];
    fn deref(&self) -> &[Piece] {
        match self {
            Parts::Class(c) => &c.pieces,
            Parts::Inner(p) => p,
        }
    }
}

/// Where the rows of a block are: in which class, at which address, below which row.
#[derive(Clone)]
struct Host {
    class: Arc<str>,
    parts: Parts,
    /// In front of the names, such as `pos.`.
    way: Arc<str>,
    /// In front of the keys, such as `20>/`.
    prefix: Arc<str>,
    /// Where these parts begin in the class, and how much further the ones shown are, in an array.
    base: u32,
    by: u32,
    /// The address of the first of them.
    va: Option<u64>,
    depth: u8,
    union: bool,
    locked: Option<&'static str>,
    from: Option<(Arc<str>, At)>,
}

/// Elements of an array, or a single thing behind a pointer.
#[derive(Clone)]
struct Many {
    /// The row that they are below. Its `at` is that of the whole array.
    of: Arc<Row>,
    each: Type,
    size: u64,
    va: Option<u64>,
    /// Of a structure that is written out in the array.
    inner: Option<Arc<[Piece]>>,
}

enum Block {
    One(Box<Row>),
    /// Parts one after the other, from this one on.
    Parts(Arc<Host>, usize),
    /// Unknown bytes of this part, from an offset on, so many in each row.
    Bytes(Arc<Host>, usize, u32, u32),
    /// Elements from this one on.
    Many(Arc<Many>, usize),
}

/// What a row that was unfolded for the first time depends on. Until it is settled it is assumed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Loose {
    /// How many bytes lie there.
    Raw,
    /// How many functions the table has. None: it is no table.
    Table,
    /// Whether it is open above already.
    Again(bool),
}

/// What is straight below one row, for finding rows by their keys.
#[derive(Default)]
struct Below {
    /// By their number, each with the numbers that the keys of its first and its last row begin with.
    blocks: Vec<(usize, (u64, u64))>,
    /// Rows by themselves, such as the one that says how many more there are.
    single: Vec<usize>,
    /// They are not in order, as the members of a union, which all have the same place or nearly so.
    mixed: bool,
    /// Only for those: every row by its key, and the first one at each place in order.
    keys: OnceLock<HashMap<Key, usize>>,
    places: OnceLock<Vec<(u64, usize)>>,
}

/// Blocks of rows with their counts, so that only what is seen is made.
#[derive(Default)]
pub struct Plan {
    blocks: Vec<Block>,
    /// Where each block ends.
    ends: Vec<usize>,
    types: Types,
    /// The rows that the filter leaves.
    left: Option<Arc<[u32]>>,
    /// What is to be settled of rows that were just unfolded, by its key in `Tree::more`, with the address
    /// they lead to, if that is known and not null.
    pub loose: Vec<(Key, Loose, Option<u64>)>,
    /// By what the keys of the rows begin with, as soon as somebody looks for one.
    index: OnceLock<HashMap<Arc<str>, Below>>,
}

struct Maker<'a> {
    t: &'a Tree<'a>,
    read: &'a dyn Fn(u64, &mut [u8]) -> bool,
    out: Plan,
    /// What is open and what has a width of its own, by the row it is below.
    open: HashMap<&'a str, HashSet<&'a str>>,
    widths: HashMap<&'a str, Vec<(u32, u8)>>,
    /// Address and class of all that is open around the place.
    around: Vec<(u64, Arc<str>)>,
    ptr: u32,
    full: bool,
}

/// `40/[3]/8` is `8` below `40/[3]/`.
fn split(k: &str) -> (&str, &str) {
    k.rfind('/').map_or(("", k), |i| (&k[..=i], &k[i + 1..]))
}

/// Where it is kept what was settled of a row. No row has such a key.
fn beside(k: &Key, what: &str) -> Key {
    Key(format!("{}/~{what}", k.0).into())
}

/// The number in a part of a key: `18` in `18:x>`, 3 in `[3]`.
fn number(seg: &str) -> Option<u64> {
    if let Some(i) = seg.strip_prefix('[') {
        return i.split(']').next()?.parse().ok();
    }
    u64::from_str_radix(seg.split([':', '>']).next()?, 16).ok()
}

pub fn plan(t: &Tree, root: Root, read: &dyn Fn(u64, &mut [u8]) -> bool) -> Plan {
    let mut open: HashMap<&str, HashSet<&str>> = HashMap::new();
    for k in t.open {
        let (prefix, seg) = split(&k.0);
        open.entry(prefix).or_default().insert(seg);
    }
    let mut widths: HashMap<&str, Vec<(u32, u8)>> = HashMap::new();
    for (k, w) in t.widths {
        let (prefix, seg) = split(&k.0);
        if let Some(at) = number(seg).and_then(|n| u32::try_from(n).ok()) {
            widths.entry(prefix).or_default().push((at, *w));
        }
    }
    widths.values_mut().for_each(|w| w.sort());
    let mut m = Maker { t, read, out: Plan { types: t.types.clone(), ..Default::default() }, open, widths, around: vec![], ptr: t.types.ptr() as u32, full: false };
    match root {
        Root::Class { name, va } => m.class(&name, va, "".into(), 0),
        Root::Raw { va, size } => m.raw("".into(), Some(va), size, 0, None, None),
    }
    m.out
}

impl<'a> Maker<'a> {
    fn push(&mut self, b: Block, n: usize) {
        if n == 0 || self.full {
            return;
        }
        let end = self.out.len_all();
        let n = n.min(MOST - end);
        if n > 0 {
            self.out.blocks.push(b);
            self.out.ends.push(end + n);
        }
        if end + n >= MOST {
            self.full = true;
            self.limit("", 0);
        }
    }

    /// The row that says that there is more than can be shown.
    fn limit(&mut self, prefix: &str, depth: u8) {
        let end = self.out.len_all();
        let row = Row { key: Key(format!("{prefix}!").into()), depth, what: Shown::Full, class: "".into(), at: At::default(), offset: 0, va: None, ty: Type::Prim(Prim::Void), bits: None, name: "".into(), comment: "".into(), locked: None, from: None };
        self.out.blocks.push(Block::One(Box::new(row)));
        self.out.ends.push(end + 1);
    }

    fn is_open(&self, k: &Key) -> bool {
        let (prefix, seg) = split(&k.0);
        self.open.get(prefix).is_some_and(|o| o.contains(seg))
    }

    /// The fields of a class.
    fn class(&mut self, name: &str, va: Option<u64>, prefix: Arc<str>, depth: u8) {
        let Some(c) = (self.t.class)(name).or_else(|| of_def(self.t.types, name, THEIRS)) else { return };
        let host = Host { class: c.name.as_str().into(), way: "".into(), prefix, base: 0, by: 0, va, depth, union: c.union, locked: c.locked, from: None, parts: Parts::Class(c) };
        let inside = va.map(|va| self.around.push((va, host.class.clone()))).is_some();
        self.parts(host);
        if inside {
            self.around.pop();
        }
    }

    /// Bytes that nobody has said anything about.
    fn raw(&mut self, prefix: Arc<str>, va: Option<u64>, size: u64, depth: u8, from: Option<(Arc<str>, At)>, locked: Option<&'static str>) {
        let size = size.min(u32::MAX as u64 & !0xF) as u32;
        let ty = Type::Array(Box::new(Type::Prim(Prim::Int(1, false))), size);
        let all = Piece { what: What::Unknown, offset: 0, size, ty, bits: None, name: String::new(), comment: String::new(), decl: 0..0, inner: vec![], locked: None };
        self.parts(Host { class: "".into(), parts: Parts::Inner([all].into()), way: "".into(), prefix, base: 0, by: 0, va, depth, union: false, locked, from });
    }

    fn parts(&mut self, host: Host) {
        if host.depth >= DEEP {
            return self.limit(&host.prefix, host.depth);
        }
        let h = Arc::new(host);
        let any = self.open.contains_key(&*h.prefix);
        let mut from = 0;
        for (i, p) in h.parts.iter().enumerate() {
            if self.full {
                return;
            }
            // Only for these does it matter which part it is. The rest are one row each.
            let bytes = p.what == What::Unknown;
            let members = p.what == What::Field && p.name.is_empty() && p.bits.is_none() && shown(self.t.types, &p.ty) == Shown::Group;
            if !bytes && !members && !any {
                continue;
            }
            let row = (!bytes).then(|| self.out.part(&h, i));
            if !bytes && !members && !row.as_ref().is_some_and(|r| self.is_open(&r.key) && r.opens(self.t.types)) {
                continue;
            }
            self.push(Block::Parts(h.clone(), from), i - from);
            from = i + 1;
            match row {
                Some(r) => {
                    self.push(Block::Parts(h.clone(), i), 1);
                    self.below(r, Some((&h, p)));
                }
                None => self.bytes(&h, i),
            }
        }
        self.push(Block::Parts(h.clone(), from), h.parts.len() - from);
    }

    /// Unknown bytes, in rows as wide as a pointer where they are aligned for that, unless the user chose
    /// another width for one.
    fn bytes(&mut self, h: &Arc<Host>, i: usize) {
        let p = &h.parts[i];
        let (mut at, end) = (p.offset, p.offset.saturating_add(p.size));
        let own: Vec<(u32, u8)> = self.widths.get(&*h.prefix).into_iter().flatten().map(|(o, w)| (o.saturating_add(h.base), *w)).filter(|(o, _)| (at..end).contains(o)).collect();
        let mut own = own.into_iter().peekable();
        while at < end && !self.full {
            while own.next_if(|(o, _)| *o < at).is_some() {}
            let chosen = own.next_if(|(o, _)| *o == at).map(|(_, w)| (w as u32).clamp(1, 8)).filter(|w| *w <= end - at);
            // As the bytes of a row lie in the object, wherever that begins.
            let fits = |w: &u32| (at - h.base).is_multiple_of(*w) && *w <= end - at;
            let width = chosen.or_else(|| [8, 4, 2, 1].into_iter().filter(|w| *w <= self.ptr).find(fits)).unwrap_or(1);
            let to = own.peek().map_or(end, |(o, _)| *o);
            let n = if chosen.is_none() && width == self.ptr { ((to - at) / width).max(1) } else { 1 };
            self.push(Block::Bytes(h.clone(), i, at, width), n as usize);
            at += n * width;
        }
    }

    /// What is below a row that is open. `of` is the part of the class that it shows, if it is one.
    fn below(&mut self, r: Row, of: Option<(&Arc<Host>, &Piece)>) {
        let types = self.t.types;
        let prefix: Arc<str> = format!("{}/", r.key.0).into();
        let depth = r.depth + 1;
        match r.what {
            Shown::Pointer | Shown::Table => {
                let mut b = [0; 8];
                let to = r.va.filter(|va| (self.read)(*va, &mut b[..self.ptr as usize])).map(|_| u64::from_le_bytes(b)).filter(|v| *v != 0);
                self.behind(r, to, prefix, depth);
            }
            Shown::Base => {
                if let Type::Named(n) = types.strip(&r.ty).clone() {
                    self.class(&n, r.va, prefix, depth);
                }
            }
            Shown::Group => {
                let inner = of.map(|(h, p)| (h, p)).filter(|(_, p)| !p.inner.is_empty());
                match types.strip(&r.ty).clone() {
                    Type::Array(each, n) => {
                        let inner = inner.map(|(_, p)| p.inner.clone().into());
                        self.many(r, (*each).clone(), n as u64, inner, prefix);
                    }
                    Type::Counted(each, rule) => {
                        let n = of.and_then(|(h, _)| types::count(&rule, &|name| self.number(h, name))).unwrap_or(0).min(COUNTED);
                        self.many(r, (*each).clone(), n, None, prefix);
                    }
                    Type::Named(n) => match (inner, of) {
                        (Some((h, p)), _) => {
                            let way = if p.name.is_empty() { h.way.clone() } else { format!("{}{}.", h.way, p.name).into() };
                            let union = types.get(&n).is_some_and(|d| matches!(d.kind, Kind::Union(_)));
                            self.parts(Host { parts: Parts::Inner(p.inner.clone().into()), way, prefix, base: p.offset, va: r.va, depth, union, locked: h.locked.or(p.locked), ..(**h).clone() });
                        }
                        _ => self.class(&n, r.va, prefix, depth),
                    },
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// What a pointer leads to, which is at `to`.
    fn behind(&mut self, r: Row, to: Option<u64>, prefix: Arc<str>, depth: u8) {
        let types = self.t.types;
        let kind = if r.what == Shown::Table { Leads::Table } else { leads(types, &r.ty) };
        let each = if let Type::Pointer(t) = types.strip(&r.ty) { (**t).clone() } else { Type::Prim(Prim::Void) };
        let mut settled = |key: Key, what| {
            let known = self.t.more.get(&key).copied();
            if known.is_none() {
                self.out.loose.push((key, what, to));
            }
            known
        };
        match kind {
            Leads::Text => {}
            Leads::Raw => {
                let size = settled(r.key.clone(), Loose::Raw).unwrap_or(RAW);
                self.raw(prefix, to, size as u64, depth, Some((r.class.clone(), r.at.clone())), r.locked);
            }
            Leads::Table => {
                let n = settled(beside(&r.key, "()"), Loose::Table).unwrap_or(0).min(TABLE);
                let call = Type::Pointer(Box::new(Type::Function));
                let (each, n) = if n > 0 { (call, n) } else { (if r.what == Shown::Table { call } else { each }, 1) };
                self.push(Block::Many(Arc::new(Many { size: types.size_of(&each), of: Arc::new(Row { key: Key(prefix), ..r }), each, va: to, inner: None }), 0), n);
            }
            Leads::One => {
                let many = Many { size: types.size_of(&each), of: Arc::new(Row { key: Key(prefix), ..r }), each, va: to, inner: None };
                self.elements(Arc::new(many), 0, 1);
            }
            Leads::Class => {
                let Type::Named(name) = types.strip(&each).clone() else { return };
                let again = to.is_some_and(|to| self.around.iter().any(|a| a.0 == to && a.1 == name));
                if !settled(beside(&r.key, &name), Loose::Again(again)).map_or(again, |s| s > 0) {
                    return self.class(&name, to, prefix, depth);
                }
                let row = Row { key: Key(format!("{prefix}=").into()), depth, what: Shown::Again, at: r.at.clone(), offset: 0, va: to, ty: each, bits: None, name: name.clone(), comment: "".into(), locked: Some(ABOVE), from: None, class: r.class };
                let (open, below) = (self.is_open(&row.key), format!("{}/", row.key.0).into());
                self.push(Block::One(Box::new(row)), 1);
                if open {
                    self.class(&name, to, below, depth + 1);
                }
            }
        }
    }

    /// The elements of the array that `r` shows.
    fn many(&mut self, r: Row, each: Type, n: u64, inner: Option<Arc<[Piece]>>, prefix: Arc<str>) {
        // Whoever unfolds more may have the row of the array in mind, or the one that says how many there are.
        let key = Key(format!("{prefix}+").into());
        let most = [&r.key, &key].into_iter().filter_map(|k| self.t.more.get(k)).copied().max().unwrap_or(FIRST).max(FIRST);
        let shown = usize::try_from(n).unwrap_or(usize::MAX).min(most);
        let (depth, class, at, va) = (r.depth + 1, r.class.clone(), r.at.clone(), r.va);
        let many = Many { size: self.t.types.size_of(&each), of: Arc::new(Row { key: Key(prefix), ..r }), each, va, inner };
        self.elements(Arc::new(many), 0, shown);
        let left = n - shown as u64;
        if left > 0 {
            let row = Row { key, depth, what: Shown::More(left as usize), class, at, offset: 0, va: None, ty: Type::Prim(Prim::Void), bits: None, name: "".into(), comment: "".into(), locked: Some(NOTHING), from: None };
            self.push(Block::One(Box::new(row)), 1);
        }
    }

    fn elements(&mut self, m: Arc<Many>, mut from: usize, to: usize) {
        if m.of.depth + 1 >= DEEP {
            return self.limit(&m.of.key.0, m.of.depth + 1);
        }
        let mut open: Vec<usize> = self.open.get(&*m.of.key.0).into_iter().flatten().filter_map(|s| usize::try_from(number(s)?).ok()).filter(|i| *i < to).collect();
        open.sort();
        open.dedup();
        for i in open {
            let r = self.out.element(&m, i);
            if !self.is_open(&r.key) || !r.opens(self.t.types) {
                continue;
            }
            self.push(Block::Many(m.clone(), from), i + 1 - from);
            from = i + 1;
            match (&m.inner, self.t.types.strip(&m.each)) {
                (Some(inner), Type::Named(n)) => {
                    let by = m.size.saturating_mul(i as u64).min(u32::MAX as u64) as u32;
                    let union = self.t.types.get(n).is_some_and(|d| matches!(d.kind, Kind::Union(_)));
                    let locked = m.of.locked;
                    self.parts(Host { class: r.class.clone(), parts: Parts::Inner(inner.clone()), way: format!("{}.", m.of.at.name).into(), prefix: format!("{}/", r.key.0).into(), base: m.of.at.offset, by: (m.of.offset - m.of.at.offset).saturating_add(by), va: r.va, depth: r.depth + 1, union, locked, from: None });
                }
                _ => self.below(r, None),
            }
        }
        self.push(Block::Many(m, from), to - from);
    }

    /// The number in a field of the same class.
    fn number(&self, h: &Host, name: &str) -> Option<u64> {
        let p = h.parts.iter().find(|p| p.name == name && p.what == What::Field)?;
        let mut b = [0; 8];
        let b = b.get_mut(..p.size as usize)?;
        if !(self.read)(h.va?.wrapping_add((p.offset - h.base) as u64), b) {
            return None;
        }
        let v = b.iter().rev().fold(0, |v, b| v << 8 | *b as u64);
        Some(p.bits.map_or(v, |(from, n)| v >> from.min(63) & if n >= 64 { u64::MAX } else { (1 << n) - 1 }))
    }
}

/// The first of `n` for which this holds, if it does for all behind that one as well. Else `n`.
fn first(n: usize, is: impl Fn(usize) -> bool) -> usize {
    let (mut a, mut z) = (0, n);
    while a < z {
        let mid = a + (z - a) / 2;
        if is(mid) { z = mid } else { a = mid + 1 }
    }
    a
}

/// The part of a key for the part number `i`. Where several share a place their names tell them apart.
fn segment(types: &Types, h: &Host, i: usize, at: u32) -> String {
    segment_of(types, &h.parts, h.union, i, at - h.base)
}

fn segment_of(types: &Types, parts: &[Piece], union: bool, i: usize, at: u32) -> String {
    let p = &parts[i];
    let same = |j: usize| parts.get(j).is_some_and(|q| q.offset == p.offset);
    let mut out = format!("{at:X}");
    if union && parts.len() > 1 || p.bits.is_some() || same(i + 1) || i > 0 && same(i - 1) {
        out += ":";
        if p.name.is_empty() || p.name.contains(['/', '>', ':']) { out += &format!("#{i}") } else { out += &p.name }
    }
    if p.what == What::Table || p.what == What::Field && p.bits.is_none() && shown(types, &p.ty) == Shown::Pointer {
        out.push('>');
    }
    out
}

impl Plan {
    /// With those that the filter has taken away.
    pub(super) fn len_all(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }

    pub fn len(&self) -> usize {
        self.left.as_ref().map_or_else(|| self.len_all(), |l| l.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn row(&self, i: usize) -> Row {
        self.any(self.left.as_ref().map_or(i, |l| l[i] as usize))
    }

    /// The block of a row, whether or not the filter leaves it, and the number of the row in it.
    fn block(&self, i: usize) -> (&Block, usize) {
        let b = self.ends.partition_point(|e| *e <= i);
        (&self.blocks[b], i - if b == 0 { 0 } else { self.ends[b - 1] })
    }

    fn any(&self, i: usize) -> Row {
        #[cfg(test)]
        tests::MADE.set(tests::MADE.get() + 1);
        match self.block(i) {
            (Block::One(r), _) => (**r).clone(),
            (Block::Parts(h, from), k) => self.part(h, from + k),
            (Block::Many(m, from), k) => self.element(m, from + k),
            (Block::Bytes(h, i, from, width), k) => {
                let (p, offset) = (&h.parts[*i], from + k as u32 * width);
                Row {
                    key: Key(format!("{}{}", h.prefix, segment(&self.types, h, *i, offset)).into()),
                    depth: h.depth,
                    what: Shown::Unknown,
                    class: h.class.clone(),
                    at: At { offset, len: *width, name: String::new() },
                    offset: offset.saturating_add(h.by),
                    va: h.va.map(|va| va.wrapping_add((offset - h.base) as u64)),
                    ty: match width {
                        1 | 2 | 4 | 8 => Type::Prim(Prim::Hex(*width as u8)),
                        n => Type::Array(Box::new(Type::Prim(Prim::Hex(1))), *n),
                    },
                    bits: None,
                    name: "".into(),
                    comment: if offset == p.offset { p.comment.as_str().into() } else { "".into() },
                    locked: h.locked.or(p.locked),
                    from: h.from.clone(),
                }
            }
        }
    }

    fn part(&self, h: &Host, i: usize) -> Row {
        let p = &h.parts[i];
        let (what, name) = match p.what {
            What::Gap => (Shown::Gap, "padding"),
            What::Base => (Shown::Base, last(&p.ty)),
            What::Table => (Shown::Table, if p.name.is_empty() { "vtable" } else { &*p.name }),
            _ if p.bits.is_some() => (Shown::Bits, &*p.name),
            _ => (shown(&self.types, &p.ty), &*p.name),
        };
        Row {
            key: Key(format!("{}{}", h.prefix, segment(&self.types, h, i, p.offset)).into()),
            depth: h.depth,
            what,
            class: h.class.clone(),
            at: At { offset: p.offset, len: p.size, name: if p.what == What::Field && !p.name.is_empty() { format!("{}{}", h.way, p.name) } else { String::new() } },
            offset: p.offset.saturating_add(h.by),
            va: h.va.map(|va| va.wrapping_add((p.offset - h.base) as u64)),
            ty: p.ty.clone(),
            bits: p.bits,
            name: name.into(),
            comment: p.comment.as_str().into(),
            locked: h.locked.or(p.locked),
            from: None,
        }
    }

    fn element(&self, m: &Many, i: usize) -> Row {
        let what = shown(&self.types, &m.each);
        let by = m.size.saturating_mul(i as u64);
        // Behind a pointer they are at places of their own, in an array at those of the class.
        let within = m.of.what == Shown::Group;
        Row {
            key: Key(format!("{}[{i}]{}", m.of.key.0, if what == Shown::Pointer { ">" } else { "" }).into()),
            depth: m.of.depth + 1,
            what,
            class: m.of.class.clone(),
            at: m.of.at.clone(),
            offset: by.saturating_add(if within { m.of.offset as u64 } else { 0 }).min(u32::MAX as u64) as u32,
            va: m.va.map(|va| va.wrapping_add(by)),
            ty: m.each.clone(),
            bits: None,
            name: format!("[{i}]").into(),
            comment: "".into(),
            locked: if within { m.of.locked.or(Some(ELEMENT)) } else if what == Shown::Call { Some(CALL) } else { m.of.locked.or(Some(BEHIND)) },
            from: None,
        }
    }

    /// Depth, address and size of a row, without making it.
    fn span(&self, i: usize) -> (u8, Option<Range<u64>>) {
        let range = |va: Option<u64>, n: u64| va.map(|va| va..va.saturating_add(n));
        match self.block(i) {
            (Block::One(r), _) => (r.depth, None),
            (Block::Parts(h, from), k) => {
                let p = &h.parts[from + k];
                (h.depth, range(h.va.map(|va| va.wrapping_add((p.offset - h.base) as u64)), p.size as u64).filter(|_| p.what != What::Gap))
            }
            (Block::Bytes(h, _, from, width), k) => (h.depth, range(h.va.map(|va| va.wrapping_add((from - h.base) as u64 + k as u64 * *width as u64)), *width as u64)),
            (Block::Many(m, from), k) => (m.of.depth + 1, range(m.va.map(|va| va.wrapping_add(m.size.saturating_mul((from + k) as u64))), m.size)),
        }
    }

    /// The row of the object itself that has this byte or is the last one before it, whether or not the filter
    /// leaves it.
    pub(super) fn around(&self, offset: u32) -> Option<Row> {
        (0..self.len_all()).filter(|i| self.span(*i).0 == 0).map(|i| self.any(i)).filter(|r| r.offset <= offset).last()
    }

    /// Depth, address and size of what is left.
    pub(super) fn place(&self, i: usize) -> (u8, Option<Range<u64>>) {
        self.span(self.left.as_ref().map_or(i, |l| l[i] as usize))
    }

    /// Leave only rows with these letters in name, type or comment and those that `keep` wants, with all
    /// that they are below.
    pub(super) fn filter(&mut self, text: &str, keep: Option<&dyn Fn(&Range<u64>) -> bool>) {
        self.left = None;
        let text = text.trim().to_lowercase();
        if text.is_empty() && keep.is_none() {
            return;
        }
        let has = |s: &str| s.to_lowercase().contains(&text);
        // Rows that the one looked at is below of, and whether each is in already.
        let mut above: Vec<(u32, u8, bool)> = vec![];
        let mut left = vec![];
        for i in 0..self.len_all() {
            let (depth, range) = self.span(i);
            above.retain(|a| a.1 < depth);
            above.push((i as u32, depth, false));
            if !keep.is_none_or(|keep| range.is_some_and(|r| keep(&r))) {
                continue;
            }
            if !text.is_empty() {
                let r = self.any(i);
                let ty = if r.what == Shown::Gap { String::new() } else { r.written(&self.types) };
                if !(has(&r.name) || has(&ty) || has(&r.comment)) {
                    continue;
                }
            }
            for a in above.iter_mut().filter(|a| !a.2) {
                a.2 = true;
                left.push(a.0);
            }
        }
        self.left = Some(left.into());
    }

    /// What the filter has left, to be used again for the same rows.
    pub(super) fn left(&self) -> Option<Arc<[u32]>> {
        self.left.clone()
    }
    pub(super) fn leave(&mut self, left: Arc<[u32]>) {
        self.left = Some(left);
    }

    /// Where all rows are, also those that the filter has taken away. Those that follow each other are one.
    pub(super) fn places(&self) -> Vec<Range<u64>> {
        let mut out: Vec<Range<u64>> = vec![];
        let mut start = 0;
        for (b, end) in self.blocks.iter().zip(&self.ends) {
            let mut add = |r: Option<Range<u64>>| match (out.last_mut(), r) {
                (Some(l), Some(r)) if l.end == r.start => l.end = r.end,
                (_, r) => out.extend(r),
            };
            match b {
                Block::Parts(..) => (start..*end).for_each(|i| add(self.span(i).1)),
                // The first and the last say where the others are.
                _ => add(self.span(start).1.zip(self.span(end - 1).1).map(|(a, b)| a.start..b.end)),
            }
            start = *end;
        }
        out
    }

    /// The same for the same rows of the same text, wherever they are in memory.
    pub(super) fn stamp(&self) -> u64 {
        let mut h = DefaultHasher::new();
        for (b, end) in self.blocks.iter().zip(&self.ends) {
            end.hash(&mut h);
            match b {
                Block::One(r) => (&r.key, r.what).hash(&mut h),
                Block::Parts(p, i) => (&p.prefix, &p.class, i, p.parts.len()).hash(&mut h),
                Block::Bytes(p, i, at, width) => (&p.prefix, i, at, width).hash(&mut h),
                Block::Many(m, i) => (&m.of.key, i).hash(&mut h),
            }
        }
        h.finish()
    }

    /// The blocks straight below a prefix. Who has selected thousands of rows asks for as many keys at once.
    fn below(&self, prefix: &str) -> Option<&Below> {
        let index = self.index.get_or_init(|| {
            let mut index: HashMap<Arc<str>, Below> = HashMap::new();
            // Those of one structure follow each other, and need not be looked up each time.
            let mut last: Option<(Arc<str>, Below)> = None;
            for (n, b) in self.blocks.iter().enumerate() {
                let own = match b {
                    Block::One(r) => split(&r.key.0).0.into(),
                    Block::Parts(h, _) | Block::Bytes(h, ..) => h.prefix.clone(),
                    Block::Many(m, _) => m.of.key.0.clone(),
                };
                if last.as_ref().is_none_or(|l| !Arc::ptr_eq(&l.0, &own)) {
                    index.extend(last.take());
                    last = index.remove_entry(&own).or_else(|| Some((own, Below::default())));
                }
                let below = &mut last.as_mut().unwrap().1;
                let range = self.range(n);
                let Some(ends) = Self::numbered(b, 0).zip(Self::numbered(b, range.len() - 1)).filter(|_| !matches!(b, Block::One(_))) else {
                    below.single.push(n);
                    continue;
                };
                below.mixed |= matches!(b, Block::Parts(h, _) if h.union) || below.blocks.last().is_some_and(|l| l.1.1 > ends.0);
                below.blocks.push((n, ends));
            }
            index.extend(last);
            index
        });
        index.get(prefix)
    }

    /// The rows of a block, among all of them.
    fn range(&self, block: usize) -> Range<usize> {
        block.checked_sub(1).map_or(0, |b| self.ends[b])..self.ends[block]
    }

    /// The number in the key of a row in a block.
    fn numbered(b: &Block, k: usize) -> Option<u64> {
        match b {
            Block::One(r) => number(split(&r.key.0).1),
            Block::Parts(h, from) => h.parts.get(from + k).map(|p| (p.offset - h.base) as u64),
            Block::Bytes(h, _, from, width) => Some((from - h.base) as u64 + k as u64 * *width as u64),
            Block::Many(_, from) => Some((from + k) as u64),
        }
    }

    /// The number of a row among those that are left.
    fn index(&self, i: usize) -> Option<usize> {
        self.left.as_ref().map_or(Some(i), |l| l.binary_search(&(i as u32)).ok())
    }

    pub fn find(&self, k: &Key) -> Option<usize> {
        self.index(self.whole(k)?)
    }

    /// Whether there is such a row, if only the filter has taken it away.
    pub(super) fn has(&self, k: &Key) -> bool {
        self.whole(k).is_some()
    }

    /// The number of a row among all of them.
    fn whole(&self, k: &Key) -> Option<usize> {
        let (prefix, seg) = split(&k.0);
        let below = self.below(prefix)?;
        if let Some(n) = below.single.iter().find(|n| matches!(&self.blocks[**n], Block::One(r) if r.key == *k)) {
            return Some(self.range(*n).start);
        }
        let n = number(seg)?;
        if below.mixed {
            return below.keys(self).get(k).copied();
        }
        let from = below.blocks.partition_point(|b| b.1.1 < n);
        for (b, _) in below.blocks[from..].iter().take_while(|b| b.1.0 <= n) {
            let (range, at) = (self.range(*b), |i: usize| Self::numbered(&self.blocks[*b], i).unwrap_or(0));
            // Several may have the same place, such as bits.
            let from = first(range.len(), |i| at(i) >= n);
            if let Some(i) = (from..range.len()).take_while(|i| at(*i) == n).map(|i| range.start + i).find(|i| self.any(*i).key == *k) {
                return Some(i);
            }
        }
        None
    }

    /// The row that stands where one with this key was: what is there now, whatever it is by now, else the
    /// last one before it, else what it was below. The filter may have taken it away.
    pub(super) fn nearest(&self, k: &Key) -> Option<Key> {
        self.closest(k).map(|i| self.any(i).key)
    }

    /// The row that is there now at the very place where one with this key was.
    pub(super) fn instead(&self, k: &Key) -> Option<Key> {
        if self.has(k) {
            return Some(k.clone());
        }
        let place = |k: &Key| (split(&k.0).0.to_string(), number(split(&k.0).1));
        self.nearest(k).filter(|n| place(n) == place(k))
    }

    fn closest(&self, k: &Key) -> Option<usize> {
        if let Some(i) = self.whole(k) {
            return Some(i);
        }
        let (prefix, seg) = split(&k.0);
        // The first one at the last place that is not behind it, else the first one.
        let near = self.below(prefix).filter(|b| !b.blocks.is_empty()).map(|below| {
            let n = number(seg).unwrap_or(0);
            if below.mixed {
                let places = below.places(self);
                return places.partition_point(|p| p.0 <= n).checked_sub(1).map_or(self.range(below.blocks[0].0).start, |i| places[i].1);
            }
            let Some(mut b) = below.blocks.partition_point(|b| b.1.0 <= n).checked_sub(1) else { return self.range(below.blocks[0].0).start };
            let at = |b: usize, i: usize| Self::numbered(&self.blocks[below.blocks[b].0], i).unwrap_or(0);
            let len = |b: usize| self.range(below.blocks[b].0).len();
            let place = at(b, first(len(b), |i| at(b, i) > n).saturating_sub(1));
            while b > 0 && below.blocks[b - 1].1.1 == place {
                b -= 1;
            }
            self.range(below.blocks[b].0).start + first(len(b), |i| at(b, i) >= place)
        });
        near.or_else(|| self.closest(&Key(prefix.strip_suffix('/')?.into()))).or((self.len_all() > 0).then_some(0))
    }
}

impl Below {
    fn rows(&self, p: &Plan) -> impl Iterator<Item = (u64, usize)> {
        self.blocks.iter().flat_map(|(b, _)| p.range(*b).enumerate().map(|(k, i)| (Plan::numbered(&p.blocks[*b], k).unwrap_or(0), i)))
    }
    fn keys(&self, p: &Plan) -> &HashMap<Key, usize> {
        // The first one of those with the same key.
        self.keys.get_or_init(|| self.rows(p).collect::<Vec<_>>().into_iter().rev().map(|(_, i)| (p.any(i).key, i)).collect())
    }
    fn places(&self, p: &Plan) -> &[(u64, usize)] {
        self.places.get_or_init(|| {
            let mut all: Vec<_> = self.rows(p).collect();
            all.sort_unstable();
            all.dedup_by_key(|p| p.0);
            all
        })
    }
}

/// Every part of a class by its place, its whole name and what `segment` makes of it, with those that are written
/// out in it.
fn segments(types: &Types, parts: &[Piece], union: bool, base: u32, way: &str, out: &mut Vec<(u32, String, String)>) {
    for (i, p) in parts.iter().enumerate() {
        let name = if p.what == What::Field && !p.name.is_empty() { format!("{way}{}", p.name) } else { String::new() };
        out.push((p.offset, name.clone(), segment_of(types, parts, union, i, p.offset - base)));
        if !p.inner.is_empty() {
            let mut ty = types.strip(&p.ty);
            while let Type::Array(each, _) = ty {
                ty = types.strip(each);
            }
            let union = matches!(ty, Type::Named(n) if types.get(n).is_some_and(|d| matches!(d.kind, Kind::Union(_))));
            let way = if name.is_empty() { way.to_string() } else { format!("{name}.") };
            segments(types, &p.inner, union, p.offset, &way, out);
        }
    }
}

/// Whether the user is at a row that has a name in its key, or has unfolded one.
pub(super) fn named(s: &Pane) -> bool {
    let has = |k: &Key| k.0.contains(':');
    s.focus.iter().chain(&s.anchor).chain(&s.selected).chain(&s.open).chain(s.more.keys()).chain(s.widths.keys()).any(has)
}

/// What shares its place with others has its name in the key, and may have got another one, or another type. The
/// keyboard stays with it, and so does all else that is kept by its key. The rows are still those of before.
pub(super) fn follow(s: &mut Pane, was: &Yours, is: &Yours, object: Option<&Object>) {
    let plan = s.rows.plan.clone();
    let list = |y: &Yours, class: &str| {
        let mut out = vec![];
        let c = y.class(class).ok()?;
        segments(y.types(), &c.pieces, c.union, 0, "", &mut out);
        Some(out)
    };
    // Each class once: which one is meant by a place, a name and what is in the key, and which one is called so by
    // now, since thousands of rows may be selected.
    type Parts = (HashMap<(u32, String, String), usize>, HashMap<(u32, String), usize>, Vec<(u32, String, String)>);
    let mut known: HashMap<Arc<str>, Option<Parts>> = HashMap::new();
    let mut other = |k: &Key, seg: &str| {
        let row = plan.any(plan.whole(k)?);
        let (was, names, is) = known.entry(row.class.clone()).or_insert_with(|| {
            let (was, is) = (list(was, &row.class)?, list(is, &row.class)?);
            // The first one of those that are alike.
            let names = is.iter().enumerate().rev().filter(|(_, p)| !p.1.is_empty()).map(|(i, p)| ((p.0, p.1.clone()), i)).collect();
            // A place that is not there any more, or not the same, is that of none.
            let many = was.len() == is.len();
            let was = was.into_iter().enumerate().rev().map(|(i, p)| (p, if many { i } else { usize::MAX })).collect();
            Some((was, names, is))
        }).as_ref()?;
        let i = *was.get(&(row.at.offset, row.at.name.to_string(), seg.to_string()))?;
        let same = names.get(&(row.at.offset, row.at.name.to_string())).map(|i| &is[*i]);
        // As many as before, so it is the one at the same place among them.
        same.or_else(|| is.get(i).filter(|p| p.0 == row.at.offset)).map(|p| p.2.clone())
    };
    let mut now = |k: &Key| {
        if !k.0.contains(':') {
            return k.clone();
        }
        let mut end = 0;
        let all = k.0.split('/').map(|seg| {
            let from = end;
            end = from + seg.len() + 1;
            seg.contains(':').then(|| other(&Key(k.0[..end - 1].into()), seg)).flatten().unwrap_or_else(|| seg.to_string())
        });
        Key(all.collect::<Vec<_>>().join("/").into())
    };
    for k in [&mut s.focus, &mut s.anchor].into_iter().flatten() {
        *k = now(k);
    }
    s.selected = s.selected.iter().map(&mut now).collect();
    s.open = s.open.iter().map(&mut now).collect();
    s.more = s.more.iter().map(|(k, n)| (now(k), *n)).collect();
    s.widths = s.widths.iter().map(|(k, w)| (now(k), *w)).collect();
    if let Some(e) = &mut s.editing {
        e.cell.key = now(&e.cell.key);
    }
    if let Some(w) = s.who.as_mut().filter(|w| object.is_some_and(|o| o.at == w.object)) {
        w.key = now(&w.key);
    }
}

/// Unfold a row, or fold it. For the one that says how many more there are, show the next ones.
pub fn flip(s: &mut Pane, r: &Row) {
    if let Shown::More(_) = r.what {
        *s.more.entry(Key(r.key.0.trim_end_matches("/+").into())).or_insert(FIRST) += STEP;
    } else if !s.open.remove(&r.key) {
        s.open.insert(r.key.clone());
    } else if matches!(r.what, Shown::Pointer | Shown::Table) {
        // What it leads to is looked at anew when it is unfolded the next time.
        let own = beside(&r.key, "");
        s.more.retain(|k, _| *k != r.key && !k.0.starts_with(&*own.0));
    }
}

/// What the head is to show next.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Wants {
    /// The keyboard in the filter.
    Filter,
    /// The object of the open tab, and no longer the field for another one.
    Object,
    /// The field for another one, which is to be of this class.
    Place(String),
}

/// What is kept of the rows from frame to frame.
#[derive(Default)]
pub struct Cache {
    /// The rows as they were drawn last, for whoever moves among them.
    pub plan: Arc<Plan>,
    /// Of which document, tab and object they are.
    pub(super) of: Option<(u64, usize, String)>,
    /// How many of them fit on screen.
    pub page: usize,
    /// Every way to read unknown bytes, in columns of their own.
    pub all: bool,
    /// Without the addresses.
    pub bare: bool,
    pub wants: Option<Wants>,
    /// What the keys and the pointer asked for, to be carried out before the next frame is drawn.
    pub(super) todo: Vec<Do>,
    pub(super) draw: draw::State,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    thread_local! {
        /// Rows that were made.
        pub static MADE: Cell<usize> = const { Cell::new(0) };
    }

    const SOURCE: &str = "struct Item {\n    int id;\n    float weight; // in kilos\n};\nunion Either {\n    int whole;\n    short half;\n};\nstruct Player {\n    int id;\n    Player *next;\n    Item bag[300];\n    uint8_t unknown_970[0x28];\n    void *raw;\n    const char *name;\n    int a : 3;\n    int b : 5;\n    Either either;\n    struct {\n        int x;\n        int y;\n    } pos;\n    void (*call)();\n    void **table;\n};\n";

    #[derive(Default)]
    struct Set {
        open: HashSet<Key>,
        more: HashMap<Key, usize>,
        widths: HashMap<Key, u8>,
        memory: HashMap<u64, u64>,
    }

    fn key(k: &str) -> Key {
        Key(k.into())
    }

    impl Set {
        fn open(mut self, keys: &[&str]) -> Self {
            self.open.extend(keys.iter().map(|k| key(k)));
            self
        }
        fn plan_of(&self, source: &str, root: Root) -> Plan {
            let y = Yours::read(source, &Types::default(), 8);
            assert!(y.problems().is_empty(), "{:?}", y.problems());
            let class = |n: &str| y.class(n).ok();
            let read = |va: u64, out: &mut [u8]| self.memory.get(&va).map(|v| out.copy_from_slice(&v.to_le_bytes()[..out.len()])).is_some();
            plan(&Tree { types: y.types(), class: &class, open: &self.open, more: &self.more, widths: &self.widths }, root, &read)
        }
        fn plan(&self) -> Plan {
            self.plan_of(SOURCE, player(Some(0x1000)))
        }
    }

    fn player(va: Option<u64>) -> Root {
        Root::Class { name: "Player".into(), va }
    }

    fn all(p: &Plan) -> Vec<Row> {
        (0..p.len()).map(|i| p.row(i)).collect()
    }

    fn keys(p: &Plan) -> Vec<String> {
        all(p).iter().map(|r| r.key.0.to_string()).collect()
    }

    #[test]
    fn each_part_of_a_class_is_a_row() {
        let p = Set::default().plan();
        let rows = all(&p);
        let what: Vec<_> = rows.iter().map(|r| (&*r.key.0, r.what, &*r.name)).collect();
        assert_eq!(what[..4], [("0", Shown::Field, "id"), ("4", Shown::Gap, "padding"), ("8>", Shown::Pointer, "next"), ("10", Shown::Group, "bag")]);
        // Unknown bytes in rows as wide as a pointer.
        let unknown: Vec<_> = rows.iter().filter(|r| r.what == Shown::Unknown).collect();
        assert_eq!(unknown.iter().map(|r| (r.offset, r.at.len, r.va)).collect::<Vec<_>>(), (0..5).map(|i| (0x970 + i * 8, 8, Some(0x1970 + i as u64 * 8))).collect::<Vec<_>>());
        let of = |k: &str| rows.iter().find(|r| r.key == key(k)).unwrap_or_else(|| panic!("{k} in {:?}", keys(&p)));
        assert_eq!((of("998>").what, of("9A0>").what), (Shown::Pointer, Shown::Pointer));
        assert_eq!((of("9A8:a").bits, of("9A8:b").bits), (Some((0, 3)), Some((3, 5))), "a name tells apart what shares a place");
        assert_eq!((of("9B0").what, of("9B8").what, of("9C0>").what), (Shown::Group, Shown::Call, Shown::Pointer));
        assert!(!of("9A0>").opens(&p.types), "the text is all there is to see");
        // Each is found again by its key.
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(p.find(&r.key), Some(i), "{:?}", r.key);
        }
        assert_eq!(p.find(&key("5")), None);
    }

    #[test]
    fn what_is_open_has_its_rows_below_it() {
        let set = Set { memory: [(0x1008, 0x5000)].into(), ..Default::default() }.open(&["8>", "10", "10/[2]", "9AC", "9B0"]);
        let p = set.plan();
        let k = keys(&p);
        let from = k.iter().position(|k| k == "8>/0").unwrap();
        assert_eq!(&k[from..from + 3], ["8>/0", "8>/4", "8>/8>"]);
        assert_eq!(p.row(from).va, Some(0x5000));
        let items = k.iter().position(|k| k == "10/[0]").unwrap();
        assert_eq!(&k[items..items + 6], ["10/[0]", "10/[1]", "10/[2]", "10/[2]/0", "10/[2]/4", "10/[3]"]);
        let weight = p.row(items + 4);
        assert_eq!((&*weight.class, weight.at.offset, weight.va, &*weight.comment, weight.depth), ("Item", 4, Some(0x1010 + 2 * 8 + 4), "in kilos", 2));
        // The first hundred, and one that says how many more there are.
        let more = p.find(&key("10/+")).unwrap();
        assert_eq!((more, p.row(more).what), (p.find(&key("10/[99]")).unwrap() + 1, Shown::More(200)));
        // Members of a union, and those of a structure that is written out in the class.
        assert!(p.find(&key("9AC/0:half")).is_some(), "{k:?}");
        let y = p.row(p.find(&key("9B0/4")).unwrap());
        assert_eq!((&*y.class, y.at.offset, &*y.at.name, y.va), ("Player", 0x9B4, "pos.y", Some(0x19B4)));
        for (i, r) in all(&p).iter().enumerate() {
            assert_eq!(p.find(&r.key), Some(i), "{:?}", r.key);
        }
    }

    /// Every row that has its number, straight below what a key is below of.
    fn siblings(p: &Plan, k: &Key) -> Vec<(u64, usize)> {
        let prefix = split(&k.0).0;
        (0..p.len_all()).filter_map(|i| Some(p.any(i).key).filter(|r| split(&r.0).0 == prefix).and_then(|r| Some((number(split(&r.0).1)?, i)))).collect()
    }

    /// The same as `Plan::closest`, by looking at every row.
    fn slowly(p: &Plan, k: &Key) -> usize {
        if let Some(i) = (0..p.len_all()).find(|i| p.any(*i).key == *k) {
            return i;
        }
        let (n, all) = (number(split(&k.0).1).unwrap_or(0), siblings(p, k));
        let before = all.iter().filter(|a| a.0 <= n).max_by_key(|a| (a.0, std::cmp::Reverse(a.1)));
        before.or(all.first()).map_or_else(|| split(&k.0).0.strip_suffix('/').map_or(0, |up| slowly(p, &key(up))), |a| a.1)
    }

    #[test]
    fn a_row_is_found_as_if_all_were_looked_at() {
        const MORE: &str = "union Wide {\n    int whole;\n    BYTE unknown_0[16];\n    struct {\n        short low;\n        short high;\n    };\n    Player *one;\n    int z : 5;\n};\nstruct Loose {\n    BYTE unknown_0[0x30];\n    unsigned a : 3;\n    unsigned b : 5;\n    Wide wide;\n    BYTE unknown_48[5];\n    Item two[2];\n    char empty[0];\n    int last;\n};\n";
        let source = format!("{SOURCE}{MORE}");
        let memory: HashMap<u64, u64> = [(0x1008, 0x5000), (0x1998, 0x6000), (0x19C0, 0x7000)].into();
        let player_open = ["8>", "8>/8>", "10", "10/[2]", "10/[250]", "998>", "9AC", "9B0", "9C0>"];
        let open = ["30", "38", "38/0", "38/0:#2", "38/0:one>", "50", "50/[1]"];
        for (root, open) in [("Player", &player_open[..]), ("Player", &[]), ("Loose", &open[..]), ("Loose", &[]), ("Wide", &["0:#2", "0:one>"])] {
            let set = Set { memory: memory.clone(), widths: [(key("10"), 4), (key("8"), 1), (key("978"), 2)].into(), ..Default::default() }.open(open);
            let mut p = set.plan_of(&source, Root::Class { name: root.into(), va: Some(0x1000) });
            let known = all(&p).into_iter().map(|r| r.key).collect::<Vec<_>>();
            let mut asked: HashSet<Key> = known.iter().cloned().collect();
            for k in &known {
                let (prefix, seg) = split(&k.0);
                let n = number(seg).unwrap_or(0);
                asked.extend([n + 1, n.saturating_sub(1), n + 0x1000].into_iter().flat_map(|n| [format!("{prefix}{n:X}"), format!("{prefix}{n:X}>"), format!("{prefix}{n:X}:x"), format!("{prefix}[{n}]")]).map(|k| key(&k)));
                asked.extend(["~", "/5", "/[7]", "/3/4"].map(|t| key(&format!("{}{t}", k.0))));
            }
            assert!(asked.len() > 100);
            for k in &asked {
                assert_eq!(p.whole(k), known.iter().position(|x| x == k), "{k:?} of {root}");
                assert_eq!(p.closest(k), Some(slowly(&p, k)), "{k:?} of {root} in {known:?}");
            }
            // Those that the filter leaves are counted by themselves.
            p.leave((0..known.len() as u32).step_by(3).collect());
            assert!(known.iter().enumerate().all(|(i, k)| p.find(k) == i.is_multiple_of(3).then_some(i / 3)));
        }
    }

    /// Thousands of rows may be selected, and each is looked for whenever the rows change.
    #[test]
    fn many_rows_are_found_at_once() {
        let source = |n: usize, what: &str| format!("{what} Many {{\n{}}};\n", (0..n).map(|i| format!("    BYTE unknown_{:X}[4];\n    int field_{i};\n", i * 8)).collect::<String>());
        for what in ["struct", "union"] {
            let n = 8000;
            let p = Set::default().plan_of(&source(n, what), Root::Class { name: "Many".into(), va: None });
            assert!(p.len() >= 2 * n);
            let all: Vec<Key> = (0..p.len()).map(|i| p.row(i).key).collect();
            let (start, made) = (std::time::Instant::now(), MADE.get());
            for (i, k) in all.iter().enumerate() {
                assert_eq!(p.find(k), Some(i));
                // It is another one there by now, or there is none.
                p.instead(&key(&format!("{}:x", k.0)));
            }
            println!("{what}: {:?} and {} rows made", start.elapsed(), MADE.get() - made);
            assert!(MADE.get() - made <= 6 * all.len(), "{} for {}", MADE.get() - made, all.len());
        }
    }

    #[test]
    fn rows_do_not_depend_on_what_is_in_memory() {
        let mut set = Set::default().open(&["8>", "998>", "9C0>"]);
        let all_keys = |set: &Set| keys(&set.plan());
        let nowhere = all_keys(&set);
        assert!(all(&set.plan()).iter().filter(|r| r.key.0.contains("8>/")).all(|r| r.va.is_none()));
        for to in [0u64, 1, 0x5000, u64::MAX] {
            set.memory = [(0x1008, to), (0x1998, to), (0x19C0, to)].into();
            assert_eq!(all_keys(&set), nowhere, "{to:X}");
        }
        // How many bytes and functions there are is settled once, and then stays.
        let loose = set.plan().loose;
        assert_eq!(loose.iter().map(|l| (&*l.0.0, l.1)).collect::<Vec<_>>(), [("8>/~Player", Loose::Again(false)), ("998>", Loose::Raw), ("9C0>/~()", Loose::Table)]);
        set.more = [(key("998>"), 0x20), (key("8>/~Player"), 0), (key("9C0>/~()"), 3)].into();
        let p = set.plan();
        assert!(p.loose.is_empty());
        let raw: Vec<_> = all(&p).into_iter().filter(|r| r.key.0.starts_with("998>/")).collect();
        assert_eq!(raw.len(), 4);
        assert_eq!((&*raw[1].class, raw[1].at.offset, raw[1].from.as_ref().map(|f| (&*f.0, f.1.offset))), ("", 8, Some(("Player", 0x998))));
        assert_eq!(all(&p).iter().filter(|r| r.key.0.starts_with("9C0>/") && r.what == Shown::Call).count(), 3);
    }

    #[test]
    fn a_ring_ends_where_it_began() {
        let mut set = Set { memory: [(0x1008, 0x1000)].into(), ..Default::default() }.open(&["8>"]);
        assert_eq!(set.plan().loose, [(key("8>/~Player"), Loose::Again(true), Some(0x1000))]);
        set.more.insert(key("8>/~Player"), 1);
        let p = set.plan();
        let again = p.row(p.find(&key("8>/=")).unwrap());
        assert_eq!((again.what, again.va, p.find(&key("8>/0"))), (Shown::Again, Some(0x1000), None));
        // Whoever wants to see it once more can.
        assert!(set.open(&["8>/="]).plan().find(&key("8>/=/0")).is_some());
        // And without an end there is one all the same.
        let mut way = String::new();
        let mut set = Set { memory: [(0x1008, 0x1000)].into(), ..Default::default() };
        for _ in 0..80 {
            way += if way.is_empty() { "8>" } else { "/8>" };
            set.open.insert(key(&way));
            set.more.insert(beside(&key(&way), "Player"), 0);
        }
        let p = set.plan();
        assert!(all(&p).iter().any(|r| r.what == Shown::Full) && all(&p).iter().all(|r| r.depth <= DEEP));
    }

    #[test]
    fn a_width_that_was_chosen_is_that_of_one_row() {
        let mut set = Set::default();
        set.widths = [(key("978"), 2), (key("980"), 4)].into();
        let p = set.plan();
        let rows: Vec<_> = all(&p).iter().filter(|r| r.what == Shown::Unknown).map(|r| (r.offset, r.at.len)).collect();
        assert_eq!(rows, [(0x970, 8), (0x978, 2), (0x97A, 2), (0x97C, 4), (0x980, 4), (0x984, 4), (0x988, 8), (0x990, 8)]);
        for (i, r) in all(&p).iter().enumerate() {
            assert_eq!(p.find(&r.key), Some(i), "{:?}", r.key);
        }
    }

    #[test]
    fn only_rows_that_are_seen_are_made() {
        let source = "struct Big {\n    int first;\n    uint8_t unknown_4[0x180000];\n    int last;\n};\n";
        let set = Set::default();
        MADE.set(0);
        let p = set.plan_of(source, Root::Class { name: "Big".into(), va: Some(0x10_0000) });
        assert!(p.len() > 190_000, "{}", p.len());
        let far = p.row(150_000);
        assert_eq!(far.va, Some(0x10_0000 + far.offset as u64));
        assert!(p.find(&far.key) == Some(150_000) && MADE.get() < 10, "{} rows were made", MADE.get());
        // There is an end to them.
        let p = set.plan_of("", Root::Raw { va: 0, size: 0x100_0000 });
        assert_eq!((p.len(), p.row(p.len() - 1).what), (MOST + 1, Shown::Full));
    }

    #[test]
    fn a_filter_keeps_what_is_around() {
        let set = Set::default().open(&["10", "9B0"]);
        let mut p = set.plan();
        p.filter("KILOS", None);
        assert_eq!(keys(&p), Vec::<String>::new(), "the items are closed");
        let set = set.open(&["10/[1]"]);
        let mut p = set.plan();
        p.filter("kilos", None);
        assert_eq!(keys(&p), ["10", "10/[1]", "10/[1]/4"]);
        assert_eq!((p.find(&key("10/[1]")), p.find(&key("0"))), (Some(1), None));
        p.filter("player", None);
        assert_eq!(keys(&p), ["8>"], "also by the type");
        // What changed, by where it is.
        p.filter("", Some(&|r| r.contains(&0x19B4)));
        assert_eq!(keys(&p), ["9B0", "9B0/4"]);
        p.filter("", None);
        assert_eq!(p.len(), set.plan().len());
    }

    #[test]
    fn focus_stays_where_it_was() {
        let p = Set::default().plan();
        let near = |k: &str| p.nearest(&key(k)).map(|k| k.0.to_string());
        assert_eq!(near("8>").as_deref(), Some("8>"));
        // It is a pointer now, or none any more.
        assert_eq!((near("8").as_deref(), near("970>").as_deref()), (Some("8>"), Some("970")));
        // Covered by the one before it, and closed since.
        assert_eq!((near("974").as_deref(), near("8>/18").as_deref()), (Some("970"), Some("8>")));
        assert_eq!(Plan::default().nearest(&key("8")), None);
        assert_eq!([p.instead(&key("8")), p.instead(&key("974")), p.instead(&key("8>/18"))], [Some(key("8>")), None, None]);
        // What the filter has taken away is still there.
        let mut p = p;
        p.filter("either", None);
        assert_eq!((p.find(&key("8>")), p.has(&key("8>")), p.nearest(&key("8"))), (None, true, Some(key("8>"))));
    }

    /// What was settled of a pointer is of no use once it is one to something else.
    #[test]
    fn another_type_is_settled_anew() {
        let root = || Root::Class { name: "Holder".into(), va: Some(0x1000) };
        let source = |ty: &str| format!("struct Item {{\n    int id;\n    int count;\n}};\nstruct Holder {{\n    {ty} *it;\n}};\n");
        let mut set = Set { memory: [(0x1000, 0x5000)].into(), ..Default::default() }.open(&["0>"]);
        for (ty, n, below) in [("void", 0x20, "0>/0"), ("Item", 0, "0>/4"), ("void *", 3, "0>/[2]"), ("void", 0x20, "0>/18"), ("Holder", 1, "0>/="), ("Item", 0, "0>/4")] {
            let known = set.more.len();
            let p = set.plan_of(&source(ty), root());
            if let Some((k, ..)) = p.loose.first() {
                set.more.insert(k.clone(), n);
            }
            let p = set.plan_of(&source(ty), root());
            assert!(p.loose.is_empty() && p.find(&key(below)).is_some(), "{ty}: {:?} with {:?}", keys(&p), set.more);
            assert!(set.more.len() <= known + 1);
        }
        // Folded, all of it is forgotten, and nothing of the others.
        let mut s = Pane { open: set.open.clone(), more: set.more.clone(), ..Default::default() };
        s.more.insert(key("0>/8>/~Item"), 0);
        s.more.insert(key("0"), 100);
        flip(&mut s, &set.plan_of(&source("Item"), root()).row(0));
        let mut left: Vec<_> = s.more.keys().map(|k| k.0.to_string()).collect();
        left.sort();
        assert_eq!(left, ["0", "0>/8>/~Item"]);
    }

    #[test]
    fn places_are_those_of_all_rows() {
        let set = Set { memory: [(0x1008, 0x5000), (0x1998, 0x9000)].into(), ..Default::default() }.open(&["8>", "10", "10/[2]", "998>", "9B0"]);
        let p = set.plan();
        let mut each: Vec<u64> = (0..p.len()).filter_map(|i| p.place(i).1).flatten().collect();
        let mut all: Vec<u64> = p.places().into_iter().flatten().collect();
        each.sort();
        each.dedup();
        all.sort();
        all.dedup();
        assert!(all == each && p.places().len() < 20, "{:X?}", p.places());
    }

    #[test]
    fn what_windows_has_is_there_to_look_at() {
        let field = |name: &str, ty, offset| Field { name: name.into(), ty, offset, bits: None };
        let mut lib = types::TypeLib::new("Windows", 8);
        lib.insert(Def { name: "LINK".into(), kind: Kind::Struct(vec![field("Next", Type::Pointer(Box::new(Type::Named("LINK".into()))), 0), field("Id", Type::Prim(Prim::Int(4, false)), 8)]), size: 16, align: 8 });
        let types = Types { libs: vec![Arc::new(lib)] };
        let c = of_def(&types, "LINK", THEIRS).unwrap();
        assert_eq!(c.pieces.iter().map(|p| (p.what, p.offset, p.size)).collect::<Vec<_>>(), [(What::Field, 0, 8), (What::Field, 8, 4), (What::Gap, 12, 4)]);
        let t = Tree { types: &types, class: &|_| None, open: &HashSet::new(), more: &HashMap::new(), widths: &HashMap::new() };
        let p = plan(&t, Root::Class { name: "LINK".into(), va: None }, &|_, _| false);
        assert!(all(&p).iter().all(|r| r.locked == Some(THEIRS) && r.va.is_none()) && p.len() == 3);
    }

    #[test]
    fn a_length_that_stands_in_the_object() {
        let field = |name: &str, ty, offset| Field { name: name.into(), ty, offset, bits: None };
        let int = Type::Prim(Prim::Int(4, false));
        let mut lib = types::TypeLib::new("Windows", 8);
        lib.insert(Def { name: "LIST".into(), kind: Kind::Struct(vec![field("Count", int.clone(), 0), field("Items", Type::Counted(Box::new(int), "Count".into()), 4)]), size: 4, align: 4 });
        let types = Types { libs: vec![Arc::new(lib)] };
        let open = [key("4")].into();
        let rows = |n: u32| {
            let t = Tree { types: &types, class: &|_| None, open: &open, more: &[(key("4"), 5000)].into(), widths: &HashMap::new() };
            let read = |va: u64, out: &mut [u8]| {
                out.copy_from_slice(&n.to_le_bytes()[..out.len()]);
                va == 0x100
            };
            plan(&t, Root::Class { name: "LIST".into(), va: Some(0x100) }, &read).len()
        };
        assert_eq!((rows(0), rows(3), rows(u32::MAX)), (2, 5, 1002));
    }
}
