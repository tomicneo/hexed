//! Types recorded in a PDB, turned into a `TypeLib`.
use super::names;
use crate::{
    core::jobs::Token,
    re::types::{Def, Field, Kind, Prim, Type, TypeLib},
};
use pdb2::{FallibleIterator, FunctionAttributes, PointerMode, RawString, TypeData, TypeIndex, TypeInformation, Variant};
use rayon::prelude::*;
use std::{
    cell::Cell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering::Relaxed},
    },
};

const NONE: u32 = u32::MAX;

/// A pointer to a member function of a class with several bases: the function, and how far from the start
/// of the object it wants its `this`.
const MEMBER: &str = "member_function";

/// Every type record, with names worked out.
#[derive(Default)]
pub struct Records<'t> {
    first: u32,
    items: Vec<Option<TypeData<'t>>>,
    /// For classes, unions and enums: the record that defines what this one names.
    full: Vec<u32>,
    names: Vec<Option<Arc<str>>>,
    ptr: u8,
    /// Members that may still be visited, so that lists sharing a tail cannot blow up.
    budget: AtomicI64,
}

/// What classes, unions and enums have in common.
struct Tag<'a> {
    name: RawString<'a>,
    unique: Option<RawString<'a>>,
    forward: bool,
    size: u64,
    fields: Option<TypeIndex>,
}

fn tag<'a>(t: &TypeData<'a>) -> Option<Tag<'a>> {
    Some(match t {
        TypeData::Class(c) => Tag { name: c.name, unique: c.unique_name, forward: c.properties.forward_reference(), size: c.size, fields: c.fields },
        TypeData::Union(c) => Tag { name: c.name, unique: c.unique_name, forward: c.properties.forward_reference(), size: c.size, fields: Some(c.fields) },
        TypeData::Enumeration(c) => Tag { name: c.name, unique: c.unique_name, forward: c.properties.forward_reference(), size: 0, fields: Some(c.fields) },
        _ => return None,
    })
}

fn unnamed(name: &str) -> bool {
    let last = name.rsplit("::").next().unwrap_or(name);
    last.starts_with("<unnamed-") || last.starts_with("<anonymous-") || last.starts_with("__unnamed")
}

/// Types numbered below the first record are built in: kind in the low byte, then pointer mode.
fn builtin(index: u32, ptr: u8) -> (Type, u64, &'static str) {
    use Prim::*;
    let bytes = |n| Type::Array(Box::new(Type::Prim(Hex(8))), n);
    let (ty, size, name) = match index & 0xFF {
        0x08 => (Type::Named("HRESULT".into()), 4, "HRESULT"),
        0x10 | 0x68 => (Type::Prim(Int(1, true)), 1, "signed char"),
        0x20 | 0x69 => (Type::Prim(Int(1, false)), 1, "unsigned char"),
        0x70 => (Type::Prim(Char(1)), 1, "char"),
        0x7C => (Type::Prim(Char(1)), 1, "char8_t"),
        0x71 => (Type::Prim(Char(2)), 2, "wchar_t"),
        0x7A => (Type::Prim(Char(2)), 2, "char16_t"),
        0x7B => (Type::Prim(Char(4)), 4, "char32_t"),
        0x11 | 0x72 => (Type::Prim(Int(2, true)), 2, "short"),
        0x21 | 0x73 => (Type::Prim(Int(2, false)), 2, "unsigned short"),
        0x12 => (Type::Prim(Int(4, true)), 4, "long"),
        0x74 => (Type::Prim(Int(4, true)), 4, "int"),
        0x22 => (Type::Prim(Int(4, false)), 4, "unsigned long"),
        0x75 => (Type::Prim(Int(4, false)), 4, "unsigned int"),
        0x13 | 0x76 => (Type::Prim(Int(8, true)), 8, "__int64"),
        0x23 | 0x77 => (Type::Prim(Int(8, false)), 8, "unsigned __int64"),
        0x14 | 0x78 => (bytes(2), 16, "__int128"),
        0x24 | 0x79 => (bytes(2), 16, "unsigned __int128"),
        0x30 => (Type::Prim(Bool(1)), 1, "bool"),
        0x31 => (Type::Prim(Bool(2)), 2, "bool16"),
        0x32 => (Type::Prim(Bool(4)), 4, "bool32"),
        0x33 => (Type::Prim(Bool(8)), 8, "bool64"),
        0x40 => (Type::Prim(Float(4)), 4, "float"),
        0x41 => (Type::Prim(Float(8)), 8, "double"),
        0x46 => (Type::Prim(Hex(2)), 2, "half"),
        0x42 => (Type::Array(Box::new(Type::Prim(Hex(2))), 5), 10, "long double"),
        0x43 => (bytes(2), 16, "__float128"),
        _ => (Type::Prim(Void), 0, "void"),
    };
    match index >> 8 & 0xF {
        0 => (ty, size, name),
        mode => {
            let own = [0, 2, 4, 4, 4, 6, 8, 16][mode as usize & 7];
            (pointer(ty, own, ptr), own as u64, name)
        }
    }
}

