//! Numbers that lead somewhere: what they count from, where that is, and what lies there.
//!
//! What a type says is certain. Where no type speaks, the values have to prove it: see `table`
//! for runs of numbers and `bases` for modules without headers. A single number proves nothing
//! and is only offered.
use super::types::{Anchor, Env, Mark, Marks, Origin, Place, Prim, Type, read};
use land::{Kind, begins};
use std::ops::Range;

pub mod bases;
mod code;
pub mod exports;
mod into;
pub mod land;
pub mod module;
mod table;

pub use into::into;
pub use table::{Beside, Cell, Row, Table, table};

/// What links are looked for in.
#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub env: Env<'a>,
    /// What is known to be where. May be empty.
    pub marks: &'a Marks,
    /// A place in the file that the user counts from.
    pub here: Option<u64>,
}

impl Input<'_> {
    /// The same for what lies at `pos`, which may be in a program inside of the file.
    fn at(&self, pos: u64) -> Self {
        Self { env: self.env.at(pos), ..*self }
    }
}

/// What a number counts from.
#[derive(Clone, PartialEq, Debug)]
pub enum From {
    /// Zero, the start of the module, the field itself and so on.
    Anchor(Anchor),
    /// A place that no type can name: one the user picked, the start of a table, the page of a
    /// relocation or the end of an instruction.
    Place,
    /// It is the number of an entry of this table.
    Index(Range<u64>),
}

/// A number that leads somewhere.
#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    /// The number.
    pub at: Range<u64>,
    pub from: From,
    /// What it counts from: an address, or a place in the file for what has none.
    pub base: u64,
    /// Where it leads, in the same terms.
    pub to: u64,
    /// The same as a place in the file. None if nothing of it is there.
    pub target: Option<u64>,
    /// Mark the number with this type and it reads this way for good.
    pub ty: Option<Type>,
    /// The field that says how many things lie there, and what it says.
    pub count: Option<(Range<u64>, u64)>,
    /// What lies there, in a few words. May be empty.
    pub say: String,
    /// 1 if a type says so. Below `CERTAIN` it is a guess and must look like one.
    pub sure: f32,
    pub why: String,
}

/// Links at least this sure may be marked in the bytes.
pub const CERTAIN: f32 = 0.9;

/// The surest that numbers get which the user calls plain numbers.
const OFFERED: f32 = 0.85;

/// Entries of a table looked at around a single number.
const AROUND: u64 = 64;

pub(crate) fn uint(input: &Input, at: u64, size: u64) -> Option<u64> {
    let end = at.checked_add(size).filter(|&e| e <= input.env.snap.len())?;
    let b = input.env.snap.slice(at..end);
    let push = |v: u64, &b: &u8| v << 8 | b as u64;
    Some(if input.env.big_endian { b.iter().fold(0, push) } else { b.iter().rev().fold(0, push) })
}

/// Where `raw`, a number of `size` bytes at `at`, leads: in the terms of `base`, and in the file.
pub(crate) fn place_of(input: &Input, from: &From, base: u64, at: u64, size: u64, raw: u64) -> (u64, Option<u64>) {
    let (image, len) = (input.env.image, input.env.snap.len());
    let there = |o: Option<u64>| o.filter(|&o| o < len);
    let offset = |va: u64| there(image.map_or(Some(va), |i| i.va_to_offset(va)));
    let beside = |start: u64, by: u64| match image.and_then(|i| i.offset_to_va(start)) {
        Some(va) => (va.wrapping_add(by), offset(va.wrapping_add(by))),
        None => (start.wrapping_add(by), there(Some(start.wrapping_add(by)))),
    };
    match from {
        From::Anchor(Anchor::File) => (base.wrapping_add(raw), there(base.checked_add(raw))),
        From::Anchor(Anchor::Itself) => {
            let shift = 64 - size as u32 * 8;
            beside(at, (((raw << shift) as i64) >> shift) as u64)
        }
        From::Place | From::Anchor(Anchor::Table | Anchor::Root | Anchor::Struct) => beside(base, raw),
        From::Anchor(_) => (base.wrapping_add(raw), offset(base.wrapping_add(raw))),
        From::Index(r) => {
            let to = r.start.saturating_add(raw.saturating_mul(4));
            (to, Some(to).filter(|t| r.contains(t)))
        }
    }
}

