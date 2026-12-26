//! Finding a value by how it changes, and types from how memory is used. `panels/search.rs` shows
//! both; what they need to know and carry out is here.
use super::{
    app::App,
    classes::Act,
    commands::Cmd,
    doc::{Action, Doc},
    dock, live,
    look::{Look, Phase},
    panels::types,
    panes::View,
    widgets::plural,
};
use crate::{
    core::{
        buffer,
        jobs::{self, Job},
        narrow::{Left, Narrow, Seek},
        search::{MATCH_LIMIT, Match, Mode, Number, Pattern},
    },
    dbg::{Place, Reason, Region, RegionKind, Status, Then, Trigger, What, moment::{Moment, When}},
    re::{
        eval::Values,
        evidence::Evidence,
        heap::{self, Block},
        image::Image,
        seen::{Data, Kinds},
        shape::{self, Draft, Held, Touch, Way},
        source::amend::{self, Yours},
        sym::derive::live_rtti,
        types::{Mark, Origin, Type, Types, parse},
    },
};
use eframe::egui::Context;
use iced_x86::Register;
use std::{collections::HashMap, ops::Range, sync::Arc};

/// Searching waits for a pause in typing.
const PAUSE: f64 = 0.14;
/// Instructions that were seen at an object and from which it is followed further.
const SEEDS: usize = 24;
/// Objects of the same size that are listed.
const ALIKE: usize = 100_000;
/// Rows whose place is remembered.
const KNOWN: usize = 10_000;

/// Kept with the document, as `Doc::narrow`.
#[derive(Default)]
pub struct State {
    /// Shown until those of `job` are there.
    pub left: Option<Arc<Narrow>>,
    pub job: Option<Job<Narrow>>,
    /// When the query last changed.
    dirty_at: Option<f64>,
    /// What the results are, when they come from no query, and what those of `job` will be.
    pub title: String,
    next: String,
    /// The layout of the document that `SearchState::matches` were placed for.
    placed: usize,
    /// What a place is part of, and the stop that was found out at.
    about: HashMap<u64, (u64, String)>,
    asking: Option<Job<Vec<(u64, (u64, String))>>>,
    pub learning: Option<Job<Option<Object>>>,
    pub object: Option<Object>,
    /// The type being made is shown in place of the user's own ones.
    pub page: bool,
    /// The type was kept. Once it is known, the object at this address becomes one.
    kept: Option<(String, Option<u64>)>,
    /// The stop that `met` was asked about.
    met: u64,
}

impl State {
    /// Whether results were left out because of what they did.
    pub fn narrowed(&self) -> bool {
        self.left.as_ref().is_some_and(|n| n.narrowed())
    }
    /// Whether a type is being made that is neither kept nor dropped.
    pub fn pending(&self) -> bool {
        self.object.is_some() || self.learning.is_some()
    }
    pub fn drop_object(&mut self) {
        (self.object, self.learning, self.kept, self.page) = (None, None, None, false);
    }
    /// Whether the results are still those of an earlier question.
    pub fn stale(&self) -> bool {
        self.job.is_some() || self.dirty_at.is_some()
    }
}

// ------------------------------------------------------------ narrowing

/// The program whose memory this is, if values can be followed in it now.
pub fn followed<'a>(doc: &Doc, look: &Look<'a>) -> Option<&'a Moment> {
    look.moment.filter(|m| doc.live.is_some() && m.when == When::Now && matches!(look.phase, Phase::Running | Phase::Stopped))
}

/// Called while Types is shown: take the type that was made, and once it is kept say what the object is.
pub fn made(ctx: &Context, doc: &mut Doc, actions: &mut Vec<Action>) {
    if let Some(o) = jobs::take(&mut doc.narrow.learning) {
        doc.narrow.object = o;
    }
    if let Some((name, at)) = doc.narrow.kept.take_if(|k| doc.know.types.get(&k.0).is_some()) {
        doc.narrow.drop_object();
        let at = at.and_then(|va| doc.live.as_ref()?.layout.offset(va));
        if let Some(at) = at {
            actions.push(Action::SetType(at, name.clone(), String::new()));
            actions.push(Action::Goto(at));
        }
        types::open(ctx, if at.is_some() { types::View::Cursor } else { types::View::Yours });
        actions.push(Action::Toast(format!("{name} is among your types")));
        actions.push(Action::Reveal(View::Types));
    }
}

