//! Changes the classes in a text of C that somebody wrote, and nothing else in it.
//!
//! The text is the only truth. `Yours` reads it once: the parser says what lies where, `declare` says
//! where that stands. A change is worked out as a layout first, `Work`, then written with the smallest
//! splices that give it, and then the new text is read again. Unless the class is exactly as wanted and
//! everything else as before, the change is refused.
use super::{
    declare::{self, Declaration, outline},
    definition::{element, fields, is_enum, settle},
    text::{Ink, is_word, parts},
};
use crate::{core::inspect::{seen, unseen}, re::types::{Def, Kind, Prim, Type, TypeLib, Types, parse, read}};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    ops::Range,
    rc::Rc,
    sync::{Arc, OnceLock},
};

const TEXT: &str = "Change this one in its text";
const TWICE: &str = "It is declared twice. Change it in the text";
const MOVED: &str = "Changing this would move other fields. Nothing was changed";
const HUGE: &str = "That is far too large";
/// As the parser has it.
const LARGEST: u64 = 1 << 31;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Field,
    /// Bytes that are written down as unknown.
    Unknown,
    /// Bytes that nothing in the text speaks of.
    Gap,
    Base,
    /// The pointer that virtual functions need.
    Table,
}

/// Part of a class, in the order of its bytes.
#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub what: What,
    /// From the start of the class, also in `inner`.
    pub offset: u32,
    pub size: u32,
    pub ty: Type,
    pub bits: Option<(u8, u8)>,
    /// Empty for padding and for structures without a name. In `inner` without what is around it.
    pub name: String,
    pub comment: String,
    /// Its statement in the source. Empty for what is not written there.
    pub decl: Range<usize>,
    /// The members of a structure that is written out in here. In an array those of its first element.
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

/// What the user wrote, read once. Cheap to clone.
#[derive(Clone)]
pub struct Yours {
    source: Arc<str>,
    lib: Arc<TypeLib>,
    types: Types,
    problems: Arc<[String]>,
    bodies: Arc<[Body]>,
    /// By the names that the text gives them. Several with one name are a mistake.
    index: Arc<HashMap<Arc<str>, Vec<usize>>>,
    /// What the text calls a macro, once somebody asks.
    macros: Arc<OnceLock<HashSet<String>>>,
}

/// A class in the text.
struct Body {
    decl: Declaration,
    name: Arc<str>,
    read: OnceLock<Result<Arc<Read>, Refusal>>,
}

/// A class taken apart.
struct Read {
    class: Arc<Class>,
    nodes: Vec<Node>,
    level: Vec<Stmt>,
    body: Range<usize>,
    pack: u32,
    /// Types that are only spelled out inside of it.
    own: HashSet<Arc<str>>,
}

/// A piece, the statement and the name in it that it comes from, and what is in it.
struct Node {
    piece: Piece,
    from: Option<(usize, usize)>,
    inner: Vec<Node>,
    union: bool,
    far: Option<Box<Far<Node>>>,
}

/// A structure that is spelled out behind a pointer, as in `struct { int x; } *list;`. It is no part of
/// the bytes of the class, but the packing of the class is its own as well.
struct Far<T> {
    parts: Vec<T>,
    union: bool,
    size: u32,
    align: u32,
    /// Whether all of it could be matched with the text.
    fine: bool,
}

/// A statement in the body of a structure.
struct Stmt {
    range: Range<usize>,
    /// The comment behind it on the same line, empty if there is none.
    note: Range<usize>,
    names: Vec<Range<usize>>,
    body: Option<Range<usize>>,
    tag: Option<Range<usize>>,
    kind: Option<&'static str>,
    other: bool,
    inner: Vec<Stmt>,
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
    /// Move them and all behind them by as much as the row grows.
    Shift,
}

/// A field to make. Without a name it gets one from its offset.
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
    /// An empty name gives back the one by its offset.
    Rename { at: At, name: String },
    Comment { at: At, text: String },
    /// Many at once over unknown bytes, in one pass. A name that is taken gets a number.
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
    /// Offset, size and name.
    pub pieces: Vec<(u32, u32, String)>,
}

/// `new` is read already, so that nobody has to do it again.
pub struct Amended {
    pub new: Yours,
    /// Of the class. That of the first one declared after `append`, 0 after `remove`.
    pub size: u32,
    /// Classes that hold it and changed as well. After `remove`, those that still point to it.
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
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Covers { name, offset } => write!(f, "This would cover {name} at +{offset:X}"),
            Self::Inside(name) => write!(f, "That is in the middle of {name}"),
            Self::Locked(why) => f.write_str(why),
            Self::Stale => f.write_str("It was changed meanwhile. Look again"),
            Self::Said(text) => f.write_str(text),
        }
    }
}

fn said<T>(text: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::Said(text.into()))
}

// ---- reading

impl Yours {
    /// `known` is without the user's own library, see `others`.
    pub fn read(source: &str, known: &Types, ptr: u8) -> Self {
        let (lib, problems) = parse::lenient("Yours", source, ptr, known);
        let mut bodies = vec![];
        let mut index: HashMap<Arc<str>, Vec<usize>> = HashMap::new();
        for decl in declare::declarations(source).0 {
            if decl.body.is_none() || is_enum(source, &decl) {
                continue;
            }
            let names = || decl.names.iter().map(|n| &source[n.clone()]);
            let shape = |n: &str| lib.get(n).filter(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_)));
            // `typedef struct { ... } *PA;` has no name but that of the pointer.
            let behind = |n: &str| match &lib.get(n)?.kind {
                Kind::Alias(Type::Pointer(t)) if let Type::Named(to) = &**t && to.split("::").next() == Some(n) => shape(to),
                _ => None,
            };
            let def = names().find_map(shape).or_else(|| names().find_map(behind));
            // Behind the braces stands the name that people know, in front of them only a tag.
            let known = || names().find(|n| !n.starts_with('_') && !n.starts_with("tag")).or_else(|| names().next()).unwrap_or("");
            let name = def.map_or_else(|| known().into(), |d| d.name.clone());
            index.entry(name.clone()).or_default().push(bodies.len());
            bodies.push(Body { decl, name, read: OnceLock::new() });
        }
        let lib = Arc::new(lib);
        let types = Types { libs: std::iter::once(lib.clone()).chain(known.libs.iter().cloned()).collect() };
        Self { source: source.into(), lib, types, problems: problems.into(), bodies: bodies.into(), index: Arc::new(index), macros: Arc::default() }
    }

    pub fn source(&self) -> &Arc<str> {
        &self.source
    }

    /// Whether this is what `source` says next to these types, which may have the user's own among them.
    pub fn is_of(&self, source: &str, types: &Types) -> bool {
        let known = types.libs.iter().filter(|l| l.name != "Yours");
        *self.source == *source && self.lib.ptr == types.ptr() && known.clone().count() + 1 == self.types.libs.len() && known.zip(&self.types.libs[1..]).all(|(a, b)| Arc::ptr_eq(a, b))
    }

    /// Everything known, with what is written here in front.
    pub fn types(&self) -> &Types {
        &self.types
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// The classes, structures and unions somebody wrote, in the order of the text. No enums, one name for each body.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.bodies.iter().enumerate().filter(|(i, b)| self.index[&b.name][0] == *i).map(|(_, b)| &*b.name)
    }

    /// A class by one of its names. One that is locked is there to look at.
    pub fn class(&self, name: &str) -> Result<Arc<Class>, Refusal> {
        self.taken_apart(name).map(|r| r.class.clone())
    }

    /// Whether a `#define` has this name, so that C reads something else there.
    fn is_macro(&self, name: &str) -> bool {
        let find = || {
            let mut out = HashSet::new();
            parts(&self.source, |r, _| {
                let line = self.source[r].trim_start_matches('#').trim_start();
                if let Some(rest) = line.strip_prefix("define").filter(|r| r.starts_with([' ', '\t'])).map(str::trim_start) {
                    out.insert(rest[..rest.bytes().take_while(|b| is_word(*b)).count()].to_string());
                }
            }, |_, _| {});
            out
        };
        self.macros.get_or_init(find).contains(name)
    }

    /// The same types without those of the user.
    fn known(&self) -> Types {
        Types { libs: self.types.libs[1..].to_vec() }
    }

    fn again(&self, source: &str) -> Self {
        Self::read(source, &self.known(), self.lib.ptr)
    }

    fn taken_apart(&self, name: &str) -> Result<Arc<Read>, Refusal> {
        let own = settle(&self.types, name).filter(|d| self.lib.get(&d.name).is_some_and(|o| std::ptr::eq(o, *d)));
        let Some(all) = own.and_then(|d| self.index.get(&d.name)).or_else(|| self.index.get(name)) else { return said(format!("There is no class {name}")) };
        let body = &self.bodies[all[all.len() - 1]];
        body.read.get_or_init(|| self.take_apart(body, all.len() > 1).map(Arc::new)).clone()
    }

    fn take_apart(&self, body: &Body, twice: bool) -> Result<Read, Refusal> {
        let text = &*self.source;
        let d = &body.decl;
        let Some(def) = self.lib.get(&body.name) else { return Err(self.trouble(body)) };
        let braces = d.body.clone().unwrap_or(d.range.end..d.range.end);
        let o = outline(text, braces.clone());
        let level = statements(text, &o);
        let mut directives = o.directives;
        parts(&text[d.range.clone()], |_, _| directives = true, |_, _| {});
        let mut own = HashSet::new();
        let mut fine = true;
        let head = &text[d.range.start..braces.start];
        let nodes = self.nodes(def, &level, 0, inherits(head), &mut own, &mut fine);
        let locked = match () {
            _ if twice => Some(TWICE),
            _ if directives || d.idl || !fine => Some(TEXT),
            _ => None,
        };
        let packed = |s: &str| s.contains("__attribute__") && s.contains("packed");
        let pack = if packed(head) || packed(&text[braces.end..d.range.end]) { 1 } else { d.pack as u32 };
        let class = Class { name: def.name.to_string(), size: def.size, align: def.align, union: matches!(def.kind, Kind::Union(_)), packed: pack == 1, range: d.range.clone(), pieces: nodes.iter().map(Node::whole).collect(), locked };
        Ok(Read { class: Arc::new(class), nodes, level, body: braces, pack, own })
    }

    /// What the parser has against a class, in its words.
    fn trouble(&self, body: &Body) -> Refusal {
        let line = |at: usize| self.source[..at].bytes().filter(|b| *b == b'\n').count() as u32 + 1;
        let lines = line(body.decl.range.start)..line(body.decl.range.end) + 1;
        let on = |p: &&String| p.strip_prefix("line ").and_then(|p| p.split_once(':')).and_then(|p| p.0.parse().ok()).is_some_and(|n: u32| lines.contains(&n));
        let about = |p: &&String| p.contains(&format!("'{}'", body.name));
        let found = self.problems.iter().find(on).or_else(|| self.problems.iter().find(about)).or(self.problems.first().filter(|_| self.lib.defs.is_empty()));
        Refusal::Said(found.cloned().unwrap_or_else(|| format!("{} cannot be read", body.name)))
    }

    /// The parts of `def`, whose members are `stmts`. `fine` is taken back if not all of them can be
    /// matched, such as when a macro makes some.
    fn nodes(&self, def: &Def, stmts: &[Stmt], base: u32, cpp: bool, own: &mut HashSet<Arc<str>>, fine: &mut bool) -> Vec<Node> {
        let text = &*self.source;
        let all = fields(def);
        let cpp = cpp || all.first().is_some_and(|f| &*f.name == "__vfptr");
        let mut places: HashMap<&str, (usize, usize)> = HashMap::new();
        for (s, stmt) in stmts.iter().enumerate() {
            for (n, r) in stmt.names.iter().enumerate() {
                *fine &= places.insert(&text[r.clone()], (s, n)).is_none();
            }
        }
        let mut from: Vec<Option<(usize, usize)>> = all.iter().map(|f| if f.name.is_empty() { None } else { places.remove(&*f.name) }).collect();
        *fine &= places.is_empty();
        // Those without a name follow each other as in the text. Bases come first, so go backwards.
        let mut bare: Vec<usize> = (0..all.len()).filter(|&i| all[i].name.is_empty()).collect();
        for (s, stmt) in stmts.iter().enumerate().rev().filter(|(_, s)| !s.other && s.names.is_empty() && s.kind != Some("enum")) {
            let last = |i: usize| match &all[i].ty {
                Type::Named(n) => n.rsplit("::").next().unwrap_or("").to_string(),
                _ => String::new(),
            };
            let fits = bare.last().is_some_and(|&i| match (&stmt.body, &stmt.tag) {
                (Some(_), None) => stmt.kind.is_some_and(|k| last(i).strip_prefix(k).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))),
                (Some(_), Some(tag)) => !cpp && last(i) == text[tag.clone()],
                (None, _) => text[stmt.range.clone()].trim_end_matches(';').trim_end().ends_with(&last(i)),
            });
            if fits {
                from[bare.pop().unwrap_or(0)] = Some((s, 0));
            } else {
                *fine &= stmt.body.is_none() || stmt.tag.is_some();
            }
        }
        let first = from.iter().position(Option::is_some).unwrap_or(all.len());
        // Of the statements with several names, taken apart once for all of them.
        let mut lists: HashMap<usize, Option<Declarators>> = HashMap::new();
        let mut out: Vec<Node> = Vec::with_capacity(all.len());
        let mut end = 0;
        for (i, f) in all.iter().enumerate() {
            if f.offset > end && !matches!(def.kind, Kind::Union(_)) {
                out.push(gap(base + end, f.offset - end));
            }
            let size = self.types.size_of(&f.ty).min(LARGEST) as u32;
            end = end.max(f.offset.saturating_add(size));
            let what = match from[i] {
                Some(_) if f.bits.is_none() && unspoken(&self.types, &f.ty, &f.name) => What::Unknown,
                Some(_) => What::Field,
                None if i == 0 && &*f.name == "__vfptr" => What::Table,
                None if i < first && f.name.is_empty() => What::Base,
                None => What::Field,
            };
            *fine &= from[i].is_some() || what != What::Field;
            let mut inner = vec![];
            let mut union = false;
            let mut far = None;
            let mut decl = 0..0;
            let mut comment = String::new();
            if let Some((s, n)) = from[i] {
                let stmt = &stmts[s];
                decl = stmt.range.clone();
                comment = if stmt.names.len() < 2 { remark(&text[stmt.note.clone()]) } else { lists.entry(s).or_insert_with(|| declarators(text, stmt)).as_ref().and_then(|d| Some(remark(&text[d.list.get(n)?.1.clone()]))).unwrap_or_default() };
                if stmt.kind.is_some() {
                    if let Type::Named(n) = leaf(&f.ty) && self.lib.get(n).is_some() {
                        own.insert(n.clone());
                    }
                    if let (Some(b), Type::Named(n)) = (&stmt.body, leaf(&f.ty)) && let Some(d) = self.lib.get(n) {
                        let cpp = inherits(&text[stmt.range.start..b.start]);
                        let one = matches!(d.kind, Kind::Union(_));
                        if matches!(element(&f.ty), Type::Named(_)) {
                            union = one;
                            inner = self.nodes(d, &stmt.inner, base + f.offset, cpp, own, fine);
                            // Several names have these members in common.
                            if stmt.names.len() > 1 {
                                inner.iter_mut().for_each(Node::lock);
                            }
                        } else {
                            let mut fine = true;
                            let parts = self.nodes(d, &stmt.inner, 0, cpp, own, &mut fine);
                            far = Some(Box::new(Far { parts, union: one, size: d.size, align: d.align, fine }));
                        }
                    }
                }
            }
            let locked = (what != What::Field && what != What::Unknown || f.name.is_empty() || from[i].is_none() || f.ty == Type::Function).then_some(TEXT);
            let piece = Piece { what, offset: base + f.offset, size, ty: f.ty.clone(), bits: f.bits, name: f.name.to_string(), comment, decl, inner: vec![], locked };
            out.push(Node { piece, from: from[i], inner, union, far });
        }
        if def.size > end {
            out.push(gap(base + end, def.size - end));
        }
        out
    }
}

