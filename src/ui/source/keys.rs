//! Commands and keys in a text: steps by line, running to a line, definitions, moving and copying.
use super::{
    Of,
    boxes::Boxed,
    find,
    follow::{Goal, Page, Shape, Sheet, Shown, Stop},
    known::{self, Around, Scene},
    names::Words,
    points, short,
    text::Eye,
    values::{self, Card, Here},
};
use crate::{
    dbg::{Breakpoint, Command, Enter, Reason, Status, Then, View, moment::When},
    re::{
        source::{At, Code, Member, Text, ground, meant},
        types::Type,
    },
    ui::{
        app::App,
        commands::Cmd,
        debug::Space,
        doc::{Action, Doc},
        moment,
        panels::types,
        panes::View as Pane,
    },
};
use eframe::egui::{Context, Event, Key, Modifiers, Ui};
use std::{ops::Range, sync::Arc};

/// Which of the functions that are inlined at an instruction one stands in. Depths are levels
/// counted from the real function.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stands {
    /// Nothing says more than the instruction: before the calls that begin there.
    Fresh,
    /// An outer call is in the innermost of them.
    Call,
    At(usize),
    /// After a step that began this deep in the function that starts there.
    Over { depth: usize, function: u32 },
}

impl Stands {
    pub fn level(self, at: &At, function: u32) -> usize {
        let level = match self {
            Stands::Fresh => at.begins,
            Stands::Call => 0,
            Stands::At(depth) => at.levels.len().saturating_sub(depth),
            Stands::Over { depth, function: f } if f == function => at.over(depth),
            Stands::Over { .. } => at.begins,
        };
        level.min(at.levels.len() - 1)
    }
}

/// How the last step by line went.
#[derive(Clone, Copy)]
pub struct Step {
    thread: u32,
    /// The stop it began at.
    stop: u64,
    stands: Stands,
    /// It went into an inlined function, so the program did not move.
    inside: bool,
}

/// The call that is shown, as a place in a document.
pub(super) fn stop(app: &App, doc: &Doc) -> Option<Stop> {
    let m = app.debug.told.moment.as_ref()?;
    let v = &m.view;
    // A caller is at the instruction before the one it goes on with.
    let ip = if m.frame == 0 { v.ip()? } else { v.frames.get(m.frame)?.ip.wrapping_sub(1) };
    let va = Space::of(doc, app.debug.memory_doc)?.find(ip, v)?;
    let stands = if m.frame > 0 { Stands::Call } else { stands(app, v) };
    Some(Stop { when: m.when, stop: v.stop, thread: v.thread, frame: m.frame, va, stands })
}

fn stands(app: &App, v: &View) -> Stands {
    match app.source.step {
        Some(s) if s.thread == v.thread && s.inside && s.stop == v.stop => s.stands,
        Some(s) if s.thread == v.thread && !s.inside && s.stop + 1 == v.stop && v.status == Status::Stopped(Reason::Step) => s.stands,
        _ => Stands::Fresh,
    }
}

/// All that decides which line the program stands on: moment, stop, instruction, what is known, and
/// where among inlined functions.
pub(super) type For = (When, u64, u64, u64, Stands);

/// The instruction of the moment that is shown, with its line as the text has it. At the first
/// instruction of an inlined function that is the line of the call, until a step goes in.
pub(super) fn line(app: &mut App) -> Option<(u64, String)> {
    let m = app.debug.told.moment.as_ref()?;
    let (v, ip) = (&m.view, m.view.ip()?);
    let doc = app.docs.iter().find(|d| Some(d.id) == app.debug.memory_doc)?;
    let stands = stands(app, v);
    let key = (m.when, v.stop, ip, doc.lines.version, stands);
    if app.source.line.as_ref().is_none_or(|l| l.0 != key) {
        let (_, l, rva) = doc.lines.at(ip)?;
        let lines = &l.pdb.lines;
        let at = lines.at(rva)?;
        let level = &at.levels[stands.level(&at, lines.function(rva).map_or(rva, |f| f.1.start))];
        app.source.line = Some((key, short(&lines.source(level.file).path, level.line)));
    }
    app.source.line.as_ref().map(|l| (ip, l.1.clone()))
}

// ---------------------------------------------------------------- Steps

/// Where the program stands now, in a PDB.
struct Now {
    view: Arc<View>,
    /// All open PDBs, with modules where they are in the program.
    all: Vec<known::Of>,
    of: usize,
    rva: u32,
    at: At,
    function: u32,
    level: usize,
}

