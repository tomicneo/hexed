//! What the values of a program hold, as the program means them: the letters of a string, the elements
//! of a vector, what a shared pointer leads to.
//!
//! Containers are known by the names of their members in the PDB and not by where these lie, so one
//! version of a library is as good as another. Memory can be torn, freed or not written yet: what makes
//! no sense is said to be so, and `Holds::stored` always has the fields as they are.
use crate::{core::inspect, re::types::{Def, Kind, Prim, Type, Types, read}};
use std::collections::HashSet;

/// Letters of a text that are read.
const LETTERS: u64 = 1000;
/// Parts of a list or tree that are visited.
const NODES: usize = 10_000;
/// No program holds more.
const HUGE: u64 = 1 << 40;

/// A value of the program.
#[derive(Clone, PartialEq, Debug)]
pub struct Thing {
    pub ty: Type,
    /// `None` for each byte that nobody knows. Empty for what is read from `at` when it is needed.
    pub bytes: Vec<Option<u8>>,
    /// Its address, if it has one.
    pub at: Option<u64>,
    /// First bit and width, for bitfields.
    pub bits: Option<(u8, u8)>,
}

/// Something in a value: a field, an element, the value of a key.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub name: String,
    pub thing: Thing,
}

/// Some of the rows of a value, and how many it has in all.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Rows {
    pub list: Vec<Row>,
    pub count: u64,
}

/// What a value is.
enum Held {
    /// Letters with so many bytes each.
    Text { from: Letters, len: u64, unit: u8 },
    /// One after the other in memory.
    Array { at: u64, len: u64, each: Type },
    /// Bits, for `vector<bool>`.
    Bits { at: u64, len: u64 },
    /// Each somewhere else, as far as they were visited. `pairs` have a key and a value.
    Nodes { all: Vec<Thing>, len: u64, pairs: bool },
    /// One with a name such as `Ok`, or none for `Option` and the like.
    Variant { name: Option<String>, inner: Option<Thing> },
    Tuple(Vec<Thing>),
    /// A pointer: null, or where it leads.
    To(Option<Thing>),
    /// The members are there, but what they hold makes no sense.
    Torn(&'static str),
}

enum Letters {
    At(u64),
    Here(Vec<u8>),
}

/// Reads values. `read` fills all of a piece of memory or says no.
#[derive(Clone, Copy)]
pub struct Holds<'a> {
    pub types: &'a Types,
    pub read: &'a dyn Fn(u64, &mut [u8]) -> bool,
}

/// Said after an address that leads nowhere.
pub const NO_MEMORY: &str = ", which cannot be read";

impl Thing {
    pub fn at(ty: Type, va: u64) -> Self {
        Self { ty, bytes: vec![], at: Some(va), bits: None }
    }
}

/// The argument number `n` of `Vec<Person, Global>`.
pub(super) fn argument(name: &str, n: usize) -> Option<&str> {
    let inside = name.split_once('<')?.1.strip_suffix('>')?;
    let (mut depth, mut from, mut at) = (0i32, 0, 0);
    let mut before = ' ';
    for (i, c) in inside.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            // Not that of `fn() -> u32`.
            '>' if before != '-' => depth -= 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                if at == n {
                    return Some(inside[from..i].trim());
                }
                (from, at) = (i + 1, at + 1);
            }
            _ => {}
        }
        before = c;
    }
    (at == n).then(|| inside[from..].trim())
}