/// The types without those of the library "Yours".
pub fn others(types: &Types) -> Types {
    Types { libs: types.libs.iter().filter(|l| l.name != "Yours").cloned().collect() }
}

fn gap(offset: u32, size: u32) -> Node {
    let ty = Type::Array(Box::new(Type::Prim(Prim::Int(1, false))), size);
    Node { piece: Piece { what: What::Gap, offset, size, ty, bits: None, name: String::new(), comment: String::new(), decl: 0..0, inner: vec![], locked: None }, from: None, inner: vec![], union: false, far: None }
}

impl Node {
    fn whole(&self) -> Piece {
        Piece { inner: self.inner.iter().map(Node::whole).collect(), ..self.piece.clone() }
    }
    fn lock(&mut self) {
        self.piece.locked = Some(TEXT);
        self.inner.iter_mut().for_each(Node::lock);
    }
}

/// Whether what stands in front of a body makes it a class of C++, in which a type with a name that is
/// defined inside is no member.
fn inherits(head: &str) -> bool {
    let mut yes = false;
    declare::words(head, |w, _| yes |= matches!(w, ":" | "class"));
    yes
}

/// The statements of a body, each with those inside of it.
fn statements(text: &str, o: &declare::Outline) -> Vec<Stmt> {
    let mut open: Vec<Stmt> = vec![];
    for s in &o.statements {
        let inside = open.iter().rposition(|i| i.range.start < s.range.start).map_or(0, |i| i + 1);
        let inner = open.split_off(inside);
        let from = o.members.partition_point(|m| m.at.start < s.range.start);
        let names = o.members[from..].iter().take_while(|m| m.at.start < s.range.end).filter(|m| m.decl == s.range).map(|m| m.at.clone()).collect();
        open.push(Stmt { range: s.range.clone(), note: note(text, s.range.end), names, body: s.body.clone(), tag: s.tag.clone(), kind: s.kind, other: s.other, inner });
    }
    open
}

/// The comment that follows on the same line, empty if there is none or if it goes on below.
fn note(text: &str, at: usize) -> Range<usize> {
    let rest = &text[at..];
    let start = at + rest.len() - rest.trim_start_matches([' ', '\t']).len();
    let rest = &text[start..];
    if rest.starts_with("//") {
        let line = rest.split('\n').next().unwrap_or("");
        return start..start + line.trim_end_matches('\r').len();
    }
    match rest.starts_with("/*").then(|| rest[2..].find("*/")).flatten() {
        Some(n) if !rest[..n + 4].contains('\n') => start..start + n + 4,
        _ => at..at,
    }
}

/// What a comment says.
fn remark(raw: &str) -> String {
    match raw.strip_prefix("/*") {
        Some(t) => t.strip_suffix("*/").unwrap_or(t).trim_start_matches(['*', '!', '<']).trim_end_matches('*').trim().into(),
        None => raw.trim_start_matches(['/', '!', '<']).trim().into(),
    }
}

/// Two comments that belong to one field now.
fn both(a: &str, b: &str) -> String {
    if a.is_empty() || b.is_empty() || a == b { format!("{}{}", a, if a == b { "" } else { b }) } else { format!("{a}; {b}") }
}

/// A comment as it can stand on one line and be read back.
fn clean(text: &str) -> String {
    let mut t = seen(text);
    while t.contains("*/") {
        t = t.replace("*/", "* /");
    }
    // At the end of a line it would go on in the next one.
    t.trim_end_matches(|c: char| c == '\\' || c.is_whitespace()).trim_start().into()
}

/// `int *a, b;` taken apart: `int `, then each name with what belongs to it and its comment.
struct Declarators {
    front: Range<usize>,
    list: Vec<(Range<usize>, Range<usize>)>,
}

fn declarators(text: &str, stmt: &Stmt) -> Option<Declarators> {
    let start = stmt.range.start;
    let mut toks: Vec<(Ink, Range<usize>)> = vec![];
    parts(&text[stmt.range.clone()], |_, _| {}, |ink, r| toks.push((ink, r.start + start..r.end + start)));
    let word = |i: usize| toks.get(i).map_or("", |t| &text[t.1.clone()]);
    let mut first = toks.iter().position(|t| Some(&t.1) == stmt.names.first())?;
    while first > 0 {
        let sign = |i: usize| matches!(word(i), "*" | "&" | "(" | "^");
        if !(sign(first - 1) || first > 1 && toks[first - 1].0 != Ink::Sign && sign(first - 2)) {
            break;
        }
        first -= 1;
    }
    let mut list = vec![];
    let mut from = toks.get(first)?.1.start;
    let front = start..from;
    let mut depth = 0;
    for (i, t) in toks.iter().enumerate().skip(first) {
        match word(i) {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            "," if depth == 0 => {
                // What stands behind the comma at the end of the line is about the name before it.
                let n = note(text, t.1.end);
                let n = if !n.is_empty() && blank(text, n.end) { n } else { t.1.end..t.1.end };
                list.push((from..t.1.start, n.clone()));
                let rest = &text[n.end..stmt.range.end];
                from = n.end + rest.len() - rest.trim_start().len();
            }
            ";" if depth == 0 => list.push((from..t.1.start, stmt.note.clone())),
            _ => {}
        }
    }
    (list.len() == stmt.names.len()).then_some(Declarators { front, list })
}

/// Whether nothing follows on the line. It looks no further than it must, since a line can be long.
fn blank(text: &str, at: usize) -> bool {
    let rest = text[at..].trim_start_matches(|c: char| c != '\n' && c.is_whitespace());
    rest.is_empty() || rest.starts_with('\n')
}

/// The comments in a part of a text, each for itself.
fn comments(text: &str, r: Range<usize>) -> Vec<Range<usize>> {
    let mut out = vec![];
    let mut look = |from: usize, to: usize| {
        let mut at = from;
        loop {
            let rest = &text[at..to];
            at = to - rest.trim_start().len();
            let rest = &text[at..to];
            let len = match rest.get(..2) {
                Some("/*") => rest[2..].find("*/").map_or(rest.len(), |n| n + 4),
                // A backslash takes the next line along.
                Some("//") => rest.split_inclusive('\n').scan(true, |on, l| std::mem::replace(on, l.trim_end_matches(['\r', '\n']).ends_with('\\')).then_some(l.len())).sum(),
                _ => return,
            };
            out.push(at..at + rest[..len].trim_end().len());
            at += len;
        }
    };
    let mut at = r.start;
    declare::words(&text[r.clone()], |_, w| {
        look(at, r.start + w.start);
        at = r.start + w.end;
    });
    look(at, r.end);
    out
}

/// Whether a comment has its lines for itself.
fn alone_there(text: &str, c: &Range<usize>) -> bool {
    indent(text, c.start).is_some() && blank(text, c.end)
}

/// A part of a declaration without the comments in it.
fn bare(text: &str, r: Range<usize>) -> String {
    let all = comments(text, r.clone());
    if all.is_empty() {
        return text[r].into();
    }
    let ends = std::iter::once(r.start).chain(all.iter().map(|c| c.end));
    let starts = all.iter().map(|c| c.start).chain([r.end]);
    ends.zip(starts).map(|(a, b)| text[a..b].trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Behind pointers and arrays.
fn leaf(ty: &Type) -> &Type {
    match ty {
        Type::Pointer(t) | Type::Array(t, _) | Type::Counted(t, _) => leaf(t),
        t => t,
    }
}

/// Whether these are bytes that somebody only wrote down because they are there.
fn unspoken(types: &Types, ty: &Type, name: &str) -> bool {
    let byte = |t: &Type| matches!(t, Type::Prim(Prim::Int(1, _) | Prim::Hex(1) | Prim::Char(1)));
    let bytes = match types.strip(ty) {
        Type::Array(t, 1..) => byte(types.strip(t)),
        Type::Prim(Prim::Hex(_) | Prim::Int(1, _)) => true,
        _ => false,
    };
    let n = name.trim_start_matches('_').to_ascii_lowercase();
    let rest = n.strip_prefix("unknown").or(n.strip_prefix("padding")).or(n.strip_prefix("pad")).or(n.strip_prefix("gap"));
    bytes && rest.is_some_and(|r| r.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_'))
}

// ---- names

/// Words of C and C++ that cannot be names.
const RESERVED: &str = " alignas alignof and and_eq asm auto bitand bitor bool break case catch char class compl const const_cast consteval constexpr constinit continue decltype default delete do double dynamic_cast else enum explicit export extern false float for friend goto if inline int long mutable namespace new noexcept not not_eq nullptr operator or or_eq private protected public register reinterpret_cast requires restrict return short signed sizeof static static_assert static_cast struct switch template this thread_local throw true try typedef typeid typename union unsigned using virtual void volatile wchar_t while xor xor_eq ";

fn reserved(name: &str) -> bool {
    RESERVED.contains(&format!(" {name} "))
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(is_word) && !name.as_bytes()[0].is_ascii_digit() && !reserved(name)
}

/// A valid C name made of any text, such as `std::pair<int,char *>`. Empty if nothing is left.
pub fn c_name(text: &str) -> String {
    let mut out = String::new();
    let mut apart = false;
    for c in text.chars() {
        // Some letters of Korean are empty, and two names would look the same.
        let letter = c == '_' || c.is_alphanumeric() && !unseen(c);
        if letter {
            if apart && !out.is_empty() && !out.ends_with('_') && c != '_' {
                out.push('_');
            }
            out.push(c);
        }
        apart = !letter;
    }
    if out.bytes().all(|b| b == b'_') {
        return String::new();
    }
    if out.starts_with(|c: char| c.is_numeric()) {
        out.insert(0, '_');
    }
    if reserved(&out) {
        out.push('_');
    }
    out
}

/// A name for a class that nothing has yet: `base`, or with the next number behind it.
pub fn free_name(y: &Yours, base: &str) -> String {
    let base = Some(c_name(base)).filter(|b| !b.is_empty()).unwrap_or_else(|| "Class_1".into());
    let mut names = HashSet::new();
    declare::words(&y.source, |w, _| {
        names.insert(w);
    });
    let free = |n: &str| y.types.get(n).is_none() && !names.contains(n) && !builtin(n) && !y.is_macro(n);
    if free(&base) {
        return base;
    }
    let (stem, n) = base.rsplit_once('_').and_then(|(s, n)| Some((s, n.parse::<u32>().ok().filter(|_| !s.is_empty())?))).unwrap_or((&base, 1));
    (n.saturating_add(1)..).map(|n| format!("{stem}_{n}")).find(|n| free(n)).unwrap_or_default()
}

fn builtin(name: &str) -> bool {
    parse::builtins(8).any(|(n, _)| n == name)
}

/// `pointer_18_2` as `pointer_`, `18` and what tells it from others.
fn by_offset(name: &str) -> Option<(&str, &str)> {
    let bare = name.trim_start_matches('_');
    let word = ["field", "pointer", "text", "call", "vtable", "handle", "unknown", "padding", "pad", "gap"].into_iter().find(|w| bare.starts_with(w))?;
    let rest = &bare[word.len()..];
    let digits = rest.strip_prefix('_').or(matches!(word, "padding" | "pad" | "gap").then_some(rest))?;
    let (hex, more) = digits.split_once('_').unwrap_or((digits, "0"));
    let fine = !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) && !more.is_empty() && more.bytes().all(|b| b.is_ascii_digit());
    fine.then(|| (&name[..name.len() - digits.len()], hex))
}

/// Whether this is a name given by the offset, such as `unknown_18` at +18.
pub fn automatic(name: &str, offset: u32) -> bool {
    by_offset(name).is_some_and(|(_, hex)| u32::from_str_radix(hex, 16) == Ok(offset))
}

/// How a field without a name is called.
fn word_for(types: &Types, ty: &Type, offset: u32) -> &'static str {
    let ty = types.strip(ty);
    match ty {
        Type::Array(t, _) if matches!(types.strip(t), Type::Prim(Prim::Char(_))) => "text",
        Type::Pointer(t) => match types.strip(t) {
            Type::Pointer(_) if offset == 0 => "vtable",
            Type::Function => "call",
            Type::Prim(Prim::Char(_)) => "text",
            _ => "pointer",
        },
        _ => "field",
    }
}

/// Whether a field of this name is read as one, and stands where `declare` finds it.
fn can_be_field(name: &str) -> bool {
    let probe = Yours::read(&format!("struct hexed_probe {{ int {name}; int hexed_other; }};"), &Types::default(), 8);
    probe.class("hexed_probe").is_ok_and(|c| c.locked.is_none() && c.pieces.len() == 2 && c.pieces[0].name == name)
}

fn check_name(y: &Yours, name: &str) -> Result<(), Refusal> {
    if !valid(name) || !can_be_field(name) {
        return said(format!("{name} cannot be a name. Use letters, digits and _"));
    }
    if y.is_macro(name) {
        return said(format!("A #define is called {name}"));
    }
    Ok(())
}

fn check_class_name(y: &Yours, name: &str) -> Result<(), Refusal> {
    let probe = || Yours::read(&declared(name, 4, "\n"), &Types::default(), 8).class(name).is_ok_and(|c| c.name == name && c.locked.is_none());
    if !valid(name) {
        return said(format!("{name} cannot be a name. Use letters, digits and _"));
    }
    if y.lib.get(name).is_some() || y.index.contains_key(name) || builtin(name) {
        return said(format!("There is a {name} already"));
    }
    if y.is_macro(name) {
        return said(format!("A #define is called {name}"));
    }
    if !probe() {
        return said(format!("{name} cannot be a name"));
    }
    Ok(())
}

// ---- working out a layout

/// A piece while it is being changed.
#[derive(Clone)]
struct Slot {
    piece: Piece,
    /// Its statement and which name in that.
    from: Option<(usize, usize)>,
    /// How many of the original ones came before it, where it was, and the hole in front of it then.
    was: Option<(usize, u32, u32)>,
    /// What is to stand in front of the name and behind it, if not what is there.
    said: Option<(String, String)>,
    /// Its name follows the offset.
    auto: bool,
    /// Made by this change, so that it may be joined with what is next to it.
    fresh: bool,
    align: u32,
    inner: Vec<Slot>,
    union: bool,
    far: Option<Rc<Far<Slot>>>,
}

impl Slot {
    fn end(&self) -> u32 {
        self.piece.offset + self.piece.size
    }
    fn loose(&self) -> bool {
        matches!(self.piece.what, What::Unknown | What::Gap)
    }
    fn fixed(&self) -> bool {
        matches!(self.piece.what, What::Base | What::Table)
    }
    /// An array of any length, as at the end of a structure.
    fn open(&self) -> bool {
        self.piece.size == 0 && !self.loose() && !self.fixed()
    }
    fn covers(&self, r: &Range<u32>) -> bool {
        self.piece.offset < r.end && self.end() > r.start
    }
    /// For a sentence.
    fn called(&self) -> String {
        match self.inner.iter().find(|s| !s.piece.name.is_empty()) {
            Some(s) if self.piece.name.is_empty() => s.piece.name.clone(),
            _ if self.piece.name.is_empty() => "a structure".into(),
            _ => self.piece.name.clone(),
        }
    }
    /// Unknown bytes that nothing in the text stands for yet.
    fn unknown(offset: u32, size: u32) -> Self {
        let mut piece = gap(offset, size).piece;
        piece.what = What::Unknown;
        Self { piece, from: None, was: None, said: Some(bytes("BYTE", size)), auto: true, fresh: true, align: 1, inner: vec![], union: false, far: None }
    }
    /// Unknown bytes that are fewer or more now.
    fn resize(&mut self, size: u32) {
        if size == self.piece.size && self.said.is_none() {
            return;
        }
        let char = matches!(&self.piece.ty, Type::Array(t, _) if **t == Type::Prim(Prim::Char(1)));
        self.piece.size = size;
        self.piece.ty = Type::Array(Box::new(Type::Prim(if char { Prim::Char(1) } else { Prim::Int(1, false) })), size);
        self.align = 1;
        if self.piece.what == What::Unknown {
            self.said = Some(bytes(if char { "char" } else { "BYTE" }, size));
        }
    }
    fn shift(&mut self, by: i64) {
        self.piece.offset = (self.piece.offset as i64 + by) as u32;
        self.inner.iter_mut().for_each(|s| s.shift(by));
    }
}

fn number(n: u32) -> String {
    if n < 10 { n.to_string() } else { format!("0x{n:X}") }
}

fn bytes(ty: &str, n: u32) -> (String, String) {
    (format!("{ty} "), format!("[{}]", number(n)))
}

/// Split what is unknown so that `r` stands alone, and say where. The first part keeps what was said.
fn carve(slots: &mut Vec<Slot>, i: usize, r: Range<u32>) -> usize {
    let old = slots[i].clone();
    let (start, end) = (old.piece.offset, old.end());
    let mut out = vec![];
    for p in [start..r.start.max(start), r.start.max(start)..r.end.min(end), r.end.min(end)..end] {
        if p.is_empty() {
            continue;
        }
        let mut s = Slot::unknown(p.start, p.len() as u32);
        if out.is_empty() {
            s = old.clone();
            s.resize(p.len() as u32);
        } else {
            s.piece.what = old.piece.what;
        }
        s.fresh = true;
        out.push(s);
    }
    let at = i + (r.start > start) as usize;
    slots.splice(i..=i, out);
    at
}

/// Join unknown bytes from `r.start` to `r.end` with each other and with those next to them, as far as
/// this change made one of both, or `all` that meet there. None that has a comment goes into another.
fn knit(slots: &mut Vec<Slot>, r: Range<u32>, all: bool) {
    let mut i = slots.partition_point(|s| s.piece.offset < r.start).saturating_sub(1);
    while i + 1 < slots.len() && slots[if all { i + 1 } else { i }].piece.offset <= r.end {
        let (a, b) = (&slots[i], &slots[i + 1]);
        let gap = |s: &Slot| s.piece.what == What::Gap;
        let joins = a.loose() && b.loose() && (a.fresh || b.fresh || all) && (a.auto || gap(a)) && (b.auto || gap(b)) && (b.piece.comment.is_empty() || gap(a));
        if !joins || a.end() < r.start {
            i += 1;
            continue;
        }
        let b = slots.remove(i + 1);
        let a = &mut slots[i];
        let (offset, size) = (a.piece.offset, a.piece.size + b.piece.size);
        if a.piece.what == What::Gap {
            let from = a.from;
            *a = b;
            a.from = a.from.or(from);
            a.piece.offset = offset;
        } else {
            a.from = a.from.or(b.from);
        }
        a.fresh = true;
        a.resize(size);
        // Even if there are as many as before, they start elsewhere.
        a.was = None;
    }
}

/// Make the named fields that lie in `r` unknown.
fn forget(slots: &mut Vec<Slot>, r: Range<u32>) {
    let mut i = 0;
    while i < slots.len() {
        if slots[i].loose() || !slots[i].covers(&r) {
            i += 1;
            continue;
        }
        let old = &slots[i];
        // Bitfields share their bytes.
        if i > 0 && slots[i - 1].fresh && slots[i - 1].loose() && slots[i - 1].end() >= old.end() {
            slots.remove(i);
            continue;
        }
        let from = old.from;
        slots[i] = Slot { from, ..Slot::unknown(old.piece.offset, old.piece.size) };
        i += 1;
    }
}

/// A type as the user said it, ready to be written.
#[derive(Clone)]
struct Typed {
    ty: Type,
    size: u32,
    align: u32,
    said: (String, String),
}

struct Work<'a> {
    y: &'a Yours,
    read: &'a Read,
    slots: Vec<Slot>,
    size: u32,
    typed: HashMap<String, Typed>,
    /// Fields that lengths of arrays are called after.
    renamed: Vec<(String, String)>,
    /// `slots` are only those around one place, see `each`.
    part: bool,
    go_on: &'a dyn Fn() -> bool,
}

