//! Breakpoints on lines: set at every place a line became, and moved along when the program is built anew.
use super::{
    follow::{Plain, Sheet},
    keys,
    known::{self, Pdb},
    near::{self, Search, Stamp, stamp},
    say,
    start::Main,
    text::Dot,
};
use crate::{
    core::jobs::{self, Job, Poll},
    dbg::{Breakpoint, Command, FirstStop, Lowered, Place, Trigger},
    re::{
        source::{Again, FileId, Kept, Roots, SourceFile, ground},
        sym::Options,
    },
    ui::{
        app::{self, App},
        debug::{self, Space},
        doc::{Action, Doc},
        session,
        widgets::plural,
    },
};
use eframe::egui::Context;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Breakpoints whose line is being looked up, and those that have none.
#[derive(Default)]
pub struct Checks {
    job: Option<Job<Vec<Change>>>,
    tried: HashSet<(String, u64)>,
    /// The file of each module as it was when its breakpoints were compared with its lines.
    files: HashMap<String, (PathBuf, Option<Stamp>)>,
    /// What starts as soon as the breakpoints are where their lines are now.
    waiting: Option<(Action, Job<Held>)>,
    /// They are, and it starts now.
    ready: bool,
    /// Lines that were just set: where else they are is being looked up.
    reach: Vec<(Kept, bool, Job<Vec<Found>>)>,
    /// What was known of each document when questions were last put to the engine.
    asked: Vec<(u64, u64, u64)>,
}

/// What has to be known before a program starts.
struct Held {
    moved: Vec<(String, Moved)>,
    main: Option<Breakpoint>,
    /// PDBs of modules by their names, and which file it was.
    open: Vec<(String, Stamp, Arc<Pdb>)>,
}

/// A module with the line that a breakpoint is set on.
struct Found {
    name: String,
    /// Its file, if no document has it open.
    path: Option<PathBuf>,
    pdb: Arc<Pdb>,
    points: Vec<Breakpoint>,
}

impl Checks {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.waiting.is_some() || !self.reach.is_empty()
    }
}

/// What became of the breakpoints of a file that was built again.
enum Moved {
    To(Vec<Change>),
    /// Why its lines are not known.
    Unknown(Vec<Change>),
}

/// One breakpoint, in the program or kept for its next run.
pub(super) struct Point {
    pub id: Option<u32>,
    pub spec: Breakpoint,
}

/// All breakpoints of one line are changed together.
struct Change {
    was: Vec<Breakpoint>,
    now: Vec<Breakpoint>,
}

pub(super) fn all(app: &App) -> Vec<Point> {
    match app.debug.view().filter(|v| v.debugged()) {
        Some(v) => v.breakpoints.iter().map(|b| Point { id: Some(b.id), spec: b.spec.clone() }).collect(),
        None => app.debug.breakpoints.iter().map(|b| Point { id: None, spec: b.clone() }).collect(),
    }
}

pub(super) fn remove(app: &mut App, p: &Point) {
    match p.id {
        Some(id) => app.send(Command::RemoveBreakpoint(id)),
        None => app.debug.breakpoints.retain(|b| *b != p.spec),
    }
}

pub(super) fn add(app: &mut App, b: Breakpoint) {
    if let Some(c) = app.debug.add(b) {
        app.send(c);
    }
}

/// Set a breakpoint on a line, or remove the one that is there: one for each place that it became, in
/// every module that has it.
pub(super) fn toggle(app: &mut App, ctx: &Context, s: &Sheet, line: u32) {
    let Some((line, codes)) = keys::codes(s, line) else {
        return app.say(ctx, "There is no code from this line on", true);
    };
    let entries = codes.iter().flat_map(|c| &c.entries);
    let mut places: Vec<Place> = match &s.away {
        Some(m) => {
            app.source.near.keep(m, None, s.pdb.clone());
            entries.map(|e| Place::Module(m.to_lowercase(), *e as u64)).collect()
        }
        None => {
            let view = app.debug.view().filter(|v| v.alive());
            let Some(space) = app.doc().and_then(|d| Space::of(d, app.debug.memory_doc)) else { return };
            entries.filter_map(|e| debug::place(space, s.base + *e as u64, view.as_deref())).collect()
        }
    };
    if places.is_empty() {
        return app.no_place(ctx);
    }
    places.dedup();
    set(app, ctx, Kept::new(&s.file.source, line, s.file.right()), s.file.path(), places);
}