/// `RVA(to)` for a number of `size` bytes. None if there is no such type.
pub(crate) fn offset_type(anchor: Anchor, size: u64, to: Type) -> Option<Type> {
    let known = super::types::OFFSETS.iter().any(|o| (o.1, o.2 as u64) == (anchor, size));
    known.then(|| Type::Offset(anchor, size as u8, Box::new(to)))
}

/// Every sensible reading of the number at `pos`, best first. Quick enough for each move of the
/// cursor.
pub fn at(input: &Input, pos: u64) -> Vec<Link> {
    if pos >= input.env.snap.len() {
        return vec![];
    }
    let input = &input.at(pos);
    let free = match typed(input, pos) {
        Typed::Link(l) => return vec![*l],
        Typed::Nothing => return vec![],
        Typed::Number => false,
        Typed::Free => true,
    };
    let own = adjusted(input, pos).or_else(|| code::at(input, pos)).or_else(|| table::by_values(input, pos, AROUND).and_then(|t| entry(input, &t, pos)));
    if free && let Some(l) = own.as_ref().filter(|l| l.sure == 1.0) {
        return vec![l.clone()];
    }
    let mut all = own.into_iter().chain(guesses(input, pos)).collect::<Vec<_>>();
    if !free {
        all.iter_mut().for_each(|l| l.sure = l.sure.min(OFFERED));
    }
    all.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    // Two ways to the same place are one, the surer.
    let mut seen = vec![];
    all.retain(|l| {
        let new = !seen.contains(&l.target);
        seen.push(l.target);
        new
    });
    all
}

/// What the type of the bytes at a place says about them.
enum Typed {
    Link(Box<Link>),
    /// It is no offset.
    Nothing,
    /// A plain number, which may lead somewhere but is not said to.
    Number,
    /// Nobody knows, so the values may speak.
    Free,
}

/// The innermost known field around `pos`, and what it belongs to.
fn field<'a>(input: &Input<'a>, pos: u64) -> Option<(&'a Mark, Place)> {
    let m = input.marks.innermost(pos)?;
    Some((m, read::place(input.env.types, &m.ty, m.range.start, pos)?))
}

/// Whether bytes marked with `ty` are raw ones, or a region that nobody knows more about.
fn raw(input: &Input, ty: &Type) -> bool {
    let types = input.env.types;
    let inner = match types.strip(ty) {
        Type::Array(t, _) => types.strip(t),
        t => t,
    };
    matches!(inner, Type::Prim(Prim::Hex(_) | Prim::Void))
}

/// Whether nobody has said what is at `pos`, so that a table may be read from the values alone.
fn free(input: &Input, pos: u64) -> bool {
    input.marks.innermost(pos).is_none_or(|m| raw(input, &m.ty)) && block(input, pos).is_none()
}

fn typed(input: &Input, pos: u64) -> Typed {
    let link = |l| Typed::Link(Box::new(l));
    if let Some(l) = patched(input, pos).or_else(|| exported(input, pos)) {
        return link(l);
    }
    if free(input, pos) {
        return Typed::Free;
    }
    let Some((m, p)) = field(input, pos) else { return Typed::Nothing };
    if let Some(mut l) = read::lead(&input.env, &p) {
        let path = if m.name.is_empty() || p.path.is_empty() || p.path.starts_with('[') { format!("{}{}", m.name, p.path) } else { format!("{}.{}", m.name, p.path) };
        let sure = if m.confidence >= CERTAIN { 1.0 } else { m.confidence };
        let mut ty = Some(p.ty.clone());
        if let Type::List(..) = input.env.types.strip(&p.ty) {
            // Half of an entry has no type of its own.
            ty = None;
            if let Some(h) = head(input, &p) {
                (l.target, l.to, l.say) = (Some(h), uint(input, p.range.start, p.range.end - p.range.start).unwrap_or(l.to), "back to the head of the list".into());
            }
        }
        return link(Link { at: p.range, from: From::Anchor(l.anchor), base: l.base, to: l.to, target: l.target, ty, count: l.count, say: l.say, sure, why: path });
    }
    // The structures of Windows say of each number what it is, those of the user may not.
    let theirs = || p.owners.last().is_none_or(|(o, _)| input.env.types.libs.iter().find(|l| l.get(o).is_some()).is_some_and(|l| !matches!(&*l.name, "Win32" | "Formats")));
    match input.env.types.strip(&p.ty) {
        _ if p.bits.is_some() => Typed::Nothing,
        Type::Prim(Prim::Hex(_)) => Typed::Number,
        Type::Prim(Prim::Int(4 | 8, false)) if theirs() => Typed::Number,
        _ => Typed::Nothing,
    }
}

