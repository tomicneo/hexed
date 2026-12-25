//! Changes to the classes somebody wrote, one part at a time.
//!
//! One reading of the text serves the pane, every edit and the check afterwards. Only the statement that
//! is meant is replaced, so comments and everything else stay as they were written.
use crate::re::types::{Kind, Type, TypeLib, Types, parse};
use std::{ops::Range, sync::Arc};

/// What the library made of the user's text is called.
const YOURS: &str = "Yours";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Field,
    Unknown,
    Gap,
    Base,
    Table,
}

/// Part of a class, in the order of its bytes.
#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub what: What,
    pub offset: u32,
    pub size: u32,
    pub ty: Type,
    pub bits: Option<(u8, u8)>,
    /// Empty for padding and for structures without a name.
    pub name: String,
    pub comment: String,
    /// Its statement in the source. Empty for what is not written there.
    pub decl: Range<usize>,
    /// The members of a structure that is written out in here.
    pub inner: Vec<Piece>,
    /// Why it can only be changed in the text.
    pub locked: Option<&'static str>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Class {
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub union: bool,
    pub packed: bool,
    pub range: Range<usize>,
    pub pieces: Vec<Piece>,
    pub locked: Option<&'static str>,
}

/// What the user wrote, read once.
pub struct Yours {
    source: Arc<str>,
    lib: Arc<TypeLib>,
    types: Types,
    problems: Vec<String>,
}

impl Yours {
    /// `known` is without the user's own library, see `others`.
    pub fn read(source: &str, known: &Types, ptr: u8) -> Self {
        let (lib, problems) = parse::lenient(YOURS, source, ptr, known);
        let lib = Arc::new(lib);
        let types = Types { libs: std::iter::once(lib.clone()).chain(known.libs.iter().cloned()).collect() };
        Self { source: source.into(), lib, types, problems }
    }
    pub fn source(&self) -> &Arc<str> {
        &self.source
    }
    /// Everything known, with what is written here in front.
    pub fn types(&self) -> &Types {
        &self.types
    }
    pub fn problems(&self) -> &[String] {
        &self.problems
    }
    /// The classes, structures and unions somebody wrote, in the order of the text. No enums, one name for
    /// each body.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.lib.defs.iter().filter(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_))).map(|d| &*d.name)
    }
    pub fn class(&self, _name: &str) -> Result<Arc<Class>, Refusal> {
        Err(later())
    }
}

/// The types without those of the library "Yours".
pub fn others(types: &Types) -> Types {
    Types { libs: types.libs.iter().filter(|l| l.name != YOURS).cloned().collect() }
}

/// The piece an operation is about. `offset` and `len` are those of the row, which may be a part of a
/// longer run of unknown bytes; `name` is empty then. It tells apart those that share a place;
/// `Player.pos.x` is `pos.x`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct At {
    pub offset: u32,
    pub len: u32,
    pub name: String,
}

/// What to do with named fields that would be covered.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Over {
    #[default]
    Refuse,
    Cover,
    Shift,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct New {
    pub offset: u32,
    pub ty: String,
    pub name: String,
    pub comment: String,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Op {
    Type { at: At, ty: String, over: Over },
    Rename { at: At, name: String },
    Comment { at: At, text: String },
    /// Many at once over unknown bytes, in one pass.
    Fields(Vec<New>),
    /// These bytes are unknown again. Nothing moves.
    Unknown { from: u32, len: u32 },
    Insert { at: u32, len: u32 },
    Remove { from: u32, len: u32 },
    Resize(u32),
}

/// What the user saw when choosing. Checked against the source as it is by then.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Expect {
    pub size: Option<u32>,
    pub pieces: Vec<(u32, u32, String)>,
}

/// `new` is read already, so that nobody has to do it again.
pub struct Amended {
    pub new: Yours,
    pub size: u32,
    /// Classes that hold it and changed as well.
    pub also: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Refusal {
    Covers { name: String, offset: u32 },
    Inside(String),
    Locked(&'static str),
    Stale,
    Said(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refusal::Covers { name, offset } => write!(f, "This would cover {name} at +{offset:X}"),
            Refusal::Inside(name) => write!(f, "That is in the middle of {name}"),
            Refusal::Locked(why) => f.write_str(why),
            Refusal::Stale => f.write_str("It was changed meanwhile. Look again"),
            Refusal::Said(text) => f.write_str(text),
        }
    }
}

fn later() -> Refusal {
    Refusal::Said("Not there yet".into())
}

/// All or nothing.
pub fn amend(_old: &Yours, _class: &str, _ops: &[Op], _expect: &Expect) -> Result<Amended, Refusal> {
    Err(later())
}

/// Append a new class of unknown bytes, or the declarations given.
pub fn create(_old: &Yours, _name: &str, _size: u32) -> Result<Amended, Refusal> {
    Err(later())
}

/// This one works already, since the shapes of objects and the assistant add their types with it.
pub fn append(old: &Yours, text: &str) -> Result<Amended, Refusal> {
    let known = others(&old.types);
    let source = format!("{}\n\n{}\n", old.source.trim_end(), text.trim()).trim_start().to_string();
    let new = Yours::read(&source, &known, old.lib.ptr);
    // What could not be read before is no fault of the new part.
    let plain = |p: &str| p.split_once(": ").filter(|_| p.starts_with("line ")).map_or(p, |x| x.1).to_string();
    let before: Vec<String> = old.problems.iter().map(|p| plain(p)).collect();
    match new.problems.iter().find(|p| !before.contains(&plain(p))) {
        Some(p) => Err(Refusal::Said(p.clone())),
        None => Ok(Amended { new, size: 0, also: vec![] }),
    }
}

pub fn remove(_old: &Yours, _class: &str) -> Result<Amended, Refusal> {
    Err(later())
}

pub fn rename(_old: &Yours, _class: &str, _new: &str) -> Result<Amended, Refusal> {
    Err(later())
}

/// The same in a type expression, such as `Player *[4]`.
pub fn renamed(expression: &str, _old: &str, _new: &str) -> String {
    expression.into()
}

/// The same in a question: only behind `:` and in front of `.`, never in quotes.
pub fn renamed_ask(question: &str, _old: &str, _new: &str) -> String {
    question.into()
}

/// A valid C name made of any text, such as `std::pair<int,char *>`. Empty if nothing is left.
pub fn c_name(_text: &str) -> String {
    String::new()
}

pub fn free_name(_y: &Yours, base: &str) -> String {
    base.into()
}

/// Whether this is a name given by the offset, such as `unknown_18` at +18.
pub fn automatic(_name: &str, _offset: u32) -> bool {
    false
}
