//! What bytes that nobody has said anything about may be.
use super::{
    home,
    model::{Act, For},
    subject,
    who::{self, Focus},
};
use crate::{
    core::jobs::{self, Job},
    dbg::{Memory, Region, RegionKind, View, live::Layout, moment::{self, Moment, When}},
    re::{
        heap::{self, Block},
        image::Image,
        know::Knowledge,
        smart::plausible,
        source::amend::{self, Expect, New, Op, What, Yours},
        sym::derive::live_rtti,
        types::{Kind, Type, Types, parse, read},
    },
    ui::{
        app::App,
        debug::{names, panel::{cell, child, takes}},
        doc::{Action, Doc},
        shape_ui,
        theme::*,
        widgets::{Tone, button, icon_button, ph, plural, text_at},
    },
};
use eframe::egui::{self, Context, Key, Rect, Role, ScrollArea, Ui, WidgetInfo, pos2, vec2};
use std::{
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// While the program runs, what a pointer leads to changes without the pointer. So long an answer is good.
const GOOD: Duration = Duration::from_secs(2);
/// Memory that is not there within this time will not come.
const PATIENCE: Duration = Duration::from_secs(1);
/// Old answers that are worked out again at a time, and how long such a time is.
const AGAIN: (u32, Duration) = (24, Duration::from_millis(12));
/// Answers that are kept.
const KEPT: usize = 8192;
/// Longest text that a field is suggested for, in characters.
const LETTERS: usize = 256;
/// A class is worked out up to this size, and an object that nobody knows the size of is taken to have `RAW`.
const LARGE: u32 = 64 << 10;
const RAW: u32 = 0x100;

#[derive(Clone, PartialEq, Debug)]
pub struct Hint {
    pub text: String,
    /// The type and name it suggests. The type may be shorter than the bytes, or longer for a text. Without
    /// a name the offset says enough.
    pub ty: String,
    /// The type of a second number behind the first, if the bytes look like two.
    pub then: Option<&'static str>,
    pub name: String,
    pub kind: names::Kind,
}

impl Hint {
    /// Every type it suggests, in words.
    pub fn types(&self, between: &str) -> String {
        self.then.map_or_else(|| self.ty.clone(), |then| format!("{}{between}{then}", self.ty))
    }
}

/// Every way to read these bytes, for the foot and the columns. The numbers are those of an `int`, or of
/// fewer bytes if there are no four.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Readings {
    pub int: String,
    pub uint: String,
    pub float: Option<String>,
    pub double: Option<String>,
    pub text: Option<String>,
    /// The type of that text, which may be longer than these bytes.
    pub letters: String,
    pub pointer: Option<String>,
}

struct Kept<T> {
    is: T,
    at: Instant,
    /// Since when it is waited for, as long as some of its memory is not there.
    since: Option<Instant>,
    /// When it was wanted last.
    wanted: Instant,
    /// It was shown as it is, since the rest did not come in time.
    settled: bool,
    /// There is other memory since, and what leads to it is something else now.
    old: bool,
}

impl<T> Kept<T> {
    /// Whether what is missing will hardly come any more.
    fn late(&self, now: Instant) -> bool {
        self.since.is_some_and(|t| now.saturating_duration_since(t) >= PATIENCE)
    }
}

type Answers<T> = HashMap<(u64, Box<[u8]>), Kept<T>>;

/// Hints by place and bytes. Not `names::Cache`, which is good for one stop only.
#[derive(Default)]
pub struct Cache {
    /// What was looked at: the process, its stop and modules, and what is known about them.
    key: Option<(u32, u64, When, usize, u64, u64)>,
    /// The memory map by then. A program that runs gets another one every now and then.
    map: usize,
    hints: Answers<Option<Hint>>,
    readings: Answers<Readings>,
    /// Classes by the address of their table.
    tables: HashMap<u64, Option<String>>,
    pace: Pace,
    work: Option<Work>,
}

impl Cache {
    /// Whether fields are looked for, or were found and wait to be chosen.
    pub(super) fn works(&self) -> bool {
        self.work.is_some()
    }
}

/// When the present time began, and how much was done in it.
#[derive(Default)]
struct Pace(Option<Instant>, u32);

impl Pace {
    fn may(&mut self, now: Instant) -> bool {
        if self.0.is_none_or(|t| now.saturating_duration_since(t) > AGAIN.1) {
            *self = Self(Some(now), 0);
        }
        self.1 += 1;
        self.1 <= AGAIN.0
    }
}

/// Notes when something could not be read although memory is there, which then has yet to be fetched.
struct Noted<'a> {
    under: Option<&'a dyn Memory>,
    view: &'a View,
    short: AtomicBool,
}

impl Memory for Noted<'_> {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let Some(under) = self.under else { return 0 };
        let n = under.read(va, out);
        if n < out.len() && names::region_at(self.view, va.saturating_add(n as u64)).is_some_and(|r| r.read && !r.guard) {
            self.short.store(true, Ordering::Relaxed);
        }
        n
    }
}

/// The answer to one question, worked out if there is none or it is old. That shows until a new one is
/// complete.
fn answer<T: Clone>(all: &mut Answers<T>, pace: &mut Pace, running: bool, now: Instant, va: u64, bytes: &[u8], work: impl FnOnce() -> (T, bool)) -> (T, bool) {
    let key = (va, Box::from(bytes));
    let mut old = all.get_mut(&key);
    if let Some(k) = &mut old {
        k.settled |= k.late(k.wanted);
        // Time in which nobody asked was no waiting: the memory may have come meanwhile, or gone again.
        if now.saturating_duration_since(std::mem::replace(&mut k.wanted, now)) >= PATIENCE {
            k.since = k.since.map(|_| now);
        }
        let age = now.saturating_duration_since(k.at);
        let waits = k.since.is_some() && !k.late(now);
        if !waits && !(running && (std::mem::take(&mut k.old) || age > GOOD && pace.may(now))) {
            return (k.is.clone(), k.since.is_none());
        }
    }
    let (is, whole) = work();
    // What was known of it is better than half an answer.
    if let Some(k) = old.as_ref().filter(|k| !whole && k.since.is_none()) {
        return (k.is.clone(), true);
    }
    let since = (!whole).then(|| old.as_ref().and_then(|k| k.since).unwrap_or(now));
    let settled = !whole && old.is_some_and(|k| k.settled);
    if all.len() >= KEPT {
        all.retain(|_, k| now.saturating_duration_since(k.at) < GOOD);
        if all.len() >= KEPT {
            all.clear();
        }
    }
    all.insert(key, Kept { is: is.clone(), at: now, since, wanted: now, settled, old: false });
    (is, whole)
}