/// Called while the search is shown. In memory every place that fits is kept with its value, so that it
/// can be compared later. A regular expression has none and is searched for as in a file.
pub fn advance(ctx: &Context, doc: &mut Doc, look: &Look, actions: &mut Vec<Action>) {
    let now = ctx.input(|i| i.time);
    if let Some(m) = followed(doc, look).filter(|_| doc.search.mode != Mode::Regex) {
        if let Some(t) = doc.search.dirty_at.take() {
            doc.narrow.dirty_at = Some(t);
        }
        if let Some(t) = doc.narrow.dirty_at {
            if now - t < PAUSE {
                ctx.request_repaint_after_secs((PAUSE - (now - t)) as f32 + 0.005);
            } else {
                begin(ctx, doc, m);
            }
        }
    } else if let Some(t) = doc.search.dirty_at.or(doc.narrow.dirty_at) {
        doc.search.dirty_at = Some(t);
        // These results would hide the ones of another kind of search.
        forget(doc);
    }
    if arrived(doc) && let Some(n) = doc.narrow.left.clone() {
        if let Some(v) = look.now
            && n.get(0..n.len().min(MATCH_LIMIT)).iter().any(|l| place(doc, l, 1).is_none())
        {
            live::grow(doc, v);
        }
        if n.narrowed()
            && n.len() == 1
            && let Some(r) = n.get(0..1).first().and_then(|l| place(doc, l, n.size(l)))
        {
            actions.push(Action::Select(r));
        }
    }
    let layout = doc.live.as_ref().map_or(0, |l| Arc::as_ptr(&l.layout) as usize);
    if doc.narrow.left.is_some() && doc.narrow.placed != layout {
        doc.narrow.placed = layout;
        doc.search.matches = Arc::new(matches(doc));
    }
}

/// Take in the results of the job, if it is done.
fn arrived(doc: &mut Doc) -> bool {
    let n = &mut doc.narrow;
    let Some(new) = jobs::take(&mut n.job) else { return false };
    (n.left, n.title, n.placed) = (Some(new.into()), std::mem::take(&mut n.next), 0);
    doc.search.ran = true;
    true
}

/// Forget the results of a search by value.
fn forget(doc: &mut Doc) {
    let n = &mut doc.narrow;
    (n.left, n.job, n.dirty_at) = (None, None, None);
    n.title.clear();
    n.about.clear();
}

/// Look for something else. What is on screen stays until then.
fn find(ctx: &Context, doc: &mut Doc, title: String, work: impl FnOnce(&jobs::Token) -> Narrow + Send + 'static) {
    doc.narrow.dirty_at = None;
    doc.search.job = None;
    doc.narrow.next = title;
    doc.narrow.job = Some(Job::spawn(Doc::wake(ctx), work));
}

fn begin(ctx: &Context, doc: &mut Doc, m: &Moment) {
    let s = &mut doc.search;
    match Pattern::parse(s.mode, &s.query, s.ignore_case) {
        Err(e) => {
            (s.error, s.matches, s.job, s.ran) = (e, Arc::default(), None, false);
            forget(doc);
        }
        Ok(p) => {
            s.error.clear();
            let p = integer(doc).map_or(p, Pattern::Number);
            let m = m.clone();
            find(ctx, doc, String::new(), move |t| Narrow::start(&Seek::Bytes(p), &regions(&m), m.memory.clone(), t));
        }
    }
}

/// The number that is searched for as an integer of any size. A file has bytes to find instead, but
/// here it has to be told whether it becomes less.
pub fn integer(doc: &Doc) -> Option<Number> {
    let s = &doc.search;
    (s.mode == Mode::Value && !s.ignore_case).then(|| Number::integer(&s.query)).flatten()
}

/// What memory there is right now, since a program that runs has got more since it stood.
fn regions(m: &Moment) -> Arc<[Region]> {
    m.memory.map().map_or_else(|| m.view.regions.clone(), Into::into)
}