fn alignment(types: &Types, ty: &Type) -> u32 {
    match ty {
        Type::Prim(Prim::Guid) => 4,
        Type::Prim(p) => p.size().max(1) as u32,
        Type::Pointer(_) | Type::List(..) => types.ptr() as u32,
        Type::Array(t, _) | Type::Counted(t, _) => alignment(types, t),
        Type::Offset(_, size, _) => *size as u32,
        Type::Named(n) => types.get(n).map_or(1, |d| d.align.max(1)),
        Type::Function => 1,
    }
}

/// What packing leaves of an alignment. That of `__declspec(align)` stays.
fn lowered(align: u32, pack: u32) -> u32 {
    if align > 8 { align } else { align.min(pack) }
}

/// Whether the text of a type is only names and spaces, so that it can stand in a declaration as it is.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.replace("::", "").bytes().all(|b| is_word(b) || b == b' ')
}

/// Whether two types are the same, whatever they are called.
fn alike(a: (&Types, &Type), b: (&Types, &Type)) -> bool {
    match (a.0.strip(a.1), b.0.strip(b.1)) {
        (Type::Pointer(x), Type::Pointer(y)) => alike((a.0, x), (b.0, y)),
        (Type::Array(x, n), Type::Array(y, m)) => n == m && alike((a.0, x), (b.0, y)),
        (Type::Counted(x, n), Type::Counted(y, m)) => n == m && alike((a.0, x), (b.0, y)),
        (Type::Offset(k, n, x), Type::Offset(l, m, y)) => (k, n) == (l, m) && alike((a.0, x), (b.0, y)),
        (Type::Named(x), Type::Named(y)) => numberless(x) == numberless(y),
        (x, y) => x == y,
    }
}

/// How C writes a type around a name: `void (*`, `[4])()`.
fn around(types: &Types, ty: &Type, before: String, after: String) -> (String, String) {
    match ty {
        Type::Array(t, n) => around(types, t, before, after + &if *n == 0 { "[]".into() } else { format!("[{}]", number(*n)) }),
        Type::Counted(t, rule) => around(types, t, before, format!("{after}[{rule}]")),
        Type::Pointer(t) if matches!(**t, Type::Array(..) | Type::Counted(..) | Type::Function) => around(types, t, format!("(*{before}"), after + ")"),
        Type::Pointer(t) => around(types, t, format!("*{before}"), after),
        Type::Function => (format!("void {before}"), after + "()"),
        Type::Prim(Prim::Void) => (format!("void {before}"), after),
        t => (format!("{} {before}", read::name(t)), after),
    }
}

impl<'a> Work<'a> {
    fn new(y: &'a Yours, read: &'a Read, go_on: &'a dyn Fn() -> bool) -> Self {
        fn slots(types: &Types, nodes: &[Node], top: bool) -> Vec<Slot> {
            let (mut n, mut end) = (0, nodes.first().map_or(0, |n| n.piece.offset));
            let mut out = vec![];
            for node in nodes {
                let p = &node.piece;
                let gap = p.what == What::Gap;
                let was = (!gap).then_some((n, p.offset, p.offset.saturating_sub(end)));
                if !gap {
                    n += 1;
                    end = end.max(p.offset + p.size);
                }
                let far = node.far.as_ref().map(|f| Rc::new(Far { parts: slots(types, &f.parts, false), union: f.union, size: f.size, align: f.align, fine: f.fine }));
                out.push(Slot { piece: p.clone(), from: node.from, was, said: None, auto: gap || top && node.from.is_some() && automatic(&p.name, p.offset), fresh: false, align: alignment(types, &p.ty), inner: slots(types, &node.inner, false), union: node.union, far });
            }
            out
        }
        Self { y, read, slots: slots(&y.types, &read.nodes, true), size: read.class.size, typed: HashMap::new(), renamed: vec![], part: false, go_on }
    }

    /// One after the other, with only the slots around each of them at hand. Thousands of rows may be changed
    /// at once, and going through all slots for each would take minutes. `place` says which bytes one of them is
    /// about, or nothing if it may be about more than those and what is next to them.
    fn each<'t, T>(&mut self, all: &'t [T], place: impl Fn(&mut Self, &T) -> Option<Range<u32>>, mut one: impl FnMut(&mut Self, &'t T) -> Result<(), Refusal>) -> Result<(), Refusal> {
        const FEW: usize = 32;
        let apart = all.len() > 1 && !self.read.class.union && self.slots.is_sorted_by_key(|s| s.piece.offset) && self.slots.is_sorted_by_key(Slot::end);
        let (mut before, mut behind) = (vec![], VecDeque::new());
        let mut n = 0;
        while n < all.len() {
            let mut few: Option<Range<u32>> = None;
            let from = n;
            while apart && n < all.len() && n - from < FEW && let Some(r) = place(self, &all[n]).filter(|r| r.end <= self.size) {
                few = Some(few.map_or(r.clone(), |f| f.start.min(r.start)..f.end.max(r.end)));
                n += 1;
            }
            if let Some(r) = &few {
                behind.extend(std::mem::take(&mut self.slots));
                while behind.front().is_some_and(|s: &Slot| s.end() < r.start) {
                    before.extend(behind.pop_front());
                }
                while let Some(s) = before.pop_if(|s: &mut Slot| s.end() >= r.start) {
                    behind.push_front(s);
                }
                // Unknown bytes that are left join those behind them, see `knit`.
                while behind.front().is_some_and(|s| s.piece.offset <= r.end || s.loose() && s.piece.comment.is_empty()) {
                    self.slots.extend(behind.pop_front());
                }
                self.part = true;
            } else if self.part {
                self.together(&mut before, &mut behind);
            }
            n = n.max(from + 1);
            for x in &all[from..n] {
                if !(self.go_on)() {
                    return Err(Refusal::Stale);
                }
                match one(self, x) {
                    // It may be about one that is not at hand, or has got its name just now.
                    Err(Refusal::Stale) if self.part => {
                        self.together(&mut before, &mut behind);
                        one(self, x)?;
                    }
                    done => done?,
                }
            }
            if self.part {
                before.append(&mut self.slots);
            }
        }
        if self.part {
            self.together(&mut before, &mut behind);
        }
        Ok(())
    }

    fn together(&mut self, before: &mut Vec<Slot>, behind: &mut VecDeque<Slot>) {
        before.append(&mut self.slots);
        before.extend(behind.drain(..));
        self.slots = std::mem::take(before);
        self.part = false;
    }

    /// The bytes that an operation is about, if it is only about those.
    fn place(&mut self, op: &Op) -> Option<Range<u32>> {
        let (from, len) = match op {
            Op::Type { at, ty, over: Over::Refuse | Over::Cover } => (at.offset, at.len.max(self.typed(ty).ok()?.size)),
            Op::Comment { at, .. } => (at.offset, at.len),
            Op::Unknown { from, len } => (*from, *len),
            _ => return None,
        };
        Some(from..from.checked_add(len)?)
    }

    fn apply(&mut self, op: &Op) -> Result<(), Refusal> {
        let whole = matches!(op, Op::Fields(_) | Op::Unknown { .. } | Op::Insert { .. } | Op::Remove { .. } | Op::Resize(_));
        if whole && self.read.class.union {
            return Err(Refusal::Locked(TEXT));
        }
        match op {
            Op::Type { at, ty, over } => self.set_type(at, ty, *over),
            Op::Rename { at, name } => self.rename(at, name),
            Op::Comment { at, text } => self.comment(at, text),
            Op::Fields(all) => self.add(all),
            Op::Unknown { from, len } => self.unknown(*from, *len),
            Op::Insert { at, len } => self.insert(*at, *len),
            Op::Remove { from, len } => self.remove(*from, *len),
            Op::Resize(n) => self.resize(*n),
        }
    }

    // Finding.

    /// Which slot of which slot. Names are looked for among those without a name as well.
    fn find(&mut self, at: &At) -> Result<Vec<usize>, Refusal> {
        fn named(slots: &[Slot], path: &str) -> Option<Vec<usize>> {
            let (head, rest) = path.split_once('.').map_or((path, None), |(h, r)| (h, Some(r)));
            if let Some(i) = slots.iter().position(|s| s.piece.name == head) {
                let Some(rest) = rest else { return Some(vec![i]) };
                return Some(std::iter::once(i).chain(named(&slots[i].inner, rest)?).collect());
            }
            slots.iter().enumerate().filter(|(_, s)| s.piece.name.is_empty()).find_map(|(i, s)| Some(std::iter::once(i).chain(named(&s.inner, path)?).collect()))
        }
        fn loose(slots: &[Slot], r: &Range<u32>) -> Option<Vec<usize>> {
            slots.iter().enumerate().find_map(|(i, s)| {
                if s.piece.offset > r.start || s.end() < r.end || s.end() <= r.start {
                    return None;
                }
                if s.loose() { Some(vec![i]) } else { Some(std::iter::once(i).chain(loose(&s.inner, r)?).collect()) }
            })
        }
        let end = at.offset.checked_add(at.len).ok_or(Refusal::Stale)?;
        if at.name.is_empty() {
            return loose(&self.slots, &(at.offset..end)).ok_or_else(|| match self.slots.iter().find(|s| s.covers(&(at.offset..end.max(at.offset.saturating_add(1))))) {
                Some(s) if s.fixed() || s.piece.name.is_empty() && !s.loose() => Refusal::Locked(TEXT),
                _ => Refusal::Stale,
            });
        }
        let path = match named(&self.slots, &at.name) {
            Some(p) => p,
            // It may have got its name from an operation before this one.
            None if self.part => return Err(Refusal::Stale),
            None => {
                self.settle_names();
                named(&self.slots, &at.name).ok_or(Refusal::Stale)?
            }
        };
        // Only the elements of an array have their members elsewhere than the text says.
        let mut slots = &self.slots;
        let mut array = false;
        for (n, &i) in path.iter().enumerate() {
            let s = &slots[i];
            if n + 1 == path.len() && s.piece.offset != at.offset && !(array && at.offset > s.piece.offset) {
                return Err(Refusal::Stale);
            }
            array |= matches!(self.y.types.strip(&s.piece.ty), Type::Array(..));
            slots = &s.inner;
        }
        Ok(path)
    }

    /// Where a slot is, whether that is a union, and where that begins.
    fn home(&mut self, path: &[usize]) -> (&mut Vec<Slot>, bool, u32) {
        let (mut slots, mut union, mut base) = (&mut self.slots, self.read.class.union, 0);
        for &i in &path[..path.len() - 1] {
            let s = &mut slots[i];
            (union, base) = (s.union, s.piece.offset);
            slots = &mut s.inner;
        }
        (slots, union, base)
    }

    /// The names that must differ from one beside `path`.
    fn names(&self, path: &[usize]) -> HashSet<String> {
        let mut scope = &self.slots;
        let mut around = &self.slots;
        for &i in &path[..path.len().saturating_sub(1)] {
            around = &around[i].inner;
            if !around.is_empty() && !scope_of(scope, around) {
                scope = around;
            }
        }
        let mut out = HashSet::new();
        spoken(scope, &mut out);
        out
    }

    // Types.

    fn typed(&mut self, text: &str) -> Result<Typed, Refusal> {
        let text = text.trim().trim_end_matches(';').trim_end();
        if let Some(t) = self.typed.get(text) {
            return Ok(t.clone());
        }
        let types = &self.y.types;
        let ty = parse::expr(text, types).map_err(Refusal::Said)?;
        let size = types.size_of(&ty);
        if size == 0 {
            return said("It has no size");
        }
        if size > LARGEST {
            return said(HUGE);
        }
        let class: Arc<str> = self.read.class.name.as_str().into();
        if by_value(&ty).is_some_and(|n| n == &class || holders(&self.y.lib, &HashSet::from([class.clone()])).contains(n)) {
            return said(format!("{class} cannot hold itself. A pointer to it can"));
        }
        let t = Typed { size: size as u32, align: alignment(types, &ty), said: self.spelled(text, &ty), ty };
        self.typed.insert(text.into(), t.clone());
        Ok(t)
    }

