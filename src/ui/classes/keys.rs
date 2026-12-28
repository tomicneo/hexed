//! Everything a row can be told to do, once: the keys, the menu and the tooltips read this table.
//!
//! `take` reads the keys of the focused row while it is drawn and says what they ask for. `carry_out` does it
//! afterwards, when the app can be changed, and so does it for commands of the app and for the menu.
use super::{
    commit::{self, address},
    edit, guess, home,
    model::{Act, For, Home, Key as Place, Pane, Part},
    objects,
    rows::{self, Plan, RAW, Row, Shown, Wants},
    subject, who,
};
use crate::{
    core::{ask::Scope, inspect::seen},
    dbg::{Breakpoint, Command, Status, Then, Trigger, View as State},
    re::{
        know::Object,
        source::amend::{Class, Expect, New, Op, Over, What, Yours},
        types::{Kind, Prim, Type, Types, emit::{self, Lang}, parse, read},
    },
    ui::{
        app::App,
        commands::{self, Cmd, shortcut_for},
        debug::{lists::free_register, names},
        doc::{Action, Doc},
        look::Phase,
        panels::types,
        panes::View,
        session::{self, Asking},
        shape_ui,
        widgets::ph,
    },
};
use eframe::egui::{Context, Event, EventFilter, Id, Key, KeyboardShortcut, Modifiers, Popup, Ui};
use std::sync::Arc;

/// In the table this stands for as many rows as are on screen.
const PAGE: i32 = 0x4000_0000;
/// More bytes at the end of a class, at one press.
const MORE: u32 = 0x40;
/// The longest text that is looked for in memory.
const LONG: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    /// Take rows into the selection, by one or by many.
    Extend(i32),
    /// Fold, or go to the parent.
    Fold,
    /// Unfold, or go to the first child.
    Unfold,
    /// Unfold, go to the code, or change the value.
    Enter,
    Value,
    Name,
    Comment,
    Type,
    Int,
    Unsigned,
    Float,
    Pointer,
    Text,
    Bool,
    Vector,
    Hex,
    Array,
    /// Take the hint.
    Take,
    NextCell,
    PreviousCell,
    /// These bytes are unknown again.
    Unknown,
    /// Remove and close up.
    Remove,
    Insert,
    /// More bytes at the end.
    Grow,
    /// Open what it points to.
    Open,
    Back,
    Forward,
    NextSibling,
    PreviousSibling,
    WhoWrites,
    WhoUses,
    /// Stop when it is written, or no longer.
    Stop,
    /// The same when it is only read.
    StopOnUse,
    OnlyChanged,
    Goto,
    Filter,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    SelectAll,
    Duplicate,
    /// Show the declaration in the text.
    Declaration,
    Escape,
    /// The rest is only in the menu of the class.
    RenameClass,
    RemoveClass,
    Size,
    /// Other objects of the same kind.
    Alike,
    CopyAs(Lang),
    /// A class of others becomes one of the user's.
    Adopt,
}

/// How it is asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Keys {
    /// Read from `Event::Text`, since some need AltGr or Shift.
    Letter(char),
    Key(Key),
    Shift(Key),
    /// Arrives as an event of the clipboard. This key is only its name.
    Clip(Key),
    /// Whatever key that command has in the set in use.
    Of(Cmd),
}

impl Keys {
    /// For menus and tooltips.
    pub fn text(self) -> String {
        match self {
            Keys::Letter(c) if c.is_uppercase() => format!("Shift {c}"),
            Keys::Letter(c) => c.to_uppercase().collect(),
            Keys::Key(k) => commands::keys(&KeyboardShortcut::new(Modifiers::NONE, k)),
            Keys::Shift(k) => commands::keys(&KeyboardShortcut::new(Modifiers::SHIFT, k)),
            Keys::Clip(k) => commands::keys(&KeyboardShortcut::new(Modifiers::COMMAND, k)),
            Keys::Of(cmd) => commands::keys_for(cmd),
        }
    }
}

/// Lines in the menu stand between these.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Move,
    Value,
    Type,
    Shape,
    Watch,
    Class,
}

/// What it does, its label and icon in the menu, its keys and its place there. No label: not in the menu.
pub const TABLE: &[(Do, &str, &str, Keys, Group)] = &[
    (Do::Extend(-1), "", "", Keys::Shift(Key::ArrowUp), Group::Move),
    (Do::Extend(1), "", "", Keys::Shift(Key::ArrowDown), Group::Move),
    (Do::Extend(-PAGE), "", "", Keys::Shift(Key::PageUp), Group::Move),
    (Do::Extend(PAGE), "", "", Keys::Shift(Key::PageDown), Group::Move),
    (Do::Extend(i32::MIN), "", "", Keys::Shift(Key::Home), Group::Move),
    (Do::Extend(i32::MAX), "", "", Keys::Shift(Key::End), Group::Move),
    (Do::Up, "", "", Keys::Key(Key::ArrowUp), Group::Move),
    (Do::Down, "", "", Keys::Key(Key::ArrowDown), Group::Move),
    (Do::PageUp, "", "", Keys::Key(Key::PageUp), Group::Move),
    (Do::PageDown, "", "", Keys::Key(Key::PageDown), Group::Move),
    (Do::First, "", "", Keys::Key(Key::Home), Group::Move),
    (Do::Last, "", "", Keys::Key(Key::End), Group::Move),
    (Do::Fold, "", "", Keys::Key(Key::ArrowLeft), Group::Move),
    (Do::Unfold, "", "", Keys::Key(Key::ArrowRight), Group::Move),
    (Do::NextCell, "", "", Keys::Key(Key::Tab), Group::Move),
    (Do::PreviousCell, "", "", Keys::Shift(Key::Tab), Group::Move),
    (Do::Escape, "", "", Keys::Key(Key::Escape), Group::Move),
    (Do::Enter, "Unfold", ph::CARET_DOWN, Keys::Of(Cmd::Follow), Group::Value),
    (Do::Open, "Open what it points to", ph::ARROW_ELBOW_DOWN_RIGHT, Keys::Letter('o'), Group::Value),
    (Do::Value, "Change the value", ph::PENCIL_SIMPLE, Keys::Letter('='), Group::Value),
    (Do::Name, "Name it", ph::TAG, Keys::Of(Cmd::Rename), Group::Value),
    (Do::Name, "", "", Keys::Letter('n'), Group::Value),
    (Do::Comment, "Comment", ph::CHAT_TEXT, Keys::Of(Cmd::AddNote), Group::Value),
    (Do::Comment, "", "", Keys::Letter(';'), Group::Value),
    (Do::Take, "Take the hint", ph::LIGHTBULB, Keys::Letter('a'), Group::Type),
    (Do::Type, "Say what it is", ph::SHAPES, Keys::Letter('t'), Group::Type),
    (Do::Type, "", "", Keys::Of(Cmd::InterpretAs), Group::Type),
    (Do::Int, "Number", ph::HASH, Keys::Letter('i'), Group::Type),
    (Do::Unsigned, "Number without a sign", ph::HASH, Keys::Letter('u'), Group::Type),
    (Do::Float, "Number with a fraction", ph::HASH, Keys::Letter('f'), Group::Type),
    (Do::Pointer, "Pointer", ph::LINK, Keys::Letter('p'), Group::Type),
    (Do::Text, "Text", ph::TEXT_T, Keys::Letter('s'), Group::Type),
    (Do::Bool, "Yes or no", ph::TOGGLE_LEFT, Keys::Letter('b'), Group::Type),
    (Do::Vector, "Vector", ph::VECTOR_THREE, Keys::Letter('v'), Group::Type),
    (Do::Array, "Make it an array", ph::BRACKETS_SQUARE, Keys::Letter('['), Group::Type),
    (Do::Hex, "Show the bytes", ph::BINARY, Keys::Letter('h'), Group::Type),
    (Do::Unknown, "Unknown again", ph::ERASER, Keys::Key(Key::Delete), Group::Shape),
    (Do::Remove, "Remove and close up", ph::TRASH, Keys::Shift(Key::Delete), Group::Shape),
    (Do::Insert, "Insert bytes", ph::ROWS_PLUS_BOTTOM, Keys::Key(Key::Insert), Group::Shape),
    (Do::Grow, "64 more bytes at the end", ph::PLUS, Keys::Letter('+'), Group::Shape),
    (Do::Copy, "Copy", ph::COPY, Keys::Clip(Key::C), Group::Shape),
    (Do::Cut, "", "", Keys::Clip(Key::X), Group::Shape),
    (Do::Paste, "Paste fields from here on", ph::CLIPBOARD, Keys::Clip(Key::V), Group::Shape),
    (Do::SelectAll, "", "", Keys::Of(Cmd::SelectAll), Group::Shape),
    (Do::WhoWrites, "Who writes this", ph::PENCIL_LINE, Keys::Letter('w'), Group::Watch),
    (Do::WhoWrites, "", "", Keys::Of(Cmd::WhoWrites), Group::Watch),
    (Do::WhoUses, "Who uses this", ph::EYE, Keys::Letter('W'), Group::Watch),
    (Do::WhoUses, "", "", Keys::Of(Cmd::WhoUses), Group::Watch),
    (Do::Stop, "Stop when it is written", ph::STOP_CIRCLE, Keys::Of(Cmd::ToggleBreakpoint), Group::Watch),
    (Do::Stop, "", "", Keys::Of(Cmd::BreakOnWrite), Group::Watch),
    (Do::StopOnUse, "", "", Keys::Of(Cmd::BreakOnUse), Group::Watch),
    (Do::OnlyChanged, "", "", Keys::Letter('c'), Group::Watch),
    (Do::Goto, "", "", Keys::Letter('g'), Group::Move),
    (Do::Goto, "", "", Keys::Of(Cmd::Goto), Group::Move),
    (Do::Filter, "", "", Keys::Letter('/'), Group::Move),
    (Do::Filter, "", "", Keys::Of(Cmd::Find), Group::Move),
    (Do::Undo, "", "", Keys::Of(Cmd::Undo), Group::Class),
    (Do::Redo, "", "", Keys::Of(Cmd::Redo), Group::Class),
    (Do::Back, "", "", Keys::Of(Cmd::Back), Group::Move),
    (Do::Forward, "", "", Keys::Of(Cmd::Forward), Group::Move),
    (Do::NextSibling, "", "", Keys::Of(Cmd::NextSibling), Group::Move),
    (Do::PreviousSibling, "", "", Keys::Of(Cmd::PrevSibling), Group::Move),
    (Do::Duplicate, "Duplicate the class", ph::COPY_SIMPLE, Keys::Of(Cmd::Bookmark), Group::Class),
    (Do::Declaration, "Show the declaration", ph::FILE_CODE, Keys::Of(Cmd::Definition), Group::Class),
];