/// The same in a text that no open PDB names.
pub(super) fn toggle_plain(app: &mut App, ctx: &Context, p: &Plain, line: u32) {
    let file = SourceFile { path: p.path.to_string_lossy().into_owned(), checksums: vec![] };
    set(app, ctx, Kept::new(&file, line, Some(&p.text)), Some(&p.path), vec![]);
}

fn set(app: &mut App, ctx: &Context, kept: Kept, here: Option<&Path>, places: Vec<Place>) {
    // Nobody knows whose a line is that no PDB names. It may well be that of the program.
    let unknown = Place::Path(String::new());
    if session::out_of_reach(app, places.iter().chain(places.is_empty().then_some(&unknown))) {
        return;
    }
    let there: Vec<Point> = all(app).into_iter().filter(|p| p.spec.trigger.runs() && (places.contains(&p.spec.place) || p.spec.line.as_ref().is_some_and(|l| l.line == kept.line && of_file(l, &kept.path, here)))).collect();
    let asked = app.source.checks.reach.len();
    app.source.checks.reach.retain(|r| (&r.0.path, r.0.line) != (&kept.path, kept.line));
    if !there.is_empty() || app.source.checks.reach.len() < asked {
        return there.iter().for_each(|p| remove(app, p));
    }
    let known = !places.is_empty();
    let home: Vec<String> = places.iter().map(module).collect();
    for p in places {
        add(app, Breakpoint { line: Some(kept.clone()), ..Breakpoint::at(p) });
    }
    // A program that runs has its modules in one document, and others know the files.
    let open: Vec<known::Of> = app.docs.iter().filter(|d| app.debug.memory_doc.is_none_or(|m| m == d.id)).flat_map(|d| d.lines.open()).filter(|m| !home.contains(&m.name.to_lowercase())).collect();
    let (search, wanted, here) = (Search::new(app), kept.clone(), here.map(Path::to_path_buf));
    let job = Job::spawn(Doc::wake(ctx), move |t| {
        let here = here.as_deref();
        let open = open.into_iter().filter(|_| !t.cancelled()).filter_map(|m| Some((None, m.pdb.like(&wanted.path, here)?, m)));
        let near = search.with(&wanted.path, here, t).into_iter().filter(|n| !home.contains(&n.1.name.to_lowercase())).map(|(p, m, id)| (Some(p), id, m));
        open.chain(near).filter_map(|(path, id, m)| {
            let points = on(&m, id, &wanted, !known)?;
            // Questions at the line are next, and those are read at once.
            m.pdb.lines.warm();
            Some(Found { points, name: m.name, path, pdb: m.pdb })
        }).collect()
    });
    app.source.checks.reach.push((kept, known, job));
}

fn module(p: &Place) -> String {
    if let Place::Module(n, _) = p { n.to_lowercase() } else { String::new() }
}

/// The breakpoints for a line in one module. `next`: the next line with code will do, since the text
/// does not say which ones have some.
fn on(m: &known::Of, id: FileId, kept: &Kept, next: bool) -> Option<Vec<Breakpoint>> {
    let file = m.pdb.file(id);
    let line = match file.coded.get(file.coded.partition_point(|l| *l < kept.line)) {
        Some(l) if next || *l == kept.line => *l,
        _ => return None,
    };
    let kept = Kept::new(&file.source, line, file.right());
    let entries = m.pdb.lines.of(id, line).into_iter().flat_map(|c| c.entries);
    Some(entries.map(|e| Breakpoint { line: Some(kept.clone()), ..Breakpoint::at(Place::Module(m.name.to_lowercase(), e as u64)) }).collect()).filter(|v: &Vec<_>| !v.is_empty())
}

