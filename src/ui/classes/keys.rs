//! Everything a row can be told to do, once: the keys, the menu and the tooltips read this table.
use super::{model::Pane, rows::Plan};
use crate::ui::{app::App, commands::Cmd};
use eframe::egui::{Context, Id, Key, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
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
    /// Stop when it changes, or no longer.
    Stop,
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
}

/// How it is asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Keys {
    /// Read from `Event::Text`, since some need AltGr or Shift.
    Letter(char),
    Key(Key),
    Shift(Key),
    /// Whatever key that command has in the set in use.
    Of(Cmd),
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
pub const TABLE: &[(Do, &str, &str, Keys, Group)] = &[];

/// What a command of the app means among the rows.
pub fn of(cmd: Cmd) -> Option<Do> {
    Some(match cmd {
        Cmd::Undo => Do::Undo,
        Cmd::Redo => Do::Redo,
        Cmd::SelectAll => Do::SelectAll,
        Cmd::Back => Do::Back,
        Cmd::Forward => Do::Forward,
        Cmd::NextSibling => Do::NextSibling,
        Cmd::PrevSibling => Do::PreviousSibling,
        Cmd::Follow => Do::Enter,
        Cmd::Rename => Do::Name,
        Cmd::AddNote => Do::Comment,
        Cmd::Bookmark => Do::Duplicate,
        Cmd::InterpretAs => Do::Type,
        Cmd::Find => Do::Filter,
        Cmd::Goto => Do::Goto,
        Cmd::Definition => Do::Declaration,
        Cmd::ToggleBreakpoint | Cmd::BreakOnWrite => Do::Stop,
        Cmd::WhoWrites => Do::WhoWrites,
        Cmd::WhoUses => Do::WhoUses,
        _ => return None,
    })
}

/// Reads the keys of the focused row.
pub fn take(_ui: &Ui, _id: Id, _s: &mut Pane, _plan: &Plan) -> Vec<Do> {
    vec![]
}

/// Where both ways end: a key of the row, and a command of the app.
pub(in crate::ui) fn carry_out(app: &mut App, ctx: &Context, what: Do) {
    match what {
        Do::Undo => super::commit::act(app, ctx, super::Act::Undo),
        Do::Redo => super::commit::act(app, ctx, super::Act::Redo),
        _ => {}
    }
}
