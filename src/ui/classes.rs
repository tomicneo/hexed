//! Classes laid over memory: what is where in an object, with its values as they are now.
//!
//! The C text in `Project.source` is all there is to know about a class. The pane shows it field by field,
//! and `commit` changes it there. Everything here is about `subject`, which is not always the active file.
use super::{
    app::App,
    commands::{Cmd, NEEDS},
    debug::names,
    doc::{Action, Doc},
    look::Look,
    panes, session,
    widgets::{menu_item, ph},
};
use crate::{
    core::ask::Value,
    re::{
        flow,
        types::{Kind, Type},
    },
};
use eframe::egui::{Context, Rect, Ui};
use std::path::Path;

pub mod commit;
pub mod draw;
pub mod edit;
pub mod guess;
pub mod keys;
pub mod memory;
pub mod menu;
pub mod model;
pub mod objects;
pub mod rows;
pub mod share;
pub mod who;

pub use model::{Act, For, Home, Pane};

/// Not saved. What is worth keeping is in the project.
#[derive(Default)]
pub struct State {
    /// Taken out of the app while it is drawn. Nothing else is.
    pub pane: Pane,
    pub history: commit::History,
    /// The dialog for importing or exporting.
    pub share: Option<share::Dialog>,
}

impl State {
    /// Whether the key for a breakpoint is about a field.
    pub(super) fn watching(&self, ctx: &Context) -> bool {
        self.pane.watching.is_some() && self.pane.watching == ctx.memory(|m| m.focused())
    }
}

/// The document that the classes are about: the memory of the program as long as that lives and the
/// active file is one of its own, else the active file.
pub fn subject(app: &App) -> Option<u64> {
    let d = app.doc()?;
    let memory = app.debug.memory_doc.filter(|id| app.debug.view().is_some_and(|v| v.alive()) && app.docs.iter().any(|d| d.id == *id));
    Some(memory.filter(|id| *id == d.id || !app.debug.look().on(d).modules.is_empty()).unwrap_or(d.id))
}

/// Where the classes of a document are kept.
pub fn home(app: &App, doc: u64) -> Option<Home> {
    let d = app.docs.iter().find(|d| d.id == doc)?;
    if d.live.is_none() {
        return Some(Home::Doc(doc));
    }
    let view = app.debug.view()?;
    // As `Live::translate` says it of declarations.
    let path = view.main().map(|m| m.path.clone()).filter(|p| !p.as_os_str().is_empty());
    Some(path.map_or(Home::Own(doc), Home::File))
}

/// Whether the classes are those of a program that is only looked at. Its fields are read and written, but
/// nothing tells who else does that.
fn only_looks(app: &App) -> bool {
    let doc = subject(app).and_then(|id| app.docs.iter().find(|d| d.id == id));
    app.debug.look().looks_here(doc)
}

/// Draw the pane. The subject is the active file meanwhile.
pub(super) fn show(app: &mut App, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
    let mut pane = std::mem::take(&mut app.classes.pane);
    pane.drawn = true;
    // Only what is asked for changes anything, so the app can be lent out for reading.
    draw::show(app, ui, rect, &mut pane, actions);
    app.classes.pane = pane;
}

/// Its pane has got the keyboard.
pub(super) fn enter(app: &mut App, ctx: &Context) {
    draw::enter(app, ctx);
}

/// Once a frame, before anything is drawn.
pub(super) fn tend(app: &mut App, ctx: &Context) {
    // Nobody looks, so nobody needs to know what changes.
    if !std::mem::take(&mut app.classes.pane.drawn) || app.debug.view().is_none_or(|v| !v.alive()) {
        app.classes.pane.watch = None;
    }
    commit::tend(app, ctx);
    objects::tend(app, ctx);
    edit::tend(app, ctx);
    who::tend(app, ctx);
    draw::tend(app);
}

pub(super) fn overlays(app: &mut App, ctx: &Context, actions: &mut Vec<Action>) {
    share::show(app, ctx, actions);
}

