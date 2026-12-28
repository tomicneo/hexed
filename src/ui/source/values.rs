//! What the names in a text hold: fields in bytes, variables at a stop.
use super::{
    Of,
    follow::Shape,
    known::{Around, Scene},
    names::{From, Words},
    text::Value,
    tree::{self, Line, Open, Root},
};
use crate::{
    core::ask::{self, Scope},
    dbg::{Memory, moment::Moment},
    re::{
        evidence,
        source::{
            FileId, Ink, Lines, Member, Text, Variable, Where,
            holds::{Holds, Thing},
            say::{Said, Say},
        },
        types::{Kind, Mark, Origin, Prim, Type, Types, read},
    },
    ui::{
        doc::{Action, Doc},
        panels::types::caret,
        panes,
        theme::*,
        cut,
        widgets::{galley, icon_button, ph},
    },
};
use eframe::egui::{Color32, Rect, Role, ScrollArea, Sense, Ui, WidgetInfo, pos2, text::LayoutJob, vec2};
use std::{collections::HashMap, ops::Range, sync::Arc};

/// Characters of one value behind a line.
const SHORT: usize = 56;
/// Values behind one line of code.
const MANY: usize = 4;
/// Lines before the arrow that are looked through for variables.
const ABOVE: u32 = 400;

// ---------------------------------------------------------------- Ways through a type

pub(super) enum Part<'a> {
    Name(&'a str),
    Index(&'a str),
}

/// The steps of `->pair[1].x`.
pub(super) fn parts(path: &str) -> Vec<Part<'_>> {
    path.split(['.', '[', '>']).map(|p| p.trim_end_matches('-')).filter(|p| !p.is_empty()).map(|p| p.strip_suffix(']').map_or(Part::Name(p), Part::Index)).collect()
}

type Bits = Option<(u8, u8)>;

/// A member by its name, also of a base class or of a union without a name.
fn member(types: &Types, ty: &Type, name: &str, depth: usize) -> Option<(u64, Type, Bits)> {
    let Type::Named(n) = types.strip(ty) else { return None };
    let (Kind::Struct(fields) | Kind::Union(fields)) = &types.get(n)?.kind else { return None };
    if let Some(f) = fields.iter().find(|f| *f.name == *name) {
        return Some((f.offset as u64, f.ty.clone(), f.bits));
    }
    // A base has the name of its type.
    let inside = fields.iter().filter(|f| depth < 8 && (f.name.is_empty() || matches!(types.strip(&f.ty), Type::Named(n) if n.ends_with(&*f.name))));
    inside.into_iter().find_map(|f| member(types, &f.ty, name, depth + 1).map(|(at, ty, bits)| (at + f.offset as u64, ty, bits)))
}

/// Where the field `path` of `ty` begins, in the same piece of memory.
pub(super) fn offset_of(types: &Types, ty: &Type, path: &str) -> Option<u64> {
    let (mut ty, mut at) = (ty.clone(), 0);
    for p in parts(path) {
        let (by, inner) = match (p, types.strip(&ty)) {
            (Part::Index(i), Type::Array(each, _)) => (i.parse::<u64>().ok()?.checked_mul(types.size_of(each))?, (**each).clone()),
            (Part::Name(n), _) => member(types, &ty, n, 0).map(|m| (m.0, m.1))?,
            _ => return None,
        };
        (ty, at) = (inner, at + by);
    }
    Some(at)
}

/// The type at the end of a way that may lead through pointers.
pub(super) fn through(types: &Types, ty: &Type, way: &str) -> Option<Type> {
    let mut ty = ty.clone();
    for p in parts(way) {
        ty = match p {
            Part::Index(_) => match types.strip(&ty) {
                Type::Array(each, _) | Type::Pointer(each) => (**each).clone(),
                _ => return None,
            },
            Part::Name(n) => {
                while let Type::Pointer(to) = types.strip(&ty) {
                    ty = (**to).clone();
                }
                member(types, &ty, n, 0)?.1
            }
        };
    }
    Some(ty)
}

/// The type with a definition that something is made of or leads to.
pub(in crate::ui) fn shape(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(n) => Some(n.to_string()),
        Type::Pointer(t) | Type::Array(t, _) | Type::Offset(_, _, t) | Type::Counted(t, _) => shape(t),
        Type::List(n, _) => Some(n.to_string()),
        Type::Prim(_) | Type::Function => None,
    }
}

// ---------------------------------------------------------------- Variables