/// A pointer, or plain bytes where its size is not the usual one.
fn pointer(to: Type, size: u8, ptr: u8) -> Type {
    match size {
        s if s == ptr => Type::Pointer(Box::new(to)),
        s @ (1 | 2 | 4 | 8) => Type::Prim(Prim::Hex(s)),
        s => Type::Array(Box::new(Type::Prim(Prim::Hex(4))), s as u32 / 4),
    }
}

pub fn number(v: Variant) -> u64 {
    match v {
        Variant::U8(n) => n as u64,
        Variant::U16(n) => n as u64,
        Variant::U32(n) => n as u64,
        Variant::U64(n) => n,
        Variant::I8(n) => n as u64,
        Variant::I16(n) => n as u64,
        Variant::I32(n) => n as u64,
        Variant::I64(n) => n as u64,
    }
}

/// Are these values meant to be combined? Single bits, and mixes of them.
fn is_flags(values: &[(Arc<str>, u64)]) -> bool {
    let bits = values.iter().filter(|v| v.1.is_power_of_two()).fold(0, |a, v| a | v.1);
    let singles = bits.count_ones() as usize;
    let mut all: Vec<u64> = values.iter().map(|v| v.1).filter(|v| *v != 0).collect();
    all.sort_unstable();
    all.dedup();
    // 1, 2, 3, 4 is a count, not a set of bits.
    let counts = all.iter().enumerate().all(|(i, v)| *v == i as u64 + 1);
    singles >= 2 && !counts && singles * 2 >= all.len() && all.iter().filter(|v| **v & !bits != 0).count() <= 1
}

impl<'t> Records<'t> {
    /// `typedefs` name the type records of `typedef struct { … } NAME`.
    pub fn read(info: &'t TypeInformation<'_>, typedefs: &[(u32, String)], ptr: u8, token: &Token) -> Self {
        let mut raw = vec![];
        let mut iter = info.iter();
        while let Ok(Some(item)) = iter.next() {
            raw.push(item);
        }
        let first = raw.first().map_or(0x1000, |i| i.index().0);
        let bytes: usize = raw.iter().map(|i| i.len()).sum();
        let items: Vec<Option<TypeData>> = raw.par_iter().with_min_len(1024).map(|i| if token.cancelled() { None } else { catch_unwind(AssertUnwindSafe(|| i.parse().ok())).ok().flatten() }).collect();
        let mut r = Self { first, items, ptr, budget: AtomicI64::new(bytes as i64), ..Default::default() };
        if !token.cancelled() {
            r.resolve(typedefs);
        }
        r
    }

