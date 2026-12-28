//! The app's side of a debugging session: the document showing the program's memory,
//! following the program from stop to stop, and corrections shared with the files.
use super::{
    app::App,
    change,
    chrome::Offer,
    classes::{self, Home, commit::Touched},
    commands::{Cmd, NEEDS},
    debug::{self, Origin, Space},
    dialogs::Dialog,
    doc::{Action, Doc, Point, Wait},
    dock,
    learn, live,
    look::Look,
    palette::Prompt,
    shape_ui, source,
    widgets::plural,
};
use crate::{
    core::ask::{Ask, Func, Mistake, Named, Scope, Template, Value},
    dbg::{Access, Breakpoint, Command, Entry, Launch, Lowered, Module, Place, Session, Status, Then, Trigger, View, What, exports::{self, Exports}, moment::When},
    re::{
        call::{self, Conv},
        disasm::Flow,
        eval::{self, Goes, Naming},
        evidence::{self, Evidence},
        image::{Arch, Image, SymbolKind, is_library, qualified},
        know::Project,
        links,
        sym::Options,
        types::{self, Type, Types, read},
    },
};
use eframe::egui::Context;
use std::{borrow::Cow, cell::{Cell, RefCell}, collections::{BTreeMap, HashMap}, ops::Range, path::{Path, PathBuf}, rc::Rc, sync::Arc};

/// What the app remembers about the program being debugged.
#[derive(Default)]
pub struct Program {
    /// Whether its memory was shown already. A closed tab comes back only when asked for.
    shown: bool,
    /// Stop, thread and instruction that were followed last.
    pub(super) seen: Option<(u64, u32, u64)>,
    /// The debugger has just come to a program that was looked at, which nobody wants to be taken away from.
    joined: bool,
    /// Document to return to when the program ends.
    home: Option<u64>,
    /// The file that was in front until the program went to where that has nothing, such as into a library of Windows.
    pub(super) left: Option<u64>,
    /// Tabs of the last program that went on in its file, and go back to its memory with the next one.
    pub(super) pins: Vec<u64>,
    /// The bookmarks in its memory as the files know them.
    marks: Vec<super::doc::Bookmark>,
    /// What was loaded while it ran. The program of the end has nothing any more.
    modules: Arc<[Module]>,
    /// Files that were saved under another path while it ran. Its breakpoints get their names once it has ended.
    renamed: Vec<Renamed>,
    /// The user has changed the program, and whether that was said already.
    changed: (bool, bool),
    pub edits: change::Edits,
    /// Why something that was asked for was not done. Said at the end of the frame, since not everybody who
    /// sends a command can say anything.
    pub(super) refused: Option<&'static str>,
    /// Commands sent to a stand-in for a session, for tests to look at.
    pub sent: Vec<Command>,
}

/// A file that is another one now, with its breakpoints.
#[derive(Clone)]
pub(super) struct Renamed {
    pub from: Option<PathBuf>,
    pub to: PathBuf,
    /// What it was called, which is what places in it go by.
    pub name: String,
}

/// Why nothing can be changed in some programs that are looked at.
pub(super) const READONLY: &str = "Windows does not let hexed write there";

pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Whether nothing can stop at a place because its program is only looked at. The user hears so, and what is
/// kept for later stays as it is.
pub(super) fn out_of_reach<'a>(app: &mut App, mut places: impl Iterator<Item = &'a Place>) -> bool {
    let no = app.debug.view().is_some_and(|v| places.any(|p| v.only_looks_at(p)));
    if no {
        app.program.refused = Some(NEEDS);
    }
    no
}

/// Commands about where the program stops, and how it goes on from there.
pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    match cmd {
        Cmd::ToggleBreakpoint => {
            let Some(d) = app.doc() else { return true };
            let r = d.focus();
            let Some((place, trigger, say)) = stop_here(d, &app.debug.look(), r.clone()) else {
                app.no_place(ctx);
                return true;
            };
            let there = there(app, d, r);
            if out_of_reach(app, [&place].into_iter()) {
                return true;
            }
            if there.is_empty() {
                if trigger != Trigger::Execute {
                    if put(app, vec![Breakpoint { trigger, ..Breakpoint::at(place) }]) {
                        app.say(ctx, say, false);
                    }
                    return true;
                }
                // One that is set by name is not where the cursor is, but at the function.
                let had = app.debug.breakpoints.len();
                let c = app.debug.toggle(place, trigger);
                let gone = matches!(c, Some(Command::RemoveBreakpoint(_))) || app.debug.breakpoints.len() < had;
                if let Some(c) = c {
                    app.send(c);
                }
                if !say.is_empty() {
                    app.say(ctx, if gone { say.replacen("Stops", "No longer stops", 1) } else { say }, false);
                }
                return true;
            }
            if there.iter().any(|(_, b)| !b.trigger.runs()) {
                app.say(ctx, "No longer stops at these bytes", false);
            }
            for (id, b) in there {
                match id {
                    Some(id) => app.send(Command::RemoveBreakpoint(id)),
                    None => app.debug.breakpoints.retain(|x| *x != b),
                }
            }
        }
        Cmd::BreakOnWrite | Cmd::BreakOnUse => {
            let write = cmd == Cmd::BreakOnWrite;
            let found = app.doc().and_then(|d| {
                let (r, name) = extent(d, d.focus());
                let len = r.end - r.start;
                Some((place_at(d, &app.debug.look(), r.start)?, watch(write, d.va(r.start)?, len), watching(len, &name, write)))
            });
            let Some((place, trigger, say)) = found else {
                app.no_place(ctx);
                return true;
            };
            if put(app, vec![Breakpoint { trigger, ..Breakpoint::at(place) }]) {
                app.say(ctx, say, false);
            }
        }
        Cmd::SamePlace => same_place(app, ctx),
        Cmd::StopAtThrow => stop_at(app, ctx, Trigger::Throw(0), "Stops at every exception"),
        Cmd::StopAtLoad => stop_at(app, ctx, Trigger::Load, "Stops when a module loads"),
        Cmd::StopAtThread => stop_at(app, ctx, Trigger::Thread, "Stops when a thread starts"),
        Cmd::StopAtText => stop_at(app, ctx, Trigger::Say, "Stops when the program prints a text"),
        Cmd::LogHere | Cmd::Condition => {
            let Some(d) = app.doc() else { return true };
            let r = d.focus();
            let Some((place, trigger, _)) = stop_here(d, &app.debug.look(), r.clone()) else {
                app.no_place(ctx);
                return true;
            };
            // A large watch is several breakpoints.
            let mut all = there(app, d, r);
            if out_of_reach(app, [&place].into_iter()) {
                return true;
            }
            if all.is_empty() {
                all.push((None, Breakpoint { trigger, ..Breakpoint::at(place) }));
            }
            app.palette.prompt(if cmd == Cmd::LogHere {
                all.iter_mut().for_each(|b| b.1.then = Then::Log);
                Prompt::Log(all)
            } else {
                Prompt::Condition(all)
            });
        }
        Cmd::StopAtAll | Cmd::LogAll => {
            let Some(d) = app.doc() else { return true };
            let look = app.debug.look();
            let refs = d.search.refs.iter().flat_map(|r| &r.1).filter(|x| x.code);
            let places: Vec<_> = refs.filter_map(|x| Some((place_at(d, &look, x.offset)?, Trigger::Execute))).collect();
            if places.is_empty() {
                app.say(ctx, "Find the references to something first", true);
                return true;
            }
            if out_of_reach(app, places.iter().map(|p| &p.0)) {
                return true;
            }
            let n = plural(places.len() as u64, "place", "places");
            act(app, ctx, Action::Stop { places, then: if cmd == Cmd::LogAll { Then::Log } else { Then::Stop } });
            app.say(ctx, if cmd == Cmd::LogAll { format!("Logs at {n}") } else { format!("Stops at {n}") }, false);
        }
        Cmd::FlipBranch => flip(app, ctx),
        Cmd::Skip => skip(app),
        _ => return false,
    }
    true
}

/// From a place in a file to where the program has it, or from there to the file.
fn same_place(app: &mut App, ctx: &Context) {
    let Some((d, view)) = app.doc().zip(app.debug.view()) else { return };
    let Some(va) = d.va(d.focus().start) else { return app.say(ctx, "This needs an address inside a program", true) };
    if d.live.is_none() {
        let space = Space::of(d, None);
        let there = space.as_ref().and_then(|s| view.modules.iter().find(|m| s.is(m))).zip(d.image.as_ref()).map(|(m, i)| m.base.wrapping_add(va.wrapping_sub(i.base)));
        return match there {
            Some(va) => app.goto_address(ctx, va),
            None if space.is_some_and(|s| s.replaced(&view)) => app.say(ctx, "The program runs another build of this file", true),
            None => app.say(ctx, "The program has not loaded this file", true),
        };
    }
    let Some(m) = view.module_at(va) else { return app.say(ctx, "This memory belongs to no file", true) };
    let is = |d: &Doc| d.buffer.path.is_some() && Space::of(d, app.debug.memory_doc).is_some_and(|s| s.is(m));
    match app.docs.iter().position(is) {
        Some(i) => match in_file(&app.docs[i], va, &view.modules) {
            Some(at) => {
                app.active = i;
                app.docs[i].jump(at..at + 1, false, ctx.input(|i| i.time));
            }
            None => app.say(ctx, "The file has no bytes for this place. It is only there while the program runs", true),
        },
        None => app.offer(ctx, format!("{} is not open", m.name), Some(Offer { label: "Open it", actions: vec![Action::Open(m.path.clone())] })),
    }
}

/// Where a file has the bytes that a program has at an address, if one of these modules was loaded from it.
fn in_file(d: &Doc, va: u64, modules: &[Module]) -> Option<u64> {
    let space = Space::of(d, None)?;
    let m = modules.iter().find(|m| space.is(m) && (m.base..m.base + m.size).contains(&va))?;
    let i = d.image.as_ref()?;
    i.va_to_offset(i.base.wrapping_add(va - m.base))
}

/// Stop when something happens, wherever that is. Without a program this is kept for its next start.
fn stop_at(app: &mut App, ctx: &Context, trigger: Trigger, say: &str) {
    let b = Breakpoint { trigger, ..Breakpoint::at(Place::Anywhere) };
    if out_of_reach(app, [&b.place].into_iter()) {
        return;
    }
    let runs = |d: &Doc| d.live.is_none() && d.buffer.path.is_some() && debug::can_run(&d.buffer.view().slice(0..d.len().min(1 << 16))).is_ok();
    if !app.debug.debugged() && !app.doc().is_some_and(runs) {
        return app.say(ctx, "Open a program first", true);
    }
    // One with a condition or a filter stops at some of them only, so it does not stand for this one.
    let all = |x: &Breakpoint| x.place == b.place && x.trigger == trigger && x.condition.is_empty() && x.filter.is_empty();
    match Set::of(app).by.into_values().flatten().find(|x| all(&x.1)) {
        Some((_, x)) if x.enabled && x.then == Then::Stop && !x.once => {}
        Some((n, x)) => exchange(app, n, Breakpoint { then: Then::Stop, enabled: true, once: false, ..x }),
        None => {
            if let Some(c) = app.debug.add(b) {
                app.send(c);
            }
        }
    }
    app.say(ctx, say, false);
}

pub fn act(app: &mut App, ctx: &Context, action: Action) {
    match action {
        Action::GotoSpot(at, when) => {
            if let Some(w) = when {
                app.act(ctx, Action::Look(w));
            }
            let va = at.address(&app.debug.told.journal.modules);
            app.act(ctx, Action::GotoAddress(va));
        }
        Action::Stop { places, then } => {
            put(app, places.into_iter().map(|(place, trigger)| Breakpoint { trigger, then, ..Breakpoint::at(place) }).collect());
        }
        Action::SetPoint(id, was, b) => {
            if out_of_reach(app, [&b.place].into_iter()) {
                return;
            }
            // Without a debugger they have no numbers. Events have no place to tell them apart by, so the one that
            // this is about is looked for first.
            let n = match app.debug.view().filter(|v| v.debugged()).zip(id) {
                Some((v, id)) => v.breakpoints.iter().find(|x| x.id == id).map(|x| x.id as usize),
                None => was.and_then(|was| number(app, &was)).or_else(|| Set::of(app).find(&b).map(|x| x.0)),
            };
            match n {
                Some(n) => exchange(app, n, b),
                None => _ = put(app, vec![b]),
            }
        }
        // Nothing of the program is touched by it, so this is possible while one is only looked at.
        Action::Waiting(b, what) => {
            let Some(i) = number(app, &b).filter(|_| !app.debug.debugged()) else { return };
            match what {
                Wait::Turn => app.debug.breakpoints[i].enabled ^= true,
                Wait::Remove => _ = app.debug.breakpoints.remove(i),
                Wait::Condition => app.palette.prompt(Prompt::Condition(vec![(None, b)])),
            }
        }
        Action::SetProto(va, text) => {
            let Some(d) = app.doc() else { return };
            match call::parse(&text, &d.know.types, d.arch().0.ptr_size() as u32 * 8) {
                Err(e) if !text.is_empty() => app.say(ctx, e, true),
                _ => app.correct(ctx, Action::SetProto(va, text)),
            }
        }
        Action::KeepNote(va, text) => {
            if let Some(at) = app.doc().and_then(|d| d.image.as_ref()?.va_to_offset(va)) {
                app.correct(ctx, Action::Note(at, text));
            }
        }
        a => app.correct(ctx, a),
    }
}