/// One call of the program at a stop.
#[derive(Clone, Copy)]
pub(in crate::ui) struct Here<'a> {
    pub(super) doc: &'a Doc,
    pub(super) m: &'a Moment,
    /// Where the module of the call is in the program, and how far from where the document has it.
    pub(super) base: u64,
    pub(super) slide: u64,
    pub(super) lines: &'a Lines,
    pub(super) scene: &'a Scene,
    pub(super) rva: u32,
    /// Which of the functions that are inlined there.
    pub(super) level: usize,
}

const NOT_KEPT: &str = "Not kept here by the compiler";
const UNSURE: &str = "Optimized code: the PDB does not say where it is at this instruction";
pub(super) const UNREAD: &str = "What it held is not known in this call";

/// For questions that are about types alone.
pub(super) fn unread(types: &Types) -> Holds<'_> {
    Holds { types, read: &|_, _| false }
}

impl<'a> Here<'a> {
    /// What the selected call of a moment looks like, in the memory of the program or in the file that
    /// was opened. `None` until its PDB was read.
    pub fn new(doc: &'a Doc, m: &'a Moment) -> Option<Self> {
        let stop = doc.lines.stop.filter(|s| (s.when, s.stop, s.thread, s.frame) == (m.when, m.view.stop, m.view.thread, m.frame))?;
        let (i, l, rva) = doc.lines.at(stop.va)?;
        let scene = l.scenes.peek(&rva)?;
        let ip = if m.frame == 0 { m.view.ip()? } else { m.view.frames.get(m.frame)?.ip.wrapping_sub(1) };
        let slide = ip.wrapping_sub(stop.va);
        Some(Self { doc, m, slide, base: doc.lines.modules[i].base.wrapping_add(slide), lines: &l.pdb.lines, scene, rva, level: stop.stands.level(&scene.at, scene.code.start) })
    }

    fn register(&self, name: &str) -> Option<u128> {
        match Scope::name(self.m, name)? {
            ask::Value::Number { v, .. } => Some(v),
            _ => None,
        }
    }

    pub fn with<R>(&self, f: impl FnOnce(&Holds) -> R) -> R {
        reading(self.doc, self.m, f)
    }

