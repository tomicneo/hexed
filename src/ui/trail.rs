//! The way through memory: what is counted from, where a number leads, and the trail that following
//! numbers leaves.
use super::{
    app::App,
    commands::Cmd,
    doc::{Action, Doc},
    panels::types::table::Tables,
};
use crate::re::{
    know::Knowledge,
    links::{self, Beside, From, Link, land, module},
    types::{Anchor, Kind, Mark, Marks, Origin, Type, read},
};
use eframe::egui::Context;
use std::{cell::Cell, ops::Range, sync::Arc};

mod found;
mod peek;
mod show;

pub use found::tend;
pub use peek::{Peek, keys, peek};
pub use show::{card, columns, strip, underlined, ways, ways_height};

/// Kept with the document, as `Doc::trail`.
#[derive(Default)]
pub struct State {
    /// The place in the file that the user counts from.
    pub base: Option<u64>,
    /// The same place for good, for when the memory of a program is laid out anew.
    based: Option<(u64, Place)>,
    pub here: Here,
    found: found::State,
    /// Tables in the Types panel.
    pub table: Tables,
}

/// What belongs to a cursor, so that every pane with its own has its own trail.
#[derive(Default)]
pub struct Here {
    walk: Walk,
    /// How many places there were to go back to after turning to a sibling.
    turned: Option<usize>,
    pub peek: Option<Peek>,
    seen: show::Seen,
    leads: Cell<Option<(Key, Option<u64>)>>,
}

/// What has to be the same for an answer about a place to hold: the place, the bytes, what is known,
/// the base and the byte order.
type Key = (u64, u64, u64, Option<u64>, bool);

fn key(doc: &Doc, at: u64) -> Key {
    (at, doc.buffer.generation, doc.revision, doc.trail.base, doc.little_endian)
}

/// A move along the trail, or something done with all of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hop {
    /// Follow the number at this offset.
    Into(u64),
    Back,
    Forward,
    /// To the next or previous entry of the array or list that the last step went through.
    Next,
    Previous,
    /// Back to a step of the trail, 0 being where it began.
    Step(usize),
    /// As an expression for `Ask`, or as C.
    CopyExpression,
    CopyC,
    /// Read it again at each stop, as a kept value.
    Keep,
    /// The module that was found around the cursor is one.
    Accept,
}

impl Hop {
    /// Whether the cursor goes somewhere.
    pub fn moves(self) -> bool {
        !matches!(self, Hop::CopyExpression | Hop::CopyC | Hop::Keep | Hop::Accept)
    }
}

// ---------------------------------------------------------------- Places

/// A place that is the same however the document is laid out.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Address(u64),
    /// In a file, where nothing has an address.
    File(u64),
}

impl Place {
    fn of(doc: &Doc, at: u64) -> Self {
        doc.va(at).map_or(Place::File(at), Place::Address)
    }

    fn at(self, doc: &Doc) -> Option<u64> {
        match self {
            Place::Address(va) => doc.image.as_ref()?.va_to_offset(va),
            Place::File(at) => Some(at).filter(|at| *at < doc.len()),
        }
    }

    fn value(self) -> u64 {
        match self {
            Place::Address(v) | Place::File(v) => v,
        }
    }

    /// How far `to` is from here, if both are places of one kind.
    fn to(self, to: Place) -> Option<i64> {
        let same = matches!((self, to), (Place::Address(_), Place::Address(_)) | (Place::File(_), Place::File(_)));
        same.then(|| to.value().wrapping_sub(self.value()) as i64)
    }
}

/// The module around a place: what it is called, with the end that files have, and its addresses.
fn module_of(doc: &Doc, p: Place) -> Option<(String, Range<u64>)> {
    let Place::Address(va) = p else { return None };
    let m = module::of(&doc.env(), va)?;
    let name = if m.name.is_empty() { doc.name.clone() } else { m.name };
    Some((name, m.range))
}

/// `kernel32` for `KERNEL32.dll`, as `Ask` and everybody else calls it.
fn stem(module: &str) -> String {
    module.rsplit_once('.').map_or(module, |m| m.0).to_lowercase()
}