/// Whether a line is of the file with this path in a PDB, which lies `here`.
fn of_file(l: &Kept, path: &str, here: Option<&Path>) -> bool {
    l.path == path || here.is_some_and(|h| h.as_os_str().eq_ignore_ascii_case(&l.path))
}

/// The breakpoints of a file by line, each with its place and how it does.
pub(super) fn on_lines(app: &App, path: &str, here: Option<&Path>) -> Vec<(u32, Place, Dot)> {
    let now = app.debug.view();
    let view = now.as_ref().filter(|v| v.debugged());
    // Nothing stops in a program that is only looked at, as `Debugger::marks` has it beside the bytes.
    let waits = |p: &Place| now.as_ref().is_some_and(|v| v.only_looks_at(p));
    let one = |b: &Breakpoint, address: Option<u64>, error: &str| {
        let l = b.line.as_ref().filter(|l| b.trigger.runs() && of_file(l, path, here))?;
        let why = match &b.place {
            _ if b.lost => Some("The line is gone since the program was built".to_string()),
            _ if !error.is_empty() => Some(error.into()),
            p if waits(p) => Some("It waits for the debugger".into()),
            Place::Path(_) => Some("No PDB with this line is known".into()),
            Place::Module(m, _) if view.is_some() && address.is_none() => Some(format!("Waits until {m} loads")),
            _ => None,
        };
        Some((l.line, b.place.clone(), Dot { count: 1, on: b.enabled, conditional: !b.condition.is_empty(), why: why.map(Into::into) }))
    };
    match view {
        Some(v) => v.breakpoints.iter().filter_map(|b| one(&b.spec, b.address, &b.error)).collect(),
        None => app.debug.breakpoints.iter().filter_map(|b| one(b, None, "")).collect(),
    }
}

/// Lines that were set a moment ago are set in the other modules as well, or else they wait.
fn spread(app: &mut App, ctx: &Context) {
    let mut done = vec![];
    app.source.checks.reach.retain_mut(|(kept, known, job)| match job.poll() {
        Poll::Pending => true,
        Poll::Ready(found) => {
            done.push((kept.clone(), *known, found));
            false
        }
        Poll::Failed => {
            done.push((kept.clone(), *known, vec![]));
            false
        }
    });
    for (kept, known, found) in done {
        if found.is_empty() && !known {
            // A line is a name, and the engine asks for names again whenever a module loads.
            let name = super::short(&kept.path, kept.line);
            app.say(ctx, format!("No PDB with {name} is known yet. It stops there once one is"), false);
            add(app, Breakpoint { line: Some(kept), ..Breakpoint::at(Place::Path(format!("\"{name}\""))) });
            continue;
        }
        for f in found {
            app.source.near.keep(&f.name, f.path.as_deref().and_then(stamp), f.pdb);
            if let Some(p) = f.path {
                let now = stamp(&p);
                app.source.checks.files.insert(f.name.to_lowercase(), (p, now));
            }
            f.points.into_iter().for_each(|b| add(app, b));
        }
    }
}

/// Whether something is asked in the program's words.
fn asks(b: &Breakpoint) -> bool {
    say::shown(&b.condition).1 || say::log_shown(&b.log).1
}

/// Whether a type is spoken of, whose fields may be elsewhere by now.
fn of_types(app: &App, b: &Breakpoint) -> bool {
    let path = if let Place::Path(p) = &b.place { p.as_str() } else { "" };
    let mut words = [path, &b.condition, &b.log].into_iter().flat_map(|t| t.split(|c: char| !c.is_alphanumeric() && c != '_')).filter(|w| !w.is_empty());
    words.any(|w| app.docs.iter().any(|d| d.know.types.get(w).is_some()))
}