// ---------------------------------------------------------------- Where to stop

/// What "stop here" means for what is selected: where, on what, and what to tell the user, which may
/// be nothing. `None` where there is no address.
pub fn stop_here(doc: &Doc, look: &Look, selected: Range<u64>) -> Option<(Place, Trigger, String)> {
    let image = doc.image.as_ref()?;
    let va = doc.va(selected.start)?;
    // A slot of the import table means the function it leads to.
    if let Some(s) = image.name_at(va).and_then(|_| image.symbols.iter().find(|s| s.va == va && s.kind == SymbolKind::Import)) {
        return Some((imported(doc, look, selected.start).unwrap_or_else(|| export(&s.detail, s.raw.as_deref().unwrap_or(&s.name))), Trigger::Execute, format!("Stops at {}", s.name)));
    }
    let section = image.section_at(selected.start);
    if section.is_none_or(|s| s.exec) {
        // In the middle of an instruction it would only break that.
        let at = doc.insn_at(selected.start).map_or(selected.start, |i| i.offset);
        return Some((place_at(doc, look, at)?, Trigger::Execute, String::new()));
    }
    let (r, name) = extent(doc, selected);
    let (write, len) = (section.is_some_and(|s| s.write), r.end - r.start);
    Some((place_at(doc, look, r.start)?, watch(write, doc.va(r.start)?, len), watching(len, &name, write)))
}

/// Where an import of the running program leads: loaders and forwarders decide that, not the name.
fn imported(doc: &Doc, look: &Look, at: u64) -> Option<Place> {
    let (view, image) = (look.now.filter(|v| v.alive() && doc.live.is_some())?, doc.image.as_ref()?);
    let mut b = [0; 8];
    let slot = doc.buffer.view().slice(at..at + view.arch.ptr_size() as u64);
    b[..slot.len()].copy_from_slice(&slot);
    let to = u64::from_le_bytes(b);
    view.module_at(to)?;
    named_function(image.symbols.iter().filter(|s| s.va == to), view, to).or_else(|| Some(view.place(to)))
}

/// A function of a library by its name, which is what stays when Windows is updated.
fn named_function<'a>(mut at: impl Iterator<Item = &'a crate::re::image::Symbol>, view: &View, va: u64) -> Option<Place> {
    let m = view.modules.iter().skip(1).find(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size))?;
    at.find(|s| s.kind == SymbolKind::Export).map(|s| export(&m.name, s.raw.as_deref().unwrap_or(&s.name)))
}

/// The import that leads to a function which is stopped at by its name.
pub(super) fn slot(image: &Image, place: &Place) -> Option<u64> {
    let leads = |s: &&crate::re::image::Symbol| s.kind == SymbolKind::Import && export(&s.detail, s.raw.as_deref().unwrap_or(&s.name)) == *place;
    image.symbols.iter().find(leads).map(|s| s.va)
}

fn export(module: &str, name: &str) -> Place {
    Place::Export(module.to_lowercase(), name.into())
}

/// The place at an offset of the document, as it is found again in the next run.
pub(super) fn place_at(doc: &Doc, look: &Look, at: u64) -> Option<Place> {
    let space = Space::of(doc, doc.live.as_ref().map(|_| doc.id))?;
    let view = look.now.filter(|v| v.alive());
    let va = doc.va(at)?;
    let named = || {
        let image = doc.image.as_ref().filter(|i| i.name_at(va).is_some())?;
        named_function(image.symbols.iter().filter(|s| s.va == va), view?, va)
    };
    if doc.live.is_some() && let Some(p) = named() {
        return Some(p);
    }
    debug::place(space, va, view.map(|v| &**v))
}

/// The value that is selected or that the cursor is on, and what it is called.
pub(super) fn extent(doc: &Doc, selected: Range<u64>) -> (Range<u64>, String) {
    let at = selected.start;
    let several = selected.end > at + 1;
    let call = |at: u64| doc.va(at).map_or(format!("{at:X}"), |va| doc.image.as_ref().and_then(|i| i.locate(va)).unwrap_or(format!("{va:X}")));
    if let Some(m) = doc.know.marks.innermost(at)
        && let Some(p) = read::place(&doc.know.types, &m.ty, m.range.start, at)
        && let Some(r) = if several { Some(selected.clone()) } else { Some(p.range).filter(|r| matches!(r.end - r.start, 1 | 2 | 4 | 8)) }
    {
        let whole = if m.name.is_empty() { read::name(&m.ty) } else { m.name.clone() };
        let dot = if p.path.is_empty() || p.path.starts_with(['.', '[']) { "" } else { "." };
        return (r, format!("{whole}{dot}{}", p.path));
    }
    // A number that surely leads somewhere is one value too.
    let number = || links::at(&doc.links(), at).into_iter().find(|l| l.sure >= links::CERTAIN).map(|l| l.at);
    let r = if several { selected } else { number().unwrap_or(at..at + 1) };
    let name = call(r.start);
    (r, name)
}

/// One debug register can watch it, or else `put` finds out how.
pub(super) fn watch(write: bool, va: u64, len: u64) -> Trigger {
    match len {
        1 | 2 | 4 | 8 if va.is_multiple_of(len) => if write { Trigger::Write(len as u8) } else { Trigger::ReadWrite(len as u8) },
        _ => Trigger::Touch { write, len: len as u32 },
    }
}

fn watching(len: u64, name: &str, write: bool) -> String {
    format!("Stops when {} at {name} {} {}", plural(len, "byte", "bytes"), if len == 1 { "is" } else { "are" }, if write { "written" } else { "used" })
}

/// Aligned pieces of a watched range that debug registers take, which are at most four.
pub(super) fn pieces(at: u64, len: u64) -> Option<Vec<(u64, u8)>> {
    let mut out = vec![];
    let mut by = 0;
    while by < len {
        let n = [8, 4, 2, 1].into_iter().find(|n| (at + by).is_multiple_of(*n) && *n <= len - by)?;
        out.push((by, n as u8));
        by += n;
    }
    (out.len() <= 4).then_some(out)
}

/// Breakpoints that are set, each with its number in the program or, without one, in the list.
fn numbered(app: &App) -> Vec<(usize, Breakpoint)> {
    match app.debug.view().filter(|v| v.debugged()) {
        Some(v) => v.breakpoints.iter().filter(|b| !b.spec.quiet).map(|b| (b.id as usize, b.spec.clone())).collect(),
        None => app.debug.breakpoints.iter().cloned().enumerate().collect(),
    }
}

/// The number of this very one. Of several that say the same, it is the one that is kept with the same files.
fn number(app: &App, b: &Breakpoint) -> Option<usize> {
    let mut all = numbered(app);
    // What the engine makes of its texts is no part of it.
    let plain = |b: &Breakpoint| Breakpoint { lowered: Default::default(), ..b.clone() };
    let b = plain(b);
    all.retain(|x| plain(&x.1) == b);
    all.iter().find(|x| x.1.homes.0 == b.homes.0).or(all.first()).map(|x| x.0)
}

/// The same by where they are.
struct Set {
    view: Option<Arc<View>>,
    by: HashMap<Place, Vec<(usize, Breakpoint)>>,
}

impl Set {
    fn of(app: &App) -> Self {
        let view = app.debug.view().filter(|v| v.debugged());
        let mut set = Self { view, by: HashMap::new() };
        numbered(app).into_iter().for_each(|(n, b)| set.add(n, b));
        set
    }
    fn add(&mut self, n: usize, b: Breakpoint) {
        self.by.entry(self.spot(&b.place)).or_default().push((n, b));
    }
    /// One place can be written in several ways.
    fn spot(&self, p: &Place) -> Place {
        self.view.as_ref().and_then(|v| v.address(p)).map_or_else(|| p.clone(), Place::Address)
    }
    /// The one that stops at the same place for the same reason.
    fn find(&self, b: &Breakpoint) -> Option<&(usize, Breakpoint)> {
        let alike = |t: Trigger| t == b.trigger || t.runs() && b.trigger.runs();
        self.by.get(&self.spot(&b.place))?.iter().find(|x| alike(x.1.trigger))
    }
}

/// What the user has done to the breakpoints since a session was given these, which it numbers from 1 on.
fn since(given: &[Breakpoint], now: &[Breakpoint]) -> Vec<Command> {
    let same = |a: &Breakpoint, b: &Breakpoint| Breakpoint { lowered: b.lowered.clone(), ..a.clone() } == *b;
    let mut left: Vec<_> = (1..).zip(given).collect();
    let mut new = vec![];
    for b in now {
        match left.iter().position(|x| same(x.1, b)) {
            Some(i) => _ = left.remove(i),
            None => new.push(b),
        }
    }
    let mut out = vec![];
    for b in new {
        // One that stops at the same place for the same reason keeps its number.
        out.push(match left.iter().position(|x| (&x.1.place, x.1.trigger) == (&b.place, b.trigger)) {
            Some(i) => Command::ChangeBreakpoint(left.remove(i).0, b.clone()),
            None => Command::AddBreakpoint(b.clone()),
        });
    }
    out.extend(left.into_iter().map(|x| Command::RemoveBreakpoint(x.0)));
    out
}

/// The breakpoint that `b` would replace, with its number for people.
pub(super) fn would_replace(app: &App, b: &Breakpoint) -> Option<(u32, Breakpoint)> {
    let set = Set::of(app);
    let first = if set.view.is_some() { 0 } else { 1 };
    set.find(b).map(|(n, b)| (*n as u32 + first, b.clone()))
}

/// Put another breakpoint in the place of the one with this number.
pub(super) fn exchange(app: &mut App, n: usize, mut b: Breakpoint) {
    if b.homes.0.is_empty() {
        let old = match app.debug.view().filter(|v| v.debugged()) {
            Some(v) => v.breakpoints.iter().find(|x| x.id as usize == n).map(|x| x.spec.homes.clone()),
            None => app.debug.breakpoints.get(n).map(|x| x.homes.clone()),
        };
        b.homes = old.unwrap_or_default();
    }
    if app.debug.debugged() {
        app.send(Command::ChangeBreakpoint(n as u32, b));
    } else if let Some(x) = app.debug.breakpoints.get_mut(n) {
        *x = b;
    }
}

/// Whether one that came with a file is there already. It is kept with that file as well then.
pub(super) fn shared(app: &mut App, b: &Breakpoint, path: &Path) -> bool {
    let events = |b: &Breakpoint| (b.place == Place::Anywhere).then(|| (b.trigger, b.condition.clone(), b.filter.clone()));
    let alike = |x: &Breakpoint| x.place == b.place && events(x) == events(b);
    let found = match app.debug.view().filter(|v| v.debugged()) {
        Some(v) => v.breakpoints.iter().find(|x| !x.spec.quiet && !x.spec.once && alike(&x.spec)).map(|x| (x.id as usize, x.spec.clone())),
        None => app.debug.breakpoints.iter().position(alike).map(|n| (n, app.debug.breakpoints[n].clone())),
    };
    let Some((n, mut x)) = found else { return false };
    if !x.homes.0.iter().any(|h| same_path(h, path)) {
        x.homes.0.push(path.into());
        exchange(app, n, x);
    }
    true
}

