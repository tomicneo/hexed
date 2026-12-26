//! Learning while the program runs: what to mark, and the rounds that tell one run from another.
use super::{
    app::App,
    commands::{Cmd, NEEDS},
    debug::{self, Origin, Space},
    doc::{Action, Doc},
    panels::Panel,
};
use crate::{
    core::{
        buffer::Snapshot,
        jobs::{self, Job},
    },
    dbg::{Command, Learn, Module, Place, Reason, Status, View},
    re::{
        disasm::bitness,
        image::{Arch, Image},
        know::Knowledge,
        seen::{self, Build},
        smart::RegionKind,
    },
};
use eframe::egui::{Context, Id};
use iced_x86::{Decoder, DecoderOptions, FlowControl};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    ops::Range,
    sync::{Arc, Mutex, OnceLock},
};

/// A function is followed no further than this from its start.
const REACH: u64 = 64 << 10;
/// Calls that are logged at once. Each costs time whenever it is made.
const CALLS: usize = 10_000;
/// Seconds between two lists for the engine in one round.
const PAUSE: f64 = 1.0;

#[derive(Default)]
pub struct State {
    pub on: bool,
    /// Goes up with every round of the session, as in `Placed::round` and `Ran::round`.
    pub round: u32,
    /// What the round is called, in `Seen::rounds` too.
    pub name: String,
    /// The stop at which the user asked for it, if the program stood still.
    began: Option<u64>,
    /// The program that `started` was called for.
    pid: u32,
    /// The inside of functions, by document.
    plans: HashMap<u64, Plan>,
    /// What the engine heard last, when, and what that was made from.
    told: Option<Arc<Learn>>,
    told_at: f64,
    /// The next list, being made. Hardly ever locked: it lets `Look` be shared.
    next: Mutex<Option<Job<Option<Told>>>>,
    made_of: Vec<[u64; 4]>,
    /// That an attached program needs hexed to live has been said.
    warned: bool,
    /// Record from this address on at the next stop after this one, if that is there.
    record: Option<(u64, u64)>,
}

/// A list for the engine, and the one to compare the next with.
type Told = (Arc<Learn>, Learn);

struct Plan {
    /// What it was made for.
    starts: Arc<[u64]>,
    functions: Arc<OnceLock<Vec<Function>>>,
}

/// Offsets from `start`.
#[derive(Default)]
struct Function {
    start: u64,
    /// Behind its last instruction.
    end: u32,
    blocks: Vec<u32>,
    calls: Vec<u32>,
    /// Addresses that it calls directly.
    to: Vec<u64>,
    /// Where jumps lead out of it, and whether they always do.
    away: Vec<(u64, bool)>,
}

impl State {
    /// For another program. What was read in files is still so.
    pub fn forget(&mut self) {
        *self = Self { plans: std::mem::take(&mut self.plans), ..Default::default() };
    }

    /// Whether functions are still being read, without which nothing in them is learned, or a list is being made.
    pub fn busy(&self) -> bool {
        self.plans.values().any(|p| p.functions.get().is_none()) || self.on && self.next.lock().unwrap().is_some()
    }
}

/// The name being typed for a round, while there is a field for it. Kept with the window, because
/// panels only look at the state.
#[derive(Clone)]
pub struct Naming {
    /// Whoever leaves the field open means no later round with it.
    pub round: u32,
    pub text: String,
    /// The field has been given the keyboard.
    pub open: bool,
}

pub fn naming(ctx: &Context, round: u32) -> Option<Naming> {
    ctx.data(|d| d.get_temp::<Naming>(Id::unique("round-name"))).filter(|n| n.round == round)
}

pub fn set_naming(ctx: &Context, name: Option<Naming>) {
    let id = Id::unique("round-name");
    ctx.data_mut(|d| match name {
        Some(n) => _ = d.insert_temp(id, n),
        None => _ = d.remove::<Naming>(id),
    });
}