/// Where the number in a field leads in the file, as `at` has it.
fn target(input: &Input, p: &Place) -> Option<u64> {
    let t = read::leads_to(&input.env, p)?;
    Some(head(input, p).unwrap_or(t))
}

/// The place that half of a list entry leads to, if that is the head of the list.
fn head(input: &Input, p: &Place) -> Option<u64> {
    let Type::List(owner, _) = input.env.types.strip(&p.ty) else { return None };
    let size = p.range.end - p.range.start;
    let next = place_of(input, &From::Anchor(Anchor::Address), 0, p.range.start, size, uint(input, p.range.start, size)?).1?;
    is_head(input, owner, next)?.then_some(next)
}

/// Whether the list entry at `at` is the head, the only one that is not inside of an `owner`.
/// None if nobody knows what it is inside of.
fn is_head(input: &Input, owner: &std::sync::Arc<str>, at: u64) -> Option<bool> {
    let types = input.env.types;
    let (_, p) = field(input, at).filter(|(_, p)| matches!(types.strip(&p.ty), Type::List(..)) || !p.owners.is_empty())?;
    Some(!p.owners.iter().any(|o| types.same(&o.0, owner)))
}

/// What the tables of exports say beyond their types: an ordinal is the number of a function, and
/// a function may be one of another library.
fn exported(input: &Input, pos: u64) -> Option<Link> {
    if input.marks.innermost(pos).is_some_and(|m| m.origin == Origin::User) {
        return None;
    }
    let e = exports::Exports::around(input, pos)?;
    match e.part(pos)? {
        exports::Part::Ordinals => {
            let at = pos - (pos - e.ordinals.start) % 2;
            let slot = uint(input, at, 2)?;
            let target = e.function(slot)?;
            let name = e.name_of(input, (at - e.ordinals.start) / 2).unwrap_or_default();
            let say = format!("{name}, ordinal {}", e.first + slot);
            Some(Link { at: at..at + 2, from: From::Index(e.functions.clone()), base: e.functions.start, to: target.start, target: Some(target.start), ty: None, count: None, say, sure: 1.0, why: "Export ordinals count the functions".into() })
        }
        exports::Part::Functions => {
            let at = e.function((pos - e.functions.start) / 4)?;
            let f = e.leads(input, at.start).filter(|f| f.elsewhere)?;
            let base = module::base(&input.env, pos)?;
            Some(Link { at, from: From::Anchor(Anchor::Module), base, to: f.va, target: f.target, ty: Some(Type::rva(Type::text(1))), count: None, say: f.say, sure: 1.0, why: "Leads into the export directory, so another library has it".into() })
        }
        exports::Part::Names => None,
    }
}

/// The start of the block of relocations that `pos` is an entry of.
fn block(input: &Input, pos: u64) -> Option<u64> {
    let is = |m: &&&Mark| matches!(&m.ty, Type::Named(n) if &**n == "IMAGE_BASE_RELOCATION");
    input.marks.innermost(pos).filter(|m| raw(input, &m.ty))?;
    input.marks.at(pos).iter().find(is).map(|m| m.range.start).filter(|b| pos >= b + 8)
}

/// An entry of the relocations leads to the address that the loader adjusts.
fn patched(input: &Input, pos: u64) -> Option<Link> {
    let block = block(input, pos)?;
    let at = pos - (pos - block) % 2;
    // The upper bits say what kind of address it is. Filler has none.
    let entry = uint(input, at, 2).filter(|e| e >> 12 != 0)?;
    let page = module::base(&input.env, pos)?.wrapping_add(uint(input, block, 4)?);
    let (to, target) = place_of(input, &From::Anchor(Anchor::Module), page, at, 2, entry & 0xFFF);
    let say = match target.and_then(|t| adjusted(input, t)) {
        Some(l) if !l.say.is_empty() => format!("the address of {}", l.say),
        _ => "an address".into(),
    };
    Some(Link { at: at..at + 2, from: From::Place, base: page, to, target, ty: None, count: None, say, sure: 1.0, why: "The loader adjusts the address there".into() })
}

