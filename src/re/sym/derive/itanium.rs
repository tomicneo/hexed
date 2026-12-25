//! The same as `rtti` for programs of GCC and Clang, whose C++ ABI is known as Itanium's:
//! MinGW on Windows, and other systems where addresses are fixed when linking.
use super::{
    rtti::{Class, Rtti, Table, functions, scan},
    view::{View, word},
};
use crate::core::jobs::Token;
use std::collections::HashMap;

/// How far an object's part can be from its start.
const REACH: i64 = 1 << 20;

/// What a type descriptor has after its name depends on its own class.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    /// One base at the start of the object.
    Single,
    Multiple,
}

pub fn find(view: &View, token: &Token) -> Option<Rtti> {
    let own = |text: &str| Some(if text.contains("20__si_class_type_info") { Kind::Single } else if text.contains("21__vmi_class_type_info") { Kind::Multiple } else if text.contains("17__class_type_info") { Kind::Plain } else { return None });
    if !view.parts.iter().any(|p| memchr::memmem::find(&p.data, b"class_type_infoE").is_some()) {
        return None;
    }
    let p = view.ptr;
    let image = view.image?;
    let (low, high) = (view.parts.first()?.va, view.parts.last()?.end);
    let inside = |v: u64| (low..high).contains(&v);
    let at = |b: &[u8], i: usize| word(&b[i * p..], p);
    let signed = |v: u64| if p == 4 { v as u32 as i32 as i64 } else { v as i64 };
    // Descriptor: address in the vtable of its class, name, bases.
    let found = scan(view, p, token, |b, _| {
        b.len() >= 2 * p && inside(at(b, 0)) && inside(at(b, 1)) && view.is_constant(at(b, 1)) && view.text(at(b, 1), 4096).is_some_and(encoded)
    });
    let texts: HashMap<u64, &str> = found.iter().filter_map(|&d| Some((d, view.text(view.word(d + p as u64)?, 4096)?))).collect();
    // Which class it is of, by the name of that class or of the import that stands for it.
    let mut kinds: HashMap<u64, Option<Kind>> = HashMap::new();
    let mut types: HashMap<u64, Kind> = HashMap::new();
    for &d in &found {
        let top = view.word(d)?;
        let kind = *kinds.entry(top).or_insert_with(|| {
            let named = image.name_at(top.wrapping_sub(2 * p as u64)).filter(|s| s.contains("__cxxabiv1"));
            named.or_else(|| view.word(top.wrapping_sub(p as u64)).and_then(|d| texts.get(&d).copied())).and_then(own)
        });
        types.extend(kind.map(|k| (d, k)));
    }
    if types.is_empty() {
        return None;
    }
    let bases = |d: u64| -> Vec<(u64, Option<u32>)> {
        let at = d + 2 * p as u64;
        match types[&d] {
            Kind::Plain => vec![],
            Kind::Single => view.word(at).map(|b| (b, Some(0))).into_iter().collect(),
            Kind::Multiple => (0..view.u32(at + 4).unwrap_or(0).min(256) as u64)
                .map_while(|k| {
                    let at = at + 8 + k * 2 * p as u64;
                    let (base, flags) = (view.word(at)?, signed(view.word(at + p as u64)?));
                    // Bit 0: a virtual base, whose place is only known at run time.
                    Some((base, u32::try_from(flags >> 8).ok().filter(|_| flags & 1 == 0)))
                })
                .collect(),
        }
    };
    // Every base of a class, each followed by its own.
    let all = |d: u64| {
        let mut out: Vec<(u64, Option<u32>, u32)> = vec![];
        fn walk(d: u64, at: Option<u32>, depth: u32, bases: &dyn Fn(u64) -> Vec<(u64, Option<u32>)>, known: &dyn Fn(u64) -> bool, out: &mut Vec<(u64, Option<u32>, u32)>) {
            for (b, o) in bases(d).into_iter().filter(|b| known(b.0)) {
                if depth > 32 || out.len() >= 1024 {
                    return;
                }
                let (k, at) = (out.len(), at.zip(o).and_then(|(a, o)| a.checked_add(o)));
                out.push((b, at, 0));
                walk(b, at, depth + 1, bases, known, out);
                out[k].2 = (out.len() - k - 1) as u32;
            }
        }
        walk(d, Some(0), 0, &bases, &|b| types.contains_key(&b), &mut out);
        out
    };
    let mut out = Rtti { itanium: true, ..Default::default() };
    // Vtable: distance to the start of the object, descriptor, functions.
    let refs = scan(view, p, token, |b, va| {
        b.len() >= 2 * p && inside(at(b, 0)) && types.contains_key(&at(b, 0)) && view.is_code(at(b, 1)) && view.word(va.wrapping_sub(p as u64)).is_some_and(|o| (-REACH..=0).contains(&signed(o)))
    });
    let mut index: HashMap<u64, usize> = HashMap::new();
    for &at in &refs {
        let (Some(descriptor), Some(up)) = (view.word(at), view.word(at.wrapping_sub(p as u64))) else { continue };
        let class = *index.entry(descriptor).or_insert_with(|| {
            let raw = format!("_ZTS{}", texts[&descriptor].trim_start_matches('*'));
            out.classes.push(Class { name: readable(&raw), raw, descriptor, hierarchy: 0, bases: all(descriptor) });
            out.classes.len() - 1
        });
        let va = at + p as u64;
        out.tables.push(Table { va, functions: functions(view, va, u64::MAX), class, offset: -signed(up) as u32, locator: 0 });
    }
    out.others = types.keys().filter(|d| !index.contains_key(d)).map(|&d| {
        let raw = format!("_ZTS{}", texts[&d].trim_start_matches('*'));
        (d, readable(&raw), raw)
    }).collect();
    out.others.sort_unstable();
    Some(out)
}

