//! What the parts of the classes hand to each other.
use super::{edit, guess, memory, rows, who};
use crate::core::jobs::Job;
use crate::re::{
    know::Object,
    source::amend::{At, Expect, Op, Yours},
    types::Type,
};
use crate::ui::moving::Watch;
use eframe::egui::Id;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

/// Which project the classes of a document are in.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Home {
    /// An open document that is no memory.
    Doc(u64),
    /// The file of the main module, open or not.
    File(PathBuf),
    /// The program has no file. Kept in `Live::own` of this memory document, only while it runs.
    Own(u64),
}

/// What can be asked for. It says what to do and not what comes of it, since the text may be another one
/// by the time it is done.
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    /// Change a class of the subject's home. All of it is one step to undo.
    Change { class: String, ops: Vec<Op>, expect: Expect, say: &'static str },
    /// Make a class and fill it. Without a name it gets the next free one.
    Create { name: String, size: u32, to: For, then: Vec<Op> },
    /// Declarations, as text. `doc` is the document they are said in, if that is not the subject.
    Append { doc: Option<u64>, text: String },
    RenameClass { old: String, new: String },
    RemoveClass(String),
    Duplicate(String),
    /// Open an object, or bring its tab up. An empty type means nobody knows yet.
    Open { at: String, ty: String },
    /// Exchange or close the object of tab `n`, if that is still `was`.
    Object { n: usize, was: Object, now: Option<Object> },
    /// Whole values, checked again before they are written.
    Write(Pinned),
    /// Show the declaration of a class, or without a name all that the user has declared. Whoever asks for it
    /// from a message or a menu cannot say which file is meant.
    Show(String),
    Undo,
    Redo,
}

/// What is to be one of the new class. It says so in the same step.
#[derive(Clone, PartialEq, Debug)]
pub enum For {
    Nobody,
    /// The open object with this expression.
    Object(String),
    /// What this field points to. The field becomes `Name *`.
    Pointer { class: String, at: At },
}

/// Where a row is: `18`, `20>`, `20>/18`, `40/[3]/8`. A name follows where several share a place: `10:x`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Key(pub Arc<str>);

/// Everything a written value depends on, fixed when the field was opened.
#[derive(Clone, PartialEq, Debug)]
pub struct Pinned {
    pub doc: u64,
    pub pid: Option<u32>,
    pub at: String,
    pub path: Key,
    pub class: String,
    pub va: u64,
    pub ty: Type,
    pub bits: Option<(u8, u8)>,
    pub was: Vec<u8>,
    pub is: Vec<u8>,
}

/// A part of a row that can be typed into.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Part {
    Name,
    Value,
    Type,
    Comment,
    Address,
    Size,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Cell {
    pub key: Key,
    pub what: Part,
}

/// A choice that the foot offers until the next key.
#[derive(Clone, PartialEq, Debug)]
pub struct Choice {
    pub text: String,
    pub ways: Vec<(&'static str, Act)>,
}

/// What the user does in the pane. Taken out of the app while it is drawn.
#[derive(Default)]
pub struct Pane {
    /// Which object is open, by where the classes are kept.
    pub tab: HashMap<Home, usize>,
    /// Rows that are unfolded.
    pub open: HashSet<Key>,
    /// How much of a long array is shown.
    pub more: HashMap<Key, usize>,
    /// How many bytes a row of unknown ones has, if not as many as a pointer.
    pub widths: HashMap<Key, u8>,
    /// The row that the keys are about.
    pub focus: Option<Key>,
    /// Where the selection began.
    pub anchor: Option<Key>,
    pub selected: BTreeSet<Key>,
    pub filter: String,
    /// Only what changed since then is shown.
    pub since: Option<f64>,
    pub editing: Option<edit::Editing>,
    /// Objects that were looked at before this one, and those gone back from.
    pub back: Vec<Object>,
    pub forward: Vec<Object>,
    pub memory: memory::Pages,
    pub hints: guess::Cache,
    pub who: Option<who::Asked>,
    pub rows: rows::Cache,
    pub choice: Option<Choice>,
    /// The focused row, while the key for a breakpoint is about its field.
    pub watching: Option<Id>,
    /// What was read of the text, by where that is kept, and a newer one if that takes longer than a frame.
    pub yours: Option<(Home, Arc<Yours>)>,
    pub(super) reading: Option<(Home, Job<Yours>)>,
    pub(in crate::ui) watch: Option<Arc<Watch>>,
    /// Since the last frame.
    pub(super) drawn: bool,
    /// The keyboard came to the pane, and a row or the address is to have it.
    pub(super) entered: bool,
}