    /// The type around a name, in the words of the user where C understands them.
    fn spelled(&self, text: &str, ty: &Type) -> (String, String) {
        let types = &self.y.types;
        let fits = |said: &(String, String)| {
            let probe = format!("struct hexed_probe {{ {}hexed_name{}; }};", said.0, said.1);
            parse::c("Probe", &probe, types.ptr(), types).is_ok_and(|lib| {
                let lib = Arc::new(lib);
                let all = Types { libs: std::iter::once(lib.clone()).chain(types.libs.iter().cloned()).collect() };
                lib.get("hexed_probe").and_then(|d| fields(d).first()).is_some_and(|f| &*f.name == "hexed_name" && alike((&all, &f.ty), (types, ty)))
            })
        };
        let harmless = !text.contains(['{', '}', ';', '#', '"', '\'', '\\', '/']) && !text.contains(char::is_control);
        if let Some(at) = text.find("*)").filter(|_| harmless && text.contains('(')) {
            let own = (text[..=at].to_string(), text[at + 1..].to_string());
            if fits(&own) {
                return own;
            }
        }
        let (mut rest, mut inner) = (text, ty);
        let (mut stars, mut dims) = (String::new(), String::new());
        while harmless {
            if let Some(r) = rest.strip_suffix('*') && let Type::Pointer(t) = inner && dims.is_empty() | stars.is_empty() {
                (rest, inner) = (r.trim_end(), t);
                stars.push('*');
            } else if let Some((r, n)) = rest.strip_suffix(']').and_then(|r| r.rsplit_once('[')) && let Type::Array(..) = inner && stars.is_empty() {
                (rest, dims) = (r.trim_end(), format!("[{}]{dims}", n.trim()));
                // All the dimensions together make the arrays around the element.
                if !rest.ends_with(']') {
                    inner = element(inner);
                }
            } else {
                break;
            }
        }
        let own = (format!("{rest} {stars}"), dims);
        if plain(rest) && fits(&own) {
            return own;
        }
        around(types, ty, String::new(), String::new())
    }

    fn field(&self, t: &Typed, offset: u32, from: Option<(usize, usize)>) -> Slot {
        let piece = Piece { what: What::Field, offset, size: t.size, ty: t.ty.clone(), bits: None, name: String::new(), comment: String::new(), decl: 0..0, inner: vec![], locked: None };
        Slot { piece, from, was: None, said: Some(t.said.clone()), auto: true, fresh: true, align: t.align, inner: vec![], union: false, far: None }
    }

    /// Unknown bytes with a name or a comment, as one number where that works.
    fn number(&self, s: &mut Slot, base: u32) {
        let n = s.piece.size;
        s.piece.what = What::Unknown;
        if matches!(n, 1 | 2 | 4 | 8) && ((s.piece.offset - base).is_multiple_of(n) || self.read.pack == 1) {
            s.said = Some((format!("hex{} ", n * 8), String::new()));
            (s.piece.ty, s.align) = (Type::Prim(Prim::Hex(n as u8)), n);
        } else {
            s.said = Some(bytes("BYTE", n));
            (s.piece.ty, s.align) = (gap(0, n).piece.ty, 1);
        }
    }

    fn set_type(&mut self, at: &At, ty: &str, over: Over) -> Result<(), Refusal> {
        let t = self.typed(ty)?;
        // Behind the end there is nothing to find.
        if at.name.is_empty() && at.offset >= self.size && !self.read.class.union {
            return self.put(at.offset, 0, &t, over, None);
        }
        let path = self.find(at)?;
        let (slots, union, _) = self.home(&path);
        let i = path[path.len() - 1];
        let s = &slots[i];
        if s.piece.locked.is_some() || s.piece.bits.is_some() {
            return Err(Refusal::Locked(TEXT));
        }
        let (o, len) = match s.loose() && at.name.is_empty() {
            true => (at.offset, if at.len == 0 { t.size.min(s.end() - at.offset) } else { at.len }),
            false => (s.piece.offset, s.piece.size),
        };
        if path.len() == 1 && !union {
            // An array of any length has no bytes to be found by.
            let old = s.open().then(|| slots.remove(i));
            return self.put(o, len, &t, over, old);
        }
        // In here nothing around it may notice.
        let room = if s.loose() { s.end() - o } else { len };
        if t.size > room || union && (s.piece.what == What::Gap || o != s.piece.offset) {
            return Err(Refusal::Locked(TEXT));
        }
        let old = if s.loose() && !union { carve(slots, i, o..o + t.size) } else { i };
        let (from, was) = (slots[old].from, slots[old].piece.clone());
        let mut new = Slot { piece: Piece { what: What::Field, offset: was.offset, size: t.size, ty: t.ty, bits: None, name: was.name.clone(), comment: was.comment, decl: 0..0, inner: vec![], locked: None }, from, was: None, said: Some(t.said), auto: false, fresh: true, align: t.align, inner: vec![], union: false, far: None };
        if was.what != What::Field && !union {
            (new.piece.name, new.auto) = (String::new(), true);
        }
        slots[old] = new;
        if was.size > t.size && !union {
            slots.insert(old + 1, Slot::unknown(o + t.size, was.size - t.size));
        }
        Ok(())
    }

    /// Lay a type over a row of the class itself, or over `old`, which is not among the slots any more.
    fn put(&mut self, o: u32, len: u32, t: &Typed, over: Over, old: Option<Slot>) -> Result<(), Refusal> {
        let end = o as u64 + t.size as u64;
        if end > LARGEST {
            return said(HUGE);
        }
        let (end, row) = (end as u32, o + len);
        let hit = |s: &Slot| !s.loose() && s.piece.offset >= row && s.piece.offset < end;
        if end > row && let Some(s) = self.slots.iter().find(|s| hit(s)) {
            match over {
                Over::Refuse => return Err(Refusal::Covers { name: s.called(), offset: s.piece.offset }),
                Over::Shift => self.insert(row, end - row)?,
                Over::Cover => self.slots.retain(|s| !(s.open() && hit(s))),
            }
        }
        // What the row was called and what was said about it stays.
        let old = old.as_ref().or_else(|| self.slots.iter().find(|s| !s.loose() && s.piece.offset == o && s.piece.size > 0)).map(|s| (s.piece.name.clone(), s.piece.comment.clone(), s.auto, s.from));
        let grown = end > self.size;
        if grown {
            self.grow(end);
        }
        forget(&mut self.slots, o..end);
        let mut i = self.slots.partition_point(|s| s.piece.offset <= o);
        while i > 0 && !(self.slots[i - 1].loose() && self.slots[i - 1].covers(&(o..o + 1))) {
            i -= 1;
        }
        let i = i.checked_sub(1).ok_or(Refusal::Stale)?;
        let i = carve(&mut self.slots, i, o..end);
        let mut new = self.field(t, o, self.slots[i].from);
        new.piece.comment = self.slots[i].piece.comment.clone();
        let first = self.slots[i].end();
        let mut j = i + 1;
        if first < end {
            while j < self.slots.len() && self.slots[j].end() <= end {
                j += 1;
            }
            if j < self.slots.len() && self.slots[j].piece.offset < end {
                let start = self.slots[j].piece.offset;
                carve(&mut self.slots, j, start..end);
                // What is left keeps the statement and the comment.
                let (from, comment) = (self.slots[j].from.take(), std::mem::take(&mut self.slots[j].piece.comment));
                let left = &mut self.slots[j + 1];
                (left.from, left.piece.comment) = (from, comment);
                j += 1;
            }
        }
        for s in &self.slots[i + 1..j] {
            new.from = new.from.or(s.from);
            new.piece.comment = both(&new.piece.comment, &s.piece.comment);
        }
        if let Some((name, comment, auto, from)) = old {
            // The named row itself is unknown by now and has no comment, so these are of what it covers.
            (new.piece.comment, new.from) = (both(&comment, &new.piece.comment), from);
            if !auto {
                (new.piece.name, new.auto) = (name, false);
            }
        }
        let align = new.align;
        self.slots.splice(i..j, [new]);
        knit(&mut self.slots, end..end, false);
        if grown {
            self.round(align);
        }
        Ok(())
    }

    /// Unknown bytes up to a new end.
    fn grow(&mut self, end: u32) {
        self.slots.push(Slot::unknown(self.size, end - self.size));
        let at = self.size;
        self.size = end;
        knit(&mut self.slots, at..at, false);
    }

    /// Where a class ends that grew by itself: where C ends it.
    fn round(&mut self, align: u32) {
        let align = lowered(align, self.read.pack).max(self.read.class.align).max(1);
        let size = self.size.next_multiple_of(align);
        if size > self.size {
            let mut s = Slot::unknown(self.size, size - self.size);
            s.piece.what = What::Gap;
            s.said = None;
            self.slots.push(s);
            self.size = size;
        }
    }

    // The other operations.

    fn add(&mut self, all: &[New]) -> Result<(), Refusal> {
        let mut names = self.names(&[0]);
        let mut fine: HashSet<&str> = HashSet::new();
        self.each(all, |w, new| Some(new.offset..new.offset.checked_add(w.typed(&new.ty).ok()?.size)?), |w, new| {
            let t = w.typed(&new.ty)?;
            let r = new.offset..new.offset.checked_add(t.size).ok_or(Refusal::Said(HUGE.into()))?;
            if let Some(s) = w.slots.iter().find(|s| !s.loose() && s.covers(&r)) {
                return Err(if s.fixed() { Refusal::Locked(TEXT) } else { Refusal::Covers { name: s.called(), offset: s.piece.offset } });
            }
            if !new.name.is_empty() && fine.insert(&new.name) {
                check_name(w.y, &new.name)?;
            }
            let len = r.end.min(w.size).saturating_sub(r.start);
            w.put(r.start, len, &t, Over::Refuse, None)?;
            let Some(s) = w.slots.iter_mut().find(|s| !s.loose() && s.piece.offset == r.start && s.piece.size > 0) else { return Err(Refusal::Stale) };
            if !new.name.is_empty() {
                s.piece.name = unused(&new.name, &names);
                s.auto = automatic(&s.piece.name, r.start);
                names.insert(s.piece.name.clone());
            }
            let comment = clean(&new.comment);
            s.piece.comment = both(&s.piece.comment, &comment);
            Ok(())
        })
    }

    fn rename(&mut self, at: &At, name: &str) -> Result<(), Refusal> {
        let name = name.trim();
        let path = self.find(at)?;
        let i = path[path.len() - 1];
        if !name.is_empty() {
            check_name(self.y, name)?;
            let mut names = self.names(&path);
            names.remove(&self.home(&path).0[i].piece.name);
            if names.contains(name) {
                return said(format!("There is a {name} already"));
            }
        }
        let (class, y) = (self.read.class.name.clone(), self.y);
        let top = path.len() == 1;
        let (slots, union, base) = self.home(&path);
        let s = &slots[i];
        if s.piece.locked.is_some() || union && s.piece.what == What::Gap {
            return Err(Refusal::Locked(TEXT));
        }
        if !s.loose() || !at.name.is_empty() {
            let old = s.piece.name.clone();
            if y.lib.defs.iter().flat_map(fields).any(|f| listed(&f.ty, &class, &old)) {
                return said(format!("LIST_ENTRY({class}, {old}) uses it. Change it in the text"));
            }
            let s = &mut slots[i];
            s.piece.name = name.into();
            s.auto = name.is_empty() || top && automatic(name, s.piece.offset);
            // Unknown bytes with a name of their own are a field.
            if s.piece.what == What::Unknown && !unspoken(&y.types, &s.piece.ty, name) && !name.is_empty() {
                s.piece.what = What::Field;
            }
            if top && !name.is_empty() {
                self.renamed.push((old, name.into()));
            }
            return Ok(());
        }
        if name.is_empty() {
            return Ok(());
        }
        let len = if at.len == 0 { s.end() - at.offset } else { at.len };
        let i = carve(slots, i, at.offset..at.offset + len);
        let mut s = slots[i].clone();
        self.number(&mut s, base);
        s.piece.name = name.into();
        s.auto = top && automatic(name, s.piece.offset);
        if !unspoken(&self.y.types, &s.piece.ty, name) {
            s.piece.what = What::Field;
        }
        self.home(&path).0[i] = s;
        Ok(())
    }

    fn comment(&mut self, at: &At, text: &str) -> Result<(), Refusal> {
        let text = clean(text);
        let path = self.find(at)?;
        let mut i = path[path.len() - 1];
        let (slots, union, base) = self.home(&path);
        let s = &slots[i];
        if s.piece.locked.is_some() || union && s.piece.what == What::Gap {
            return Err(Refusal::Locked(TEXT));
        }
        let len = if at.len == 0 || !at.name.is_empty() { s.end().saturating_sub(at.offset) } else { at.len };
        let part = at.name.is_empty() && (s.piece.what == What::Gap || at.offset != s.piece.offset || len != s.piece.size);
        if !part {
            slots[i].piece.comment = text;
            return Ok(());
        }
        if text.is_empty() {
            return Ok(());
        }
        i = carve(slots, i, at.offset..at.offset + len);
        let mut s = slots[i].clone();
        self.number(&mut s, base);
        s.piece.comment = text;
        self.home(&path).0[i] = s;
        Ok(())
    }

    /// No end of `r` may lie in a field, and nothing in it may be fixed.
    fn whole(&self, r: &Range<u32>) -> Result<(), Refusal> {
        match self.slots.iter().filter(|s| !s.loose() && s.covers(r)).find(|s| s.fixed() || s.piece.offset < r.start || s.end() > r.end) {
            Some(s) if s.fixed() => Err(Refusal::Locked(TEXT)),
            Some(s) => Err(Refusal::Inside(s.called())),
            None => Ok(()),
        }
    }

    fn unknown(&mut self, from: u32, len: u32) -> Result<(), Refusal> {
        if len > 0 && from >= self.size {
            return Err(Refusal::Stale);
        }
        let r = from..from.saturating_add(len).min(self.size);
        self.whole(&r)?;
        if self.slots.iter().any(|s| !s.loose() && s.covers(&r)) {
            forget(&mut self.slots, r.clone());
            knit(&mut self.slots, r, false);
        }
        Ok(())
    }

    fn insert(&mut self, at: u32, len: u32) -> Result<(), Refusal> {
        if at > self.size {
            return Err(Refusal::Stale);
        }
        if self.size as u64 + len as u64 > LARGEST {
            return said(HUGE);
        }
        if len == 0 {
            return Ok(());
        }
        if self.slots.iter().any(|s| s.fixed() && (s.end() > at || s.piece.offset >= at)) {
            return Err(Refusal::Locked(TEXT));
        }
        let inside = self.slots.iter().position(|s| s.piece.offset < at && s.end() > at);
        for s in self.slots.iter_mut().filter(|s| s.piece.offset >= at) {
            s.shift(len as i64);
        }
        self.size += len;
        match inside {
            Some(i) if self.slots[i].loose() => {
                let s = &mut self.slots[i];
                s.fresh = true;
                s.resize(s.piece.size + len);
            }
            Some(i) => {
                let name = self.slots[i].called();
                return Err(Refusal::Inside(name));
            }
            None => {
                let i = self.slots.partition_point(|s| s.piece.offset < at);
                self.slots.insert(i, Slot::unknown(at, len));
                knit(&mut self.slots, at..at + len, false);
            }
        }
        Ok(())
    }

    fn remove(&mut self, from: u32, len: u32) -> Result<(), Refusal> {
        if len == 0 {
            return Ok(());
        }
        if from >= self.size {
            return Err(Refusal::Stale);
        }
        let r = from..from.saturating_add(len).min(self.size);
        let len = r.len() as u32;
        self.whole(&r)?;
        if len == self.size {
            return said("Nothing would be left of it");
        }
        if let Some(i) = self.slots.iter().position(|s| s.loose() && s.piece.offset <= r.start && s.end() >= r.end && s.piece.size > len).filter(|_| !self.slots.iter().any(|s| s.open() && s.piece.offset > r.start && s.piece.offset < r.end)) {
            let s = &mut self.slots[i];
            s.fresh = true;
            s.resize(s.piece.size - len);
        } else {
            for at in [r.start, r.end] {
                if let Some(i) = self.slots.iter().position(|s| s.loose() && s.piece.offset < at && s.end() > at) {
                    let end = self.slots[i].end();
                    carve(&mut self.slots, i, at..end);
                }
            }
            // One of any length that only begins here is not in it.
            self.slots.retain(|s| !(r.contains(&s.piece.offset) && s.end() <= r.end) || s.open() && s.piece.offset == r.start);
        }
        for s in self.slots.iter_mut().filter(|s| s.piece.offset >= r.end) {
            s.shift(-(len as i64));
        }
        self.size -= len;
        knit(&mut self.slots, r.start..r.start, true);
        Ok(())
    }

