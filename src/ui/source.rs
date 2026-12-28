//! Text beside bytes and beside code: the pane that shows it, and what it tells the other views.
//!
//! The text itself and what it means come from `re::source`. Nobody else opens a PDB for its lines: they
//! ask `lines`, `line_at` or `variable`.
use super::{
    app::App,
    commands::Cmd,
    doc::{Action, Doc},
    panes::{self, Hold, Pane, View},
};
use crate::{
    dbg::{Breakpoint, Place, Reason, Status, moment::Moment},
    re::{
        know::Locals,
        source::{Headers, Lines, say::Spot},
        sym::DebugState,
    },
};
use eframe::egui::{Context, Id, Rect, Ui};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

mod boxes;
mod find;
mod follow;
mod keys;
mod known;
mod names;
mod near;
mod pane;
mod points;
pub mod say;
mod start;
mod pseudo;
mod text;
pub(super) mod tree;
pub(super) mod values;

pub use known::Known;
pub use points::is_line;
pub use start::{begin, first, folder, has_main, main_at, press, theirs};
pub use pseudo::can as has_pseudocode;
pub(super) use pseudo::{begin as function_at, written};

/// Kept with the app, as `App::source`, since a text outlives the file that led to it.
#[derive(Default)]
pub struct State {
    /// The user last worked in a text, and not in the listing.
    pub last: bool,
    /// What each pane shows, by pane and document.
    shown: HashMap<(u64, u64), follow::Shown>,
    /// The index of the headers of Windows, made when first needed.
    headers: Arc<OnceLock<Headers>>,
    step: Option<keys::Step>,
    /// The program goes on once it has left this code, the rest of the line it stood at in this stop.
    resume: Option<(u64, Vec<Range<u64>>)>,
    /// The places of a line that the program runs to, since this stop.
    sought: Option<(u64, Vec<u64>)>,
    checks: points::Checks,
    /// The line that the program stands on, and what it was looked up for.
    line: Option<(keys::For, String)>,
    /// Modules that are not open, with the lines they have.
    near: Arc<near::Near>,
    /// The program that the command line has named, and whether its text was put into view.
    named: Option<(PathBuf, bool)>,
    /// Where `main` begins, for the program that starts now.
    main: Option<Breakpoint>,
    /// The source has made way for the listing or the pseudocode in the same place, as there was no text any more.
    away: Option<Away>,
    pub pseudo: pseudo::State,
}

/// The text gave its place to code that has none.
struct Away {
    doc: u64,
    /// The view that stands there now.
    view: View,
    /// Where the text was last, and the stop then.
    from: Option<u64>,
    stop: Option<follow::Stop>,
}

impl State {
    /// The keyboard is in this one of the views that F10 and F11 go by.
    pub fn turned_to(&mut self, v: View) {
        (self.last, self.pseudo.last) = (v == View::Source, v == View::Pseudo);
    }

    /// Whether a program is still leaving a line, to go on by itself from there.
    pub fn resuming(&self) -> bool {
        self.resume.is_some()
    }
}

/// What a definition is asked for. Offsets are those of the file, addresses those of its `image`.
#[derive(Clone, PartialEq, Debug)]
pub enum Of {
    /// A type by its name, and nothing that is one.
    Type(String),
    /// A field of a type, such as `Header.Size`, in the one that begins at this offset.
    Field { ty: String, path: String, at: u64 },
    /// Whatever the byte at this offset belongs to.
    Bytes(u64),
    /// The line of the instruction at this address.
    Insn(u64),
    /// The type of a variable, by its name in the text for the instruction at this address.
    Variable { name: String, at: u64 },
}

/// The line that an instruction was made from.
#[derive(Clone, PartialEq, Debug)]
pub struct At {
    /// The whole path, as the PDB has it.
    pub file: Arc<str>,
    pub line: u32,
    /// What it says. Empty without the file.
    pub text: Arc<str>,
}

impl At {
    pub fn short(&self) -> String {
        short(&self.file, self.line)
    }
}

/// Such as `main.cpp:42`.
pub fn short(file: &str, line: u32) -> String {
    format!("{}:{line}", file.rsplit(['/', '\\']).next().unwrap_or_default())
}

// ---------------------------------------------------------------- For the other views

/// The PDB that covers an address of a document, and the address as that counts.
pub fn lines(doc: &Doc, va: u64) -> Option<(Arc<Lines>, u32)> {
    let (_, l, rva) = doc.lines.at(va)?;
    (!l.pdb.lines.files().is_empty()).then(|| (l.pdb.lines.clone(), rva))
}