impl Now {
    fn new(app: &App) -> Option<Self> {
        // While an earlier stop is shown, every step only leads back.
        let view = app.debug.view().filter(|v| v.stopped() && app.debug.past.when == When::Now)?;
        let ip = view.ip()?;
        let memory = app.docs.iter().find(|d| Some(d.id) == app.debug.memory_doc);
        let all = match memory {
            Some(d) => d.lines.open(),
            None => app.docs.iter().flat_map(|d| {
                let base = Space::of(d, None).and_then(|s| view.modules.iter().find(|m| s.is(m))).map(|m| m.base);
                d.lines.open().into_iter().filter_map(move |o| Some(known::Of { base: base?, ..o }))
            }).collect(),
        };
        let (of, rva) = all.iter().enumerate().find_map(|(i, m)| Some((i, m.rva(ip)?)))?;
        let lines = &all[of].pdb.lines;
        let at = lines.at(rva)?;
        let function = lines.function(rva).map_or(rva, |f| f.1.start);
        let level = stands(app, &view).level(&at, function);
        Some(Self { view, all, of, rva, at, function, level })
    }

    fn live(&self, ranges: Vec<Range<u32>>) -> Vec<Range<u64>> {
        let base = self.all[self.of].base;
        ranges.into_iter().map(|r| base + r.start as u64..base + r.end as u64).collect()
    }

    /// Where a step into a call stops: in functions that have a text here, and from the user's own code
    /// only in more of that. `only` is the one that is meant, by where it stops.
    fn enter(&self, only: Option<u64>) -> Enter {
        let all = self.all.clone();
        let theirs = |m: &known::Of, file: u32| ground::whose(&m.pdb.lines.files()[file as usize]).is_some();
        let own = only.is_none() && !theirs(&self.all[self.of], self.at.levels[self.level].file);
        Enter(Arc::new(move |to| {
            let (m, rva) = all.iter().find_map(|m| Some((m, m.rva(to)?)))?;
            let first = m.pdb.lines.ready(rva)?;
            let va = m.base + first as u64;
            if only.is_some_and(|o| o != va) {
                return None;
            }
            let file = m.pdb.lines.at(first)?.levels.last()?.file;
            if own && theirs(m, file) {
                return None;
            }
            m.pdb.file(file).text()?;
            Some(va)
        }))
    }

    /// The function that a step into this line passes by, if none that it calls has a text. What the compiler calls
    /// for itself is not meant.
    fn without(&self) -> Option<String> {
        if self.level > 0 {
            return None;
        }
        let m = &self.all[self.of];
        let lines = &m.pdb.lines;
        let to = lines.calls(&lines.statement(self.rva, self.level, true));
        let has = |rva: u32| lines.ready(rva).and_then(|f| lines.at(f)).and_then(|at| at.levels.last().map(|l| m.pdb.file(l.file).text().is_some())).unwrap_or(false);
        if to.iter().any(|t| has(*t)) {
            return None;
        }
        to.iter().filter_map(|t| lines.function(*t)).map(|f| f.0).find(|n| !n.starts_with('_') && !n.contains("::_"))
    }

    fn run(self, app: &mut App, level: usize, into: Option<Enter>) -> bool {
        let ranges = self.live(self.all[self.of].pdb.lines.statement(self.rva, level, into.is_some()));
        if ranges.is_empty() {
            return false;
        }
        let depth = self.at.levels.len() - level;
        app.source.step = Some(Step { thread: self.view.thread, stop: self.view.stop, stands: Stands::Over { depth, function: self.function }, inside: false });
        app.send(Command::StepWithin { ranges, into });
        true
    }
}

/// The functions with a text that are called at the line where the program stands, each with the address
/// where a step into it stops: the user's own first, and otherwise in the order of the code.
pub(super) fn callees(app: &App, s: &Sheet, line: u32) -> Vec<(String, u64)> {
    let Some(now) = Now::new(app) else { return vec![] };
    let at = &now.at.levels[now.level];
    let m = &now.all[now.of];
    if !Arc::ptr_eq(&m.pdb.lines, &s.pdb.lines) || (at.file, at.line) != (s.file.id, line) {
        return vec![];
    }
    let mut out: Vec<(bool, String, u64)> = vec![];
    for to in m.pdb.lines.calls(&m.pdb.lines.statement(now.rva, now.level, true)) {
        if let Some(first) = m.pdb.lines.ready(to)
            && let Some(file) = m.pdb.lines.at(first).and_then(|at| at.levels.last().map(|l| m.pdb.file(l.file)))
            && file.text().is_some()
            && let Some((name, _)) = m.pdb.lines.function(first)
            && out.iter().all(|o| o.2 != m.base + first as u64)
        {
            out.push((ground::whose(&file.source.path).is_some(), name, m.base + first as u64));
        }
    }
    out.sort_by_key(|o| o.0);
    out.into_iter().map(|o| (o.1, o.2)).collect()
}