    fn resize(&mut self, n: u32) -> Result<(), Refusal> {
        if n == 0 {
            return said("Nothing would be left of it");
        }
        if n >= self.size {
            return self.insert(self.size, n - self.size);
        }
        // An array of any length at the very end moves with it, as it does when the class grows.
        let lost = self.slots.iter().find(|s| !s.loose() && s.end() > n && !(s.open() && s.piece.offset == self.size));
        if let Some(s) = lost {
            return said(format!("{} at +{:X} would be lost. Remove it first", s.called(), s.piece.offset));
        }
        self.remove(n, self.size - n)
    }

    /// Nothing can come behind an array of any length, unless that was so before.
    fn ends_well(&self) -> Result<(), Refusal> {
        let last = self.read.nodes.iter().filter(|n| n.piece.what != What::Gap).count().checked_sub(1);
        let Some(i) = self.slots.iter().position(|s| s.open() && s.was.is_some_and(|w| Some(w.0) == last)) else { return Ok(()) };
        match self.slots[i + 1..].iter().any(|s| s.piece.what != What::Gap) && !self.read.class.union {
            true => Err(Refusal::Covers { name: self.slots[i].called(), offset: self.slots[i].piece.offset }),
            false => Ok(()),
        }
    }

    /// Give names to those that have none, and new ones to those whose name says another offset.
    fn settle_names(&mut self) {
        fn go(types: &Types, slots: &mut [Slot], base: u32, used: &mut HashSet<String>) {
            for s in slots {
                if s.piece.name.is_empty() && !s.inner.is_empty() {
                    let base = s.piece.offset;
                    go(types, &mut s.inner, base, used);
                    continue;
                }
                if !s.inner.is_empty() {
                    let mut used = HashSet::new();
                    spoken(&s.inner, &mut used);
                    let base = s.piece.offset;
                    go(types, &mut s.inner, base, &mut used);
                }
                let at = s.piece.offset - base;
                if !s.auto || s.fixed() || s.piece.what == What::Gap || automatic(&s.piece.name, at) {
                    continue;
                }
                let name = match by_offset(&s.piece.name) {
                    // A leading zero only where there was one.
                    Some((front, hex)) => format!("{front}{at:0w$X}", w = if hex.starts_with('0') { hex.len() } else { 0 }),
                    None if s.piece.what == What::Unknown => format!("unknown_{at:X}"),
                    None => format!("{}_{at:X}", word_for(types, &s.piece.ty, at)),
                };
                s.piece.name = unused(&name, used);
                used.insert(s.piece.name.clone());
            }
        }
        let mut used = HashSet::new();
        spoken(&self.slots, &mut used);
        // Those that are about to get another one do not count.
        for s in &self.slots {
            if s.auto && !automatic(&s.piece.name, s.piece.offset) {
                used.remove(&s.piece.name);
            }
        }
        go(&self.y.types, &mut self.slots, 0, &mut used);
    }
}

/// Whether `inner` belongs to a slot without a name in `slots`, so that both have their names in common.
fn scope_of(slots: &[Slot], inner: &[Slot]) -> bool {
    slots.iter().filter(|s| s.piece.name.is_empty()).any(|s| std::ptr::eq(s.inner.as_ptr(), inner.as_ptr()) || scope_of(&s.inner, inner))
}

/// The names among `slots`, with those of structures without one.
fn spoken(slots: &[Slot], out: &mut HashSet<String>) {
    for s in slots {
        if s.piece.name.is_empty() {
            spoken(&s.inner, out);
        } else {
            out.insert(s.piece.name.clone());
        }
    }
}

fn unused(name: &str, used: &HashSet<String>) -> String {
    if !used.contains(name) {
        return name.into();
    }
    (2..).map(|n| format!("{name}_{n}")).find(|n| !used.contains(n)).unwrap_or_default()
}

/// Whether a type is a list through this field of this class.
fn listed(ty: &Type, class: &str, field: &str) -> bool {
    match ty {
        Type::List(c, f) => **c == *class && **f == *field,
        Type::Pointer(t) | Type::Array(t, _) | Type::Counted(t, _) | Type::Offset(_, _, t) => listed(t, class, field),
        _ => false,
    }
}

/// The type whose bytes these are.
fn by_value(ty: &Type) -> Option<&Arc<str>> {
    match ty {
        Type::Named(n) => Some(n),
        Type::Array(t, _) | Type::Counted(t, _) => by_value(t),
        _ => None,
    }
}