/// Called for every frame, once the program has been looked at. What turns up while it runs, such as
/// the first call of a function or a module that has just loaded, reaches the engine from here.
pub fn tick(app: &mut App, ctx: &Context) {
    let Some(v) = app.debug.view().filter(|v| v.debugged()) else {
        *app.debug.learn.next.get_mut().unwrap() = None;
        // What runs first can only be learned if the engine hears of it before the program begins.
        let soon: Vec<u64> = app.docs.iter().filter(|d| d.project.learn && d.live.is_none()).map(|d| d.id).collect();
        return look_inside(app, &soon, ctx);
    };
    let now = ctx.input(|i| i.time);
    if v.pid != app.debug.learn.pid {
        app.debug.learn.pid = v.pid;
        under_way(app, &v);
        started(app, &v.program);
        app.debug.learn.told_at = now;
    }
    if let Some((at, stop)) = app.debug.learn.record
        && v.stopped()
        && (v.stop > stop || v.ip() == Some(at))
    {
        app.debug.learn.record = None;
        if v.ip() == Some(at) {
            app.run(ctx, Cmd::Record);
        }
    }
    if !app.debug.learn.on {
        return;
    }
    let round = app.debug.learn.round;
    if let Some(name) = naming(ctx, round).map(|n| n.text.trim().to_string()).filter(|n| !n.is_empty() && *n != app.debug.learn.name) {
        app.debug.told.store.name_round(round, &name);
        app.debug.learn.name = name;
    }
    if matches!(app.debug.state.origin, Some(Origin::Attach(_))) && !std::mem::replace(&mut app.debug.learn.warned, true) {
        app.say(ctx, "Learning marks code in the program. If hexed is killed before you detach, the program crashes", false);
    }
    let shown: Vec<u64> = of_program(app, Some(&v)).iter().map(|d| d.0.id).collect();
    look_inside(app, &shown, ctx);
    let next = app.debug.learn.next.get_mut().unwrap();
    if let Some(told) = jobs::take(next).flatten() {
        tell(app, told);
    } else if next.is_some() {
        return;
    }
    let made_of = sources(app, &v);
    if app.debug.learn.made_of == made_of {
        return;
    }
    // While it stands still, marks cost it nothing, and the next round needs all that can be had. And the
    // first calls do not wait for those who ask for more.
    let first = app.debug.learn.told.as_ref().is_none_or(|t| t.calls.is_empty());
    let wait = app.debug.learn.told_at + PAUSE - now;
    if wait > 0.0 && !v.stopped() && !first {
        return ctx.request_repaint_after_secs(wait as f32);
    }
    let parts = parts(app);
    let s = &mut app.debug.learn;
    (s.made_of, s.told_at) = (made_of, now);
    let (round, told) = (s.round, s.told.clone());
    *s.next.get_mut().unwrap() = Some(Job::spawn(Doc::wake(ctx), move |_| {
        let l = what(round, &parts);
        (told.as_deref() != Some(&l)).then(|| (Arc::new(l.clone()), l))
    }));
}

/// A program was started or attached to: learn if that was said about its file. For one that is
/// launched this comes before any of its code, and once more when its process is known.
pub fn started(app: &mut App, program: &Path) {
    app.debug.learn.on = app.project_of(program).is_some_and(|p| p.learn);
    (app.debug.learn.told, app.debug.learn.began) = (None, None);
    if app.debug.learn.on {
        begin(app, None);
    }
}

/// Called before every command that goes to the program. Whoever pauses, does something and goes on
/// wants to know what that something set off, so a new round begins, unless the user has just asked for
/// one.
pub fn before(app: &mut App, c: &Command) {
    let runs = matches!(c, Command::Continue | Command::ContinueWithException);
    let paused = |v: &View| v.status == Status::Stopped(Reason::Pause) && app.debug.learn.began != Some(v.stop);
    if let Some(v) = app.debug.view().filter(|v| runs && app.debug.learn.on && paused(v)) {
        begin(app, Some(format!("After stop {}", v.stop)));
    }
}

/// Run to a function and record it from its first instruction on.
pub(super) fn record_at(app: &mut App, va: u64) {
    let Some(v) = app.debug.view() else { return };
    app.debug.learn.record = Some((va, v.stop));
    if v.ip() != Some(va) {
        app.send(Command::RunTo(va));
    }
}

/// Begin the next round, or the first one if it has no name to be told from others by.
fn begin(app: &mut App, name: Option<String>) {
    match name {
        Some(name) => (app.debug.learn.round, app.debug.learn.name) = (app.debug.learn.round + 1, name),
        None if app.debug.learn.name.is_empty() => app.debug.learn.name = "First round".into(),
        None => {}
    }
    if let Some(v) = app.debug.view().filter(|v| v.debugged()) {
        under_way(app, &v);
    }
    let State { on, round, told, .. } = &app.debug.learn;
    let l = match told {
        _ if !on => Learn { round: *round, ..Default::default() },
        // The program goes on right after this, so what is known starts the round and `tick` adds to it.
        Some(t) if t.on => Learn { round: *round, ..(**t).clone() },
        _ => what(*round, &parts(app)),
    };
    app.debug.learn.made_of.clear();
    *app.debug.learn.next.get_mut().unwrap() = None;
    tell(app, (Arc::new(l.clone()), l));
}