/// A step into one of `callees`.
pub(super) fn step_to(app: &mut App, to: u64) {
    if let Some(now) = Now::new(app) {
        let (level, enter) = (now.level, now.enter(Some(to)));
        now.run(app, level, Some(enter));
    }
}

pub(super) fn step(app: &mut App, ctx: &Context, into: bool) {
    let without = Now::new(app).filter(|_| into).and_then(|now| now.without());
    let done = Now::new(app).is_some_and(|now| {
        // The program is there already: one only goes from the line of the call to that of the function.
        if into && now.level > 0 {
            let stands = Stands::At(now.at.levels.len() - (now.level - 1));
            app.source.step = Some(Step { thread: now.view.thread, stop: now.view.stop, stands, inside: true });
            return true;
        }
        let (level, enter) = (now.level, into.then(|| now.enter(None)));
        now.run(app, level, enter)
    });
    if !done {
        app.send(if into { Command::StepInto } else { Command::StepOver });
    } else if let Some(name) = without {
        app.say(ctx, format!("There is no source for {name}, so this steps over it. In the disassembly F11 goes into it"), false);
    }
}

/// Out of a function that is inlined, which the engine knows nothing of.
fn step_out(app: &mut App) -> bool {
    Now::new(app).is_some_and(|now| {
        let level = now.level + 1;
        level < now.at.levels.len() && now.run(app, level, None)
    })
}

/// Go on so that a line which one pass meets several times stops once for each pass.
fn go_on(app: &mut App) -> bool {
    let Some(now) = Now::new(app) else { return false };
    let lines = &now.all[now.of].pdb.lines;
    let rest = now.at.levels.iter().flat_map(|l| lines.of(l.file, l.line)).find(|c| c.entries.contains(&now.rva)).map(|c| now.live(c.rest(now.rva)));
    let Some(ranges) = rest.filter(|r| !r.is_empty()) else { return false };
    leave(app, now.view.stop, ranges);
    true
}

fn leave(app: &mut App, stop: u64, ranges: Vec<Range<u64>>) {
    app.source.resume = Some((stop, ranges.clone()));
    app.send(Command::StepWithin { ranges, into: None });
}

/// Second half of `go_on` and of `run_to`.
pub(super) fn poll(app: &mut App) {
    let view = app.debug.view().filter(|v| v.debugged());
    if let Some(((stop, to), v)) = app.source.sought.take().zip(view) {
        if !v.stopped() || v.stop == stop {
            app.source.sought = Some((stop, to));
        } else {
            // It stopped, here or somewhere else, so nobody waits for the other places any more.
            for b in v.breakpoints.iter().filter(|b| b.spec.once && b.address.is_some_and(|a| to.contains(&a))) {
                app.send(Command::RemoveBreakpoint(b.id));
            }
        }
    }
    let Some((stop, ranges)) = app.source.resume.take() else { return };
    let Some(v) = app.debug.view().filter(|v| v.debugged()) else { return };
    if !v.stopped() || v.stop == stop {
        app.source.resume = Some((stop, ranges));
        return;
    }
    let inside = v.ip().is_some_and(|ip| ranges.iter().any(|r| r.contains(&ip)));
    match v.status {
        Status::Stopped(Reason::Step) => app.send(Command::Continue),
        // The breakpoint of another entry of the same line, in the same pass.
        Status::Stopped(Reason::Breakpoint(_)) if inside => leave(app, v.stop, ranges),
        _ => {}
    }
}

// ---------------------------------------------------------------- Lines

/// The next line with code, as breakpoints go there, and what it became.
pub(super) fn codes(s: &Sheet, line: u32) -> Option<(u32, Vec<Code>)> {
    let coded = &s.file.coded;
    let line = *coded.get(coded.partition_point(|l| *l < line))?;
    let all = s.pdb.lines.of(s.file.id, line);
    (!all.is_empty()).then_some((line, all))
}