/// How far what lies at a place goes, in front of it and behind.
fn reach(doc: &Doc, at: u64) -> (u64, u64) {
    const NEAR: u64 = 0x100;
    const CODE: u64 = 0x4000;
    let input = doc.links();
    let around = doc.know.marks.at(at);
    let known = around.iter().find(|m| m.range.start == at).or(around.last()).map(|m| m.range.clone());
    let table = || links::table(&input, at).filter(|t| !matches!(t.beside, Some(Beside::List(_)))).map(|t| t.range);
    let text = || land::text(&input, at).map(|unit| {
        let b = doc.buffer.view().slice(at..(at + 512).min(doc.len()));
        at..at + b.chunks(unit as usize).take_while(|c| c.iter().any(|&b| b != 0)).count() as u64 * unit as u64 + 1
    });
    let code = || {
        let (i, va) = (doc.image.as_ref()?, doc.va(at)?);
        i.section_at(at).filter(|s| s.exec)?;
        Some(at..at + i.named_from(va + 1).next().map_or(CODE, |n| n - va).min(CODE))
    };
    let r = known.or_else(table).or_else(code).or_else(text).unwrap_or(at..at + NEAR);
    (at - r.start, r.end - at)
}

// ---------------------------------------------------------------- The trail

#[derive(Default)]
struct Walk {
    /// Where the first number was, and how far what is there goes.
    start: Option<(Place, (u64, u64))>,
    steps: Vec<Step>,
}

/// One number that was followed.
struct Step {
    label: String,
    /// What lies where it leads, in a few words. May be empty.
    say: String,
    /// The number.
    at: Place,
    /// Where it leads, and how far what is there goes.
    to: Place,
    reach: (u64, u64),
    /// How it says so. Without that the place is known by its own.
    read: Option<Read>,
    own: Spot,
    /// It went through a list, whose steps count as one.
    list: bool,
    /// The structure that the number says is there.
    ty: Option<Type>,
    /// Why it was followed, if nothing says for certain that it leads anywhere.
    guess: Option<String>,
}

/// How to get to a place from what came before, so that it holds at any base.
struct Read {
    at: Spot,
    size: u64,
    how: How,
    /// What the number counts from. Nothing for an address.
    from: Option<Spot>,
    add: i64,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Plain,
    Signed,
    /// The number of an entry of 4 bytes.
    Entry,
    /// The lower 12 bits, as relocations have it.
    Low,
}

#[derive(Clone)]
enum Spot {
    /// So many bytes from where a step led.
    Step(usize, i64),
    Module(String, u64),
    /// In the block of the thread or the process, which are elsewhere each time.
    Block(&'static str, u64),
    Number(u64),
}

/// Steps of one trail, and how long it may get as text. What goes on starts from its module.
const MANY: usize = 48;
const LONG: usize = 600;

fn holds((before, behind): (u64, u64), by: i64) -> bool {
    if by < 0 { by.unsigned_abs() <= before } else { (by as u64) < behind }
}

impl Walk {
    /// The step that led to what the place is in, 0 being where the trail began.
    fn depth(&self, p: Place) -> Option<usize> {
        let step = self.steps.iter().rposition(|s| s.to.to(p).is_some_and(|by| holds(s.reach, by)));
        step.map(|i| i + 1).or_else(|| self.start.filter(|(s, r)| s.to(p).is_some_and(|by| holds(*r, by))).map(|_| 0))
    }

    fn spot(&self, doc: &Doc, p: Place) -> Spot {
        let near = self.steps.iter().enumerate().rev().find_map(|(i, s)| s.to.to(p).filter(|by| holds(s.reach, *by)).map(|by| Spot::Step(i, by)));
        near.unwrap_or_else(|| fixed(doc, p))
    }

    fn text(&self, s: &Spot, ptr: u64) -> String {
        match s {
            Spot::Number(n) => format!("{n:X}"),
            Spot::Block(name, by) => plus(name.to_string(), *by as i64),
            Spot::Module(name, by) => plus(name_in_ask(&stem(name)), *by as i64),
            Spot::Step(i, by) => plus(self.arrived(*i, ptr), *by),
        }
    }

    /// Where a step led, as `Ask` reads it.
    fn arrived(&self, i: usize, ptr: u64) -> String {
        let s = &self.steps[i];
        let Some(r) = &s.read else { return self.text(&s.own, ptr) };
        let width = match r.size {
            n if n == ptr => "",
            1 => "byte",
            2 => "word",
            4 => "dword",
            _ => "qword",
        };
        let v = format!("{width}[{}]", self.text(&r.at, ptr));
        let v = match r.how {
            How::Plain => v,
            How::Signed => {
                let top = 1u64 << (r.size * 8 - 1);
                format!("(({v}^{top:X})-{top:X})")
            }
            How::Entry => format!("{v}*4"),
            How::Low => format!("({v}&FFF)"),
        };
        let v = r.from.as_ref().map_or(v.clone(), |f| format!("{}+{v}", self.text(f, ptr)));
        plus(v, r.add)
    }