fn tell(app: &mut App, (told, l): Told) {
    let old = app.debug.learn.told.replace(told);
    // Two hundred thousand names take a while to give back, too.
    std::thread::spawn(move || drop(old));
    app.send(Command::Learn(l));
}

/// Functions that a thread is in run, though it does not come by their start again.
fn under_way(app: &mut App, v: &View) {
    let ips = v.frames.iter().map(|f| f.ip).chain(v.threads.iter().map(|t| t.ip)).filter(|_| v.stopped());
    let docs = of_program(app, Some(v));
    let starts: Vec<(Build, u32)> = ips.filter_map(|ip| {
        let m = v.module_at(ip)?;
        docs.iter().find_map(|(d, space)| {
            let (at, starts) = (space.find(ip, v).unwrap_or(0), &d.know.starts);
            let start = match app.debug.learn.plans.get(&d.id).and_then(|p| p.functions.get()) {
                Some(read) => read[read.partition_point(|f| f.start <= at).checked_sub(1)?].start,
                None => starts[starts.partition_point(|s| *s <= at).checked_sub(1)?],
            };
            let base = if *space == Space::Live { m.base } else { d.image.as_ref()?.base };
            Some((m.build.clone()?, u32::try_from(start.checked_sub(base)?).ok()?))
        })
    })
    .collect();
    app.debug.told.store.under_way(starts);
}

/// Where functions start for certain, to learn which of them run.
pub fn starts(k: &Knowledge, image: &Image) -> Vec<Place> {
    let x86 = matches!(image.arch, Arch::X86 | Arch::X64);
    k.starts.iter().filter(|_| x86).map(|va| Place::Address(*va)).collect()
}

/// Offsets from `start` at which the blocks of a function begin, except the first one.
pub fn blocks(snap: &Snapshot, image: &Image, start: u64) -> Vec<u32> {
    let end = image.named_from(start.saturating_add(1)).next().unwrap_or(u64::MAX).min(start.saturating_add(REACH));
    let code = section(snap, image, start);
    code.map_or(vec![], |(at, b)| function(&b, at, start, end, bitness(image.arch), &mut vec![]).blocks)
}

/// The code around an address, and where it begins.
fn section<'a>(snap: &'a Snapshot, image: &Image, va: u64) -> Option<(u64, std::borrow::Cow<'a, [u8]>)> {
    let s = image.section_at(image.va_to_offset(va)?).filter(|_| matches!(image.arch, Arch::X86 | Arch::X64))?;
    Some((s.va, snap.slice(s.offset..s.offset + s.size)))
}

/// Follow a function through its branches. Everything found is the start of an instruction, and none
/// where two ways of reading the same bytes meet.
fn function(code: &[u8], at: u64, start: u64, end: u64, bits: u32, read: &mut Vec<u8>) -> Function {
    const FIRST: u8 = 1;
    const REST: u8 = 2;
    let none = Function { start, ..Default::default() };
    let Some(code) = code.get((start - at) as usize..((end - at) as usize).min(code.len())) else { return none };
    read.clear();
    read.resize(code.len(), 0);
    let (mut out, mut todo) = (Function { start, ..Default::default() }, vec![0usize]);
    while let Some(first) = todo.pop() {
        let mut d = Decoder::with_ip(bits, &code[first..], start + first as u64, DecoderOptions::NONE);
        while d.can_decode() {
            let here = (d.ip() - start) as usize;
            match read[here] {
                0 => {}
                FIRST => break,
                _ => return none,
            }
            let i = d.decode();
            if i.is_invalid() {
                break;
            }
            let bytes = &mut read[here..here + i.len()];
            if bytes.iter().any(|b| *b != 0) {
                return none;
            }
            bytes.fill(REST);
            bytes[0] = FIRST;
            out.end = out.end.max((here + i.len()) as u32);
            let mut leads = |to: u64| match to.checked_sub(start) {
                Some(to) if to > 0 && to < code.len() as u64 => {
                    out.blocks.push(to as u32);
                    todo.push(to as usize);
                }
                Some(0) => {}
                _ => out.away.push((to, i.flow_control() == FlowControl::UnconditionalBranch)),
            };
            match i.flow_control() {
                FlowControl::ConditionalBranch => {
                    leads(i.next_ip());
                    leads(i.near_branch_target());
                }
                FlowControl::UnconditionalBranch => leads(i.near_branch_target()),
                FlowControl::IndirectCall => {
                    out.calls.push(here as u32);
                    continue;
                }
                FlowControl::Call => {
                    // The next address itself is only called to find out where the code is.
                    out.to.extend(Some(i.near_branch_target()).filter(|to| *to != i.next_ip()));
                    continue;
                }
                FlowControl::Next => continue,
                _ => {}
            }
            break;
        }
    }
    out.blocks.sort_unstable();
    out.blocks.dedup();
    // A branch may lead to bytes that nobody could read.
    out.blocks.retain(|b| read[*b as usize] == FIRST);
    out.calls.sort_unstable();
    out
}