fn entries(s: &Sheet, line: u32) -> Vec<u64> {
    let mut v: Vec<u64> = codes(s, line).into_iter().flat_map(|c| c.1).flat_map(|c| c.entries).map(|e| s.base + e as u64).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Addresses of the document as those of the program that runs.
pub(super) fn live(app: &App, all: &[u64]) -> Vec<u64> {
    let Some(d) = app.doc() else { return vec![] };
    let slide = app.debug.look().on(d).slide;
    all.iter().map(|a| a.wrapping_add(slide)).collect()
}

fn run_to(app: &mut App, ctx: &Context, s: &Sheet, line: u32) -> bool {
    let Some(view) = app.debug.view().filter(|v| v.stopped()) else { return false };
    if let Some(m) = &s.away {
        app.say(ctx, format!("{m} is not loaded in the program"), true);
        return true;
    }
    let to = live(app, &entries(s, line));
    match to[..] {
        [] => app.say(ctx, "There is no code from this line on", true),
        [one] => app.send(Command::RunTo(one)),
        _ => {
            // The line is in several places, and any of them will do. The user may stop at some anyway.
            let stops = |va: u64| view.breakpoints.iter().any(|b| b.address == Some(va) && b.spec.enabled && b.spec.trigger.runs() && b.spec.then == Then::Stop && b.spec.condition.is_empty());
            let new: Vec<u64> = to.into_iter().filter(|va| !stops(*va)).collect();
            for va in &new {
                app.send(Command::AddBreakpoint(Breakpoint { once: true, ..Breakpoint::at(view.place(*va)) }));
            }
            app.source.sought = Some((view.stop, new));
            app.send(Command::Continue);
        }
    }
    true
}

pub(super) fn go_on_here(app: &mut App, ctx: &Context, s: &Sheet, line: u32) -> bool {
    let Some(ip) = app.debug.view().filter(|v| v.stopped()).and_then(|v| v.ip()) else { return false };
    let function = live(app, &[s.base]).first().and_then(|base| s.pdb.lines.function(u32::try_from(ip.checked_sub(*base)?).ok()?));
    let here = |va: &&u64| function.as_ref().is_some_and(|f| f.1.contains(&((**va - s.base) as u32)));
    let all = entries(s, line);
    match all.iter().find(here).map(|va| live(app, &[*va])[0]) {
        Some(va) => moment::go_to(app, ctx, va),
        None => app.say(ctx, "The program can only go on in the function it is in", true),
    }
    true
}

/// The user is at this code now: the listing shows it and commands are about it, while grid and keyboard stay.
pub(super) fn point(doc: &mut Doc, place: &mut Option<u64>, va: u64) {
    if let Some(at) = doc.image.as_ref().and_then(|i| i.va_to_offset(va)) {
        doc.point(at);
        *place = Some(doc.newest().0);
    }
}

/// Where the code of a line begins, or that of the next line that has any.
pub(super) fn entry(s: &Sheet, line: u32) -> Option<u64> {
    entries(s, line).first().copied().filter(|_| s.away.is_none())
}

// ---------------------------------------------------------------- Commands

pub(super) fn does(app: &mut App, ctx: &Context, s: &mut Shown, cmd: Cmd) -> bool {
    match cmd {
        Cmd::Back | Cmd::Forward => {
            let now = ctx.input(|i| i.time);
            if let Some(d) = app.doc_mut() {
                s.revisit(cmd == Cmd::Forward, d, now);
            }
            return true;
        }
        Cmd::StepOut => return step_out(app),
        Cmd::DebugRun => return go_on(app),
        _ => {}
    }
    let Some(text) = s.page.text().cloned() else { return false };
    match cmd {
        Cmd::Copy => {
            ctx.copy_text(s.eye.copied(&text));
            app.say(ctx, if s.eye.selection().is_some() { "Text copied" } else { "Line copied" }, false);
            return true;
        }
        Cmd::SelectAll => {
            let end = text.count();
            (s.eye.anchor, s.eye.caret) = (Some((1, 0)), (end, text.line(end).len() as u32));
            return true;
        }
        Cmd::Definition | Cmd::Follow => {
            define(app, ctx, s, &text, cmd == Cmd::Follow);
            return true;
        }
        Cmd::Find => {
            find::open(&mut s.find, &s.eye, &text);
            return true;
        }
        Cmd::FindNext | Cmd::FindPrev if s.find.is_some() => {
            find::go_on(app, ctx, &s.find, &mut s.eye, &text, cmd == Cmd::FindNext);
            return true;
        }
        _ => {}
    }
    match s.page.clone() {
        Page::Sheet(sheet) => {
            let line = s.eye.caret.0;
            match cmd {
                Cmd::ToggleBreakpoint => points::toggle(app, ctx, &sheet, line),
                Cmd::RunToCursor => return run_to(app, ctx, &sheet, line),
                Cmd::GoOnHere => return go_on_here(app, ctx, &sheet, line),
                Cmd::CopyOffset => {
                    let Some(va) = entries(&sheet, line).first().copied() else { return false };
                    let out = app.doc().map(|d| super::copied(d, va)).unwrap_or_default();
                    ctx.copy_text(out);
                    app.say(ctx, "Virtual address copied", false);
                }
                // About an instruction, so that has to be the one at the cursor.
                Cmd::LogHere | Cmd::Condition | Cmd::Bookmark | Cmd::Explain | Cmd::AddNote => {
                    if let Some((d, va)) = app.doc_mut().zip(entry(&sheet, line)) {
                        point(d, &mut s.place, va);
                    }
                    return false;
                }
                // The function at the caret, or else the line itself.
                Cmd::FollowInTab | Cmd::FollowBeside => {
                    let to = meant_there(app, &sheet, &text, s.eye.caret).or_else(|| entry(&sheet, line));
                    match app.doc().and_then(|d| d.image.as_ref()?.va_to_offset(to?)) {
                        Some(at) => app.open_tab(at, cmd == Cmd::FollowBeside),
                        None => app.say(ctx, "There is no code here to open", true),
                    }
                }
                Cmd::Rename => match meant_there(app, &sheet, &text, s.eye.caret) {
                    Some(va) => app.act(ctx, Action::AskName(va)),
                    None if name_at(&text, s.eye.caret).is_some() => app.say(ctx, "What the source calls it stays. Put the caret on a function to give that another name here", false),
                    None => {
                        if let Some((d, va)) = app.doc_mut().zip(entry(&sheet, line)) {
                            point(d, &mut s.place, va);
                        }
                        return false;
                    }
                },
                Cmd::Xrefs => {
                    let of = meant_there(app, &sheet, &text, s.eye.caret).or_else(|| global_there(app, &sheet, &text, s.eye.caret));
                    match (of, name_at(&text, s.eye.caret)) {
                        (Some(va), _) => app.act(ctx, Action::FindRefs(va)),
                        // Of what lives in this function only, all places are in this text.
                        (None, Some(name)) => s.find = Some(find::Find { text: last(&name).into(), focus: false }),
                        (None, None) => {
                            if let Some((d, va)) = app.doc_mut().zip(entry(&sheet, line)) {
                                point(d, &mut s.place, va);
                            }
                            return false;
                        }
                    }
                }
                _ => return false,
            }
            true
        }
        Page::Shape(shape) => match cmd {
            // The name of a field is not the user's to change, but what it holds is.
            Cmd::Rename => {
                let typed = |d: &Doc| {
                    let m = member(&shape, &s.eye)?;
                    types::spell(d, &(m.ty.clone(), m.bits), shape.at? + m.offset as u64)
                };
                s.open = app.doc().and_then(typed).is_some();
                if s.open {
                    app.settings.source_values = true;
                    s.eye.again();
                } else {
                    app.say(ctx, "There is no value here that can be typed", true);
                }
                true
            }
            Cmd::NextSibling | Cmd::PrevSibling => sibling(app, ctx, s, &shape, cmd == Cmd::NextSibling),
            Cmd::CopyOffset => {
                let Some(m) = member(&shape, &s.eye) else { return false };
                let at = shape.at.map(|at| at + m.offset as u64);
                let out = app.doc().zip(at).and_then(|(d, at)| Some(super::copied(d, d.va(at)?))).unwrap_or_else(|| format!("{:X}", at.unwrap_or(m.offset as u64)));
                ctx.copy_text(out);
                app.say(ctx, if at.is_some() { "Address copied" } else { "Offset copied" }, false);
                true
            }
            _ => false,
        },
        Page::Plain(p) => match cmd {
            Cmd::ToggleBreakpoint => {
                points::toggle_plain(app, ctx, &p, s.eye.caret.0);
                true
            }
            _ => false,
        },
        Page::Nothing(_) => false,
    }
}

/// The file that a line includes, beside the text or else among those of the program.
fn included(app: &App, s: &Shown, text: &Text) -> Option<Goal> {
    let line = text.line(s.eye.caret.0).trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
    let end = match line.chars().next()? {
        '"' => '"',
        '<' => '>',
        _ => return None,
    };
    let name = &line[1..1 + line[1..].find(end)?];
    let tail = name.replace('/', "\\").to_lowercase();
    let known = match &s.page {
        Page::Sheet(s) => s.pdb.lines.files(),
        _ => &super::files(app.doc()?)[..],
    };
    let fits = |f: &&String| f.replace('/', "\\").to_lowercase().strip_suffix(&tail).is_some_and(|rest| rest.ends_with('\\'));
    let file = known.iter().find(fits).cloned().or_else(|| Some(text.path()?.parent()?.join(name).to_str()?.to_string()).filter(|_| end == '"'))?;
    Some(Goal::Line { file, line: 1 })
}

/// The field at the caret, or the first of its line.
pub(super) fn member<'a>(s: &'a Shape, eye: &Eye) -> Option<&'a Member> {
    s.def.under(eye.caret.0, eye.caret.1).or_else(|| s.def.on(eye.caret.0).next())
}