/// Where the results are in the document, for the grid, the map and "Next match".
fn matches(doc: &Doc) -> Vec<Match> {
    let Some((n, l)) = doc.narrow.left.as_ref().zip(doc.live.as_ref()) else { return vec![] };
    let place = |x: &Left| Some(Match { start: l.layout.offset(x.va)?, len: n.size(x) });
    n.get(0..n.len().min(MATCH_LIMIT)).iter().filter_map(place).collect()
}

/// A result in the document.
pub fn place(doc: &Doc, l: &Left, size: u64) -> Option<Range<u64>> {
    let at = doc.live.as_ref()?.layout.offset(l.va)?;
    Some(at..at + size)
}

/// Carries out `Action::Narrow`.
pub fn act(app: &mut App, ctx: &Context, action: Action) {
    let Action::Narrow(keep) = action else { return };
    let Some(memory) = app.debug.told.moment.as_ref().map(|m| m.memory.clone()) else { return };
    let Some(d) = app.doc_mut() else { return };
    // The next round has to wait for the one before.
    arrived(d);
    if let Some(n) = d.narrow.left.clone().filter(|n| !d.narrow.stale() && !n.cut()) {
        find(ctx, d, String::new(), move |t| n.keep(keep, memory, t));
    }
}

/// What a result is part of, such as `Player.health` or `heap, 48 bytes, +18 inside`. Worked out in the
/// background for the rows on screen, as a heap has to be read for it.
pub fn about(ctx: &Context, doc: &mut Doc, look: &Look, rows: &[Left]) {
    let Some(m) = look.moment else { return };
    let n = &mut doc.narrow;
    if n.about.len() > KNOWN {
        n.about.clear();
    }
    if let Some(found) = jobs::take(&mut n.asking) {
        n.about.extend(found);
    }
    let new: Vec<u64> = rows.iter().map(|l| l.va).filter(|va| n.about.get(va).is_none_or(|a| a.0 != m.view.stop)).collect();
    if new.is_empty() || n.asking.is_some() {
        return;
    }
    let (m, image) = (m.clone(), doc.image.clone());
    let logged: Vec<Option<(u64, u64)>> = new.iter().map(|va| look.journal.block(*va)).collect();
    let fields: Vec<String> = new.iter().map(|va| doc.live.as_ref().and_then(|l| dock::field_path(doc, l.layout.offset(*va)?)).map(|f| f.0).unwrap_or_default()).collect();
    doc.narrow.asking = Some(Job::spawn(Doc::wake(ctx), move |_| {
        let one = |((va, logged), field): ((u64, Option<(u64, u64)>), String)| {
            let block = match (heap::inside(&m, va), logged) {
                (None | Some(Block::Unknown), Some((start, size))) => Some(Block::In { start, size, free: false }),
                (b, _) => b,
            };
            (va, (m.view.stop, where_it_is(&m, image.as_deref(), va, block, field)))
        };
        new.into_iter().zip(logged).zip(fields).map(one).collect()
    }));
}

/// The answer of `about`, if there is one yet. That of the stop before stays until then.
pub fn known(doc: &Doc, va: u64) -> &str {
    doc.narrow.about.get(&va).map_or("", |a| &a.1)
}

fn where_it_is(m: &Moment, image: Option<&Image>, va: u64, block: Option<Block>, field: String) -> String {
    let block = match block {
        Some(Block::In { start, size, free }) => {
            let by = va.wrapping_sub(start);
            let class = class(m, image, start).map_or(String::new(), |c| format!("{c}, "));
            let place = if va < start { "in its header".into() } else { format!("+{by:X} inside") };
            Some(format!("{class}{}heap, {}, {place}", if free { "freed " } else { "" }, plural(size, "byte", "bytes")))
        }
        Some(Block::Unknown) => Some("heap, block unknown".into()),
        None => None,
    };
    match (field.is_empty(), block) {
        (false, Some(b)) => format!("{field}, {b}"),
        (false, None) => field,
        (true, Some(b)) => b,
        (true, None) if m.region_at(va).is_none() => "new since the last stop".into(),
        (true, None) => image.and_then(|i| i.locate(va)).unwrap_or_default(),
    }
}