/// The line of an instruction, the innermost where functions are inlined. The listing asks for every
/// instruction in every frame, so it must cost next to nothing: `None` until it is known.
/// For the caller of something ask one byte before the address it returns to.
pub fn line_at(doc: &Doc, va: u64) -> Option<At> {
    doc.lines.line(va)
}

/// Whether the source of the function around an instruction is here.
pub fn has_text(doc: &Doc, va: u64) -> bool {
    let of = || {
        let (_, l, rva) = doc.lines.at(va)?;
        let at = l.pdb.lines.at(rva)?;
        l.pdb.file(at.levels.last()?.file).text().map(|_| ())
    };
    of().is_some()
}

/// Whether an instruction belongs to the line that is pointed at.
pub fn lit(doc: &Doc, va: u64) -> bool {
    doc.lines.lit.iter().any(|r| r.contains(&va))
}

/// The files that the document was built from, for the palette.
pub fn files(doc: &Doc) -> &Arc<Vec<String>> {
    &doc.lines.files
}

/// The name of such a file without its folder.
pub fn name_of(file: &str) -> &str {
    file.rsplit(['/', '\\']).next().unwrap_or(file)
}

/// What a variable is at a place, as an expression for `Ask`, such as `dword [rsp+38]`. Of something
/// larger than a number it is the address, as for an array in C.
pub fn variable(doc: &Doc, at: &Place, name: &str) -> Option<String> {
    plain(doc, at, name).or_else(|| points::named(doc, name)).or_else(|| say::lowered(doc, at, name))
}

fn plain(doc: &Doc, at: &Place, name: &str) -> Option<String> {
    let (pdb, rva, base) = say::there(doc, at)?;
    let all = pdb.lines.variables(rva);
    let level = pdb.lines.at(rva).map_or(0, |at| at.fresh());
    // What a reference means is what it leads to, which has a type to be read by.
    let v = all.iter().find(|v| v.name == name && v.level == level).filter(|v| !v.lost && !v.refers)?;
    let address = match v.spot(&base).ok()? {
        Spot::At(at) => at,
        Spot::Value(v) => return Some(v),
    };
    Some(match v.size {
        1 => format!("byte [{address}]"),
        2 => format!("word [{address}]"),
        4 => format!("dword [{address}]"),
        8 => format!("qword [{address}]"),
        _ => address,
    })
}

/// Whether the text around the call that is shown is still being read.
pub(super) fn looking(doc: &Doc, m: &Moment) -> bool {
    let stop = doc.lines.stop.filter(|s| (s.stop, s.frame) == (m.view.stop, m.frame));
    // Before the next frame nobody knows where a new stop is.
    stop.is_none_or(|s| doc.lines.at(s.va).is_some_and(|(_, l, rva)| l.scenes.waits(&rva)))
}

/// Names of stack slots, for `Knowledge::locals`. Asked whenever that is made anew.
pub fn locals(known: &Known) -> Option<Arc<dyn Locals>> {
    known.locals()
}

/// What "Copy address" puts into the clipboard, with the line it was made from.
pub fn copied(doc: &Doc, va: u64) -> String {
    match line_at(doc, va) {
        Some(l) => format!("{va:X} {}", l.short()),
        None => format!("{va:X}"),
    }
}

// ---------------------------------------------------------------- For the app