/// These have a key and no place in the menu.
const UNLISTED: &[(Do, &str)] = &[(Do::Goto, "Go to an address"), (Do::Filter, "Filter the fields"), (Do::StopOnUse, "Stop when it is used"), (Do::OnlyChanged, "Only what changed")];

/// What can be done among the rows, with all keys of each, for the list of shortcuts.
pub fn listed() -> Vec<(String, String)> {
    let labelled = TABLE.iter().filter(|t| !t.1.is_empty()).map(|t| (t.0, t.1));
    let keys = |what: Do| {
        let mut all: Vec<String> = TABLE.iter().filter(|t| t.0 == what).map(|t| t.3.text()).filter(|k| !k.is_empty()).collect();
        all.dedup();
        all.join(" or ")
    };
    labelled.chain(UNLISTED.iter().copied()).map(|(what, name)| (name.to_string(), keys(what))).filter(|r| !r.1.is_empty()).collect()
}

/// The first key of something, for the menu and for tooltips.
pub fn text(what: Do) -> String {
    TABLE.iter().find(|t| t.0 == what).map(|t| t.3.text()).unwrap_or_default()
}

/// What a command of the app means among the rows.
pub fn of(cmd: Cmd) -> Option<Do> {
    TABLE.iter().find(|t| t.3 == Keys::Of(cmd)).map(|t| t.0)
}

fn pasted_id() -> Id {
    Id::unique("classes-pasted")
}

/// What a letter asks for. A capital one means the same as the small one, unless it has a meaning of its own.
fn letter(c: char) -> Option<Do> {
    let find = |c: char| TABLE.iter().find(|t| t.3 == Keys::Letter(c)).map(|t| t.0);
    find(c).or_else(|| c.to_lowercase().next().and_then(find))
}

/// What a key asks for, with exactly these others held down.
fn key(k: Key, m: Modifiers) -> Option<Do> {
    TABLE.iter().find(|t| match t.3 {
        Keys::Key(x) => x == k && m.is_none(),
        Keys::Shift(x) => x == k && m.shift_only(),
        Keys::Of(cmd) => shortcut_for(cmd).is_some_and(|s| s.logical_key == k && m.matches_exact(s.modifiers)),
        Keys::Letter(_) | Keys::Clip(_) => false,
    }).map(|t| t.0)
}

/// Whether what is typed next goes into a field.
fn types_next(what: Do) -> bool {
    matches!(what, Do::Value | Do::Name | Do::Comment | Do::Type | Do::Array | Do::Insert | Do::Goto | Do::Filter | Do::NextCell | Do::PreviousCell | Do::Enter)
}

/// Reads the keys of the focused row. What they ask for is for `carry_out`, once the app is not lent out.
pub fn take(ui: &Ui, id: Id, s: &mut Pane, _plan: &Plan) -> Vec<Do> {
    if !ui.memory(|m| m.has_focus(id)) {
        return vec![];
    }
    s.watching = Some(id);
    ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
    if Popup::is_any_open(ui.ctx()) {
        return vec![];
    }
    let (mut out, mut any, mut pasted) = (vec![], false, None);
    ui.input_mut(|i| {
        let shift = i.modifiers.shift;
        i.events.retain(|e| {
            let what = match e {
                Event::Text(t) => t.chars().next().and_then(letter),
                Event::Key { key: k, pressed: true, modifiers, .. } => key(*k, *modifiers),
                Event::Copy => Some(Do::Copy),
                // Shift+Delete arrives like this, and Ctrl+X does as well.
                Event::Cut => Some(if shift { Do::Remove } else { Do::Cut }),
                Event::Paste(t) => {
                    pasted = Some(t.clone());
                    Some(Do::Paste)
                }
                _ => return true,
            };
            any = true;
            let Some(what) = what else { return true };
            // What was typed behind a key that opens a field was not meant for the row.
            if !out.last().is_some_and(|w| types_next(*w)) {
                out.push(what);
            }
            false
        });
    });
    // Where both arrive it was one press.
    if let Some(i) = out.windows(2).position(|w| w == [Do::Remove, Do::Remove]) {
        out.remove(i);
    }
    // Escape puts the choice away itself, and nothing else then.
    if any && out.first() != Some(&Do::Escape) {
        s.choice = None;
    }
    if let Some(t) = pasted {
        ui.data_mut(|d| d.insert_temp(pasted_id(), t));
    }
    out
}