/// The class of an object, by the table it begins with: by the name of that, or by what stands beside it.
pub(super) fn class(m: &Moment, image: Option<&Image>, start: u64) -> Option<String> {
    let table = table(m, start)?;
    let of = m.view.module_at(table)?;
    let named = image.and_then(|i| i.name_at(table)).and_then(table_of).map(str::to_string);
    named.or_else(|| live_rtti::class(&|va, out| m.memory.read(va, out), table, of.base, of.size, m.view.arch.ptr_size() as u8))
}

/// The class that a table of functions is named after. Not for that of a base further inside, which no
/// object begins with.
pub(super) fn table_of(name: &str) -> Option<&str> {
    let name = name.split_once('!').filter(|n| n.0.contains('.')).map_or(name, |n| n.1);
    let name = name.strip_prefix("const ").unwrap_or(name);
    let class = ["::vftable", "::vtable", "::`vftable'"].iter().find_map(|e| name.strip_suffix(e))?;
    // `<Player as Debug>::vtable` of Rust is about what somebody can do, and stands in no object.
    (!class.is_empty() && !class.starts_with('<')).then_some(class)
}

/// The address an object begins with, if that leads into a module.
fn table(m: &Moment, start: u64) -> Option<u64> {
    pointer(m, start).filter(|v| m.view.module_at(*v).is_some())
}

fn pointer(m: &Moment, at: u64) -> Option<u64> {
    let ptr = m.view.arch.ptr_size();
    let mut b = [0; 8];
    (m.memory.read(at, &mut b[..ptr]) == ptr).then(|| u64::from_le_bytes(b))
}

/// Stop at whatever writes to a result. By its address, because the document learns late of memory that is new.
pub fn watch(look: &Look, l: &Left, len: u64) -> Option<Action> {
    let at = look.now?.place(l.va);
    let one = matches!(len, 1 | 2 | 4 | 8) && l.va.is_multiple_of(len);
    let trigger = if one { Trigger::Write(len as u8) } else { Trigger::Touch { write: true, len: len as u32 } };
    Some(Action::Stop { places: vec![(at, trigger)], then: Then::Stop })
}

/// A result as an expression that reads it again.
pub fn expression(look: &Look, l: &Left, size: u64) -> String {
    let at = match look.now.and_then(|v| v.module_at(l.va)) {
        Some(m) => format!("\"{}\"+{:X}", m.name, l.va - m.base),
        None => format!("{:X}", l.va),
    };
    let width = match size {
        1 => "byte ",
        2 => "word ",
        4 => "dword ",
        8 => "qword ",
        _ => return at,
    };
    format!("{width}[{at}]")
}

// ------------------------------------------------- types from their use

/// An object, and the type that its uses suggest.
pub struct Object {
    /// C source, which the user may change before keeping it.
    pub text: String,
    pub unsure: Vec<String>,
    held: Held,
    /// Address in the document, and size if it is a block of a heap.
    pub at: Option<u64>,
    pub size: Option<u64>,
    /// Instructions it was made from, and how many of them were seen to run.
    pub uses: usize,
    pub seen: usize,
    /// `text` as it was read last, with what came of it.
    read: Option<(String, Arc<Types>, Result<String, String>)>,
}

impl Object {
    /// The types with this one among them, and its name or what is wrong.
    pub fn read(&mut self, known: &Types) -> (Arc<Types>, Result<String, String>) {
        if let Some((_, types, name)) = self.read.as_ref().filter(|r| r.0 == self.text) {
            return (types.clone(), name.clone());
        }
        let mut types = known.clone();
        let name = parse::c("New", &self.text, known.ptr(), known).and_then(|lib| {
            let name = lib.defs.last().map(|d| d.name.to_string());
            types.libs.insert(0, Arc::new(lib));
            name.ok_or("There is no structure in here".to_string())
        });
        let types = Arc::new(types);
        self.read = Some((self.text.clone(), types.clone(), name.clone()));
        (types, name)
    }

    pub fn from(&self) -> String {
        let n = plural(self.uses as u64, "instruction", "instructions");
        match self.seen {
            0 => format!("From {n} found in the code"),
            s if s == self.uses => format!("From {n} seen running"),
            s => format!("From {n}, {s} of them seen running"),
        }
    }

