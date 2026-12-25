//! Class names, vtables and hierarchies from run-time type information, first of all that of
//! Visual C++. `itanium` reads the other kind.
use super::{
    code::{Ctx, Seen},
    itanium, tables, thunks, undname,
    view::{Names, View, word},
};
use crate::{
    core::jobs::Token,
    re::types::{Mark, Origin, Prim, Type},
};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

pub struct Class {
    pub name: String,
    pub raw: String,
    pub descriptor: u64,
    pub hierarchy: u64,
    /// Every base, nearest first: type descriptor, offset in the object if fixed, and how
    /// many entries after it are its own bases.
    pub bases: Vec<(u64, Option<u32>, u32)>,
}

pub struct Table {
    pub va: u64,
    pub functions: Vec<u64>,
    /// Index into `classes`.
    pub class: usize,
    /// Where in the object the pointer to this table sits.
    pub offset: u32,
    pub locator: u64,
}

#[derive(Default)]
pub struct Rtti {
    pub classes: Vec<Class>,
    /// By address.
    pub tables: Vec<Table>,
    /// Type descriptors of classes without a vtable, such as thrown types.
    pub others: Vec<(u64, String, String)>,
    pub itanium: bool,
    /// `type_info`'s own vtable, which every type descriptor starts with.
    pub type_info: Option<u64>,
}

const MAX_CLASSES: usize = 1 << 17;
const STEP: usize = 1 << 20;

/// Offsets of aligned words for which `f` holds, in every part of the file.
pub fn scan(view: &View, step: usize, token: &Token, f: impl Fn(&[u8], u64) -> bool + Sync) -> Vec<u64> {
    let jobs: Vec<(u64, &[u8], usize)> = view.parts.iter().flat_map(|p| (0..p.data.len()).step_by(STEP).map(|o| (p.va, &p.data[..], o))).collect();
    let mut v: Vec<u64> = jobs
        .par_iter()
        .filter(|_| !token.cancelled())
        .flat_map_iter(|&(va, data, from)| {
            let skew = (va.wrapping_neg() % step as u64) as usize;
            let f = &f;
            (from.next_multiple_of(step) + skew..(from + STEP).min(data.len())).step_by(step).filter(move |&o| f(&data[o..], va + o as u64)).map(move |o| va + o as u64)
        })
        .collect();
    v.truncate(MAX_CLASSES * 4);
    v
}

pub fn find(view: &View, token: &Token) -> Rtti {
    let out = if view.pe { msvc(view, token) } else { Rtti::default() };
    if out.tables.is_empty() { itanium::find(view, token).unwrap_or(out) } else { out }
}

fn msvc(view: &View, token: &Token) -> Rtti {
    let mut out = Rtti::default();
    let p = view.ptr;
    // Type descriptor: vtable of type_info, a spare pointer, then the encoded name.
    let mut types: HashMap<u64, String> = HashMap::new();
    let mut tops: HashMap<u64, usize> = HashMap::new();
    for part in view.parts.iter().filter(|p| !p.exec || p.write) {
        for i in memchr::memmem::find_iter(&part.data, b".?A") {
            let Some(at) = (part.va + i as u64).checked_sub(2 * p as u64) else { continue };
            if at % p as u64 != 0 || types.len() >= MAX_CLASSES {
                continue;
            }
            let (Some(top), Some(spare), Some(raw)) = (view.word(at), view.word(at + p as u64), view.text(part.va + i as u64, 4096)) else { continue };
            if spare != 0 || (top != 0 && view.part(top).is_none()) || !matches!(raw.as_bytes().get(3), Some(b'V' | b'U' | b'T' | b'W')) {
                continue;
            }
            *tops.entry(top).or_default() += 1;
            types.insert(at, raw.to_string());
        }
    }
    if types.is_empty() {
        return out;
    }
    // They all start with the same pointer.
    let top = tops.into_iter().max_by_key(|t| t.1).map(|t| t.0);
    out.type_info = top.filter(|&t| view.word(t).is_some_and(|f| view.is_code(f)));

    let u32_at = |b: &[u8], o: usize| b.get(o..o + 4).map(|c| u32::from_le_bytes(c.try_into().unwrap()));
    let address = |v: u32| if p == 8 { view.base.wrapping_add(v as u64) } else { v as u64 };
    let locators = scan(view, 4, token, |b, va| {
        // Complete object locator: signature, offset, construction offset, type, hierarchy, self.
        let signature = (p == 8) as u32;
        u32_at(b, 0) == Some(signature)
            && u32_at(b, 12).is_some_and(|t| t != 0 && types.contains_key(&address(t)))
            && (p == 4 || u32_at(b, 20).is_some_and(|s| address(s) == va))
            && u32_at(b, 16).is_some_and(|h| h != 0 && u32_at(view.tail(address(h)).unwrap_or_default(), 0) == Some(0))
    });
    if !locators.is_empty() {
        let set: HashSet<u64> = locators.iter().copied().collect();
        let (low, high) = (locators[0], locators.iter().copied().max().unwrap_or(0));
        let refs = scan(view, p, token, |b, _| b.len() > p && (low..=high).contains(&word(b, p)) && set.contains(&word(b, p)));
        let mut index: HashMap<u64, usize> = HashMap::new();
        for (k, &at) in refs.iter().enumerate() {
            let va = at + p as u64;
            let Some(locator) = view.word(at) else { continue };
            let (Some(offset), Some(ty), Some(chd)) = (view.u32(locator + 4), view.u32(locator + 12), view.u32(locator + 16)) else { continue };
            let descriptor = address(ty);
            let functions = functions(view, va, refs.get(k + 1).copied().unwrap_or(u64::MAX));
            if functions.is_empty() || offset > 1 << 20 {
                continue;
            }
            let class = *index.entry(descriptor).or_insert_with(|| {
                let raw = types[&descriptor].clone();
                out.classes.push(Class { name: undname::msvc(&raw).unwrap_or_else(|| readable(&raw)), raw, descriptor, hierarchy: address(chd), bases: bases(view, address(chd), &types) });
                out.classes.len() - 1
            });
            out.tables.push(Table { va, functions, class, offset, locator });
        }
    }
    let used: HashSet<u64> = out.classes.iter().map(|c| c.descriptor).collect();
    out.others = types.into_iter().filter(|t| !used.contains(&t.0)).map(|(va, raw)| (va, undname::msvc(&raw).unwrap_or_else(|| readable(&raw)), raw)).collect();
    out.others.sort_unstable();
    out
}