/// Rows by their number and by their key. The pane has them in blocks, tests in a list.
pub trait Rows {
    fn len(&self) -> usize;
    fn row(&self, i: usize) -> Row;
    fn find(&self, k: &Place) -> Option<usize>;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Rows for Plan {
    fn len(&self) -> usize {
        Plan::len(self)
    }
    fn row(&self, i: usize) -> Row {
        Plan::row(self, i)
    }
    fn find(&self, k: &Place) -> Option<usize> {
        Plan::find(self, k)
    }
}

impl Rows for Vec<Row> {
    fn len(&self) -> usize {
        Vec::len(self)
    }
    fn row(&self, i: usize) -> Row {
        self[i].clone()
    }
    fn find(&self, k: &Place) -> Option<usize> {
        self.iter().position(|r| r.key == *k)
    }
}

/// What the pane shows.
pub(super) struct Site {
    pub doc: u64,
    pub home: Home,
    pub object: Option<Object>,
    /// Where it is now.
    pub va: Option<u64>,
}

pub(super) fn site(app: &App) -> Option<Site> {
    let doc = subject(app)?;
    let object = commit::shown(app, doc);
    let va = object.as_ref().and_then(|o| address(app, app.docs.iter().find(|d| d.id == doc)?, &o.at));
    Some(Site { doc, home: home(app, doc)?, object, va })
}

fn document<'a>(app: &'a App, s: &Site) -> Option<&'a Doc> {
    app.docs.iter().find(|d| d.id == s.doc)
}

impl Site {
    /// The class that is open, if it is one.
    fn class(&self) -> Option<&str> {
        self.object.as_ref().map(|o| &*o.ty).filter(|t| !t.is_empty())
    }
    /// Bytes at an address, all of them or none, of the moment that is shown.
    pub fn read(&self, app: &App, va: u64, n: usize) -> Option<Vec<u8>> {
        let look = objects::look(app, document(app, self)?);
        let mut out = vec![0; n];
        (Asking::new(document(app, self)?, &look).here().read(va, &mut out) == n).then_some(out)
    }
    fn pointer(&self, app: &App, va: u64) -> Option<u64> {
        let n = document(app, self)?.know.types.ptr() as usize;
        self.read(app, va, n).map(|b| b.iter().rev().fold(0, |v, b| v << 8 | *b as u64)).filter(|v| *v != 0)
    }
}

/// The rows as they were drawn last, which is what the user saw when he pressed the key. None, if they are of
/// something else than what would be changed now.
pub(super) fn plan(app: &App) -> Arc<Plan> {
    let shown = subject(app).and_then(|d| Some((d, commit::nth(app, d)?, commit::shown(app, d)?.at)));
    let rows = &app.classes.pane.rows;
    if shown.is_some() && shown == rows.of { rows.plan.clone() } else { Arc::default() }
}

/// Whether the rows are still those that were drawn, once this is done. Whatever comes after something else has
/// to wait for the next frame.
pub(super) fn stays(what: Do) -> bool {
    matches!(what, Do::Up | Do::Down | Do::PageUp | Do::PageDown | Do::First | Do::Last | Do::Extend(_) | Do::SelectAll | Do::Copy)
}

/// How many bytes nobody has said anything about are shown below a row, or at all below none.
fn raw(s: &Pane, below: &Place) -> usize {
    s.more.get(below).copied().filter(|n| *n > 0).unwrap_or(RAW)
}

/// Where both ways end: a key of the row, and a command of the app.
pub(in crate::ui) fn carry_out(app: &mut App, ctx: &Context, what: Do) {
    let rows = plan(app);
    perform(app, ctx, &*rows, what);
}

/// Do what was asked for with these rows.
pub fn perform(app: &mut App, ctx: &Context, rows: &dyn Rows, what: Do) {
    if let Err(why) = done(app, ctx, rows, what) {
        app.say(ctx, why, true);
    }
}

fn done(app: &mut App, ctx: &Context, rows: &dyn Rows, what: Do) -> Result<(), String> {
    const CHOOSE: &str = "Choose a field in Classes first";
    // These are about no row.
    match what {
        Do::Undo => commit::act(app, ctx, Act::Undo),
        Do::Redo => commit::act(app, ctx, Act::Redo),
        Do::Back | Do::Forward => visit(app, what == Do::Forward)?,
        Do::Filter => app.classes.pane.rows.wants = Some(Wants::Filter),
        Do::OnlyChanged => {
            let s = &mut app.classes.pane;
            s.since = if s.since.is_some() { None } else { Some(ctx.input(|i| i.time)) };
        }
        Do::Escape => {
            let s = &mut app.classes.pane;
            if s.choice.take().is_some() {
                // The key took the keyboard from the row, which gets it back.
                s.entered = true;
            } else if s.editing.take().is_none() {
                s.anchor = None;
                if s.selected.is_empty() {
                    app.arrange(|p, _| p.resume(true));
                } else {
                    s.selected.clear();
                    s.entered = true;
                }
            }
        }
        Do::RenameClass | Do::Size => return edit::head(app, ctx, if what == Do::Size { Part::Size } else { Part::Name }),
        Do::RemoveClass => return open_class(app).map(|c| commit::act(app, ctx, Act::RemoveClass(c))),
        Do::Adopt => return adopt(app, ctx),
        Do::CopyAs(lang) => return copy_as(app, ctx, lang),
        Do::Alike => return alike(app, ctx),
        Do::WhoWrites | Do::WhoUses if app.classes.pane.focus.is_some() => who::ask(app, ctx, what == Do::WhoWrites),
        Do::Goto if rows.is_empty() => return Err("Nothing is shown yet. Type an address first".into()),
        _ if rows.is_empty() => return if app.classes.pane.focus.is_some() || !moves(what) { Err(CHOOSE.into()) } else { Ok(()) },
        _ => return with_row(app, ctx, rows, what),
    }
    Ok(())
}

/// Whether it only goes somewhere.
fn moves(what: Do) -> bool {
    matches!(what, Do::Up | Do::Down | Do::PageUp | Do::PageDown | Do::First | Do::Last | Do::Extend(_) | Do::Fold | Do::Unfold | Do::NextSibling | Do::PreviousSibling | Do::SelectAll)
}