    /// As something to look at before it is kept.
    pub fn mark(&self, doc: &Doc, name: &str, types: &Types) -> Option<Mark> {
        let at = doc.live.as_ref()?.layout.offset(self.at?)?;
        let size = types.get(name)?.size as u64;
        Some(Mark { range: at..at + size, ty: Type::Named(name.into()), name: String::new(), confidence: 1.0, why: String::new(), origin: Origin::User })
    }
}

pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    if cmd != Cmd::TypeFromUse {
        return false;
    }
    let look = app.debug.look();
    let Some(d) = app.docs.get(app.active) else { return true };
    let Some(work) = learn(d, &look) else {
        app.say(ctx, "This needs an address inside a program for x86 or x64", true);
        return true;
    };
    let job = Job::spawn(Doc::wake(ctx), move |_| work());
    let d = &mut app.docs[app.active];
    (d.narrow.object, d.narrow.learning, d.narrow.page) = (None, Some(job), true);
    types::open(ctx, types::View::Yours);
    app.act(ctx, Action::Reveal(View::Types));
    true
}

/// What the cursor is on and everything seen about it, ready to be followed through the code.
pub(super) fn learn(d: &Doc, look: &Look) -> Option<impl FnOnce() -> Option<Object> + Send + 'static + use<>> {
    let image = d.image.clone().filter(|i| i.arch.is_x86())?;
    let (snap, know) = (d.buffer.snapshot(), d.know.clone());
    let here = d.focus();
    let ev = look.on(d);
    let slide = ev.slide;
    let va = d.va(here.start)?;
    let code = image.section_at(here.start).is_some_and(|s| s.exec);
    let mut object: Option<(u64, Option<u64>)> = None;
    // In code it is what the instruction reaches, or at the start of a function its first parameter.
    let named = image.name_at(va).is_some();
    let way = if code && !named { shape::through(&snap, &image, va) } else { None };
    let first = code && way.is_none() && shape::begins(&snap, &image, va);
    if let Some(m) = ev.moment.filter(|m| code && m.view.ip() == Some(va.wrapping_add(slide))) {
        let register = |r: u8| m.register(if ev.bits() == 64 { Register::RAX } else { Register::EAX } + r as u32);
        let at = match way {
            Some(Way { slot: Some((r, by)), .. }) => register(r).and_then(|v| pointer(m, v.wrapping_add_signed(by))),
            Some(w) => register(w.register),
            None if first => match shape::first(&snap, &image, va) {
                Some(r) => register(r),
                // Above the return address.
                None => register(4).and_then(|sp| pointer(m, sp + 4)),
            },
            None => None,
        };
        object = at.map(|v| (v, None));
    } else if !code {
        object = Some((va.wrapping_add(slide), None));
    }
    // A block of the heap says where the object begins and ends.
    if let Some(o) = &mut object {
        match heap::whose(&ev, o.0) {
            Some(Block::In { start, size, .. }) if !code || start == o.0 => *o = (start, Some(size)),
            _ if !code && here.end - here.start > 8 => o.1 = Some(here.end - here.start),
            _ => {}
        }
    }
    let seen = object.map(|(at, size)| seen(&ev, at, size)).unwrap_or_default();
    Some(move || {
        let mut found: (Vec<Touch>, Held) = match way {
            Some(w) => shape::around(&snap, &image, w.from, w.register),
            None if first => shape::follow(&snap, &image, va, 0),
            None => Default::default(),
        };
        lead_on(&snap, &image, &seen, &mut found);
        let size = object.and_then(|o| o.1);
        let draft = shape::from_uses(&seen, &found.0, size.and_then(|s| u32::try_from(s).ok()), &know.types);
        let mut uses: Vec<u64> = seen.iter().chain(&found.0).map(|t| t.at).collect();
        uses.sort_unstable();
        uses.dedup();
        let mut ran: Vec<u64> = seen.iter().map(|t| t.at).collect();
        ran.sort_unstable();
        ran.dedup();
        let at = object.map(|o| o.0.wrapping_sub(slide));
        // Where the user points at it, it is what he says.
        let certain = shape::certain(&found.0, &found.1);
        found.1.retain(|(f, _), places| certain.contains(f) || code && va.checked_sub(*f).is_some_and(|d| places.iter().any(|p| (p.start as u64..p.end as u64).contains(&d))));
        (!draft.source.is_empty()).then(|| Object { text: draft.source, unsure: draft.unsure, held: found.1, at, size, uses: uses.len(), seen: ran.len(), read: None })
    })
}