    /// The variables of the function, each name once, as those of an inner block cover the others.
    pub fn variables(&self) -> impl Iterator<Item = &'a Variable> {
        let (scene, level) = (self.scene, self.level);
        scene.vars.iter().enumerate().filter(move |(i, v)| v.level == level && !scene.vars[..*i].iter().any(|o| o.level == level && o.name == v.name)).map(|x| x.1)
    }

    /// Why a variable has no value here, or the value.
    pub fn of(&self, v: &Variable) -> Result<Thing, &'static str> {
        self.of_module(v, self.base)
    }

    /// The same for one of a module that begins elsewhere.
    fn of_module(&self, v: &Variable, base: u64) -> Result<Thing, &'static str> {
        if v.lost || v.parts.iter().any(|p| p.maybe) {
            return Err(UNSURE);
        }
        if v.parts.is_empty() {
            return Err(NOT_KEPT);
        }
        let (register, memory) = (|n: &str| self.register(n), |va: u64, out: &mut [u8]| Memory::read(self.m, va, out) == out.len());
        let bytes = v.bytes(base, register, memory);
        if !bytes.is_empty() && bytes.iter().all(Option::is_none) {
            return Err(UNREAD);
        }
        let thing = Thing { ty: v.ty.clone(), bytes, at: v.address(base, register, memory), bits: None };
        if v.refers { self.with(|h| h.inside(&thing)).ok_or(UNREAD) } else { Ok(thing) }
    }

    /// The variable that has a byte of memory, what it is, and how far into it the byte is.
    fn around(&self, va: u64) -> Option<(&'a Variable, Type, u64)> {
        self.variables().find_map(|v| {
            let t = self.of(v).ok()?;
            let by = va.checked_sub(t.at?)?;
            (by < self.doc.know.types.size_of(&t.ty).max(1)).then_some((v, t.ty, by))
        })
    }

    /// Its name for a byte of memory.
    pub fn lying(&self, va: u64) -> Option<String> {
        self.around(va).map(|(v, _, by)| if by == 0 { v.name.clone() } else { format!("{}+{by:X}", v.name) })
    }

    /// The bytes of the document that it has, if the one at `at` is among them.
    pub(super) fn mark(&self, at: u64) -> Option<Mark> {
        let (v, ty, by) = self.around(self.doc.live.as_ref()?.layout.address(at)?)?;
        let start = at.checked_sub(by)?;
        Some(Mark { range: start..start + self.doc.know.types.size_of(&ty), ty, name: v.name.clone(), origin: Origin::Known, confidence: 1.0, why: String::new() })
    }

    /// Something in the program's words.
    pub fn said(&self, text: &str) -> Result<Said, String> {
        let function = &self.scene.at.levels[self.level].function;
        let words = Words { doc: self.doc, types: &self.doc.know.types, lines: self.lines, vars: &self.scene.vars, rva: self.rva, level: self.level, function };
        let named = |n: &str| {
            let Some((v, from)) = words.find(n)? else { return Ok(None) };
            let base = if let From::At(base) = from { base.wrapping_add(self.slide) } else { self.base };
            self.of_module(&v, base).map(Some).map_err(Into::into)
        };
        let say = words.read(text)?;
        self.with(|h| say.value(*h, &named))
    }

    /// The value on one line, if it has a short form.
    pub fn text(&self, t: &Thing) -> Option<String> {
        self.with(|h| both(h, self.doc, t))
    }

    /// All there is to say about a name in the text.
    pub(super) fn card(&self, name: &str) -> Option<Card> {
        let types = &self.doc.know.types;
        let (var, way) = self.lines.meant(types, self.rva, self.level, name)?;
        let ty = through(types, &var.ty, &way);
        let mut card = Card { name: name.into(), ty: ty.as_ref().map(read::name).unwrap_or_default(), shape: ty.as_ref().and_then(shape), ..Default::default() };
        match self.said(name) {
            Ok(Said::Thing(t)) => {
                card.ty = read::name(&t.ty);
                card.shape = shape(&t.ty);
                card.value = self.text(&t).unwrap_or_default();
                card.to = self.with(|h| target(h, &t));
                card.at = t.at;
                card.keep = Some(name.into());
                card.rust = self.rust();
                card.held = Some(Held::at_stop(self.doc, self.m, t));
            }
            Ok(v) => card.value = self.with(|h| v.line(h)).unwrap_or_default(),
            Err(why) => card.why = why,
        }
        Some(card)
    }

    /// The names in the line of this call, and in the one before it.
    pub fn used(&self) -> &[String] {
        self.scene.used.get(self.level).map_or(&[], |u| u)
    }

    pub fn function(&self) -> String {
        self.scene.at.levels[self.level].function.clone()
    }

    pub fn rust(&self) -> bool {
        self.scene.at.levels.get(self.level).and_then(|l| self.lines.files().get(l.file as usize)).is_some_and(|f| f.ends_with(".rs"))
    }
}

/// Values as they are at a moment.
pub(in crate::ui) fn reading<R>(doc: &Doc, m: &Moment, f: impl FnOnce(&Holds) -> R) -> R {
    f(&Holds { types: &doc.know.types, read: &|va, out| Memory::read(m, va, out) == out.len() })
}

pub(in crate::ui) fn raw(doc: &Doc, m: &Moment, t: &Thing) -> Option<u64> {
    reading(doc, m, |h| h.raw(t))
}

/// Where a pointer of any kind leads.
pub(in crate::ui) fn points(doc: &Doc, m: &Moment, t: &Thing) -> Option<u64> {
    reading(doc, m, |h| h.pointer(t)).filter(|va| *va != 0)
}

/// On one line. Where a pointer leads to nothing that can be shown, it is at least known what is there.
pub(in crate::ui) fn short(h: &Holds, doc: &Doc, t: &Thing) -> Option<String> {
    let text = h.line(t)?;
    let va = h.pointer(t).filter(|va| format!("{va:X}") == text);
    Some(match va.and_then(|va| doc.image.as_ref()?.locate(va)) {
        Some(name) => format!("{text} {name}"),
        None => text,
    })
}

/// A whole number, or that of a name in a list, as the listing has it if that looks different.
pub(in crate::ui) fn number_of(h: &Holds, t: &Thing) -> Option<String> {
    let least = match h.types.strip(&t.ty) {
        Type::Prim(Prim::Int(..)) => 10,
        Type::Named(n) if matches!(h.types.get(n)?.kind, Kind::Enum { .. }) => 0,
        _ => return None,
    };
    h.raw(t).filter(|v| *v >= least).map(|v| if v > 9 { format!("0x{v:X}") } else { v.to_string() })
}