/// Whether something ends right before that, or there is padding.
fn apart(code: &[u8], at: usize) -> bool {
    let before = &code[..at.min(code.len())];
    at < code.len() && (matches!(before.last(), None | Some(0xCC | 0x90 | 0xC3)) || before.iter().rev().nth(2) == Some(&0xC2))
}

/// Whether what is called there looks like a function: aligned, or right behind padding or the end of
/// another one. Where a call never returns, data may follow that reads as calls to anywhere.
fn begins(code: &[u8], at: usize) -> bool {
    at < code.len() && at.is_multiple_of(16) || apart(code, at)
}

/// Whether a jump out of a function leads to another one, as a call does that is the last thing to do. It
/// may as well lead to a piece that the compiler has put aside, which mostly comes back, or from there back.
fn leaves(code: &[u8], at: u64, from: &Function, to: u64, bits: u32) -> bool {
    let inside = from.start..from.start + from.end as u64;
    to.checked_sub(at).is_some_and(|d| apart(code, d as usize)) && {
        let f = function(code, at, to, to.saturating_add(REACH), bits, &mut vec![]);
        !f.blocks.iter().map(|b| to + *b as u64).chain(f.away.iter().map(|a| a.0)).any(|a| inside.contains(&a))
    }
}

/// The same for all functions of a document, by address, and for those they call. A 32-bit program
/// without names says of hardly any other where it begins.
fn functions(snap: &Snapshot, image: &Image, starts: &[u64]) -> Vec<Function> {
    let (mut code, mut read) = (None, vec![]);
    let mut all: BTreeMap<u64, Option<(u64, Function)>> = starts.iter().map(|s| (*s, None)).collect();
    let mut todo = starts.to_vec();
    while !todo.is_empty() {
        for start in todo {
            if !code.as_ref().is_some_and(|(at, b): &(u64, std::borrow::Cow<[u8]>)| start.checked_sub(*at).is_some_and(|d| d < b.len() as u64)) {
                code = section(snap, image, start);
            }
            let Some((at, b)) = &code else {
                all.insert(start, Some((start, Function { start, ..Default::default() })));
                continue;
            };
            let end = all.range(start + 1..).next().map_or(u64::MAX, |n| *n.0).min(start.saturating_add(REACH));
            let bits = bitness(image.arch);
            let f = function(b, *at, start, end, bits, &mut read);
            let called = f.to.iter().filter(|to| to.checked_sub(*at).is_some_and(|d| begins(b, d as usize)));
            let inside = |to: u64| all.range(..=to).next_back().and_then(|(s, f)| Some(to - s < f.as_ref()?.1.end as u64)) == Some(true);
            let jumps = f.away.iter().filter(|(to, always)| *always && !inside(*to) && leaves(b, *at, &f, *to, bits)).map(|(to, _)| to);
            for to in called.chain(jumps).copied().collect::<Vec<_>>() {
                all.entry(to).or_default();
            }
            all.insert(start, Some((end, f)));
        }
        // Those that are new, and those that turned out to end sooner.
        let next = all.keys().skip(1).copied().chain([u64::MAX]);
        todo = all.iter().zip(next).filter(|((_, f), next)| f.as_ref().is_none_or(|f| f.0 > *next)).map(|((s, _), _)| *s).collect();
    }
    all.into_values().flatten().map(|f| f.1).collect()
}