/// The words of a program mean more once a PDB is open or types are read, and something else once a type is
/// changed, so the engine gets the questions of breakpoints again. Those of a library are the first that are
/// understood late.
fn ask_again(app: &mut App) {
    let now: Vec<_> = app.docs.iter().map(|d| (d.id, d.lines.version, d.revision)).collect();
    let Some(view) = app.debug.view().filter(|v| v.debugged() && app.source.checks.asked != now) else { return };
    let mut late = false;
    let of_words: Vec<_> = view.breakpoints.iter().filter(|b| asks(&b.spec) || of_types(app, &b.spec)).collect();
    for b in of_words {
        if let Place::Module(m, _) = &b.spec.place && app.docs.iter().any(|d| d.lines.opening(m)) {
            late = true;
            continue;
        }
        let new = app.lowered(vec![b.spec.clone()]).remove(0).lowered;
        if new != Lowered::default() && new != b.spec.lowered {
            app.send(Command::ChangeBreakpoint(b.id, b.spec.clone()));
        }
    }
    if !late {
        app.source.checks.asked = now;
    }
}

/// Give breakpoints their line, and move those whose line is elsewhere since the program was built again.
pub(super) fn poll(app: &mut App, ctx: &Context) {
    spread(app, ctx);
    ask_again(app);
    let mut checks = std::mem::take(&mut app.source.checks);
    if let Some((start, job)) = checks.waiting.take() {
        let done = match job.poll() {
            Poll::Pending => {
                app.source.checks = Checks { waiting: Some((start, job)), ..checks };
                return;
            }
            Poll::Ready(done) => done,
            Poll::Failed => Held { moved: vec![], main: None, open: vec![] },
        };
        app.source.checks = Checks { ready: true, ..checks };
        app.source.main = done.main;
        for (name, file, pdb) in done.open {
            app.source.near.keep(&name, Some(file), pdb);
        }
        for (name, moved) in done.moved {
            tell(app, ctx, &name, &moved);
            let (Moved::To(all) | Moved::Unknown(all)) = moved;
            all.into_iter().for_each(|c| apply(app, c));
        }
        return app.act(ctx, start);
    }
    if let Some(changes) = jobs::take(&mut checks.job) {
        for c in changes {
            apply(app, c);
        }
    }
    // Nor does looking at a program change anything about them, whatever build it is.
    if checks.job.is_none() && !app.debug.looks() {
        let fresh = |m: &known::Module| m.open().is_some() && !m.checked;
        let mut look = vec![];
        let mut names = vec![];
        let memory = app.debug.memory_doc;
        // While the program runs its own modules count, since a file may be another build by now.
        let counts = |d: &&mut Doc| memory.is_none() || Some(d.id) == memory;
        for d in app.docs.iter_mut().filter(counts) {
            let old = d.buffer.changed_on_disk();
            for m in d.lines.modules.iter_mut() {
                if fresh(m) {
                    m.checked = true;
                    if let Some(p) = m.path() {
                        checks.files.insert(m.name.to_lowercase(), (p.into(), stamp(p).filter(|_| !old)));
                    }
                    checks.tried.retain(|t| !t.0.eq_ignore_ascii_case(&m.name));
                    names.push(m.name.clone());
                }
            }
            look.extend(d.lines.open());
        }
        let mut points: Vec<Breakpoint> = vec![];
        for p in all(app) {
            // A line that waits may be in what has just been opened.
            if matches!(p.spec.place, Place::Path(_)) && p.spec.line.is_some() && !names.is_empty() {
                points.push(p.spec);
                continue;
            }
            let Place::Module(name, rva) = &p.spec.place else { continue };
            let known = look.iter().any(|m| m.name.eq_ignore_ascii_case(name));
            let new = p.spec.line.is_none() && !checks.tried.contains(&(name.to_lowercase(), *rva));
            if p.spec.trigger == Trigger::Execute && known && (new || names.iter().any(|n| n.eq_ignore_ascii_case(name))) {
                checks.tried.insert((name.to_lowercase(), *rva));
                points.push(p.spec);
            }
        }
        if !points.is_empty() {
            checks.job = Some(Job::spawn(Doc::wake(ctx), move |_| check(&look, points)));
        }
    }
    app.source.checks = checks;
}