/// The value on one line, in both ways if it is a number.
pub(super) fn both(h: &Holds, doc: &Doc, t: &Thing) -> Option<String> {
    short(h, doc, t).map(|text| doubled(h, t, text))
}

fn doubled(h: &Holds, t: &Thing, text: String) -> String {
    match number_of(h, t) {
        Some(n) if n != text => format!("{text} ({n})"),
        _ => text,
    }
}

/// Where a pointer leads, and to what.
fn target(h: &Holds, t: &Thing) -> Option<(u64, Type)> {
    let Type::Pointer(to) = h.types.strip(&t.ty) else { return None };
    h.raw(t).filter(|v| *v != 0).map(|v| (v, (**to).clone()))
}

/// What a name means in a function that is not the one shown, or not at this place in it. `None` if it
/// is no variable of that function.
pub(super) fn resting(doc: &Doc, lines: &Lines, of: &Around, base: u64, name: &str, runs: bool) -> Option<Card> {
    let types = &doc.know.types;
    let (var, way) = lines.meant(types, of.rva, of.level, name)?;
    // One that lies at a place of its own holds something all the time.
    if let [part] = &var.parts[..]
        && let Where::Static(_) = part.at
        && let Some(card) = filed(doc, &var, base, name)
    {
        return Some(card);
    }
    let ty = through(types, &var.ty, &way);
    let function = &of.scene.at.levels[of.level].function;
    Some(Card {
        name: name.into(),
        ty: ty.as_ref().map(read::name).unwrap_or_default(),
        shape: ty.as_ref().and_then(shape),
        why: if runs { format!("A variable of {function}, with no value at the place that is shown") } else { format!("A variable of {function}, which is not running") },
        ..Default::default()
    })
}

/// The first word of a name, without what follows it.
fn head(name: &str) -> &str {
    &name[..name.find(['.', '[', '-']).unwrap_or(name.len())]
}

/// What a name means where it stands outside of functions, or in one that has no variable of that name.
pub(super) fn global(words: &Words, base: u64, name: &str) -> Option<Card> {
    match words.outside(head(name)) {
        Ok(found) => found.and_then(|(var, from)| filed(words.doc, &var, if let From::At(base) = from { base } else { base }, name)),
        Err(why) => Some(Card { name: name.into(), why, ..Default::default() }),
    }
}

/// A variable that the PDB puts at a place of its own, with the value it has in the document.
fn filed(doc: &Doc, var: &Variable, base: u64, name: &str) -> Option<Card> {
    let at = var.address(base, |_| None, |_, _| false)?;
    doc.image.as_ref()?.va_to_offset(at)?;
    let mut whole = Held::in_file(doc, Thing::at(var.ty.clone(), at));
    if var.refers {
        whole.root = whole.holds().inside(&whole.root)?;
    }
    let said = Say::parse(name).ok()?.value(whole.holds(), &|n| Ok((n == head(name)).then(|| whole.root.clone())));
    let Ok(Said::Thing(t)) = said else { return None };
    Some(standing(doc, name, Held { root: t, ..whole }))
}

/// What there is to say about a value that is read when it is looked into.
pub(super) fn standing(doc: &Doc, name: &str, held: Held) -> Card {
    let t = &held.root;
    Card {
        name: name.into(),
        ty: read::name(&t.ty),
        value: both(&held.holds(), doc, t).unwrap_or_default(),
        shape: shape(&t.ty),
        at: t.at,
        to: target(&held.holds(), t),
        held: Some(held),
        ..Default::default()
    }
}

/// A variable outside of functions by its address, where something says of what type it is.
pub(super) fn placed(doc: &Doc, name: &str, va: u64) -> Option<Card> {
    let ends = |s: &str| s == name || s.strip_suffix(name).is_some_and(|s| s.ends_with("::"));
    let m = doc.know.marks.all().iter().find(|m| ends(&m.name) && doc.va(m.range.start) == Some(va))?;
    Some(standing(doc, name, Held::in_file(doc, Thing::at(m.ty.clone(), va))))
}

/// Up to eight bytes, if all of them are known.
pub(super) fn number(bytes: &[Option<u8>]) -> Option<u64> {
    bytes.iter().take(8).rev().try_fold(0u64, |a, b| Some(a << 8 | (*b)? as u64))
}

// ---------------------------------------------------------------- Fields