impl Cache {
    /// Forget everything that was about another stop or other modules, or before something was said.
    fn about(&mut self, eyes: &names::Eyes) {
        let (v, doc) = (eyes.view, eyes.doc.map_or((0, 0), |d| (d.id, d.revision)));
        let key = Some((v.pid, v.stop, eyes.moment.map_or(When::Now, |m| m.when), v.modules.as_ptr() as usize, doc.0, doc.1));
        if self.key != key {
            *self = Self { key, work: self.work.take(), ..Self::default() };
        }
        let map = v.regions.as_ptr() as usize;
        if std::mem::replace(&mut self.map, map) != map {
            // They show until there are new ones, so that nothing flickers in a program that is busy with its memory.
            self.hints.values_mut().for_each(|k| k.old = true);
            self.readings.values_mut().for_each(|k| k.old = true);
            self.tables.retain(|_, name| name.is_some());
        }
    }

    fn hint_at(&mut self, eyes: &names::Eyes, va: u64, bytes: &[u8], ptr: u8, now: Instant) -> Option<Hint> {
        if bytes.iter().all(|b| *b == 0) {
            return None;
        }
        self.about(eyes);
        let Self { hints, tables, pace, .. } = self;
        let (is, whole) = answer(hints, pace, running(eyes), now, va, bytes, || noted(eyes, |eyes| Guess { eyes, said: Said::of(eyes), tables }.hint(va, bytes, ptr)));
        // Nothing until it is certain, instead of something that turns into something else.
        let gone = || self.hints.get(&(va, Box::from(bytes))).is_some_and(|k| k.settled || k.late(now));
        is.filter(|_| whole || gone())
    }
}

fn running(eyes: &names::Eyes) -> bool {
    eyes.now() && eyes.view.alive() && !eyes.view.stopped()
}

/// Work something out, and tell whether all the memory for it was there.
fn noted<T>(eyes: &names::Eyes, work: impl FnOnce(&names::Eyes) -> T) -> (T, bool) {
    let memory = Noted { under: eyes.memory, view: eyes.view, short: false.into() };
    let is = work(&names::Eyes { memory: Some(&memory), ..*eyes });
    (is, !memory.short.load(Ordering::Relaxed))
}

/// What to suggest for unknown bytes at `va`. The first that says something: a pointer, a text, a number.
pub fn hint(cache: &mut Cache, eyes: &names::Eyes, va: u64, bytes: &[u8], ptr: u8) -> Option<Hint> {
    cache.hint_at(eyes, va, bytes, ptr, Instant::now())
}

pub fn readings(cache: &mut Cache, eyes: &names::Eyes, va: u64, bytes: &[u8], ptr: u8) -> Readings {
    cache.about(eyes);
    let Cache { readings, tables, pace, .. } = cache;
    answer(readings, pace, running(eyes), Instant::now(), va, bytes, || noted(eyes, |eyes| Guess { eyes, said: Said::of(eyes), tables }.readings(va, bytes, ptr))).0
}

/// What has been said about places in memory.
#[derive(Clone, Copy)]
struct Said<'a> {
    know: &'a Knowledge,
    /// Where they are in the document, unless that is a file.
    layout: Option<&'a Layout>,
    /// An object that is known besides, and its class.
    own: Option<(u64, &'a str)>,
}

impl<'a> Said<'a> {
    fn of(eyes: &names::Eyes<'a>) -> Option<Self> {
        eyes.doc.map(|d| Said { know: &d.know, layout: d.live.as_ref().map(|l| &*l.layout), own: None })
    }

    /// The class of the object that begins there.
    fn class(&self, image: Option<&Image>, va: u64) -> Option<&'a str> {
        if let Some((_, class)) = self.own.filter(|o| o.0 == va) {
            return Some(class);
        }
        let at = self.layout.map_or_else(|| image?.va_to_offset(va), |l| l.offset(va))?;
        let m = self.know.marks.innermost(at).filter(|m| m.range.start == at)?;
        match &m.ty {
            Type::Named(n) if self.know.types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_))) => Some(n),
            _ => None,
        }
    }
}

/// A 32-bit number that means something: small and whole, or a fraction of a size that people use.
fn number(b: [u8; 4]) -> Option<(String, &'static str)> {
    let (i, f) = (i32::from_le_bytes(b), f32::from_le_bytes(b));
    match i {
        0 => None,
        _ if plausible(f.into()) => Some((format!("float {f}"), "float")),
        -0xFFFF..0x1_0000 => Some((format!("int {i}"), "int")),
        _ => None,
    }
}

/// As short as it can be said without being wrong.
fn spelled(f: f64, text: String) -> String {
    if f == 0.0 || plausible(f) || !f.is_finite() { text } else { format!("{f:.3e}") }
}

struct Guess<'a> {
    eyes: &'a names::Eyes<'a>,
    said: Option<Said<'a>>,
    tables: &'a mut HashMap<u64, Option<String>>,
}