/// Every type that has one of `of` in its bytes.
fn holders(lib: &TypeLib, of: &HashSet<Arc<str>>) -> HashSet<Arc<str>> {
    let mut out: HashSet<Arc<str>> = HashSet::new();
    loop {
        let before = out.len();
        for d in lib.defs.iter().filter(|d| !out.contains(&d.name) && !of.contains(&d.name)).collect::<Vec<_>>() {
            let holds = |t: &Type| by_value(t).is_some_and(|n| of.contains(n) || out.contains(n));
            let yes = match &d.kind {
                Kind::Alias(t) => holds(t),
                _ => fields(d).iter().any(|f| holds(&f.ty)),
            };
            if yes {
                out.insert(d.name.clone());
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

// ---- writing

/// It cannot be written this way: only without alignment, or not at all.
enum Stuck {
    Loosen,
    Never,
}

/// Collects splices of the text.
struct Pen<'a> {
    text: &'a str,
    renamed: &'a [(String, String)],
    pack: u32,
    /// Without alignment, every byte written out.
    tight: bool,
    out: Vec<(Range<usize>, String)>,
}

/// What a level of braces is.
struct Around<'a> {
    stmts: &'a [Stmt],
    /// Behind the opening brace.
    front: usize,
    room: String,
    union: bool,
    base: u32,
    size: u32,
    /// The size before the change.
    was: u32,
    align: u32,
    /// Its alignment is written down, so that packing does not lower it.
    firm: bool,
}

/// How the line is ended that `at` is on.
fn ending(text: &str, at: usize) -> &'static str {
    let to = |n: usize| if text[..n].ends_with('\r') { "\r\n" } else { "\n" };
    text[at..].find('\n').map(|n| to(at + n)).or_else(|| text[..at].rfind('\n').map(to)).unwrap_or("\n")
}

/// The space in front of `at`, if nothing else is there on its line.
fn indent(text: &str, at: usize) -> Option<&str> {
    let before = text[..at].trim_end_matches(|c: char| c != '\n' && c.is_whitespace());
    (before.is_empty() || before.ends_with('\n')).then(|| &text[before.len()..at])
}

/// The space that the line of `at` begins with.
fn margin(text: &str, at: usize) -> &str {
    let line = &text[text[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    &line[..line.len() - line.trim_start().len()]
}

impl Pen<'_> {
    /// The lines to be, with unknown bytes wherever alignment alone would not leave a hole.
    fn lines(&self, a: &Around, slots: &[Slot]) -> Result<Vec<Slot>, Stuck> {
        let mut out: Vec<Slot> = vec![];
        // Made once, since there can be a hole at every line.
        let mut used: Option<HashSet<String>> = None;
        let mut filler = |r: Range<u32>| {
            let used = used.get_or_insert_with(|| {
                let mut all = HashSet::new();
                spoken(slots, &mut all);
                all
            });
            let mut s = Slot::unknown(r.start, r.len() as u32);
            s.piece.name = unused(&format!("unknown_{:X}", r.start - a.base), used);
            used.insert(s.piece.name.clone());
            s
        };
        if a.union {
            out.extend(slots.iter().filter(|s| s.piece.what != What::Gap).cloned());
            if self.tight && let Some(g) = slots.iter().find(|s| s.piece.what == What::Gap) {
                out.push(filler(a.base..g.end()));
            }
            return Ok(out);
        }
        let (mut at, mut align) = (a.base, a.align);
        let mut before: Option<&Slot> = None;
        for s in slots.iter().filter(|s| s.piece.what != What::Gap) {
            let own = if s.fixed() { s.align } else { lowered(s.align, if self.tight { 1 } else { self.pack }) }.max(1);
            align = align.max(own);
            let offset = s.piece.offset;
            // Nothing between the two has changed, so it still works, whatever makes it work.
            let kept = s.said.is_none() && !self.tight && s.was.is_some_and(|(n, was, hole)| {
                let next = before.map_or(n == 0, |b| b.said.is_none() && b.was.is_some_and(|w| w.0 + 1 == n));
                next && offset.checked_sub(at) == Some(hole) && offset.abs_diff(was).is_multiple_of(own.max(16))
            });
            let shares = s.piece.bits.is_some() && offset < at;
            if !kept && !shares {
                let hole = offset.checked_sub(at).ok_or(Stuck::Loosen)?;
                let natural = (at - a.base).next_multiple_of(own) + a.base;
                // The parser packs neither bases nor the table, compilers do.
                if s.fixed() && self.packs() && (hole > 0 || !a.firm) {
                    return Err(Stuck::Loosen);
                }
                if hole > 0 && (self.tight || natural != offset) {
                    out.push(filler(at..offset));
                }
                if !(offset - a.base).is_multiple_of(own) && !self.tight {
                    return Err(Stuck::Loosen);
                }
            }
            at = at.max(s.end());
            out.push(s.clone());
            before = Some(s);
        }
        let end = a.base + a.size;
        // The dummy byte of a class without fields.
        if at == a.base && out.is_empty() && (a.size, a.was) == (1, 1) && !slots.iter().any(|s| s.fresh) {
            return Ok(out);
        }
        let natural = (at - a.base).next_multiple_of(align) + a.base;
        let untouched = !self.tight && a.size == a.was && slots.iter().all(|s| s.said.is_none() && !s.fresh && s.was.is_none_or(|w| w.1 == s.piece.offset));
        if at < end && !untouched && (self.tight || natural != end) {
            // Behind an array of any length nothing can stand, so there the alignment has to make the end.
            match out.last().is_some_and(Slot::open) {
                true if a.firm && natural == end => {}
                true => return Err(Stuck::Loosen),
                false => out.push(filler(at..end)),
            }
        }
        if !untouched && !self.tight && !a.size.is_multiple_of(align) {
            return Err(Stuck::Loosen);
        }
        Ok(out)
    }

    /// Whether this puts packing where there was other.
    fn packs(&self) -> bool {
        self.tight && self.pack != 1
    }

    fn level(&mut self, a: &Around, nodes: Option<&[Node]>, slots: &[Slot]) -> Result<(), Stuck> {
        let lines = self.lines(a, slots)?;
        let mut groups: Vec<(Option<usize>, Vec<&Slot>)> = vec![(None, vec![])];
        for l in &lines {
            let from = l.from.map(|f| f.0);
            match groups.last_mut() {
                Some(g) if l.fixed() || from.is_none() || g.0 == from => g.1.push(l),
                _ => groups.push((from, vec![l])),
            }
        }
        let there: HashSet<usize> = groups.iter().filter_map(|g| g.0).collect();
        let gone: BTreeSet<usize> = nodes.unwrap_or(&[]).iter().filter_map(|n| Some(n.from?.0)).filter(|s| !there.contains(s)).collect();
        for s in gone {
            self.erase(&a.stmts[s]);
        }
        for (stmt, group) in groups {
            let Some(stmt) = stmt.map(|s| &a.stmts[s]) else {
                let new: Vec<&Slot> = group.into_iter().filter(|s| !s.fixed()).collect();
                let n = note(self.text, a.front);
                self.behind(if blank(self.text, n.end) { n.end } else { a.front }, &new, &a.room);
                continue;
            };
            let count = stmt.names.len().max(1);
            let own = |i: usize| group.get(i).is_some_and(|s| s.from.is_some_and(|f| f.1 == i));
            let same = (0..count).all(own) && !group[count..].iter().any(|s| s.from.is_some());
            if same && count == 1 && group[0].said.is_some() {
                self.retype(stmt, group[0]);
                self.behind(stmt.note.end.max(stmt.range.end), &group[1..], &a.room);
            } else if same && group[..count].iter().all(|s| s.said.is_none()) && self.in_place(stmt, &group[..count])? {
                self.behind(stmt.note.end.max(stmt.range.end), &group[count..], &a.room);
            } else {
                self.apart(stmt, &group, &a.room)?;
            }
        }
        Ok(())
    }

    fn line(&self, s: &Slot, block: bool) -> String {
        let (before, after) = s.said.clone().unwrap_or_default();
        format!("{before}{}{after};{}", s.piece.name, if s.piece.comment.is_empty() { String::new() } else { format!(" {}", written(&s.piece.comment, block)) })
    }

    /// New lines behind something.
    fn behind(&mut self, at: usize, new: &[&Slot], room: &str) {
        if new.is_empty() {
            return;
        }
        let end = ending(self.text, at);
        let mut text: String = new.iter().map(|s| format!("{end}{room}{}", self.line(s, false))).collect();
        let mut to = at;
        // Whatever else is on the line goes to one of its own.
        if !blank(self.text, at) {
            let rest = self.text[at..].trim_start_matches([' ', '\t']);
            to = self.text.len() - rest.len();
            text += end;
            text += if rest.starts_with('}') { margin(self.text, at) } else { room };
        }
        self.out.push((at..to, text));
    }

    /// Take a statement away, with its line if that is empty then. Comments on lines of their own stay.
    fn erase(&mut self, stmt: &Stmt) {
        let r = stmt.range.start..stmt.range.end.max(stmt.note.end);
        let mut lines = vec![];
        self.aside(self.own_lines(stmt, stmt.range.clone()), &mut lines);
        if lines.is_empty() {
            self.out.push((alone(self.text, r), String::new()));
        } else {
            self.exchange(r, &lines, margin(self.text, stmt.range.start));
        }
    }

    /// The comments in a part of a statement that have their lines for themselves. Those in the body of
    /// a structure go with that.
    fn own_lines(&self, stmt: &Stmt, r: Range<usize>) -> Vec<Range<usize>> {
        if stmt.body.is_some() { vec![] } else { comments(self.text, r).into_iter().filter(|c| alone_there(self.text, c)).collect() }
    }

    /// Put comments from inside a statement on lines of their own. Gives those that can stand in front of
    /// the next declaration.
    fn aside(&self, all: Vec<Range<usize>>, lines: &mut Vec<String>) -> String {
        let mut front = String::new();
        for c in all {
            let said = &self.text[c.clone()];
            if !alone_there(self.text, &c) && said.starts_with("/*") && !said.contains('\n') {
                front += said;
                front.push(' ');
                continue;
            }
            if !front.is_empty() {
                lines.push(std::mem::take(&mut front).trim_end().into());
            }
            lines.push(said.into());
        }
        front
    }

    /// Lines in place of a statement. A comment at either end must not be taken for that of a neighbour.
    fn exchange(&mut self, r: Range<usize>, lines: &[String], room: &str) {
        let end = ending(self.text, r.end);
        let mut text = lines.join(&format!("{end}{room}"));
        if text.starts_with('/') && indent(self.text, r.start).is_none() {
            text = format!("{end}{room}{text}");
        }
        let only = |l: &String| comments(l, 0..l.len()).first().is_some_and(|c| c.len() == l.len());
        if lines.last().is_some_and(only) && !blank(self.text, r.end) {
            text += &format!("{end}{room}");
        }
        self.out.push((r, text));
    }

    /// Another type for the only name of a statement. Comments inside of it are the user's, so they stay.
    fn retype(&mut self, stmt: &Stmt, s: &Slot) {
        let field = s.piece.what == What::Field && stmt.body.is_none();
        let mut lines = vec![];
        let front = self.aside(if field { comments(self.text, stmt.range.clone()) } else { self.own_lines(stmt, stmt.range.clone()) }, &mut lines);
        let bare = Slot { piece: Piece { comment: String::new(), ..s.piece.clone() }, ..s.clone() };
        lines.push(front + &self.line(&bare, false));
        self.exchange(stmt.range.clone(), &lines, margin(self.text, stmt.range.start));
        self.remark(stmt.range.end, &stmt.note, &s.piece.comment);
    }

    /// Exchange the comment behind a statement.
    fn remark(&mut self, at: usize, note: &Range<usize>, new: &str) {
        let raw = &self.text[note.clone()];
        if remark(raw) == new {
            return;
        }
        if new.is_empty() {
            self.out.push((at..note.end, String::new()));
        } else {
            let block = raw.starts_with("/*") || !blank(self.text, note.end);
            self.out.push((if note.is_empty() { at..at } else { note.clone() }, format!("{}{}", if note.is_empty() { " " } else { "" }, written(new, block))));
        }
    }

    /// Other names, comments and members for a statement that stays. False if it has to be taken apart for that.
    fn in_place(&mut self, stmt: &Stmt, own: &[&Slot]) -> Result<bool, Stuck> {
        let several = if own.len() > 1 { declarators(self.text, stmt) } else { None };
        let notes: Vec<Range<usize>> = match &several {
            Some(d) => d.list.iter().map(|l| l.1.clone()).collect(),
            None => vec![stmt.note.clone(); own.len()],
        };
        let last = own.len() - 1;
        if (0..last).any(|i| remark(&self.text[notes[i].clone()]) != own[i].piece.comment && (several.is_none() || notes[i].is_empty())) {
            return Ok(false);
        }
        for (i, s) in own.iter().enumerate() {
            if let Some(at) = stmt.names.get(i) && self.text[at.clone()] != s.piece.name {
                self.out.push((at.clone(), s.piece.name.clone()));
            }
            self.remark(if i == last { stmt.range.end } else { notes[i].start }, &notes[i], &s.piece.comment);
        }
        if own.iter().any(|s| counted(&s.piece.ty)) && !self.renamed.is_empty() {
            let mut depth = 0;
            let start = stmt.range.start;
            let mut found = vec![];
            declare::words(&self.text[stmt.range.clone()], |w, r| {
                depth += (w == "[") as i32 - (w == "]") as i32;
                if depth > 0 {
                    found.extend(self.renamed.iter().find(|n| n.0 == w).map(|n| (r.start + start..r.end + start, n.1.clone())));
                }
            });
            self.out.extend(found);
        }
        if let (Some(b), Some(s)) = (&stmt.body, own.first()) && !s.inner.is_empty() {
            let around = Around { stmts: &stmt.inner, front: b.start + 1, room: room(self.text, &stmt.inner, stmt.range.start), union: s.union, base: s.piece.offset, size: element_size(s), was: element_size(s), align: s.align.min(self.pack), firm: false };
            self.level(&around, None, &s.inner)?;
        }
        // What a pointer leads to stays as it is, whatever the class around it needs.
        if let (Some(b), Some(far)) = (&stmt.body, own.first().and_then(|s| s.far.clone())) && self.packs() {
            if !far.fine {
                return Err(Stuck::Loosen);
            }
            let around = Around { stmts: &stmt.inner, front: b.start + 1, room: room(self.text, &stmt.inner, stmt.range.start), union: far.union, base: 0, size: far.size, was: far.size, align: far.align, firm: true };
            self.level(&around, None, &far.parts)?;
            self.demand(stmt.range.start..b.start, far.align)?;
        }
        Ok(true)
    }

    /// Give each name of a statement one of its own.
    fn apart(&mut self, stmt: &Stmt, group: &[&Slot], room: &str) -> Result<(), Stuck> {
        let text = self.text;
        let d = declarators(text, stmt).ok_or(Stuck::Never)?;
        let front = format!("{} ", bare(text, d.front.clone()).trim_end());
        if group.iter().any(|s| s.from.is_some() && s.said.is_none()) && front.contains('{') {
            return Err(Stuck::Never);
        }
        let to = stmt.range.end.max(stmt.note.end);
        let mut lines = vec![];
        let mut lead = self.aside(if stmt.body.is_some() { vec![] } else { comments(text, d.front.clone()) }, &mut lines);
        let there: HashSet<usize> = group.iter().filter_map(|s| Some(s.from?.1)).collect();
        let mut gone: BTreeSet<usize> = (0..d.list.len()).filter(|i| !there.contains(i)).collect();
        for (n, s) in group.iter().enumerate() {
            let block = n + 1 == group.len() && !blank(text, to);
            let Some((_, i)) = s.from else {
                lines.push(std::mem::take(&mut lead) + &self.line(s, block));
                continue;
            };
            let later = gone.split_off(&i);
            for j in std::mem::replace(&mut gone, later) {
                self.aside(self.own_lines(stmt, d.list[j].0.clone()), &mut lines);
            }
            let (r, at) = (d.list[i].0.clone(), stmt.names[i].clone());
            let all = if s.piece.what == What::Field { comments(text, r.clone()) } else { self.own_lines(stmt, r.clone()) };
            let stays = s.said.is_none() && all.iter().all(|c| text[c.clone()].starts_with("/*") && !text[c.clone()].contains('\n') && !alone_there(text, c));
            if !stays {
                lead += &self.aside(all, &mut lines);
            }
            let line = match s.said {
                Some(_) => self.line(s, block),
                None => {
                    let said = |r: Range<usize>| if stays { text[r].to_string() } else { bare(text, r) };
                    self.line(&Slot { said: Some((format!("{front}{}", said(r.start..at.start)), said(at.end..r.end).trim_end().to_string())), ..(*s).clone() }, block)
                }
            };
            lines.push(std::mem::take(&mut lead) + &line);
        }
        for j in gone {
            self.aside(self.own_lines(stmt, d.list[j].0.clone()), &mut lines);
        }
        self.exchange(stmt.range.start..to, &lines, room);
        Ok(())
    }

    /// Ask for an alignment that packing does not lower, in front of the name of a structure.
    fn demand(&mut self, head: Range<usize>, align: u32) -> Result<(), Stuck> {
        let (mut after, mut asked) = (None, false);
        let mut before = ["", ""];
        declare::words(&self.text[head.clone()], |w, r| {
            if after.is_none() && declare::KINDS.contains(&w) {
                after = Some(head.start + r.end);
            }
            asked |= matches!(before, ["align" | "alignas", "("]) && w.parse() == Ok(align);
            before = [before[1], w];
        });
        let at = after.ok_or(Stuck::Never)?;
        if align > 1 && !asked {
            self.out.push((at..at, format!(" __declspec(align({align}))")));
        }
        Ok(())
    }
}

fn counted(ty: &Type) -> bool {
    match ty {
        Type::Counted(..) => true,
        Type::Pointer(t) | Type::Array(t, _) | Type::Offset(_, _, t) => counted(t),
        _ => false,
    }
}

/// Of one element, where a structure that is spelled out is an array.
fn element_size(s: &Slot) -> u32 {
    fn count(ty: &Type) -> u32 {
        if let Type::Array(t, n) = ty { count(t).saturating_mul(*n) } else { 1 }
    }
    s.piece.size / count(&s.piece.ty).max(1)
}

/// A comment as it is written.
fn written(text: &str, block: bool) -> String {
    if block { format!("/* {text} */") } else { format!("// {text}") }
}

/// The space in front of the members of a structure.
fn room(text: &str, stmts: &[Stmt], outer: usize) -> String {
    stmts.iter().find_map(|s| indent(text, s.range.start)).map_or_else(|| format!("{}    ", margin(text, outer)), Into::into)
}

/// A range with its whole line, or lines, if nothing else is on them.
fn alone(text: &str, r: Range<usize>) -> Range<usize> {
    if indent(text, r.start).is_some() && blank(text, r.end) {
        let start = text[..r.start].rfind('\n').map_or(0, |n| n + 1);
        return start..text[r.end..].find('\n').map_or(text.len(), |n| r.end + n + 1);
    }
    let rest = &text[r.end..];
    r.start..r.end + rest.len() - rest.trim_start_matches([' ', '\t']).len()
}

/// Put splices into a text.
fn spliced(text: &str, mut edits: Vec<(Range<usize>, String)>) -> Option<String> {
    edits.sort_by_key(|e| (e.0.start, e.0.end));
    let mut out = String::with_capacity(text.len() + 256);
    let mut at = 0;
    for (r, new) in edits {
        out += text.get(at..r.start)?;
        out += &new;
        at = r.end;
    }
    out += &text[at..];
    Some(out)
}

impl Work<'_> {
    fn write(&self, tight: bool, align: Option<u32>) -> Result<String, Stuck> {
        let (text, r) = (&*self.y.source, self.read);
        let range = r.class.range.clone();
        let mut pen = Pen { text, renamed: &self.renamed, pack: r.pack, tight, out: vec![] };
        // Asked for by the class itself, not by what is in it.
        let inner = r.nodes.iter().filter(|n| n.piece.what != What::Gap).map(|n| lowered(alignment(&self.y.types, &n.piece.ty), r.pack)).max().unwrap_or(1);
        let around = Around { stmts: &r.level, front: r.body.start + 1, room: room(text, &r.level, range.start), union: r.class.union, base: 0, size: self.size, was: r.class.size, align: align.unwrap_or(if r.class.align > inner { r.class.align } else { 1 }), firm: align.is_some() };
        pen.level(&around, Some(&r.nodes), &self.slots)?;
        if let Some(n) = align {
            pen.demand(range.start..r.body.start, n)?;
        }
        let mut edits = pen.out;
        let end = ending(text, range.start);
        if tight && r.pack != 1 {
            let push = "#pragma pack(push, 1)";
            match indent(text, range.start) {
                Some(i) => edits.push((range.start - i.len()..range.start - i.len(), format!("{push}{end}"))),
                None => edits.push((range.start..range.start, format!("{end}{push}{end}"))),
            }
            let n = note(text, range.end);
            let at = if blank(text, n.end) { n.end } else { range.end };
            edits.push((at..at, format!("{end}#pragma pack(pop){}", if blank(text, at) { "" } else { end })));
        }
        spliced(text, edits).ok_or(Stuck::Never)
    }
}

// ---- verifying

/// Why a new text is not taken.
enum Bad {
    Layout,
    /// Others moved, because the class may stand at more places than before.
    Sank,
    Others,
    Problem(String),
}

/// `Player::struct12` is numbered by how many types came before it.
fn numberless(name: &str) -> Cow<'_, str> {
    let part = |p: &str| ["struct", "union", "class"].into_iter().find(|k| p.strip_prefix(k).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
    if !name.split("::").any(|p| part(p).is_some()) {
        return name.into();
    }
    name.split("::").map(|p| part(p).map_or(p, |k| k)).collect::<Vec<_>>().join("::").into()
}

/// All types of a library by a name that does not depend on how many others there are.
fn ledger(lib: &TypeLib) -> HashMap<String, &Def> {
    let mut out = HashMap::with_capacity(lib.defs.len());
    let mut met: HashMap<String, usize> = HashMap::new();
    for d in &lib.defs {
        let key = match numberless(&d.name) {
            Cow::Borrowed(n) => n.to_string(),
            Cow::Owned(n) => {
                let i = met.entry(n.clone()).or_default();
                *i += 1;
                format!("{n}#{i}")
            }
        };
        out.insert(key, d);
    }
    out
}

fn same(name: &str) -> String {
    name.into()
}

/// Whether two types say the same once names were exchanged.
fn same_type(a: &Type, b: &Type, to: &dyn Fn(&str) -> String) -> bool {
    match (a, b) {
        (Type::Named(x), Type::Named(y)) => numberless(&to(x)) == numberless(y),
        (Type::Pointer(x), Type::Pointer(y)) => same_type(x, y, to),
        (Type::Array(x, n), Type::Array(y, m)) => n == m && same_type(x, y, to),
        (Type::Counted(x, n), Type::Counted(y, m)) => n == m && same_type(x, y, to),
        (Type::Offset(k, n, x), Type::Offset(l, m, y)) => (k, n) == (l, m) && same_type(x, y, to),
        (Type::List(x, f), Type::List(y, g)) => to(x) == **y && f == g,
        _ => a == b,
    }
}

/// The same for whole types. `place`: also where everything is.
fn same_def(a: &Def, b: &Def, place: bool, to: &dyn Fn(&str) -> String) -> bool {
    let all = match (&a.kind, &b.kind) {
        (Kind::Struct(x), Kind::Struct(y)) | (Kind::Union(x), Kind::Union(y)) => x.len() == y.len() && x.iter().zip(y).all(|(f, g)| f.name == g.name && f.bits == g.bits && (!place || f.offset == g.offset) && same_type(&f.ty, &g.ty, to)),
        (Kind::Alias(x), Kind::Alias(y)) => same_type(x, y, to),
        (x, y) => x == y,
    };
    all && (!place || (a.size, a.align) == (b.size, b.align))
}

fn message(p: &str) -> &str {
    p.strip_prefix("line ").and_then(|r| r.split_once(": ")).filter(|r| r.0.bytes().all(|b| b.is_ascii_digit())).map_or(p, |r| r.1)
}

/// The first problem that was not there before.
fn new_problem<'a>(old: &Yours, new: &'a Yours, to: &dyn Fn(&str) -> String) -> Option<&'a str> {
    let mut had: HashMap<String, usize> = HashMap::new();
    for p in &*old.problems {
        *had.entry(to(message(p))).or_default() += 1;
    }
    new.problems.iter().map(String::as_str).find(|p| match had.get_mut(message(p)) {
        Some(n) if *n > 0 => {
            *n -= 1;
            false
        }
        _ => true,
    })
}

/// Whether the parser made this one up for a name such as `DWORD`.
fn made_up(d: &Def) -> bool {
    matches!(d.kind, Kind::Alias(_)) && builtin(&d.name)
}

/// Whether a type of this name is spoken of.
fn mentions(ty: &Type, name: &dyn Fn(&str) -> bool) -> bool {
    match ty {
        Type::Named(n) | Type::List(n, _) => name(n),
        Type::Pointer(t) | Type::Array(t, _) | Type::Counted(t, _) | Type::Offset(_, _, t) => mentions(t, name),
        _ => false,
    }
}

fn types_in(d: &Def) -> Vec<&Type> {
    if let Kind::Alias(t) = &d.kind { vec![t] } else { fields(d).iter().map(|f| &f.ty).collect() }
}

/// Whether every type but those left out is as it was, once names were exchanged.
fn kept(old: &Yours, new: &Yours, but: &dyn Fn(&str) -> bool, to: &dyn Fn(&str) -> String) -> bool {
    let is = ledger(&new.lib);
    ledger(&old.lib).iter().all(|(key, d)| but(&d.name) || is.get(&to(key)).map_or(made_up(d), |n| same_def(d, n, true, to)))
}

/// Compare everything but the class and what is only in it. Gives the classes that hold it and
/// changed, and whether they did although it could have kept its alignment.
fn untouched(old: &Yours, new: &Yours, class: &Read, now: &Read) -> Result<(Vec<String>, bool), Bad> {
    let (was, is) = (ledger(&old.lib), ledger(&new.lib));
    let mut own = class.own.clone();
    own.insert(class.class.name.as_str().into());
    // One that is spelled out in the class can be held by others too, which the class itself says nothing about.
    let shrank = |n: &&Arc<str>| matches!(numberless(n), Cow::Borrowed(_)) && old.lib.get(n).zip(new.lib.get(n)).is_some_and(|(a, b)| (a.size, a.align) != (b.size, b.align));
    fn held<'a>(types: &'a Types, ty: &'a Type) -> Option<&'a Arc<str>> {
        match types.strip(ty) {
            Type::Named(n) => Some(n),
            Type::Array(t, _) | Type::Counted(t, _) => held(types, t),
            _ => None,
        }
    }
    let shrunk: HashSet<&Arc<str>> = class.own.iter().filter(shrank).collect();
    if !shrunk.is_empty() && old.lib.defs.iter().filter(|d| !own.contains(&d.name)).flat_map(fields).any(|f| held(&old.types, &f.ty).is_some_and(|n| shrunk.contains(n))) {
        return Err(Bad::Others);
    }
    let mut around: Option<HashSet<Arc<str>>> = None;
    let mut also = vec![];
    let mut moved = false;
    let mut keys: HashSet<&str> = HashSet::with_capacity(was.len());
    // In the order of the text, so that `also` has them in it.
    let mut all: Vec<(&String, &&Def)> = was.iter().collect();
    all.sort_by_key(|(_, d)| **d as *const Def as usize);
    for (key, d) in all {
        keys.insert(key);
        if own.contains(&d.name) {
            continue;
        }
        let Some(n) = is.get(key) else {
            if made_up(d) {
                continue;
            }
            return Err(Bad::Others);
        };
        if same_def(d, n, true, &same) {
            continue;
        }
        let around = around.get_or_insert_with(|| holders(&old.lib, &own));
        if !around.contains(&d.name) || !same_def(d, n, false, &same) {
            return Err(Bad::Others);
        }
        // Another name for it is no place where it is.
        if matches!(d.kind, Kind::Alias(_)) {
            continue;
        }
        moved = true;
        if old.index.contains_key(&d.name) {
            also.push(d.name.to_string());
        }
    }
    let mine = |d: &Def| *d.name == *now.class.name || now.own.contains(&d.name);
    if is.iter().any(|(k, d)| !keys.contains(k.as_str()) && !mine(d) && !made_up(d)) {
        return Err(Bad::Others);
    }
    // A type that was only defined in a field that is gone, while somebody still speaks of it.
    let gone: HashSet<&Arc<str>> = class.own.iter().filter(|n| new.lib.get(n).is_none() && !n.contains("::")).collect();
    if !gone.is_empty() && new.lib.defs.iter().flat_map(types_in).any(|t| mentions(t, &|n| gone.iter().any(|g| ***g == *n))) {
        return Err(Bad::Others);
    }
    let sank = moved && now.class.align < class.class.align;
    if moved && now.class.size == class.class.size {
        return Err(if sank { Bad::Sank } else { Bad::Others });
    }
    Ok((also, sank))
}