/// Documents that show code of the program and not of Windows, with what their addresses mean. Files
/// come first: they know more than the memory does.
fn of_program<'a>(app: &'a App, view: Option<&View>) -> Vec<(&'a Doc, Space<'a>)> {
    let memory = app.debug.memory_doc;
    let started = |d: &Doc| matches!((&app.debug.state.origin, &d.buffer.path), (Some(Origin::Launch(l)), Some(p)) if p.as_os_str().eq_ignore_ascii_case(l.program.as_os_str()));
    let here = |d: &Doc, s: &Space| match view.filter(|v| !v.modules.is_empty()) {
        Some(v) => *s == Space::Live || v.modules.iter().any(|m| s.is(m) && !seen::of_windows(&m.path)),
        // Nothing has been loaded yet.
        None => started(d),
    };
    let mut out: Vec<_> = app.docs.iter().filter_map(|d| Some((d, Space::of(d, memory)?))).filter(|(d, s)| here(d, s)).collect();
    out.sort_by_key(|(_, s)| *s == Space::Live);
    out
}

/// Read the functions of these documents where there are new ones, away from the window.
fn look_inside(app: &mut App, docs: &[u64], ctx: &Context) {
    let mut new = vec![];
    for d in app.docs.iter().filter(|d| docs.contains(&d.id)) {
        let known = app.debug.learn.plans.get(&d.id).is_some_and(|p| Arc::ptr_eq(&p.starts, &d.know.starts));
        if known || d.know.starts.is_empty() {
            continue;
        }
        let Some(image) = d.image.clone() else { continue };
        let plan = Plan { starts: d.know.starts.clone(), functions: Default::default() };
        let (snap, starts, out, wake) = (d.buffer.snapshot(), plan.starts.clone(), plan.functions.clone(), Doc::wake(ctx));
        std::thread::spawn(move || {
            _ = out.set(functions(&snap, &image, &starts));
            wake();
        });
        new.push((d.id, plan));
    }
    if !new.is_empty() {
        // Those of files that were closed are of no use any more.
        app.debug.learn.plans.retain(|id, _| app.docs.iter().any(|d| d.id == *id));
        app.debug.learn.plans.extend(new);
    }
}

/// What the list for the engine depends on, cheap enough for every frame.
fn sources(app: &App, v: &View) -> Vec<[u64; 4]> {
    let mut out: Vec<[u64; 4]> = vec![[v.modules.len() as u64, app.docs.get(app.active).map_or(0, |d| d.id), under_cursor(app, v).map_or(0, |r| r.start), 0]];
    for (d, _) in of_program(app, Some(v)) {
        let read = app.debug.learn.plans.get(&d.id).is_some_and(|p| p.functions.get().is_some());
        // Only the first call of a function adds anything, so what else was seen is not looked at here.
        let version = builds(d, &v.modules).filter_map(|(b, _)| app.debug.told.store.get(b)).map(|s| s.version).sum();
        out.push([d.id, d.know.starts.as_ptr() as u64, read as u64, version]);
    }
    out
}

/// Builds that a document shows code of, and where they begin in it.
pub(super) fn builds<'a>(d: &'a Doc, modules: &'a [Module]) -> impl Iterator<Item = (&'a Build, u64)> {
    let image = d.image.as_ref();
    let own = image.and_then(|i| Some((i.build.as_ref()?, i.base)));
    let loaded = modules.iter().filter(move |m| d.live.is_some() && own.is_none() && !seen::of_windows(&m.path)).filter_map(|m| Some((m.build.as_ref()?, m.base)));
    own.into_iter().chain(loaded)
}

/// The module that the cursor is in, as addresses of the active document.
fn under_cursor(app: &App, v: &View) -> Option<Range<u64>> {
    let d = app.docs.get(app.active)?;
    if Some(d.id) != app.debug.memory_doc {
        return Some(0..u64::MAX);
    }
    let m = v.module_at(d.va(d.view.cursor)?).filter(|m| !seen::of_windows(&m.path))?;
    Some(m.base..m.base + m.size)
}

/// What a document adds to the list for the engine. A library can have a hundred thousand functions,
/// and naming the places of them all takes longer than a frame may.
struct Part {
    image: Arc<Image>,
    home: Home,
    starts: Vec<Place>,
    /// Once they have been read.
    functions: Option<Arc<OnceLock<Vec<Function>>>>,
    /// Those that have run, sorted.
    ran: Vec<u64>,
    /// Offsets of what is no code yet.
    packed: Vec<Range<u64>>,
    /// The module under the cursor, if that is in here.
    cursor: Option<Range<u64>>,
}