/// Whether text looks like the encoded name of a class: `3Foo`, `N3foo3BarE`, `St9exception`.
fn encoded(s: &str) -> bool {
    let s = s.trim_start_matches('*');
    let b = s.as_bytes();
    let ok = match b {
        [b'1'..=b'9', ..] => true,
        [b'N', b'1'..=b'9' | b'S' | b'K', .., b'E'] => true,
        [b'S', b't', b'1'..=b'9', ..] => true,
        _ => false,
    };
    ok && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'$')) && plain(s).is_some_and(|p| !p.1.is_empty() || p.0)
}

/// The names in `s` and whether they are all of it.
fn plain(s: &str) -> Option<(bool, Vec<&str>)> {
    let nested = s.strip_prefix('N').and_then(|s| s.strip_suffix('E'));
    let mut rest = nested.unwrap_or(s);
    let mut parts = vec![];
    if let Some(r) = rest.strip_prefix("St") {
        parts.push("std");
        rest = r;
    }
    let std = parts.len();
    while !rest.is_empty() {
        // Without `N..E` around them there is only one, perhaps with template arguments.
        if nested.is_none() && parts.len() > std {
            return rest.starts_with('I').then_some((false, parts));
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        // Templates and the like.
        let Some(n) = rest[..digits].parse::<usize>().ok() else { return Some((false, parts)) };
        let name = rest.get(digits..digits.checked_add(n)?).filter(|n| n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))?;
        parts.push(if name.starts_with("_GLOBAL_") { "(anonymous namespace)" } else { name });
        rest = &rest[digits + n..];
    }
    Some((parts.len() > 1 || nested.is_none(), parts))
}

fn readable(raw: &str) -> String {
    let s = raw.trim_start_matches("_ZTS");
    if let Some((true, parts)) = plain(s) {
        return parts.join("::");
    }
    super::super::debug::demangle(raw).map_or_else(|| s.to_string(), |d| d.trim_start_matches("typeinfo name for ").to_string())
}

#[test]
fn names() {
    assert_eq!(readable("_ZTSN6shapes6SquareE"), "shapes::Square");
    assert_eq!(readable("_ZTSSt9exception"), "std::exception");
    assert_eq!(readable("_ZTSN12_GLOBAL__N_13FooE"), "(anonymous namespace)::Foo");
    for bad in ["NONE", "12", "3Fo", "9", "Name", "1.2.3", "99999999999999999999a", ""] {
        assert!(!encoded(bad), "{bad}");
    }
    assert!(encoded("St12_Vector_baseIiSaIiEE") && encoded("*3Foo"));
}