/// The next element of the array that the instance is in.
fn sibling(app: &mut App, ctx: &Context, s: &mut Shown, shape: &Shape, next: bool) -> bool {
    let Some((row, at)) = shape.row.zip(shape.at) else { return false };
    let nth = if next { row.nth + 1 } else { row.nth.wrapping_sub(1) };
    if nth >= row.count {
        app.say(ctx, if next { "This is the last one" } else { "This is the first one" }, false);
        return true;
    }
    let field = app.doc().map_or(0, |d| d.newest().0.checked_sub(at).filter(|d| *d < row.each).unwrap_or(0));
    let to = row.start + nth * row.each;
    app.act(ctx, Action::Goto(to + field));
    let path = app.doc().and_then(|d| crate::re::types::read::place(&d.know.types, &Type::Named(shape.ty.as_str().into()), to, to + field)).filter(|_| field > 0).map(|p| p.path);
    s.place = app.doc().map(|d| d.newest().0);
    s.turn(Goal::Of(Of::Field { ty: shape.ty.clone(), path: path.unwrap_or_default(), at: to }));
    true
}

// ---------------------------------------------------------------- Definitions

/// Go to what the name at the caret means. `follow` takes the bytes along to where a pointer leads.
fn define(app: &mut App, ctx: &Context, s: &mut Shown, text: &Text, follow: bool) {
    let Some(d) = app.doc() else { return };
    if let Some(goal) = included(app, s, text) {
        s.go(goal);
        return;
    }
    let (line, col) = s.eye.caret;
    let word = text.name(line, col).or_else(|| text.name(line, col.saturating_sub(1)));
    // Where it leads: a type, and an offset in the document if one of it is known.
    let mut to: Option<(String, Option<u64>)> = None;
    match &s.page {
        Page::Shape(shape) => {
            let member = shape.def.under(line, col).or_else(|| if word.is_none() || follow { shape.def.on(line).next() } else { None });
            if let Some(m) = member {
                let card = values::about(d, shape, m);
                let inner = || Some((values::shape(&m.ty)?, shape.at.filter(|_| matches!(m.ty, Type::Named(_) | Type::Array(..))).map(|at| at + m.offset as u64)));
                to = card.to.and_then(|(at, ty)| Some((values::shape(&ty)?, Some(at)))).or_else(inner);
            } else if let Some((_, name)) = &word {
                to = meant(&d.know.types, &shape.ty, name).map(|t| (t.name.to_string(), None));
            }
        }
        Page::Sheet(sheet) => {
            let Some((_, name)) = &word else { return };
            let own = function_at(sheet, line).and_then(|c| {
                let rva = c.entries[0];
                Around::new(Arc::new(Scene::new(&sheet.pdb.lines, rva)?), c.function, rva, line)
            });
            let card = card(app, d, sheet, line, name, own.as_ref());
            let offset = |va: u64| d.live.as_ref()?.layout.offset(va);
            to = card.and_then(|c| match &c.to {
                Some((va, ty)) => Some((values::shape(ty)?, offset(*va))),
                None => Some((c.shape.clone()?, c.at.and_then(offset))),
            });
            if to.is_none() {
                let around = around(sheet, line);
                to = meant(&d.know.types, &around, name).map(|t| (t.name.to_string(), None));
            }
            if to.is_none()
                && let Some(va) = function(d, sheet, line, name)
            {
                let at = d.image.as_ref().and_then(|i| i.va_to_offset(va));
                // Where there is no text for it, this one stays and the listing shows the function.
                let known = super::has_text(d, va);
                let what = last(name).to_string();
                let left = known && s.go(Goal::Of(Of::Insn(va)));
                if let Some((d, at)) = app.doc_mut().zip(at) {
                    d.read_at(at);
                    s.along(d, left);
                }
                if !known {
                    match app.doc().and_then(|d| super::wanted(d, va)) {
                        Some(file) => super::missing(app, ctx, &file),
                        None => app.say(ctx, format!("There is no source for {what}, so this is its code"), false),
                    }
                    if !app.panes.is_open(Pane::Pseudo) || app.panes.is_open(Pane::Disassembly) {
                        app.act(ctx, Action::Reveal(Pane::Disassembly));
                    }
                }
                return;
            }
        }
        Page::Plain(_) => {}
        Page::Nothing(_) => return,
    }
    let Some((ty, at)) = to else {
        let what = word.map_or("this".into(), |w| w.1);
        return app.say(ctx, format!("No definition is known for {what}"), false);
    };
    let left = s.go(Goal::Of(match at {
        Some(at) => Of::Field { ty, path: String::new(), at },
        None => Of::Type(ty),
    }));
    if let Some(at) = at.filter(|_| follow) {
        app.act(ctx, Action::Goto(at));
        if let Some(d) = app.doc() {
            s.along(d, left);
        }
    }
}