/// Whether a file that was dropped has classes in it, and is not one to look into.
pub(super) fn takes(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["rcnet", "reclass"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Take in classes from a file of ReClass, after showing what is in it.
pub(super) fn import(app: &mut App, ctx: &Context, path: &Path) {
    share::import(app, ctx, path);
}

/// A command given while the pane has the keys. `false` leaves it to its owner. All that would change or
/// move in the bytes is taken, also when there is nothing to do: nobody means them here.
pub(super) fn does(app: &mut App, ctx: &Context, pane: &panes::Pane, cmd: Cmd) -> bool {
    use Cmd::*;
    if pane.view != panes::View::Classes {
        return false;
    }
    match cmd {
        Undo | Redo | SelectAll | Back | Forward | NextSibling | PrevSibling | Follow | Rename | AddNote | Bookmark | InterpretAs | Find | Goto | Definition | ToggleBreakpoint | BreakOnWrite | BreakOnUse | WhoWrites | WhoUses => {
            if let Some(what) = keys::of(cmd) {
                keys::carry_out(app, ctx, what);
            }
        }
        Transform | Nop | Untype | UniqueSignature | ToggleInsert | Revert | Paste | Signature => app.say(ctx, "This is about bytes. Go to them first", true),
        _ => return false,
    }
    true
}

pub(super) fn act(app: &mut App, ctx: &Context, act: Act) {
    commit::act(app, ctx, act);
}

/// Why a command about classes cannot be used now.
pub fn possible(app: &App, cmd: Cmd) -> Result<(), &'static str> {
    match cmd {
        // The picker comes first there, and what is chosen says the rest.
        Cmd::ImportClasses => Ok(()),
        _ if app.docs.is_empty() => Err("Open a file or start a program first"),
        Cmd::ClassHere if app.doc().is_none_or(|d| d.va(d.view.cursor).is_none()) => Err("There is no address here"),
        Cmd::WhoWrites | Cmd::WhoUses if only_looks(app) => Err(NEEDS),
        Cmd::WhoWrites | Cmd::WhoUses | Cmd::WorkOutFields if app.classes.pane.focus.is_none() => Err("Choose a field in Classes first"),
        _ => Ok(()),
    }
}

/// What another view wants to see in the pane.
#[derive(Clone, PartialEq, Debug)]
pub enum Go {
    /// An object of the program, whichever file is in front.
    Program { at: String, ty: String },
    /// What begins at this offset of the active file.
    Here(u64, String),
    /// An object of this class.
    Of(String),
}

/// Show it, and give the pane the keyboard.
pub(super) fn go(app: &mut App, ctx: &Context, to: Go) {
    match to {
        Go::Program { at, ty } => {
            // Beside a file that has nothing to do with the program, the pane is about that file.
            let memory = app.debug.memory_doc.filter(|id| subject(app) != Some(*id));
            if let Some(i) = memory.and_then(|id| app.docs.iter().position(|d| d.id == id)) {
                app.act(ctx, Action::Activate(i));
            }
            commit::act(app, ctx, Act::Open { at, ty });
        }
        Go::Here(start, ty) => match app.doc().and_then(|d| objects::address(app, d, start)) {
            Some(at) => commit::act(app, ctx, Act::Open { at, ty }),
            None => return app.say(ctx, "There is no address here", true),
        },
        Go::Of(name) => {
            let Some(doc) = subject(app) else { return };
            // A module that is open beside its program may have types that the program's own file has not.
            if commit::read(app, doc).is_none_or(|y| !y.names().any(|n| n == name)) {
                return app.say(ctx, format!("Classes is about the program now, whose types have no {name}"), true);
            }
            let open = home(app, doc).and_then(|h| app.project_at(&h)).map_or(vec![], |p| p.objects.clone());
            let n = commit::nth(app, doc).unwrap_or(0);
            match (0..open.len()).map(|i| &open[(n + i) % open.len()]).find(|o| o.ty == name).cloned() {
                Some(o) => commit::act(app, ctx, Act::Open { at: o.at, ty: o.ty }),
                // Where one is nobody has said yet, so that is what to type next.
                None => app.classes.pane.rows.wants = Some(rows::Wants::Place(name)),
            }
        }
    }
    go_to(app);
}

/// An address of the program that something on screen holds.
#[derive(Default)]
pub(super) struct To<'a> {
    pub va: u64,
    /// Where in memory it was read.
    pub stored: Option<u64>,
    /// An expression that comes to it.
    pub way: &'a str,
    /// The class that it is said to lead to, if anybody says so.
    pub ty: String,
}

