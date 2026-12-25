//! Classes laid over memory: what is where in an object, with its values as they are now.
//!
//! The C text in `Project.source` is all there is to know about a class. The pane shows it field by field,
//! and `commit` changes it there. Everything here is about `subject`, which is not always the active file.
use super::{
    app::App,
    commands::Cmd,
    doc::Action,
    panes,
};
use eframe::egui::{Context, Rect, Ui};
use std::path::Path;

pub mod commit;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod draw;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod edit;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod guess;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod keys;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod memory;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod menu;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod model;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod objects;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod rows;
#[allow(dead_code, reason = "filled in by the parts")]
pub mod share;
#[allow(dead_code, reason = "filled in by the parts")]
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
        Transform | Nop | UniqueSignature | ToggleInsert | Revert | Paste | Signature => app.say(ctx, "This is about bytes. Go to them first", true),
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
        Cmd::WhoWrites | Cmd::WhoUses | Cmd::WorkOutFields if app.classes.pane.focus.is_none() => Err("Choose a field in Classes first"),
        _ => Ok(()),
    }
}

/// Carry out a command about classes. It always shows or says something.
pub(super) fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    if let Err(why) = possible(app, cmd) {
        app.say(ctx, why, true);
        return true;
    }
    match cmd {
        Cmd::Classes => app.reveal(panes::View::Classes),
        Cmd::ClassHere => {
            let here = app.doc().and_then(|d| objects::here(app, d, d.view.cursor));
            if let Some((at, ty)) = here {
                commit::act(app, ctx, Act::Open { at, ty });
            }
            app.reveal(panes::View::Classes);
        }
        Cmd::NewClass => {
            commit::act(app, ctx, Act::Create { name: String::new(), size: 0x40, to: For::Nobody, then: vec![] });
            app.reveal(panes::View::Classes);
        }
        Cmd::ImportClasses => app.pick_classes(ctx),
        Cmd::ExportClasses => share::export(app, ctx),
        Cmd::WhoWrites | Cmd::WhoUses => who::ask(app, ctx, cmd == Cmd::WhoWrites),
        Cmd::WorkOutFields => guess::ask(app, ctx),
        _ => return false,
    }
    true
}