/// Set them all. `false`: protecting pages needs a yes first, or is not possible, or the program is only looked at.
pub(super) fn put(app: &mut App, points: Vec<Breakpoint>) -> bool {
    if out_of_reach(app, points.iter().map(|b| &b.place)) {
        return false;
    }
    let view = app.debug.view().filter(|v| v.debugged());
    let set = view.as_ref().map_or_else(|| app.debug.breakpoints.iter().filter(|b| b.enabled && b.trigger.slot().is_some()).count(), |v| v.breakpoints.iter().filter(|b| b.spec.enabled && b.spec.trigger.slot().is_some()).count());
    let mut free = 4usize.saturating_sub(set);
    let known = Set::of(app);
    let mut out = vec![];
    let mut pages = 0;
    for b in points {
        let Trigger::Touch { write, len } = b.trigger else {
            out.push(b);
            continue;
        };
        if known.find(&b).is_some() {
            out.push(b);
            continue;
        }
        let at = match &b.place {
            Place::Address(a) | Place::Module(_, a) => Some(*a),
            _ => None,
        };
        let part = |(by, n)| Breakpoint {
            trigger: if write { Trigger::Write(n) } else { Trigger::ReadWrite(n) },
            place: match &b.place {
                Place::Module(m, a) => Place::Module(m.clone(), a + by),
                _ => Place::Address(at.unwrap_or(0) + by),
            },
            ..b.clone()
        };
        let parts: Option<Vec<_>> = at.and_then(|a| pieces(a, len as u64)).map(|p| p.into_iter().map(part).collect());
        let new = |p: &[Breakpoint]| p.iter().filter(|b| known.find(b).is_none()).count();
        match parts.filter(|p| new(p) <= free) {
            Some(p) => {
                free -= new(&p);
                out.extend(p);
            }
            None => {
                pages += len;
                out.push(b);
            }
        }
    }
    if pages > 0 {
        let narrow = view.map_or_else(|| app.doc().is_some_and(|d| d.arch().0 == Arch::X86), |v| v.arch == Arch::X86);
        app.dialog = Some(Dialog::ConfirmTouch { points: out, len: pages, narrow });
        return false;
    }
    set_all(app, out);
    true
}

/// Without asking anything. One that is there already keeps its condition and does what is wanted now.
pub(super) fn set_all(app: &mut App, points: Vec<Breakpoint>) {
    let mut known = Set::of(app);
    for b in points {
        match known.find(&b).cloned() {
            Some((n, old)) if old.then != b.then || !old.enabled || old.once => exchange(app, n, Breakpoint { then: b.then, enabled: true, once: false, ..old }),
            Some(_) => {}
            None => {
                known.add(usize::MAX, b.clone());
                if let Some(c) = app.debug.add(b) {
                    app.send(c);
                }
            }
        }
    }
}

/// Breakpoints on the selected instruction, or watches of any byte of what is selected or the cursor is
/// on, with their numbers in the program.
fn there(app: &App, d: &Doc, selected: Range<u64>) -> Vec<(Option<u32>, Breakpoint)> {
    let Some((space, va)) = Space::of(d, app.debug.memory_doc).zip(d.va(selected.start)) else { return vec![] };
    let code = d.image.as_ref().and_then(|i| i.section_at(selected.start)).is_none_or(|s| s.exec);
    let r = if code {
        let at = d.insn_at(selected.start).map_or(va, |i| i.va);
        at..at + 1
    } else {
        // One value may be watched in several pieces.
        let r = extent(d, selected.clone()).0;
        let at = d.va(r.start).unwrap_or(va);
        at..at + (r.end - r.start).max(1)
    };
    let hit = |t: Trigger, a: Option<u64>| {
        let n = if t.runs() { 1 } else { watched(t).unwrap_or(0) };
        t.runs() == code && a.is_some_and(|a| a < r.end && r.start < a + n)
    };
    match app.debug.view().filter(|v| v.debugged()) {
        Some(v) => {
            let at = |b: &crate::dbg::Armed| b.address.and_then(|a| space.find(a, &v)).or_else(|| debug::address(space, &b.spec.place, Some(&v)));
            v.breakpoints.iter().filter(|b| !b.spec.quiet && hit(b.spec.trigger, at(b))).map(|b| (Some(b.id), b.spec.clone())).collect()
        }
        None => app.debug.breakpoints.iter().filter(|b| hit(b.trigger, debug::address(space, &b.place, None))).map(|b| (None, b.clone())).collect(),
    }
}

/// Take away what stops at a place for this reason. `false`: there was nothing, or its program is only looked at,
/// which `put` finds as well. A large watch is
/// several breakpoints, which go together.
pub(super) fn unset(app: &mut App, place: &Place, trigger: Trigger) -> bool {
    if out_of_reach(app, [place].into_iter()) {
        return false;
    }
    let view = app.debug.view().filter(|v| v.debugged());
    let spot = |p: &Place| match (view.as_ref().and_then(|v| v.address(p)), p) {
        (Some(a), _) => Some((String::new(), a)),
        (None, Place::Address(a)) => Some((String::new(), *a)),
        (None, Place::Module(m, a)) => Some((m.to_lowercase(), *a)),
        _ => None,
    };
    let len = |t: Trigger| if t.runs() { 1 } else { watched(t).unwrap_or(0) };
    let hit = |b: &Breakpoint| {
        b.trigger.runs() == trigger.runs()
            && match (spot(&b.place), spot(place)) {
                (Some((m, a)), Some((n, at))) => m == n && a < at + len(trigger) && at < a + len(b.trigger),
                _ => b.place == *place,
            }
    };
    match &view {
        Some(v) => {
            let gone: Vec<_> = v.breakpoints.iter().filter(|b| !b.spec.quiet && hit(&b.spec)).map(|b| b.id).collect();
            gone.iter().for_each(|id| app.send(Command::RemoveBreakpoint(*id)));
            !gone.is_empty()
        }
        None => {
            let gone: Vec<_> = app.debug.breakpoints.iter().map(hit).collect();
            let mut keep = gone.iter().map(|g| !g);
            app.debug.breakpoints.retain(|_| keep.next().unwrap());
            gone.contains(&true)
        }
    }
}

/// How many bytes are watched for access.
fn watched(t: Trigger) -> Option<u64> {
    match t {
        Trigger::Touch { len, .. } => Some(len as u64),
        t => t.slot().filter(|(on, _)| *on != Access::Execute).map(|(_, n)| n as u64),
    }
}

// ---------------------------------------------------------------- Another course

/// The next branch goes the other way once. What makes that last is one click away.
fn flip(app: &mut App, ctx: &Context) {
    let next = next(app, |ev, i, r| {
        let cmd = if r.goes == Goes::Falls { Cmd::ForceBranch } else { Cmd::InvertBranch };
        let f = if r.goes == Goes::Falls { crate::re::patch::force_branch } else { crate::re::patch::invert_branch };
        let code = i.0;
        let lasting = f(ev.image?.arch, &code[..i.1.len as usize]).map(|_| cmd);
        (i.1.flow == Flow::Cond).then_some((i.1.va, lasting))
    });
    let Some((va, lasting)) = next.flatten() else { return app.say(ctx, "The next instruction does not branch on a condition", true) };
    app.send(Command::FlipBranch);
    let label = |c| if c == Cmd::ForceBranch { "Always take it" } else { "Invert the branch" };
    let offer = lasting.map(|c| Offer { label: label(c), actions: vec![Action::GotoAddress(va), Action::Run(c)] });
    app.offer(ctx, "Takes the other way this once", offer);
}

/// If the next instruction is a call: how many bytes of arguments go with it, if that is known.
pub(super) fn call_next(app: &App) -> Option<Option<u16>> {
    let call = next(app, |ev, i, r| {
        let to = if let Goes::Calls(to) = r.goes { to } else { return None };
        let conv = to.and_then(|to| ev.sig(to)).map_or(Conv::Unknown, |s| s.bits32);
        Some(match conv {
            _ if ev.bits() == 64 || i.1.flow != Flow::Call => Some(0),
            Conv::Caller => Some(0),
            Conv::Callee(n) | Conv::Fast(n, _) => Some(n),
            Conv::Unknown => None,
        })
    });
    call.flatten()
}

/// Skip the next instruction. For a call that raises the question what it should have returned.
fn skip(app: &mut App) {
    match call_next(app) {
        Some(pops) => app.palette.prompt(Prompt::Returned { pops }),
        None => app.send(Command::Skip { value: None, pops: None }),
    }
}

/// Ask something about the next instruction, given its bytes, itself, and what it is about to do.
fn next<T>(app: &App, f: impl FnOnce(&Evidence, (&[u8], &crate::re::disasm::Insn), eval::Reading) -> T) -> Option<T> {
    let look = app.debug.look();
    let m = look.moment?.innermost();
    let d = app.docs.iter().find(|d| Some(d.id) == app.debug.memory_doc)?;
    let ev = look.on(d);
    let ip = m.view.ip()?;
    let i = d.insn_at(d.image.as_ref()?.va_to_offset(ip)?)?;
    let mut b = [0; 15];
    let n = Scope::read(&m, ip, &mut b);
    let r = eval::read(&b[..n], ip, ev.bits(), &m, &ev)?;
    (n >= i.len as usize).then(|| f(&ev, (&b, &i), r))
}

// ---------------------------------------------------------------- Names and questions

/// A question without the name it is kept under. In quotes ` as ` is only a word.
pub(super) fn bare(text: &str) -> &str {
    text.rsplit_once(" as ").filter(|x| !x.1.contains('"')).map_or(text, |x| x.0)
}

/// Whether an answer counts as yes.
pub(super) fn truth(v: &Value) -> bool {
    match v {
        Value::Number { v, .. } => *v != 0,
        Value::Text(t) => !t.is_empty(),
        Value::Nothing => false,
    }
}

/// A question about a program that has no registers, for telling whether it needs any.
struct Still<'a>(&'a dyn Scope, bool);
impl Scope for Still<'_> {
    fn name(&self, name: &str) -> Option<Value> {
        // Modules are all that keeps its name over a restart.
        name.contains('.').then(|| self.0.name(name)).flatten()
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        if self.1 { self.0.read(va, out) } else { 0 }
    }
    fn call(&self, _: &Func, _: &Value) -> Option<Value> {
        None
    }
}

/// Whether a question leads to the same place in another run: it needs no register and no variable, and
/// starts from a module.
pub(super) fn lasts(asking: &Asking, ask: &Ask) -> bool {
    /// Remembers whether a module was asked for.
    struct Heard<'a>(Still<'a>, Cell<bool>);
    impl Scope for Heard<'_> {
        fn name(&self, name: &str) -> Option<Value> {
            let v = self.0.name(name);
            self.1.set(self.1.get() || v.is_some());
            v
        }
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            self.0.read(va, out)
        }
        fn call(&self, what: &Func, x: &Value) -> Option<Value> {
            self.0.call(what, x)
        }
    }
    let here = asking.here();
    let heard = Heard(Still(&here, true), Cell::new(false));
    matches!(ask.value(&heard), Ok(Value::Number { .. })) && heard.1.get()
}

/// Where to watch for what a question reads, if it is something in memory. A way that needs no
/// registers is found again each time; otherwise it is the address it leads to now.
pub(super) fn changes(asking: &Asking, ask: &Ask, look: &Look) -> Option<Vec<(Place, Trigger)>> {
    let bits = asking.ev.bits();
    let text = ask.text();
    let (size, rest) = ["byte", "word", "dword", "qword"].iter().zip([1u64, 2, 4, 8]).find_map(|(w, n)| Some((n, text.strip_prefix(w)?.trim_start()))).unwrap_or((bits as u64 / 8, &text));
    let inner = rest.strip_prefix('[')?.strip_suffix(']')?;
    // `[a] + [b]` begins and ends like one of them.
    let mut depth = 0i32;
    if inner.chars().any(|c| {
        depth += (c == '[') as i32 - (c == ']') as i32;
        depth < 0
    }) {
        return None;
    }
    let way = Ask::parse(inner, bits).ok()?;
    let here = asking.here();
    let number = |v: Result<Value, String>| match v {
        Ok(Value::Number { v, .. }) => u64::try_from(v).ok(),
        _ => None,
    };
    let va = number(way.value(&here))?;
    let trigger = watch(true, va, size);
    let place = match (number(way.value(&Still(&here, false))), number(way.value(&Still(&here, true)))) {
        // What leads there can be watched in pieces only here, while it is known where it leads.
        (None, Some(_)) => {
            let part = |(by, n)| (Place::Path(if by == 0 { inner.into() } else { format!("({inner}) + {by:X}") }), Trigger::Write(n));
            return Some(pieces(va, size)?.into_iter().map(part).collect());
        }
        // Always the same place, or one that only the registers of now lead to.
        _ => match look.now.filter(|v| v.alive()) {
            Some(v) => v.place(va),
            None => debug::place(Space::of(asking.doc, None)?, va, None)?,
        },
    };
    Some(vec![(place, trigger)])
}