impl Guess<'_> {
    fn hint(&mut self, va: u64, bytes: &[u8], ptr: u8) -> Option<Hint> {
        let value = (bytes.len() == ptr as usize && matches!(ptr, 4 | 8)).then(|| wide(bytes));
        value.and_then(|v| self.pointer(v, ptr)).or_else(|| self.text(va, bytes)).or_else(|| numbers(bytes))
    }

    /// The class whose table of functions this is.
    fn table(&mut self, va: u64, ptr: u8) -> Option<String> {
        if let Some(known) = self.tables.get(&va) {
            return known.clone();
        }
        let named = self.eyes.image.and_then(|i| i.name_at(va)).and_then(shape_ui::table_of).map(str::to_string);
        let (found, whole) = match named {
            Some(n) => (Some(n), true),
            None => noted(self.eyes, |eyes| eyes.view.module_at(va).and_then(|m| live_rtti::class(&|va, out| eyes.read(va, out), va, m.base, m.size, ptr))),
        };
        if whole {
            self.tables.insert(va, found.clone());
        }
        found
    }

    /// The class of an object: what was said of it, else by its table.
    fn class(&mut self, va: u64, ptr: u8) -> Option<String> {
        if let Some(c) = self.said.and_then(|s| s.class(self.eyes.image, va)) {
            return Some(c.to_string());
        }
        self.eyes.pointer(va).filter(|t| *t >= 0x1_0000).and_then(|t| self.table(t, ptr))
    }

    /// How a class is called in C. `None` if it has yet to be made.
    fn declared(&self, class: &str) -> Option<String> {
        let name = amend::c_name(class);
        let Some(types) = self.said.map(|s| &s.know.types) else { return Some(name) };
        [class, &name].into_iter().find(|n| types.get(n).is_some()).map(str::to_string)
    }

    fn pointer(&mut self, v: u64, ptr: u8) -> Option<Hint> {
        if v < 0x1_0000 {
            return None;
        }
        let hint = |text: String, ty: &str, name: &str, kind| Some(Hint { text, ty: ty.into(), then: None, name: name.into(), kind });
        let region = names::region_at(self.eyes.view, v);
        let code = region.map_or_else(|| self.eyes.image.and_then(|i| i.section_of(v)).is_some_and(|s| s.exec), |r| r.exec);
        if !code && let Some(class) = self.table(v, ptr) {
            return hint(format!("{class}::vftable"), "void **", "vtable", names::Kind::Name);
        }
        if !code && let Some(class) = self.class(v, ptr) {
            let (short, ty) = (amend::c_name(class.rsplit("::").next().unwrap_or(&class)), self.declared(&class).map_or("void *".into(), |n| format!("{n} *")));
            let mut name = short.chars();
            let name: String = name.next().into_iter().flat_map(char::to_lowercase).chain(name).collect();
            return hint(format!("→ {class}"), &ty, &name, names::Kind::Pointee);
        }
        let Some(h) = self.eyes.describe(v) else {
            // Memory that says nothing. That a number leads there by chance is likely only if it is an odd one.
            return region.filter(|_| v.is_multiple_of(ptr as u64)).and_then(|_| hint(format!("→ {v:X}"), "void *", "", names::Kind::Pointee));
        };
        let ty = match h.kind {
            _ if code => "void (*)()",
            names::Kind::Text => {
                let mut b = [0; 2];
                if self.eyes.read(v, &mut b) == 2 && b[1] == 0 { "WCHAR *" } else { "char *" }
            }
            _ => "void *",
        };
        hint(h.text, ty, "", h.kind)
    }

    /// A text that is in the bytes themselves, however far it goes on.
    fn text(&self, va: u64, bytes: &[u8]) -> Option<Hint> {
        let own = |at: u64, out: &mut [u8]| {
            let b = bytes.get((at - va) as usize..).unwrap_or_default();
            let n = b.len().min(out.len());
            out[..n].copy_from_slice(&b[..n]);
            n
        };
        moment::text(&own, va, bytes.len())?;
        let on = |at: u64, out: &mut [u8]| {
            let n = own(at, out);
            n + if n < out.len() { self.eyes.read(at + n as u64, &mut out[n..]) } else { 0 }
        };
        // What comes after it may be no text and not its end either. Then only this much is.
        let (s, more) = moment::text(&on, va, LETTERS).or_else(|| moment::text(&own, va, bytes.len()))?;
        let wide = bytes.get(1) == Some(&0);
        let (each, len) = (if wide { 2 } else { 1 }, s.chars().count());
        let ends = |n: usize| {
            let mut b = [1; 2];
            on(va + (n * each) as u64, &mut b[..each]) == each && b[..each] == [0, 0][..each]
        };
        let shown: String = s.chars().take(60).map(|c| if c.is_control() { ' ' } else { c }).collect();
        let dots = if more || shown.len() < s.len() { "…" } else { "" };
        let ty = if wide { "WCHAR" } else { "char" };
        Some(Hint { text: format!("\"{shown}{dots}\""), ty: format!("{ty}[{}]", len + ends(len) as usize), then: None, name: String::new(), kind: names::Kind::Text })
    }

    fn readings(&mut self, va: u64, bytes: &[u8], ptr: u8) -> Readings {
        let v = wide(bytes);
        let n = bytes.len().min(4);
        let cut = 64 - 8 * n.max(1) as u32;
        let first = v << cut;
        let float = (bytes.len() >= 4).then(|| f32::from_bits(v as u32));
        let double = (bytes.len() >= 8).then(|| f64::from_bits(v));
        let (text, letters) = self.text(va, bytes).map(|h| (h.text, h.ty)).unzip();
        Readings {
            int: ((first as i64) >> cut).to_string(),
            uint: (first >> cut).to_string(),
            float: float.map(|f| spelled(f.into(), f.to_string())),
            double: double.map(|f| spelled(f, f.to_string())),
            text,
            letters: letters.unwrap_or_default(),
            pointer: (bytes.len() >= ptr as usize).then(|| wide(&bytes[..ptr as usize])).and_then(|v| self.pointer(v, ptr)).map(|h| h.text),
        }
    }
}

fn wide(bytes: &[u8]) -> u64 {
    bytes.iter().take(8).enumerate().fold(0, |v, (i, b)| v | (*b as u64) << (8 * i))
}

fn numbers(bytes: &[u8]) -> Option<Hint> {
    let hint = |(text, ty): (String, &str)| Some(Hint { text, ty: ty.into(), then: None, name: String::new(), kind: names::Kind::Number });
    let two = |text, ty, then| hint((text, ty)).map(|h| Hint { then: Some(then), ..h });
    let v = wide(bytes);
    match *bytes {
        [a] => hint((format!("int {a}"), "uint8_t")),
        [a, b] => hint((format!("int {}", i16::from_le_bytes([a, b])), "int16_t")),
        [a, b, c, d] => number([a, b, c, d]).and_then(hint),
        [a, b, c, d, e, f, g, h] => {
            // Two numbers side by side are far more common than one of eight bytes that looks like that.
            let (low, high) = ([a, b, c, d], [e, f, g, h]);
            match (number(low), number(high)) {
                _ if (-0xFFFF..0).contains(&(v as i64)) => hint((format!("int {}", v as i64), "int64_t")),
                (None, _) if plausible(f64::from_bits(v)) => hint((format!("double {}", f64::from_bits(v)), "double")),
                (Some(l), Some(r)) => two(format!("{}, {}", l.0, r.0), l.1, r.1),
                (Some(l), None) => hint((if high == [0; 4] { l.0 } else { format!("{}, …", l.0) }, l.1)),
                (None, Some(r)) if low == [0; 4] => two(format!("int 0, {}", r.0), "int", r.1),
                _ => None,
            }
        }
        _ => None,
    }
}

// ---------------------------------------------------------- the place

/// What is known of the place itself.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Facts {
    /// By its table of functions.
    pub class: Option<String>,
    pub block: Option<heap::Block>,
    /// In words, such as "in game.exe .data".
    pub place: String,
}

/// The moment that the classes show.
fn present(app: &App) -> Option<Moment> {
    if let Some(m) = app.debug.told.moment.as_ref().filter(|m| m.when != When::Now) {
        return Some(m.clone());
    }
    let (view, memory) = app.debug.view().zip(app.debug.memory())?;
    Some(Moment::now(view, memory))
}

/// The same with the memory there is by now. While a program runs it has got more than at its last stop, but
/// only that tells what it is used for. For a job, since Windows is asked about every region.
fn grown(m: Moment) -> Moment {
    let Some(map) = (m.when == When::Now && !m.view.stopped()).then(|| m.memory.map()).flatten() else { return m };
    let kind = |r: &Region| names::region_at(&m.view, r.range.start).map_or(r.kind, |r| r.kind);
    let view = View { regions: map.into_iter().map(|r| Region { kind: kind(&r), ..r }).collect(), ..(*m.view).clone() };
    Moment { view: view.into(), ..m }
}

/// The block of the heap at an address, by its own headers or else by a logged call that returned it.
fn block(m: &Moment, va: u64, logged: Option<(u64, u64)>) -> Option<Block> {
    match heap::inside(m, va) {
        None | Some(Block::Unknown) if let Some((start, size)) = logged => Some(Block::In { start, size, free: false }),
        b => b,
    }
}