/// The name of the function that a line of a text belongs to, or nothing.
fn around(s: &Sheet, line: u32) -> String {
    function_at(s, line).map_or(String::new(), |c| c.function)
}

fn function_at(s: &Sheet, line: u32) -> Option<Code> {
    codes(s, line)?.1.into_iter().next()
}

/// The part of a name that says which one it is: `area` of `it->shape.area`.
fn last(name: &str) -> &str {
    name.rsplit([':', '.', '>']).next().unwrap_or(name)
}

fn name_at(text: &Text, (line, col): (u32, u32)) -> Option<String> {
    text.name(line, col).or_else(|| text.name(line, col.checked_sub(1)?)).map(|n| n.1)
}

/// The function that the name at the caret means.
fn meant_there(app: &App, s: &Sheet, text: &Text, caret: (u32, u32)) -> Option<u64> {
    function(app.doc()?, s, caret.0, &name_at(text, caret)?)
}

/// The same for a variable that has its place in the program.
fn global_there(app: &App, s: &Sheet, text: &Text, caret: (u32, u32)) -> Option<u64> {
    let d = app.doc()?;
    let at = card(app, d, s, caret.0, &name_at(text, caret)?, None)?.at?;
    d.image.as_ref()?.section_of(at).map(|_| at)
}