/// What a name in a question stands for: something kept, a variable, a field, a module, or a symbol.
/// `own` is the name of the file, which is a module as well once it runs.
fn named(n: &str, ev: &Evidence, own: &str, kept: &[String], var: &dyn Fn(&str) -> Option<String>) -> Option<Named> {
    let bits = ev.bits();
    if let Some((x, _)) = kept.iter().filter_map(|k| k.rsplit_once(" as ")).find(|k| k.1.trim() == n) {
        return Ask::parse(x, bits).ok().map(Named::Is);
    }
    if let Some(x) = var(n) {
        return Ask::parse(&x, bits).ok().map(Named::Is);
    }
    if let Some((offset, size)) = member(&ev.know.types, n) {
        return Some(Named::Field { offset, size });
    }
    let image = ev.image;
    let module = |n: &str| ev.modules.iter().find(|m| is_library(&m.name, n)).map(|m| (m.name.clone(), m.base, m.size));
    // Before it runs, only the file itself is known.
    let file = |n: &str| image.filter(|_| ev.modules.is_empty() && is_library(own, n)).map(|i| (own.to_string(), i.base, u64::MAX - i.base));
    let (within, symbol) = match n.split_once('!') {
        Some((m, s)) => (Some(module(m).or_else(|| file(m))?), s),
        None => (None, n),
    };
    // What the library itself says comes first. Many a function of kernel32 is really one of another library, and
    // the slot by which kernel32 finds that one has the name as well.
    if let Some((va, m)) = exported(n, ev).and_then(|va| Some((va, ev.modules.iter().find(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size))?))) {
        return Some(Named::In { module: m.name.clone(), rva: va - m.base });
    }
    let at = |s: &crate::re::image::Symbol| s.va.wrapping_add(ev.slide);
    let there = |va: u64| within.as_ref().is_none_or(|m| va.checked_sub(m.1).is_some_and(|d| d < m.2));
    // The slot that an import is called through has the name of the function too.
    let exact = image.and_then(|i| i.symbols.iter().filter(|s| s.name == symbol && there(at(s))).min_by_key(|s| s.kind == SymbolKind::Import)).map(at);
    let place = |va: u64| match ev.modules.iter().find(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size)) {
        Some(m) => Named::In { module: m.name.clone(), rva: va - m.base },
        None => match image.filter(|i| ev.modules.is_empty() && !i.is_memory() && !own.is_empty() && va >= i.base) {
            Some(i) => Named::In { module: own.into(), rva: va - i.base },
            None => Named::Number(va),
        },
    };
    if let Some(va) = exact {
        return Some(place(va));
    }
    if within.is_some() {
        return None;
    }
    if let Some((module, ..)) = module(n).or_else(|| file(n)) {
        return Some(Named::In { module, rva: 0 });
    }
    let image = image?;
    Some(place(image.offset_to_va(image.resolve(n)?)?.wrapping_add(ev.slide)))
}

/// Where the running program has `library!function`, by the tables of its modules.
fn exported(text: &str, ev: &Evidence) -> Option<u64> {
    let (library, name) = qualified(text)?;
    let m = ev.modules.iter().find(|m| is_library(&m.name, library))?;
    tables(ev, |of| {
        let name = of(m.base).spelled(name)?;
        exports::find(ev.modules, of, &m.name, &name).ok().flatten()
    })
}

/// Look into what the modules offer. Each table is read once for a stop, since names are looked up in every frame.
fn tables<R>(ev: &Evidence, look: impl FnOnce(&mut dyn FnMut(u64) -> Rc<Exports>) -> Option<R>) -> Option<R> {
    type Kept = ((u32, u64, Vec<u64>), HashMap<u64, Rc<Exports>>);
    thread_local!(static KEPT: RefCell<Kept> = RefCell::default());
    let m = ev.moment?;
    let of = (m.view.pid, m.view.stop, ev.modules.iter().map(|m| m.base).collect());
    KEPT.with_borrow_mut(|kept| {
        if kept.0 != of {
            *kept = (of, HashMap::new());
        }
        look(&mut |base| {
            if let Some(e) = kept.1.get(&base) {
                return e.clone();
            }
            let e = Rc::new(Exports::read(&|rva, out| m.memory.read(base.wrapping_add(rva), out)));
            // What could not be read may be there the next time.
            if !e.is_empty() {
                kept.1.insert(base, e.clone());
            }
            e
        })
    })
}

/// Where `library!function` leads.
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    /// As the program counts, or the file if none runs.
    pub va: u64,
    /// What it is called where it really is, if that is another library.
    pub really: Option<String>,
}

/// The place of a text that reads `library!function`, or a sentence on why there is none. `None` for any other text.
pub fn function(doc: &Doc, look: &Look, text: &str) -> Option<Result<Function, String>> {
    let (library, name) = qualified(text).filter(|n| !n.1.is_empty())?;
    let asking = Asking::new(doc, look);
    let (modules, image) = (asking.ev.modules, asking.ev.image);
    let nothing = || format!("{library} has no function called {name}");
    let named = asking.names(&format!("{library}!{name}"));
    if modules.is_empty() {
        let own = match named {
            Some(Named::In { rva, .. }) => image.map(|i| i.base.wrapping_add(rva)),
            Some(Named::Number(va)) => Some(va),
            _ => None,
        };
        // A file has at least the place where the loader writes the address of the function.
        let slot = || image?.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.va != 0 && s.name.eq_ignore_ascii_case(name) && is_library(&s.detail, library)).map(|s| s.va);
        return Some(match own.or_else(slot) {
            Some(va) => Ok(Function { va, really: None }),
            None if is_library(&doc.name, library) => Err(nothing()),
            None => Err(format!("What {library} has can be found while a program runs that uses it")),
        });
    }
    let Some(m) = modules.iter().find(|m| is_library(&m.name, library)) else { return Some(Err(format!("{library} is not loaded"))) };
    let there = match named {
        Some(Named::In { module, rva }) => modules.iter().find(|m| m.name == module).map(|m| (m, rva)),
        _ => None,
    };
    let Some((home, rva)) = there else {
        return Some(Err(if asking.ev.moment.is_none() { format!("Pause the program to see what {library} has") } else { nothing() }));
    };
    let really = (home.base != m.base).then(|| {
        let name = tables(&asking.ev, |of| of(home.base).name(u32::try_from(rva).ok()?));
        name.map_or_else(|| home.name.clone(), |n| format!("{}!{n}", home.name))
    });
    Some(Ok(Function { va: home.base + rva, really }))
}

/// Offset and size of a field such as `Player.pos.x` or `Player.slots[3]`. What is larger than a
/// number has size 0.
fn member(types: &Types, path: &str) -> Option<(u32, u8)> {
    /// Also in parts without a name, whose fields read as those of the whole.
    fn field(types: &Types, ty: &Type, name: &str, depth: u8) -> Option<(u64, Type)> {
        let Type::Named(n) = types.strip(ty) else { return None };
        let (types::Kind::Struct(all) | types::Kind::Union(all)) = &types.get(n)?.kind else { return None };
        let own = all.iter().find(|f| &*f.name == name).map(|f| (f.offset as u64, f.ty.clone()));
        own.or_else(|| {
            let inner = all.iter().filter(|f| f.name.is_empty() && depth < 8);
            inner.filter_map(|f| field(types, &f.ty, name, depth + 1).map(|(at, ty)| (f.offset as u64 + at, ty))).next()
        })
    }
    let (first, rest) = path.split_once('.')?;
    let mut ty = Type::Named(types.get(first)?.name.clone());
    let mut at = 0;
    for part in rest.split('.') {
        let mut part = part.split('[');
        let (by, to) = field(types, &ty, part.next()?, 0)?;
        (at, ty) = (at + by, to);
        for i in part {
            let i: u64 = i.strip_suffix(']')?.parse().ok()?;
            let Type::Array(of, n) = types.strip(&ty).clone() else { return None };
            if i >= n as u64 {
                return None;
            }
            (at, ty) = (at + i * types.size_of(&of), *of);
        }
    }
    let size = types.size_of(&ty);
    let whole = matches!(types.strip(&ty), Type::Array(..)) || matches!(types.strip(&ty), Type::Named(n) if types.get(n).is_some_and(|d| matches!(d.kind, types::Kind::Struct(_) | types::Kind::Union(_))));
    Some((u32::try_from(at).ok()?, if matches!(size, 1 | 2 | 4 | 8) && !whole { size as u8 } else { 0 }))
}

/// Put what the user typed into a breakpoint into the form the engine needs, without names. `doc` says
/// what they mean. Called for each one before the engine gets it. Where it fails something is really
/// wrong with the text.
pub fn lower(b: &mut Breakpoint, ev: &Evidence, doc: &Doc) -> Result<(), Mistake> {
    let (bits, own) = (ev.bits(), &doc.name);
    let var = |n: &str| source::variable(doc, &b.place, n);
    // A library has a name before it is loaded.
    let itself = |n: &str| if let Place::Module(m, _) = &b.place { m.eq_ignore_ascii_case(n).then(|| Named::In { module: m.clone(), rva: 0 }) } else { None };
    let names = |n: &str| named(n, ev, own, &doc.project.kept, &var).or_else(|| itself(n));
    let ask = |text: &str| if text.trim().is_empty() { Ok(None) } else { Ask::parse(text, bits)?.lower(&names).map(Some) };
    let place = if let Place::Path(p) = &b.place { ask(p)? } else { None };
    let log = if b.then != Then::Log {
        None
    } else if b.log.is_empty() {
        // An empty text means what the function was called with.
        let at = match &b.place {
            Place::Module(m, rva) => ev.modules.iter().find(|x| x.name.eq_ignore_ascii_case(m)).map(|x| x.base + rva),
            Place::Export(m, n) => match named(&format!("{m}!{n}"), ev, own, &[], &|_| None) {
                Some(Named::In { module, rva }) => ev.modules.iter().find(|x| x.name == module).map(|x| x.base + rva),
                _ => None,
            },
            _ => None,
        };
        at.and_then(|at| ev.sig(at)).map(|s| call::template(&s))
    } else {
        Some(Template::parse(&b.log, bits)?.said(&|n| source::say::told(doc, &b.place, n)).lower(&names)?)
    };
    b.lowered = Lowered { place, condition: ask(&b.condition)?, log };
    Ok(())
}

/// What a question can look at in the window: the moment that is shown and the modules, or without a
/// program the bytes of the file.
pub(super) struct Here<'a> {
    ev: Evidence<'a>,
    own: &'a str,
}

impl Scope for Here<'_> {
    fn name(&self, name: &str) -> Option<Value> {
        let base = |base: u64| Value::Number { v: base.into(), bytes: (self.ev.bits() / 8) as u8 };
        self.ev.moment.and_then(|m| Scope::name(m, name)).or_else(|| {
            let m = self.ev.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name)).map(|m| m.base);
            m.or(self.ev.image.filter(|_| self.ev.modules.is_empty() && self.own.eq_ignore_ascii_case(name)).map(|i| i.base)).map(base)
        })
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        match self.ev.moment {
            Some(m) => Scope::read(m, va, out),
            None => self.ev.image.map_or(0, |i| evidence::bytes(i, self.ev.snap, va.wrapping_sub(self.ev.slide), out)),
        }
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        self.ev.moment.and_then(|m| Scope::call(m, what, x))
    }
    fn before(&self) -> Option<&dyn Scope> {
        self.ev.moment.and_then(Scope::before)
    }
}

/// Everything a question typed in the window needs, about one document.
pub struct Asking<'a> {
    doc: &'a Doc,
    pub ev: Evidence<'a>,
    /// Where variables are looked for: the selected call, or else the cursor.
    at: Option<Place>,
}