/// A breakpoint may have been changed or removed in the meantime. Then the user knows better.
fn apply(app: &mut App, c: Change) {
    let there = all(app);
    let Some(mut old) = c.was.iter().map(|w| there.iter().position(|p| p.spec == *w)).collect::<Option<Vec<_>>>() else { return };
    old.reverse();
    for b in c.now {
        match old.pop().map(|i| &there[i]) {
            Some(Point { id: Some(id), .. }) => app.send(Command::ChangeBreakpoint(*id, b)),
            Some(p) => app.debug.breakpoints.iter_mut().filter(|x| **x == p.spec).for_each(|x| *x = b.clone()),
            None => add(app, b),
        }
    }
    old.into_iter().for_each(|i| remove(app, &there[i]));
}

fn lost(was: &[Breakpoint]) -> Vec<Breakpoint> {
    was.iter().map(|b| Breakpoint { enabled: false, lost: true, ..b.clone() }).collect()
}

fn check(modules: &[known::Of], mut points: Vec<Breakpoint>) -> Vec<Change> {
    let mut out = vec![];
    while let Some(first) = points.pop() {
        if let (Place::Path(_), Some(kept)) = (&first.place, &first.line) {
            let here = Path::new(&kept.path);
            let mut now: Vec<Breakpoint> = modules.iter().filter_map(|m| on(m, m.pdb.like(&kept.path, Some(here))?, kept, true)).flatten().collect();
            now.iter_mut().for_each(|b| *b = Breakpoint { place: b.place.clone(), line: b.line.take(), ..first.clone() });
            if !now.is_empty() {
                out.push(Change { was: vec![first], now });
            }
            continue;
        }
        let Place::Module(name, _) = first.place.clone() else { continue };
        let Some(m) = modules.iter().find(|m| m.name.eq_ignore_ascii_case(&name)) else { continue };
        let mut was = vec![first];
        if was[0].line.is_some() {
            // One line may have several, which belong together.
            let alike = |b: &Breakpoint| b.line == was[0].line && matches!(&b.place, Place::Module(n, _) if n.eq_ignore_ascii_case(&name));
            let (mine, rest) = points.drain(..).partition(alike);
            points = rest;
            was.extend::<Vec<_>>(mine);
        }
        let now = again(m, &name, &was);
        if now != was {
            out.push(Change { was, now });
        }
    }
    out
}

/// The breakpoints of a line as they have to be in the program there is now.
fn again(m: &known::Of, name: &str, was: &[Breakpoint]) -> Vec<Breakpoint> {
    let lines = &m.pdb.lines;
    let rva = |b: &Breakpoint| if let Place::Module(_, rva) = b.place { u32::try_from(rva).ok() } else { None };
    let Some(kept) = &was[0].line else {
        let at = rva(&was[0]).and_then(|r| lines.at(r));
        let line = at.map(|at| {
            let l = &at.levels[at.fresh()];
            let file = m.pdb.file(l.file);
            Kept::new(&file.source, l.line, file.right())
        });
        return vec![Breakpoint { line, ..was[0].clone() }];
    };
    let lost = || lost(was);
    let Some(id) = lines.file(&kept.path) else { return lost() };
    let file = m.pdb.file(id);
    let stands = |b: &Breakpoint| rva(b).and_then(|r| lines.at(r)).is_some_and(|at| at.levels.iter().any(|l| l.file == id && l.line == kept.line));
    let line = match kept.again(&file.source, file.right()) {
        Again::Same if was.iter().all(|b| stands(b) && !b.lost) => return was.to_vec(),
        Again::Same => kept.line,
        Again::Moved(line) => line,
        Again::Lost => return lost(),
    };
    let entries: Vec<u32> = lines.of(id, line).into_iter().flat_map(|c| c.entries).collect();
    if entries.is_empty() {
        return lost();
    }
    let kept = Kept::new(&file.source, line, file.right());
    let like = |i: usize| {
        let b = was.get(i).unwrap_or(&was[0]).clone();
        // What was set aside only because its line was gone is back.
        Breakpoint { enabled: b.enabled || b.lost, lost: false, ..b }
    };
    entries.iter().enumerate().map(|(i, e)| Breakpoint { place: Place::Module(name.into(), *e as u64), line: Some(kept.clone()), ..like(i) }).collect()
}