/// The value of a field of an instance.
pub(super) fn field(doc: &Doc, s: &Shape, m: &Member) -> Option<String> {
    let at = s.at? + m.offset as u64;
    if at >= doc.len() {
        return None;
    }
    let env = doc.env().at(at);
    if let Some(p) = place(doc, s, m) {
        return Some(read::value_in(&env, &p));
    }
    if let Some((from, width)) = m.bits {
        let b: Vec<Option<u8>> = env.snap.slice(at..at + m.size.clamp(1, 8) as u64).iter().map(|b| Some(*b)).collect();
        return number(&b).map(|v| (v >> from & (1u64 << width.min(63)) - 1).to_string());
    }
    Some(read::value(&env, &m.ty, at))
}

/// The field as a place in the instance, where that says the same as the text.
pub(super) fn place(doc: &Doc, s: &Shape, m: &Member) -> Option<crate::re::types::Place> {
    let (base, at) = (s.at?, s.at? + m.offset as u64);
    read::place(&doc.know.types, &Type::Named(s.ty.as_str().into()), base, at).filter(|p| p.range.start == at && p.path == m.path && p.bits == m.bits)
}

/// The card of a field: what it holds, where that leads and what it means.
pub(super) fn about(doc: &Doc, s: &Shape, m: &Member) -> Card {
    let mut card = Card { name: m.path.clone(), ty: read::name(&m.ty), ..Default::default() };
    if let Some((from, width)) = m.bits {
        card.ty = format!("{}, {}", card.ty, if width == 1 { format!("bit {from}") } else { format!("bits {from} to {}", from + width - 1) });
    }
    card.notes.push(format!("offset {:X}, {}", m.offset, crate::ui::widgets::plural(m.size as u64, "byte", "bytes")));
    let Some(base) = s.at else { return card };
    card.value = field(doc, s, m).unwrap_or_default();
    let at = base + m.offset as u64;
    if let Some(l) = place(doc, s, m).and_then(|p| read::lead(&doc.env().at(at), &p)) {
        if !l.say.is_empty() {
            card.notes.push(format!("leads to {}", l.say));
        }
        card.to = l.target.map(|t| (t, l.ty));
    }
    card.at = doc.va(at);
    if card.at.is_none() {
        card.notes.push(format!("at offset {at:X}"));
    }
    card
}

// ---------------------------------------------------------------- Behind the lines

/// Values that were read, kept until something they depend on changes.
#[derive(Default)]
pub(super) struct Cells {
    shape_for: Option<(u64, u64, Option<u64>)>,
    fields: HashMap<(String, u32), String>,
    code_for: Option<CodeKey>,
    lines: HashMap<u32, Vec<(String, String)>>,
    /// What each variable held at this stop and at the one before, in which function.
    now: (String, u64, HashMap<String, String>),
    was: HashMap<String, String>,
    /// When the program stopped here.
    stop: (u64, f64),
    /// What the card under the pointer says.
    card: Option<((u64, String), Option<Arc<Card>>)>,
    pub tip: Option<Tip>,
}

/// Stop, thread, call, instruction, level, line, and what is known of the types.
pub(super) type CodeKey = (u64, u32, usize, u32, usize, u32, u64);

impl Cells {
    pub fn forget(&mut self) {
        (self.shape_for, self.code_for, self.card) = (None, None, None);
    }

    /// Note a stop, so that what is new can glow.
    pub fn stopped(&mut self, stop: u64, now: f64) {
        if self.stop.0 != stop {
            self.stop = (stop, now);
            self.card = None;
        }
    }

    pub fn since(&self) -> f64 {
        self.stop.1
    }

    /// The values of the fields that stand on a line.
    pub fn fields(&mut self, doc: &Doc, s: &Shape, line: u32, glow: f32) -> Vec<Value> {
        let Some(base) = s.at else { return vec![] };
        let key = Some((doc.buffer.generation, doc.revision, s.at));
        if self.shape_for != key {
            self.shape_for = key;
            self.fields.clear();
        }
        let on: Vec<&Member> = s.def.on(line).collect();
        let mut out = vec![];
        for m in &on {
            let text = self.fields.entry((m.path.clone(), m.offset)).or_insert_with(|| field(doc, s, m).unwrap_or_default()).clone();
            if text.is_empty() {
                continue;
            }
            let at = base + m.offset as u64;
            let changed = (at..at + (m.size as u64).min(64)).any(|b| doc.changed(b));
            let before = if on.len() > 1 { format!("{} ", m.path.rsplit('.').next().unwrap_or(&m.path)) } else { String::new() };
            out.push(value(&before, &text, changed, glow));
        }
        out
    }