impl<'a> Asking<'a> {
    pub fn new(doc: &'a Doc, look: &Look<'a>) -> Self {
        let ip = look.moment.and_then(|m| if m.frame > 0 { m.view.frames.get(m.frame).map(|f| f.ip) } else { m.view.ip() });
        let ev = look.on(doc);
        let at = ip.filter(|_| ev.moment.is_some()).zip(look.moment).map(|(ip, m)| m.view.place(ip)).or_else(|| place_at(doc, look, doc.focus().start));
        Self { doc, ev, at }
    }
    pub fn place(&self) -> Option<&Place> {
        self.at.as_ref()
    }
    /// The same at a breakpoint.
    pub fn at(self, place: Place) -> Self {
        Self { at: Some(place), ..self }
    }
    fn names(&self, n: &str) -> Option<Named> {
        named(n, &self.ev, &self.doc.name, &self.doc.project.kept, &|n| source::variable(self.doc, self.at.as_ref()?, n))
    }
    pub(super) fn here(&self) -> Here<'a> {
        Here { ev: self.ev, own: &self.doc.name }
    }
    /// Read a question. `x as name`, as kept values are written, means `x`.
    pub fn read(&self, text: &str) -> Result<Ask, Mistake> {
        self.lasting(bare(text)).map(|x| x.1)
    }
    /// Read a question that has to mean the same later, wherever the cursor is then. Also returns how it
    /// is written for that: `+A85B0` counts from the base in force, or else from the module, by its
    /// name so that it is found again.
    pub fn lasting(&self, text: &str) -> Result<(String, Ask), Mistake> {
        // A line is a name, and it needs no quotes where nothing else is asked.
        let line = source::is_line(text).then(|| format!("\"{}\"", text.trim()));
        let text = line.as_deref().unwrap_or(text);
        let from = text.trim_start().strip_prefix('+').and_then(|_| self.base()).map(|base| {
            let module = self.ev.modules.iter().find(|m| (m.base..m.base + m.size).contains(&base)).map(|m| (&m.name, m.base));
            let file = || self.ev.image.filter(|i| self.ev.modules.is_empty() && self.doc.live.is_none() && i.base <= base).map(|i| (&self.doc.name, i.base));
            match module.or_else(file) {
                Some((name, start)) if start == base => format!("\"{name}\""),
                Some((name, start)) => format!("\"{name}\"+0x{:X}", base - start),
                None => format!("0x{base:X}"),
            }
        });
        let from = from.unwrap_or_default();
        let moved = |e: Mistake| Mistake { at: e.at.start.saturating_sub(from.len())..e.at.end.saturating_sub(from.len()), ..e };
        let text = format!("{from}{text}");
        let ask = Ask::parse(&text, self.ev.bits()).and_then(|a| a.lower(&|n| self.names(n))).map_err(moved)?;
        Ok((text, ask))
    }
    pub fn template(&self, text: &str) -> Result<Template, Mistake> {
        Template::parse(text, self.ev.bits())?.said(&|n| source::say::told(self.doc, self.at.as_ref()?, n)).lower(&|n| self.names(n))
    }
    pub fn value(&self, ask: &Ask) -> Result<Value, String> {
        ask.value(&self.here()).map_err(|e| {
            let past = self.ev.moment.is_some_and(|m| m.when != When::Now);
            if past && e.contains("cannot be read") { format!("{e} as it was then") } else { e }
        })
    }
    /// What `+A85B0` counts from: the place the user picked, or else the module the cursor is in, or
    /// on the stack and the heap the one whose code is shown. As an address of the program.
    pub fn base(&self) -> Option<u64> {
        let env = self.doc.env();
        let picked = self.doc.trail.base.and_then(|b| self.doc.va(b));
        let of = |at| links::module::base(&env, at);
        Some(picked.or_else(|| of(self.doc.view.cursor)).or_else(|| of(self.doc.code()))?.wrapping_add(self.ev.slide))
    }
}

/// The type and offset that an access went to, if a document knows what the register held that its
/// address was made from.
fn field(docs: &[Doc], modules: &[Module], e: &Entry) -> Option<(String, u32)> {
    let What::Access { base: Some((register, by)), .. } = e.what else { return None };
    let by = u32::try_from(by).ok()?;
    docs.iter().find_map(|d| {
        let ip = match (&d.live, e.at.module(modules)) {
            (Some(_), _) => e.at.address(modules),
            (None, Some(m)) => d.image.as_ref().filter(|i| i.build.is_some() && i.build == m.build)?.base.wrapping_add(e.at.offset),
            _ => return None,
        };
        Some((d.know.held(ip, register)?.to_string(), by))
    })
}

/// Whether a project says of this what it said before the change, or after it for taking it back.
fn stands(p: &Project, t: &Touched, back: bool) -> bool {
    fn now<'a, T>(was: &'a T, is: &'a T, back: bool) -> &'a T {
        if back { is } else { was }
    }
    match t {
        Touched::Source(a, b) => p.source == *now(a, b, back),
        Touched::Type(at, a, b) => p.types.get(at) == now(a, b, back).as_ref(),
        Touched::Object(a, b) => now(a, b, back).as_ref().is_none_or(|o| p.objects.contains(o)),
        Touched::Hold(at, a, b) => p.holds.get(at).map_or(&[][..], |h| h) == &now(a, b, back)[..],
        Touched::Slot(at, a, b) => p.slots.get(at).cloned().unwrap_or_default() == *now(a, b, back),
        Touched::Var(at, a, b) => p.vars.get(at).map_or(&[][..], |v| v) == &now(a, b, back)[..],
        Touched::Proto(at, a, b) => p.protos.get(at).map_or("", |t| t) == now(a, b, back),
        Touched::Loose(a, b) => {
            let said = now(a, b, back);
            p.loose.iter().find(|l| (l.rva, l.exact, l.kind) == (said.rva, said.exact, said.kind)).map_or("", |l| &l.text) == said.text
        }
        Touched::Kept(a, b) => p.kept.contains(now(a, b, back)),
        Touched::Saved(a, b) => p.breakpoints.contains(now(a, b, back)),
        // Those are not in the project.
        Touched::Point(..) => true,
    }
}

/// Make one change that `stands` was asked about.
fn touch(p: &mut Project, t: &Touched, back: bool) {
    fn put<K: Ord, V>(all: &mut BTreeMap<K, V>, at: K, v: Option<V>) {
        match v {
            Some(v) => _ = all.insert(at, v),
            None => _ = all.remove(&at),
        }
    }
    fn ends<T: Clone>(was: &T, is: &T, back: bool) -> (T, T) {
        if back { (is.clone(), was.clone()) } else { (was.clone(), is.clone()) }
    }
    match t {
        Touched::Source(a, b) => p.source = ends(a, b, back).1,
        Touched::Type(at, a, b) => put(&mut p.types, *at, ends(a, b, back).1),
        Touched::Object(a, b) => {
            let (from, to) = ends(a, b, back);
            match (from.and_then(|o| p.objects.iter().position(|x| *x == o)), to) {
                (Some(i), Some(o)) => p.objects[i] = o,
                (Some(i), None) => _ = p.objects.remove(i),
                (None, Some(o)) => p.objects.push(o),
                (None, None) => {}
            }
        }
        Touched::Hold(at, a, b) => put(&mut p.holds, *at, Some(ends(a, b, back).1).filter(|h| !h.is_empty())),
        Touched::Slot(at, a, b) => put(&mut p.slots, *at, Some(ends(a, b, back).1).filter(|s| *s != Default::default())),
        Touched::Var(at, a, b) => put(&mut p.vars, *at, Some(ends(a, b, back).1).filter(|v| !v.is_empty())),
        Touched::Proto(at, a, b) => put(&mut p.protos, *at, Some(ends(a, b, back).1).filter(|t| !t.is_empty())),
        Touched::Loose(a, b) => live::keep_loose(p, ends(a, b, back).1),
        Touched::Kept(a, b) => {
            let (from, to) = ends(a, b, back);
            p.kept.iter_mut().filter(|k| **k == from).for_each(|k| k.clone_from(&to));
        }
        Touched::Saved(a, b) => {
            let (from, to) = ends(a, b, back);
            p.breakpoints.iter_mut().filter(|x| **x == from).for_each(|x| x.clone_from(&to));
        }
        Touched::Point(..) => {}
    }
}

/// Carry out one correction.
pub fn edit(p: &mut Project, action: Action) {
    match action {
        Action::Rename(va, name) if name.is_empty() => drop(p.names.remove(&va)),
        Action::Rename(va, name) => drop(p.names.insert(va, name)),
        Action::Unname(va) => drop(p.names.insert(va, String::new())),
        Action::SetType(at, ty, name) => drop(p.types.insert(at, (ty, name))),
        // Taking back what you said is one thing, overruling an automatic type another.
        Action::ClearType(at) => {
            if p.types.remove(&at).is_none() {
                p.types.insert(at, Default::default());
            }
        }
        Action::Note(at, text) if text.is_empty() => drop(p.notes.remove(&at)),
        Action::Note(at, text) => drop(p.notes.insert(at, text)),
        Action::SetSource(s) => p.source = s,
        Action::SetProto(va, text) if text.is_empty() => drop(p.protos.remove(&va)),
        Action::SetProto(va, text) => drop(p.protos.insert(va, text)),
        Action::SetSlot { function, at, name, ty } if name.is_empty() && ty.is_empty() => drop(p.slots.remove(&(function, at))),
        Action::SetSlot { function, at, name, ty } => drop(p.slots.insert((function, at), (name, ty))),
        Action::SetVar { function, at, name, ty } => {
            let all = p.vars.entry(function).or_default();
            all.retain(|v| v.0 != at);
            if !name.is_empty() || !ty.is_empty() {
                all.push((at, name, ty));
            } else if all.is_empty() {
                p.vars.remove(&function);
            }
        }
        Action::SetHolds { function, register, at } if at.is_empty() => drop(p.holds.remove(&(function, register))),
        Action::SetHolds { function, register, at } => drop(p.holds.insert((function, register), at)),
        _ => {}
    }
}

impl App {
    fn memory(&mut self) -> Option<&mut Doc> {
        let id = self.debug.memory_doc?;
        self.docs.iter_mut().find(|d| d.id == id)
    }

    /// Forget the last program before starting another.
    pub(super) fn new_program(&mut self, ctx: &Context) {
        change::leave(self, ctx);
        self.put_away_memory(ctx.input(|i| i.time));
        self.debug.refused = None;
        self.program = Program { home: self.doc().map(|d| d.id), renamed: std::mem::take(&mut self.program.renamed), pins: std::mem::take(&mut self.program.pins), ..Default::default() };
        self.forget_run();
    }

    /// What was told about the last program, or about this one before the debugger had it.
    fn forget_run(&mut self) {
        self.debug.told.journal.started();
        self.debug.told.store.started();
        self.debug.past = Default::default();
        self.debug.learn.forget();
        self.debug.unpack.started(vec![]);
    }

    /// Look at a running program. It goes on and does not notice, and no breakpoint is set.
    pub(super) fn look_at_program(&mut self, ctx: &Context, pid: u32) {
        self.new_program(ctx);
        self.debug.end();
        self.debug.state.looks_at(pid);
        let ctx = ctx.clone();
        self.debug.session = Some(Session::look(pid, move || ctx.request_repaint()));
    }

    /// Attach to the program that is looked at. That goes on until the debugger is there, so that everything that
    /// is open stays: its memory, objects of the classes, and the place that is shown. `false`: it is another one.
    pub(super) fn attach_from_looking(&mut self, ctx: &Context, pid: u32) -> bool {
        if !self.debug.view().is_some_and(|v| v.alive() && v.looks && v.pid == pid) {
            return false;
        }
        if self.debug.joining.is_none() {
            let ctx = ctx.clone();
            self.debug.refused = None;
            let given = self.debug.breakpoints.clone();
            self.debug.joining = Some((Session::attach(pid, self.lowered(given.clone()), move || ctx.request_repaint()), given));
        }
        true
    }

    /// Whether the debugger is there by now. If it cannot attach, the program is looked at as before.
    fn join(&mut self, ctx: &Context) {
        let Some(view) = self.debug.joining.as_ref().map(|j| j.0.view()) else { return };
        match &view.status {
            Status::Starting => {}
            Status::Failed(why) => {
                self.debug.joining = None;
                self.debug.refused = Some(why.clone());
                self.say(ctx, format!("Could not attach. {why}"), true);
            }
            _ => {
                // It is there now, and nobody attaches to it twice.
                self.toasts.retain(|t| t.text != NEEDS);
                // What was typed last is still for the one that looks.
                self.flush_writes();
                self.forget_run();
                (self.program.joined, self.program.changed) = (true, (false, false));
                let Some((session, given)) = self.debug.joining.take() else { return };
                let late: Vec<_> = since(&given, &self.debug.breakpoints).into_iter().map(|c| self.meant(c)).collect();
                self.debug.session = Some(session);
                late.into_iter().for_each(|c| self.pass_on(c));
                self.debug.state.stand_in = None;
                self.debug.state.origin = Some(Origin::Attach(view.pid));
                self.debug.told.moment = None;
                let memory = self.debug.memory();
                if let Some((d, m)) = self.docs.iter_mut().find(|d| Some(d.id) == self.debug.memory_doc).zip(memory) {
                    live::hand_over(d, m);
                }
            }
        }
    }