// ---------------------------------------------------------------- Before a program runs

/// A file that is another one than when the breakpoints in it were set, or whose PDB is needed to
/// understand what they ask.
struct Rebuilt {
    name: String,
    path: PathBuf,
    /// It is certain that they stood in another build.
    other: bool,
    now: Stamp,
    options: Options,
    roots: Roots,
    points: Vec<Breakpoint>,
}

/// See `source::hold_back`. Once the program runs it is too late: it may be past its lines by the time
/// its PDB is open, and an old address can lie in the middle of an instruction.
pub(super) fn hold_back(app: &mut App, ctx: &Context, start: &Action) -> bool {
    if std::mem::take(&mut app.source.checks.ready) {
        return false;
    }
    let mut all: HashMap<String, Vec<Breakpoint>> = HashMap::new();
    for b in &app.debug.breakpoints {
        if let (Place::Module(name, _), Trigger::Execute, true) = (&b.place, b.trigger, b.line.is_some()) {
            all.entry(name.to_lowercase()).or_default().push(b.clone());
        }
    }
    let mut look = vec![];
    for (name, points) in all {
        let named = |p: &&PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&name));
        let doc = |p: &Path| app.docs.iter().find(|d| d.buffer.path.as_deref() == Some(p));
        let was = app.source.checks.files.get(&name);
        let program = if let Action::Launch(l) = start { Some(&l.program).filter(named) } else { None };
        let open = app.docs.iter().filter_map(|d| d.buffer.path.as_ref()).find(named);
        let beside = || if let Action::Launch(l) = start { l.program.parent().map(|f| f.join(&name)).filter(|p| p.is_file()) } else { None };
        let Some(path) = program.or(was.map(|w| &w.0)).or(open).cloned().or_else(beside) else { continue };
        let Some(now) = stamp(&path) else { continue };
        // Breakpoints that were set in a file that is still shown as it was before are old as well.
        let stale = doc(&path).is_some_and(|d| d.buffer.changed_on_disk());
        let known = was.filter(|w| w.0 == path).and_then(|w| w.1);
        let open = app.doc().is_some_and(|d| d.lines.open().iter().any(|m| m.name.eq_ignore_ascii_case(&name)));
        let unread = !open && points.iter().any(asks) && !app.source.near.has(&name, now);
        if known == Some(now) && !stale && !unread {
            continue;
        }
        let project = app.project_of(&path);
        let options = match doc(&path) {
            Some(d) => d.symbols_from.clone(),
            None => Options { chosen: project.and_then(|p| p.pdb.clone()), folders: app.settings.symbol_folders.clone(), cache: app::symbol_cache(), grounds: project.map(|p| p.roots.folders.clone()).unwrap_or_default() },
        };
        look.push(Rebuilt { other: known.is_some_and(|k| k != now) || stale, now, options, roots: project.map(|p| p.roots.clone()).unwrap_or_default(), points, name: name.clone(), path: path.clone() });
        app.source.checks.files.insert(name, (path, Some(now)));
    }
    let main = if let Action::Launch(l) = start { Some(l).filter(|l| l.first_stop == FirstStop::Main) } else { None };
    let main = main.map(|l| Main::new(app, &l.program, look.iter().any(|r| r.path == l.program)));
    if look.is_empty() && main.is_none() {
        return false;
    }
    // One that is only looked at stays until the debugger is there.
    if app.debug.debugged() {
        // As with every other start, the last program ends here.
        app.debug.session = None;
    }
    app.source.checks.waiting = Some((start.clone(), Job::spawn(Doc::wake(ctx), move |t| {
        let mut held = Held { moved: vec![], main: None, open: vec![] };
        for r in look {
            match near::open(&r.path, &r.options, r.roots, t).map(|m| known::Of { name: r.name.clone(), ..m }) {
                Some(m) => {
                    m.pdb.lines.warm();
                    held.open.push((r.name.clone(), r.now, m.pdb.clone()));
                    held.moved.push((r.name, Moved::To(check(&[m], r.points))));
                }
                None if r.other => held.moved.push((r.name, Moved::Unknown(vec![Change { now: lost(&r.points), was: r.points }]))),
                None => {}
            }
        }
        held.main = main.and_then(|m| m.find(t));
        held
    })));
    true
}