/// Called for every frame, once the program has been looked at. Opens the PDBs of what is shown, and
/// fills in `Breakpoint::line` or moves a breakpoint to where its line is now.
pub fn poll(app: &mut App, ctx: &Context) {
    let view = app.debug.view();
    for i in 0..app.docs.len() {
        let mut known = std::mem::take(&mut app.docs[i].lines);
        known.near = app.source.near.clone();
        let doc = &app.docs[i];
        let snap = || doc.buffer.snapshot();
        let mut wanted = vec![];
        let mut held = vec![];
        if let Some((l, v)) = doc.live.as_ref().zip(view.as_ref()) {
            held.extend(l.files(v).map(|(m, f)| (m, f, move || f.snap.clone())));
            known.main = v.main().map(|m| m.base..m.base + m.size);
        }
        for (m, f, snap) in &held {
            if let DebugState::Loaded { id, from, .. } = &f.facts.debug.state {
                wanted.push(known::Wanted { name: &m.name, base: m.base, size: m.size, path: Some(&m.path), from, id, image: &f.image, snap });
            }
        }
        if let (None, DebugState::Loaded { id, from, .. }, Some(image)) = (&doc.live, &doc.know.debug, &doc.image) {
            let size = image.span().map_or(0, |s| s.end.saturating_sub(image.base));
            wanted.push(known::Wanted { name: &doc.name, base: image.base, size, path: doc.buffer.path.as_deref(), from, id, image, snap: &snap });
        }
        let roots = |p: &Path| app.project_of(p).map(|p| p.roots.clone());
        let share = |from: &Path, id: &_| {
            let all = app.docs.iter().map(|d| d.lines.share(from, id));
            all.reduce(|a, b| if matches!(a, known::Shared::No) { b } else { a }).unwrap_or(known::Shared::No)
        };
        let renamed = known.sync(ctx, &wanted, &roots, &share, doc.revision);
        known.poll(ctx);
        // What was pointed at in the frame before, for the views that are drawn before the text.
        let pointed = std::mem::take(&mut known.pointed);
        if known.lit != pointed {
            known.lit = pointed;
            ctx.request_repaint();
        }
        // The call that is shown, for everything that asks what a name means in it.
        known.stop = keys::stop(app, &app.docs[i]);
        known.look();
        app.docs[i].lines = known;
        if renamed {
            app.docs[i].reassemble(ctx);
        }
    }
    let docs = &mut app.docs;
    app.source.shown.retain(|(pane, id), s| {
        let Some(d) = docs.iter_mut().find(|d| d.id == *id) else { return false };
        s.arrive(Some(&*d));
        if let Some(r) = s.chosen.take() {
            d.show(r, true, ctx.input(|i| i.time));
            ctx.request_repaint();
            // The text stays what it is, also on a field with a definition of its own.
            if *pane == View::Source.id() {
                s.place = Some(d.newest().0);
            }
        }
        true
    });
    points::poll(app, ctx);
    keys::poll(app);
    app.debug.state.line = keys::line(app);
    start::poll(app, ctx);
    pseudo::poll(app);
    make_way(app, ctx);
}

/// The text of a place exists somewhere, and only the user can know where.
fn missing(app: &mut App, ctx: &Context, file: &str) {
    let offer = super::chrome::Offer { label: "Find it…".into(), actions: vec![Action::FindSource(file.into())] };
    app.offer(ctx, format!("{} is not here, so this is the code", name_of(file)), Some(offer));
}

/// The file that the function around an instruction was written in, if its PDB names one that is not here.
fn wanted(doc: &Doc, va: u64) -> Option<String> {
    let (_, l, rva) = doc.lines.at(va)?;
    let file = l.pdb.file(l.pdb.lines.at(rva)?.levels.last()?.file);
    file.text().is_none().then(|| file.source.path.to_string())
}

/// Where the source stands in front of the code, an empty page would only hide what the program does. The listing or
/// the pseudocode comes to the front until there is a text again: at the next stop, or on the way back. Whoever
/// brings either to the front by hand is left alone.
fn make_way(app: &mut App, ctx: &Context) {
    let Some((id, at, stop)) = app.doc().map(|d| (d.id, d.newest().0, keys::stop(app, d))) else { return };
    let front = |app: &App| app.panes.neighbours(View::Source).map(|(front, _)| front);
    if let Some(a) = app.source.away.take_if(|a| a.doc == id) {
        if front(app) != Some(a.view) {
            return;
        }
        let back = a.stop != stop || a.from == Some(at);
        if !back {
            app.source.away = Some(a);
        } else if app.doc().is_some_and(|d| d.va(at).is_some_and(|va| has_text(d, va))) {
            let view = a.view;
            app.arrange(move |p, _| p.instead(view, View::Source));
        } else {
            app.source.away = Some(Away { stop, ..a });
        }
        return;
    }
    let Some(s) = app.source.shown.get_mut(&(View::Source.id(), id)) else { return };
    let from = s.text_at;
    if std::mem::take(&mut s.lost)
        && let Some((View::Source, others)) = app.panes.neighbours(View::Source)
        && let Some(view) = others.into_iter().next()
    {
        // Whoever steps through the program need not be told each time.
        let offer = s.wants().filter(|_| s.same_stop(stop));
        app.source.away = Some(Away { doc: id, view, from, stop });
        if let Some(file) = offer {
            let ctx = ctx.clone();
            missing(app, &ctx, &file);
        }
        app.arrange(move |p, _| p.instead(View::Source, view));
    }
}

/// The user is back from somewhere else, where files may have been edited.
pub fn again(app: &mut App) {
    app.docs.iter_mut().for_each(|d| d.lines.again());
}