    /// Read the variables of a function that the lines up to `line` name, each behind the last line that does.
    pub fn code(&mut self, here: &Here, text: &Text, file: FileId, line: u32, key: CodeKey) {
        let Here { scene, level, .. } = *here;
        if self.code_for == Some(key) {
            return;
        }
        self.code_for = Some(key);
        self.lines.clear();
        let Some(l) = scene.at.levels.get(level).filter(|l| l.file == file) else { return };
        self.turn(&l.function, key.0);
        let first = scene.spans[level].start.max(line.saturating_sub(ABOVE)).max(1);
        let mut seen: Vec<&str> = vec![];
        for n in (first..=line).rev() {
            let s = text.line(n);
            let inks = text.inks(n);
            for (i, (r, ink)) in inks.iter().enumerate() {
                let name = &s[r.clone()];
                let part = i > 0 && inks[i - 1].1 == Ink::Sign && matches!(&s[inks[i - 1].0.clone()], "." | "->" | "::");
                if *ink != Ink::Name || part || seen.contains(&name) {
                    continue;
                }
                let Some(v) = here.variables().find(|v| v.name == name) else { continue };
                seen.push(&v.name);
                if let Some(value) = here.of(v).ok().and_then(|t| here.text(&t)) {
                    self.now.2.insert(v.name.clone(), value.clone());
                    let on = self.lines.entry(n).or_default();
                    if on.len() < MANY {
                        on.push((v.name.clone(), value));
                    }
                }
            }
        }
    }

    /// Before the values of a function at a stop are noted, to compare them with those of the stop before.
    fn turn(&mut self, function: &str, stop: u64) {
        if self.now.0 != function {
            (self.now, self.was) = ((function.into(), stop, HashMap::new()), HashMap::new());
        }
        // The same stop is read again when more is known.
        let held = std::mem::take(&mut self.now.2);
        if self.now.1 != stop {
            (self.now.1, self.was) = (stop, held);
        }
    }

    /// The same as `code` with values that somebody else has found: line, name and value.
    pub fn found(&mut self, function: &str, key: CodeKey, find: impl FnOnce() -> Vec<(u32, String, String)>) {
        if self.code_for == Some(key) {
            return;
        }
        self.code_for = Some(key);
        self.lines.clear();
        self.turn(function, key.0);
        for (line, name, value) in find() {
            self.now.2.insert(name.clone(), value.clone());
            let on = self.lines.entry(line).or_default();
            if on.len() < MANY {
                on.push((name, value));
            }
        }
    }

    pub fn behind(&self, line: u32, glow: f32) -> Vec<Value> {
        let all = self.lines.get(&line).map_or(&[][..], |v| v);
        all.iter().map(|(name, v)| {
            let changed = self.was.get(name).is_some_and(|w| w != v);
            value(&format!("{name} = "), v, changed, glow)
        }).collect()
    }

    /// The lines that have something behind them.
    pub fn valued(&self) -> Vec<u32> {
        self.lines.keys().copied().collect()
    }

    pub fn clear_code(&mut self) {
        self.code_for = None;
        // Also those of the text before, when another one has come.
        self.lines.clear();
    }

    /// The card for a name, made once for as long as the pointer stays on it.
    pub fn card(&mut self, key: (u64, String), make: impl FnOnce() -> Option<Card>) -> Option<Arc<Card>> {
        if self.card.as_ref().is_none_or(|c| c.0 != key) {
            self.card = Some((key, make().map(Arc::new)));
        }
        self.card.as_ref()?.1.clone()
    }
}

/// A value behind a line, short, and all of it for whoever points at it.
fn value(before: &str, s: &str, changed: bool, glow: f32) -> Value {
    let s = s.replace(['\n', '\r', '\t'], " ");
    let (text, whole) = match s.char_indices().nth(SHORT) {
        Some((i, _)) => (format!("{before}{}…", s[..i].trim_end()), Some(format!("{before}{s}"))),
        None => (format!("{before}{s}"), None),
    };
    Value { text, whole, changed, glow: if changed { glow } else { 0.0 } }
}

// ---------------------------------------------------------------- The card

/// A value with a way to read what it leads to, also when the program is elsewhere by then.
#[derive(Clone)]
pub(super) struct Held {
    types: Types,
    read: Arc<dyn Fn(u64, &mut [u8]) -> bool + Send + Sync>,
    root: Thing,
}