    /// The same as statements in C, up to step `n`, and the name of the last.
    fn c(&self, n: usize) -> (Vec<String>, String) {
        let mut modules: Vec<String> = vec![];
        let mut names: Vec<String> = vec![];
        let mut out = vec![];
        for (i, s) in self.steps[..n].iter().enumerate() {
            let mut spot = |s: &Spot| match s {
                Spot::Number(v) => format!("(uint8_t *)0x{v:X}"),
                Spot::Block("teb", by) => c_plus("(uint8_t *)NtCurrentTeb()", *by as i64),
                Spot::Block(_, by) => c_plus("(uint8_t *)NtCurrentTeb()->ProcessEnvironmentBlock", *by as i64),
                Spot::Step(i, by) => c_plus(&names[*i], *by),
                Spot::Module(m, by) => {
                    let name = identifier(&stem(m));
                    if !modules.contains(&name) {
                        out.push(format!("uint8_t *{name} = (uint8_t *)GetModuleHandleA(\"{m}\");"));
                        modules.push(name.clone());
                    }
                    c_plus(&name, *by as i64)
                }
            };
            let value = match &s.read {
                None => spot(&s.own),
                Some(r) => {
                    let (at, from) = (spot(&r.at), r.from.as_ref().map(&mut spot));
                    let at = if at.contains(' ') { format!("({at})") } else { at };
                    let bits = r.size * 8;
                    let v = match r.how {
                        _ if from.is_none() => format!("*(uint8_t **){at}"),
                        How::Plain => format!("*(uint{bits}_t *){at}"),
                        How::Signed => format!("*(int{bits}_t *){at}"),
                        How::Entry => format!("4 * *(uint{bits}_t *){at}"),
                        How::Low => format!("(*(uint{bits}_t *){at} & 0xFFF)"),
                    };
                    c_plus(&from.map_or(v.clone(), |f| format!("{f} + {v}")), r.add)
                }
            };
            let plain = identifier(&if s.label.starts_with('[') { format!("entry_{}", s.label.trim_matches(['[', ']'])) } else { s.label.clone() });
            let taken = |n: &String| names.contains(n) || modules.contains(n);
            let name = (1..).map(|k| if k == 1 { plain.clone() } else { format!("{plain}_{k}") }).find(|n| !taken(n)).unwrap();
            out.push(format!("uint8_t *{name} = {value};"));
            names.push(name);
            debug_assert_eq!(names.len(), i + 1);
        }
        (out, names.pop().unwrap_or_default())
    }
}

/// A place by what it is in, without the trail.
fn fixed(doc: &Doc, p: Place) -> Spot {
    match module_of(doc, p) {
        Some((name, r)) if r.contains(&p.value()) => Spot::Module(name, p.value() - r.start),
        _ => block(doc, p).unwrap_or(Spot::Number(p.value())),
    }
}

/// The names that `Ask` has for the blocks of a program that is debugged.
fn block(doc: &Doc, p: Place) -> Option<Spot> {
    let at = p.at(doc).filter(|_| doc.live.is_some())?;
    ["teb", "peb"].into_iter().find_map(|name| {
        let start = landmarks(doc).iter().find(|l| l.0 == name)?.1;
        let mark = doc.know.marks.at(start).iter().map(|m| m.range.end).max()?;
        (start..mark).contains(&at).then(|| Spot::Block(name, at - start))
    })
}

fn plus(s: String, by: i64) -> String {
    match by {
        0 => s,
        1.. => format!("{s}+{by:X}"),
        _ => format!("{s}-{:X}", by.unsigned_abs()),
    }
}

fn c_plus(s: &str, by: i64) -> String {
    match by {
        0 => s.into(),
        1.. => format!("{s} + 0x{by:X}"),
        _ => format!("{s} - 0x{:X}", by.unsigned_abs()),
    }
}

/// In quotes where `Ask` would take it for something else.
fn name_in_ask(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !name.chars().all(|c| c.is_ascii_hexdigit());
    if plain { name.into() } else { format!("\"{name}\"") }
}

fn identifier(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let s = s.trim_matches('_');
    if s.starts_with(|c: char| !c.is_ascii_digit()) { s.into() } else { format!("at_{s}") }
}

/// What a number is called in the trail: the function it leads to, its field, the number of its entry,
/// or how far it is from where one came to.
fn label(doc: &Doc, l: &Link, target: Option<u64>, from: Option<i64>) -> String {
    let input = doc.links();
    let types = &doc.know.types;
    let named = target.and_then(|t| doc.image.as_ref()?.name_at(doc.va(t)?).map(String::from));
    if let Some(m) = doc.know.marks.innermost(l.at.start)
        && let Some(p) = read::place(types, &m.ty, m.range.start, l.at.start)
        && !(p.path.is_empty() && m.name.is_empty())
    {
        let path = if p.path.is_empty() { &m.name } else { &p.path };
        let (before, last) = path.rsplit_once('.').unwrap_or(("", path));
        if last.ends_with(']') {
            if let Some(n) = named {
                return n;
            }
            return last[last.rfind('[').unwrap_or(0)..].into();
        }
        // The same field in each of many structures says little, what lies there says more.
        if before.ends_with(']') {
            let there = target.and_then(|t| doc.know.marks.at(t).into_iter().find(|m| m.range.start == t && !m.name.is_empty()));
            return there.map_or_else(|| format!("{}.{last}", &before[before.rfind('[').unwrap_or(0)..]), |m| m.name.clone());
        }
        return last.into();
    }
    if let Some(t) = links::table(&input, l.at.start).filter(|t| !t.before && !matches!(t.beside, Some(Beside::List(_)))) {
        return named.unwrap_or_else(|| format!("[{}]", (l.at.start - t.range.start) / t.size));
    }
    if in_code(doc, l.at.start)
        && let Some(n) = named
    {
        return n;
    }
    let p = Place::of(doc, l.at.start);
    match (from, module_of(doc, p)) {
        (Some(0), _) => "+0".into(),
        (Some(by), _) => plus(String::new(), by),
        (None, Some((_, r))) => format!("+{:X}", p.value().wrapping_sub(r.start)),
        _ => format!("{:X}", p.value()),
    }
}

fn in_code(doc: &Doc, at: u64) -> bool {
    doc.image.as_ref().and_then(|i| i.section_at(at)).is_some_and(|s| s.exec)
}

/// Where the number at a place leads, or the instruction there, and whether that is certain.
fn best(doc: &Doc, at: u64) -> Option<(u64, bool)> {
    let first = links::at(&doc.links(), at).into_iter().next();
    let sure = first.as_ref().is_some_and(|l| l.sure >= links::CERTAIN);
    if sure || !in_code(doc, at) {
        return Some((first?.target?, sure));
    }
    Some((doc.image.as_ref()?.va_to_offset(doc.insn_at(at)?.target?)?, true))
}

pub fn target(doc: &Doc, at: u64) -> Option<u64> {
    best(doc, at).map(|b| b.0)
}

/// Whether what is at a place certainly leads somewhere, so that Ctrl+click goes there.
pub fn goes(doc: &Doc, at: u64) -> bool {
    best(doc, at).is_some_and(|b| b.1)
}

/// What a click on the value at `at` does that leads to `to`: a step of the trail if that is the way
/// everybody reads it.
pub fn step_to(doc: &Doc, at: u64, to: u64) -> Action {
    if target(doc, at) == Some(to) { Action::Trail(Hop::Into(at)) } else { Action::Goto(to) }
}

/// Where the number at the cursor leads, for the panes that hold `Hold::Leads`. Asked several times a frame.
pub fn leads(doc: &Doc) -> Option<u64> {
    let (now, memory) = (key(doc, doc.focus().start), &doc.trail.here.leads);
    if let Some((k, to)) = memory.get().filter(|m| m.0 == now) {
        debug_assert_eq!(k, now);
        return to;
    }
    let to = doc.follow_target();
    memory.set(Some((now, to)));
    to
}

/// What lies there, for the title of such a pane.
pub fn end(doc: &Doc) -> Option<String> {
    let to = leads(doc)?;
    doc.va(to).and_then(|va| doc.image.as_ref()?.locate(va)).or_else(|| Some(format!("{to:X}")))
}

/// Enter follows what is at the cursor. Called before the cursor moves there.
pub fn followed(doc: &mut Doc, to: u64) {
    let from = doc.focus().start;
    follow(doc, from, to);
}

/// Take a step from the number at `from` to `to` into the trail.
fn follow(doc: &mut Doc, from: u64, to: u64) {
    let mut w = std::mem::take(&mut doc.trail.here.walk);
    doc.trail.here.turned = None;
    match w.depth(Place::of(doc, from)).filter(|n| *n < MANY) {
        Some(n) => w.steps.truncate(n),
        None => w = Walk { start: Some((Place::of(doc, from), reach(doc, from))), steps: vec![] },
    }
    arrive(doc, from, to);
    let s = step(doc, &w, from, to);
    w.steps.push(s);
    // One that would be too long to read, or to ask, goes on from its own place.
    let i = w.steps.len() - 1;
    if w.arrived(i, 8).len() > LONG {
        w.steps[i].read = None;
    }
    doc.trail.here.walk = w;
}

fn step(doc: &Doc, w: &Walk, from: u64, to: u64) -> Step {
    let input = doc.links();
    let link = links::at(&input, from).into_iter().find(|l| l.target == Some(to));
    let dest = Place::of(doc, to);
    let read = link.as_ref().and_then(|l| reading(doc, w, l, dest));
    let at = link.as_ref().map_or(from, |l| l.at.start);
    let by = w.steps.last().and_then(|s| s.to.to(Place::of(doc, at)));
    let named = |doc: &Doc| doc.va(to).and_then(|va| doc.image.as_ref()?.locate(va)).unwrap_or_else(|| format!("{to:X}"));
    let label = link.as_ref().map_or_else(|| named(doc), |l| label(doc, l, Some(to), by));
    let list = field_type(doc, at).is_some_and(|t| matches!(t, Type::List(..)));
    let ty = link.as_ref().and_then(|l| pointee(doc, l));
    let guess = link.as_ref().filter(|l| l.sure < links::CERTAIN).map(|l| l.why.clone());
    Step { label, say: link.map(|l| l.say).unwrap_or_default(), at: Place::of(doc, at), to: dest, reach: reach(doc, to), read, own: fixed(doc, dest), list, ty, guess }
}

/// The structure that a certain number says it leads to.
fn pointee(doc: &Doc, l: &Link) -> Option<Type> {
    let types = &doc.know.types;
    let field = field_type(doc, l.at.start).filter(|_| l.sure >= links::CERTAIN)?;
    let to = match &field {
        Type::Pointer(t) | Type::Offset(_, _, t) => types.strip(t).clone(),
        Type::List(owner, _) => Type::Named(owner.clone()),
        _ => return None,
    };
    let Type::Named(n) = &to else { return None };
    matches!(types.get(n)?.kind, Kind::Struct(_) | Kind::Union(_)).then_some(to)
}

/// What the number at `from` says about the place `to` is known from here on.
fn arrive(doc: &mut Doc, from: u64, to: u64) {
    let link = links::at(&doc.links(), from).into_iter().find(|l| l.target == Some(to));
    if let Some((ty, by)) = link.and_then(|l| Some((pointee(doc, &l)?, label(doc, &l, None, None)))) {
        know(doc, to, ty, &by);
    }
}

/// Once more what the steps of the trail say, after everything was described anew.
fn typed(doc: &mut Doc) {
    let lost = |s: &Step| Some((s.to.at(doc).filter(|at| doc.know.marks.innermost(*at).is_none())?, s.ty.clone()?, s.label.clone()));
    let lost: Vec<_> = doc.trail.here.walk.steps.iter().filter_map(lost).collect();
    for (at, ty, by) in lost {
        know(doc, at, ty, &by);
    }
}

/// The number called `by` says that there is a `ty` at `at`. Nothing else may be known about that place.
fn know(doc: &mut Doc, at: u64, ty: Type, by: &str) {
    let marks = &doc.know.marks;
    let range = at..at.saturating_add(doc.know.types.size_of(&ty));
    let cut = marks.innermost(at).is_some() || marks.within(range.clone()).any(|m| m.range.end > range.end);
    if range.is_empty() || range.end > doc.len() || cut || doc.project.types.contains_key(&at) {
        return;
    }
    let new = Mark { range, ty, name: String::new(), origin: Origin::Derived, confidence: 1.0, why: format!("{by} leads here") };
    let marks = Marks::new(marks.all().iter().cloned().chain([new]).collect());
    doc.know = Arc::new(Knowledge { marks, ..(*doc.know).clone() });
    doc.revision += 1;
}

fn field_type(doc: &Doc, at: u64) -> Option<Type> {
    let m = doc.know.marks.innermost(at)?;
    let p = read::place(&doc.know.types, &m.ty, m.range.start, at)?;
    Some(doc.know.types.strip(&p.ty).clone())
}

/// How the number of a link gives the place `to`. None if it does so in a way that has no words here.
fn reading(doc: &Doc, w: &Walk, l: &Link, to: Place) -> Option<Read> {
    const INSIDE: u64 = 0x1_0000;
    let size = l.at.end - l.at.start;
    let raw = links::uint(&doc.links(), l.at.start, size)?;
    let number = Place::of(doc, l.at.start);
    // What has no address in a file with addresses cannot be reached in memory.
    if matches!(to, Place::File(_)) && doc.image.is_some() {
        return None;
    }
    let at = w.spot(doc, number);
    if l.from == From::Anchor(Anchor::Address) {
        // An entry of a list leads to the structure around the next one.
        let add = to.value().wrapping_sub(raw) as i64;
        return (add.unsigned_abs() < INSIDE).then_some(Read { at, size, how: How::Plain, from: None, add });
    }
    let base = match &l.from {
        From::Anchor(Anchor::Itself) => number.value(),
        From::Index(entries) => Place::of(doc, entries.start).value(),
        _ => l.base,
    };
    let shift = 64 - size as u32 * 8;
    let by = to.value().wrapping_sub(base);
    let how = [(raw, How::Plain), ((((raw << shift) as i64) >> shift) as u64, How::Signed), (raw.wrapping_mul(4), How::Entry), (raw & 0xFFF, How::Low)].into_iter().find(|h| h.0 == by)?.1;
    let base = if matches!(to, Place::File(_)) { Place::File(base) } else { Place::Address(base) };
    let from = match fixed(doc, base) {
        s @ Spot::Module(_, 0) => s,
        _ => w.spot(doc, base),
    };
    Some(Read { at, size, how, from: Some(from), add: 0 })
}

/// Where in the trail the cursor is.
fn depth(doc: &Doc) -> Option<usize> {
    let w = &doc.trail.here.walk;
    if w.steps.is_empty() { None } else { w.depth(Place::of(doc, doc.newest().0)) }
}

/// Where the module that the trail began in starts.
fn root(doc: &Doc) -> Option<u64> {
    let (_, r) = module_of(doc, doc.trail.here.walk.start?.0)?;
    doc.image.as_ref()?.va_to_offset(r.start)
}

/// The parts of the trail with the step each leads to, none for the module, and the one the cursor is at, if it is at any.
pub fn parts(doc: &Doc) -> Option<(Vec<(String, Option<usize>)>, usize)> {
    let (w, here) = (&doc.trail.here.walk, depth(doc)?);
    let start = w.start?.0;
    let module = module_of(doc, start);
    let name = module.as_ref().map_or_else(|| if doc.image.is_none() { doc.name.clone() } else { format!("{:X}", start.value()) }, |m| stem(&m.0));
    let mut out = vec![(name, Some(0))];
    // What it began in, unless that is the module itself.
    let began = start.at(doc).and_then(|at| doc.know.marks.at(at).into_iter().find(|m| !m.name.is_empty()));
    if let Some(m) = began.filter(|m| root(doc) != Some(m.range.start)) {
        out[0].1 = None;
        // A name says more than an address.
        if module.is_none() {
            out.clear();
        }
        out.push((m.name.clone(), Some(0)));
    }
    let mut listed = false;
    for (i, s) in w.steps.iter().enumerate() {
        if s.list && listed {
            out.pop();
        }
        listed = s.list;
        out.push((s.label.clone(), Some(i + 1)));
    }
    // Steps through a list are one part, wherever in it the cursor is.
    let here = out.iter().filter_map(|p| p.1).find(|n| *n >= here).unwrap_or(0);
    Some((out, here))
}

/// What the cursor is at as an expression, and a name for that.
fn expression(doc: &Doc) -> Option<(String, String)> {
    let (w, n, at) = (&doc.trail.here.walk, depth(doc)?, doc.newest().0);
    let ptr = doc.know.types.ptr().max(if doc.image.is_none() { 8 } else { 0 }) as u64;
    let here = Place::of(doc, at);
    if n == 0 {
        return Some((w.text(&fixed(doc, here), ptr), String::new()));
    }
    let text = w.text(&Spot::Step(n - 1, w.steps[n - 1].to.to(here)?), ptr);
    let label = &w.steps[n - 1].label;
    let name = match w.steps[..n - 1].last().filter(|_| label.starts_with('[')) {
        Some(before) => identifier(&format!("{}_{}", before.label, label.trim_matches(['[', ']']))),
        None => identifier(label),
    };
    Some((text, name))
}

/// The trail up to the cursor as text: an expression for `Ask`, C, or what is kept.
pub fn text(doc: &Doc, hop: Hop) -> Option<String> {
    let n = depth(doc)?;
    match hop {
        Hop::Keep => kept(doc),
        Hop::CopyC if n > 0 => {
            let w = &doc.trail.here.walk;
            let (mut lines, last) = w.c(n);
            let by = w.steps[n - 1].to.to(Place::of(doc, doc.newest().0)).unwrap_or(0);
            if by != 0 {
                lines.push(format!("uint8_t *here = {};", c_plus(&last, by)));
            }
            Some(lines.join("\n") + "\n")
        }
        Hop::CopyC => None,
        _ => expression(doc).map(|e| e.0),
    }
}

/// The same for a kept value: a number rather than its address, where the cursor is at one.
fn kept(doc: &Doc) -> Option<String> {
    let (text, name) = expression(doc)?;
    let at = doc.newest().0;
    let field = doc.know.marks.innermost(at).and_then(|m| read::place(&doc.know.types, &m.ty, m.range.start, at)).filter(|p| p.range.start == at && !p.path.is_empty() && !p.path.ends_with(']'));
    let width = field.as_ref().and_then(|p| ["", "byte", "word", "", "dword", "", "", "", "qword"].get((p.range.end - p.range.start) as usize).copied()).filter(|w| !w.is_empty());
    match (width, &field) {
        (Some(w), Some(p)) => Some(format!("{w}[{text}] as {}", identifier(p.path.rsplit('.').next().unwrap_or(&p.path)))),
        _ if name.is_empty() => Some(text),
        _ => Some(format!("{text} as {name}")),
    }
}

/// The next or previous entry beside the one the last step went through: the trail as it is then, and
/// where that leads.
fn sibling(doc: &mut Doc, forward: bool) -> Result<u64, String> {
    let n = depth(doc).filter(|n| *n > 0).ok_or("Follow an entry of an array or list first")?;
    let s = &doc.trail.here.walk.steps[n - 1];
    let lost = "The number that led here is gone";
    let (at, to) = (s.at.at(doc).ok_or(lost)?, s.to.at(doc).ok_or(lost)?);
    let into = doc.newest().0 - to;
    let input = doc.links();
    let t = links::table(&input, at).ok_or("The number that led here stands alone")?;
    let end = |t: &links::Table| format!("That was the {} of {}", if forward { "last" } else { "first" }, t.say());
    if let Some(Beside::List(places)) = &t.beside {
        let i = places.iter().position(|p| *p == to).ok_or(lost)?;
        let next = if forward { places.get(i + 1) } else { i.checked_sub(1).map(|i| &places[i]) };
        let next = *next.ok_or_else(|| end(&t))?;
        // Turning back takes back the last step, and else every one goes through the entry before.
        let back = n >= 2 && !forward && doc.trail.here.walk.steps[n - 2].to.at(doc) == Some(next);
        let entry = to + link_in(doc, at).unwrap_or(0) + if forward { 0 } else { doc.know.types.ptr() as u64 };
        if back {
            doc.trail.here.walk.steps.truncate(n - 1);
        } else {
            follow(doc, entry, next);
        }
        let i = if forward { i + 1 } else { i - 1 };
        if let Some(s) = doc.trail.here.walk.steps.last_mut() {
            s.label = format!("[{i}]");
        }
        return Ok(next);
    }
    let entries = |k: u64| if forward { at.checked_add(k * t.size).filter(|a| *a < t.range.end) } else { at.checked_sub(k * t.size).filter(|a| *a >= t.range.start) };
    let found = (1..=0x1000).map_while(entries).find_map(|a| Some((a, t.leads(&input, a)?.1?)));
    let (entry, next) = found.ok_or_else(|| end(&t))?;
    let mut w = std::mem::take(&mut doc.trail.here.walk);
    w.steps.truncate(n - 1);
    arrive(doc, entry, next);
    let s = step(doc, &w, entry, next);
    // The same place in what is of the same kind, such as the health of the next player.
    let same = into > 0 && doc.know.marks.at(next).iter().any(|m| m.range.start == next && doc.know.marks.at(to).iter().any(|o| o.range.start == to && o.ty == m.ty));
    w.steps.push(s);
    doc.trail.here.walk = w;
    Ok(if same { next + into } else { next })
}

/// How far the entry of a list is from the start of its structure.
fn link_in(doc: &Doc, at: u64) -> Option<u64> {
    let Type::List(owner, field) = field_type(doc, at)? else { return None };
    match &doc.know.types.get(&owner)?.kind {
        Kind::Struct(f) | Kind::Union(f) => f.iter().find(|f| f.name == field).map(|f| f.offset as u64),
        _ => None,
    }
}

// ---------------------------------------------------------------- The base

/// What the left column counts from.
pub struct Counting {
    /// `kernel32`, or the place.
    pub name: String,
    from: Place,
    /// It is the start of this module, and what is not in there is not counted.
    module: Option<Range<u64>>,
}

/// None if nothing is counted from.
pub fn counting(doc: &Doc) -> Option<Counting> {
    let at = doc.trail.base?;
    let from = Place::of(doc, at);
    let module = module_of(doc, from).filter(|m| m.1.start == from.value());
    let name = module.as_ref().map_or_else(|| doc.va(at).and_then(|va| doc.image.as_ref()?.name_at(va)).map_or_else(|| format!("{:X}", from.value()), String::from), |m| stem(&m.0));
    Some(Counting { name, from, module: module.map(|m| m.1) })
}

impl Counting {
    /// How far a place is from there.
    pub fn row(&self, doc: &Doc, at: u64) -> Option<i64> {
        // Further away than anything counts.
        const FAR: u64 = 1 << 32;
        let p = Place::of(doc, at);
        let by = self.from.to(p)?;
        (by.unsigned_abs() < FAR && self.module.as_ref().is_none_or(|m| m.contains(&p.value()))).then_some(by)
    }
}

/// What is counted from, for the status line.
pub fn base(doc: &Doc) -> Option<String> {
    counting(doc).map(|c| format!("from {}", c.name))
}

/// The places everybody starts from, such as `peb` or `kernel32 exports`, for the palette, which goes there.
pub fn landmarks(doc: &Doc) -> &[(String, u64)] {
    &doc.trail.found.landmarks
}

// ---------------------------------------------------------------- Carrying out

pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    let Some(d) = app.doc() else { return true };
    let action = match cmd {
        // The same place again stops it.
        Cmd::CountFromHere => Action::Base(Some(d.focus().start).filter(|c| d.trail.base != Some(*c))),
        Cmd::NextSibling => Action::Trail(Hop::Next),
        Cmd::PrevSibling => Action::Trail(Hop::Previous),
        _ => return false,
    };
    app.act(ctx, action);
    true
}