/// Find out what is at an address of the program, or of the file. Nobody is woken when it is done, so who
/// waits for it has to look.
pub fn facts(app: &App, va: u64) -> Option<Job<Facts>> {
    let d = subject(app).and_then(|id| app.docs.iter().find(|d| d.id == id))?;
    let image = d.image.clone();
    let m = d.live.as_ref().and_then(|_| present(app));
    let logged = app.debug.look().journal.block(va);
    let snap = d.buffer.snapshot();
    let ptr = image.as_ref().map_or(8, |i| i.arch.ptr_size());
    Some(Job::spawn(|| {}, move |_| {
        if let Some(m) = m.map(grown) {
            let block = block(&m, va, logged);
            return Facts { class: shape_ui::class(&m, image.as_deref(), va), block, place: place(&m, va, block) };
        }
        let table = image.as_ref().and_then(|i| Some(snap.slice(i.va_to_offset(va)?..i.va_to_offset(va)? + ptr as u64))).filter(|b| b.len() == ptr);
        let class = table.and_then(|b| image.as_ref()?.name_at(wide(&b)).and_then(shape_ui::table_of).map(str::to_string));
        let place = image.as_ref().and_then(|i| i.section_of(va)).filter(|s| !s.name.is_empty()).map_or(String::new(), |s| format!("in {}", s.name));
        Facts { class, block: None, place }
    }))
}

fn place(m: &Moment, va: u64, block: Option<Block>) -> String {
    match block {
        Some(Block::In { free: true, .. }) => return "This block is free".into(),
        Some(Block::In { start, size, .. }) if start == va => return format!("in use, heap block of 0x{size:X}"),
        Some(Block::In { start, size, .. }) if va > start => return format!("in use, +{:X} in a heap block of 0x{size:X}", va - start),
        Some(Block::In { .. }) => return "between two heap blocks".into(),
        Some(Block::Unknown) => return "in a heap".into(),
        None => {}
    }
    if let Some(of) = m.view.module_at(va) {
        return format!("in {} {}", of.name, section(m, of.base, va).unwrap_or_default()).trim_end().to_string();
    }
    match m.region_at(va).map(|r| r.kind) {
        Some(RegionKind::Stack) => "on the stack",
        Some(RegionKind::Heap) => "in a heap",
        Some(RegionKind::Mapped) => "in a mapped file",
        Some(_) => "in memory of its own",
        None => "There is no memory here",
    }
    .into()
}

/// The section of a module, from its own headers in memory.
fn section(m: &Moment, base: u64, va: u64) -> Option<String> {
    let mut b = [0; 0x1000];
    let n = m.memory.read(base, &mut b);
    let b = &b[..n];
    let word = |at: usize| Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?));
    let pe = word(0x3C)? as usize;
    if !b.starts_with(b"MZ") || word(pe)? != 0x4550 {
        return None;
    }
    let (count, optional) = (word(pe + 4)? >> 16, word(pe + 20)? as u16);
    let rva = va - base;
    let found = (0..count.min(96) as usize).map(|i| pe + 24 + optional as usize + i * 40).find(|at| {
        let (size, start, raw) = (word(at + 8), word(at + 12), word(at + 16));
        start.is_some_and(|s| rva.checked_sub(s as u64).is_some_and(|d| d < size.max(raw).unwrap_or(0) as u64))
    })?;
    let name = b.get(found..found + 8)?;
    let name = String::from_utf8_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(8)]).into_owned();
    (!name.is_empty() && !name.contains(char::is_control)).then_some(name)
}

// ---------------------------------------------------------- fields

/// The fields of a class from how the code uses an object of it, and from what is in the one at `at`, an
/// address of the program or the file. Without a class it is about an object that nobody has named.
pub fn work_out(app: &App, class: &str, at: u64) -> Result<Job<Vec<New>>, String> {
    let work = worked(app, class, Some(at))?;
    Ok(Job::spawn(|| {}, move |_| work().0))
}

/// The same, still to be done. It comes with the size of what it was done for.
fn worked(app: &App, class: &str, at: Option<u64>) -> Result<impl FnOnce() -> (Vec<New>, u32) + Send + 'static + use<>, String> {
    let gone = || "The file was closed".to_string();
    let id = subject(app).ok_or_else(gone)?;
    let d = app.docs.iter().find(|d| d.id == id).ok_or_else(gone)?;
    let (know, look) = (d.know.clone(), app.debug.look());
    let types = &know.types;
    let ptr = types.ptr();
    // How large something is that nobody has named, only its block of the heap can tell.
    let known = if class.is_empty() {
        at.ok_or("It has no address now")?;
        None
    } else {
        let source = home(app, id).and_then(|h| app.project_at(&h).map(|p| p.source.clone())).ok_or_else(gone)?;
        let c = Yours::read(&source, &amend::others(types), ptr).class(class).map_err(|e| e.to_string())?;
        if let Some(why) = c.locked {
            return Err(why.into());
        }
        let loose: Vec<_> = c.pieces.iter().filter(|p| matches!(p.what, What::Unknown | What::Gap)).map(|p| p.offset..p.offset + p.size).collect();
        if loose.is_empty() || c.union {
            return Err(format!("Nothing in {class} is unknown"));
        }
        Some((loose, c.size))
    };
    // What was seen of a file is told of where the program had it.
    let there = at.map(|at| at.wrapping_add(look.on(d).slide));
    let draft = shape_ui::draft(d, &look, class, there, known.as_ref().map_or(LARGE, |k| k.1));
    let logged = there.and_then(|at| look.journal.block(at));
    // A program has its own memory, and a file its bytes.
    let m = d.live.as_ref().and_then(|_| present(app));
    let (snap, image, layout, class) = (d.buffer.snapshot(), d.image.clone(), d.live.as_ref().map(|l| l.layout.clone()), class.to_string());
    let work = move || {
        let types = &know.types;
        let m = m.map(grown);
        let (loose, size) = known.unwrap_or_else(|| {
            let left = match m.as_ref().zip(at).and_then(|(m, at)| Some((block(m, at, logged)?, at))) {
                Some((Block::In { start, size, .. }, at)) if (start..start + size).contains(&at) => u32::try_from(start + size - at).ok(),
                _ => None,
            };
            let size = left.unwrap_or(RAW).min(LARGE);
            (vec![0..size], size)
        });
        let view = m.as_ref().map_or_else(Default::default, |m| m.view.clone());
        let bytes = (m.is_none()).then_some(&snap);
        let eyes = names::Eyes { view: &view, image: image.as_deref(), doc: None, moment: None, ev: None, memory: m.as_ref().map(|m| m as &dyn Memory), bytes, session: None, locked: "", missing: "" };
        let mut b = vec![0; at.map_or(0, |_| size.min(LARGE)) as usize];
        // The last page may not be there, and what is before it still counts.
        let n = at.map_or(0, |at| eyes.read(at, &mut b));
        b.truncate(n);
        let mut tables = HashMap::new();
        let mut guess = Guess { eyes: &eyes, said: Some(Said { know: &know, layout: layout.as_deref(), own: at.filter(|_| !class.is_empty()).map(|at| (at, &*class)) }), tables: &mut tables };
        let hint = |offset: u32, len: u32| {
            let own = b.get(offset as usize..(offset + len) as usize).filter(|b| b.iter().any(|b| *b != 0))?;
            guess.hint(at? + offset as u64, own, ptr)
        };
        let drawn = draft.map(|d| d(size).source).unwrap_or_default();
        (fill(&drawn, types, &loose, hint), size)
    };
    Ok(work)
}