    /// Start with what is open but not saved taken along.
    pub(super) fn with_changes(&mut self, ctx: &Context, l: Launch) -> Launch {
        let mine = |d: &&Doc| self.debug.takes_changes() && d.buffer.dirty() && d.buffer.path.as_ref().is_some_and(|p| same_path(p, &l.program));
        let Some((name, (patches, left_out))) = self.docs.iter().find(mine).map(|d| (d.name.clone(), change::for_launch(d))) else {
            self.debug.unpack.started(vec![]);
            return l;
        };
        self.debug.unpack.started(patches.clone());
        if let Some(why) = left_out {
            self.say(ctx, format!("Not all unsaved changes in {name} are part of this run, because {why}"), true);
        }
        Launch { patches, ..l }
    }

    /// Breakpoints as the engine takes them. What cannot be put that way stays as it was typed, and
    /// the engine says what is wrong with it.
    pub(super) fn lowered(&self, mut points: Vec<Breakpoint>) -> Vec<Breakpoint> {
        let look = self.debug.look();
        // The names of a file that has nothing to do with the program mean nothing in it.
        let known = |d: &&Doc| look.now.is_none() || !look.on(d).modules.is_empty();
        let doc = self.doc().filter(known).or_else(|| self.docs.iter().find(|d| Some(d.id) == self.debug.memory_doc)).or(self.doc());
        if let Some(d) = doc {
            let ev = look.on(d);
            for b in &mut points {
                if lower(b, &ev, d).is_err() {
                    b.lowered = Default::default();
                }
            }
        }
        points
    }

    /// Say why a command found no place in the program.
    pub(super) fn no_place(&mut self, ctx: &Context) {
        let view = self.debug.view().filter(|v| v.alive());
        let space = self.doc().and_then(|d| Space::of(d, self.debug.memory_doc));
        let replaced = space.zip(view).is_some_and(|(s, v)| s.replaced(&v));
        self.say(ctx, if replaced { "The program runs another build of this file" } else { "Breakpoints need an address inside a program" }, true);
    }

    /// What is selected, as addresses of the program.
    pub(super) fn selected_live(&self) -> Option<Range<u64>> {
        let d = self.doc()?;
        let r = d.focus();
        let va = d.va(r.start)?.wrapping_add(self.debug.look().on(d).slide);
        Some(va..va + (r.end - r.start))
    }

    /// Where the instruction that the cursor is on begins in the program.
    pub(super) fn instruction_live(&self) -> Option<u64> {
        let d = self.doc()?;
        Some(d.va(d.beginning(d.focus().start))?.wrapping_add(self.debug.look().on(d).slide))
    }

    pub(super) fn send(&mut self, mut c: Command) {
        if let Some(v) = self.debug.view().filter(|v| v.alive() && v.looks) {
            match c {
                // Whoever only looks at a program never ends it.
                Command::Stop | Command::Detach => (c, self.debug.joining) = (Command::Detach, None),
                Command::Write(..) if !v.readonly => {}
                Command::Write(..) => return self.program.refused = Some(READONLY),
                // Asked for by nobody.
                Command::Learn(_) => return,
                _ => return self.program.refused = Some(NEEDS),
            }
        }
        // While looking at an earlier stop, what moves the program or changes it only leads back.
        let harmless = matches!(c, Command::AddBreakpoint(_) | Command::RemoveBreakpoint(_) | Command::ChangeBreakpoint(..) | Command::Learn(_) | Command::Pause | Command::Stop | Command::Detach | Command::Hold(..));
        if self.debug.past.when != When::Now && !harmless {
            self.debug.look_at(When::Now);
            // Choosing a thread is about the present, and does nothing to the program.
            if !matches!(c, Command::SelectThread(_)) {
                return;
            }
        }
        // Edits first: what runs next must see them.
        self.flush_writes();
        learn::before(self, &c);
        if matches!(c, Command::Stop) {
            self.debug.state.ended = self.debug.view().map(|v| v.pid);
        }
        let c = self.meant(c);
        if let (Command::Write(va, new), Some(d)) = (&c, self.memory()) {
            live::wrote(d, *va, new);
        }
        self.pass_on(c);
    }

    /// A command as the engine takes it.
    fn meant(&self, c: Command) -> Command {
        match c {
            Command::AddBreakpoint(mut b) => {
                if b.homes.0.is_empty() {
                    b.homes.0.extend(self.home_of_points());
                }
                Command::AddBreakpoint(self.lowered(vec![b]).remove(0))
            }
            Command::ChangeBreakpoint(id, b) => Command::ChangeBreakpoint(id, self.lowered(vec![b]).remove(0)),
            c => c,
        }
    }

    fn pass_on(&mut self, c: Command) {
        if let (Command::Write(va, new), Some(memory)) = (&c, self.debug.memory()) {
            self.debug.unpack.wrote(&memory, *va, new);
        }
        self.program.changed.0 |= matches!(c, Command::SetRegister(..) | Command::Write(..) | Command::FlipBranch | Command::Skip { .. } | Command::GoOn(_) | Command::Rewind { .. });
        match &self.debug.session {
            Some(s) => s.send(c),
            None => self.program.sent.push(c),
        }
    }

    /// Hand edits made in the memory document to the program. `false`: they were not, because an
    /// earlier stop was shown.
    pub(super) fn flush_writes(&mut self) -> bool {
        if self.debug.view().is_some_and(|v| v.alive() && v.readonly) {
            let doc = self.docs.iter_mut().find(|d| Some(d.id) == self.debug.memory_doc);
            if doc.is_some_and(live::unwritten) {
                self.program.refused = Some(READONLY);
            }
            return true;
        }
        let memory = self.docs.iter_mut().find(|d| Some(d.id) == self.debug.memory_doc);
        let writes = memory.map(|d| live::writes(d, &mut self.program.edits)).unwrap_or_default();
        if self.debug.past.when != When::Now && !writes.is_empty() {
            // Meant for bytes that may be others by now. The program's own are shown again instead.
            self.debug.look_at(When::Now);
            let doc = self.docs.iter_mut().find(|d| Some(d.id) == self.debug.memory_doc);
            if let Some((d, m)) = doc.zip(self.debug.told.moment.as_ref()) {
                live::show(d, m);
            }
            return false;
        }
        writes.into_iter().for_each(|w| self.pass_on(w));
        true
    }

    /// The memory of a program that is gone cannot be read any more, so neither can its tab.
    fn put_away_memory(&mut self, now: f64) {
        let Some(id) = self.debug.memory_doc.take() else { return };
        if let Some(i) = self.docs.iter().position(|d| d.id == id) {
            let was_active = self.active == i;
            let (looked, modules) = (self.docs[i].live.as_ref().and_then(|l| l.layout.address(self.docs[i].focus().start)), self.program.modules.clone());
            self.keep_pins(id);
            self.close(i);
            let place = |d: &Doc| in_file(d, looked?, &modules);
            // The file that has what was read there, and the one that was in front before the start if none has.
            let first = self.docs.iter().position(|d| Some(d.id) == self.program.home);
            let home = first.filter(|i| place(&self.docs[*i]).is_some()).or_else(|| self.docs.iter().position(|d| place(d).is_some())).or(first);
            if was_active && let Some(home) = home {
                self.active = home;
                // Whoever was reading there goes on reading, in the file.
                if let Some(at) = place(&self.docs[home]) {
                    self.docs[home].show(at..at + 1, false, now);
                }
            }
        }
    }

    /// Bring every document in line with the program. Call once per frame.
    pub(super) fn follow_program(&mut self, ctx: &Context) {
        self.join(ctx);
        let docs = &self.docs;
        self.debug.observe(ctx, &|modules, e| field(docs, modules, e));
        for said in std::mem::take(&mut self.debug.remarks) {
            self.say(ctx, said, true);
            // What was typed there is not what the program has.
            if let Some(d) = self.memory() {
                live::reread(d);
            }
        }
        // Said once, at the moment of the change: what is learned from here on is not quite the program's own doing.
        if self.debug.learn.on && self.program.changed == (true, false) {
            self.program.changed.1 = true;
            self.say(ctx, "What it does from here on is marked as after a change you made", false);
        }
        let changed = std::mem::take(&mut self.debug.changed);
        let view = self.debug.view();
        for d in &mut self.docs {
            d.share_seen(ctx, &mut self.debug.told.store, &changed, view.as_ref().map_or(&[], |v| &v.modules));
        }
        match &view {
            Some(v) if v.alive() => {
                self.program.edits.modules = v.modules.clone();
                self.program.modules = v.modules.clone();
                self.flush_writes();
                let files: Vec<(std::path::PathBuf, Project)> = self.docs.iter().filter_map(|d| Some((d.buffer.path.clone()?, d.project.clone()))).collect();
                let saved = &self.settings.projects;
                let of = |p: &Path| files.iter().map(|f| (&f.0, &f.1)).chain(saved.iter()).find(|(q, _)| same_path(q, p)).map(|f| f.1.clone());
                if let Some(id) = self.debug.memory_doc
                    && let Some(d) = self.docs.iter_mut().find(|d| d.id == id)
                {
                    live::update(d, v, &of, ctx);
                    if let Some(m) = &self.debug.told.moment {
                        live::show(d, m);
                    }
                } else if !self.program.shown && (v.stopped() || v.looks) && !v.regions.is_empty() {
                    self.show_memory(v, ctx);
                }
                let shown = self.debug.told.moment.as_ref().map(|m| m.view.clone()).filter(|_| v.stopped());
                if let Some((v, ip)) = shown.and_then(|v| Some((v.clone(), v.ip()?))) {
                    self.follow(&v, ip);
                }
                self.share_bookmarks();
                if let Some(i) = self.docs.iter().position(|d| Some(d.id) == self.debug.memory_doc) {
                    let look = self.debug.look();
                    for a in shape_ui::met(&mut self.docs[i], &look) {
                        self.correct_in(i, ctx, a);
                    }
                }
            }
            _ => {
                change::leave(self, ctx);
                self.put_away_memory(ctx.input(|i| i.time));
            }
        }
        self.mark_stops();
    }