impl Holds<'_> {
    /// A type by its name in the arguments of another. That of `Vec` is only there in letters.
    pub(super) fn named(&self, name: &str) -> Option<Type> {
        let ptr = self.types.ptr();
        let int = |n, signed| Some(Type::Prim(Prim::Int(n, signed)));
        match name {
            "u8" => return int(1, false),
            "u16" => return int(2, false),
            "u32" => return int(4, false),
            "u64" => return int(8, false),
            "usize" => return int(ptr, false),
            "i8" => return int(1, true),
            "i16" => return int(2, true),
            "i32" => return int(4, true),
            "i64" => return int(8, true),
            "isize" => return int(ptr, true),
            "f32" => return Some(Type::Prim(Prim::Float(4))),
            "f64" => return Some(Type::Prim(Prim::Float(8))),
            "bool" => return Some(Type::Prim(Prim::Bool(1))),
            "char" => return Some(Type::Prim(Prim::Char(4))),
            _ => {}
        }
        if self.types.get(name).is_some() {
            return Some(Type::Named(name.into()));
        }
        let to = ["*mut ", "*const ", "&mut ", "&"].iter().find_map(|p| name.strip_prefix(p)).or_else(|| name.starts_with("alloc::boxed::Box<").then(|| argument(name, 0))?);
        Some(Type::Pointer(Box::new(self.named(to?)?)))
    }

    fn def(&self, ty: &Type) -> Option<&Def> {
        if let Type::Named(n) = self.types.strip(ty) { self.types.get(n) } else { None }
    }

    /// `len` bytes of a value from `from` on.
    fn bytes(&self, t: &Thing, from: u64, len: u64) -> Option<Vec<u8>> {
        let end = from.checked_add(len)?;
        if let Some(b) = t.bytes.get(from as usize..end as usize).filter(|_| !t.bytes.is_empty()) {
            return b.iter().copied().collect();
        }
        let mut out = vec![0; usize::try_from(len.min(1 << 20)).ok()?];
        (out.len() as u64 == len && (self.read)(t.at?.checked_add(from)?, &mut out)).then_some(out)
    }

    /// A value as a number, not extended and without regard to what it means.
    pub fn raw(&self, t: &Thing) -> Option<u64> {
        let size = self.types.size_of(&t.ty);
        if !(1..=8).contains(&size) {
            return None;
        }
        let v = self.bytes(t, 0, size)?.iter().rev().fold(0, |v, b| v << 8 | *b as u64);
        Some(match t.bits {
            Some((from, width)) => v >> from.min(63) & if width >= 64 { u64::MAX } else { (1 << width) - 1 },
            None => v,
        })
    }

    /// Whether numbers of this type have a sign. `char` has one with the compilers for Windows.
    pub fn signed(&self, ty: &Type) -> bool {
        match self.types.strip(ty) {
            Type::Prim(Prim::Int(_, signed)) => *signed,
            Type::Named(n) => self.types.signed(n),
            ty => *ty == Type::Prim(Prim::Char(1)),
        }
    }

    /// How many bits a whole number of this type has. `None` for what is none.
    pub(super) fn width(&self, ty: &Type, bits: Option<(u8, u8)>) -> Option<u32> {
        let whole = match self.types.strip(ty) {
            Type::Prim(Prim::Int(..) | Prim::Hex(_) | Prim::Char(_)) | Type::Pointer(_) => true,
            Type::Named(n) => matches!(self.types.get(n)?.kind, Kind::Enum { .. }),
            _ => false,
        };
        whole.then(|| bits.map_or(self.types.size_of(ty) as u32 * 8, |b| b.1 as u32).clamp(1, 64))
    }

    /// The number that so many bits of this type stand for.
    pub(super) fn extended(&self, ty: &Type, raw: u64, bits: u32) -> i128 {
        if self.signed(ty) { ((raw << (64 - bits)) as i64 >> (64 - bits)) as i128 } else { raw as i128 }
    }

    /// A whole number with its sign.
    pub fn number(&self, t: &Thing) -> Option<i128> {
        let raw = self.raw(t)?;
        let bits = t.bits.map_or(self.types.size_of(&t.ty) as u32 * 8, |b| b.1 as u32).clamp(1, 64);
        Some(self.extended(&t.ty, raw, bits))
    }

    fn part(&self, t: &Thing, by: u64, ty: Type, bits: Option<(u8, u8)>) -> Thing {
        let len = self.types.size_of(&ty) as usize;
        let bytes = t.bytes.get(by as usize..(by as usize).saturating_add(len)).map_or(vec![], <[_]>::to_vec);
        Thing { ty, bytes, at: t.at.map(|a| a.wrapping_add(by)), bits }
    }

    /// The fields of a structure in order, with those of unions without a name among them.
    fn fields(&self, t: &Thing) -> Vec<Row> {
        let Some(Def { kind: Kind::Struct(fields) | Kind::Union(fields), .. }) = self.def(&t.ty) else { return vec![] };
        let one = |f: &crate::re::types::Field| {
            let thing = self.part(t, f.offset as u64, f.ty.clone(), f.bits);
            if f.name.is_empty() && f.bits.is_none() { self.fields(&thing) } else { vec![Row { name: f.name.to_string(), thing }] }
        };
        fields.iter().flat_map(one).collect()
    }

    /// A field by its name, also of a base class or of a union without a name.
    pub fn member(&self, t: &Thing, name: &str) -> Option<Thing> {
        self.member_at(t, name, 0)
    }

    fn member_at(&self, t: &Thing, name: &str, depth: usize) -> Option<Thing> {
        let Def { kind: Kind::Struct(fields) | Kind::Union(fields), .. } = self.def(&t.ty)? else { return None };
        if let Some(f) = fields.iter().find(|f| *f.name == *name) {
            return Some(self.part(t, f.offset as u64, f.ty.clone(), f.bits));
        }
        // A base has the name of its type.
        let inside = fields.iter().filter(|f| depth < 8 && (f.name.is_empty() || matches!(&f.ty, Type::Named(n) if n.ends_with(&*f.name))));
        inside.into_iter().find_map(|f| self.member_at(&self.part(t, f.offset as u64, f.ty.clone(), None), name, depth + 1))
    }

    /// Through several members, such as `_Mypair._Myval2`.
    pub(super) fn way(&self, t: &Thing, way: &str) -> Option<Thing> {
        way.split('.').try_fold(t.clone(), |t, name| self.member(&t, name))
    }

    /// Where a pointer leads, whatever lies there. `None` for null and for what is none.
    fn through(&self, t: &Thing) -> Option<Thing> {
        let Type::Pointer(to) = self.types.strip(&t.ty) else { return None };
        self.raw(t).filter(|v| *v != 0).map(|v| Thing::at((**to).clone(), v))
    }

    /// The address in a pointer of any kind, which can be null.
    pub fn pointer(&self, t: &Thing) -> Option<u64> {
        if let Type::Pointer(_) = self.types.strip(&t.ty) {
            return self.raw(t);
        }
        match self.held(t)? {
            Held::To(to) => Some(to.map_or(0, |t| t.at.unwrap_or(0))),
            _ => None,
        }
    }

    /// Whether a value is read as more than its fields, which `stored` has then.
    pub fn contains(&self, t: &Thing) -> bool {
        matches!(self.types.strip(&t.ty), Type::Named(_)) && self.held(t).is_some()
    }

    fn held(&self, t: &Thing) -> Option<Held> {
        let ty = self.types.strip(&t.ty);
        match ty {
            Type::Pointer(to) => {
                let v = self.raw(t)?;
                Some(Held::To((v != 0).then(|| Thing::at((**to).clone(), v))))
            }
            Type::Array(each, n) => {
                if let Type::Prim(Prim::Char(unit)) = self.types.strip(each) {
                    let bytes = self.bytes(t, 0, (*n as u64 * *unit as u64).min(LETTERS * 4))?;
                    let len = bytes.chunks_exact(*unit as usize).position(|c| c.iter().all(|b| *b == 0)).unwrap_or(bytes.len() / *unit as usize) as u64;
                    return Some(Held::Text { from: Letters::Here(bytes), len, unit: *unit });
                }
                t.at.map(|at| Held::Array { at, len: *n as u64, each: (**each).clone() })
            }
            Type::Named(name) => self.rust(t, name).or_else(|| if name.starts_with("std::") { self.cpp(t, name) } else { None }),
            _ => None,
        }
    }

    /// Elements that lie one after the other, if there is anything where the first should be.
    fn array(&self, at: u64, len: u64, each: Type) -> Held {
        let whole = len < HUGE && len.checked_mul(self.types.size_of(&each)).and_then(|n| at.checked_add(n)).is_some();
        if !whole || len > 0 && self.types.size_of(&each) > 0 && !(self.read)(at, &mut [0]) { Held::Torn("not valid") } else { Held::Array { at, len, each } }
    }

    // ---- C++

    fn cpp(&self, t: &Thing, name: &str) -> Option<Held> {
        let number = |t: Option<Thing>| self.raw(&t?);
        if let Some(v) = self.way(t, "_Mypair._Myval2").filter(|v| self.member(v, "_Myres").is_some()) {
            let (small, len, room) = (self.way(&v, "_Bx._Buf")?, number(self.member(&v, "_Mysize"))?, number(self.member(&v, "_Myres"))?);
            let Type::Array(unit, n) = self.types.strip(&small.ty) else { return None };
            let unit = self.types.size_of(unit) as u8;
            if len > room || room + 1 < *n as u64 || room > HUGE {
                return Some(Held::Torn("not valid"));
            }
            let from = if room < *n as u64 { Letters::Here(self.bytes(&small, 0, *n as u64 * unit as u64)?) } else { Letters::At(number(self.way(&v, "_Bx._Ptr"))?) };
            return Some(Held::Text { from, len, unit });
        }
        if name.starts_with("std::") && name.contains("string_view") {
            let from = self.member(t, "_Mydata")?;
            let Type::Pointer(unit) = self.types.strip(&from.ty) else { return None };
            return Some(Held::Text { len: number(self.member(t, "_Mysize"))?, unit: self.types.size_of(unit) as u8, from: Letters::At(self.raw(&from)?) });
        }
        if let Some(words) = self.member(t, "_Myvec") {
            let at = number(self.way(&words, "_Mypair._Myval2._Myfirst"))?;
            let len = number(self.member(t, "_Mysize"))?;
            return Some(if len > HUGE || len > 0 && !(self.read)(at, &mut [0]) { Held::Torn("not valid") } else { Held::Bits { at, len } });
        }
        if let Some(v) = self.way(t, "_Mypair._Myval2").filter(|v| self.member(v, "_Myfirst").is_some()) {
            let first = self.member(&v, "_Myfirst")?;
            let Type::Pointer(each) = self.types.strip(&first.ty) else { return None };
            let (at, last, end) = (self.raw(&first)?, number(self.member(&v, "_Mylast"))?, number(self.member(&v, "_Myend"))?);
            let size = self.types.size_of(each).max(1);
            let len = last.checked_sub(at).filter(|n| last <= end && n % size == 0 && (at != 0 || *n == 0));
            return Some(len.map_or(Held::Torn("not valid"), |n| self.array(at, n / size, (**each).clone())));
        }
        if let Some(all) = self.member(t, "_Elems") {
            return self.held(&all);
        }
        if let Some(tree) = self.way(t, "_Mypair._Myval2._Myval2").filter(|v| self.member(v, "_Myhead").is_some()) {
            return Some(self.tree(&tree)?.unwrap_or_else(Held::Torn));
        }
        // What is hashed also lies in a list.
        let list = self.member(t, "_List").unwrap_or_else(|| t.clone());
        if let Some(list) = self.way(&list, "_Mypair._Myval2").filter(|v| self.member(v, "_Myhead").is_some()) {
            return Some(self.list(&list)?.unwrap_or_else(Held::Torn));
        }
        if name.starts_with("std::optional<") {
            let inner = if number(self.member(t, "_Has_value"))? != 0 { Some(self.member(t, "_Value")?) } else { None };
            return Some(Held::Variant { name: None, inner });
        }
        if name.starts_with("std::pair<") {
            return Some(Held::Tuple(vec![self.member(t, "first")?, self.member(t, "second")?]));
        }
        if name.starts_with("std::tuple<") {
            let mut all = vec![];
            // Each part has the rest of them as its base.
            let mut rest = t.clone();
            while let Some(v) = self.def(&rest.ty).and_then(|d| if let Kind::Struct(f) = &d.kind { f.iter().find(|f| &*f.name == "_Myfirst") } else { None }) {
                all.push(self.member(&self.part(&rest, v.offset as u64, v.ty.clone(), None), "_Val")?);
                let base = self.fields(&rest).into_iter().find(|f| f.name.starts_with("tuple<"));
                let Some(base) = base else { break };
                rest = base.thing;
            }
            return Some(Held::Tuple(all));
        }
        if name.starts_with("std::unique_ptr<") {
            return self.held(&self.way(t, "_Mypair._Myval2")?);
        }
        if name.starts_with("std::shared_ptr<") || name.starts_with("std::weak_ptr<") {
            // A weak one still leads to what is gone.
            let uses = self.through(&self.member(t, "_Rep")?).and_then(|r| number(self.member(&r, "_Uses")));
            return if uses == Some(0) { Some(Held::Torn("expired")) } else { self.held(&self.member(t, "_Ptr")?) };
        }
        None
    }

    /// A tree with its nodes in order: `std::map`, `std::set`.
    fn tree(&self, v: &Thing) -> Option<Result<Held, &'static str>> {
        let (head, len) = (self.member(v, "_Myhead")?, self.raw(&self.member(v, "_Mysize")?)?);
        const TORN: Result<Held, &str> = Err("not valid");
        let Type::Pointer(node) = self.types.strip(&head.ty).clone() else { return None };
        let node = |va: u64| Thing::at((*node).clone(), va);
        let link = |va: u64, way: &str| self.raw(&self.member(&node(va), way)?);
        let head = self.raw(&head)?;
        let value = self.member(&node(head), "_Myval")?;
        let pairs = self.pairs(&value);
        // The head is the one node that is none.
        if link(head, "_Isnil") != Some(1) || len > HUGE {
            return Some(TORN);
        }
        let Some(root) = link(head, "_Parent") else { return Some(TORN) };
        let (mut all, mut open, mut seen, mut at) = (vec![], vec![], HashSet::new(), root);
        while all.len() < NODES {
            while at != head && link(at, "_Isnil") == Some(0) {
                if !seen.insert(at) {
                    return Some(TORN);
                }
                open.push(at);
                match link(at, "_Left") {
                    Some(left) => at = left,
                    None => return Some(TORN),
                }
            }
            let Some(here) = open.pop() else { break };
            all.extend(self.member(&node(here), "_Myval"));
            match link(here, "_Right") {
                Some(right) => at = right,
                None => return Some(TORN),
            }
        }
        Some(if all.len() as u64 == len.min(NODES as u64) { Ok(Held::Nodes { all, len, pairs }) } else { TORN })
    }

    /// Whether elements have keys, which are the only ones that cannot be changed.
    fn pairs(&self, each: &Thing) -> bool {
        matches!(self.types.strip(&each.ty), Type::Named(n) if n.starts_with("std::pair<") && argument(n, 0).is_some_and(|k| k.ends_with(" const")))
    }

    fn list(&self, v: &Thing) -> Option<Result<Held, &'static str>> {
        let (head, len) = (self.member(v, "_Myhead")?, self.raw(&self.member(v, "_Mysize")?)?);
        let Type::Pointer(node) = self.types.strip(&head.ty).clone() else { return None };
        let node = |va: u64| Thing::at((*node).clone(), va);
        let head = self.raw(&head)?;
        let value = self.member(&node(head), "_Myval")?;
        let pairs = self.pairs(&value);
        let (mut all, mut at) = (vec![], head);
        while all.len() < NODES.min(len as usize) {
            let next = self.member(&node(at), "_Next").and_then(|n| self.raw(&n));
            at = match next.filter(|n| *n != 0 && *n != head) {
                Some(next) => next,
                None => return Some(Err("not valid")),
            };
            all.push(self.member(&node(at), "_Myval")?);
        }
        Some(Ok(Held::Nodes { all, len, pairs }))
    }

    // ---- Rust

    fn rust(&self, t: &Thing, name: &str) -> Option<Held> {
        let number = |t: Option<Thing>| self.raw(&t?);
        // `&str` and `&[T]`, which are an address and a length.
        if let (Some(at), Some(len)) = (self.member(t, "data_ptr"), self.member(t, "length")) {
            let (Type::Pointer(each), len) = (self.types.strip(&at.ty), self.raw(&len)?) else { return None };
            let at = self.raw(&at)?;
            return Some(if name.ends_with("str") { Held::Text { from: Letters::At(at), len, unit: 1 } } else { self.array(at, len, (**each).clone()) });
        }
        if name.starts_with('(') && name != "()" {
            return Some(Held::Tuple(self.fields(t).into_iter().map(|f| f.thing).collect()));
        }
        if self.member(t, "variant0").is_some() || self.fields(t).iter().any(|f| f.name.starts_with("variant") && f.name[7..].parse::<u32>().is_ok()) {
            return self.variant(t);
        }
        if name.starts_with("alloc::string::String") {
            let Held::Array { at, len, .. } = self.vec(&self.member(t, "vec")?, Type::Prim(Prim::Int(1, false)))? else { return Some(Held::Torn("not valid")) };
            return Some(Held::Text { from: Letters::At(at), len, unit: 1 });
        }
        if name.starts_with("alloc::vec::Vec<") {
            return self.vec(t, self.named(argument(name, 0)?)?);
        }
        if name.starts_with("alloc::rc::") || name.starts_with("alloc::sync::") {
            let to = self.through(&self.way(t, "ptr.pointer")?)?;
            // A weak one that was never made to lead anywhere has a number for an address.
            if name.contains("::Weak<") && number(self.way(&to, "strong.value.value").or_else(|| self.way(&to, "strong.v.value"))).is_none_or(|n| n == 0) {
                return Some(Held::Torn("expired"));
            }
            return Some(Held::To(Some(self.member(&to, "value").or_else(|| self.member(&to, "data"))?)));
        }
        if ["core::cell::", "std::sync::"].iter().any(|p| name.starts_with(p)) {
            // `RefCell`, `Cell` and `Mutex` keep what they are for behind one or two of these.
            let mut inner = self.member(t, "value").or_else(|| self.member(t, "data"))?;
            while let Some(v) = self.member(&inner, "value").filter(|_| matches!(&inner.ty, Type::Named(n) if n.starts_with("core::cell::"))) {
                inner = v;
            }
            return Some(Held::Variant { name: None, inner: Some(inner) });
        }
        for (what, way, pairs) in [("HashMap<", "base.table", true), ("HashSet<", "base.map.table", false), ("HashMap<", "table", true), ("HashSet<", "map.table", false)] {
            if (name.starts_with("std::collections::") || name.starts_with("hashbrown::")) && name.contains(what) && let Some(table) = self.way(t, way) {
                return self.table(&table, pairs);
            }
        }
        None
    }

    fn vec(&self, t: &Thing, each: Type) -> Option<Held> {
        let at = self.way(t, "buf.inner.ptr.pointer.pointer").or_else(|| self.way(t, "buf.inner.ptr.pointer")).or_else(|| self.way(t, "buf.ptr.pointer.pointer")).or_else(|| self.way(t, "buf.ptr.pointer"))?;
        let (at, len) = (self.raw(&at)?, self.raw(&self.member(t, "len")?)?);
        let room = self.way(t, "buf.inner.cap.__0").or_else(|| self.way(t, "buf.cap.__0")).and_then(|c| self.raw(&c));
        Some(if room.is_some_and(|r| len > r && self.types.size_of(&each) > 0) { Held::Torn("not valid") } else { self.array(at, len, each) })
    }

    /// The buckets of a table lie below its control bytes, of which those of empty ones have the top bit.
    fn table(&self, t: &Thing, pairs: bool) -> Option<Held> {
        let Type::Named(name) = self.types.strip(&t.ty) else { return None };
        let each = self.named(argument(name, 0)?)?;
        let size = self.types.size_of(&each);
        let get = |way: &str| self.raw(&self.way(t, way)?);
        let (mask, len, control) = (get("table.bucket_mask")?, get("table.items")?, get("table.ctrl.pointer")?);
        const TORN: Option<Held> = Some(Held::Torn("not valid"));
        if mask > HUGE || !(mask + 1).is_power_of_two() || len > mask + 1 {
            return TORN;
        }
        let mut all = vec![];
        for start in (0..=mask).step_by(4096) {
            let mut here = vec![0; (mask + 1 - start).min(4096) as usize];
            if !control.checked_add(start).is_some_and(|at| (self.read)(at, &mut here)) {
                return TORN;
            }
            for (i, _) in here.iter().enumerate().filter(|c| c.1 & 0x80 == 0) {
                let Some(at) = (start + i as u64 + 1).checked_mul(size).and_then(|n| control.checked_sub(n)) else { return TORN };
                all.push(Thing::at(each.clone(), at));
            }
            if all.len() >= NODES || all.len() as u64 >= len {
                break;
            }
        }
        if (all.len() as u64) < len.min(NODES as u64) {
            return TORN;
        }
        all.truncate(NODES.min(len as usize));
        if !pairs {
            all = all.iter().filter_map(|t| self.member(t, "__0")).collect();
        }
        Some(Held::Nodes { all, len, pairs })
    }

    /// Which variant an enum of Rust is now, going by the numbers that the PDB has for them.
    fn variant(&self, t: &Thing) -> Option<Held> {
        let variants: Vec<Row> = self.fields(t).into_iter().filter(|f| f.name.strip_prefix("variant").is_some_and(|n| n.parse::<u32>().is_ok())).collect();
        let tag = self.member(t, "tag");
        let size = tag.as_ref().map_or(0, |t| self.types.size_of(&t.ty)).clamp(1, 8);
        let tag = tag.and_then(|t| self.raw(&t));
        let is = |v: &&Row| {
            let Type::Named(name) = &v.thing.ty else { return false };
            let known = |what: &str| self.types.libs.iter().find_map(|l| l.tags.get(&*format!("{name}::{what}")).map(|n| n & u64::MAX >> (64 - size * 8)));
            match (tag, known("DISCR_EXACT"), known("DISCR_BEGIN"), known("DISCR_END")) {
                (Some(tag), Some(n), ..) => tag == n,
                // It may run over the end and go on from the start.
                (Some(tag), _, Some(from), Some(to)) => if from <= to { (from..=to).contains(&tag) } else { tag >= from || tag <= to },
                (None, ..) => variants.len() == 1,
                _ => false,
            }
        };
        let Some(now) = variants.iter().find(is) else { return Some(Held::Torn("not valid")) };
        let value = self.member(&now.thing, "value")?;
        let Type::Named(full) = &value.ty else { return None };
        let name = full.rsplit("::").next().unwrap_or(full).to_string();
        let of = |what: &str| matches!(self.types.strip(&t.ty), Type::Named(n) if n.starts_with(what));
        let fields = self.fields(&value);
        // One without a name of its own stands for itself.
        let inner = match &fields[..] {
            [] => None,
            [one] if one.name == "__0" => Some(one.thing.clone()),
            _ => Some(value),
        };
        Some(Held::Variant { name: (!of("core::option::Option<")).then_some(name), inner })
    }

    // ---- What to show

    /// How many elements a container has, or letters a string.
    pub fn count(&self, t: &Thing) -> Option<u64> {
        match self.held(t)? {
            Held::Text { len, .. } | Held::Array { len, .. } | Held::Bits { len, .. } | Held::Nodes { len, .. } => Some(len),
            _ => None,
        }
    }

    /// What a pointer of any kind leads to, an `Option` holds or a `RefCell` keeps.
    pub fn inside(&self, t: &Thing) -> Option<Thing> {
        match self.held(t)? {
            Held::To(to) => to,
            Held::Variant { inner, .. } => inner,
            _ => None,
        }
    }

    /// The letters of a text, or of one that a pointer leads to, and whether there are more.
    pub fn text(&self, t: &Thing) -> Option<(String, bool)> {
        self.letters(t).map(|x| (x.0, x.1))
    }

    /// With the size of a letter.
    fn letters(&self, t: &Thing) -> Option<(String, bool, u8)> {
        let (bytes, more, unit) = match self.held(t)? {
            Held::Text { from, len, unit } if len < HUGE => {
                let size = len.min(LETTERS) as usize * unit as usize;
                let bytes = match from {
                    Letters::Here(b) => b.get(..size)?.to_vec(),
                    Letters::At(at) => {
                        let mut b = vec![0; size];
                        (size == 0 || (self.read)(at, &mut b)).then_some(b)?
                    }
                };
                (bytes, len > LETTERS, unit)
            }
            // `const char*`, up to its end.
            Held::To(Some(to)) => {
                let Type::Prim(Prim::Char(unit)) = self.types.strip(&to.ty) else { return None };
                let mut bytes = vec![];
                let mut one = vec![0; *unit as usize];
                loop {
                    if bytes.len() >= LETTERS as usize * *unit as usize {
                        break (bytes, true, *unit);
                    }
                    if !(self.read)(to.at?.wrapping_add(bytes.len() as u64), &mut one) {
                        return None;
                    }
                    if one.iter().all(|b| *b == 0) {
                        break (bytes, false, *unit);
                    }
                    bytes.extend(&one);
                }
            }
            _ => return None,
        };
        let text = match unit {
            1 => match std::str::from_utf8(&bytes) {
                Ok(s) => s.into(),
                // Cut in the middle of a letter, or in the code page of some country.
                Err(e) if more && e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
                Err(_) => bytes.iter().map(|b| *b as char).collect(),
            },
            2 => String::from_utf16_lossy(&bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()),
            _ => bytes.as_chunks::<4>().0.iter().map(|c| char::from_u32(u32::from_le_bytes(*c)).unwrap_or('\u{FFFD}')).collect(),
        };
        Some((text, more, unit))
    }

    /// The value on one line. `None` for what has no short form.
    pub fn line(&self, t: &Thing) -> Option<String> {
        self.short(t, 0)
    }

    fn short(&self, t: &Thing, depth: usize) -> Option<String> {
        const UNREADABLE: &str = "unreadable";
        let ty = self.types.strip(&t.ty);
        if let Type::Prim(p) = ty {
            let Some(v) = self.raw(t) else { return Some(UNREADABLE.into()) };
            return Some(match p {
                Prim::Bool(_) => (v != 0).to_string(),
                Prim::Float(4) => inspect::float(f32::from_bits(v as u32) as f64, true),
                Prim::Float(_) => inspect::float(f64::from_bits(v), false),
                Prim::Char(_) => match char::from_u32(v as u32).filter(|c| !c.is_control()) {
                    Some(c) => format!("'{c}'"),
                    None => v.to_string(),
                },
                Prim::Hex(_) if v > 9 => format!("0x{v:X}"),
                Prim::Void | Prim::Guid => return None,
                _ => self.number(t)?.to_string(),
            });
        }
        if let Some((text, more, unit)) = self.letters(t) {
            return Some(quoted(&text, more, unit));
        }
        if let Some(Def { kind: Kind::Enum { flags, values }, .. }) = self.def(&t.ty) {
            let Some(v) = self.raw(t) else { return Some(UNREADABLE.into()) };
            if let Some((n, _)) = values.iter().find(|x| x.1 == v) {
                return Some(n.to_string());
            }
            let parts = if *flags { read::combined(values, v) } else { vec![] };
            return if parts.len() > 1 { Some(parts.join(" | ")) } else { self.number(t).map(|v| v.to_string()) };
        }
        let counted = |len: u64, noun: String| Some(if len == 0 { "empty".into() } else { format!("{len} {noun}") });
        match self.held(t) {
            Some(Held::Text { .. }) => Some(UNREADABLE.into()),
            Some(Held::Array { len, each, .. }) => counted(len, self.noun(&each, len)),
            Some(Held::Bits { len, .. }) => counted(len, if len == 1 { "bit" } else { "bits" }.into()),
            Some(Held::Nodes { len, pairs, .. }) if pairs => counted(len, if len == 1 { "pair" } else { "pairs" }.into()),
            Some(Held::Nodes { len, all, .. }) => counted(len, all.first().map_or(String::new(), |t| self.noun(&t.ty, len))),
            Some(Held::Tuple(all)) if depth < 3 => Some(format!("({})", all.iter().map(|t| self.short(t, depth + 1).unwrap_or("…".into())).collect::<Vec<_>>().join(", "))),
            Some(Held::Variant { name, inner }) => {
                let inner = inner.as_ref().map(|t| self.short(t, depth));
                let optional = matches!(ty, Type::Named(n) if n.starts_with("core::option::Option<"));
                Some(match (name, inner) {
                    (None, None) => "none".into(),
                    (None, Some(v)) => match v? {
                        // One that is there and holds nothing in turn.
                        v if v.trim_start_matches("Some ") == "none" && optional => format!("Some {v}"),
                        v => v,
                    },
                    (Some(n), None) => n,
                    (Some(n), Some(v)) => format!("{n} {}", v.unwrap_or("…".into())),
                })
            }
            Some(Held::To(None)) => Some("null".into()),
            Some(Held::To(Some(to))) => {
                let va = to.at.unwrap_or(0);
                if self.types.size_of(&to.ty) == 0 || depth > 2 {
                    return Some(format!("{va:X}"));
                }
                if !(self.read)(va, &mut [0]) {
                    return Some(format!("{va:X}{NO_MEMORY}"));
                }
                Some(self.short(&to, depth + 1).map_or_else(|| format!("{va:X}"), |v| format!("-> {v}")))
            }
            Some(Held::Torn(why)) => Some(why.into()),
            Some(Held::Tuple(_)) => None,
            None => self.summary(t, depth),
        }
    }

    /// The first fields of a structure that have a short form.
    fn summary(&self, t: &Thing, depth: usize) -> Option<String> {
        let mut out: Vec<String> = vec![];
        for f in self.fields(t).iter().filter(|f| !f.name.starts_with("__v") && depth < 3).take(16) {
            let base = matches!(&f.thing.ty, Type::Named(n) if n.ends_with(&*f.name));
            let Some(v) = self.short(&f.thing, depth + 1) else { continue };
            let inner = self.def(&f.thing.ty).is_some_and(|d| !matches!(d.kind, Kind::Enum { .. })) && self.held(&f.thing).is_none();
            let v = if inner { format!("({v})") } else { v };
            // What a text says at the front needs no name.
            let bare = base || f.name == "__0" || out.is_empty() && v.starts_with('"');
            out.push(if bare { v } else { format!("{} {v}", f.name) });
            if out.len() > 2usize.saturating_sub(depth) {
                break;
            }
        }
        (!out.is_empty()).then(|| out.join(", "))
    }

    /// What several of a type are called, in small letters: `players`.
    fn noun(&self, ty: &Type, count: u64) -> String {
        let mut one: String = match self.types.strip(ty) {
            Type::Prim(Prim::Int(..) | Prim::Hex(_) | Prim::Float(_)) => "number".into(),
            Type::Prim(Prim::Char(_)) => "letter".into(),
            Type::Pointer(_) => "pointer".into(),
            Type::Named(n) if matches!(&**n, "std::string" | "std::wstring" | "alloc::string::String" | "&str") => "string".into(),
            Type::Named(n) if !n.contains(['<', '(', '&', '$', '#']) => {
                let mut out = String::new();
                for c in n.rsplit("::").next().unwrap_or(n).chars() {
                    if c.is_uppercase() && !out.is_empty() && !out.ends_with([' ', '_']) {
                        out.push(' ');
                    }
                    out.extend(c.to_lowercase());
                }
                out.replace('_', " ")
            }
            _ => "item".into(),
        };
        if count != 1 {
            if one.ends_with('y') && !one.ends_with(['a', 'e', 'o']) && !["ay", "ey", "oy"].iter().any(|e| one.ends_with(e)) {
                one.pop();
                one += "ies";
            } else {
                one += if ["s", "x", "ch", "sh"].iter().any(|e| one.ends_with(e)) { "es" } else { "s" };
            }
        }
        one
    }

    /// What is in a value, `many` rows from the one numbered `from` on. A pointer has the rows of what it
    /// leads to.
    pub fn rows(&self, t: &Thing, from: u64, many: usize) -> Rows {
        self.rows_at(t, from, many, 0)
    }

    fn rows_at(&self, t: &Thing, from: u64, many: usize, depth: usize) -> Rows {
        let some = |all: Vec<Row>| Rows { count: all.len() as u64, list: all.into_iter().skip(from as usize).take(many).collect() };
        let numbered = |len: u64, make: &dyn Fn(u64) -> Option<Thing>| Rows {
            count: len,
            list: (from..len.min(from.saturating_add(many as u64))).map_while(|i| Some(Row { name: format!("[{i}]"), thing: make(i)? })).collect(),
        };
        match self.held(t) {
            Some(Held::Text { .. } | Held::Torn(_)) => Rows::default(),
            Some(Held::Array { at, len, each }) => {
                let size = self.types.size_of(&each);
                let part = |i: u64| if t.bytes.is_empty() || t.at != Some(at) { Thing::at(each.clone(), at + i * size) } else { self.part(t, i * size, each.clone(), None) };
                numbered(len, &|i| Some(part(i)))
            }
            Some(Held::Bits { at, len }) => numbered(len, &|i| Some(Thing { bits: Some(((i % 8) as u8, 1)), ..Thing::at(Type::Prim(Prim::Bool(1)), at + i / 8) })),
            Some(Held::Nodes { all, len, pairs: false }) => numbered(len, &|i| all.get(i as usize).cloned()),
            Some(Held::Nodes { all, len, pairs: true }) => {
                let pair = |t: &Thing| {
                    let part = |a: &str, b: &str| self.member(t, a).or_else(|| self.member(t, b));
                    Some(Row { name: self.line(&part("first", "__0")?).unwrap_or("…".into()), thing: part("second", "__1")? })
                };
                Rows { count: len, list: all.iter().skip(from as usize).take(many).filter_map(pair).collect() }
            }
            Some(Held::Tuple(_)) if self.member(t, "first").is_some() => some(self.fields(t)),
            Some(Held::Tuple(all)) => some(all.into_iter().enumerate().map(|(i, thing)| Row { name: format!("[{i}]"), thing }).collect()),
            Some(Held::Variant { inner: Some(t), .. } | Held::To(Some(t))) if depth < 8 => self.rows_at(&t, from, many, depth + 1),
            Some(Held::Variant { .. } | Held::To(_)) => Rows::default(),
            None => some(self.fields(t).into_iter().map(|f| Row { name: f.name.strip_prefix("__").filter(|n| n.parse::<u32>().is_ok()).map_or(f.name.clone(), Into::into), ..f }).collect()),
        }
    }

    /// The fields of a value as they lie in memory, whatever they mean.
    pub fn stored(&self, t: &Thing) -> Vec<Row> {
        self.fields(t)
    }

    /// The element at an index: of an array, a container or what a pointer leads to.
    pub fn index(&self, t: &Thing, i: i128) -> Option<Thing> {
        if let Type::Pointer(each) = self.types.strip(&t.ty) {
            let by = i.checked_mul(self.types.size_of(each) as i128)?;
            return Some(Thing::at((**each).clone(), self.raw(t).filter(|v| *v != 0)?.wrapping_add(by as u64)));
        }
        let i = u64::try_from(i).ok()?;
        if let Type::Array(each, n) = self.types.strip(&t.ty) {
            return (i < *n as u64).then(|| self.part(t, i * self.types.size_of(each), (**each).clone(), None));
        }
        if i >= self.count(t)? {
            return None;
        }
        if let Held::Text { from, unit, .. } = self.held(t)? {
            let (ty, at) = (Type::Prim(Prim::Char(unit)), i * unit as u64);
            return Some(match from {
                Letters::At(start) => Thing::at(ty, start.wrapping_add(at)),
                Letters::Here(b) => Thing { ty, bytes: b.get(at as usize..at as usize + unit as usize)?.iter().map(|b| Some(*b)).collect(), at: None, bits: None },
            });
        }
        Some(self.rows(t, i, 1).list.pop()?.thing)
    }
}

fn quoted(text: &str, more: bool, unit: u8) -> String {
    let mut out = String::from(if unit == 2 { "L\"" } else { "\"" });
    for c in text.chars() {
        match c {
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\t' => out += "\\t",
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\x{:02X}", c as u32),
            c => out.push(c),
        }
    }
    out + if more { "…\"" } else { "\"" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_of_a_name() {
        let vec = "Vec<(alloc::string::String, u32), fn() -> Rc<u8>>";
        assert_eq!(argument(vec, 0), Some("(alloc::string::String, u32)"));
        assert_eq!(argument(vec, 1), Some("fn() -> Rc<u8>"));
        assert_eq!((argument(vec, 2), argument("Vec", 0), argument("Vec<u8", 0)), (None, None, None));
    }
}