/// How much a type tells that was found for some bytes.
fn telling(ty: &str) -> u8 {
    match ty {
        "int" | "int32_t" | "QWORD" | "int64_t" | "uint64_t" => 0,
        "void *" => 1,
        _ => 2,
    }
}

/// Fields for the places in `loose`, from a type that was made of how an object is used and from hints for
/// its bytes. What the code says counts, but it often says only how large something is.
fn fill(draft: &str, types: &Types, loose: &[Range<u32>], mut hint: impl FnMut(u32, u32) -> Option<Hint>) -> Vec<New> {
    fn flat(pieces: &[amend::Piece], start: u32, out: &mut Vec<(u32, u32, Type, String)>) {
        for p in pieces.iter().filter(|p| !matches!(p.what, What::Unknown | What::Gap)) {
            // Of a structure in it only the first one can be told, as it has no name.
            if p.inner.is_empty() {
                // One by its offset is given again, and may be another one there.
                let name = if amend::automatic(&p.name, p.offset - start) { "" } else { &p.name };
                out.push((p.offset, p.size, p.ty.clone(), name.to_string()));
            } else {
                flat(&p.inner, p.offset, out);
            }
        }
    }
    let ptr = types.ptr() as u32;
    let size = |ty: &str| parse::expr(ty, types).ok().map(|t| types.size_of(&t) as u32).filter(|n| *n > 0);
    let mut used = vec![];
    if !draft.is_empty() {
        let y = Yours::read(draft, &amend::others(types), types.ptr());
        let name = y.names().next().map(str::to_string);
        if let Some(c) = name.and_then(|n| y.class(&n).ok()) {
            flat(&c.pieces, 0, &mut used);
        }
    }
    used.retain(|(at, n, ..)| *n > 0 && loose.iter().any(|r| r.start <= *at && at + n <= r.end));
    used.sort_by_key(|u| u.0);
    let mut out: Vec<New> = vec![];
    let new = |offset, ty: String, name: String| New { offset, ty, name, comment: String::new() };
    for r in loose {
        let mut at = r.start;
        while at < r.end {
            if let Some((_, n, ty, name)) = used.iter().find(|u| u.0 == at) {
                let ty = read::name(ty);
                let better = hint(at, *n).filter(|h| telling(&h.ty) > telling(&ty) && size(&h.ty) == Some(*n));
                out.push(better.map_or_else(|| new(at, ty, name.clone()), |h| new(at, h.ty.clone(), h.name.clone())));
                at += n;
                continue;
            }
            // Up to where the next pointer would be, the next use, or what is known.
            let next = used.iter().map(|u| u.0).find(|o| *o > at).unwrap_or(r.end).min(r.end);
            let len = (ptr - at % ptr).min(next - at);
            // Only what can begin here. Three bytes in a row are what is left between two fields.
            let found = hint(at, len).and_then(|h| Some((size(&h.ty).filter(|n| at + n <= next)?, h)));
            at += match found {
                Some((n, h)) => {
                    out.push(new(at, h.ty, h.name));
                    n
                }
                None if len == 8 => 4,
                None => len,
            };
        }
    }
    out
}

/// Fields that were found, for the user to choose from.
struct Work {
    doc: u64,
    class: String,
    /// What becomes one of a new class, if these bytes have none.
    to: For,
    size: u32,
    job: Option<Job<(Vec<New>, u32)>>,
    found: Vec<(New, bool)>,
}

/// Work out the fields of the class that is shown, and show what would be taken.
pub(super) fn ask(app: &mut App, ctx: &Context) {
    let made = who::focused(app).and_then(|(doc, f): (u64, Focus)| {
        // Something like `int[4]` needs no class.
        let to = if f.class.is_empty() { f.made.ok_or("This belongs to no class")? } else { For::Nobody };
        let work = worked(app, &f.class, f.base)?;
        Ok(Work { doc, class: f.class, to, size: 0, job: Some(Job::spawn(Doc::wake(ctx), move |_| work())), found: vec![] })
    });
    match made {
        Ok(w) => app.classes.pane.hints.work = Some(w),
        Err(why) => app.say(ctx, why, true),
    }
}

/// Once a frame. What was found is shown by `preview`.
pub(super) fn tend(app: &mut App, ctx: &Context) {
    let here = subject(app);
    let slot = &mut app.classes.pane.hints.work;
    let Some(w) = slot else { return };
    if here != Some(w.doc) {
        *slot = None;
        return;
    }
    let waited = w.job.is_some();
    if let Some((found, size)) = jobs::take(&mut w.job) {
        w.size = size;
        w.found = found.into_iter().map(|n| (n, true)).collect();
    }
    if waited && w.job.is_none() && w.found.is_empty() {
        *slot = None;
        app.say(ctx, "Nothing was found. Let the program use an object of it while who uses it is counted", false);
    }
}

/// As in the other lists about the program.
pub(super) const PAD: f32 = 10.0;
const ROW: f32 = 22.0;
const HEAD: f32 = 34.0;