/// The function that a name means on a line. Many classes have one of the same name, so what the code of the line
/// calls says it first, then the class whose function the line is in, and only then any function that is called so.
fn function(d: &Doc, s: &Sheet, line: u32, name: &str) -> Option<u64> {
    let image = d.image.as_ref()?;
    let (word, through) = (last(name), name.contains(['.', '>']));
    // Without what it is called on, which is a variable and no part of the name.
    let whole = if through { word } else { name };
    let ends = |s: &str| s == whole || s.strip_suffix(whole).is_some_and(|s| s.ends_with("::"));
    let known = |s: &&crate::re::image::Symbol| image.section_of(s.va).is_some_and(|s| s.exec);
    if let Some((_, all)) = codes(s, line).filter(|c| c.0 == line && s.away.is_none()) {
        let ranges: Vec<Range<u32>> = all.into_iter().flat_map(|c| c.ranges).collect();
        let lines = &s.pdb.lines;
        if let Some(rva) = lines.calls(&ranges).into_iter().find(|rva| lines.function(*rva).is_some_and(|(n, r)| r.start == *rva && ends(&n))) {
            return Some(s.base + rva as u64);
        }
    }
    let around = around(s, line);
    if let Some((class, _)) = around.rsplit_once("::").filter(|_| !through || name.starts_with("this")) {
        let own = format!("{class}::{word}");
        if let Some(y) = image.symbols.iter().filter(known).find(|y| y.name == own) {
            return Some(y.va);
        }
    }
    let mut all = image.symbols.iter().filter(known).filter(|y| ends(&y.name));
    let first = all.next()?;
    // Of several nobody can say which one is meant by what it is called on.
    (!through || all.all(|y| y.va == first.va)).then_some(first.va)
}