fn with_row(app: &mut App, ctx: &Context, rows: &dyn Rows, what: Do) -> Result<(), String> {
    let site = site(app).ok_or("Open a file or start a program first")?;
    let types = commit::read(app, site.doc).map(|y| y.types().clone()).unwrap_or_default();
    let s = &mut app.classes.pane;
    let at = s.focus.as_ref().and_then(|k| rows.find(k));
    if at.is_none() && moves(what) {
        // The first press shows where one is.
        s.focus = Some(rows.row(0).key);
        return Ok(());
    }
    let i = at.ok_or("Choose a field in Classes first")?;
    let row = rows.row(i);
    let last = rows.len() - 1;
    let page = s.rows.page.max(2) as i32 - 1;
    let by = |n: i32| (i as i64 + if [PAGE, -PAGE].contains(&n) { n.signum() * page } else { n } as i64).clamp(0, last as i64) as usize;
    match what {
        Do::Up => go(s, rows, by(-1)),
        Do::Down => go(s, rows, by(1)),
        Do::PageUp => go(s, rows, by(-PAGE)),
        Do::PageDown => go(s, rows, by(PAGE)),
        Do::First => go(s, rows, 0),
        Do::Last => go(s, rows, last),
        Do::Extend(n) => {
            let anchor = s.anchor.clone().unwrap_or_else(|| row.key.clone());
            let (from, to) = (rows.find(&anchor).unwrap_or(i), by(n));
            s.selected = (from.min(to)..=from.max(to)).map(|i| rows.row(i).key).collect();
            (s.anchor, s.focus) = (Some(anchor), Some(rows.row(to).key));
        }
        Do::SelectAll => {
            let level = row.key.0.rfind('/').map_or("", |n| &row.key.0[..=n]);
            let same = |k: &Place| k.0.strip_prefix(level).is_some_and(|k| !k.contains('/'));
            s.selected = (0..rows.len()).map(|i| rows.row(i).key).filter(same).collect();
            s.anchor = Some(row.key);
        }
        Do::Fold => {
            if s.open.contains(&row.key) {
                rows::flip(s, &row);
            } else if let Some(i) = (0..i).rev().find(|i| rows.row(*i).depth < row.depth) {
                go(s, rows, i);
            }
        }
        Do::Unfold => {
            if matches!(row.what, Shown::More(_)) || row.opens(&types) && !s.open.contains(&row.key) {
                rows::flip(s, &row);
            } else if i < last && rows.row(i + 1).depth > row.depth {
                go(s, rows, i + 1);
            }
        }
        Do::Enter => match row.what {
            Shown::More(_) => rows::flip(s, &row),
            Shown::Call => return code(app, ctx, &site, &row),
            _ if row.opens(&types) => rows::flip(s, &row),
            _ => return edit::open(app, ctx, &row, Part::Value),
        },
        Do::Value => return edit::open(app, ctx, &row, Part::Value),
        Do::Name if s.selected.len() > 1 => return Err("Only one field can get a name. Choose one".into()),
        Do::Name => return edit::open(app, ctx, &row, Part::Name),
        Do::NextCell | Do::PreviousCell => return edit::beside(app, ctx, &row, None, what == Do::NextCell),
        Do::Comment => return edit::open(app, ctx, &row, Part::Comment),
        Do::Type => return edit::open(app, ctx, &row, Part::Type),
        Do::Array => return edit::array(app, ctx, rows, &row),
        Do::Insert => return edit::open(app, ctx, &row, Part::Size),
        Do::Goto => return edit::open(app, ctx, &row, Part::Address),
        Do::Hex if row.what == Shown::Unknown && s.selected.len() < 2 => {
            let widths = [8, 4, 2, 1].into_iter().filter(|w| *w <= types.ptr()).collect::<Vec<_>>();
            let next = widths.iter().position(|w| *w as u32 == row.at.len).map_or(widths[0], |n| widths[(n + 1) % widths.len()]);
            s.widths.insert(row.key, next);
        }
        Do::Int | Do::Unsigned | Do::Float | Do::Pointer | Do::Text | Do::Bool | Do::Vector | Do::Hex => return typed(app, ctx, &site, rows, &row, &types, what),
        Do::Take => return hints(app, ctx, &site, rows, &row, &types),
        Do::Unknown | Do::Remove => return cleared(app, ctx, &site, rows, &row, what == Do::Remove),
        Do::Grow => return grow(app, ctx, &site, &row),
        Do::Open => return open(app, ctx, &site, rows, &row, &types),
        Do::NextSibling | Do::PreviousSibling => return sibling(app, &site, rows, &row, what == Do::NextSibling),
        Do::Stop | Do::StopOnUse => return stop(app, ctx, &site, rows, &row, what == Do::Stop),
        Do::Copy | Do::Cut => {
            let all = chosen(s, rows, &row);
            let text = lines(app, &site, &all);
            ctx.copy_text(text);
            if what == Do::Cut {
                return cleared(app, ctx, &site, rows, &row, false);
            }
        }
        Do::Paste => {
            let text = ctx.data_mut(|d| d.remove_temp::<String>(pasted_id())).or_else(|| arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok()).ok_or("The clipboard has no text to paste")?;
            return paste(app, ctx, &site, &row, &text);
        }
        Do::Duplicate => {
            let class = class_of(&site, &row)?;
            commit::act(app, ctx, Act::Duplicate(class));
        }
        Do::Declaration => {
            let class = class_of(&site, &row)?;
            commit::act(app, ctx, Act::Show(class));
        }
        // Done above, without a row.
        _ => return Err("Choose a field in Classes first".into()),
    }
    Ok(())
}

fn go(s: &mut Pane, rows: &dyn Rows, i: usize) {
    s.focus = Some(rows.row(i).key);
    s.anchor = None;
    s.selected.clear();
}

/// The class that a row is a part of.
fn class_of(site: &Site, row: &Row) -> Result<String, String> {
    Some(&*row.class).filter(|c| !c.is_empty()).or(site.class()).map(String::from).ok_or_else(|| "There is no class yet. Name or type a field and one is made".into())
}

/// The class of the object that is shown.
pub(super) fn open_class(app: &App) -> Result<String, String> {
    let class = site(app).and_then(|s| s.class().map(String::from));
    class.ok_or_else(|| "There is no class yet. Name or type a field and one is made".into())
}

/// The rows that something is done with: those selected, or else the focused one.
pub(super) fn chosen(s: &Pane, rows: &dyn Rows, row: &Row) -> Vec<Row> {
    if s.selected.len() < 2 || !s.selected.contains(&row.key) {
        return vec![row.clone()];
    }
    let mut all: Vec<usize> = s.selected.iter().filter_map(|k| rows.find(k)).collect();
    all.sort_unstable();
    all.into_iter().map(|i| rows.row(i)).collect()
}

// ---------------------------------------------------------------- Changing the class

/// Why nothing about this row can be changed.
pub(super) fn locked(row: &Row) -> Option<&'static str> {
    row.locked.or(match row.what {
        Shown::Base => Some("What it is derived from is changed in the text"),
        Shown::Table => Some("The table belongs to its virtual functions"),
        Shown::Again => Some("It is open above already"),
        Shown::More(_) | Shown::Full => Some("There is nothing to change here"),
        _ => None,
    })
}

/// The function that a row of a table leads to, as an address of the document, and what it is called.
pub(super) fn function(app: &App, site: &Site, row: &Row) -> Result<(u64, String), String> {
    let to = row.va.and_then(|va| site.pointer(app, va)).ok_or("It points to nothing")?;
    let name = document(app, site).and_then(|d| d.image.as_ref()?.name_at(to).map(String::from));
    Ok((to, name.unwrap_or_default()))
}

/// Give that function a name of the user's, or without one its automatic name. It is that of the function
/// wherever it is seen, and no part of the class.
pub(super) fn call_it(app: &mut App, ctx: &Context, row: &Row, name: &str) -> Result<(), String> {
    let site = site(app).ok_or("The file was closed")?;
    let (to, was) = function(app, &site, row)?;
    if let Some(i) = app.docs.iter().position(|d| d.id == site.doc).filter(|_| was != name) {
        app.correct_in(i, ctx, Action::Rename(to, name.into()));
    }
    Ok(())
}

/// Operations on rows as one step. Where there is no class yet one is made for them, for the object with this
/// expression or for the pointer that leads there.
pub(super) fn change(s: &Pane, object: Option<&str>, rows: &[Row], ops: Vec<Op>, say: &'static str) -> Result<Act, String> {
    let first = rows.first().ok_or("Choose a field in Classes first")?;
    if rows.iter().any(|r| r.class != first.class || r.from != first.from) {
        return Err("These belong to different classes. Choose fields of one".into());
    }
    if let Some(why) = rows.iter().find_map(locked) {
        return Err(why.into());
    }
    if !first.class.is_empty() {
        let pieces = rows.iter().map(|r| (r.at.offset, r.at.len, r.at.name.clone())).collect();
        return Ok(Act::Change { class: first.class.to_string(), ops, expect: Expect { size: None, pieces }, say });
    }
    let below = Place(first.key.0.rfind('/').map_or("", |i| &first.key.0[..i]).into());
    let to = match &first.from {
        Some((class, _)) if class.is_empty() => return Err("Make a class for the bytes around the pointer first".into()),
        Some(_) if below.0.ends_with("]>") => return Err("It is one of many. Change the array instead".into()),
        Some((class, at)) => For::Pointer { class: class.to_string(), at: at.clone() },
        None => For::Object(object.ok_or("Type an address first")?.into()),
    };
    // Not less than what is there to be named.
    let size = (raw(s, &below) as u32).max(rows.iter().map(|r| r.at.offset + r.at.len).max().unwrap_or(0));
    Ok(Act::Create { name: String::new(), size, to, then: ops })
}