/// A name we cannot decode still tells more than an address.
fn readable(raw: &str) -> String {
    super::super::debug::demangle(raw).unwrap_or_else(|| raw.trim_start_matches(".?A").get(1..).unwrap_or(raw).trim_end_matches('@').to_string())
}

pub fn functions(view: &View, va: u64, end: u64) -> Vec<u64> {
    let p = view.ptr as u64;
    (0..(end.saturating_sub(va) / p).min(4096)).map_while(|k| view.word(va + k * p).filter(|&f| view.is_code(f))).collect()
}

fn bases(view: &View, hierarchy: u64, types: &HashMap<u64, String>) -> Vec<(u64, Option<u32>, u32)> {
    let address = |va: u64| view.u32(va).map(|v| if view.ptr == 8 { view.base.wrapping_add(v as u64) } else { v as u64 });
    let (Some(n), Some(list)) = (view.u32(hierarchy + 8), address(hierarchy + 12)) else { return vec![] };
    // The first entry is the class itself.
    (1..n.min(1024) as u64)
        .map_while(|k| {
            let b = address(list + k * 4)?;
            let ty = address(b).filter(|t| types.contains_key(t))?;
            let fixed = view.u32(b + 12)? == u32::MAX;
            Some((ty, view.u32(b + 8).filter(|_| fixed), view.u32(b + 4)?))
        })
        .collect()
}

impl Rtti {
    /// Other tables may follow without a gap. Those that code uses mark where to stop.
    pub fn trim(&mut self, seen: &Seen, ptr: usize) {
        let mut stops: Vec<u64> = seen.objects.iter().map(|o| o.table).collect();
        stops.sort_unstable();
        for t in &mut self.tables {
            if let Some(&s) = stops.get(stops.partition_point(|&s| s <= t.va)) {
                t.functions.truncate(((s - t.va) as usize).div_ceil(ptr));
            }
        }
    }