/// Whether anything is being read in the background.
pub fn busy(app: &App) -> bool {
    app.source.checks.busy() || app.source.pseudo.shown.values().any(|s| s.busy()) || app.source.shown.values().any(|s| s.busy()) || app.docs.iter().any(|d| d.lines.busy())
}

/// Whether F10 and F11 go by line, because the user last worked in a text. The run bar says so.
pub fn by_line(app: &App) -> bool {
    app.source.last || app.source.pseudo.last
}

/// A step by line, `into` calls or over them. Called where `by_line` says so.
pub fn step(app: &mut App, ctx: &Context, into: bool) {
    if app.source.last { keys::step(app, ctx, into) } else { pseudo::keys::step(app, into) }
}

/// A command given to a pane that shows a text: F9, run to cursor, go on from here, siblings, copying.
/// `false` leaves it to its owner, as for the bytes or code that the pane is at.
pub fn does(app: &mut App, ctx: &Context, p: &Pane, cmd: Cmd) -> bool {
    if p.view == View::Pseudo {
        return with_pseudo(app, p, |app, s| pseudo::keys::does(app, ctx, s, cmd)).unwrap_or(false);
    }
    with(app, p, |app, s| keys::does(app, ctx, s, cmd)).unwrap_or(false)
}

/// Do something with what a pane shows of the active file.
fn with<R>(app: &mut App, p: &Pane, f: impl FnOnce(&mut App, &mut follow::Shown) -> R) -> Option<R> {
    let key = (p.id, app.doc()?.id);
    let mut s = app.source.shown.remove(&key)?;
    let r = f(app, &mut s);
    app.source.shown.insert(key, s);
    Some(r)
}

fn with_pseudo<R>(app: &mut App, p: &Pane, f: impl FnOnce(&mut App, &mut pseudo::Shown) -> R) -> Option<R> {
    let key = (p.id, app.doc()?.id);
    let mut s = app.source.pseudo.shown.remove(&key)?;
    let r = f(app, &mut s);
    app.source.pseudo.shown.insert(key, s);
    Some(r)
}

/// The user has shown where a file of the PDB of this document is.
pub fn found(app: &mut App, ctx: &Context, doc: u64, file: &str, picked: &Path) {
    let program = app.docs.iter().find(|d| d.id == doc).and_then(|d| match &d.live {
        Some(_) => d.lines.program_of(file),
        None => d.buffer.path.clone(),
    });
    if let Some(p) = program {
        app.edit_file(ctx, &p, |p| p.roots.learn(file, picked));
    }
}

/// Whether a program that is about to run has to wait, because it was built again and its breakpoints
/// are still where their lines were. It is started later then.
pub fn hold_back(app: &mut App, ctx: &Context, start: &Action) -> bool {
    points::hold_back(app, ctx, start)
}

pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    if cmd == Cmd::Pseudocode {
        app.act(ctx, Action::Reveal(View::Pseudo));
        return true;
    }
    if cmd != Cmd::Definition {
        return false;
    }
    let of = app.doc().map(|d| {
        let at = d.focus().start;
        d.va(at).filter(|_| d.in_code()).map_or(Of::Bytes(at), Of::Insn)
    });
    if let Some(of) = of {
        app.act(ctx, Action::Definition(of));
    }
    true
}

/// Carries out `Action::Definition` and `Action::Line`, in the pane that follows.
pub fn act(app: &mut App, ctx: &Context, action: Action) {
    let goal = match action {
        Action::Definition(of) => follow::Goal::Of(of),
        Action::Line { file, line } => follow::Goal::Line { file, line },
        _ => return,
    };
    let Some(doc) = app.doc() else { return };
    let (id, place) = (doc.id, doc.newest().0);
    let stop = keys::stop(app, doc);
    let s = app.source.shown.entry((View::Source.id(), id)).or_default();
    s.lead = matches!(goal, follow::Goal::Line { .. });
    s.go(goal);
    s.stands(place, stop);
    // The pane shows something of the active file.
    app.keep();
    app.act(ctx, Action::Reveal(View::Source));
}

// ---------------------------------------------------------------- The pane

/// What has the keyboard while the pane does. Different in each pinned pane.
pub(super) fn text_id(v: View) -> Id {
    panes::id(if v == View::Pseudo { "pseudo-text" } else { "source-text" })
}