/// Who was seen at the start of the object leads to everybody that gets it from there.
fn lead_on(snap: &buffer::Snapshot, image: &Image, seen: &[Touch], found: &mut (Vec<Touch>, Held)) {
    let mut at: Vec<(u64, u32)> = seen.iter().map(|t| (t.at, t.offset)).collect();
    at.sort_unstable();
    at.dedup();
    for (at, offset) in at.into_iter().take(SEEDS) {
        if let Some((register, _)) = shape::base(snap, image, at).filter(|b| b.1 == offset as i64) {
            join(snap, image, at, register, found);
        }
    }
}

/// Follow the object that a register points to at one instruction, unless that was done from elsewhere.
fn join(snap: &buffer::Snapshot, image: &Image, at: u64, register: u8, found: &mut (Vec<Touch>, Held)) {
    if found.1.iter().any(|((f, r), p)| *r == register && at.checked_sub(*f).is_some_and(|d| p.iter().any(|p| p.contains(&(d as u32))))) {
        return;
    }
    let more = shape::around(snap, image, at, register);
    for t in more.0 {
        if !found.0.contains(&t) {
            found.0.push(t);
        }
    }
    for (k, places) in more.1 {
        found.1.entry(k).or_default().extend(places);
    }
}

/// What the code does with an object of this class, ready to be looked for. It is known from who was seen
/// at the object `at`, an address of the program, and from the registers that are said to point to one.
/// How large it is may be found out later, but it has no more than `most` bytes. `None` where no code can
/// be read.
pub(super) fn draft(d: &Doc, look: &Look, class: &str, at: Option<u64>, most: u32) -> Option<impl FnOnce(u32) -> Draft + Send + 'static + use<>> {
    let image = d.image.clone().filter(|i| i.arch.is_x86())?;
    let (snap, know) = (d.buffer.snapshot(), d.know.clone());
    let ev = look.on(d);
    let mut seen = at.map(|at| touched(&ev, at, most.into())).unwrap_or_default();
    let blocks = at.map(|_| learned(&ev, |n| n <= most)).unwrap_or_default();
    let class = class.to_string();
    Some(move |size: u32| {
        seen.retain(|t| t.offset < size);
        add_new(&mut seen, blocks.into_iter().filter(|b| b.0 == size).map(|b| b.1));
        let mut found: (Vec<Touch>, Held) = Default::default();
        lead_on(&snap, &image, &seen, &mut found);
        let said = know.holds.iter().filter(|_| !class.is_empty()).flat_map(|((f, r), places)| places.iter().filter(|p| p.1 == class).map(move |p| (f + p.0.start as u64, *r)));
        said.take(SEEDS).for_each(|(at, register)| join(&snap, &image, at, register, &mut found));
        shape::from_uses(&seen, &found.0, Some(size), &know.types)
    })
}

/// Every access to an object that was watched, recorded or learned. For an object without an end only
/// its start is certain to be its own.
pub(super) fn seen(ev: &Evidence, at: u64, size: Option<u64>) -> Vec<Touch> {
    let mut out = touched(ev, at, size.unwrap_or(1));
    // What was learned earlier knows no addresses, but how large the block was.
    if let Some(size) = size.and_then(|s| u32::try_from(s).ok()) {
        add_new(&mut out, learned(ev, |n| n == size).into_iter().map(|b| b.1));
    }
    out
}

fn add_new(all: &mut Vec<Touch>, more: impl Iterator<Item = Touch>) {
    for t in more {
        if !all.contains(&t) {
            all.push(t);
        }
    }
}