/// Carries out `Action::Base` and `Action::Trail`.
pub fn act(app: &mut App, ctx: &Context, action: Action) {
    let now = ctx.input(|i| i.time);
    let Some(d) = app.doc_mut() else { return };
    let hop = match action {
        Action::Base(at) => return d.trail.base = at,
        Action::Trail(h) => h,
        _ => return,
    };
    let go = |d: &mut Doc, to: u64| d.jump(to..to + 1, false, now);
    match hop {
        Hop::Into(at) => {
            let Some(to) = target(d, at) else { return app.say(ctx, "Nothing to follow here", true) };
            // The way back goes by the number.
            if d.focus().start != at {
                go(d, at);
            }
            follow(d, at, to);
            go(d, to);
        }
        Hop::Back | Hop::Forward => d.revisit(hop == Hop::Forward, now),
        Hop::Next | Hop::Previous => {
            let turned = d.trail.here.turned;
            match sibling(d, hop == Hop::Next) {
                Ok(to) => {
                    let before = d.disasm.light.back.len();
                    go(d, to);
                    // However many are turned through, the way back leads to where that began.
                    let back = &mut d.disasm.light.back;
                    if turned == Some(before) && back.len() > before {
                        back.pop();
                    }
                    d.trail.here.turned = Some(back.len());
                }
                Err(e) => app.say(ctx, e, true),
            }
        }
        Hop::Step(n) => {
            let w = &d.trail.here.walk;
            let to = if n == 0 { w.start.map(|s| s.0) } else { w.steps.get(n - 1).map(|s| s.to) };
            match to.and_then(|p| p.at(d)) {
                Some(to) => go(d, to),
                None => app.say(ctx, "There is no memory there any more", true),
            }
        }
        Hop::CopyExpression | Hop::CopyC | Hop::Keep => match text(d, hop) {
            Some(t) if hop == Hop::Keep => app.act(ctx, Action::Keep(t)),
            Some(t) => app.act(ctx, Action::CopyText(t, if hop == Hop::CopyC { "Trail copied as C" } else { "Trail copied as an expression" })),
            None => app.say(ctx, "Follow a number first", true),
        },
        Hop::Accept => {
            if let Some(m) = found::accept(d, ctx) {
                app.say(ctx, format!("{m} is known from here on"), false);
            }
        }
    }
}