/// An address that the relocations list, which makes it certain that it is one.
fn adjusted(input: &Input, pos: u64) -> Option<Link> {
    let image = input.env.image?;
    let (list, va) = (image.relocated.as_ref()?, image.offset_to_va(pos)?);
    let size = image.arch.ptr_size() as u64;
    let place = *list[..list.partition_point(|&r| r <= va)].last().filter(|&&r| va - r < size)?;
    let at = image.va_to_offset(place)?;
    let raw = uint(input, at, size)?;
    let (to, target) = place_of(input, &From::Anchor(Anchor::Address), 0, at, size, raw);
    let lies = target.map_or(Type::Prim(Prim::Void), |t| land::lies(input, t));
    let say = read::landing(&input.env, &lies, Some(to), target);
    Some(Link { at: at..at + size, from: From::Anchor(Anchor::Address), base: 0, to, target, ty: Some(Type::Pointer(Box::new(lies))), count: None, say, sure: 1.0, why: "The loader adjusts it when the module moves".into() })
}

/// The entry of a table at `pos`.
fn entry(input: &Input, t: &Table, pos: u64) -> Option<Link> {
    let at = pos - (pos - t.range.start) % t.size;
    let (to, target, say) = t.lead(input, at).filter(|_| uint(input, at, t.size) != Some(0))?;
    // How many there are is not known from a look around.
    let why = if t.open || t.before { format!("One of a table of {}, {}", t.what, t.why) } else { format!("One of {}, {}", t.say(), t.why) };
    Some(Link { at: at..at + t.size, from: t.from.clone(), base: t.base, to, target, ty: t.entry.clone(), count: None, say, sure: t.sure, why })
}

/// All that the number alone could mean.
fn guesses(input: &Input, pos: u64) -> Vec<Link> {
    let env = &input.env;
    let section = env.image.and_then(|i| i.section_at(pos));
    let origin = section.map_or(0, |s| s.offset);
    let ptr = env.image.map_or(env.types.ptr() as u64, |i| i.arch.ptr_size() as u64);
    let memory = env.image.is_some_and(|i| i.is_memory());
    // How far to believe each: if something begins there, and if not.
    let mut ways = vec![(ptr, From::Anchor(Anchor::Address), 0, if ptr == 8 { (0.85, 0.7) } else { (0.8, 0.5) })];
    if env.image.is_none() {
        ways.clear();
    }
    if let Some(b) = module::base(env, pos) {
        ways.push((4, From::Anchor(Anchor::Module), b, (0.6, 0.2)));
    }
    if let Some(h) = input.here {
        ways.extend([4, ptr].map(|s| (s, From::Place, h, (0.75, 0.45))));
    }
    if !memory {
        ways.extend([4, 8].map(|s| (s, From::Anchor(Anchor::File), env.image.map_or(0, |i| i.start), (0.4, 0.1))));
    }
    ways.push((4, From::Anchor(Anchor::Itself), 0, (0.3, 0.0)));
    // The relocations list every address.
    let address = section.and_then(|s| env.image?.relocates(s.va + (pos - s.offset) / ptr * ptr)) != Some(false);
    let mut out = vec![];
    for (size, from, base, (begun, inside)) in ways {
        if !address && from == From::Anchor(Anchor::Address) {
            continue;
        }
        let at = pos - (pos - origin) % size;
        // Small numbers are counts and flags, unless the user counts from close by.
        let Some(raw) = uint(input, at, size).filter(|&v| v >= 0x40 || v > 0 && from == From::Place) else { continue };
        let (to, target) = place_of(input, &from, base, at, size, raw);
        let Some(offset) = target else { continue };
        // The commonest first.
        let kind = [Kind::Text, Kind::Function, Kind::Known].into_iter().find(|&k| begins(input, offset, k));
        // A number seldom leads to the very start of a table without being meant to.
        if kind.is_none_or(|k| k == Kind::Known) && inside > 0.0 && let Some((t, count)) = table::starting(input, offset, at) {
            let ty = match (&from, t.ty()) {
                (From::Anchor(Anchor::Address), Some(ty)) => Some(Type::Pointer(Box::new(ty))),
                (From::Anchor(a), Some(ty)) => offset_type(*a, size, ty),
                _ => None,
            };
            out.push(Link { at: at..at + size, from, base, to, target, ty, count, say: t.say(), sure: OFFERED, why: format!("Leads to the start of a table, {}", t.why) });
            continue;
        }
        let sure = if kind.is_some() { begun } else { inside };
        if sure == 0.0 {
            continue;
        }
        let lies = kind.map_or(Type::Prim(Prim::Void), |k| k.ty(input, &[offset]));
        let say = read::landing(env, &lies, Some(to), target);
        let why = match kind {
            Some(k) => format!("Leads to {}", k.begin()),
            None => format!("Leads into {}", env.image.and_then(|i| i.section_at(offset)).map_or("the file", |s| &s.name)),
        };
        let ty = match from {
            From::Anchor(Anchor::Address) => Some(Type::Pointer(Box::new(lies))),
            From::Anchor(a) => offset_type(a, size, lies),
            _ => None,
        };
        out.push(Link { at: at..at + size, from, base, to, target, ty, count: None, say, sure, why });
    }
    out
}