/// What addresses of a document mean.
enum Home {
    /// Name of the module, and where the file wants to begin.
    File(String, u64),
    Memory(Arc<View>),
}

fn parts(app: &App) -> Vec<Part> {
    let view = app.debug.view().filter(|v| v.debugged());
    let cursor = view.as_ref().and_then(|v| under_cursor(app, v));
    let active = app.docs.get(app.active).map(|d| d.id);
    let part = |(d, space): (&Doc, Space)| {
        let image = d.image.clone()?;
        let home = match space {
            Space::File { base, .. } => match debug::place(space, base, view.as_deref())? {
                Place::Module(name, _) => Home::File(name, base),
                _ => return None,
            },
            Space::Live => Home::Memory(view.clone()?),
        };
        let functions = app.debug.learn.plans.get(&d.id).filter(|p| view.is_some() && Arc::ptr_eq(&p.starts, &d.know.starts)).map(|p| p.functions.clone());
        let seen = builds(d, view.as_ref().map_or(&[], |v| &v.modules)).filter_map(|(b, base)| Some((app.debug.told.store.get(b)?, base)));
        let mut ran: Vec<u64> = seen.flat_map(|(s, base)| s.marks.iter().filter(|(_, m)| m.start && m.ran != 0).map(move |(rva, _)| base.wrapping_add(*rva as u64))).collect();
        ran.sort_unstable();
        // The memory that is looked at instead may show this very file, which was read long before it.
        let shown = cursor.as_ref().zip(view.as_ref()).and_then(|(c, v)| v.module_at(c.start)).is_some_and(|m| space.is(m));
        let cursor = if shown { Some(0..u64::MAX) } else { cursor.clone().filter(|_| active == Some(d.id)) };
        let packed = d.model.iter().flat_map(|m| &m.regions).filter(|r| matches!(r.kind, RegionKind::Compressed | RegionKind::Encrypted)).map(|r| r.range.clone()).collect();
        Some(Part { starts: starts(&d.know, &image), image, home, functions, ran, packed, cursor })
    };
    of_program(app, view.as_deref()).into_iter().filter_map(part).collect()
}

/// What to learn from now on: certain starts, the blocks of functions that have run, and calls whose
/// target is only known when they are made in the module under the cursor.
fn what(round: u32, parts: &[Part]) -> Learn {
    let mut l = Learn { on: true, round, ..Default::default() };
    let mut files: Vec<&String> = vec![];
    for p in parts {
        // What the file of a module has told already is left out.
        let place = |va: u64| match &p.home {
            Home::File(name, base) => Some(Place::Module(name.clone(), va.checked_sub(*base)?)),
            Home::Memory(v) => Some(v.place(va)).filter(|p| !matches!(p, Place::Module(m, _) if files.contains(&m))),
        };
        let packed = |va: u64| !p.packed.is_empty() && p.image.va_to_offset(va).is_some_and(|at| p.packed.iter().any(|r| r.contains(&at)));
        let known = p.starts.iter().filter_map(|s| if let Place::Address(va) = s { Some(*va) } else { None });
        let called = p.functions.iter().filter_map(|f| f.get()).flatten().map(|f| f.start).filter(|va| p.starts.binary_search(&Place::Address(*va)).is_err());
        l.starts.extend(known.chain(called).filter(|va| !packed(*va)).filter_map(place));
        let (mut first, mut rest) = (vec![], vec![]);
        for f in p.functions.iter().filter_map(|f| f.get()).flatten() {
            let ran = p.ran.binary_search(&f.start).is_ok();
            if ran && !f.blocks.is_empty() {
                l.blocks.extend(place(f.start).map(|p| (p, f.blocks.clone())));
            }
            if p.cursor.as_ref().is_some_and(|c| c.contains(&f.start)) && !packed(f.start) {
                if ran { &mut first } else { &mut rest }.extend(f.calls.iter().map(|c| f.start + *c as u64));
            }
        }
        // Those of functions that have run already are the likeliest to be made.
        l.calls.extend(first.into_iter().chain(rest).take(CALLS).filter_map(place));
        if let Home::File(name, _) = &p.home {
            files.push(name);
        }
    }
    l
}

pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    match cmd {
        // It takes marks in the code, and nobody who only looks sets any.
        Cmd::Learn | Cmd::NewRound if app.debug.looks() => app.say(ctx, NEEDS, true),
        Cmd::Learn => {
            app.debug.learn.on ^= true;
            let on = app.debug.learn.on;
            // Remembered for the program, or for the open file when none runs.
            let running = app.debug.view().filter(|v| v.debugged()).map(|v| v.program.clone());
            let alive = running.is_some();
            if let Some(p) = running.or_else(|| app.doc()?.buffer.path.clone()) {
                app.edit_file(ctx, &p, |p| p.learn = on);
            }
            app.say(ctx, if on { "Learning while it runs. Programs that check their own bytes notice" } else { "No longer learning while it runs" }, false);
            if alive {
                begin(app, None);
                app.debug.learn.told_at = ctx.input(|i| i.time);
            }
        }
        Cmd::NewRound => {
            if !app.debug.learn.on || !app.debug.debugged() {
                app.say(ctx, "Rounds are for a program that is being learned from. Turn on Learn while it runs first", true);
                return true;
            }
            // One in which nothing ran is still waiting for what it is about.
            let n = app.debug.learn.round;
            if app.debug.told.store.ran_in(n) {
                begin(app, Some(format!("Round {}", n + 2)));
            }
            app.debug.learn.began = app.debug.view().filter(|v| v.stopped()).map(|v| v.stop);
            set_naming(ctx, Some(Naming { round: app.debug.learn.round, text: String::new(), open: false }));
            super::panels::symbols::show_new(ctx);
            app.act(ctx, Action::Reveal(Panel::Symbols.into()));
        }
        Cmd::Forget => {
            let build = app.doc().and_then(|d| {
                let own = d.image.as_ref()?.build.clone();
                own.or_else(|| app.debug.view()?.module_at(d.va(d.view.cursor)?)?.build.clone())
            });
            let Some(b) = build.filter(|b| app.debug.told.store.get(b).is_some()) else {
                app.say(ctx, "Nothing was seen of this file", false);
                return true;
            };
            app.debug.told.store.forget(&b);
            app.debug.told.journal.forget(&b);
            app.debug.changed.push(b);
            app.debug.learn.told = None;
            app.say(ctx, "Forgot what was seen of this file", false);
            // Marks that have gone off are put there again only for another round.
            if app.debug.learn.on && app.debug.debugged() {
                begin(app, Some(format!("Round {}", app.debug.learn.round + 2)));
            }
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::image::Section;

    /// What the compiler has put aside, and where that jumps back to, are not functions of their own. What
    /// is called last is.
    #[test]
    fn pieces_are_not_functions() {
        let mut code = vec![0xCC; 0x400];
        for (at, bytes) in [
            // je 0x1007; jmp 0x1100; call 0x1300; nops; and at 0x1010: nop; jmp 0x1380
            (0x000, &[0x74, 0x05, 0xE9, 0xF9, 0, 0, 0, 0xE8, 0xF4, 0x02, 0, 0, 0x90, 0x90, 0x90, 0x90, 0x90, 0xE9, 0x6A, 0x03, 0, 0][..]),
            // jmp 0x1010
            (0x100, &[0xE9, 0x0B, 0xFF, 0xFF, 0xFF]),
            (0x200, &[0xC3]),
            // Nothing but a way to 0x1200.
            (0x300, &[0xE9, 0xFB, 0xFE, 0xFF, 0xFF]),
            (0x380, &[0xC3]),
        ] {
            code[at..][..bytes.len()].copy_from_slice(bytes);
        }
        for arch in [Arch::X64, Arch::X86] {
            let section = Section { name: ".text".into(), offset: 0, size: 0x400, va: 0x1000, vsize: 0x400, read: true, write: false, exec: true };
            let image = Image::live(arch, 0x1000, None, vec![section], vec![]);
            let found = |starts: &[u64]| functions(&Snapshot::from_vec(code.clone()), &image, starts).iter().map(|f| f.start).collect::<Vec<_>>();
            assert_eq!(found(&[0x1000]), [0x1000, 0x1200, 0x1300, 0x1380]);
            // Unwind tables list pieces as well.
            assert_eq!(found(&[0x1000, 0x1100]), [0x1000, 0x1100, 0x1200, 0x1300, 0x1380]);
        }
    }
}