/// What was found, each with a box to leave it out, at the bottom of `rect`. Returns its height, 0 if
/// nothing was asked for.
pub(super) fn preview(ui: &mut Ui, rect: Rect, cache: &mut Cache, actions: &mut Vec<Action>) -> f32 {
    let Some(w) = &mut cache.work else { return 0.0 };
    let whole = HEAD + w.found.len().min(10) as f32 * ROW + if w.found.is_empty() { 0.0 } else { 8.0 };
    let rect = rect.with_min_y((rect.bottom() - whole).max(rect.top()));
    ui.painter().hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, LINE()));
    let mut done = false;
    let mut u = child(ui, rect.with_max_y(rect.top() + HEAD).shrink2(vec2(PAD, 0.0)), rect, "class-found");
    u.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        done = icon_button(ui, ph::X, "Take none of them", 22.0).clicked();
        let chosen = w.found.iter().filter(|f| f.1).count();
        if chosen > 0 && button(ui, &format!("Take {}", plural(chosen as u64, "field", "fields")), Tone::Primary).clicked() {
            let fields: Vec<New> = w.found.iter().filter(|f| f.1).map(|f| f.0.clone()).collect();
            let act = match w.class.is_empty() {
                true => Act::Create { name: String::new(), size: w.size, to: w.to.clone(), then: vec![Op::Fields(fields)] },
                // Every place has to be unknown still, which the operation makes sure of by itself.
                false => Act::Change { class: w.class.clone(), ops: vec![Op::Fields(fields)], expect: Expect::default(), say: "" },
            };
            actions.push(Action::Class(act));
            done = true;
        }
        let r = ui.available_rect_before_wrap();
        let of = if w.class.is_empty() { "this object" } else { &w.class };
        let title = if w.job.is_some() { format!("Looking for the fields of {of}") } else { format!("{} found in {of}", plural(w.found.len() as u64, "field", "fields")) };
        text_at(ui, pos2(rect.left() + PAD, r.center().y), &title, medium(12.5), TEXT(), r.right() - rect.left() - PAD - 8.0);
    });
    if !w.found.is_empty() {
        let inner = rect.with_min_y(rect.top() + HEAD);
        let mut u = child(ui, inner, inner.intersect(ui.clip_rect()), "class-found-rows");
        ScrollArea::vertical().auto_shrink(false).show_rows(&mut u, ROW, w.found.len(), |ui, rows| {
            for i in rows {
                let (new, on) = &mut w.found[i];
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), egui::Sense::hover());
                let id = ui.scope_id().with(("found", i));
                let name = if new.name.is_empty() { "" } else { &new.name };
                let resp = cell(ui, r, id, false, format!("{:X} {} {name}", new.offset, new.ty));
                resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, format!("{:X} {} {name}", new.offset, new.ty)));
                if resp.clicked() || takes(ui, id, Key::Space) || takes(ui, id, Key::Enter) {
                    *on = !*on;
                }
                let y = r.center().y;
                let (box_, faint) = if *on { (ph::CHECK_SQUARE, TEXT()) } else { (ph::SQUARE, FAINT()) };
                text_at(ui, pos2(r.left() + PAD, y), box_, icon(14.0), if *on { LINK() } else { FAINT() }, 20.0);
                text_at(ui, pos2(r.left() + PAD + 26.0, y), &format!("{:X}", new.offset), mono(11.5), FAINT(), 44.0);
                let x = text_at(ui, pos2(r.left() + PAD + 74.0, y), &new.ty, mono(11.5), faint, r.width() * 0.5);
                text_at(ui, pos2(x.max(r.left() + PAD + 190.0) + 12.0, y), name, mono(11.5), if *on { NAME() } else { FAINT() }, r.width() * 0.3);
            }
        });
    }
    if done {
        cache.work = None;
    }
    rect.height()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dbg::{Module, Reason, Status},
        re::{
            image::{Arch, Symbol},
            types::win32,
        },
    };
    use std::sync::{Arc, Mutex};

    /// Memory whose pages come and go.
    struct Fake(Mutex<Vec<(u64, Vec<u8>)>>, Mutex<usize>);
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            *self.1.lock().unwrap() += 1;
            let all = self.0.lock().unwrap();
            let Some((at, data)) = all.iter().find(|(at, d)| (*at..at + d.len() as u64).contains(&va)) else { return 0 };
            let d = &data[(va - at) as usize..];
            let n = d.len().min(out.len());
            out[..n].copy_from_slice(&d[..n]);
            n
        }
    }

    const HEAP: u64 = 0x2_0000;
    const CODE: u64 = 0x40_1000;
    const DATA: u64 = 0x40_2000;

    fn view(running: bool) -> View {
        let region = |s: u64, e: u64, kind, exec: bool| Region { range: s..e, kind, read: true, write: !exec, exec, guard: false };
        View {
            status: if running { Status::Running } else { Status::Stopped(Reason::Step) },
            regions: vec![region(HEAP, HEAP + 0x1000, RegionKind::Heap, false), region(CODE, DATA, RegionKind::Image, true), region(DATA, DATA + 0x1000, RegionKind::Image, false)].into(),
            modules: vec![Module { name: "demo.exe".into(), path: "".into(), base: 0x40_0000, size: 0x3000, build: None }].into(),
            ..Default::default()
        }
    }

    /// A boss at +100, two texts at the start, and pointers to them at +40.
    fn heap() -> Vec<u8> {
        let mut b = b"Hello, world\0\0\0\0H\0i\0 \0a\0l\0l\0\0\0".to_vec();
        b.resize(0x40, 0);
        b.extend(HEAP.to_le_bytes());
        b.resize(0x100, 0);
        b.extend((DATA + 0x10).to_le_bytes());
        b.resize(0x1000, 0xCC);
        b
    }

    fn eyes<'a>(view: &'a View, image: Option<&'a Image>, memory: &'a dyn Memory) -> names::Eyes<'a> {
        names::Eyes { view, image, doc: None, moment: None, ev: None, memory: Some(memory), bytes: None, session: None, locked: "", missing: "" }
    }

    fn said(h: Option<Hint>) -> (String, String) {
        h.map_or_else(Default::default, |h| (h.text, h.ty))
    }

    #[test]
    fn bytes_say_what_they_may_be() {
        let v = view(false);
        let symbol = |name: &str, va| Symbol { name: name.into(), va, ..Default::default() };
        let image = Image::live(Arch::X64, 0, None, vec![], vec![]).with_symbols(vec![symbol("game::Boss::vftable", DATA + 0x10), symbol("hurt", CODE + 0x20)]);
        let m = Fake(Mutex::new(vec![(HEAP, heap())]), Mutex::new(0));
        let e = eyes(&v, Some(&image), &m);
        let mut c = Cache::default();
        let mut of = |b: &[u8]| said(hint(&mut c, &e, 0x9000, b, 8));
        let two = |a: &str, b: &str| (a.to_string(), b.to_string());
        let ptr = |v: u64| v.to_le_bytes();
        assert_eq!(of(&ptr(HEAP + 0x100)), two("→ game::Boss", "game_Boss *"));
        assert_eq!(of(&ptr(DATA + 0x10)), two("game::Boss::vftable", "void **"));
        assert_eq!(of(&ptr(CODE + 0x20)), two("hurt", "void (*)()"));
        assert_eq!(of(&ptr(HEAP)), two("\"Hello, world\"", "char *"));
        assert_eq!(of(&ptr(HEAP + 0x10)), two("\"Hi all\"", "WCHAR *"));
        assert_eq!(of(&ptr(HEAP + 0x40)), two("→ \"Hello, world\"", "void *"));
        assert_eq!(of(&ptr(HEAP + 0x200)), two("→ 20200", "void *"));
        assert_eq!(of(&ptr(HEAP + 0x201)), two("", ""), "hardly by intention");
        assert_eq!(of(b"Sword\0\0\0"), two("\"Sword\"", "char[6]"));
        assert_eq!(of(b"A\0x\0e\0s\0"), two("\"Axes…\"", "WCHAR[4]"), "nobody knows how it goes on");
        assert_eq!(of(b"abc\0"), two("", ""), "too short for a text");
        assert_eq!(of(&1.5f32.to_le_bytes()), two("float 1.5", "float"));
        assert_eq!(of(&(-0.1f64).to_le_bytes()), two("double -0.1", "double"));
        assert_eq!(of(&7i32.to_le_bytes()), two("int 7", "int"));
        assert_eq!(of(&(-7i32).to_le_bytes()), two("int -7", "int"));
        assert_eq!(of(&7u64.to_le_bytes()), two("int 7", "int"));
        assert_eq!(of(&(-7i64).to_le_bytes()), two("int -7", "int64_t"));
        let pair = [7i32.to_le_bytes(), 1.5f32.to_le_bytes()].concat();
        assert_eq!(of(&pair), two("int 7, float 1.5", "int"));
        assert_eq!(of(&[0u8, 0, 0, 0, 0, 0, 0xC8, 0x42]), two("int 0, float 100", "int"));
        assert_eq!([&[0u8; 8][..], &[0; 4], &[0xEF, 0xBE, 0xAD, 0xDE], &[1, 2, 3]].map(&mut of), [const { (String::new(), String::new()) }; 4]);
        assert_eq!((of(&[9]), of(&[0xFF, 0xFF])), (two("int 9", "uint8_t"), two("int -1", "int16_t")));
        // The name goes with a class, as the offset says enough of the rest.
        let named = |c: &mut Cache, v: u64| hint(c, &e, 0x9000, &ptr(v), 8).unwrap().name;
        assert_eq!([HEAP + 0x100, DATA + 0x10, HEAP].map(|v| named(&mut c, v)), ["boss", "vtable", ""]);
        // Every type that is suggested can be read.
        let types = Types { libs: vec![win32::lib(8)], ..Default::default() };
        for ty in ["void **", "void (*)()", "char *", "WCHAR *", "char[6]", "WCHAR[4]", "float", "double", "int", "int64_t", "uint8_t", "int16_t", "void *"] {
            assert!(parse::expr(ty, &types).is_ok(), "{ty}: {:?}", parse::expr(ty, &types));
        }
    }

    /// A type that nobody has declared would be refused.
    #[test]
    fn a_class_is_suggested_once_there_is_one() {
        let v = view(false);
        let image = Image::live(Arch::X64, 0, None, vec![], vec![]).with_symbols(vec![Symbol { name: "game::Boss::vftable".into(), va: DATA + 0x10, ..Default::default() }]);
        let m = Fake(Mutex::new(vec![(HEAP, heap())]), Mutex::new(0));
        let mut c = Cache::default();
        let mut of = |source: &str| {
            let mut d = Doc::new(1, crate::core::buffer::Buffer::from_vec(vec![0; 16]), 0.0);
            let mut types = Types { libs: vec![win32::lib(8)], ..Default::default() };
            types.libs.insert(0, Arc::new(parse::c("Yours", source, 8, &types).unwrap()));
            (d.know, d.revision) = (Arc::new(Knowledge { types, ..Default::default() }), source.len() as u64);
            let e = names::Eyes { doc: Some(&d), ..eyes(&v, Some(&image), &m) };
            hint(&mut c, &e, 0x9000, &(HEAP + 0x100).to_le_bytes(), 8).map(|h| (h.text, h.ty, h.name)).unwrap()
        };
        let three = |ty: &str| ("→ game::Boss".to_string(), ty.to_string(), "boss".to_string());
        assert_eq!(of("struct Player { int id; };"), three("void *"));
        assert_eq!(of("struct game_Boss { int64_t table; };"), three("game_Boss *"));
    }

    #[test]
    fn every_way_to_read_it() {
        let v = view(false);
        let m = Fake(Mutex::new(vec![(HEAP, heap())]), Mutex::new(0));
        let e = eyes(&v, None, &m);
        let mut c = Cache::default();
        let mut of = |b: &[u8], ptr| readings(&mut c, &e, HEAP, b, ptr);
        let r = of(&[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0xF8, 0x3F], 8);
        assert_eq!((&*r.int, &*r.uint, r.float.as_deref(), r.double.as_deref(), r.text, r.pointer), ("-1", "4294967295", Some("NaN"), Some("1.5000009536743162"), None, None));
        let r = of(&1.5f32.to_le_bytes(), 4);
        assert_eq!((&*r.int, r.float.as_deref(), r.double, r.pointer), ("1069547520", Some("1.5"), None, None));
        let r = of(&(HEAP as u32).to_le_bytes(), 4);
        assert_eq!((r.pointer.as_deref(), r.float.as_deref()), (Some("\"Hello, world\""), Some("1.837e-40")), "a pointer has 4 bytes here");
        let r = of(&[0xFE, 0xFF], 8);
        assert_eq!((&*r.int, &*r.uint, r.float), ("-2", "65534", None));
        let r = of(b"Hello, w", 8);
        assert_eq!((r.text.as_deref(), &*r.letters), (Some("\"Hello, world\""), "char[13]"), "as far as it goes");
        assert_eq!(of(&[], 8).int, "0");
    }

    /// What a pointer leads to changes while the program runs, and its page may come later.
    #[test]
    fn answers_are_kept_while_they_are_good() {
        let m = Fake(Mutex::new(vec![]), Mutex::new(0));
        let (running, stopped) = (view(true), view(false));
        let mut c = Cache::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let b = HEAP.to_le_bytes();
        let mut ask = |v: &View, ms| said(c.hint_at(&eyes(v, None, &m), 0x9000, &b, 8, at(ms))).0;
        let reads = || std::mem::take(&mut *m.1.lock().unwrap());
        let write = |text: Option<&[u8]>| *m.0.lock().unwrap() = text.map(|t| [t, &[0; 0x100]].concat()).map(|t| (HEAP, t)).into_iter().collect();
        assert_eq!(ask(&running, 0), "", "nobody knows before the page is there");
        assert!(reads() > 0);
        write(Some(b"first"));
        assert_eq!(ask(&running, 16), "\"first\"", "asked again at once");
        reads();
        write(Some(b"second"));
        assert_eq!((ask(&running, 1500), reads()), ("\"first\"".into(), 0), "still good");
        // An old answer is shown until there is a new one that is complete.
        write(None);
        assert_eq!(ask(&running, 2100), "\"first\"");
        write(Some(b"second"));
        assert_eq!(ask(&running, 2116), "\"second\"");
        write(Some(b"third"));
        assert_eq!(ask(&running, 2200), "\"second\"");
        // Another stop, and all is forgotten. While it stands nothing changes.
        let later = View { stop: 1, ..stopped.clone() };
        assert_eq!(ask(&later, 2300), "\"third\"");
        reads();
        assert_eq!((ask(&later, 60_000), reads()), ("\"third\"".into(), 0));
        // What never comes is given up.
        write(None);
        let next = View { stop: 2, ..stopped.clone() };
        assert_eq!((ask(&next, 60_000), ask(&next, 60_500)), (String::new(), String::new()));
        assert_eq!(ask(&next, 61_100), "→ 20000");
        reads();
        assert_eq!((ask(&next, 61_200), reads()), ("→ 20000".into(), 0));
        // Somebody who comes back to it later gets another look, and sees no less meanwhile.
        assert_eq!(ask(&next, 90_000), "→ 20000");
        assert!(reads() > 0);
        write(Some(b"late"));
        assert_eq!(ask(&next, 90_016), "\"late\"");
        reads();
        assert_eq!((ask(&next, 150_000), reads()), ("\"late\"".into(), 0));
        // It was asked for once, and nobody waited for the answer. Half of it is never the last word.
        write(None);
        let more = View { stop: 3, ..stopped.clone() };
        assert_eq!(ask(&more, 200_000), "");
        assert_eq!(ask(&more, 201_500), "", "the page is asked for again, and may be there in the next frame");
        write(Some(b"come"));
        assert_eq!(ask(&more, 201_516), "\"come\"");
    }

    /// Memory that has come since the last stop is known only once Windows was asked, which is for a job.
    #[test]
    fn a_program_that_runs_has_grown() {
        struct Mapped;
        impl Memory for Mapped {
            fn read(&self, _: u64, _: &mut [u8]) -> usize {
                0
            }
            fn map(&self) -> Option<Vec<Region>> {
                let region = |range| Region { range, kind: RegionKind::Private, read: true, write: true, exec: false, guard: false };
                Some(vec![region(HEAP..HEAP + 0x1000), region(0x9_0000..0x9_1000)])
            }
        }
        let kinds = |running| [HEAP, 0x9_0000].map(|va| grown(Moment::now(Arc::new(view(running)), Arc::new(Mapped))).region_at(va).map(|r| r.kind));
        assert_eq!(kinds(true), [Some(RegionKind::Heap), Some(RegionKind::Private)], "what it is used for stays known");
        assert_eq!(kinds(false), [Some(RegionKind::Heap), None]);
    }

    /// A screen of rows that are all old is not worked out in one frame.
    #[test]
    fn old_answers_wait_for_their_turn() {
        let m = Fake(Mutex::new(vec![(HEAP, heap())]), Mutex::new(0));
        let v = view(true);
        let mut c = Cache::default();
        let start = Instant::now();
        let mut frame = |ms| (0..64u64).for_each(|i| _ = c.hint_at(&eyes(&v, None, &m), 0x9000 + i * 8, &(HEAP + 0x40).to_le_bytes(), 8, start + Duration::from_millis(ms)));
        let mut work = |ms| {
            frame(ms);
            std::mem::take(&mut *m.1.lock().unwrap())
        };
        let all = work(0);
        assert_eq!([work(10), work(1900)], [0, 0]);
        let parts = [work(2100), work(2120), work(2140), work(2160)];
        assert!(parts[..3].iter().all(|n| *n > 0 && *n * 2 < all) && parts[3] == 0, "{parts:?} of {all}");
    }

    #[test]
    fn fields_are_made_of_uses_and_of_what_is_there() {
        let types = Types { libs: vec![win32::lib(8)], ..Default::default() };
        let draft = "typedef struct Object {\n    BYTE unknown_0[0x8];\n    int field_8;\n    BYTE unknown_C[0x4];\n    QWORD field_10;\n    float field_18;\n    BYTE unknown_1C[0x4];\n    struct {\n        int field_0;\n        float field_4;\n    } field_20[4];\n    BYTE field_40;\n    BYTE unknown_41[0xF];\n} Object;\n";
        let hint = |at: u32, len: u32| {
            let h = |ty: &str, name: &str| Some(Hint { text: String::new(), ty: ty.into(), then: None, name: name.into(), kind: names::Kind::Name });
            match (at, len) {
                (0, 8) => h("void **", "vtable"),
                (8, 4) => h("int", ""),
                (0xC, 4) => h("float", ""),
                (0x10, 8) => h("char *", "title"),
                (0x18, 4) => h("int", ""),
                (0x28, 8) => h("int", ""),
                (0x48, 8) => h("char[12]", ""),
                _ => None,
            }
        };
        let list = |loose: &[Range<u32>], draft| fill(draft, &types, loose, hint).into_iter().map(|n| (n.offset, n.ty, n.name)).collect::<Vec<_>>();
        let row = |at: u32, ty: &str, name: &str| (at, ty.to_string(), name.to_string());
        assert_eq!(list(&[0..0x50], draft), [
            row(0, "void **", "vtable"),
            row(8, "int32_t", ""),
            row(0xC, "float", ""),
            row(0x10, "char *", "title"),
            row(0x18, "float", ""),
            row(0x20, "int32_t", ""),
            row(0x24, "float", ""),
            row(0x28, "int", ""),
            row(0x40, "BYTE", ""),
        ], "a text of 12 does not fit at +48");
        // Only where nobody has said anything.
        assert_eq!(list(&[4..0xC, 0x14..0x1C], draft), [row(8, "int32_t", ""), row(0x18, "float", "")]);
        assert_eq!(list(&[0..0x18], ""), [row(0, "void **", "vtable"), row(0xC, "float", ""), row(0x10, "char *", "title")]);
        assert!(list(&[], draft).is_empty());
    }

    #[test]
    fn a_place_in_words() {
        let mut head = vec![0u8; 0x400];
        let mut put = |at: usize, b: &[u8]| head[at..at + b.len()].copy_from_slice(b);
        put(0, b"MZ");
        put(0x3C, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x86, &2u16.to_le_bytes());
        put(0x94, &0xF0u16.to_le_bytes());
        for (i, (name, rva)) in [(b".text\0\0\0", 0x1000u32), (b".data\0\0\0", 0x2000)].into_iter().enumerate() {
            put(0x188 + i * 40, name);
            put(0x188 + i * 40 + 8, &0x1000u32.to_le_bytes());
            put(0x188 + i * 40 + 12, &rva.to_le_bytes());
        }
        let m = Moment::now(Arc::new(view(false)), Arc::new(Fake(Mutex::new(vec![(0x40_0000, head)]), Mutex::new(0))));
        let block = |free| Some(Block::In { start: HEAP + 0x10, size: 0x40, free });
        assert_eq!([place(&m, DATA + 8, None), place(&m, CODE, None), place(&m, 0x40_0000, None)], ["in demo.exe .data", "in demo.exe .text", "in demo.exe"]);
        assert_eq!([place(&m, HEAP + 0x10, block(false)), place(&m, HEAP + 0x18, block(false)), place(&m, HEAP + 0x10, block(true))], ["in use, heap block of 0x40", "in use, +8 in a heap block of 0x40", "This block is free"]);
        assert_eq!([place(&m, HEAP, None), place(&m, 0x99, None)], ["in a heap", "There is no memory here"]);
    }
}