/// What a name in a line of code holds, in the call that is shown. `own` is the function of that line,
/// whose variables hide others of the same name.
pub(super) fn card(app: &App, d: &Doc, s: &Sheet, line: u32, name: &str, own: Option<&Around>) -> Option<Card> {
    let variable = || {
        let m = app.debug.told.moment.as_ref()?;
        let stop = stop(app, d)?;
        let (_, l, rva) = d.lines.at(stop.va)?;
        let scene = l.scenes.peek(&rva)?;
        let level = scene.at.levels.iter().zip(&scene.spans).position(|(l, span)| l.file == s.file.id && span.contains(&line))?;
        let slide = app.debug.look().on(d).slide;
        Here { doc: d, m, base: s.base.wrapping_add(slide), slide, lines: &s.pdb.lines, scene, rva, level }.card(name)
    };
    let runs = app.debug.view().is_some_and(|v| v.alive());
    let resting = || values::resting(d, &s.pdb.lines, own?, s.base, name, runs);
    let global = || {
        // Any code of the file tells whose variables it means.
        let code = function_at(s, line);
        let (rva, function) = own.map_or_else(|| (code.as_ref().map_or(u32::MAX, |c| c.entries[0]), ""), |o| (o.rva, &*o.scene.at.levels[o.level].function));
        values::global(&Words { doc: d, types: &d.know.types, lines: &s.pdb.lines, vars: &[], rva, level: 0, function }, s.base, name)
    };
    variable().or_else(resting).or_else(global)
}

// ---------------------------------------------------------------- The keyboard

/// Move the caret by the keys that were pressed.
/// `boxed` is where the lines are if they are not below each other.
pub(super) fn moves(ui: &mut Ui, text: &Text, eye: &mut Eye, boxed: Option<&Boxed>, actions: &mut Vec<Action>) {
    for e in ui.input(|i| i.events.clone()) {
        match e {
            Event::Copy => actions.push(Action::Run(Cmd::Copy)),
            Event::Key { key: Key::Space, pressed: true, modifiers: Modifiers::NONE, .. } => eye.peek = !eye.peek,
            Event::Key { key, pressed: true, modifiers: m, .. } if !m.alt => {
                let (line, col) = eye.caret;
                let end = |n: u32| text.line(n).len() as u32;
                let last = text.count().max(1);
                let to = match key {
                    // Between two boxes there is a line that nobody sees.
                    Key::ArrowLeft | Key::ArrowRight if boxed.is_some() && !m.command => {
                        let to = sideways(text, eye.caret, key == Key::ArrowRight, false);
                        if boxed.is_some_and(|b| b.around(line).contains(&to.0)) { to } else { eye.caret }
                    }
                    Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight | Key::PageUp | Key::PageDown if let Some(b) = boxed => match b.walk(text, eye.caret, key, m.command) {
                        Some(to) => to,
                        None => continue,
                    },
                    Key::Home | Key::End if m.command && let Some(b) = boxed => match b.walk(text, eye.caret, key, true) {
                        Some(to) => to,
                        None => continue,
                    },
                    Key::ArrowUp if line > 1 => (line - 1, col.min(end(line - 1))),
                    Key::ArrowDown if line < last => (line + 1, col.min(end(line + 1))),
                    Key::PageUp => (line.saturating_sub(eye.rows).max(1), 0),
                    Key::PageDown => ((line + eye.rows).min(last), 0),
                    Key::Home if m.command => (1, 0),
                    Key::End if m.command => (last, end(last)),
                    Key::Home => {
                        let first = (end(line) as usize - text.line(line).trim_start().len()) as u32;
                        (line, if col == first { 0 } else { first })
                    }
                    Key::End => (line, end(line)),
                    Key::ArrowLeft | Key::ArrowRight => sideways(text, eye.caret, key == Key::ArrowRight, m.command),
                    Key::Escape => {
                        (eye.anchor, eye.peek) = (None, false);
                        continue;
                    }
                    _ => continue,
                };
                eye.step(to, m.shift);
                if let Some(b) = boxed {
                    b.hold(eye);
                }
            }
            _ => {}
        }
    }
}

/// The next character, or with `words` the next place where another part begins.
fn sideways(text: &Text, (line, col): (u32, u32), right: bool, words: bool) -> (u32, u32) {
    let s = text.line(line);
    let col = s.floor_char_boundary(col as usize);
    let begins = |i: usize| text.inks(line).iter().any(|(r, _)| r.start == i);
    let mut places = s.char_indices().map(|c| c.0).chain([s.len()]).filter(|i| !words || begins(*i) || *i == 0 || *i == s.len());
    let to = if right { places.find(|i| *i > col) } else { places.filter(|i| *i < col).last() };
    match to {
        Some(i) => (line, i as u32),
        None if right && line < text.count() => (line + 1, 0),
        None if !right && line > 1 => (line - 1, text.line(line - 1).len() as u32),
        None => (line, col as u32),
    }
}

/// Such as `main.cpp:42`, for a level of a sheet.
pub(super) fn level_name(s: &Sheet, level: usize) -> String {
    let l = &s.levels[level];
    short(&s.pdb.lines.files()[l.file as usize], l.line)
}