    /// Match forward references with definitions, and give each definition a name of its own.
    fn resolve(&mut self, typedefs: &[(u32, String)]) {
        let tags: Vec<Option<Tag>> = self.items.iter().map(|t| t.as_ref().and_then(tag)).collect();
        let key = |i: usize, t: &Tag<'t>| match t.unique {
            Some(u) if !u.is_empty() => Ok(u.as_bytes()),
            _ if unnamed(&t.name.to_string()) => Err(i),
            _ => Ok(t.name.as_bytes()),
        };
        let mut defs: HashMap<_, Vec<u32>> = HashMap::new();
        for (i, t) in tags.iter().enumerate() {
            if let Some(t) = t.as_ref().filter(|t| !t.forward) {
                defs.entry(key(i, t)).or_default().push(i as u32);
            }
        }
        let mut full = vec![NONE; tags.len()];
        for same in defs.values() {
            // Linking again appends, so the last definition is the current one.
            let last = *same.last().unwrap();
            let shape = |i: u32| tags[i as usize].as_ref().map(|t| (t.size, self.shape(t.fields)));
            let current = if same.len() > 1 { shape(last) } else { None };
            for &i in same {
                full[i as usize] = if i == last || shape(i) == current { last } else { i };
            }
        }
        for (i, t) in tags.iter().enumerate() {
            if let Some(t) = t.as_ref().filter(|t| t.forward) {
                full[i] = defs.get(&key(i, t)).map_or(NONE, |d| *d.last().unwrap());
            }
        }
        let typedefs: HashMap<u32, &String> = typedefs.iter().rev().map(|(i, n)| (*i, n)).collect();
        let own: Vec<Option<String>> = tags
            .par_iter()
            .enumerate()
            .with_min_len(256)
            .map(|(i, t)| {
                let t = t.as_ref().filter(|_| full[i] == i as u32 || full[i] == NONE)?;
                let name = t.name.to_string();
                Some(match typedefs.get(&(i as u32 + self.first)) {
                    Some(n) if unnamed(&name) => names::full(n),
                    _ => names::full(&name),
                })
            })
            .collect();
        let mut taken: HashMap<Arc<str>, u32> = HashMap::new();
        let mut out: Vec<Option<Arc<str>>> = vec![None; tags.len()];
        // Current definitions pick first; what only shares its name gets a number.
        let current = |i: usize| tags[i].as_ref().is_some_and(|t| defs.get(&key(i, t)).is_some_and(|d| d.last() == Some(&(i as u32))));
        for stale in [false, true] {
            for (i, name) in own.iter().enumerate() {
                let Some(name) = name.as_ref().filter(|_| full[i] == i as u32 && current(i) != stale) else { continue };
                let mut name: Arc<str> = name.as_str().into();
                let n = *taken.entry(name.clone()).and_modify(|n| *n += 1).or_insert(1);
                if n > 1 {
                    name = format!("{name}#{n}").into();
                }
                out[i] = Some(name);
            }
        }
        for i in 0..out.len() {
            if out[i].is_none() {
                out[i] = match full[i] {
                    // Only ever pointed at: `HWND__`.
                    NONE => own[i].as_deref().map(Into::into),
                    d => out[d as usize].clone(),
                };
            }
        }
        self.names = out;
        self.full = full;
    }

    fn shape(&self, fields: Option<TypeIndex>) -> u64 {
        let mut h = DefaultHasher::new();
        self.members(fields, &mut |f| match f {
            TypeData::Member(m) => (m.name.as_bytes(), m.offset, self.size(m.field_type)).hash(&mut h),
            TypeData::Enumerate(e) => (e.name.as_bytes(), number(e.value)).hash(&mut h),
            TypeData::BaseClass(b) => b.offset.hash(&mut h),
            _ => {}
        });
        h.finish()
    }

    fn get(&self, i: TypeIndex) -> Option<&TypeData<'t>> {
        self.items.get(i.0.checked_sub(self.first)? as usize)?.as_ref()
    }

    /// Visit members, following lists that continue elsewhere. False when it had to give up.
    fn members(&self, fields: Option<TypeIndex>, f: &mut dyn FnMut(&TypeData<'t>)) -> bool {
        let mut at = fields;
        for _ in 0..4096 {
            let Some(TypeData::FieldList(l)) = at.and_then(|i| self.get(i)) else { return true };
            if self.budget.fetch_sub(l.fields.len() as i64 + 1, Relaxed) < 0 {
                return false;
            }
            l.fields.iter().for_each(&mut *f);
            at = l.continuation;
            if at.is_none() {
                return true;
            }
        }
        false
    }

    /// One more than the last number.
    pub fn end(&self) -> u32 {
        self.first + self.items.len() as u32
    }

    pub fn size(&self, mut i: TypeIndex) -> u64 {
        for _ in 0..32 {
            if i.0 < self.first {
                return builtin(i.0, self.ptr).1;
            }
            i = match self.get(i) {
                Some(TypeData::Class(_) | TypeData::Union(_)) => return self.definition(i).map_or(0, |t| t.size),
                Some(TypeData::Enumeration(e)) => e.underlying_type,
                Some(TypeData::Pointer(p)) => return p.attributes.size() as u64,
                Some(TypeData::Array(a)) => return a.dimensions.iter().copied().max().unwrap_or(0) as u64,
                Some(TypeData::Modifier(m)) => m.underlying_type,
                Some(TypeData::Bitfield(b)) => b.underlying_type,
                Some(TypeData::Alias(a)) => a.underlying_type,
                _ => return 0,
            };
        }
        0
    }

    fn definition(&self, i: TypeIndex) -> Option<Tag<'t>> {
        let d = *self.full.get(i.0.checked_sub(self.first)? as usize)?;
        self.items.get(d as usize)?.as_ref().and_then(tag)
    }

    pub fn name(&self, i: TypeIndex) -> Option<&Arc<str>> {
        self.names.get(i.0.checked_sub(self.first)? as usize)?.as_ref()
    }

    pub fn ty(&self, i: TypeIndex) -> Type {
        self.ty_at(i, 0)
    }

    /// Whether it is a class with a constructor or a destructor.
    pub fn made(&self, mut i: TypeIndex) -> bool {
        if let Some(TypeData::Modifier(m)) = self.get(i) {
            i = m.underlying_type;
        }
        let full = i.0.checked_sub(self.first).and_then(|n| self.full.get(n as usize));
        matches!(full.and_then(|d| self.items.get(*d as usize)), Some(Some(TypeData::Class(c))) if c.properties.constructors())
    }

    /// Whether it is a reference of C++, which is a pointer that the source never sees.
    pub fn refers(&self, i: TypeIndex) -> bool {
        matches!(self.get(i), Some(TypeData::Pointer(p)) if matches!(p.attributes.pointer_mode(), PointerMode::LValueReference | PointerMode::RValueReference))
    }

    fn ty_at(&self, i: TypeIndex, depth: u32) -> Type {
        const VOID: Type = Type::Prim(Prim::Void);
        if i.0 < self.first {
            return builtin(i.0, self.ptr).0;
        }
        if depth > 24 {
            return VOID;
        }
        let deeper = |i| self.ty_at(i, depth + 1);
        match self.get(i) {
            Some(TypeData::Class(_) | TypeData::Union(_) | TypeData::Enumeration(_)) => self.name(i).map_or(VOID, |n| Type::Named(n.clone())),
            Some(TypeData::Pointer(p)) => {
                let size = p.attributes.size();
                match p.attributes.pointer_mode() {
                    PointerMode::MemberFunction if size == 2 * self.ptr => Type::Named(MEMBER.into()),
                    PointerMode::Member | PointerMode::MemberFunction if matches!(size, 4 | 8) => Type::Prim(Prim::Hex(size)),
                    PointerMode::Member | PointerMode::MemberFunction => Type::Array(Box::new(Type::Prim(Prim::Hex(4))), size as u32 / 4),
                    _ => pointer(deeper(p.underlying_type), size, self.ptr),
                }
            }
            Some(TypeData::Array(a)) => {
                let (total, each) = (self.size(i), self.size(a.element_type));
                match (total as u32).checked_div(each as u32) {
                    Some(n) => Type::Array(Box::new(deeper(a.element_type)), n),
                    None => Type::Array(Box::new(Type::Prim(Prim::Hex(1))), total as u32),
                }
            }
            Some(TypeData::Modifier(m)) => deeper(m.underlying_type),
            Some(TypeData::Bitfield(b)) => deeper(b.underlying_type),
            Some(TypeData::Alias(a)) => deeper(a.underlying_type),
            Some(TypeData::Procedure(_) | TypeData::MemberFunction(_)) => Type::Function,
            Some(TypeData::VirtualTableShape(_)) => Type::Pointer(Box::new(Type::Function)),
            _ => VOID,
        }
    }

    /// The type as C++ would write it, short: `const char*`, `int (Foo*, float)`.
    pub fn text(&self, i: TypeIndex) -> String {
        names::cut(self.text_at(i, 0, &Cell::new(64)))
    }

    /// `left` is how many more types may be spelled out, as they can fan out without end.
    fn text_at(&self, i: TypeIndex, depth: u32, left: &Cell<u32>) -> String {
        if i.0 < self.first {
            let name = builtin(i.0, self.ptr).2;
            return if i.0 >> 8 & 0xF == 0 { name.into() } else { format!("{name}*") };
        }
        if depth > 6 || left.get() == 0 {
            return "…".into();
        }
        left.set(left.get() - 1);
        let deeper = |i| self.text_at(i, depth + 1, left);
        let params = |list: TypeIndex| match self.get(list) {
            Some(TypeData::ArgumentList(l)) => {
                let mut v: Vec<String> = l.arguments.iter().take(12).map(|a| if a.0 == 0 { "...".into() } else { deeper(*a) }).collect();
                if l.arguments.len() > 12 {
                    v.push("…".into());
                }
                v.join(", ")
            }
            _ => String::new(),
        };
        // How a function wants its arguments. In 64-bit code there is one way for all.
        let called = |a: FunctionAttributes| match a.calling_convention() {
            _ if depth > 0 || self.ptr != 4 => "",
            4 => "__fastcall ",
            7 => "__stdcall ",
            0xB => "__thiscall ",
            0x18 => "__vectorcall ",
            _ => "",
        };
        match self.get(i) {
            Some(TypeData::Class(_) | TypeData::Union(_) | TypeData::Enumeration(_)) => self.name(i).map_or("?".into(), |n| names::cut(n.to_string())),
            Some(TypeData::Pointer(p)) => {
                let mark = match p.attributes.pointer_mode() {
                    PointerMode::LValueReference => "&",
                    PointerMode::RValueReference => "&&",
                    _ => "*",
                };
                let to = deeper(p.underlying_type);
                // `int (char)` becomes `int (*)(char)`.
                match self.get(p.underlying_type) {
                    Some(TypeData::Procedure(_)) => to.replacen(" (", &format!(" ({mark})("), 1),
                    _ => to + mark,
                }
            }
            Some(TypeData::Array(a)) => match self.ty(i) {
                Type::Array(_, n) => format!("{}[{n}]", deeper(a.element_type)),
                _ => deeper(a.element_type),
            },
            Some(TypeData::Modifier(m)) if m.constant => format!("const {}", deeper(m.underlying_type)),
            Some(TypeData::Modifier(m)) if m.volatile => match deeper(m.underlying_type) {
                to if to.ends_with('*') => to + " volatile",
                of => format!("volatile {of}"),
            },
            Some(TypeData::Modifier(m)) => deeper(m.underlying_type),
            Some(TypeData::Bitfield(b)) => deeper(b.underlying_type),
            Some(TypeData::Alias(a)) => deeper(a.underlying_type),
            Some(TypeData::Procedure(p)) => format!("{} {}({})", p.return_type.map_or(String::new(), deeper), called(p.attributes), params(p.argument_list)),
            Some(TypeData::MemberFunction(p)) => format!("{} {}({})", deeper(p.return_type), called(p.attributes), params(p.argument_list)),
            Some(TypeData::VirtualTableShape(_)) => "vtable".into(),
            _ => "?".into(),
        }
    }

    /// The type behind a definition, with every field in place.
    fn def(&self, i: usize) -> Option<Def> {
        let t = self.items[i].as_ref()?;
        let name = self.names[i].clone()?;
        let own = tag(t)?;
        if let TypeData::Enumeration(e) = t {
            let size = self.size(e.underlying_type).clamp(1, 8) as u32;
            let mut values = vec![];
            let whole = self.members(own.fields, &mut |f| {
                if let TypeData::Enumerate(e) = f {
                    values.push((Arc::from(&*e.name.to_string()), number(e.value) & u64::MAX >> (64 - size * 8)));
                }
            });
            return whole.then(|| Def { name, kind: Kind::Enum { flags: is_flags(&values), values }, size, align: size });
        }
        let size = u32::try_from(own.size).ok()?;
        let mut fields: Vec<Field> = vec![];
        let whole = self.members(own.fields, &mut |f| {
            let mut add = |name: &str, ty: Type, offset: u64, len: u64, bits| {
                if offset + len <= size as u64 {
                    fields.push(Field { name: name.into(), ty, offset: offset as u32, bits });
                }
            };
            match f {
                TypeData::Member(m) => {
                    let len = self.size(m.field_type);
                    let bits = match self.get(m.field_type) {
                        Some(TypeData::Bitfield(b)) => Some((b.position, b.length)),
                        _ => None,
                    };
                    let name = m.name.to_string();
                    let ty = match self.ty(m.field_type) {
                        // Numbers nobody reads in decimal.
                        Type::Prim(Prim::Int(n, false)) if bits.is_none() && ["flag", "mask"].iter().any(|w| name.to_ascii_lowercase().contains(w)) => Type::Prim(Prim::Hex(n)),
                        t => t,
                    };
                    if m.offset < 1 << 32 {
                        add(&name, ty, m.offset, len, bits);
                    }
                }
                // An empty base takes no room of its own.
                TypeData::BaseClass(b) if self.size(b.base_class) > 1 => {
                    let ty = self.ty(b.base_class);
                    let Type::Named(n) = &ty else { return };
                    let short = last(n).to_string();
                    add(&short, ty, b.offset as u64, self.size(b.base_class), None);
                }
                TypeData::VirtualFunctionTablePointer(_) => add("__vfptr", Type::Pointer(Box::new(Type::Pointer(Box::new(Type::Function)))), 0, self.ptr as u64, None),
                TypeData::VirtualBaseClass(b) if b.direct => add("__vbptr", Type::Pointer(Box::new(Type::Prim(Prim::Int(4, true)))), b.base_pointer_offset as u64, self.ptr as u64, None),
                _ => {}
            }
        });
        if !whole {
            return None;
        }
        // Compilers list bases, then the table pointer, then members.
        if let Some(v) = fields.iter().position(|f| &*f.name == "__vfptr") {
            let v = fields.remove(v);
            if !fields.iter().any(|f| f.offset == 0 && matches!(f.ty, Type::Named(_)) && f.bits.is_none()) {
                fields.insert(0, v);
            }
        }
        if let Some(v) = fields.iter().position(|f| &*f.name == "__vbptr") {
            let at = fields[v].offset;
            let mut n = 0;
            fields.retain(|f| &*f.name != "__vbptr" || { n += 1; n == 1 && f.offset == at });
        }
        let kind = match t {
            _ if is_guid(&fields, size) => Kind::Alias(Type::Prim(Prim::Guid)),
            _ if is_filetime(&fields, size) => Kind::Alias(Type::Prim(Prim::FileTime)),
            TypeData::Union(_) => Kind::Union(fields),
            _ => Kind::Struct(fields),
        };
        Some(Def { name, kind, size, align: 0 })
    }

    pub fn library(&self, name: String, typedefs: &[(u32, String)], known: &TypeLib, token: &Token) -> TypeLib {
        let defs: Vec<Def> = (0..self.full.len())
            .into_par_iter()
            .with_min_len(256)
            .filter(|&i| self.full[i] == i as u32 && !token.cancelled())
            .filter_map(|i| catch_unwind(AssertUnwindSafe(|| self.def(i))).ok().flatten())
            .collect();
        let mut lib = TypeLib::new(name, self.ptr);
        defs.into_iter().for_each(|d| lib.insert(d));
        if self.items.iter().flatten().any(|t| matches!(t, TypeData::Pointer(p) if p.attributes.pointer_mode() == PointerMode::MemberFunction && p.attributes.size() == 2 * self.ptr)) {
            let field = |name: &str, ty, offset| Field { name: name.into(), ty, offset, bits: None };
            let fields = vec![field("function", Type::Pointer(Box::new(Type::Function)), 0), field("offset", Type::Prim(Prim::Int(4, true)), self.ptr as u32)];
            lib.insert(Def { name: MEMBER.into(), kind: Kind::Struct(fields), size: 2 * self.ptr as u32, align: self.ptr as u32 });
        }
        for (t, name) in self.items.iter().zip(&self.names) {
            if let (Some(TypeData::Enumeration(e)), Some(name)) = (t, name)
                && matches!(self.ty(e.underlying_type), Type::Prim(Prim::Int(_, true) | Prim::Char(1)))
            {
                lib.signed.insert(name.clone());
            }
        }
        let place: HashMap<Arc<str>, usize> = lib.defs.iter().enumerate().map(|(i, d)| (d.name.clone(), i)).collect();
        let mut done = vec![0u32; lib.defs.len()];
        for i in 0..lib.defs.len() {
            align(&lib, &place, i, &mut done, 0);
        }
        for (d, a) in lib.defs.iter_mut().zip(done) {
            d.align = a;
        }
        let spelled = |n: &str| lib.get(n).is_some() || known.get(n).is_some();
        let mut extra = vec![];
        if !spelled("HRESULT") {
            extra.push(Def { name: "HRESULT".into(), kind: Kind::Alias(Type::Prim(Prim::Hex(4))), size: 4, align: 4 });
        }
        for (i, name) in typedefs {
            let ty = self.ty(TypeIndex(*i));
            let size = self.size(TypeIndex(*i)) as u32;
            if size == 0 || name.contains('<') || spelled(name) || matches!(&ty, Type::Named(n) if **n == **name) {
                continue;
            }
            let align = type_align(&lib, &ty);
            extra.push(Def { name: name.as_str().into(), kind: Kind::Alias(ty), size, align });
        }
        extra.into_iter().for_each(|d| lib.insert(d));
        lib
    }
}