fn act_on(app: &mut App, ctx: &Context, site: &Site, rows: &[Row], ops: Vec<Op>) -> Result<(), String> {
    let act = change(&app.classes.pane, site.object.as_ref().map(|o| &*o.at), rows, ops, "")?;
    commit::act(app, ctx, act);
    Ok(())
}

/// The next one behind what it is now, or the first that there is room for.
fn next<T: PartialEq + Copy>(all: &[T], now: Option<T>, fits: impl Fn(T) -> bool) -> T {
    match now.and_then(|n| all.iter().position(|a| *a == n)) {
        Some(i) => all[(i + 1) % all.len()],
        None => all.iter().copied().find(|a| fits(*a)).unwrap_or(all[all.len() - 1]),
    }
}

fn whole(size: u8, signed: bool) -> &'static str {
    match (size, signed) {
        (1, true) => "int8_t",
        (2, true) => "int16_t",
        (8, true) => "int64_t",
        (_, true) => "int",
        (1, false) => "uint8_t",
        (2, false) => "uint16_t",
        (8, false) => "uint64_t",
        _ => "uint32_t",
    }
}

/// What a row becomes by one of the keys for types. `there` reads the bytes of the row and those behind it.
fn become_(what: Do, row: &Row, types: &Types, there: &dyn Fn(usize) -> Option<Vec<u8>>, room: u32) -> Option<String> {
    // Bytes that only have a name yet are as unknown as those without one.
    let loose = matches!(row.what, Shown::Unknown | Shown::Gap) || matches!(types.strip(&row.ty), Type::Prim(Prim::Hex(_)));
    let now = Some(types.strip(&row.ty)).filter(|_| !loose);
    let fits = |n: u8| !loose || n as u32 <= row.at.len;
    Some(match what {
        Do::Int | Do::Unsigned => {
            let signed = what == Do::Int;
            let size = match now {
                Some(Type::Prim(Prim::Int(n, s))) if *s == signed => next(&[4, 8, 2, 1], Some(*n), fits),
                // The same bytes with another meaning.
                Some(Type::Prim(p)) if matches!(p.size(), 1 | 2 | 4 | 8) => p.size(),
                _ => next(&[4, 8, 2, 1], None, fits),
            };
            whole(size, signed).into()
        }
        Do::Float => {
            let size = if let Some(Type::Prim(Prim::Float(n))) = now { Some(*n) } else { None };
            // Eight bytes may be two of them, so the smaller one comes first there too.
            if next(&[4, 8], size, |_| true) == 4 { "float".into() } else { "double".into() }
        }
        Do::Pointer => "void *".into(),
        Do::Bool => "bool".into(),
        Do::Vector => {
            let now = match now {
                Some(Type::Array(t, n)) if *types.strip(t) == Type::Prim(Prim::Float(4)) => Some(*n),
                _ => None,
            };
            format!("float[{}]", next(&[3, 4, 2], now, |_| true))
        }
        Do::Text => match now {
            Some(Type::Array(t, n)) => match types.strip(t) {
                Type::Prim(Prim::Char(1)) if n % 2 == 0 => format!("WCHAR[{}]", n / 2),
                Type::Prim(Prim::Char(2)) => format!("char[{}]", n.saturating_mul(2)),
                _ => format!("char[{}]", row.at.len.max(1)),
            },
            Some(Type::Pointer(t)) => if *types.strip(t) == Type::Prim(Prim::Char(1)) { "WCHAR *".into() } else { "char *".into() },
            Some(_) => format!("char[{}]", row.at.len.max(1)),
            None => {
                let room = room.max(row.at.len) as usize;
                let bytes = there(room.min(LONG)).or_else(|| there(row.at.len as usize)).unwrap_or_default();
                // Letters of two bytes have a zero in every other one.
                let wide = matches!(bytes[..], [a, 0, b, 0, ..] if a != 0 && b != 0);
                let unit = 1 + wide as usize;
                let end = bytes.chunks_exact(unit).position(|c| c.iter().all(|b| *b == 0)).map_or(row.at.len as usize, |n| (n + 1) * unit);
                // As many whole rows as it takes.
                let n = end.next_multiple_of(row.at.len.max(1) as usize).min(room) / unit;
                format!("{}[{}]", if wide { "WCHAR" } else { "char" }, n.max(1))
            }
        },
        _ => return None,
    })
}

/// Whether a row is already one of those that a key goes through.
fn is_one(what: Do, row: &Row, types: &Types) -> bool {
    match (what, types.strip(&row.ty)) {
        (Do::Int, Type::Prim(Prim::Int(_, signed))) => *signed,
        (Do::Unsigned, Type::Prim(Prim::Int(_, signed))) => !*signed,
        (Do::Float, Type::Prim(Prim::Float(_))) | (Do::Bool, Type::Prim(Prim::Bool(_))) | (Do::Pointer, Type::Pointer(_)) => true,
        (Do::Vector, Type::Array(t, _)) => *types.strip(t) == Type::Prim(Prim::Float(4)),
        (Do::Text, Type::Array(t, _) | Type::Pointer(t)) => matches!(types.strip(t), Type::Prim(Prim::Char(_))),
        _ => false,
    }
}

/// How many bytes from a row on nobody has said anything about.
fn room(y: Option<&Yours>, s: &Pane, row: &Row) -> u32 {
    if row.class.is_empty() {
        let below = Place(row.key.0.rfind('/').map_or("", |i| &row.key.0[..i]).into());
        return (raw(s, &below) as u32).saturating_sub(row.at.offset);
    }
    let Some(c) = y.and_then(|y| y.class(&row.class).ok()) else { return row.at.len };
    let mut end = row.at.offset;
    // In a union all begin at the same place.
    let from = if c.union { 0 } else { c.pieces.partition_point(|p| p.offset + p.size <= end) };
    while let Some(p) = c.pieces[from..].iter().take_while(|p| p.offset <= end).find(|p| matches!(p.what, What::Unknown | What::Gap) && p.offset + p.size > end) {
        end = p.offset + p.size;
    }
    end - row.at.offset
}

fn typed(app: &mut App, ctx: &Context, site: &Site, rows: &dyn Rows, row: &Row, types: &Types, what: Do) -> Result<(), String> {
    let all = chosen(&app.classes.pane, rows, row);
    if let (Do::Pointer, [one], Type::Pointer(to)) = (what, &all[..], types.strip(&row.ty)) {
        return match types.strip(to) {
            Type::Prim(Prim::Void) => {
                if let Some(why) = locked(one) {
                    return Err(why.into());
                }
                let size = raw(&app.classes.pane, &one.key) as u32;
                commit::act(app, ctx, Act::Create { name: String::new(), size, to: For::Pointer { class: one.class.to_string(), at: one.at.clone() }, then: vec![] });
                Ok(())
            }
            to => Err(format!("It points to {} already", read::name(to))),
        };
    }
    let y = commit::read(app, site.doc);
    let mut ops = vec![];
    // Among several the key makes them alike. Only where they are that already does it go on to the next kind.
    let of = all.first().map(|r| types.strip(&r.ty));
    let mixed = all.iter().any(|r| !is_one(what, r, types) || Some(types.strip(&r.ty)) != of);
    // Numbers of several sizes become what the first of them is.
    let alike = all.iter().all(|r| is_one(what, r, types)).then(|| of.map(read::name)).flatten().filter(|_| mixed && matches!(what, Do::Int | Do::Unsigned | Do::Float));
    // The first bytes of a row may belong to the one before by then, such as those of a longer text.
    let mut covered = 0;
    let mut used = vec![];
    for r in all {
        if matches!(r.what, Shown::Unknown | Shown::Gap) && r.at.offset < covered {
            continue;
        }
        if what == Do::Hex {
            if r.what != Shown::Unknown && r.what != Shown::Gap {
                ops.push(Op::Unknown { from: r.at.offset, len: r.at.len });
                used.push(r);
            }
            continue;
        }
        if mixed && is_one(what, &r, types) && alike.as_ref().is_none_or(|t| *t == read::name(types.strip(&r.ty))) {
            continue;
        }
        let there = |n: usize| site.read(app, r.va?, n);
        let Some(ty) = alike.clone().or_else(|| become_(what, &r, types, &there, room(y.as_deref(), &app.classes.pane, &r))) else { continue };
        if let Ok(t) = parse::expr(&ty, types) {
            covered = r.at.offset.saturating_add(types.size_of(&t) as u32);
        }
        ops.push(Op::Type { at: r.at.clone(), ty, over: Over::Refuse });
        used.push(r);
    }
    if ops.is_empty() {
        return Err("There is nothing to change here".into());
    }
    act_on(app, ctx, site, &used, ops)
}