impl Held {
    /// In the memory of the program as it was at a stop.
    pub fn at_stop(doc: &Doc, m: &Moment, root: Thing) -> Self {
        let m = m.clone();
        Self { types: doc.know.types.clone(), read: Arc::new(move |va, out| Memory::read(&m, va, out) == out.len()), root }
    }

    /// In what the document has.
    pub fn in_file(doc: &Doc, root: Thing) -> Self {
        let (image, snap) = (doc.image.clone(), doc.buffer.snapshot());
        Self { types: doc.know.types.clone(), read: Arc::new(move |va, out| image.as_ref().is_some_and(|i| evidence::bytes(i, &snap, va, out) == out.len())), root }
    }

    fn holds(&self) -> Holds<'_> {
        Holds { types: &self.types, read: &*self.read }
    }
}

#[derive(Clone, Default)]
pub(super) struct Card {
    pub name: String,
    pub ty: String,
    pub value: String,
    /// Said instead of a value.
    pub why: String,
    pub notes: Vec<String>,
    /// The type with fields that it has or leads to.
    pub shape: Option<String>,
    /// Where it is, and what it leads to.
    pub at: Option<u64>,
    pub to: Option<(u64, Type)>,
    pub held: Option<Held>,
    /// The program's words for it, if it can be kept.
    pub keep: Option<String>,
    pub rust: bool,
}

/// A card on the screen.
pub(super) struct Tip {
    pub card: Arc<Card>,
    /// What it is about, and where it is itself.
    pub anchor: Rect,
    pub rect: Rect,
    /// When the pointer came.
    pub since: f64,
    open: Open,
    lines: Vec<Line>,
}

impl Tip {
    pub fn new(card: Arc<Card>, anchor: Rect, since: f64) -> Self {
        let mut tip = Self { card, anchor, rect: Rect::NOTHING, since, open: Open::default(), lines: vec![] };
        tip.grow();
        tip
    }

    fn grow(&mut self) {
        self.lines.clear();
        if let Some(h) = &self.card.held {
            let root = Root { key: String::new(), name: String::new(), say: None, thing: h.root.clone(), open: true };
            tree::grow(&h.holds(), root, &self.open, self.card.rust, &mut self.lines);
        }
        // The first is the value itself, which has a line of its own.
        self.lines.drain(..1.min(self.lines.len()));
        if let Some(h) = &self.card.held {
            for l in &mut self.lines {
                l.text = l.text.take().map(|t| doubled(&h.holds(), &l.thing, t));
            }
        }
    }
}

const WIDTH: f32 = 440.0;
const STEP: f32 = 17.0;