/// Every access to these bytes that was watched or recorded.
fn touched(ev: &Evidence, at: u64, size: u64) -> Vec<Touch> {
    let end = at.saturating_add(size);
    let mut out: Vec<Touch> = vec![];
    let mut add = |ip: u64, address: u64, size: u8, write: bool| {
        let t = Touch { at: ip.wrapping_sub(ev.slide), offset: address.wrapping_sub(at) as u32, size, write, kind: Kinds::UNKNOWN, step: 0 };
        if (at..end).contains(&address) && !out.contains(&t) {
            out.push(t);
        }
    };
    for e in ev.journal.rows() {
        if let What::Access { write, size, address, .. } = e.what {
            add(e.at.address(&ev.journal.modules), address, size, write);
        }
    }
    if let Some(r) = ev.recording {
        for step in 0..r.len() {
            r.reads(step).iter().for_each(|x| add(r.ip(step), x.0, x.2, false));
            r.writes(step..step + 1).iter().filter(|w| w.new.len() <= 64).for_each(|w| add(r.ip(step), w.at, w.new.len() as u8, true));
        }
    }
    out
}

/// What was learned earlier of the blocks whose size is `wanted`, each with that size.
fn learned(ev: &Evidence, wanted: impl Fn(u32) -> bool) -> Vec<(u32, Touch)> {
    let mut out = vec![];
    for m in ev.modules {
        let Some(s) = m.build.as_ref().and_then(|b| ev.store.get(b)) else { continue };
        for (rva, c) in &s.code {
            for u in &c.uses {
                if let Data::Block(n, by) = u.data
                    && wanted(n)
                    && by < n
                {
                    out.push((n, Touch { at: (m.base + *rva as u64).wrapping_sub(ev.slide), offset: by, size: u.size, write: u.write, kind: c.value, step: 0 }));
                }
            }
        }
    }
    out
}

/// Keep the type: its source, and where registers hold a pointer to it. The object itself is said to be
/// one as soon as the type is known.
pub fn keep(doc: &mut Doc, name: &str) -> Vec<Action> {
    let Some(o) = &doc.narrow.object else { return vec![] };
    // Tried first: `kept` waits for a type that would never come.
    let types = &doc.know.types;
    if let Err(why) = amend::append(&Yours::read(&doc.project.source, &amend::others(types), types.ptr()), &o.text) {
        return vec![Action::Error(why.to_string())];
    }
    let mut out = vec![Action::Class(Act::Append { doc: Some(doc.id), text: o.text.clone() })];
    for ((function, register), places) in &o.held {
        // What was said about other places of the same register stays.
        let mut at = doc.project.holds.get(&(*function, *register)).cloned().unwrap_or_default();
        at.retain(|(r, _)| !places.iter().any(|p| p.start < r.end && r.start < p.end));
        at.extend(places.iter().map(|p| (p.clone(), name.to_string())));
        at.sort_by_key(|(r, _)| r.start);
        out.push(Action::SetHolds { function: *function, register: *register, at });
    }
    doc.narrow.kept = Some((name.to_string(), o.at));
    out
}

/// Who was just stopped for reaching something with a type holds a pointer to it, and so do those who
/// get it from there. Asked at every frame and answered once a stop, as soon as `doc` is described.
pub fn met(doc: &mut Doc, look: &Look) -> Vec<Action> {
    let Some(m) = look.moment.filter(|m| m.when == When::Now || m.when == When::Stop(m.view.stop)) else { return vec![] };
    if doc.narrow.met == m.view.stop || doc.activity().is_some() || doc.live.as_ref().is_none_or(|l| l.learning()) {
        return vec![];
    }
    doc.narrow.met = m.view.stop;
    let ev = look.on(doc);
    let hit = matches!(m.view.status, Status::Stopped(Reason::Breakpoint(_)));
    let last = ev.journal.rows().rev().take(64).filter(|_| hit).find(|e| e.thread == m.view.thread && matches!(e.what, What::Access { .. }));
    let Some((e, &What::Access { address, base: Some((register, by)), .. })) = last.map(|e| (e, &e.what)) else { return vec![] };
    let at = e.at.address(&ev.journal.modules);
    let object = doc.live.as_ref().and_then(|l| l.layout.offset(address.wrapping_sub(by as u64)));
    let Some(Type::Named(name)) = object.and_then(|o| doc.know.marks.innermost(o).filter(|m| m.range.start == o)).map(|m| &m.ty) else { return vec![] };
    let Some(image) = doc.image.as_ref().filter(|_| doc.know.held(at, register).is_none()) else { return vec![] };
    let (touches, held) = shape::around(&doc.buffer.snapshot(), image, at, register);
    let certain = shape::certain(&touches, &held);
    let held = held.into_iter().filter(|(k, _)| certain.contains(&k.0) && !doc.know.holds.contains_key(k));
    held.map(|((function, register), at)| Action::SetHolds { function, register, at: at.into_iter().map(|p| (p, name.to_string())).collect() }).collect()
}