/// What the bytes of rows look like, all taken at once.
fn hints(app: &mut App, ctx: &Context, site: &Site, rows: &dyn Rows, row: &Row, types: &Types) -> Result<(), String> {
    let all = chosen(&app.classes.pane, rows, row);
    let mut cache = std::mem::take(&mut app.classes.pane.hints);
    let (mut found, mut fields) = (vec![], vec![]);
    if let Some(d) = document(app, site) {
        let look = objects::look(app, d);
        let (ev, none) = (look.on(d), State::default());
        let memory = app.debug.memory().filter(|_| d.live.is_some());
        let mut view = look.moment.map(|m| &*m.view).unwrap_or(&none);
        // As in the pane, since a program that runs may have got memory after its last stop.
        let grown;
        let map = app.classes.pane.memory.regions();
        if look.phase == Phase::Running && d.live.is_some() && !map.is_empty() {
            grown = State { regions: map.clone(), status: Status::Running, ..view.clone() };
            view = &grown;
        }
        let bytes = d.buffer.snapshot();
        let eyes = names::Eyes { view, image: d.image.as_deref(), doc: Some(d), moment: look.moment, ev: Some(&ev), memory: memory.as_deref().map(|m| m as _), bytes: Some(&bytes), session: None, locked: "", missing: "" };
        let mut covered = 0;
        for r in all.iter().filter(|r| matches!(r.what, Shown::Unknown | Shown::Gap)) {
            let Some(bytes) = r.va.and_then(|va| site.read(app, va, r.at.len as usize)) else { continue };
            let Some(h) = guess::hint(&mut cache, &eyes, r.va.unwrap_or(0), &bytes, types.ptr()).filter(|_| r.at.offset >= covered) else { continue };
            let Ok(ty) = parse::expr(&h.ty, types) else { continue };
            covered = r.at.offset.saturating_add(types.size_of(&ty) as u32);
            // The second one of two that lie side by side.
            let then = h.then.map(|ty| New { offset: covered, ty: ty.into(), name: String::new(), comment: String::new() });
            fields.extend([Some(New { offset: r.at.offset, ty: h.ty, name: h.name, comment: String::new() }), then].into_iter().flatten());
            found.push(r.clone());
        }
    }
    app.classes.pane.hints = cache;
    if fields.is_empty() {
        return Err("There is no hint here".into());
    }
    act_on(app, ctx, site, &found, vec![Op::Fields(fields)])
}

/// Make rows unknown again, or take their bytes out of the class.
fn cleared(app: &mut App, ctx: &Context, site: &Site, rows: &dyn Rows, row: &Row, remove: bool) -> Result<(), String> {
    let mut all = chosen(&app.classes.pane, rows, row);
    if !remove {
        // Those are unknown already, unless somebody has said something about them.
        all.retain(|r| !matches!(r.what, Shown::Unknown | Shown::Gap));
        if all.is_empty() {
            return Ok(());
        }
    } else if row.class.is_empty() {
        return Err("There is no class yet. Name or type a field and one is made".into());
    }
    // From the end on, so that the offsets of the others hold. Members of a union share theirs.
    let mut spans: Vec<(u32, u32)> = all.iter().map(|r| (r.at.offset, r.at.len)).filter(|s| s.1 > 0).collect();
    spans.sort_unstable();
    spans.dedup();
    let one = |(from, len)| if remove { Op::Remove { from, len } } else { Op::Unknown { from, len } };
    let ops: Vec<Op> = spans.into_iter().rev().map(one).collect();
    if ops.is_empty() {
        return Err("It has no bytes".into());
    }
    act_on(app, ctx, site, &all, ops)
}

fn grow(app: &mut App, ctx: &Context, site: &Site, row: &Row) -> Result<(), String> {
    if row.class.is_empty() {
        let s = &mut app.classes.pane;
        let below = Place(row.key.0.rfind('/').map_or("", |i| &row.key.0[..i]).into());
        let n = raw(s, &below) + MORE as usize;
        s.more.insert(below, n.min(1 << 20));
        return Ok(());
    }
    if let Some(why) = row.locked {
        return Err(why.into());
    }
    let size = commit::read(app, site.doc).and_then(|y| y.class(&row.class).ok()).map(|c| c.size).ok_or("There is no such class any more")?;
    let ops = vec![Op::Resize(size.saturating_add(MORE))];
    commit::act(app, ctx, Act::Change { class: row.class.to_string(), ops, expect: Expect { size: Some(size), pieces: vec![] }, say: "" });
    Ok(())
}

// ---------------------------------------------------------------- Going elsewhere

/// How the address of a row is found again: by the way there from the object if that holds in another run,
/// else as the number it is now.
pub(super) fn way(app: &App, site: &Site, rows: &dyn Rows, row: &Row) -> Option<String> {
    let va = row.va?;
    let made = || {
        let o = site.object.as_ref().filter(|o| o.pid.is_none())?;
        // One in brackets is one thing already.
        let whole = o.at.starts_with('[') && o.at.find(']') == Some(o.at.len() - 1);
        let (mut text, mut base) = (if whole { o.at.clone() } else { format!("({})", o.at) }, site.va?);
        for (i, _) in row.key.0.match_indices(">/") {
            let at = rows.row(rows.find(&Place(row.key.0[..=i].into()))?).va?;
            text = format!("[{text}{}]", plus(at.checked_sub(base)?));
            base = site.pointer(app, at)?;
        }
        Some(format!("{text}{}", plus(va.checked_sub(base)?)))
    };
    Some(made().unwrap_or_else(|| format!("0x{va:X}")))
}

fn plus(n: u64) -> String {
    if n == 0 { String::new() } else { format!("+0x{n:X}") }
}

fn code(app: &mut App, ctx: &Context, site: &Site, row: &Row) -> Result<(), String> {
    let to = row.va.and_then(|va| site.pointer(app, va)).ok_or("It points to nothing")?;
    app.act(ctx, Action::GotoAddress(to));
    Ok(())
}

/// Open what a pointer leads to, or a structure by itself.
fn open(app: &mut App, ctx: &Context, site: &Site, rows: &dyn Rows, row: &Row, types: &Types) -> Result<(), String> {
    if row.what == Shown::Call {
        return code(app, ctx, site, row);
    }
    let class = |t: &Type| if let Type::Named(n) = types.strip(t) && types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_))) { n.to_string() } else { String::new() };
    let at = way(app, site, rows, row).ok_or("There is nothing there")?;
    let (at, ty) = match (row.what, types.strip(&row.ty)) {
        (Shown::Group | Shown::Base | Shown::Again, t) if !class(t).is_empty() => (at, class(t)),
        (_, t) => {
            let leads = row.at.len == types.ptr() as u32 || matches!(t, Type::Pointer(_));
            let to = row.va.filter(|_| leads).and_then(|va| site.pointer(app, va)).filter(|to| site.read(app, *to, 1).is_some());
            to.ok_or("It points to nothing")?;
            (format!("[{at}]"), if let Type::Pointer(t) = t { class(t) } else { String::new() })
        }
    };
    commit::act(app, ctx, Act::Open { at, ty });
    // It has rows of its own, and one of them gets the keyboard.
    app.classes.pane.entered = true;
    Ok(())
}