/// The entry for it in a menu. Code is no object, so there it is left out.
pub(super) fn offer(ui: &mut Ui, look: &Look, doc: Option<&Doc>, to: To, actions: &mut Vec<Action>) {
    if look.now.and_then(|v| names::region_at(v, to.va)).is_some_and(|r| !r.exec) && menu_item(ui, ph::CUBE, "Open what it points to as a class", "") {
        let ty = if to.ty.is_empty() { doc.and_then(|d| said(look, d, to.va)).unwrap_or_default() } else { to.ty.clone() };
        actions.push(Action::Classes(Go::Program { at: again(look, doc, &to), ty }));
    }
}

/// How to write the address so that it is found again in the next run. A bare one on the heap is only good for this one.
fn again(look: &Look, doc: Option<&Doc>, to: &To) -> String {
    let global = || {
        let at = to.stored?;
        let m = look.now?.module_at(at)?;
        Some(format!("[\"{}\"+0x{:X}]", m.name, at - m.base))
    };
    let lasts = |way: &String| {
        let Some(asking) = doc.map(|d| session::Asking::new(d, look)) else { return false };
        asking.lasting(way).is_ok_and(|(_, ask)| session::lasts(&asking, &ask) && matches!(asking.value(&ask), Ok(Value::Number { v, .. }) if v == to.va as u128))
    };
    // The last one is the way to the value that was asked about, which may be this one.
    let ways = [Some(to.way.to_string()).filter(|w| !w.is_empty()), global(), flow::path(&look.past.chain.0)];
    ways.into_iter().flatten().find(lasts).unwrap_or_else(|| format!("0x{:X}", to.va))
}

/// The class of what begins at an address, if that is known.
fn said(look: &Look, doc: &Doc, va: u64) -> Option<String> {
    let at = match &doc.live {
        Some(l) => l.layout.offset(va),
        None => doc.image.as_ref()?.va_to_offset(va.wrapping_sub(look.on(doc).slide)),
    }?;
    let Type::Named(n) = &doc.know.marks.innermost(at).filter(|m| m.range.start == at)?.ty else { return None };
    matches!(doc.know.types.get(n)?.kind, Kind::Struct(_) | Kind::Union(_)).then(|| n.to_string())
}

/// Show the pane, and give it the keyboard.
fn go_to(app: &mut App) {
    app.reveal(panes::View::Classes);
    app.classes.pane.entered = true;
}

/// Carry out a command about classes. It always shows or says something.
pub(super) fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    if let Err(why) = possible(app, cmd) {
        app.say(ctx, why, true);
        return true;
    }
    match cmd {
        Cmd::Classes => go_to(app),
        Cmd::ClassHere => {
            let here = app.doc().and_then(|d| objects::here(app, d, d.view.cursor));
            if let Some((at, ty)) = here {
                commit::act(app, ctx, Act::Open { at, ty });
            }
            go_to(app);
        }
        Cmd::NewClass => {
            let names = |app: &App| subject(app).and_then(|d| commit::read(app, d)).map_or(vec![], |y| y.names().map(String::from).collect::<Vec<_>>());
            let before = names(app);
            commit::act(app, ctx, Act::Create { name: String::new(), size: 0x40, to: For::Nobody, then: vec![] });
            // It is of no use without an object, so where one is comes next.
            app.classes.pane.rows.wants = names(app).into_iter().find(|n| !before.contains(n)).map(rows::Wants::Place);
            go_to(app);
        }
        Cmd::ImportClasses => app.pick_classes(ctx),
        Cmd::ExportClasses => share::export(app, ctx),
        Cmd::WhoWrites | Cmd::WhoUses => who::ask(app, ctx, cmd == Cmd::WhoWrites),
        Cmd::WorkOutFields => guess::ask(app, ctx),
        _ => return false,
    }
    true
}
