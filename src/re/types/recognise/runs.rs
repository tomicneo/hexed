//! Tables of pointers: vtables, jump tables, lists of strings.
use super::*;
use view::Look;

const LIMIT: usize = 4096;
/// How far from the cursor to follow one, each way.
const NEAR: usize = 128;

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Code,
    Ascii,
    Wide,
}

fn class(v: &View, i: usize) -> Option<Class> {
    let x = v.ptr(i)?;
    // The relocations of a file list every address in it.
    if v.va_of(i).zip(v.space.image).and_then(|(va, image)| image.relocates(va)) == Some(false) {
        return None;
    }
    // Only addresses that can be followed prove anything.
    let Look::In(s, at) = v.space.look(x) else { return None };
    if s.exec {
        return Some(Class::Code);
    }
    let (wide, n) = v.space.measure(at?)?;
    // The middle of a longer text is not what a table would point to.
    let before = at?.checked_sub(1).and_then(|b| v.space.snap.byte(b)).unwrap_or(0);
    (n >= 3 && (before == 0 || !view::printable(before))).then_some(if wide { Class::Wide } else { Class::Ascii })
}

/// The class a vtable at `i` belongs to: MSVC puts a pointer to its RTTI in front.
fn owner(v: &View, i: usize) -> Option<String> {
    let x = v.ptr(i.checked_sub(v.space.ptr)?)?;
    matches!(v.space.look(x), Look::In(s, _) if !s.exec).then(|| formats::locator(v.space, x))?
}

fn has_name(v: &View, i: usize) -> bool {
    v.va_of(i).is_some_and(|a| v.space.image.is_some_and(|m| m.name_at(a).is_some()))
}

fn mark(v: &View, from: usize, n: usize, c: Class) -> Option<Mark> {
    let w = v.space.ptr;
    let at = v.start + from as u64;
    let step = |i: usize| v.ptr(from + (i + 1) * w).unwrap_or(0).wrapping_sub(v.ptr(from + i * w).unwrap_or(0));
    let (inner, bits, name, why) = match c {
        Class::Code => match owner(v, from) {
            Some(o) => (Type::Function, 60.0, format!("vtable of {o}"), format!("{n} pointers to code, with the RTTI of {o} in front")),
            // On 32 bits, numbers in the range of a big image are not rare.
            // Evenly spaced addresses are of data that happens to be in a code section.
            None if n >= 3 && !(1..n - 1).all(|i| step(i) == step(0) && step(0) != 0) => (Type::Function, 8.0 + n.min(8) as f32 * v.space.worth(v.at(from)?) * 0.7, String::new(), format!("{n} pointers to code in a row")),
            None => return None,
        },
        _ if n < 3 => return None,
        _ => {
            let wide = c == Class::Wide;
            let inner = Type::Prim(Prim::Char(1 + wide as u8));
            (inner, 24.0 + n.min(8) as f32 * 4.0, String::new(), format!("{n} pointers in a row, each to a string"))
        }
    };
    Some(Mark { range: at..at + (n * w) as u64, ty: array(Type::Pointer(Box::new(inner)), n as u64), name, origin: Origin::Guess, confidence: confidence(bits), why })
}

/// The table of pointers around position `here`.
pub fn at(v: &View, here: usize) -> Option<Mark> {
    v.va?;
    let w = v.space.ptr;
    let base = here.checked_sub(((v.place() + here as u64) % w as u64) as usize)?;
    let c = class(v, base).filter(|_| !v.exec)?;
    let (mut from, mut to) = (base, base + w);
    // A name, or RTTI in front, begins a new table.
    while from >= w && (base - from) / w < NEAR && !(c == Class::Code && (owner(v, from).is_some() || has_name(v, from))) && class(v, from - w) == Some(c) {
        from -= w;
    }
    while (to - base) / w < NEAR && !(c == Class::Code && has_name(v, to)) && class(v, to) == Some(c) {
        to += w;
    }
    mark(v, from, (to - from) / w, c)
}

/// Every table that starts before `stop`.
pub fn all(v: &View, stop: usize, out: &mut Vec<Mark>) {
    if v.va.is_none() {
        return;
    }
    let w = v.space.ptr;
    let mut i = (v.place().next_multiple_of(w as u64) - v.place()) as usize;
    // Skip the rest of a table that began in the stretch before this one.
    let before = v.start.checked_sub(w as u64).filter(|_| v.va.is_some_and(|a| v.space.image.is_some_and(|m| m.section_of(a).is_some_and(|s| s.va < a))));
    if let Some(p) = before {
        let b = v.space.peek(p, w as u64);
        let x = View { buf: &b, start: p, va: v.va.map(|a| a - w as u64), ..*v };
        if let Some(c) = class(&x, 0) {
            while i < stop && class(v, i) == Some(c) {
                i += w;
            }
        }
    }
    while i < stop {
        let Some(c) = class(v, i) else {
            i += w;
            continue;
        };
        let mut n = 1;
        while n < LIMIT && class(v, i + n * w) == Some(c) && !(c == Class::Code && has_name(v, i + n * w)) {
            n += 1;
        }
        out.extend(mark(v, i, n, c).filter(|m| m.confidence >= SURE));
        i += n * w;
    }
}