    fn table_name(&self) -> &'static str {
        if self.itanium { "vtable" } else { "vftable" }
    }

    /// Names for vtables and the structures behind them.
    pub fn name(&self, ctx: &Ctx, names: &mut Names, marks: &mut Vec<Mark>) {
        let label: HashMap<u64, &str> = self.classes.iter().map(|c| (c.descriptor, c.name.as_str())).chain(self.others.iter().map(|o| (o.0, o.1.as_str()))).collect();
        let mut push = |va: u64, name: String, detail: String, raw: Option<&str>| {
            names.push(crate::re::image::Symbol { va, name, detail, raw: raw.map(Into::into), ..Default::default() });
        };
        for t in &self.tables {
            let c = &self.classes[t.class];
            // Direct bases: step over what each brings along.
            let (mut k, mut direct) = (0usize, vec![]);
            while let Some(b) = c.bases.get(k).filter(|_| direct.len() < 16) {
                direct.extend(label.get(&b.0).copied());
                k += b.2 as usize + 1;
            }
            let derives = if direct.is_empty() { String::new() } else { format!(" : {}", direct.join(", ")) };
            // A class with several bases has a table for each.
            let base = (t.offset > 0).then(|| c.bases.iter().find(|b| b.1 == Some(t.offset)).and_then(|b| label.get(&b.0)));
            let part = match base {
                None => String::new(),
                Some(Some(b)) => format!("{{for {b}}}"),
                Some(None) => format!("{{at +{:X}}}", t.offset),
            };
            let count = t.functions.len();
            push(t.va, format!("{}::{}{part}", c.name, self.table_name()), format!("class {}{derives}; {count} virtual function{}", c.name, if count == 1 { "" } else { "s" }), None);
            marks.extend(tables::mark(ctx, t.va, count, self.table_name().into(), "found through run-time type information"));
            if self.itanium {
                push(c.descriptor, format!("{}::typeinfo", c.name), "Run-time type information".into(), Some(&c.raw));
                continue;
            }
            push(t.locator, format!("{}::RTTI_object_locator{part}", c.name), "Run-time type information".into(), None);
            push(c.descriptor, format!("{}::RTTI_type_descriptor", c.name), "Run-time type information".into(), Some(&c.raw));
            push(c.hierarchy, format!("{}::RTTI_class_hierarchy", c.name), format!("{} base classes", c.bases.len()), None);
            marks.extend(ctx.view.off(t.locator).map(|o| {
                let n = if ctx.view.ptr == 8 { 6 } else { 5 };
                Mark { range: o..o + n * 4, ty: Type::Array(Box::new(Type::Prim(Prim::Hex(4))), n as u32), name: "RTTI object locator".into(), origin: Origin::Derived, confidence: 0.98, why: "a vtable points here".into() }
            }));
        }
        for (va, name, raw) in &self.others {
            push(*va, format!("{name}::{}", if self.itanium { "typeinfo" } else { "RTTI_type_descriptor" }), "Run-time type information".into(), Some(raw));
        }
        if let Some(t) = self.type_info {
            push(t, "type_info::vftable".into(), "Every RTTI type descriptor points here".into(), None);
        }
    }

    /// Names for virtual functions, and for the destructors and constructors that vtables
    /// give away.
    pub fn methods(&self, view: &View, seen: &Seen, names: &mut Names) {
        let by: HashMap<u64, &super::code::Function> = seen.functions.iter().filter(|f| f.vtable.is_some()).map(|f| (f.start, f)).collect();
        let table: HashMap<u64, usize> = self.tables.iter().enumerate().map(|(i, t)| (t.va, i)).collect();
        // Every place a function appears in.
        let mut uses: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
        for (i, t) in self.tables.iter().enumerate() {
            for (k, &f) in t.functions.iter().enumerate() {
                uses.entry(thunks::settle(view, f)).or_default().push((i, k));
            }
        }
        let class_of = |vt: u64| table.get(&vt).map(|&i| self.tables[i].class);
        // Only destructors put back their own class's vtable in a virtual function.
        for (&f, list) in &uses {
            if let Some(func) = by.get(&f)
                && let Some((first, last)) = func.vtable
                && let Some(class) = class_of(first)
                && list.iter().any(|u| self.tables[u.0].class == class)
            {
                let name = &self.classes[class].name;
                if func.tests_flag && !self.itanium {
                    names.add(f, format!("{name}::scalar_deleting_destructor"), "Virtual, puts back its class's vtable and checks whether to free");
                } else if first == last || !func.returns_this || self.itanium {
                    names.add(f, format!("{name}::~{}", short(name)), "Virtual, puts back its class's vtable");
                }
            }
        }
        for func in seen.functions.iter().filter(|f| !self.itanium && f.sure && f.returns_this && !uses.contains_key(&f.start)) {
            // The constructor of a derived class runs those of its bases first, so its own
            // vtable is the last one stored.
            if let Some((_, last)) = func.vtable
                && let Some(class) = class_of(last)
            {
                let name = &self.classes[class].name;
                names.add(func.start, format!("{name}::{}", short(name)), "Constructor: stores the vtable and returns the object");
            }
        }
        let ancestors: Vec<HashSet<u64>> = self.classes.iter().map(|c| c.bases.iter().map(|b| b.0).collect()).collect();
        for (f, list) in uses {
            // Linkers fold equal functions, so one may sit in tables that have nothing in common.
            let (_, slot) = list[0];
            if list.len() > 256 || list.iter().any(|u| u.1 != slot || self.tables[u.0].offset != self.tables[list[0].0].offset) {
                continue;
            }
            let owner = list.iter().map(|u| self.tables[u.0].class).find(|&c| list.iter().all(|u| self.tables[u.0].class == c || ancestors[self.tables[u.0].class].contains(&self.classes[c].descriptor)));
            if let Some(c) = owner {
                let t = &self.tables[list[0].0];
                let part = if t.offset > 0 { format!("{{at +{:X}}}", t.offset) } else { String::new() };
                names.add(f, format!("{}::vfunc_{slot}{part}", self.classes[c].name), format!("Entry {slot} of {}::{}", self.classes[c].name, self.table_name()));
            }
        }
    }
}

/// Last part of a qualified name, without template arguments.
fn short(name: &str) -> &str {
    let mut depth = 0;
    let mut from = 0;
    let mut end = name.len();
    for (i, c) in name.char_indices() {
        match c {
            '<' => {
                if depth == 0 && i > from {
                    end = i;
                }
                depth += 1;
            }
            '>' => depth -= 1,
            ':' if depth == 0 => (from, end) = (i + 1, name.len()),
            _ => {}
        }
    }
    &name[from..end.max(from)]
}