/// The numbers in `range` that certainly lead somewhere, in order, to mark them on screen: those
/// that `at` calls certain.
pub fn within(input: &Input, range: Range<u64>) -> Vec<Range<u64>> {
    let mut out: Vec<Range<u64>> = vec![];
    let end = range.end.min(input.env.snap.len());
    let mut pos = range.start;
    while pos < end {
        let input = &input.at(pos);
        // A more precise mark may begin inside of this one.
        let m = input.marks.innermost(pos);
        let next = input.marks.after(pos).unwrap_or(end).min(m.map_or(end, |m| m.range.end)).min(input.env.image.map_or(end, |i| i.stretch(pos))).min(end);
        match m {
            Some(m) if !raw(input, &m.ty) => {
                if m.confidence >= CERTAIN {
                    out.extend(certain(input, m, pos..next).into_iter().map(|c| c.0));
                }
            }
            Some(_) if let Some(block) = block(input, pos) => {
                let entries = (pos - (pos - block) % 2..next).step_by(2);
                out.extend(entries.filter_map(|p| patched(input, p)).filter(|l| l.target.is_some()).map(|l| l.at));
            }
            _ => by_values(input, pos..next, &mut out),
        }
        pos = next;
    }
    // A field may go on behind a mark inside of it.
    out.sort_by_key(|r| r.start);
    out.dedup();
    out
}

/// The numbers in `range`, a part of `m`, that lead somewhere because their type says so, and where.
fn certain(input: &Input, m: &Mark, range: Range<u64>) -> Vec<(Range<u64>, u64)> {
    let input = &input.at(range.start);
    if ordinals(m) {
        let first = range.start - (range.start - m.range.start) % 2;
        return (first..range.end).step_by(2).filter_map(|p| Some((p..p + 2, exported(input, p)?.target?))).collect();
    }
    read::fields(input.env.types, &m.ty, m.range.start, range).filter_map(|p| Some((p.range.clone(), target(input, &p)?))).collect()
}

/// Whether a mark is the kind that the table of export ordinals has.
fn ordinals(m: &Mark) -> bool {
    m.origin != Origin::User && matches!(&m.ty, Type::Array(t, _) if **t == Type::Prim(Prim::Int(2, false)))
}

/// The numbers in `range` that lead somewhere though no type says so.
fn by_values(input: &Input, range: Range<u64>, out: &mut Vec<Range<u64>>) {
    // Shorter tables are not believed anyway.
    const STEP: u64 = 16;
    out.extend(code::within(input, range.clone()));
    let mut found: Vec<Range<u64>> = vec![];
    if let Some(image) = input.env.image
        && let (Some(list), Some(va)) = (&image.relocated, image.offset_to_va(range.start))
    {
        let size = image.arch.ptr_size() as u64;
        let from = list.partition_point(|&r| r + size <= va);
        let places = list[from..].iter().take_while(|&&r| r < va + (range.end - range.start)).filter_map(|&r| image.va_to_offset(r));
        found.extend(places.filter(|&p| adjusted(input, p).is_some_and(|l| l.target.is_some())).map(|p| p..p + size));
    }
    // No use in looking for tables with a base of their own before this.
    let mut barren = 0;
    let mut pos = range.start;
    while pos < range.end {
        let own = || {
            if pos < barren {
                return None;
            }
            table::own_base(input, pos).map_err(|to| barren = to).ok()
        };
        let Some(t) = table::from_known(input, pos, AROUND).or_else(own) else {
            pos += STEP;
            continue;
        };
        let before = pos.saturating_sub(STEP).max(range.start).saturating_sub(t.range.start);
        let first = t.range.start + before.next_multiple_of(t.size);
        let entries = (first..t.range.end.min(range.end)).step_by(t.size as usize);
        found.extend(entries.filter(|&at| t.leads(input, at).is_some_and(|l| l.1.is_some())).map(|at| at..at + t.size));
        pos = t.range.end.max(pos + 1);
    }
    found.sort_by_key(|r| (r.start, r.end));
    let mut end = 0;
    found.retain(|r| {
        let apart = r.start >= end;
        end = end.max(r.end);
        apart
    });
    out.extend(found);
}