impl Work<'_> {
    /// Whether the class is now what was worked out.
    fn is_so(&self, new: &Yours, now: &Read) -> bool {
        type Side<'a> = (&'a Types, &'a HashSet<Arc<str>>);
        fn go(want: &[Slot], got: &[Node], old: Side, new: Side, renamed: &[(String, String)]) -> bool {
            let speaks = |p: &Piece| p.what != What::Gap && (p.what != What::Unknown || !p.comment.is_empty() || !p.name.is_empty() && by_offset(&p.name).is_none());
            let want: Vec<&Slot> = want.iter().filter(|s| speaks(&s.piece)).collect();
            let got: Vec<&Node> = got.iter().filter(|n| speaks(&n.piece)).collect();
            want.len() == got.len() && want.iter().zip(got).all(|(w, g)| {
                let (a, b) = (&w.piece, &g.piece);
                let ruled = counted(&a.ty) && !renamed.is_empty();
                // The parser calls a type that is spelled out in here after its field.
                let inside = |ty: &Type, own: &HashSet<Arc<str>>| matches!(leaf(ty), Type::Named(n) if own.contains(n));
                let inside = w.said.is_none() && inside(&a.ty, old.1) && inside(&b.ty, new.1);
                let far = match (&w.far, &g.far) {
                    (Some(x), Some(y)) => (x.size, x.align, x.union, x.fine) == (y.size, y.align, y.union, y.fine) && go(&x.parts, &y.parts, old, new, renamed),
                    (x, y) => x.is_none() && y.is_none(),
                };
                far && (a.what, a.offset, a.size, a.bits) == (b.what, b.offset, b.size, b.bits) && a.name == b.name && a.comment == b.comment && (ruled || inside || alike((old.0, &a.ty), (new.0, &b.ty))) && go(&w.inner, &g.inner, old, new, renamed)
            })
        }
        now.class.locked.is_none() && now.class.size == self.size && now.class.union == self.read.class.union && go(&self.slots, &now.nodes, (&self.y.types, &self.read.own), (&new.types, &now.own), &self.renamed)
    }

    fn verify(&self, new: &Yours) -> Result<(Vec<String>, bool), Bad> {
        if let Some(p) = new_problem(self.y, new, &same) {
            return Err(Bad::Problem(message(p).into()));
        }
        let now = new.taken_apart(&self.read.class.name).map_err(|e| Bad::Problem(e.to_string()))?;
        if !self.is_so(new, &now) {
            return Err(Bad::Layout);
        }
        untouched(self.y, new, self.read, &now)
    }

    /// The change in the first form that gives what was worked out and leaves the rest alone.
    fn finish(self) -> Result<Amended, Refusal> {
        let done = |new: Yours, also| Ok(Amended { new, size: self.size, also });
        for tight in [false, true] {
            // Compilers pack bases and the table as well, so there the alignment has to be asked for. Bytes
            // behind an array of any length are there because of it.
            let firm = tight && self.read.pack != 1 && self.slots.iter().any(|s| s.fixed() || s.open() && s.end() < self.size);
            let text = match self.write(tight, firm.then_some(self.read.class.align)) {
                Ok(t) => t,
                Err(Stuck::Loosen) => continue,
                Err(Stuck::Never) => return Err(Refusal::Locked(TEXT)),
            };
            if text == *self.y.source && self.is_so(self.y, self.read) {
                return done(self.y.clone(), vec![]);
            }
            let new = self.y.again(&text);
            let sank = match self.verify(&new) {
                Ok((also, false)) => return done(new, also),
                Ok((also, true)) => Some((new, also)),
                Err(Bad::Sank) => None,
                Err(Bad::Problem(p)) => return Err(Refusal::Said(p)),
                Err(_) => continue,
            };
            if !firm && let Ok(text) = self.write(tight, Some(self.read.class.align)) {
                let new = self.y.again(&text);
                if let Ok((also, _)) = self.verify(&new) {
                    return done(new, also);
                }
            }
            if let Some((new, also)) = sank {
                return done(new, also);
            }
        }
        said(MOVED)
    }
}

/// All or nothing.
pub fn amend(old: &Yours, class: &str, ops: &[Op], expect: &Expect) -> Result<Amended, Refusal> {
    amend_while(old, class, ops, expect, &|| true)
}

/// The same for as long as `go_on` says so. What comes out then is of no use to anybody.
pub fn amend_while(old: &Yours, class: &str, ops: &[Op], expect: &Expect, go_on: &dyn Fn() -> bool) -> Result<Amended, Refusal> {
    let read = old.taken_apart(class)?;
    if let Some(why) = read.class.locked {
        return Err(Refusal::Locked(why));
    }
    if !as_seen(&read.class, expect) {
        return Err(Refusal::Stale);
    }
    let mut work = Work::new(old, &read, go_on);
    // Fields that came together go one by one themselves.
    work.each(ops, Work::place, Work::apply)?;
    work.ends_well()?;
    work.settle_names();
    work.finish()
}

fn as_seen(class: &Class, expect: &Expect) -> bool {
    /// What there is, put so that thousands of rows can be looked up in it.
    #[derive(Default)]
    struct Seen<'a> {
        named: HashSet<(u32, u32, Cow<'a, str>)>,
        /// Unknown bytes: where they begin and end.
        loose: Vec<(u32, u64)>,
    }
    fn go<'a>(pieces: &'a [Piece], path: &str, out: &mut Seen<'a>) {
        for p in pieces {
            let own = if path.is_empty() || p.name.is_empty() { format!("{path}{}", p.name) } else { format!("{path}.{}", p.name) };
            if matches!(p.what, What::Unknown | What::Gap) {
                out.loose.push((p.offset, p.offset as u64 + p.size as u64));
            }
            go(&p.inner, &own, out);
            out.named.insert((p.offset, p.size, p.name.as_str().into()));
            if own != p.name {
                out.named.insert((p.offset, p.size, own.into()));
            }
        }
    }
    if expect.size.is_some_and(|s| s != class.size) {
        return false;
    }
    if expect.pieces.is_empty() {
        return true;
    }
    let mut seen = Seen::default();
    go(&class.pieces, "", &mut seen);
    // Each with the furthest end of all that begin no later, so that one look says whether any reaches far enough.
    seen.loose.sort_unstable();
    let mut far = 0;
    for l in &mut seen.loose {
        far = l.1.max(far);
        l.1 = far;
    }
    expect.pieces.iter().all(|(offset, size, name)| {
        let within = || seen.loose[..seen.loose.partition_point(|l| l.0 <= *offset)].last().is_some_and(|l| l.1 >= *offset as u64 + *size as u64);
        seen.named.contains(&(*offset, *size, name.as_str().into())) || (name.is_empty() || by_offset(name).is_some()) && within()
    })
}

// ---- whole classes

fn declared(name: &str, size: u32, end: &str) -> String {
    format!("typedef struct {name} {{{end}    BYTE unknown_0[{}];{end}}} {name};{end}", number(size))
}

/// Append a new class of unknown bytes.
pub fn create(old: &Yours, name: &str, size: u32) -> Result<Amended, Refusal> {
    check_class_name(old, name)?;
    if size == 0 {
        return said("It has no size");
    }
    if size as u64 > LARGEST {
        return said(HUGE);
    }
    append(old, &declared(name, size, "\n"))
}

/// Append declarations.
pub fn append(old: &Yours, text: &str) -> Result<Amended, Refusal> {
    let text = text.trim_start_matches(['\r', '\n']).trim_end();
    if text.trim().is_empty() {
        return said("There is nothing to add");
    }
    // The names of each structure that is new.
    let bodies: Vec<Vec<&str>> = declare::declarations(text).0.iter().filter(|d| d.body.is_some()).map(|d| d.names.iter().map(|n| &text[n.clone()]).collect()).collect();
    if let Some(n) = bodies.iter().flatten().find(|n| old.index.contains_key(**n) || old.lib.get(n).is_some_and(|d| !made_up(d))) {
        return said(format!("There is a {n} already"));
    }
    let source = &*old.source;
    // What it declares by itself has to be there afterwards as well, or it stands where nobody reads it.
    let alone = parse::lenient("Yours", text, old.lib.ptr, &old.types).0;
    let wanted: Vec<&Arc<str>> = alone.defs.iter().filter(|d| !made_up(d) && !d.name.contains("::")).map(|d| &d.name).collect();
    // Another type of this name would be in its place wherever it is spoken of.
    let code = Code::of(source);
    if let Some(n) = wanted.iter().find(|n| old.lib.get(n).is_none() && old.types.get(n).zip(alone.get(n)).is_some_and(|(a, b)| !same_def(a, b, true, &same)) && code.speaks_of(n)) {
        return said(another(n));
    }
    let end = ending(source, 0);
    let own = text.replace("\r\n", "\n").replace('\n', end);
    let rest = source.trim_end_matches(['\r', '\n']);
    let room = match source[rest.len()..].matches('\n').count() {
        _ if rest.is_empty() => "".into(),
        n => end.repeat(2usize.saturating_sub(n)),
    };
    let front = format!("{source}{room}");
    // Where the end is part of something broken, the beginning is not.
    let last = (format!("{front}{own}{end}"), front.matches('\n').count() as u32);
    let first = (format!("{own}{end}{end}{source}"), 0);
    // What is packed in here must not pack what comes later. Behind something broken nobody can say.
    let packs = |s: &str| {
        let s = format!("{s}{end}struct hexed_probe {{ int a; }};");
        declare::declarations(&s).0.last().filter(|d| s[d.range.clone()].contains("hexed_probe {")).map(|d| d.pack)
    };
    let mut why = None;
    for (all, line) in [last, first] {
        let new = old.again(&all);
        let problem = new_problem(old, &new, &same).map(|p| told(p, line));
        let heard = || parse::lenient("Yours", &format!("{all}{end}struct hexed_probe {{ int a; }};"), old.lib.ptr, &old.known()).0.get("hexed_probe").is_some();
        let read = bodies.iter().all(|names| names.iter().any(|n| new.lib.get(n).is_some())) && wanted.iter().all(|n| new.lib.get(n).is_some()) && (!wanted.is_empty() || heard());
        if problem.is_none() && read && kept(old, &new, &|_| false, &same) && packs(&all) == packs(source) {
            let size = bodies.iter().flatten().find_map(|n| new.class(n).ok()).map_or(0, |c| c.size);
            return Ok(Amended { new, size, also: vec![] });
        }
        // What went wrong at a broken end says nothing about the text.
        why = if old.problems.is_empty() { why.or(problem) } else { problem.or(why) };
    }
    said(why.unwrap_or_else(|| "This cannot be added to your types".into()))
}

/// A problem with its line counted from line `before`.
fn told(p: &str, before: u32) -> String {
    match p.strip_prefix("line ").and_then(|r| r.split_once(": ")).and_then(|(n, m)| Some((n.parse::<u32>().ok()?.checked_sub(before)?, m))) {
        Some((n, m)) if n > 0 => format!("line {n}: {m}"),
        _ => message(p).into(),
    }
}

/// Take a class out of the text. Pointers to it may stay.
pub fn remove(old: &Yours, class: &str) -> Result<Amended, Refusal> {
    let read = old.taken_apart(class)?;
    let text = &*old.source;
    let r = read.class.range.clone();
    let mut directives = false;
    parts(&text[r.clone()], |_, _| directives = true, |_, _| {});
    if directives || read.class.locked == Some(TWICE) {
        return Err(Refusal::Locked(read.class.locked.unwrap_or(TEXT)));
    }
    let Some(body) = old.bodies.iter().find(|b| b.decl.range == r) else { return Err(Refusal::Stale) };
    let mut gone = read.own.clone();
    gone.insert(body.name.clone());
    gone.extend(body.decl.names.iter().map(|n| Arc::from(&text[n.clone()])));
    let left = || old.lib.defs.iter().filter(|d| !gone.contains(&d.name));
    if let Some(d) = left().find(|d| types_in(d).into_iter().any(|t| by_value(t).is_some_and(|n| gone.contains(n)))) {
        return said(match d.kind {
            Kind::Alias(_) => format!("{} is another name for it. Remove that first", d.name),
            _ => format!("{} holds it. Remove it there first", d.name),
        });
    }
    let also = left().filter(|d| old.index.contains_key(&d.name) && types_in(d).into_iter().any(|t| mentions(t, &|n| gone.contains(n)))).map(|d| d.name.to_string()).collect();
    let n = note(text, r.end);
    let mut cut = alone(text, r.start..if blank(text, n.end) { n.end } else { r.end });
    // The packing that a change put around it.
    let before = text[..cut.start].trim_end_matches(['\r', '\n']).rsplit('\n').next().unwrap_or("");
    let behind = text[cut.end..].split_inclusive('\n').next().unwrap_or("");
    if before.trim() == "#pragma pack(push, 1)" && behind.trim() == "#pragma pack(pop)" && text[..cut.start].ends_with('\n') {
        cut = text[..cut.start].trim_end_matches(['\r', '\n']).len() - before.len()..cut.end + behind.len();
    }
    // One empty line is enough.
    let line = |s: &str| s.len() - s.trim_start_matches('\r').strip_prefix('\n').map_or(s.len(), str::len);
    if text[..cut.start].is_empty() || text[..cut.start].ends_with("\n\n") || text[..cut.start].ends_with("\n\r\n") {
        cut.end += line(&text[cut.end..]);
    }
    let new = old.again(&format!("{}{}", &text[..cut.start], &text[cut.end..]));
    if let Some(p) = new_problem(old, &new, &same) {
        return said(message(p));
    }
    if new.lib.get(&body.name).is_some() || !kept(old, &new, &|n| gone.contains(n), &same) {
        return said("Something else needs it. Nothing was changed");
    }
    Ok(Amended { new, size: 0, also })
}