/// Show another object, and remember this one.
pub(super) fn turn(app: &mut App, site: &Site, n: usize) {
    let s = &mut app.classes.pane;
    s.entered = true;
    if s.tab.insert(site.home.clone(), n) != Some(n) {
        s.back.extend(site.object.clone());
        s.forward.clear();
    }
}

/// Go back to the object that was looked at before, or forward again. Those that were closed are passed over.
fn visit(app: &mut App, forward: bool) -> Result<(), String> {
    let nothing = || if forward { "There is nothing to go forward to" } else { "There is nothing to go back to" };
    let site = site(app).ok_or_else(nothing)?;
    let open = app.project_at(&site.home).map(|p| p.objects.clone()).unwrap_or_default();
    let now = commit::nth(app, site.doc);
    let s = &mut app.classes.pane;
    while let Some(o) = if forward { s.forward.pop() } else { s.back.pop() } {
        // Two of them may begin at the same place, and one may have become another class since.
        let there = open.iter().position(|x| (&x.at, &x.ty) == (&o.at, &o.ty)).or_else(|| open.iter().position(|x| x.at == o.at));
        let Some(n) = there.filter(|n| Some(*n) != now) else { continue };
        s.tab.insert(site.home, n);
        s.entered = true;
        if forward { &mut s.back } else { &mut s.forward }.extend(site.object);
        return Ok(());
    }
    Err(nothing().into())
}

/// The next element of the array that a row is in, or else the next tab.
fn sibling(app: &mut App, site: &Site, rows: &dyn Rows, row: &Row, next: bool) -> Result<(), String> {
    let k = &row.key.0;
    if let Some((from, to)) = k.rfind('[').and_then(|i| Some((i + 1, i + k[i..].find(']')?)))
        && let Ok(n) = k[from..to].parse::<usize>()
    {
        let to = if next { n.checked_add(1) } else { n.checked_sub(1) }.map(|n| Place(format!("{}{n}{}", &k[..from], &k[to..]).into()));
        let element = |k: &Place| k.0.find('/').map(|_| Place(k.0[..k.0[..from].len() + k.0[from..].find(']').unwrap_or(0) + 1].into()));
        // The same field of the next one, or that one itself while it is folded.
        let found = to.and_then(|k| rows.find(&k).or_else(|| element(&k).and_then(|e| rows.find(&e).or_else(|| rows.find(&Place(format!("{}>", e.0).into()))))));
        go(&mut app.classes.pane, rows, found.ok_or(if next { "That is the last one shown" } else { "That is the first one" })?);
        return Ok(());
    }
    let open = app.project_at(&site.home).map_or(0, |p| p.objects.len());
    let now = app.classes.pane.tab.get(&site.home).copied().unwrap_or(0).min(open.saturating_sub(1));
    let to = if next { now + 1 } else { now.wrapping_sub(1) };
    if to >= open {
        return Err(if next { "That is the last object" } else { "That is the first object" }.into());
    }
    turn(app, site, to);
    Ok(())
}

/// Stop the program when the bytes of a row are written, or used, or no longer.
fn stop(app: &mut App, ctx: &Context, site: &Site, rows: &dyn Rows, row: &Row, write: bool) -> Result<(), String> {
    let d = document(app, site).ok_or("The file was closed")?;
    let len = types_len(d, row);
    let va = row.va.ok_or("There is nothing there")?;
    if len == 0 || matches!(row.what, Shown::More(_) | Shown::Full) {
        return Err("It has no bytes to watch".into());
    }
    let name = if row.name.is_empty() { format!("+{:X}", row.offset) } else { row.name.to_string() };
    let trigger = session::watch(write, va, len);
    let view = app.debug.view().filter(|v| v.alive());
    let place = match (&view, &d.live) {
        (Some(v), Some(_)) => v.place(va),
        // A file by itself knows where it will be, but not what there will be on the heap.
        _ => {
            let o = d.image.as_ref().and_then(|i| i.va_to_offset(va)).ok_or("Start the program first")?;
            session::place_at(d, &app.debug.look(), o).ok_or("Start the program first")?
        }
    };
    // By its path if that finds it in the next run as well.
    let path = way(app, site, rows, row).filter(|w| w.contains('[') && d.live.is_some());
    let by = |n: u64| path.as_ref().map_or_else(|| None, |w| Some(crate::dbg::Place::Path(format!("{w}{}", plus(n)))));
    // One that does not fit a register is watched in several pieces, which go together.
    let parts = session::pieces(va, len).unwrap_or_else(|| vec![(0, 0)]);
    let here = |v: &State, b: &Breakpoint, at: Option<u64>| b.place == place || parts.iter().any(|(o, _)| at.or(v.address(&b.place)) == Some(va + o) || by(*o).is_some_and(|p| b.place == p));
    let set = view.as_ref().map(|v| v.breakpoints.iter().filter(|b| !b.spec.quiet && !b.spec.trigger.runs() && here(v, &b.spec, b.address)).map(|b| b.id).collect::<Vec<_>>()).unwrap_or_default();
    if !set.is_empty() || session::unset(app, &place, trigger) {
        set.into_iter().for_each(|id| app.send(Command::RemoveBreakpoint(id)));
        app.say(ctx, format!("No longer stops at {name}"), false);
        return Ok(());
    }
    let on = |place, trigger| Breakpoint { trigger, then: Then::Stop, ..Breakpoint::at(place) };
    let points = match (trigger, by(0)) {
        (Trigger::Touch { .. }, Some(_)) => {
            // Pages can only be watched at an address.
            let parts = session::pieces(va, len).filter(|p| view.as_ref().is_none_or(|v| p.len() + v.breakpoints.iter().filter(|b| b.spec.enabled && b.spec.trigger.slot().is_some()).count() <= 4));
            match parts {
                Some(p) => p.into_iter().filter_map(|(o, n)| Some(on(by(o)?, if write { Trigger::Write(n) } else { Trigger::ReadWrite(n) }))).collect(),
                None => vec![on(place, trigger)],
            }
        }
        (Trigger::Touch { .. }, None) => vec![on(place, trigger)],
        (_, path) => {
            if let Some(v) = &view {
                free_register(&v.breakpoints)?;
            }
            vec![on(path.unwrap_or(place), trigger)]
        }
    };
    if session::put(app, points) {
        app.say(ctx, if write { format!("Stops when {name} changes") } else { format!("Stops when {name} is used") }, false);
    }
    Ok(())
}

fn types_len(d: &Doc, row: &Row) -> u64 {
    // One element of an array has the place of the whole array in its class.
    match row.what {
        Shown::Unknown | Shown::Gap => row.at.len as u64,
        _ => d.know.types.size_of(&row.ty).max(if row.name.starts_with('[') { 0 } else { row.at.len as u64 }),
    }
}

/// Other objects of the same kind, in the search.
fn alike(app: &mut App, ctx: &Context) -> Result<(), String> {
    let site = site(app).ok_or("Open a file or start a program first")?;
    let va = site.va.ok_or("There is nothing there")?;
    // Where it was in another run there may be anything now. How large it was is all that is left of it.
    let pid = app.debug.view().filter(|v| v.alive()).map(|v| v.pid);
    let earlier = site.object.as_ref().is_some_and(|o| o.pid.is_some() && o.pid != pid);
    let size = site.class().filter(|_| earlier).and_then(|c| commit::read(app, site.doc)?.class(c).ok()).map(|c| c.size as u64);
    let look = app.debug.look();
    let d = app.docs.iter_mut().find(|d| d.id == site.doc).ok_or("The file was closed")?;
    if d.live.is_none() {
        return Err("Start the program first".into());
    }
    if !shape_ui::alike_at(ctx, d, &look, va, size) {
        return Err("It has no table of functions and is no block of a heap, so there is nothing to tell others by".into());
    }
    commit::front(app, site.doc);
    app.act(ctx, Action::Reveal(View::Search));
    Ok(())
}