fn tell(app: &mut App, ctx: &Context, name: &str, moved: &Moved) {
    let (text, bad) = match moved {
        Moved::To(all) => {
            let lost = all.iter().flat_map(|c| &c.now).filter(|b| b.lost).count() as u64;
            let there = all.iter().filter(|c| !c.now[0].lost).count() as u64;
            let mut said = vec![];
            if there > 0 {
                said.push(format!("{} moved along", plural(there, "breakpoint", "breakpoints")));
            }
            if lost > 0 {
                said.push(format!("{} off, because the line is gone", plural(lost, "breakpoint is", "breakpoints are")));
            }
            if said.is_empty() {
                return;
            }
            (said.join(", "), lost > 0)
        }
        Moved::Unknown(_) => ("its breakpoints are off, because no PDB says where their lines are".into(), true),
    };
    app.say(ctx, format!("{name} was built again: {text}"), bad);
}

/// Whether a text is a line like `player.cpp:25` and nothing else.
pub fn is_line(text: &str) -> bool {
    let plain = |t: &str| t.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c));
    text.trim().rsplit_once(':').is_some_and(|(file, line)| line.parse::<u32>().is_ok() && plain(file) && file.rsplit_once('.').is_some_and(|(name, end)| !name.is_empty() && end.starts_with(char::is_alphabetic)))
}

/// The address of `player.cpp:25`, as an expression.
pub fn named(doc: &Doc, name: &str) -> Option<String> {
    let (file, line) = name.rsplit_once(':')?;
    let line: u32 = line.parse().ok()?;
    // Letters first, since every name in a question comes by here.
    let ends = |f: &String| f.len() >= file.len() && f.is_char_boundary(f.len() - file.len()) && f[f.len() - file.len()..].eq_ignore_ascii_case(file) && (f.len() == file.len() || f[..f.len() - file.len()].ends_with(['/', '\\']));
    let find = |own: bool| {
        doc.lines.modules.iter().filter_map(|m| Some((m, m.open()?))).find_map(|(m, l)| {
            let lines = &l.pdb.lines;
            let mut files = lines.files().iter().zip(0..).filter(|(f, _)| ends(f) && ground::whose(f).is_none() == own);
            // As with a breakpoint, the next line that has code.
            let next = |id| lines.coded(id).into_iter().find(|l| *l >= line);
            let entry = files.find_map(|(_, id)| lines.of(id, next(id)?).into_iter().flat_map(|c| c.entries).min())?;
            Some(format!("\"{}\"+{entry:X}", m.name))
        })
    };
    find(true).or_else(|| find(false))
}