pub(super) fn show(ui: &mut Ui, tip: &mut Tip) -> Option<Action> {
    let c = tip.card.clone();
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.set_max_width(WIDTH);
    let line = |ui: &mut Ui, parts: &[(&str, Color32, Option<Action>)]| {
        let mut out = None;
        // What has no room beside the one before goes below it, and is broken where it is too long for that as well.
        let (mut at, mut size) = (vec2(0.0, 0.0), vec2(1.0, 15.0));
        let mut laid = vec![];
        for (s, c, go) in parts.iter().filter(|p| !p.0.is_empty()) {
            let g = cut::lines(ui, LayoutJob::simple_singleline(s.replace(['\n', '\r', '\t'], " "), mono(11.5), *c), WIDTH);
            if at.x > 0.0 && at.x + g.size().x > WIDTH {
                at = vec2(0.0, size.y);
            }
            size = size.max(at + g.size());
            laid.push((g, *c, go, at));
            at.x += laid[laid.len() - 1].0.size().x + 10.0;
        }
        let (r, _) = ui.allocate_exact_size(size.min(vec2(WIDTH, f32::INFINITY)), Sense::hover());
        for (i, (g, c, go, at)) in laid.into_iter().enumerate() {
            let place = Rect::from_min_size(r.min + at, g.size());
            let mut color = c;
            if let Some(go) = go {
                let resp = ui.interact(place.expand2(vec2(3.0, 1.0)), panes::id(("card-link", i, r.top() as i32)), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, g.text()));
                if resp.hovered() {
                    color = LINK();
                    ui.painter().hline(place.x_range(), place.bottom() - 0.5, eframe::egui::Stroke::new(1.0, fade(LINK(), 0.6)));
                }
                if resp.clicked() {
                    out = Some(go.clone());
                }
            }
            ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).galley_with_override_text_color(place.min, g, color);
        }
        out
    };
    let definition = c.shape.clone().map(|s| Action::Definition(Of::Type(s)));
    let mut out = line(ui, &[(&c.name, TEXT(), None), (&c.ty, FAINT(), definition)]);
    if c.why.is_empty() {
        if !c.value.is_empty() {
            line(ui, &[(&c.value, LINK(), None)]);
        }
    } else {
        ui.label(eframe::egui::RichText::new(&c.why).font(crate::ui::theme::ui(12.0)).color(DIM()));
    }
    let mut flip = None;
    if !tip.lines.is_empty() {
        ui.add_space(2.0);
        let name = |l: &Line| 14.0 * l.depth as f32 + galley(ui, &l.name, mono(11.5), DIM(), 200.0).size().x;
        let column = tip.lines.iter().take(200).map(name).fold(0.0, f32::max).min(WIDTH * 0.5) + 14.0;
        let wide = |l: &Line| l.text.as_ref().map_or(0.0, |t| galley(ui, t, mono(11.5), DIM(), WIDTH - column).size().x);
        let width = (column + tip.lines.iter().take(200).map(wide).fold(0.0, f32::max) + 12.0).clamp(180.0, WIDTH);
        let area = ScrollArea::vertical().id_salt("card").max_height(16.0 * STEP).auto_shrink([true, true]);
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, STEP, tip.lines.len(), |ui, rows| {
            for i in rows {
                let l = &tip.lines[i];
                let (r, _) = ui.allocate_exact_size(vec2(width, STEP), Sense::hover());
                let opens = l.opens || l.left > 0;
                let resp = ui.interact(r, panes::id(("card-row", i)), if opens { Sense::click() } else { Sense::hover() });
                let hot = opens && resp.hovered();
                let x = r.left() + 14.0 * (l.depth as f32 - 1.0);
                let y = r.center().y;
                if l.left > 0 {
                    let g = galley(ui, &format!("{} more", crate::ui::widgets::commas(l.left)), crate::ui::theme::ui(11.5), FAINT(), width);
                    ui.painter().galley_with_override_text_color(pos2(x + 12.0, y - g.size().y / 2.0), g, if hot { TEXT() } else { FAINT() });
                } else {
                    if l.opens {
                        caret(ui, pos2(x + 4.0, y), l.open as u8 as f32, if hot { TEXT() } else { FAINT() });
                    }
                    let quiet = l.stored();
                    let font = if quiet { crate::ui::theme::ui(11.5) } else { mono(11.5) };
                    let g = galley(ui, &l.name, font, if quiet { FAINT() } else { DIM() }, r.left() + if l.text.is_some() { column } else { width } - x - 16.0);
                    ui.painter().galley(pos2(x + 12.0, y - g.size().y / 2.0), g, DIM());
                    if let Some(t) = &l.text {
                        let g = galley(ui, t, mono(11.5), TEXT(), width - column);
                        ui.painter().galley(pos2(r.left() + column, y - g.size().y / 2.0), g, TEXT());
                    }
                }
                resp.widget_info(|| WidgetInfo::labeled(if opens { Role::Button } else { Role::Label }, true, format!("{} {}", l.name, l.text.as_deref().unwrap_or_default())));
                if resp.clicked() {
                    flip = Some((l.key.clone(), l.left > 0));
                }
            }
        });
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.add_space(2.0);
    }
    for n in &c.notes {
        line(ui, &[(n, FAINT(), None)]);
    }
    if c.at.is_some() || c.keep.is_some() {
        ui.horizontal(|ui| {
            if let Some(at) = c.at {
                out = out.take().or(line(ui, &[(&format!("at {at:X}"), FAINT(), Some(Action::GotoAddress(at)))]));
            }
            if let Some(say) = &c.keep
                && icon_button(ui, ph::BINOCULARS, "Watch this value", 18.0).clicked()
            {
                out = Some(Action::Keep(super::say::stored(say, true)));
            }
        });
    }
    if let Some((key, more)) = flip {
        if more { tip.open.more(&key) } else { tip.open.flip(&key) }
        tip.grow();
    }
    out
}

/// Bytes that a field takes in the document.
pub(super) fn span(s: &Shape, m: &Member) -> Option<Range<u64>> {
    let at = s.at? + m.offset as u64;
    Some(at..at + m.size.max(1) as u64)
}