/// `Base` of `ns::Base` and `Tree<int>` of `ns::Tree<int>`.
fn last(name: &str) -> &str {
    let head = name.find('<').unwrap_or(name.len());
    name[..head].rfind("::").map_or(name, |i| &name[i + 2..])
}

fn is_guid(f: &[Field], size: u32) -> bool {
    size == 16 && f.len() == 4 && f.iter().zip([("data1", 0), ("data2", 4), ("data3", 6), ("data4", 8)]).all(|(f, (n, at))| f.name.eq_ignore_ascii_case(n) && f.offset == at)
}

fn is_filetime(f: &[Field], size: u32) -> bool {
    size == 8 && f.len() == 2 && &*f[0].name == "dwLowDateTime" && &*f[1].name == "dwHighDateTime"
}

fn type_align(lib: &TypeLib, ty: &Type) -> u32 {
    match ty {
        Type::Named(n) => lib.get(n).map_or(1, |d| d.align.max(1)),
        Type::Array(t, _) => type_align(lib, t),
        Type::Pointer(_) | Type::List(..) => lib.ptr as u32,
        Type::Offset(_, size, _) => *size as u32,
        Type::Counted(t, _) => type_align(lib, t),
        Type::Prim(Prim::Guid | Prim::FileTime) => 4,
        Type::Prim(p) => (p.size() as u32).max(1),
        Type::Function => 1,
    }
}

/// Alignment is not recorded: take what the fields need, less if they are packed.
fn align(lib: &TypeLib, place: &HashMap<Arc<str>, usize>, i: usize, done: &mut [u32], depth: u32) -> u32 {
    if done[i] != 0 || depth > 32 {
        return done[i].max(1);
    }
    let def = &lib.defs[i];
    let mut need = |ty: &Type| {
        let mut ty = ty;
        while let Type::Array(t, _) = ty {
            ty = t;
        }
        match ty {
            Type::Named(n) => place.get(n).map_or(1, |&i| align(lib, place, i, done, depth + 1)),
            t => type_align(lib, t),
        }
    };
    let a = match &def.kind {
        Kind::Struct(f) | Kind::Union(f) => {
            let widest = f.iter().map(|f| need(&f.ty)).max().unwrap_or(1);
            let low = f.iter().filter(|f| f.bits.is_none()).fold(def.size, |a, f| a | if f.offset % need(&f.ty) != 0 { f.offset } else { 0 });
            if low == 0 { widest } else { widest.min(1 << low.trailing_zeros().min(31)) }
        }
        Kind::Alias(t) => need(t),
        Kind::Enum { .. } => def.size,
    };
    done[i] = a;
    a
}