    fn show_memory(&mut self, v: &View, ctx: &Context) {
        let Some(memory) = self.debug.memory() else { return };
        self.program.shown = true;
        let id = self.take_id();
        let options = Options { chosen: None, folders: self.settings.symbol_folders.clone(), cache: super::app::symbol_cache(), grounds: self.project_of(&v.program).map(|p| p.roots.folders.clone()).unwrap_or_default() };
        let chosen = self.docs.iter().find(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, &v.program))).and_then(|d| d.project.pdb.clone());
        match live::open(id, v, memory, options, chosen, ctx) {
            Ok(d) => {
                self.docs.push(d);
                self.active = self.docs.len() - 1;
                self.debug.memory_doc = Some(id);
                self.return_pins(v);
            }
            Err(e) => self.say(ctx, format!("Could not show the program's memory: {e}"), true),
        }
    }

    /// Go to the instruction that the program stands at, also in views that have it already and were scrolled away.
    pub(super) fn return_to(&mut self, ctx: &Context, ip: u64) {
        // An outer call that was looked at is not where it stands.
        if let Some(m) = &mut self.debug.told.moment {
            m.frame = 0;
        }
        self.act(ctx, Action::GotoAddress(ip));
        source::return_to(self);
        // It may be behind a tab that was opened in its place.
        self.arrange(|p, _| p.uncover());
        if let Some(d) = self.docs.get_mut(self.active) {
            dock::return_to(d);
        }
    }

    /// Bring up the program that the debugger has: its memory or its file, whichever is open, and else the one that
    /// can be opened.
    pub(super) fn show_program(&mut self, ctx: &Context) {
        let Some(v) = self.debug.view() else { return };
        let memory = self.docs.iter().position(|d| Some(d.id) == self.debug.memory_doc);
        let file = || self.docs.iter().position(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, &v.program)));
        match memory.or_else(file) {
            Some(i) => self.act(ctx, Action::Activate(i)),
            None if v.alive() && !v.regions.is_empty() => {
                self.show_memory(&v, ctx);
                self.arrange(|p, _| p.rest());
            }
            None => self.act(ctx, Action::Open(v.program.clone())),
        }
    }

    /// Show the instruction of the moment looked at. Someone reading code is taken along; someone watching
    /// data keeps it in view, and only the disassembly moves.
    fn follow(&mut self, v: &View, ip: u64) {
        let now = (v.stop, v.thread, ip);
        let was = self.program.seen.replace(now);
        if was == Some(now) || std::mem::take(&mut self.program.joined) {
            return;
        }
        let memory = self.debug.memory_doc;
        let active = self.active;
        let left = self.program.left.filter(|_| self.docs.get(active).is_some_and(|d| Some(d.id) == memory));
        let (mut shown, mut back) = (false, None);
        for (i, d) in self.docs.iter_mut().enumerate() {
            let is_memory = Some(d.id) == memory;
            if !is_memory && i != active && Some(d.id) != left {
                continue;
            }
            let Some(space) = Space::of(d, memory) else { continue };
            let find = |va: u64| match &d.live {
                Some(l) => l.layout.offset(va),
                None => d.image.as_ref()?.va_to_offset(space.find(va, v)?),
            };
            let Some(to) = find(ip) else { continue };
            shown |= i == active;
            if Some(d.id) == left {
                back = Some(i);
            }
            // Bytes of code are read as well, so they never show another place than the listing.
            let reading = was.is_none_or(|(_, _, old)| find(old) == Some(d.view.cursor)) || d.runs(d.view.cursor);
            if reading {
                let len = d.len();
                d.view.move_to(to, false, len);
                d.disasm.light.release();
            } else {
                d.disasm.light.hold(d.view.cursor, to);
            }
        }
        // Execution left what is on screen, such as from the file into a system library.
        if !shown && let Some(i) = self.docs.iter().position(|d| Some(d.id) == memory) {
            self.program.left = self.docs.get(active).map(|d| d.id);
            self.active = i;
        } else if let Some(i) = back {
            // And it has come back from there.
            self.program.left = None;
            self.active = i;
        }
        self.arrange(|p, _| p.uncover());
    }

    /// Tabs in the memory of the program that ends go on in the files that it was loaded from.
    fn keep_pins(&mut self, id: u64) {
        let modules = self.program.modules.clone();
        self.arrange(move |p, app| {
            let mut kept = vec![];
            p.pins(|pane, view, hold| {
                let super::panes::Hold::Place(r, held) = hold else { return };
                if r.id != id {
                    return;
                }
                let now = app.now_at(pane, view).unwrap_or(*held);
                if let Some((d, at)) = app.docs.iter().find_map(|d| Some((d, in_file(d, now, &modules)?))) {
                    *hold = super::panes::Hold::Place(super::panes::DocRef { id: d.id, path: d.buffer.path.clone() }, at);
                    kept.push(pane);
                }
            });
            kept.iter().for_each(|pane| app.forget_place(*pane));
            app.program.pins = kept;
        });
    }

    /// And back again once the program runs anew, where they follow what happens there.
    fn return_pins(&mut self, v: &View) {
        let (pins, modules, memory) = (std::mem::take(&mut self.program.pins), v.modules.clone(), self.debug.memory_doc);
        self.arrange(move |p, app| {
            let Some(id) = memory else { return };
            let mut back = vec![];
            p.pins(|pane, view, hold| {
                let super::panes::Hold::Place(r, held) = hold else { return };
                let Some(d) = app.docs.iter().find(|d| d.id == r.id && pins.contains(&pane)) else { return };
                let at = app.now_at(pane, view).unwrap_or(*held);
                let there = d.va(at).zip(Space::of(d, None)).and_then(|(va, s)| {
                    let m = modules.iter().find(|m| s.is(m))?;
                    Some(m.base + va.checked_sub(d.image.as_ref()?.base)?)
                });
                if let Some(va) = there {
                    *hold = super::panes::Hold::Place(super::panes::DocRef { id, path: None }, va);
                    back.push(pane);
                }
            });
            back.iter().for_each(|pane| app.forget_place(*pane));
        });
    }

    /// A bookmark in the memory of the program is one in the file that this came from, and the other way round.
    fn share_bookmarks(&mut self) {
        type Mark = super::doc::Bookmark;
        let modules = self.program.modules.clone();
        let Some(m) = self.docs.iter().position(|d| Some(d.id) == self.debug.memory_doc && d.live.is_some()) else { return };
        // Where a bookmark of a file is in memory, if that is there now.
        let in_memory = |app: &App, i: usize, b: &Mark| {
            let d = &app.docs[i];
            let s = Space::of(d, None)?;
            let base = modules.iter().find(|m| s.is(m))?.base;
            let start = app.docs[m].live.as_ref()?.layout.offset(base + d.va(b.start)?.checked_sub(d.image.as_ref()?.base)?)?;
            Some(Mark { start, end: start + (b.end - b.start), name: b.name.clone() })
        };
        let in_files = |app: &App, b: &Mark| {
            // The names of that memory are a moment behind when it is laid out anew, and its addresses are not.
            let va = app.docs[m].live.as_ref()?.layout.address(b.start)?;
            let (i, start) = app.docs.iter().enumerate().find_map(|(i, d)| Some((i, in_file(d, va, &modules)?)))?;
            Some((i, Mark { start, end: start + (b.end - b.start), name: b.name.clone() }))
        };
        let changed = self.docs[m].bookmarks != self.program.marks;
        let mine: Vec<(Mark, Option<(usize, Mark)>)> = self.docs[m].bookmarks.iter().map(|b| (b.clone(), in_files(self, b))).collect();
        if changed {
            for i in (0..self.docs.len()).filter(|i| *i != m) {
                let mut marks: Vec<Mark> = self.docs[i].bookmarks.iter().filter(|b| in_memory(self, i, b).is_none()).cloned().collect();
                marks.extend(mine.iter().filter_map(|b| b.1.as_ref().filter(|x| x.0 == i).map(|x| x.1.clone())));
                marks.sort_by_key(|b| b.start);
                self.docs[i].bookmarks = marks;
            }
        } else {
            let mut marks: Vec<Mark> = mine.into_iter().filter(|b| b.1.is_none()).map(|b| b.0).collect();
            for i in (0..self.docs.len()).filter(|i| *i != m) {
                marks.extend(self.docs[i].bookmarks.iter().filter_map(|b| in_memory(self, i, b)));
            }
            marks.sort_by_key(|b| b.start);
            self.docs[m].bookmarks = marks;
        }
        self.program.marks = self.docs[m].bookmarks.clone();
    }

    /// Tell each document about breakpoints and the next instruction inside it.
    fn mark_stops(&mut self) {
        let memory = self.debug.memory_doc;
        let alive = self.debug.view().filter(|v| v.alive());
        let waiting: Vec<&Breakpoint> = self.debug.breakpoints.iter().filter(|b| !b.quiet && !self.debug.debugged()).collect();
        let files: Vec<(String, PathBuf)> = self.docs.iter().filter(|_| !waiting.is_empty()).filter_map(|d| Some((d.name.clone(), d.buffer.path.clone()?))).collect();
        // What is done to one that is kept with a file that is closed would not last, so it is shown again with that.
        let kept = |b: &Breakpoint| b.homes.0.is_empty() || b.homes.0.iter().any(|h| files.iter().any(|f| same_path(&f.1, h)));
        for d in &mut self.docs {
            let own = |n: &str| d.live.is_none() && n.eq_ignore_ascii_case(&d.name);
            let other = |n: &str| d.live.is_none() && files.iter().any(|f| f.0.eq_ignore_ascii_case(n));
            let mine = |b: &&&Breakpoint| {
                d.image.is_some()
                    && match &b.place {
                        Place::Module(n, _) | Place::Export(n, _) if own(n) => true,
                        Place::Module(n, _) | Place::Export(n, _) if other(n) => false,
                        _ => kept(b),
                    }
            };
            if !waiting.iter().filter(mine).copied().eq(&d.waiting) {
                d.waiting = waiting.iter().filter(mine).copied().cloned().collect();
            }
            let mut next = None;
            let mut points = vec![];
            if let Some(space) = Space::of(d, memory) {
                let offset = |va: u64| match &d.live {
                    Some(l) => l.layout.offset(va),
                    None => d.image.as_ref()?.va_to_offset(va),
                };
                next = self.debug.current(space).and_then(offset);
                points.extend(self.debug.marks(space).into_iter().filter_map(|m| {
                    Some(Point { at: offset(m.va)?, watch: watched(m.trigger), on: m.on, conditional: m.conditional, logs: m.logs })
                }));
                // Where a name or a way through memory leads, only the engine knows.
                let found = alive.iter().flat_map(|v| &v.breakpoints).filter(|b| !b.spec.quiet && matches!(b.spec.place, Place::Export(..) | Place::Path(_)));
                points.extend(found.filter_map(|b| {
                    let at = offset(space.find(b.address?, alive.as_deref()?)?)?;
                    Some(Point { at, watch: watched(b.spec.trigger), on: b.spec.enabled && b.error.is_empty(), conditional: !b.spec.condition.is_empty(), logs: b.spec.then == Then::Log })
                }));
                points.sort_by_key(|p| p.at);
            }
            (d.next, d.points) = (next, points);
        }
    }

    /// In which file an address of the program or of the active file is, and where: in the memory of the program, if
    /// that is open.
    pub(super) fn find_address(&mut self, va: u64) -> Option<(usize, u64)> {
        let view = self.debug.view();
        if let Some(d) = self.memory() {
            let find = |d: &Doc| d.live.as_ref()?.layout.offset(va);
            if find(d).is_none() && let Some(v) = &view {
                live::grow(d, v);
            }
            let (id, at) = (d.id, find(d)?);
            return Some((self.docs.iter().position(|d| d.id == id)?, at));
        }
        let own = |d: &Doc| d.image.as_ref()?.va_to_offset(va);
        if view.is_none() && let Some(at) = self.docs.get(self.active).and_then(own) {
            return Some((self.active, at));
        }
        let find = |d: &Doc| d.image.as_ref()?.va_to_offset(Space::of(d, None)?.find(va, view.as_deref()?)?);
        self.docs.iter().enumerate().find_map(|(i, d)| Some((i, find(d)?)))
    }

    /// Show an address of the program.
    pub(super) fn goto_address(&mut self, ctx: &Context, va: u64) {
        if self.memory().is_none()
            && let Some(v) = self.debug.view().filter(|v| v.alive() && !v.regions.is_empty())
        {
            self.show_memory(&v, ctx);
        }
        let now = ctx.input(|i| i.time);
        if self.memory().is_none() {
            // Then the file it was loaded from has to do.
            let view = self.debug.view();
            if view.is_none()
                && let Some(d) = self.docs.get_mut(self.active)
                && let Some(p) = d.image.as_ref().and_then(|i| i.va_to_offset(va))
            {
                return d.jump(p..p + 1, false, now);
            }
            let find = |d: &Doc| {
                d.image.as_ref()?.va_to_offset(Space::of(d, None)?.find(va, view.as_deref()?)?)
            };
            let Some((i, p)) = self.docs.iter().enumerate().find_map(|(i, d)| Some((i, find(d)?))) else {
                return self.say(ctx, format!("{va:X} is not in an open file"), true);
            };
            self.active = i;
            return self.docs[i].jump(p..p + 1, false, now);
        }
        let view = self.debug.view();
        let Some(d) = self.memory() else { return };
        let find = |d: &Doc| d.live.as_ref()?.layout.offset(va);
        if find(d).is_none() && let Some(v) = view {
            live::grow(d, &v);
        }
        let Some(p) = find(d) else {
            return self.say(ctx, format!("{va:X} is not readable memory"), true);
        };
        d.jump(p..p + 1, false, now);
        self.active = self.docs.iter().position(|d| Some(d.id) == self.debug.memory_doc).unwrap_or(self.active);
    }

    /// Carry out a correction made in the active document. What is said about a program's
    /// memory belongs to the file it came from, so that it outlives the program.
    pub(super) fn correct(&mut self, ctx: &Context, action: Action) {
        self.correct_in(self.active, ctx, action);
    }

    pub(super) fn correct_in(&mut self, i: usize, ctx: &Context, action: Action) {
        if let Action::SetSource(source) = action {
            return classes::commit::typed(self, ctx, i, source);
        }
        let view = self.debug.view();
        let Some(doc) = self.docs.get_mut(i) else { return };
        if let Some(l) = &mut doc.live {
            let Some(view) = view else { return };
            match l.translate(&view, action) {
                live::Home::File(path, action) => self.edit_file(ctx, &path, |p| edit(p, action)),
                live::Home::Loose(path, said) => self.edit_file(ctx, &path, |p| live::keep_loose(p, said)),
                live::Home::Memory(action) => edit(&mut l.own, action),
            }
        } else {
            doc.edit_project(ctx, |p| edit(p, action));
        }
        if let Some(l) = self.memory().and_then(|d| d.live.as_mut()) {
            l.outdated();
        }
    }

    /// Change what is kept with a file, whether it is open or not.
    pub(super) fn edit_file(&mut self, ctx: &Context, path: &Path, change: impl FnOnce(&mut Project)) {
        if let Some(d) = self.docs.iter_mut().find(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, path))) {
            return d.edit_project(ctx, change);
        }
        let key = self.settings.projects.keys().find(|k| same_path(k, path)).cloned().unwrap_or(path.into());
        let p = self.settings.projects.entry(key.clone()).or_default();
        change(p);
        if p.is_empty() {
            self.settings.projects.remove(&key);
        }
    }

    /// Whether the file is open, by itself and not only as one of the program.
    pub(super) fn has_open(&self, path: &Path) -> bool {
        self.docs.iter().any(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, path)))
    }

    /// What is kept with a file, whether it is open or not.
    pub(super) fn project_of(&self, path: &Path) -> Option<&Project> {
        let open = self.docs.iter().find(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, path))).map(|d| &d.project);
        open.or_else(|| self.settings.projects.iter().find(|(p, _)| same_path(p, path)).map(|p| p.1))
    }

    /// The project that has these classes. A file about which nothing was said has an empty one.
    pub(super) fn project_at(&self, home: &Home) -> Option<Cow<'_, Project>> {
        let doc = |id: &u64| self.docs.iter().find(|d| d.id == *id);
        match home {
            Home::Doc(id) => doc(id).map(|d| Cow::Borrowed(&d.project)),
            Home::File(path) => Some(self.project_of(path).map_or_else(|| Cow::Owned(Project::default()), Cow::Borrowed)),
            Home::Own(id) => doc(id)?.live.as_ref().map(|l| Cow::Borrowed(&l.own)),
        }
    }

    /// Change classes and objects. Every view sees it at once, names and types are put together after a pause.
    /// With `back` it is undone. `false`: something is not as it was before by now, and nothing is changed.
    pub(super) fn edit_classes(&mut self, ctx: &Context, touched: &[(Home, Touched)], back: bool) -> bool {
        let point = |app: &App, b: &Breakpoint| Set::of(app).by.into_values().flatten().find(|(_, x)| Breakpoint { lowered: b.lowered.clone(), ..x.clone() } == *b);
        // What was kept with a file is in the list that counts once that is open.
        let counts = |app: &App, home: &Home, t: &Touched| !matches!((t, home), (Touched::Saved(..), Home::File(path)) if !app.has_open(path));
        let as_before = |(home, t): &(Home, Touched)| match t {
            Touched::Point(was, is) | Touched::Saved(was, is) if counts(self, home, t) => point(self, if back { is } else { was }).is_some(),
            t => self.project_at(home).is_some_and(|p| stands(&p, t, back)),
        };
        if !touched.iter().all(as_before) {
            return false;
        }
        for (home, t) in touched {
            if let Touched::Point(was, is) | Touched::Saved(was, is) = t
                && counts(self, home, t)
            {
                let (from, to) = if back { (is, was) } else { (was, is) };
                if let Some((n, now)) = point(self, from) {
                    // Another name moves nothing, so the engine goes on with what it has. The types are put together
                    // under it only after a pause, and read with the old ones it would stop at every hit until then.
                    let b = Breakpoint { lowered: now.lowered, ..to.clone() };
                    if self.debug.debugged() {
                        self.pass_on(Command::ChangeBreakpoint(n as u32, b));
                    } else {
                        exchange(self, n, b);
                    }
                }
                continue;
            }
            let doc = match home {
                Home::Doc(id) => self.docs.iter_mut().find(|d| d.id == *id),
                Home::File(path) => self.docs.iter_mut().find(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, path))),
                Home::Own(id) => {
                    if let Some(l) = self.docs.iter_mut().find(|d| d.id == *id).and_then(|d| d.live.as_mut()) {
                        touch(&mut l.own, t, back);
                    }
                    continue;
                }
            };
            match (doc, home) {
                (Some(d), _) => {
                    touch(&mut d.project, t, back);
                    if t.described() {
                        d.reassemble_soon(ctx);
                    }
                }
                (None, Home::File(path)) => self.edit_file(ctx, path, |p| touch(p, t, back)),
                _ => {}
            }
        }
        self.copy_corrections(ctx, touched.iter().any(|t| t.1.described()));
        true
    }

    /// Bring what the memory document has of the projects up to date, without describing anything anew.
    pub(super) fn copy_corrections(&mut self, ctx: &Context, described: bool) {
        let Some(view) = self.debug.view().filter(|v| v.alive()) else { return };
        let Some(i) = self.docs.iter().position(|d| Some(d.id) == self.debug.memory_doc) else { return };
        let Some(p) = self.docs[i].live.as_ref().map(|l| l.corrected(&view, &|p| self.project_of(p).cloned())) else { return };
        self.docs[i].project = p;
        if described {
            self.docs[i].reassemble_soon(ctx);
        }
    }

    /// The file that a breakpoint set now is for: the program that runs, or else the one that is looked at.
    fn home_of_points(&self) -> Option<PathBuf> {
        match self.debug.view().filter(|v| v.debugged()) {
            Some(v) => self.debug.state.launched().map(Path::to_path_buf).or_else(|| v.main().map(|m| m.path.clone())),
            None => self.doc().filter(|d| d.live.is_none())?.buffer.path.clone(),
        }
    }

    /// Note for new breakpoints which file they are for, while that is still the one in front. They come from
    /// many places, so this looks at all of them.
    pub(super) fn home_points(&mut self) {
        if !self.debug.debugged() {
            self.rename_all(|_| true);
        }
        if self.debug.debugged() || self.debug.breakpoints.iter().all(|b| !b.homes.0.is_empty()) {
            return;
        }
        let Some(home) = self.home_of_points() else { return };
        self.debug.breakpoints.iter_mut().filter(|b| b.homes.0.is_empty()).for_each(|b| b.homes.0.push(home.clone()));
    }

    /// Breakpoints as the program that is about to start needs them. One that is started again under the name that a
    /// file had before has them where it had them.
    pub(super) fn points_for(&mut self, program: &Path) {
        self.rename_all(|r| !program.file_name().is_some_and(|n| n.eq_ignore_ascii_case(&r.name)));
    }

    fn rename_all(&mut self, wanted: impl Fn(&Renamed) -> bool) {
        for r in self.program.renamed.clone().iter().filter(|r| wanted(r)) {
            self.rename_points(r);
        }
    }

    /// Breakpoints in a file that was saved under another name go by that one from now on. The old file has its own
    /// again when it is opened.
    fn rename_points(&mut self, r: &Renamed) {
        let name = r.to.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if name.eq_ignore_ascii_case(&r.name) {
            return;
        }
        // Another file may still be called that.
        let taken = self.docs.iter().any(|d| d.live.is_none() && d.name.eq_ignore_ascii_case(&r.name));
        for b in &mut self.debug.breakpoints {
            let has = |p: &Path| b.homes.0.iter().any(|h| same_path(h, p));
            if r.from.as_ref().is_some_and(|f| has(f)) || taken && !has(&r.to) {
                continue;
            }
            if let Place::Module(n, _) | Place::Export(n, _) = &mut b.place
                && n.eq_ignore_ascii_case(&r.name)
            {
                n.clone_from(&name);
            }
        }
    }

    /// Breakpoints that are kept with a file go along when it is saved under another path. Those of a program that
    /// runs stay where it has them until it ends.
    pub(super) fn points_follow(&mut self, r: Renamed) {
        let moved = |b: &Breakpoint| {
            let from = r.from.as_ref()?;
            let i = b.homes.0.iter().position(|h| same_path(h, from))?;
            let mut b = b.clone();
            b.homes.0[i].clone_from(&r.to);
            Some(b)
        };
        for b in &mut self.debug.breakpoints {
            if let Some(new) = moved(b) {
                *b = new;
            }
        }
        if let Some(v) = self.debug.view().filter(|v| v.debugged()) {
            for (id, b) in v.breakpoints.iter().filter(|b| !b.spec.quiet).filter_map(|b| Some((b.id, moved(&b.spec)?))) {
                self.send(Command::ChangeBreakpoint(id, b));
            }
        } else {
            self.rename_points(&r);
        }
        self.program.renamed.push(r);
    }

    /// Breakpoints to keep with a file. Those that are not in a file that is open go with the one they
    /// were set for, and if that is closed, with the program that was started.
    pub(super) fn breakpoints_of(&self, d: &Doc) -> Vec<Breakpoint> {
        let is = |path: &Path| d.buffer.path.as_ref().is_some_and(|p| same_path(p, path));
        let started = self.debug.state.launched().is_some_and(is);
        let open = |h: &PathBuf| self.docs.iter().any(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, h)));
        let for_it = |b: &Breakpoint| if b.homes.0.iter().any(open) { b.homes.0.iter().any(|h| is(h)) } else { started };
        let elsewhere = |n: &str| !self.docs.iter().any(|d| d.buffer.path.is_some() && d.name.eq_ignore_ascii_case(n));
        let mine = |b: &&Breakpoint| match &b.place {
            Place::Module(n, _) | Place::Export(n, _) => n.eq_ignore_ascii_case(&d.name) || elsewhere(n) && (for_it(b) || b.line.is_some()),
            // Means nothing once the program is gone.
            Place::Address(_) => false,
            Place::Path(_) => for_it(b) || b.line.is_some(),
            Place::Anywhere => for_it(b),
        };
        self.debug.breakpoints.iter().filter(|b| !b.quiet).filter(mine).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::buffer::Buffer, dbg::{Spot, Writer}, re::{image::{Arch, Image}, seen::Build}};
    use std::sync::Arc;

    /// What was done to the breakpoints while the debugger was on its way is made up for, and no more than that.
    #[test]
    fn what_was_done_since_a_session_was_given_its_breakpoints() {
        let at = |rva, condition: &str| Breakpoint { condition: condition.into(), ..Breakpoint::at(Place::Module("a.exe".into(), rva)) };
        let given = [at(1, "x"), at(2, ""), at(2, ""), at(3, "")];
        let done = |given: &[Breakpoint], now: &[Breakpoint]| since(given, now).iter().map(|c| format!("{c:?}")).collect::<Vec<_>>();
        let said = |all: &[Command]| all.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>();
        assert!(done(&given, &given).is_empty());
        assert!(done(&given, &[at(3, ""), at(2, ""), at(1, "x"), at(2, "")]).is_empty(), "their order says nothing");
        let now = [at(1, "y"), at(2, ""), at(4, "")];
        let wanted = [Command::ChangeBreakpoint(1, at(1, "y")), Command::AddBreakpoint(at(4, "")), Command::RemoveBreakpoint(3), Command::RemoveBreakpoint(4)];
        assert_eq!(done(&given, &now), said(&wanted));
        assert_eq!(done(&[], &now[..1]), said(&[Command::AddBreakpoint(at(1, "y"))]));
    }

    /// An access through a register whose type is known goes to a field of it.
    #[test]
    fn accesses_find_their_field() {
        let mut d = Doc::new(1, Buffer::from_vec(vec![0; 16]), 0.0);
        d.name = "a.exe".into();
        let build = Some(Build { stamp: 1, size: 0x2000, sum: 0, debug: None });
        let mut image = Image::live(Arch::X64, 0x40_0000, None, vec![], vec![]);
        image.build = build.clone();
        d.image = Some(Arc::new(image));
        let mut k = (*d.know).clone();
        k.holds = Arc::new([((0x40_1000, 3), vec![(0..0x20, "Player".to_string())])].into());
        d.know = Arc::new(k);
        let modules = [Module { name: "A.exe".into(), base: 0x7_0000, size: 0x2000, build, ..Default::default() }];
        let find = |modules: &[Module], offset, base| {
            let what = What::Access { write: true, size: 4, address: 0, to: None, base, frame: None, old: None, new: 0, writer: Writer::Known };
            field(std::slice::from_ref(&d), modules, &Entry::of(0, Spot { module: 0, offset }, what))
        };
        let at = |offset, base| find(&modules, offset, base);
        assert_eq!(at(0x1010, Some((3, 0x18))), Some(("Player".into(), 0x18)));
        assert_eq!([at(0x1020, Some((3, 0x18))), at(0x1010, Some((2, 0x18))), at(0x1010, Some((3, -8))), at(0x1010, None)], [None, None, None, None]);
        // Another build of the file has other fields at the same places.
        let mut other = modules.clone();
        other[0].build.as_mut().unwrap().stamp = 2;
        assert_eq!(find(&other, 0x1010, Some((3, 0x18))), None);
    }
}