// ---------------------------------------------------------------- As text

/// What the user wrote about a row, or what would be written.
fn declared(y: Option<&Yours>, class: Option<&Class>, row: &Row) -> String {
    let own = || {
        let p = class?.pieces.iter().find(|p| p.offset == row.at.offset && p.name == row.at.name && !p.decl.is_empty() && !matches!(p.what, What::Unknown | What::Gap))?;
        Some(y?.source()[p.decl.clone()].trim().trim_end_matches(';').trim_end().to_string())
    };
    own().unwrap_or_else(|| {
        let name = if row.name.is_empty() || matches!(row.what, Shown::Unknown | Shown::Gap) { format!("unknown_{:X}", row.at.offset) } else { row.name.trim_matches(['[', ']']).to_string() };
        if matches!(row.what, Shown::Unknown | Shown::Gap) {
            return format!("BYTE {name}[{}]", row.at.len);
        }
        let ty = read::name(&row.ty);
        let bits = row.bits.map_or(String::new(), |b| format!(" : {}", b.1));
        match (ty.strip_suffix("(*)()"), ty.find('[')) {
            (Some(r), _) => format!("{r}(*{name})()"),
            (_, Some(i)) => format!("{} {name}{}", ty[..i].trim_end(), &ty[i..]),
            _ => format!("{ty}{}{name}{bits}", if ty.ends_with('*') { "" } else { " " }),
        }
    })
}

/// Rows as lines of C, with what is in them as a comment: `int health; // = 100`.
fn lines(app: &App, site: &Site, rows: &[Row]) -> String {
    let y = commit::read(app, site.doc);
    let types = y.as_ref().map(|y| y.types().clone()).unwrap_or_default();
    let mut out = String::new();
    let mut before = String::new();
    for r in rows.iter().filter(|r| !matches!(r.what, Shown::More(_) | Shown::Full | Shown::Table | Shown::Base)) {
        let class = y.as_ref().and_then(|y| y.class(&r.class).ok());
        let text = declared(y.as_deref(), class.as_deref(), r);
        // `int a, b;` is one line for two rows.
        if text == before {
            continue;
        }
        let bytes = r.va.and_then(|va| site.read(app, va, if matches!(r.what, Shown::Unknown | Shown::Gap) { r.at.len as usize } else { types.size_of(&r.ty) as usize }.min(LONG)));
        let value = bytes.and_then(|b| if matches!(r.what, Shown::Unknown | Shown::Gap) { Some(b.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")) } else { types::spelled_bytes(&types, &(r.ty.clone(), r.bits), &b) });
        let note = [value.map(|v| format!("// = {}", seen(&v))), Some(&*r.comment).filter(|c| !c.is_empty()).map(|c| format!("// {}", emit::line(c)))].into_iter().flatten().collect::<Vec<_>>().join(" ");
        out += &format!("{text};{}{note}\n", if note.is_empty() { "" } else { " " });
        before = text;
    }
    out
}

/// Fields of C over the unknown bytes from a row on. Whole declarations are added to the types.
fn paste(app: &mut App, ctx: &Context, site: &Site, row: &Row, text: &str) -> Result<(), String> {
    let start = text.trim_start();
    if text.contains('{') && ["struct", "typedef", "union", "enum", "class", "#"].iter().any(|w| start.starts_with(w)) {
        commit::act(app, ctx, Act::Append { doc: None, text: text.into() });
        return Ok(());
    }
    let y = commit::read(app, site.doc).ok_or("The file was closed")?;
    let fields = fields(&y, row.at.offset, text)?;
    let end = fields.iter().map(|f| f.offset as u64 + parse::expr(&f.ty, y.types()).map_or(0, |t| y.types().size_of(&t))).max().unwrap_or(0) as u32;
    let mut ops = vec![Op::Fields(fields)];
    if row.class.is_empty() {
        let s = &app.classes.pane;
        let size = raw(s, &Place(row.key.0.rfind('/').map_or("", |i| &row.key.0[..i]).into())) as u32;
        if end > size {
            ops.insert(0, Op::Resize(end));
        }
    } else if let Some(size) = y.class(&row.class).ok().map(|c| c.size).filter(|s| end > *s) {
        ops.insert(0, Op::Resize(end.max(size)));
    }
    act_on(app, ctx, site, std::slice::from_ref(row), ops)
}

/// The fields that a text declares, laid out from an offset on.
fn fields(y: &Yours, from: u32, text: &str) -> Result<Vec<New>, String> {
    let front = if from > 0 { format!("BYTE hexed_front[{from}];\n") } else { String::new() };
    let end = if text.trim_end().ends_with([';', '}']) || text.trim_end().lines().last().is_some_and(|l| l.contains("//")) { "" } else { ";" };
    let probe = Yours::read(&format!("struct hexed_paste {{\n{front}{text}{end}\n}};"), y.types(), y.types().ptr());
    let class = probe.class("hexed_paste").map_err(|_| "These are no fields in C")?;
    if let Some(p) = probe.problems().first() {
        return Err(p.split_once(": ").filter(|p| p.0.starts_with("line ")).map_or(p.as_str(), |p| p.1).to_string());
    }
    let mut out = vec![];
    for p in class.pieces.iter().filter(|p| p.what == What::Field && p.name != "hexed_front") {
        if p.bits.is_some() || !p.inner.is_empty() || p.locked.is_some() || p.name.is_empty() {
            return Err("Bits, and structures that are written out, belong in the text".into());
        }
        // A value that was copied along is not a remark about the field.
        let comment = if p.comment.starts_with("= ") { p.comment.split_once(" // ").map_or("", |c| c.1) } else { &p.comment };
        out.push(New { offset: p.offset, ty: read::name(&p.ty), name: p.name.clone(), comment: comment.into() });
    }
    if out.is_empty() { Err("These are no fields in C".into()) } else { Ok(out) }
}

fn copy_as(app: &mut App, ctx: &Context, lang: Lang) -> Result<(), String> {
    let class = open_class(app)?;
    let y = subject(app).and_then(|d| commit::read(app, d)).ok_or("The file was closed")?;
    let out = emit::own(&y, &[&class], lang);
    if out.text.is_empty() {
        return Err(format!("{class} cannot be written in that language"));
    }
    ctx.copy_text(out.text);
    app.say(ctx, format!("{class} copied{}", without(&out.left_out)), false);
    Ok(())
}

/// What a text does not say of all there was.
fn without(left_out: &[String]) -> String {
    match left_out {
        [] => String::new(),
        [one] => format!(". Left out: {one}"),
        [one, more @ ..] => format!(". Left out: {one}, and {} more", more.len()),
    }
}

/// Take a class of a PDB or of Windows into the text of the user, with all it holds.
fn adopt(app: &mut App, ctx: &Context) -> Result<(), String> {
    let class = open_class(app)?;
    let y = subject(app).and_then(|d| commit::read(app, d)).ok_or("The file was closed")?;
    if y.class(&class).is_ok() {
        return Err(format!("{class} is one of your types already"));
    }
    let out = emit::copied(y.types(), &class, &|_, _| None);
    if out.all.is_empty() {
        return Err(format!("{class} cannot be written in C"));
    }
    commit::act(app, ctx, Act::Append { doc: None, text: out.text() });
    if !out.left_out.is_empty() {
        app.say(ctx, format!("{class} is one of your types now{}", without(&out.left_out)), false);
    }
    Ok(())
}