/// What the text is of, for the title.
pub fn title(app: &App, p: &Pane) -> String {
    let of = || {
        let doc = app.file_of(p).and_then(|id| app.docs.iter().find(|d| d.id == id))?;
        if p.view == View::Pseudo {
            return Some(pseudo::title(doc, app.source.pseudo.shown.get(&(p.id, doc.id))?));
        }
        Some(pane::title(app, doc, app.source.shown.get(&(p.id, doc.id))?))
    };
    of().unwrap_or_default()
}

/// The function in a pane with source or pseudocode, by its name.
pub fn function(app: &App, p: &Pane) -> Option<String> {
    let doc = app.file_of(p).and_then(|id| app.docs.iter().find(|d| d.id == id))?;
    if p.view == View::Source {
        return pane::function(app.source.shown.get(&(p.id, doc.id))?);
    }
    pseudo::function(doc, app.source.pseudo.shown.get(&(p.id, doc.id))?)
}

/// The texts that follow the active file go to where the program stands, also if they were there before. So does the
/// one that asks.
pub fn return_to(app: &mut App) {
    let Some(id) = app.doc().map(|d| d.id) else { return };
    let asks = app.views.asking.as_ref().map(|p| p.id);
    for pane in [Some(View::Source.id()), Some(View::Pseudo.id()), asks].into_iter().flatten() {
        if let Some(s) = app.source.shown.get_mut(&(pane, id)) {
            s.return_to();
        }
        if let Some(s) = app.source.pseudo.shown.get_mut(&(pane, id)) {
            s.return_to();
        }
    }
}

/// The pseudocode in a pane of the active file.
pub fn pseudocode(app: &App, pane: u64) -> Option<&str> {
    Some(&app.source.pseudo.shown.get(&(pane, app.doc()?.id))?.page.as_ref()?.pseudo.text)
}

/// The controls in the title. Returns where they begin.
pub fn tools(app: &mut App, ui: &mut Ui, rect: Rect, p: &Pane) -> f32 {
    if p.view == View::Pseudo {
        return with_pseudo(app, p, |app, s| pseudo::tools(app, ui, rect, s)).unwrap_or(rect.right());
    }
    with(app, p, |app, s| pane::tools(app, ui, rect, s)).unwrap_or(rect.right())
}

fn calls(app: &App, doc: &Doc, stop: follow::Stop) -> follow::Calls {
    let look = app.debug.look();
    let Some(v) = look.moment.map(|m| &m.view) else { return Default::default() };
    let name = || {
        let ip = v.ip()?;
        let known = doc.image.as_ref().and_then(|i| i.locate(stop.va));
        known.or_else(|| v.module_at(ip).map(|m| format!("{}+{:X}", m.name, ip - m.base)))
    };
    let said = || {
        let name = name().unwrap_or("this code".into());
        let name = name.rsplit_once('+').filter(|n| u64::from_str_radix(n.1, 16).is_ok()).map_or(&*name, |n| n.0);
        if matches!(v.status, Status::Stopped(Reason::Exception { .. })) { format!("Thrown in {name}, called from here") } else { format!("{name} was called from here") }
    };
    let place = doc.newest().0;
    let code = doc.image.as_ref().and_then(|i| i.section_at(place)).is_some_and(|s| s.exec);
    let lying = look.moment.filter(|_| !code).and_then(|m| values::Here::new(doc, m)?.mark(place));
    follow::Calls { ips: v.frames.iter().map(|f| f.ip).collect(), blame: look.story.and_then(|s| s.blame), top: (stop.frame == 0).then(|| (stop.va, said())), lying }
}

/// The text for what the cursor of the active file is at, which is that of the pane.
pub fn show(app: &mut App, ui: &mut Ui, p: &Pane, actions: &mut Vec<Action>) {
    if p.view == View::Pseudo {
        return pseudo::show(app, ui, text_id(p.view), p, actions);
    }
    let doc = &app.docs[app.active];
    let key = (p.id, doc.id);
    let stop = keys::stop(app, doc);
    let calls = stop.map(|s| calls(app, doc, s)).unwrap_or_default();
    let mut s = app.source.shown.remove(&key).unwrap_or_else(|| {
        // A pane that was just pinned goes on with what the one that follows shows.
        app.source.shown.get(&(View::Source.id(), doc.id)).filter(|s| s.place == Some(doc.newest().0)).map(follow::Shown::like).unwrap_or_default()
    });
    s.follow(ui.ctx(), doc, p.hold != Hold::Follow, stop, &calls, &app.source.headers, || near::Search::new(app));
    pane::show(app, ui, text_id(p.view), &mut s, stop, actions);
    app.source.shown.insert(key, s);
}