/// Take back that the register an instruction works with points to a type, whoever said so.
pub fn unsay(doc: &Doc, va: u64) -> Option<(String, Action)> {
    let image = doc.image.as_ref()?;
    let (register, _) = shape::base(&doc.buffer.snapshot(), image, va)?;
    let name = doc.know.held(va, register)?;
    let ((function, _), _) = doc.know.holds.range(..=(va, u8::MAX)).next_back()?;
    let r = if image.arch.ptr_size() == 8 { Register::RAX } else { Register::EAX } + register as u32;
    let label = format!("Forget that {} points to {name}", format!("{r:?}").to_lowercase());
    // Nothing at all would be worked out again at the next stop.
    Some((label, Action::SetHolds { function: *function, register, at: vec![(0..u32::MAX, String::new())] }))
}

/// Whether the type was kept and is about to be known.
pub fn keeping(doc: &Doc) -> bool {
    doc.narrow.kept.is_some()
}

/// Look for other objects like the one whose type is being made.
pub fn alike(ctx: &Context, doc: &mut Doc, look: &Look) {
    if let Some((at, size)) = doc.narrow.object.as_ref().and_then(|o| Some((o.at?, o.size))) {
        alike_at(ctx, doc, look, at, size);
    }
}

/// Look for other objects like the one at an address of the document: with the same table, or else as large,
/// which is `size` or what the heap says. They are shown in the search. `false`: there is nothing to go by.
pub fn alike_at(ctx: &Context, doc: &mut Doc, look: &Look, at: u64, size: Option<u64>) -> bool {
    let Some(m) = look.moment else { return false };
    let table = table(m, at);
    let class = class(m, doc.image.as_deref(), at);
    let size = size.or_else(|| match heap::whose(&look.on(doc), at) {
        Some(Block::In { start, size, .. }) if start == at => Some(size),
        _ => None,
    });
    if table.is_none() && size.is_none() {
        return false;
    }
    let s = &mut doc.search;
    s.show_refs = false;
    s.error.clear();
    let m = m.clone();
    if let Some(t) = table {
        (s.mode, s.query, s.ignore_case) = (Mode::Value, format!("0x{t:X}"), false);
        let Ok(p) = Pattern::parse(s.mode, &s.query, false) else { return false };
        let title = class.map_or("Objects with the same table".into(), |c| format!("Objects of class {c}"));
        find(ctx, doc, title, move |token| {
            // Code that makes such an object has the address in it, too.
            let data: Vec<Region> = regions(&m).iter().filter(|r| r.write && !r.exec).cloned().collect();
            let found = Narrow::start(&Seek::Bytes(p), &data, m.memory.clone(), token);
            // On the stack it is more often a copy of the pointer than an object.
            let stack = |va: u64| m.region_at(va).is_some_and(|r| r.kind == RegionKind::Stack);
            let ptr = m.view.arch.ptr_size() as u64;
            let mut places: Vec<u64> = found.get(0..found.len()).iter().map(|l| l.va).filter(|va| va.is_multiple_of(ptr) && (stack(at) || !stack(*va))).collect();
            heap::living(&m, &mut places);
            Narrow::these(&places, ptr, m.memory.clone())
        });
    } else if let Some(size) = size {
        s.query.clear();
        find(ctx, doc, format!("Blocks of {}", plural(size, "byte", "bytes")), move |_| Narrow::these(&heap::like(&m, size, ALIKE), 8.min(size), m.memory.clone()));
    }
    true
}

/// Whether there is something to find others by.
pub fn has_kin(o: &Object, look: &Look) -> bool {
    look.moment.zip(o.at).is_some_and(|(m, at)| o.size.is_some() || table(m, at).is_some())
}

/// Stop when what a path leads to is written.
pub fn watch_path(path: String, bits: u32) -> Action {
    Action::Stop { places: vec![(Place::Path(path), Trigger::Write((bits / 8) as u8))], then: Then::Stop }
}