/// Give a class another name, wherever the text speaks of it.
pub fn rename(old: &Yours, class: &str, new: &str) -> Result<Amended, Refusal> {
    let read = old.taken_apart(class)?;
    let was = read.class.name.clone();
    if read.class.locked == Some(TWICE) || was.contains("::") {
        return Err(Refusal::Locked(read.class.locked.unwrap_or(TEXT)));
    }
    if was == new {
        return Ok(Amended { new: old.clone(), size: read.class.size, also: vec![] });
    }
    check_class_name(old, new)?;
    let text = &*old.source;
    let Some(body) = old.bodies.iter().find(|b| b.decl.range == read.class.range) else { return Err(Refusal::Stale) };
    // `typedef struct player { ... } PLAYER;` is one name for C and for people.
    let names: Vec<&str> = std::iter::once(&*was).chain(body.decl.names.iter().map(|n| &text[n.clone()]).filter(|n| **n != *was && n.eq_ignore_ascii_case(&was))).collect();
    let code = Code::of(text);
    if let Some(kind) = code.directive(&names) {
        return said(format!("A #{kind} uses {was}. Change it in the text"));
    }
    if let Some(kind) = code.directive(&[new]) {
        return said(format!("A #{kind} uses {new}. Change it in the text"));
    }
    // Afterwards nobody could tell the two apart.
    if code.speaks_of(new) {
        return said(another(new));
    }
    let edits = code.spoken_of(&names).into_iter().map(|r| (r, new.to_string())).collect();
    let Some(source) = spliced(text, edits) else { return said(MOVED) };
    let now = old.again(&source);
    // `Player::pos` is what the parser calls a structure inside.
    let to = |n: &str| match n.split_once("::") {
        Some((a, b)) if names.contains(&a) => format!("{new}::{b}"),
        None if names.contains(&n) => new.to_string(),
        _ => n.to_string(),
    };
    let word = |m: &str| {
        let mut out = String::new();
        for part in m.split_inclusive(|c: char| c.is_ascii() && !is_word(c as u8)) {
            let end = part.len() - part.ends_with(|c: char| c.is_ascii() && !is_word(c as u8)) as usize;
            out += if names.contains(&&part[..end]) { new } else { &part[..end] };
            out += &part[end..];
        }
        out
    };
    if let Some(p) = new_problem(old, &now, &word) {
        return said(message(p));
    }
    // The other spelling is no type of its own any more.
    let but = |n: &str| n != was && names.contains(&n);
    let fine = kept(old, &now, &but, &to) && now.class(new).is_ok_and(|c| c.name == new && c.size == read.class.size) && now.bodies.len() == old.bodies.len();
    if !fine {
        return said(format!("{was} means more than one thing in your types. Change it in the text"));
    }
    Ok(Amended { new: now, size: read.class.size, also: vec![] })
}

fn another(name: &str) -> String {
    format!("Your types use another {name} already")
}

/// The words of a text and what they are.
struct Code<'a> {
    text: &'a str,
    toks: Vec<(Ink, Range<usize>)>,
    directives: Vec<Range<usize>>,
    /// Where names of fields and constants begin.
    others: HashSet<usize>,
}

impl<'a> Code<'a> {
    fn of(text: &'a str) -> Self {
        let (mut toks, mut directives) = (vec![], vec![]);
        parts(text, |r, _| directives.push(r), |ink, r| toks.push((ink, r)));
        let mut others = HashSet::new();
        for d in declare::declarations(text).0 {
            let Some(b) = d.body.clone() else { continue };
            if is_enum(text, &d) {
                others.extend(declare::constant_places(text, b).into_iter().map(|r| r.start));
            } else {
                others.extend(declare::members(text, b).into_iter().map(|m| m.at.start));
            }
        }
        Self { text, toks, directives, others }
    }

    /// What kind of directive has one of these words in it.
    fn directive(&self, names: &[&str]) -> Option<&'a str> {
        self.directives.iter().map(|r| self.text[r.clone()].trim_start_matches('#').trim_start()).find(|l| l.split(|c: char| !c.is_ascii() || !is_word(c as u8)).any(|w| names.contains(&w))).map(|l| &l[..l.bytes().take_while(|b| is_word(*b)).count()])
    }

    fn speaks_of(&self, name: &str) -> bool {
        !self.spoken_of(&[name]).is_empty()
    }

    /// Where words are that mean the type of one of these names.
    fn spoken_of(&self, names: &[&str]) -> Vec<Range<usize>> {
        let (toks, others) = (&self.toks, &self.others);
        let word = |i: usize| toks.get(i).map_or("", |t| &self.text[t.1.clone()]);
        let mut out = vec![];
        let (mut braces, mut parentheses, mut brackets, mut typedef) = (0i32, 0i32, 0i32, false);
        for (i, (ink, r)) in toks.iter().enumerate() {
            match (ink, word(i)) {
                (Ink::Sign, "{") => braces += 1,
                (Ink::Sign, "}") => braces -= 1,
                (Ink::Sign, "(") => parentheses += 1,
                (Ink::Sign, ")") => parentheses -= 1,
                (Ink::Sign, "[") => brackets += 1,
                (Ink::Sign, "]") => brackets -= 1,
                (Ink::Sign, ";") if braces == 0 => typedef = false,
                (_, "typedef") if braces == 0 => typedef = true,
                _ => {}
            }
            if *ink != Ink::Name || !names.contains(&word(i)) || others.contains(&r.start) {
                continue;
            }
            let before = |n: usize| i.checked_sub(n).map_or("", word);
            let next = word(i + 1);
            let modifier = |w: &str| declare::KINDS.contains(&w) || matches!(w, "const" | "volatile" | "typename" | "explicit" | "inline" | "virtual" | "static" | "friend" | "extern" | "constexpr" | "mutable" | "typedef" | "public" | "private" | "protected" | "new" | "return");
            // Something of a type stands in front of it, so it is a name.
            let named = i > 0 && (matches!(before(1), "*" | "&") || matches!(toks[i - 1].0, Ink::Name | Ink::Keyword) && !modifier(before(1)));
            let not = matches!(before(1), "." | "->" | "::")
                || parentheses > 0 && named && matches!(next, "," | ")" | "=" | "[")
                || before(4) == "LIST_ENTRY" && before(3) == "(" && before(1) == ","
                || brackets > 0 && before(1) != "(" && !declare::KINDS.contains(&before(1))
                || named && next == "(" && word(i + 2) != "*"
                || braces == 0 && parentheses == 0 && !typedef && (named || before(1) == "}") && matches!(next, ";" | "," | "=" | "[");
            if !not {
                out.push(r.clone());
            }
        }
        out
    }
}

/// The words of an expression with their places. What is in quotes is none.
fn said_words(text: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let (mut at, mut out) = (0, vec![]);
    while at < b.len() {
        let from = at;
        match b[at] {
            b'"' => at = text[at + 1..].find('"').map_or(b.len(), |n| at + n + 2),
            c if is_word(c) => {
                at += b[at..].iter().take_while(|c| is_word(**c)).count();
                out.push(from..at);
            }
            _ => at += 1,
        }
    }
    out
}

fn exchanged(text: &str, new: &str, places: impl Iterator<Item = Range<usize>>) -> String {
    spliced(text, places.map(|r| (r, new.into())).collect()).unwrap_or_else(|| text.into())
}

/// The same in a type expression, such as `Player *[4]`.
pub fn renamed(expression: &str, old: &str, new: &str) -> String {
    let depth = |at: usize, open: char, shut: char| expression[..at].matches(open).count() > expression[..at].matches(shut).count();
    let means = |r: &Range<usize>| {
        let (before, behind) = (expression[..r.start].trim_end(), expression[r.end..].trim_start());
        // What is in brackets is a field, a template of a PDB keeps its name, and `LIST_ENTRY(T, field)`.
        &expression[r.clone()] == old && !before.ends_with(['.', '"']) && !before.ends_with("::") && !depth(r.start, '[', ']') && !depth(r.start, '<', '>') && !(before.ends_with(',') && behind.starts_with(')'))
    };
    exchanged(expression, new, said_words(expression).into_iter().filter(means))
}

/// The same in a question: only behind `:` and in front of `.`, never in quotes.
pub fn renamed_ask(question: &str, old: &str, new: &str) -> String {
    let means = |r: &Range<usize>| {
        let (before, behind) = (question[..r.start].trim_end(), &question[r.end..]);
        let cast = before.ends_with(':') && !before.ends_with("::");
        // `Player.exe` is a module.
        let module = || behind[1..].split(|c: char| !c.is_alphanumeric()).next().is_some_and(|e| ["exe", "dll", "sys", "ocx", "drv", "cpl"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        &question[r.clone()] == old && (cast || behind.starts_with('.') && !before.ends_with(['.', '!', ':']) && !module())
    };
    exchanged(question, new, said_words(question).into_iter().filter(means))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether many at once are what they are one by one, with all slots at hand, and whether they worked. Both ways
    /// refuse the same ones. Why may differ, as only the slots around a place are looked at for it.
    fn same_as_alone(source: &str, ops: &[Op]) -> bool {
        let y = Yours::read(source, &Types::default(), 8);
        let read = y.taken_apart("A").unwrap();
        let plain: Vec<Op> = ops.iter().flat_map(|o| if let Op::Fields(all) = o { all.iter().map(|n| Op::Fields(vec![n.clone()])).collect() } else { vec![o.clone()] }).collect();
        let done = |r: Result<(), Refusal>, mut w: Work| r.map(|_| {
            w.settle_names();
            (w.size, w.slots.iter().map(|s| (s.piece.what, s.piece.offset, s.piece.size, s.piece.bits, s.piece.name.clone(), s.piece.comment.clone(), s.piece.ty.clone(), s.from, s.was, s.inner.len())).collect::<Vec<_>>())
        });
        let (mut one, mut many) = (Work::new(&y, &read, &|| true), Work::new(&y, &read, &|| true));
        let (a, b) = (plain.iter().try_for_each(|o| one.apply(o)), many.each(ops, Work::place, Work::apply));
        let (a, b) = (done(a, one), done(b, many));
        match (&a, &b) {
            (Err(_), Err(_)) => return false,
            (Ok(a), Ok(b)) if let Some((a, b)) = a.1.iter().zip(&b.1).find(|(a, b)| a != b) => panic!("{a:?} is {b:?} after {ops:?} in\n{source}"),
            _ => assert_eq!(a, b, "{ops:?} in\n{source}"),
        }
        true
    }

    #[test]
    fn many_at_once_are_the_same_as_one_by_one() {
        let mut seed = 7u32;
        let mut any = |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        let mut worked = 0;
        // Changes with a new name, with bytes put in, and with some taken out.
        let mut with = [0; 3];
        for case in 0..3000 {
            let mut source = String::from("struct A {\n");
            for i in 0..20 + any(80) {
                source += &match any(10) {
                    // Called like one that gets its name from its place, which is mostly another one.
                    9 => format!("    int field_{:X};\n", 4 * i),
                    0..3 => format!("    BYTE unknown_{i}[{}];\n", 1 + any(24)),
                    3 => format!("    int a{i};\n"),
                    4 => format!("    char c{i}; // letter {i}\n"),
                    5 => format!("    int b{i} : 3;\n    int d{i} : 9;\n"),
                    6 => "    struct { short; int; };\n".replace("short;", &format!("short s{i};")).replace("int;", &format!("int t{i};")),
                    7 => format!("    void *p{i};\n"),
                    _ => format!("    short e{i}[3];\n"),
                };
            }
            source += "};\n";
            let y = Yours::read(&source, &Types::default(), 8);
            let c = y.class("A").unwrap();
            // Rows from the first to the last as they are chosen, or here and there, and what was made before.
            let mut rows: Vec<(u32, u32, String)> = c.pieces.iter().flat_map(|p| match p.what {
                What::Unknown | What::Gap => (0..p.size).step_by(8).map(|o| (p.offset + o, 8.min(p.size - o), String::new())).collect(),
                _ => vec![(p.offset, p.size, p.name.clone())],
            }).collect();
            rows.retain(|_| any(4) > 0);
            if case % 3 == 0 {
                (0..rows.len()).for_each(|i| rows.swap(i, any(i + 1)));
            }
            let kind = any(4);
            let mut covered = 0;
            // By how much those behind have moved, which can only be told from the first to the last.
            let (mut moved, ordered) = (0, case % 3 != 0);
            let mut ops = vec![];
            for (offset, len, name) in rows {
                if kind < 3 && ordered && offset < covered {
                    continue;
                }
                let (ty, size) = [("int", 4), ("char", 1), ("double", 8), ("void *", 8), ("float[3]", 12)][any(5)];
                let old = offset;
                let offset = offset.checked_add_signed(moved).unwrap();
                let at = At { offset, len, name };
                ops.push(match (kind, any(24)) {
                    // Some of these names are taken, or will be by one that is called after its place.
                    (_, 12 | 13) => Op::Rename { at, name: vec![format!("field_{offset:X}"), format!("field_{:X}", offset + 8), format!("unknown_{:X}", offset + 8), format!("own_{old:X}"), "a1".into()].swap_remove(any(5)) },
                    (_, 14) => {
                        let len = 1 + any(16) as u32;
                        moved += if ordered { len as i32 } else { 0 };
                        Op::Insert { at: offset, len }
                    }
                    (_, 15) => {
                        moved -= if ordered { len as i32 } else { 0 };
                        Op::Remove { from: offset, len }
                    }
                    (_, 0) => Op::Unknown { from: offset, len },
                    (_, 1) => Op::Comment { at, text: "seen".into() },
                    (_, 2) => Op::Type { at, ty: ty.into(), over: Over::Shift },
                    (_, 3) => Op::Type { at: At { len: size, name: format!("field_{offset:X}"), ..at }, ty: ty.into(), over: Over::Cover },
                    (0, _) => Op::Type { at, ty: if len < 4 { "char".into() } else { "int".into() }, over: Over::Refuse },
                    (1, _) => Op::Unknown { from: offset, len },
                    (2, _) if at.name.is_empty() && size <= len => Op::Fields(vec![New { offset, ty: ty.into(), name: ["", "same"][any(2)].into(), comment: String::new() }]),
                    _ => Op::Type { at, ty: ty.into(), over: Over::Cover },
                });
                covered = old + len.max(size);
            }
            // As few as work, so that not all of them end at the first that does not.
            ops.truncate(1 + any(ops.len().max(1)));
            // Where one of them is refused, those before it may still work.
            let whole = ops.len();
            while !ops.is_empty() && !same_as_alone(&source, &ops) {
                ops.truncate(ops.len() / 2);
            }
            if !ops.is_empty() {
                worked += (ops.len() == whole) as usize;
                let any = |is: fn(&Op) -> bool| ops.len() > 1 && ops.iter().any(is);
                let has = [any(|o| matches!(o, Op::Rename { .. })), any(|o| matches!(o, Op::Insert { .. })), any(|o| matches!(o, Op::Remove { .. }))];
                with.iter_mut().zip(has).for_each(|(n, has)| *n += has as usize);
            }
            let mut fields = vec![];
            for o in &ops {
                if let Op::Fields(all) = o {
                    fields.extend(all.iter().cloned());
                }
            }
            worked += (!fields.is_empty() && same_as_alone(&source, &[Op::Fields(fields)])) as usize;
        }
        println!("{worked} worked as a whole, {with:?} with names, bytes put in and bytes taken out");
        assert!(worked > 400 && with.iter().all(|n| *n > 200), "{worked} {with:?}");
    }

    #[test]
    fn thousands_of_rows_take_no_longer_than_their_number() {
        let took = |n: u32| {
            let y = Yours::read(&format!("struct A {{\n    BYTE unknown_0[{}];\n}};\n", n * 8), &Types::default(), 8);
            let ops: Vec<Op> = (0..n).map(|i| Op::Type { at: At { offset: i * 8, len: 8, name: String::new() }, ty: "int".into(), over: Over::Refuse }).collect();
            let read = y.taken_apart("A").unwrap();
            let mut work = Work::new(&y, &read, &|| true);
            let start = std::time::Instant::now();
            work.each(&ops, Work::place, Work::apply).unwrap();
            assert_eq!(work.slots.len(), 2 * n as usize);
            let worked = start.elapsed();
            work.settle_names();
            let new = work.finish();
            println!("{n} rows: {worked:?}, and all {:?}", start.elapsed());
            (worked, new)
        };
        assert!(took(30_000).0.as_secs() < 5);
        assert!(took(4000).1.is_ok());
    }

    #[test]
    fn a_change_stops_when_nobody_wants_it() {
        let y = Yours::read("struct A {\n    BYTE unknown_0[800];\n};\n", &Types::default(), 8);
        let ops: Vec<Op> = (0..100).map(|i| Op::Type { at: At { offset: i * 8, len: 8, name: String::new() }, ty: "int".into(), over: Over::Refuse }).collect();
        let asked = std::cell::Cell::new(0);
        let go_on = || asked.replace(asked.get() + 1) < 40;
        assert_eq!(amend_while(&y, "A", &ops, &Expect::default(), &go_on).map(|_| ()), Err(Refusal::Stale));
        assert_eq!(asked.get(), 41);
    }
}
