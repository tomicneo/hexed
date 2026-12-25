//! Classes written out for other programs, with checks that the compiler there lays them out the same.
//!
//! Where each byte lies is all that counts. So a class is first taken apart into a `Body`: fields, units of
//! bits, unions for what shares its bytes, and all bytes that nothing speaks of. After that a language only
//! has to spell what is there. How it packs and aligns is worked out here and not left to luck.
use super::*;
use crate::re::source::amend::{Piece, Yours, c_name};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    C,
    Cpp,
    Rust,
    CSharp,
}

pub struct Emitted {
    pub text: String,
    /// What could not be said in this language, and why.
    pub left_out: Vec<String>,
}

/// Declarations as somebody would write them into the types of a file, see `declarations`.
pub struct Declared {
    /// Each class and enum with the name it had, the one it got, and its text. What another holds comes first.
    pub all: Vec<(Arc<str>, String, String)>,
    pub left_out: Vec<String>,
}

impl Declared {
    pub fn text(&self) -> String {
        self.all.iter().map(|a| a.2.as_str()).collect::<Vec<_>>().join("\n")
    }
}

/// `notes` gives the comment on a field, by class and offset. Several fields can begin at one place, so it is asked
/// for `Player.pos.x` first, and for `Player.` where a field has no name.
pub fn emit(types: &Types, roots: &[&str], lang: Lang, notes: &dyn Fn(&str, u32) -> Option<String>) -> Emitted {
    let to = match lang {
        Lang::C => To::C,
        Lang::Cpp => To::Cpp,
        Lang::Rust => To::Rust,
        Lang::CSharp => To::CSharp,
    };
    let mut w = Writer::new(types, to, notes, &|_| false, &|_| false, true);
    w.gather(roots);
    let text = if w.shapes.is_empty() { String::new() } else { w.file() };
    Emitted { text, left_out: w.left_out }
}

/// Classes that the user has written, with the comments behind their fields.
pub fn own(y: &Yours, roots: &[&str], lang: Lang) -> Emitted {
    fn go(pieces: &[Piece], path: &str, base: u32, out: &mut HashMap<(String, u32), String>) {
        for p in pieces {
            let key = format!("{path}.{}", p.name);
            if !p.comment.is_empty() {
                let all = out.entry((key.clone(), p.offset - base)).or_default();
                *all = joined([std::mem::take(all), p.comment.clone()]);
            }
            match element(&p.ty).0 {
                // One with a name of its own is written as a class of its own.
                Type::Named(n) if !p.inner.is_empty() && !spelled_out(n, &p.name) => go(&p.inner, n, p.offset, out),
                _ => go(&p.inner, if p.name.is_empty() { path } else { &key }, base, out),
            }
        }
    }
    let mut notes = HashMap::new();
    // Also of those that only come along because another holds them.
    for c in y.names().filter_map(|n| y.class(n).ok()) {
        go(&c.pieces, &c.name, 0, &mut notes);
    }
    emit(y.types(), roots, lang, &|class, at| notes.get(&(class.into(), at)).cloned())
}

/// The same as `emit` for the types of a file, in the C that hexed reads. `stays` tells of names that mean the same there
/// already, so that they are only spoken of, and `used` of those that mean something else. With `all_bytes` even
/// bytes that are there because of alignment are written down.
pub fn declarations(types: &Types, roots: &[&str], notes: &dyn Fn(&str, u32) -> Option<String>, stays: &dyn Fn(&str) -> bool, used: &dyn Fn(&str) -> bool, all_bytes: bool) -> Declared {
    let mut w = Writer::new(types, To::Yours, notes, stays, used, all_bytes);
    w.gather(roots);
    let all = (0..w.shapes.len()).map(|i| {
        let mut out = String::new();
        w.declare(i, &mut out);
        (w.shapes[i].was.clone(), w.shapes[i].name.clone(), out)
    });
    let all = all.collect();
    Declared { all, left_out: w.left_out }
}

/// A class of Windows or of a PDB for the types of a file, where it can be changed then. What it speaks of is
/// known there as well, so of that only comes along what has a name that C cannot say.
pub fn copied(types: &Types, name: &str, notes: &dyn Fn(&str, u32) -> Option<String>) -> Declared {
    let root = match types.strip(&Type::Named(name.into())) {
        Type::Named(n) => types.get(n).map_or(n, |d| &d.name).clone(),
        _ => name.into(),
    };
    declarations(types, &[name], notes, &|n| *n != *root && yours(n) == n, &|_| false, false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum To {
    C,
    Cpp,
    Rust,
    CSharp,
    /// What hexed reads itself.
    Yours,
}

/// Names that are taken in one place.
#[derive(Default)]
struct Names {
    used: HashSet<String>,
    next: HashMap<String, u32>,
}

impl Names {
    /// This name, or with the next number behind it.
    fn take(&mut self, name: String, also: &dyn Fn(&str) -> bool) -> String {
        let mut out = name.clone();
        while self.used.contains(&out) || also(&out) {
            let n = self.next.entry(name.clone()).or_insert(1);
            *n += 1;
            out = format!("{name}_{n}");
        }
        self.used.insert(out.clone());
        out
    }
}

struct Shape {
    was: Arc<str>,
    name: String,
    size: u32,
    what: Form,
}

enum Form {
    Record(Body),
    Enum { flags: bool, signed: bool, values: Vec<Constant> },
}

struct Constant {
    name: String,
    value: u64,
    /// What it was called, if that was something else.
    was: String,
}

struct Body {
    union: bool,
    parts: Vec<Part>,
    /// Where it starts in the class around it.
    offset: u32,
    size: u32,
    how: How,
}

/// What a class has to ask for to be laid out as it is.
#[derive(Clone, Copy)]
struct How {
    pack: Option<u32>,
    align: Option<u32>,
    /// What comes of it.
    got: u32,
    /// The alignment that it or anything in it asks for, which no packing around it lowers. 1 if nothing does.
    /// Rust allows such a thing nowhere where bytes are packed.
    firm: u32,
}

struct Part {
    /// From the start of the class.
    offset: u32,
    size: u32,
    /// Empty where its members read as those of what is around it.
    name: String,
    note: String,
    what: Is,
}

enum Is {
    Field(Type),
    /// Only in front, and only where a class can have one.
    Base(Type),
    Bits { ty: Type, bits: Vec<Bit> },
    /// Something that is spelled out in here, and how many of it.
    Group { body: Body, dims: Vec<u32> },
    /// Bytes that nothing speaks of.
    Pad,
    /// Bytes in the place of something that cannot be said.
    Raw,
}

struct Bit {
    name: String,
    first: u8,
    width: u8,
    note: String,
}

struct Writer<'a> {
    types: &'a Types,
    to: To,
    notes: &'a dyn Fn(&str, u32) -> Option<String>,
    stays: &'a dyn Fn(&str) -> bool,
    used: &'a dyn Fn(&str) -> bool,
    all_bytes: bool,
    /// Names that hexed knows without a declaration.
    builtin: HashSet<&'static str>,
    names: Names,
    /// What each type is called here.
    called: HashMap<Arc<str>, String>,
    busy: HashSet<Arc<str>>,
    /// Types that others have in their bytes.
    held: HashSet<Arc<str>>,
    shapes: Vec<Shape>,
    index: HashMap<Arc<str>, usize>,
    /// Types that something points to, in the order in which they came up.
    far: Vec<Arc<str>>,
    left_out: Vec<String>,
    /// Constants of all enums, which have one room in C.
    constants: Names,
}

const RUST: &str = " Self abstract as async await become box crate dyn fn final gen impl in let loop macro match mod move mut override priv pub ref self super trait type typeof unsafe unsized use where yield str u8 u16 u32 u64 i8 i16 i32 i64 usize isize f32 f64 ";
const CSHARP: &str = " abstract as base byte checked decimal delegate event finally fixed foreach implicit in interface internal is lock nint nuint null object out override params readonly ref sbyte sealed stackalloc string typeof uint ulong unchecked unsafe ushort value__ var ";
const C: &str = " NULL assert errno offsetof typeof restrict near far interface small ";
/// What the text itself says of types, so that no class may be called the same.
const SPOKEN: &str = " int8_t int16_t int32_t int64_t uint8_t uint16_t uint32_t uint64_t wchar_t char16_t char32_t GUID _GUID size_t size_of std c_void Option Guid Flags StructLayout FieldOffset MarshalAs LayoutKind UnmanagedType CharSet System ";

fn listed(words: &str, name: &str) -> bool {
    words.contains(&format!(" {name} "))
}

/// Letters in a name. C# has no more than 511, and others are put behind some.
const LONGEST: usize = 200;

/// One line of comment, whatever is in the text.
pub fn line(text: &str) -> String {
    let flat: String = text.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect();
    // A backslash at the end would take the next line with it.
    flat.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(['\\', ' ']).into()
}

/// A comment as it stands behind something.
fn behind(note: &str) -> String {
    if note.is_empty() { String::new() } else { format!(" // {note}") }
}

/// Notes behind each other, each once.
fn joined(notes: impl IntoIterator<Item = String>) -> String {
    let mut all: Vec<String> = vec![];
    for n in notes.into_iter().map(|n| line(&n)).filter(|n| !n.is_empty()) {
        if !all.contains(&n) {
            all.push(n);
        }
    }
    all.join("; ")
}

fn number(n: u64) -> String {
    if n < 10 { n.to_string() } else { format!("0x{n:X}") }
}

fn round(n: u64, align: u32) -> u64 {
    n.next_multiple_of(align.max(1) as u64)
}

/// What is in an array, and how many, outermost first.
fn element(ty: &Type) -> (&Type, Vec<u32>) {
    let (mut ty, mut dims) = (ty, vec![]);
    while let Type::Array(t, n) = ty {
        dims.push(*n);
        ty = t;
    }
    (ty, dims)
}

/// Whether a type has its name only from the field it is spelled out in: `Player::pos`, `Player::union3`.
fn spelled_out(name: &str, field: &str) -> bool {
    let Some((_, last)) = name.rsplit_once("::") else { return false };
    let numbered = |w| last.strip_prefix(w).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    !field.is_empty() && last == field || numbered("struct") || numbered("union") || last.starts_with("<unnamed") || last.starts_with("<anonymous")
}

impl<'a> Writer<'a> {
    fn new(types: &'a Types, to: To, notes: &'a dyn Fn(&str, u32) -> Option<String>, stays: &'a dyn Fn(&str) -> bool, used: &'a dyn Fn(&str) -> bool, all_bytes: bool) -> Self {
        let builtin = if to == To::Yours { parse::builtins(types.ptr()).map(|b| b.0).collect() } else { HashSet::new() };
        let (names, called) = Default::default();
        let (busy, held, shapes, index, far, left_out, constants) = Default::default();
        Self { types, to, notes, stays, used, all_bytes, builtin, names, called, busy, held, shapes, index, far, left_out, constants }
    }

    fn ptr(&self) -> u32 {
        self.types.ptr() as u32
    }

    // ---- names

    /// A name that can stand in this language, made of any.
    fn clean(&self, name: &str) -> String {
        clean(self.to, name)
    }
}

/// A name as the types of a file can have it. Empty if nothing is left of it.
pub fn yours(name: &str) -> String {
    clean(To::Yours, name)
}

fn clean(to: To, name: &str) -> String {
    // Digits of other scripts are none of C.
    let mut out = c_name(&name.chars().map(|c| if c.is_ascii() || !c.is_numeric() { c } else { '_' }).collect::<String>());
    if out.is_empty() {
        return out;
    }
    // Compilers have an end for names, and those of templates have none.
    if let Some((end, _)) = out.char_indices().nth(LONGEST) {
        out.truncate(end);
    }
    // Some words say nothing to the parser, such as `IN`. The headers of Windows define them as nothing.
    let silent = |out: &str| {
        let read = parse::c("", &format!("struct hexed_probe {{ int {out}; }};"), 8, &Types::default());
        !read.is_ok_and(|l| matches!(l.get("hexed_probe").map(|d| &d.kind), Some(Kind::Struct(f)) if f.len() == 1 && *f[0].name == *out))
    };
    let taken = match to {
        To::C | To::Cpp => listed(C, &out) || silent(&out),
        To::Rust => listed(RUST, &out),
        To::CSharp => listed(CSHARP, &out),
        To::Yours => silent(&out),
    };
    if taken {
        out.push('_');
        // Others say nothing by how they begin, such as `__field0`.
        if matches!(to, To::C | To::Cpp | To::Yours) && silent(&out) {
            out.insert(0, '_');
        }
    }
    out
}

impl Writer<'_> {
    /// What a type is called here.
    fn name_of(&mut self, was: &Arc<str>) -> String {
        if let Some(n) = self.called.get(was) {
            return n.clone();
        }
        let clean = Some(self.clean(was)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Class_1".into());
        let (used, builtin, yours) = (self.used, &self.builtin, self.to == To::Yours);
        let name = self.names.take(clean, &|n| if yours { used(n) || builtin.contains(n) } else { listed(SPOKEN, n) });
        self.called.insert(was.clone(), name.clone());
        name
    }

    /// Whether a type is only spoken of, since it is there already.
    fn there(&self, name: &str) -> bool {
        self.to == To::Yours && !self.index.contains_key(name) && !self.busy.contains(name) && (self.builtin.contains(name) || (self.stays)(name))
    }

    // ---- what belongs to it

    fn gather(&mut self, roots: &[&str]) {
        let mut all: Vec<Arc<str>> = vec![];
        for root in roots {
            match self.types.strip(&Type::Named((*root).into())) {
                Type::Named(n) if self.types.get(n).is_some_and(|d| d.size > 0) => all.push(n.clone()),
                Type::Named(n) if self.types.get(n).is_some() => self.left_out.push(format!("{root}: It has no bytes")),
                Type::Named(_) => self.left_out.push(format!("{root}: Nobody knows what is in it")),
                _ => self.left_out.push(format!("{root}: It is no class")),
            }
        }
        // Those that were asked for have the first choice of a name.
        for n in &all {
            self.busy.insert(n.clone());
            self.name_of(n);
        }
        self.busy.clear();
        let mut seen = HashSet::new();
        for n in &all {
            self.hold(n, &mut seen, 0);
        }
        for n in &all {
            self.visit(n, 0);
        }
        if self.to == To::C {
            self.one_room();
        }
    }

    /// The constants of all enums and the types share their names in C, so a constant gets its own when all types have theirs.
    fn one_room(&mut self) {
        for s in &mut self.shapes {
            let Form::Enum { values, .. } = &mut s.what else { continue };
            for c in values {
                let types = &self.names.used;
                let taken = |n: &str| types.contains(n) || listed(SPOKEN, n);
                let name = if taken(&c.name) || self.constants.used.contains(&c.name) { format!("{}_{}", s.name, c.name) } else { c.name.clone() };
                let name = self.constants.take(name, &taken);
                if name != c.name && c.was.is_empty() {
                    c.was = std::mem::take(&mut c.name);
                }
                c.name = name;
            }
        }
    }

    /// The names of members in a class. What the text calls types itself would be hidden behind them in C++.
    fn room(&self) -> Names {
        Names { used: if self.to == To::Cpp { SPOKEN.split_whitespace().map(String::from).collect() } else { HashSet::new() }, ..Default::default() }
    }

    fn fields(&self, name: &str) -> Vec<Field> {
        match self.types.get(name).map(|d| &d.kind) {
            Some(Kind::Struct(f) | Kind::Union(f)) => f.clone(),
            _ => vec![],
        }
    }

    /// Note everything that is in the bytes of something else.
    fn hold(&mut self, name: &Arc<str>, seen: &mut HashSet<Arc<str>>, depth: u32) {
        if depth > 200 || !seen.insert(name.clone()) {
            return;
        }
        for f in self.fields(name) {
            if let Type::Named(n) = element(&self.plain(&f.ty, 0)).0 {
                self.held.insert(n.clone());
                self.hold(&n.clone(), seen, depth + 1);
            }
        }
    }

    /// Without the names that stand for other types, and with the rest in what this language has.
    fn plain(&self, ty: &Type, depth: u32) -> Type {
        let nothing = || Type::Prim(Prim::Void);
        if depth > 32 {
            return nothing();
        }
        if let Type::Named(n) = ty && self.there(n) {
            return ty.clone();
        }
        let yours = self.to == To::Yours;
        let deeper = |t: &Type| Box::new(self.plain(t, depth + 1));
        match self.types.strip(ty) {
            // The text has that one already.
            Type::Named(n) if !yours && matches!(&**n, "GUID" | "_GUID") && self.is_record(n) && self.types.get(n).is_some_and(|d| d.size == 16) => Type::Prim(Prim::Guid),
            Type::Named(n) => Type::Named(self.types.get(n).map_or(n, |d| &d.name).clone()),
            Type::Pointer(t) => match self.plain(t, depth + 1) {
                // What it leads to has to be known in full for a row of it.
                Type::Array(of, _) | Type::Counted(of, _) if matches!(element(&of).0, Type::Named(_)) => Type::Pointer(Box::new(element(&of).0.clone())),
                Type::Counted(of, _) => Type::Pointer(of),
                t => Type::Pointer(Box::new(t)),
            },
            Type::Array(t, n) => Type::Array(deeper(t), *n),
            Type::Counted(t, rule) => match yours && rule.split(|c: char| !c.is_alphanumeric() && c != '_').all(|w| w.is_empty() || w.as_bytes()[0].is_ascii_digit() || self.clean(w) == w) {
                true => Type::Counted(deeper(t), rule.clone()),
                false => Type::Array(deeper(t), 0),
            },
            Type::Offset(a, size, t) if yours => Type::Offset(*a, *size, deeper(t)),
            Type::Offset(_, size, _) => Type::Prim(Prim::Hex(*size)),
            Type::List(owner, field) if yours && self.clean(owner) == **owner && self.clean(field) == **field => Type::List(owner.clone(), field.clone()),
            Type::List(..) => Type::Array(Box::new(Type::Pointer(Box::new(nothing()))), 2),
            t => t.clone(),
        }
    }

    /// What a type says that is lost in this language.
    fn lost(&self, ty: &Type) -> Option<String> {
        let (of, _) = element(ty);
        let yours = self.to == To::Yours;
        if let Type::Named(n) = of && !self.there(n) && !matches!(self.types.strip(of), Type::Named(_)) {
            return (**n != *"GUID").then(|| n.to_string());
        }
        match of {
            Type::Pointer(t) => match &**t {
                Type::Array(..) if self.to != To::CSharp && matches!(self.plain(of, 0), Type::Pointer(t) if matches!(*t, Type::Array(..))) => None,
                Type::Array(..) | Type::Counted(..) => Some(read::name(of)),
                t => self.lost(t).map(|n| if n.ends_with('*') { n + "*" } else { n + " *" }),
            },
            Type::Counted(_, rule) if !matches!(self.plain(of, 0), Type::Counted(..)) => Some(format!("as many as {rule}")),
            Type::List(..) if !matches!(self.plain(of, 0), Type::List(..)) => Some(read::name(of)),
            _ if yours => None,
            Type::Offset(..) => Some(read::name(of)),
            Type::Prim(p) => match p {
                Prim::Bool(2 | 4) | Prim::Rva | Prim::FileOffset => Some(read::name(of)),
                Prim::Bool(_) if self.to == To::Rust => Some("bool".into()),
                Prim::Char(1) if matches!(self.to, To::Rust | To::CSharp) => Some("char".into()),
                Prim::Char(_) if self.to == To::Rust => Some(read::name(of)),
                Prim::Char(4) if self.to == To::CSharp => Some(read::name(of)),
                Prim::FileTime => Some("100 ns since 1601".into()),
                Prim::UnixTime(_) => Some("seconds since 1970".into()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Put a type into the list, behind all that it holds. `false` if that cannot be done.
    fn visit(&mut self, name: &Arc<str>, depth: u32) -> bool {
        if self.index.contains_key(name) {
            return true;
        }
        let Some(def) = self.types.get(name).filter(|d| depth < 200 && d.size > 0).cloned() else { return false };
        if matches!(def.kind, Kind::Alias(_)) || !self.busy.insert(name.clone()) {
            return false;
        }
        let given = self.name_of(name);
        let what = match &def.kind {
            Kind::Enum { flags, values } => self.enumeration(&def, *flags, values),
            _ => {
                self.near(&def, depth);
                let mut scope = self.room();
                // A member called like its class is none in these.
                if matches!(self.to, To::Cpp | To::CSharp) {
                    scope.used.insert(given.clone());
                }
                let mut told = HashSet::new();
                let mut body = self.body(&def, (&def.name, &given), &def.name, 0, &mut scope, &mut told, 0);
                self.settle(&mut body, &given, def.align);
                pads(&mut body, &mut scope, if self.to == To::Yours { "unknown" } else { "padding" });
                Form::Record(body)
            }
        };
        self.busy.remove(name);
        self.index.insert(name.clone(), self.shapes.len());
        self.shapes.push(Shape { was: name.clone(), name: given, size: def.size, what });
        true
    }

    /// All that a type speaks of.
    fn near(&mut self, def: &Def, depth: u32) {
        for f in self.fields(&def.name) {
            let ty = self.plain(&f.ty, 0);
            let mut of = element(&ty).0;
            while let Type::Counted(t, _) = of {
                of = element(t).0;
            }
            match of {
                Type::Named(n) if self.there(n) => {}
                Type::Named(n) if spelled_out(n, &f.name) && depth < 100 && self.is_record(n) => {
                    if let Some(d) = self.types.get(n).cloned() {
                        self.near(&d, depth + 1);
                    }
                }
                Type::Named(n) => _ = self.visit(n, depth + 1),
                t => self.point(&t.clone(), depth),
            }
        }
    }

    /// Whether a type is a structure or union.
    fn is_record(&self, name: &str) -> bool {
        matches!(self.types.get(name), Some(Def { kind: Kind::Struct(_) | Kind::Union(_), .. }))
    }

    /// Something that is pointed to.
    fn point(&mut self, ty: &Type, depth: u32) {
        match ty {
            Type::Pointer(t) | Type::Array(t, _) | Type::Counted(t, _) | Type::Offset(_, _, t) => self.point(t, depth),
            Type::Named(n) if self.there(n) => {}
            // It cannot be spoken of before it is there.
            Type::Named(n) if matches!(self.types.get(n), Some(Def { kind: Kind::Enum { .. }, .. })) => _ = self.visit(n, depth + 1),
            Type::Named(n) if !self.far.contains(n) => {
                self.name_of(n);
                self.far.push(n.clone());
            }
            _ => {}
        }
    }

    fn enumeration(&mut self, def: &Def, flags: bool, values: &[(Arc<str>, u64)]) -> Form {
        let mut own = Names::default();
        let values = values.iter().map(|(n, value)| {
            let clean = Some(self.clean(n)).filter(|n| !n.is_empty()).unwrap_or_else(|| "value".into());
            let name = own.take(clean, &|_| false);
            Constant { was: if name == **n { String::new() } else { line(n) }, name, value: *value }
        });
        let values = values.collect();
        Form::Enum { flags, signed: self.types.signed(&def.name), values }
    }

    // ---- taking apart

    /// Size, alignment and the alignment that packing does not lower.
    fn measure(&self, ty: &Type) -> (u64, u32, u32) {
        match ty {
            Type::Prim(Prim::Guid) => (16, 4, 1),
            Type::Prim(p) => (p.size() as u64, p.size().max(1) as u32, 1),
            Type::Pointer(_) => (self.ptr() as u64, self.ptr(), 1),
            Type::List(..) => (2 * self.ptr() as u64, self.ptr(), 1),
            Type::Offset(_, n, _) => (*n as u64, *n as u32, 1),
            Type::Function => (0, 1, 1),
            Type::Counted(t, _) => (0, self.measure(t).1, self.measure(t).2),
            Type::Array(t, n) => {
                let (size, align, firm) = self.measure(t);
                (size.saturating_mul(*n as u64), align, firm)
            }
            Type::Named(n) => match self.index.get(n).map(|&i| &self.shapes[i]) {
                Some(Shape { what: Form::Record(b), size, .. }) => (*size as u64, b.how.got, b.how.firm),
                Some(s) => (s.size as u64, s.size, 1),
                None => match self.types.strip(ty) {
                    Type::Named(_) => self.types.get(n).map_or((0, 1, 1), |d| (d.size as u64, d.align.max(1), if d.align > 8 { d.align } else { 1 })),
                    t => self.measure(t),
                },
            },
        }
    }

    /// Whether a type can be said at all.
    fn sayable(&self, ty: &Type) -> bool {
        match element(ty).0 {
            Type::Named(n) => self.index.contains_key(n) || self.there(n),
            Type::Prim(Prim::Int(n, _) | Prim::Hex(n)) => matches!(n, 1 | 2 | 4 | 8),
            Type::Prim(Prim::Float(n)) => matches!(n, 4 | 8),
            Type::Prim(Prim::Void) | Type::Function => false,
            Type::Counted(t, _) => self.sayable(t),
            _ => true,
        }
    }

    /// `class` is the type as it was called and as it is called here, and `path` leads from there to what is spelled
    /// out in it. `told` has the comments that have been said.
    #[allow(clippy::too_many_arguments)]
    fn body(&mut self, def: &Def, class: (&str, &str), path: &str, base: u32, scope: &mut Names, told: &mut HashSet<(String, u32)>, depth: u32) -> Body {
        let fields = self.fields(&def.name);
        let union = matches!(def.kind, Kind::Union(_));
        let end = base as u64 + def.size as u64;
        let mut parts: Vec<Part> = vec![];
        // What stands at the end and has no length.
        let mut open: Option<Part> = None;
        let mut front = !union && matches!(self.to, To::Cpp | To::Yours) && depth == 0;
        for f in &fields {
            let ty = self.plain(&f.ty, 0);
            let offset = base.saturating_add(f.offset);
            let (size, ..) = self.measure(&ty);
            let known = self.clean(&f.name);
            let title = format!("{}.{}", class.1, if known.is_empty() { format!("+{offset:X}") } else { known.clone() });
            if offset as u64 + size > end {
                self.left_out.push(format!("{title}: It reaches beyond the end of its class"));
                continue;
            }
            let size = size as u32;
            let own = format!("{path}.{}", f.name);
            let mut ask = |of: &str| if told.insert((of.into(), offset)) { (self.notes)(of, offset) } else { None };
            let said = ask(&own).or_else(|| ask(class.0));
            let other = (!known.is_empty() && known != *f.name || known.is_empty() && !f.name.is_empty()).then(|| f.name.to_string());
            let mut note = joined(said.into_iter().chain(other).chain(self.lost(&f.ty)));
            if let Some((first, width)) = f.bits {
                front = false;
                let ty = match &ty {
                    Type::Prim(Prim::Int(..) | Prim::Hex(_) | Prim::Bool(_) | Prim::Char(_)) if self.sayable(&ty) => ty,
                    Type::Named(n) if self.sayable(&ty) && !self.is_record(n) => ty,
                    _ => Type::Prim(Prim::Int(size as u8, false)),
                };
                if !matches!(size, 1 | 2 | 4 | 8) || first as u32 + width as u32 > size * 8 || width == 0 {
                    self.left_out.push(format!("{title}: Its bits are not in a number"));
                    continue;
                }
                let name = scope.take(if known.is_empty() { format!("bits_{offset:X}") } else { known }, &|_| false);
                let bit = Bit { name, first, width, note };
                match parts.last_mut() {
                    Some(Part { offset: o, size: s, what: Is::Bits { bits, .. }, .. }) if (*o, *s) == (offset, size) && !union && bits.last().is_some_and(|b| b.first + b.width <= first) => bits.push(bit),
                    _ => parts.push(Part { offset, size, name: String::new(), note: String::new(), what: Is::Bits { ty, bits: vec![bit] } }),
                }
                continue;
            }
            // Something that is spelled out in here.
            let (of, dims) = element(&ty);
            if let Type::Named(n) = of && spelled_out(n, &f.name) && !self.index.contains_key(n) && self.is_record(n) && depth < 30 && size > 0 && let Some(d) = self.types.get(n).cloned() {
                front = false;
                let far = !known.is_empty() || !dims.is_empty();
                // Members of something without a name are in the room of the class.
                let mut own_room = self.room();
                let name = if far { scope.take(if known.is_empty() { format!("part_{offset:X}") } else { known }, &|_| false) } else { String::new() };
                let body = self.body(&d, class, if f.name.is_empty() { path } else { &own }, offset, if far { &mut own_room } else { scope }, told, depth + 1);
                parts.push(Part { offset, size, name, note, what: Is::Group { body, dims } });
                continue;
            }
            let short = |n: &str| self.clean(n.rsplit("::").next().unwrap_or(n));
            let is_base = front && f.name.is_empty() && matches!(&ty, Type::Named(n) if self.sayable(&ty) && matches!(self.types.get(n).map(|d| &d.kind), Some(Kind::Struct(_))))
                && !self.unended(&ty) && parts.last().is_none_or(|p| p.offset + p.size == offset);
            front &= is_base;
            let bare = match &ty {
                _ if !known.is_empty() => known,
                Type::Named(n) => Some(short(n)).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("part_{offset:X}")),
                _ => format!("field_{offset:X}"),
            };
            let name = if is_base { String::new() } else { scope.take(bare, &|_| false) };
            // Rust has many of these, only to tell its compiler something.
            if size == 0 && matches!(element(&ty).0, Type::Named(n) if self.types.get(n).is_some_and(|d| d.size == 0 && !matches!(d.kind, Kind::Alias(_)))) {
                continue;
            }
            if !self.sayable(&ty) {
                let what = read::name(&f.ty);
                self.left_out.push(format!("{title}: {}", if size == 0 { format!("Nobody knows what is in {what}") } else { format!("{what} cannot be said here, so its bytes are there") }));
                if size > 0 {
                    note = joined([note, what]);
                    parts.push(Part { offset, size, name, note, what: Is::Raw });
                }
                continue;
            }
            let part = Part { offset, size, name, note, what: if is_base { Is::Base(ty) } else { Is::Field(ty) } };
            if size > 0 || matches!(self.to, To::Rust | To::Yours) {
                parts.push(part);
            } else if self.to != To::CSharp && !union && depth == 0 && open.is_none() && !self.held.contains(&def.name) && matches!(&part.what, Is::Field(Type::Array(t, 0)) if self.measure(t).0 > 0) {
                open = Some(part);
            } else {
                self.endless(&title);
            }
        }
        // Nothing can come behind it, and something has to be in front.
        if let Some(o) = &open && (parts.is_empty() || parts.iter().any(|p| p.offset + p.size > o.offset)) {
            self.endless(&format!("{}.{}", class.1, o.name));
            open = None;
        }
        let size = def.size.max(1);
        // Bytes that others have as well can only be said with a union.
        let parts = if union {
            let mut all = lanes(parts, base, self.to);
            if all.iter().all(|p| p.size < size) {
                all.push(Part { offset: base, size, name: String::new(), note: String::new(), what: Is::Pad });
            }
            all
        } else {
            let mut runs: Vec<(u32, Vec<(usize, Part)>)> = vec![];
            let mut sorted: Vec<(usize, Part)> = parts.into_iter().enumerate().collect();
            sorted.sort_by_key(|(i, p)| (p.offset, p.size > 0, *i));
            for (i, p) in sorted {
                let till = p.offset + p.size;
                match runs.last_mut() {
                    Some((end, run)) if p.offset < *end => {
                        *end = till.max(*end);
                        run.push((i, p));
                    }
                    _ => runs.push((till, vec![(i, p)])),
                }
            }
            let together = |mut run: Vec<(usize, Part)>| {
                if run.len() == 1 || self.to == To::CSharp {
                    return run.into_iter().map(|p| p.1).collect::<Vec<_>>();
                }
                run.sort_by_key(|p| p.0);
                // It begins in the class, so nothing is a base any more.
                let run: Vec<Part> = run.into_iter().map(|p| p.1).collect();
                let from = run.iter().map(|p| p.offset).min().unwrap_or(0);
                let till = run.iter().map(|p| p.offset + p.size).max().unwrap_or(0);
                let body = Body { union: true, parts: lanes(run, from, self.to), offset: from, size: till - from, how: LOOSE };
                vec![Part { offset: from, size: till - from, name: String::new(), note: String::new(), what: Is::Group { body, dims: vec![] } }]
            };
            let whole = runs.into_iter().flat_map(|r| together(r.1)).collect();
            filled(whole, base, (base + size).min(open.as_ref().map_or(u32::MAX, |o| o.offset)), self.to)
        };
        let mut body = Body { union, parts, offset: base, size, how: LOOSE };
        // A base that shares its bytes with something is a member like any other.
        let mut later = false;
        for p in &mut body.parts {
            unbased(p, later, scope, self);
            later |= !matches!(p.what, Is::Base(_));
        }
        if let Some(o) = open {
            body.parts.push(o);
            // What is behind its start is there because of the alignment, or the class cannot be said with it.
            if self.solve(&body, def.align).is_none()
                && let Some(o) = body.parts.pop()
            {
                self.endless(&format!("{}.{}", class.1, o.name));
                body.parts = filled(body.parts, base, base + size, self.to);
            }
        }
        body
    }

    fn endless(&mut self, title: &str) {
        self.left_out.push(format!("{title}: It has no length, and nothing here can say where it ends"));
    }

    // ---- packing

    /// Size and alignment as a compiler finds them with this packing. `None` if something would lie elsewhere.
    fn lay(&self, body: &Body, pack: Option<u32>) -> Option<(u64, u32)> {
        let lowered = |align: u32, firm: u32| pack.map_or(align, |p| align.min(p.max(firm)));
        let (mut at, mut align, mut end) = (0u64, 1u32, 0u64);
        for p in &body.parts {
            let (size, own) = match &p.what {
                Is::Field(t) | Is::Base(t) => {
                    let (size, a, firm) = self.measure(t);
                    if self.to == To::Rust && pack.is_some() && self.firm(t) {
                        return None;
                    }
                    (size, lowered(a, if self.to == To::Rust { 1 } else { firm }))
                }
                Is::Bits { .. } => (p.size as u64, lowered(p.size, 1)),
                Is::Pad | Is::Raw => (p.size as u64, 1),
                Is::Group { body, .. } if self.to == To::Rust => {
                    if pack.is_some() && body.how.firm > 1 {
                        return None;
                    }
                    (p.size as u64, lowered(body.how.got, 1))
                }
                Is::Group { body, .. } => (p.size as u64, self.lay(body, pack).filter(|l| l.0 == body.size as u64)?.1),
            };
            let there = round(if body.union { 0 } else { at }, own);
            if there != (p.offset - body.offset) as u64 {
                return None;
            }
            at = there + size;
            end = end.max(at);
            align = align.max(own);
        }
        Some((round(end, align), align))
    }

    fn firm(&self, ty: &Type) -> bool {
        self.measure(ty).2 > 1
    }

    /// Whether the compiler of Microsoft fills the end of a base with what comes next. It does where the size of that
    /// comes from an alignment written on it, or from one that its own packing does not lower.
    fn unended(&self, ty: &Type) -> bool {
        matches!(ty, Type::Named(n) if matches!(self.index.get(n).map(|&i| &self.shapes[i].what), Some(Form::Record(b)) if b.how.align.is_some() || b.how.pack.is_some_and(|p| p < b.how.firm)))
    }

    /// The alignment that anything in here asks for.
    fn asked(&self, body: &Body) -> u32 {
        let of = |p: &Part| match &p.what {
            Is::Field(t) | Is::Base(t) => self.measure(t).2,
            Is::Group { body, .. } => self.asked(body).max(body.how.firm),
            _ => 1,
        };
        body.parts.iter().map(of).max().unwrap_or(1)
    }

    /// The least that has to be asked for. `want` is the alignment it should have, 0 if nobody cares.
    fn solve(&self, body: &Body, want: u32) -> Option<How> {
        if self.to == To::CSharp {
            return Some(TIGHT);
        }
        let inside = self.asked(body);
        let want = if want.is_power_of_two() && body.size.is_multiple_of(want) { want } else { 0 };
        [None, Some(4), Some(2), Some(1)].into_iter().find_map(|pack| {
            let (_, got) = self.lay(body, pack).filter(|l| l.0 == body.size as u64 && (want == 0 || l.1 <= want))?;
            // Rust has either the one or the other.
            let align = Some(want).filter(|w| *w > got && !(self.to == To::Rust && pack.is_some()));
            Some(How { pack, align, got: align.unwrap_or(got), firm: inside.max(align.unwrap_or(1)) })
        })
    }

    /// Work out how it is packed. What stands in the way becomes bytes.
    fn settle(&mut self, body: &mut Body, class: &str, want: u32) {
        // What is spelled out in here becomes a class of its own there.
        for p in &mut body.parts {
            if let Is::Group { body, .. } = &mut p.what && self.to == To::Rust {
                self.settle(body, class, 0);
            }
        }
        if self.solve(body, want).is_none() {
            let mut all = vec![];
            self.loosen(body, &mut all);
            for name in all {
                self.left_out.push(format!("{class}.{name}: Its type asks for an alignment that it does not have here, so its bytes are there"));
            }
        }
        body.how = self.solve(body, want).unwrap_or(TIGHT);
        if self.to == To::Yours && !self.all_bytes && body.how.pack.is_none() {
            self.thin(body, want);
        }
    }

    fn loosen(&self, body: &mut Body, all: &mut Vec<String>) {
        for p in &mut body.parts {
            let stiff = match &mut p.what {
                Is::Field(t) => self.firm(t),
                Is::Group { body, .. } if self.to == To::Rust => body.how.firm > 1,
                Is::Group { body, .. } => {
                    self.loosen(body, all);
                    false
                }
                _ => false,
            };
            if stiff && p.size > 0 {
                if p.name.is_empty() {
                    p.name = format!("part_{:X}", p.offset);
                }
                all.push(p.name.clone());
                p.what = Is::Raw;
            }
        }
    }

    /// Take away bytes that alignment alone leaves free.
    fn thin(&self, body: &mut Body, want: u32) {
        for i in (0..body.parts.len()).rev().filter(|_| !body.union) {
            if matches!(body.parts[i].what, Is::Pad) && body.parts.len() > 1 {
                let pad = body.parts.remove(i);
                let same = |h: How| (h.pack, h.align, h.got) == (body.how.pack, body.how.align, body.how.got);
                if !self.solve(body, want).is_some_and(same) {
                    body.parts.insert(i, pad);
                }
            }
        }
    }

    // ---- C and C++

    fn prim(&self, p: Prim) -> String {
        let int = |n: u8, signed: bool| format!("{}int{}_t", if signed { "" } else { "u" }, n as u32 * 8);
        match p {
            _ if self.to == To::Yours => read::name(&Type::Prim(p)),
            Prim::Int(n, signed) => int(n, signed),
            Prim::Hex(n) => int(n, false),
            Prim::Bool(1) => "bool".into(),
            Prim::Bool(n) => int(n, true),
            Prim::Float(4) => "float".into(),
            Prim::Float(_) => "double".into(),
            Prim::Char(1) => "char".into(),
            Prim::Char(4) => "char32_t".into(),
            Prim::Char(_) => "wchar_t".into(),
            Prim::Guid => "GUID".into(),
            Prim::FileTime => int(8, false),
            Prim::UnixTime(n) => int(n, true),
            Prim::Rva | Prim::FileOffset => int(4, false),
            Prim::Void => "void".into(),
        }
    }

    /// The name of a type in a class whose members are called `scope`.
    fn said(&self, name: &Arc<str>, scope: &HashSet<String>) -> String {
        let given = self.called.get(name).filter(|_| !self.there(name)).map_or_else(|| name.to_string(), String::clone);
        // Behind a member of the same name the bare one means that.
        if self.to == To::Cpp && scope.contains(&given) {
            let word = match self.types.get(name).map(|d| &d.kind) {
                Some(Kind::Union(_)) => "union",
                Some(Kind::Enum { .. }) => "enum",
                _ => "struct",
            };
            return format!("{word} {given}");
        }
        given
    }

    /// A type around a name, as C has it.
    fn c(&self, ty: &Type, inner: String, scope: &HashSet<String>) -> String {
        let brackets = |inner: String, n: String| if inner.starts_with('*') { format!("({inner})[{n}]") } else { format!("{inner}[{n}]") };
        let base = match ty {
            Type::Array(t, n) => return self.c(t, brackets(inner, if *n == 0 { String::new() } else { n.to_string() }), scope),
            Type::Counted(t, rule) => return self.c(t, brackets(inner, rule.to_string()), scope),
            Type::Pointer(t) => return self.c(t, format!("*{inner}"), scope),
            Type::Function => return format!("void ({inner})(void)"),
            Type::Named(n) => self.said(n, scope),
            Type::Prim(p) => self.prim(*p),
            Type::Offset(a, n, t) => read::name(&Type::Offset(*a, *n, Box::new(self.renamed(t)))),
            Type::List(owner, field) => read::name(&Type::List(self.called.get(owner).map_or_else(|| owner.clone(), |n| n.as_str().into()), field.clone())),
        };
        if inner.is_empty() { base } else { format!("{base} {inner}") }
    }

    fn renamed(&self, ty: &Type) -> Type {
        match ty {
            Type::Named(n) => Type::Named(self.said(n, &HashSet::new()).into()),
            Type::Pointer(t) => Type::Pointer(Box::new(self.renamed(t))),
            Type::Array(t, n) => Type::Array(Box::new(self.renamed(t)), *n),
            Type::Counted(t, rule) => Type::Counted(Box::new(self.renamed(t)), rule.clone()),
            Type::Offset(a, n, t) => Type::Offset(*a, *n, Box::new(self.renamed(t))),
            t => t.clone(),
        }
    }

    /// The members between two braces.
    fn members(&self, body: &Body, room: usize, scope: &HashSet<String>, out: &mut String) {
        let tab = "    ".repeat(room);
        let byte = if self.to == To::Yours { "BYTE" } else { "uint8_t" };
        let mut before = 0;
        for p in &body.parts {
            let unit = std::mem::take(&mut before);
            let note = behind(&p.note);
            _ = match &p.what {
                Is::Base(_) => Ok(()),
                Is::Field(t) => writeln!(out, "{tab}{};{note}", self.c(t, p.name.clone(), scope)),
                Is::Pad | Is::Raw => writeln!(out, "{tab}{byte} {}[{}];{note}", p.name, number(p.size as u64)),
                Is::Bits { ty, bits } => {
                    let ty = self.c(ty, String::new(), scope);
                    // Or they would go on in the number before.
                    if unit == p.size && !body.union {
                        _ = writeln!(out, "{tab}{ty} : 0;");
                    }
                    let mut at = 0;
                    for b in bits {
                        if b.first > at {
                            _ = writeln!(out, "{tab}{ty} : {};", b.first - at);
                        }
                        _ = writeln!(out, "{tab}{ty} {} : {};{}", b.name, b.width, behind(&b.note));
                        at = b.first + b.width;
                    }
                    before = p.size;
                    Ok(())
                }
                Is::Group { body, dims } => {
                    _ = writeln!(out, "{tab}{} {{", if body.union { "union" } else { "struct" });
                    // Those of what is around it hide a type in here as well.
                    let all = if p.name.is_empty() { None } else { Some(scope.union(&named(body)).cloned().collect()) };
                    self.members(body, room + 1, all.as_ref().unwrap_or(scope), out);
                    let dims: String = dims.iter().map(|n| format!("[{n}]")).collect();
                    writeln!(out, "{tab}}}{}{}{dims};{note}", if p.name.is_empty() { "" } else { " " }, p.name)
                }
            };
        }
    }

    /// The comment above a type that is called otherwise.
    fn above(&self, s: &Shape, out: &mut String) {
        if *s.was != *s.name {
            _ = writeln!(out, "// {}", line(&s.was));
        }
    }

    /// A type in C or C++.
    fn declare(&self, i: usize, out: &mut String) {
        let s = &self.shapes[i];
        self.above(s, out);
        let yours = self.to == To::Yours;
        let body = match &s.what {
            Form::Record(b) => b,
            Form::Enum { flags, signed, values } => return self.c_enum(s, *flags, *signed, values, out),
        };
        if let Some(n) = body.how.pack {
            _ = writeln!(out, "#pragma pack(push, {n})");
        }
        let word = if body.union { "union" } else { "struct" };
        let align = body.how.align.map_or(String::new(), |n| if self.to == To::Cpp { format!("alignas({n}) ") } else { format!("__declspec(align({n})) ") });
        let bases: Vec<String> = body.parts.iter().filter_map(|p| if let Is::Base(Type::Named(n)) = &p.what { Some(self.said(n, &HashSet::new())) } else { None }).collect();
        let typedef = yours && bases.is_empty();
        let from = if bases.is_empty() { String::new() } else { format!(" : {}", bases.join(", ")) };
        _ = writeln!(out, "{}{word} {align}{}{from} {{", if typedef { "typedef " } else { "" }, s.name);
        self.members(body, 1, &named(body), out);
        _ = writeln!(out, "}}{};", if typedef { format!(" {}", s.name) } else { String::new() });
        if body.how.pack.is_some() {
            out.push_str("#pragma pack(pop)\n");
        }
    }

    fn c_enum(&self, s: &Shape, flags: bool, signed: bool, values: &[Constant], out: &mut String) {
        let bits = s.size * 8;
        let under = format!("{}int{bits}_t", if signed { "" } else { "u" });
        // A number of C is an `int`.
        let signed = signed || self.to == To::C && s.size == 4;
        let value = |v: u64| match (((v << (64 - bits)) as i64) >> (64 - bits), signed) {
            // Without its sign the number itself is too large.
            (i, true) if i < 0 && i.unsigned_abs() == 1 << (bits - 1) => format!("({} - 1)", i + 1),
            (i, true) if i < 0 => i.to_string(),
            _ => number(v),
        };
        let fits = s.size <= 4;
        match self.to {
            To::C if s.size == 4 && !values.is_empty() => _ = writeln!(out, "typedef enum {} {{", s.name),
            To::C => {
                _ = writeln!(out, "typedef {under} {};", s.name);
                if !fits {
                    // It has no enums of this size, and a `#define` would mean every member of that name too.
                    values.iter().for_each(|c| _ = writeln!(out, "static const {under} {} = {};{}", c.name, value(c.value), behind(&c.was)));
                }
                if !fits || values.is_empty() {
                    return;
                }
                out.push_str("enum {\n");
            }
            To::Cpp => _ = writeln!(out, "enum class {} : {under} {{", s.name),
            _ => _ = writeln!(out, "enum {}{} : {under} {{", if flags { "__bitmask " } else { "" }, s.name),
        }
        values.iter().for_each(|c| _ = writeln!(out, "    {} = {},{}", c.name, value(c.value), behind(&c.was)));
        _ = if self.to == To::C && s.size == 4 { writeln!(out, "}} {};", s.name) } else { writeln!(out, "}};") };
    }

    // ---- whole files

    fn file(&mut self) -> String {
        match self.to {
            To::Rust => self.rust(),
            To::CSharp => self.csharp(),
            _ => self.header(),
        }
    }

    /// Whether anything in the text has such a type in it.
    fn has(&self, what: fn(&Prim) -> bool) -> bool {
        fn ty(t: &Type, what: fn(&Prim) -> bool) -> bool {
            match t {
                Type::Prim(p) => what(p),
                Type::Pointer(t) | Type::Array(t, _) | Type::Counted(t, _) => ty(t, what),
                _ => false,
            }
        }
        fn go(b: &Body, what: fn(&Prim) -> bool) -> bool {
            b.parts.iter().any(|p| match &p.what {
                Is::Field(t) | Is::Bits { ty: t, .. } => ty(t, what),
                Is::Group { body, .. } => go(body, what),
                _ => false,
            })
        }
        self.shapes.iter().any(|s| matches!(&s.what, Form::Record(b) if go(b, what)))
    }

    fn header(&self) -> String {
        let c = self.to == To::C;
        let bits = self.ptr() * 8;
        let mut out = format!("// Classes of a {bits}-bit program, written by hexed\n#pragma once\n");
        if c {
            out.push_str("#include <assert.h>\n#include <stdbool.h>\n");
        }
        out.push_str("#include <stddef.h>\n#include <stdint.h>\n");
        if c && self.has(|p| *p == Prim::Char(4)) {
            out.push_str("#include <uchar.h>\n");
        }
        if self.has(|p| *p == Prim::Guid) {
            // As the headers of Windows ask for it, so that both can be there.
            out.push_str("\n#ifndef GUID_DEFINED\n#define GUID_DEFINED\ntypedef struct _GUID {\n    uint32_t Data1;\n    uint16_t Data2;\n    uint16_t Data3;\n    uint8_t Data4[8];\n} GUID;\n#endif\n");
        }
        out.push('\n');
        let word = |n: &str| if matches!(self.types.get(n), Some(Def { kind: Kind::Union(_), .. })) { "union" } else { "struct" };
        let records: Vec<&Arc<str>> = self.shapes.iter().filter(|s| matches!(s.what, Form::Record(_))).map(|s| &s.was).collect();
        let first: Vec<&Arc<str>> = if c { records.iter().copied().chain(self.far.iter().filter(|n| !records.contains(n))).collect() } else { self.far.iter().collect() };
        for n in &first {
            let given = &self.called[*n];
            let was = if ***n == **given || records.contains(n) { String::new() } else { format!(" // {}", line(n)) };
            _ = if c { writeln!(out, "typedef {} {given} {given};{was}", word(n)) } else { writeln!(out, "{} {given};{was}", word(n)) };
        }
        if !first.is_empty() {
            out.push('\n');
        }
        for i in 0..self.shapes.len() {
            self.declare(i, &mut out);
            out.push('\n');
        }
        fn places(b: &Body, path: &str, out: &mut Vec<(String, u32)>) {
            for p in &b.parts {
                let own = format!("{path}{}", p.name);
                match &p.what {
                    Is::Group { body, dims } if dims.is_empty() => {
                        if !p.name.is_empty() {
                            out.push((own.clone(), p.offset));
                        }
                        places(body, &if p.name.is_empty() { path.into() } else { own + "." }, out);
                    }
                    Is::Field(_) | Is::Raw | Is::Group { .. } => out.push((own, p.offset)),
                    _ => {}
                }
            }
        }
        out.push_str("// The compiler has to see it the same way\n");
        _ = writeln!(out, "static_assert(sizeof(void *) == {}, \"These classes are for {bits}-bit programs\");", bits / 8);
        for s in &self.shapes {
            _ = writeln!(out, "static_assert(sizeof({}) == {}, \"{0}\");", s.name, number(s.size as u64));
            if let Form::Record(b) = &s.what {
                let mut all = vec![];
                places(b, "", &mut all);
                all.iter().for_each(|(n, at)| _ = writeln!(out, "static_assert(offsetof({}, {n}) == {}, \"{0}.{n}\");", s.name, number(*at as u64)));
            }
        }
        out
    }

    // ---- Rust

    fn rust_type(&self, ty: &Type) -> String {
        match ty {
            Type::Array(t, n) => format!("[{}; {n}]", self.rust_type(t)),
            Type::Pointer(t) if **t == Type::Function => "Option<unsafe extern \"C\" fn()>".into(),
            Type::Pointer(t) => format!("*mut {}", self.rust_type(t)),
            Type::Named(n) => self.said(n, &HashSet::new()),
            Type::Prim(p) => match *p {
                Prim::Int(n, true) | Prim::UnixTime(n) | Prim::Bool(n @ 2..) => format!("i{}", n as u32 * 8),
                Prim::Float(n) => format!("f{}", n as u32 * 8),
                Prim::Guid => "GUID".into(),
                Prim::Void => "::core::ffi::c_void".into(),
                p => format!("u{}", p.size() as u32 * 8),
            },
            _ => "::core::ffi::c_void".into(),
        }
    }

    fn rust(&mut self) -> String {
        let bits = self.ptr() * 8;
        let mut out = format!("// Classes of a {bits}-bit program, written by hexed\n#![allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]\n\n");
        if self.has(|p| *p == Prim::Guid) {
            out.push_str("#[repr(C)]\n#[derive(Clone, Copy)]\npub struct GUID {\n    pub data1: u32,\n    pub data2: u16,\n    pub data3: u16,\n    pub data4: [u8; 8],\n}\n\n");
        }
        for n in self.far.iter().filter(|n| !self.index.contains_key(*n)) {
            let given = &self.called[n];
            if **n != **given {
                _ = writeln!(out, "// {}", line(n));
            }
            _ = writeln!(out, "#[repr(C)]\npub struct {given} {{\n    _unknown: [u8; 0],\n}}\n");
        }
        let mut checks = String::new();
        for s in std::mem::take(&mut self.shapes) {
            self.above(&s, &mut out);
            match &s.what {
                Form::Record(b) => self.rust_record(&s.name, b, &mut out, &mut checks),
                Form::Enum { signed, values, .. } => {
                    let under = format!("{}{}", if *signed { "i" } else { "u" }, s.size * 8);
                    _ = writeln!(out, "#[repr(transparent)]\n#[derive(Clone, Copy, PartialEq, Eq)]\npub struct {}(pub {under});\n\nimpl {0} {{", s.name);
                    for c in values {
                        let wide = 64 - s.size * 8;
                        let v = if *signed { (((c.value << wide) as i64) >> wide).to_string() } else { number(c.value) };
                        _ = writeln!(out, "    pub const {}: Self = Self({v});{}", c.name, behind(&c.was));
                    }
                    out.push_str("}\n\n");
                    _ = writeln!(checks, "const _: () = assert!(size_of::<{}>() == {});", s.name, s.size);
                }
            }
            self.shapes.push(s);
        }
        _ = writeln!(out, "// The compiler has to see it the same way\nconst _: () = assert!(size_of::<*const u8>() == {}, \"These classes are for {bits}-bit programs\");", bits / 8);
        out + &checks
    }

    fn rust_record(&mut self, name: &str, body: &Body, out: &mut String, checks: &mut String) {
        let mut text = String::new();
        let how = match (body.how.pack, body.how.align) {
            (Some(1), _) => ", packed".into(),
            (Some(n), _) => format!(", packed({n})"),
            (_, Some(n)) => format!(", align({n})"),
            _ => String::new(),
        };
        _ = writeln!(text, "#[repr(C{how})]\n#[derive(Clone, Copy)]\npub {} {name} {{", if body.union { "union" } else { "struct" });
        _ = writeln!(checks, "const _: () = assert!(size_of::<{name}>() == {});", number(body.size as u64));
        let mut own = Names { used: named(body), ..Default::default() };
        for p in &body.parts {
            let mut note = p.note.clone();
            let mut called = p.name.clone();
            let ty = match &p.what {
                Is::Field(t) | Is::Base(t) => self.rust_type(t),
                Is::Pad | Is::Raw => format!("[u8; {}]", number(p.size as u64)),
                Is::Bits { bits, .. } => {
                    called = self.unit(name, p, bits, &mut own, &mut note);
                    format!("u{}", p.size * 8)
                }
                Is::Group { body: inner, dims } => {
                    if called.is_empty() {
                        called = own.take(format!("part_{:X}", p.offset), &|_| false);
                    }
                    // Nothing can be spelled out in here, so it gets a name of its own.
                    let title = self.names.take(format!("{name}_{}", called.trim_end_matches('_')), &|n| listed(SPOKEN, n));
                    self.rust_record(&title, inner, out, checks);
                    dims.iter().rev().fold(title, |t, n| format!("[{t}; {n}]"))
                }
            };
            _ = writeln!(text, "    pub {called}: {ty},{}", behind(&note));
            if !matches!(p.what, Is::Pad) {
                _ = writeln!(checks, "const _: () = assert!(::core::mem::offset_of!({name}, {called}) == {});", number((p.offset - body.offset) as u64));
            }
        }
        out.push_str(&text);
        out.push_str("}\n\n");
    }

    /// The number that a few bits are in, for languages that have no such fields.
    fn unit(&mut self, class: &str, p: &Part, bits: &[Bit], own: &mut Names, note: &mut String) -> String {
        let name = if let [b] = bits { b.name.clone() } else { own.take(format!("bits_{:X}", p.offset), &|_| false) };
        let all = bits.iter().map(|b| if b.width == 1 { format!("{} is bit {}", b.name, b.first) } else { format!("{} is bits {} to {}", b.name, b.first, b.first + b.width - 1) });
        let all = all.collect::<Vec<_>>().join(", ");
        self.left_out.push(format!("{class}.{name}: There are no fields of bits here. {all}"));
        let notes = bits.iter().filter(|b| !b.note.is_empty()).map(|b| if bits.len() > 1 { format!("{}: {}", b.name, b.note) } else { b.note.clone() });
        *note = joined([all, std::mem::take(note)].into_iter().chain(notes));
        name
    }

    // ---- C#

    fn csharp(&mut self) -> String {
        let bits = self.ptr() * 8;
        let mut out = format!("// Classes of a {bits}-bit program, written by hexed. Build for {}\nusing System;\nusing System.Runtime.InteropServices;\n\n", if bits == 64 { "x64" } else { "x86" });
        for s in std::mem::take(&mut self.shapes) {
            self.above(&s, &mut out);
            match &s.what {
                Form::Record(b) => self.csharp_record(&s.name, b, &mut out),
                Form::Enum { flags, signed, values } => {
                    let wide = 64 - s.size * 8;
                    _ = writeln!(out, "{}public enum {} : {}\n{{", if *flags { "[Flags]\n" } else { "" }, s.name, whole(s.size as u8, *signed));
                    for c in values {
                        _ = writeln!(out, "    {} = {},{}", c.name, if *signed { (((c.value << wide) as i64) >> wide).to_string() } else { number(c.value) }, behind(&c.was));
                    }
                    out.push_str("}\n\n");
                }
            }
            self.shapes.push(s);
        }
        out.truncate(out.trim_end().len());
        out.push('\n');
        out
    }

    fn csharp_type(&self, ty: &Type) -> String {
        match ty {
            Type::Pointer(t) => match &**t {
                Type::Function => "void*".into(),
                Type::Named(n) if !self.called.contains_key(n) || self.far.contains(n) && !self.known(n) => "void*".into(),
                t => format!("{}*", self.csharp_type(t)),
            },
            Type::Array(t, _) => self.csharp_type(t),
            Type::Named(n) => self.said(n, &HashSet::new()),
            Type::Prim(p) => match *p {
                Prim::Int(n, true) | Prim::UnixTime(n) | Prim::Bool(n @ 2..) => whole(n, true).into(),
                Prim::Bool(_) => "bool".into(),
                Prim::Float(4) => "float".into(),
                Prim::Float(_) => "double".into(),
                Prim::Char(2) => "char".into(),
                Prim::Guid => "Guid".into(),
                Prim::Void => "void".into(),
                p => whole(p.size(), false).into(),
            },
            _ => "void".into(),
        }
    }

    /// Whether a type will be in the text. While that is written, the list of them is away.
    fn known(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    fn csharp_record(&mut self, name: &str, body: &Body, out: &mut String) {
        let mut text = String::new();
        _ = writeln!(text, "[StructLayout(LayoutKind.Explicit, Size = {}, Pack = 1, CharSet = CharSet.Unicode)]\npublic unsafe struct {name}\n{{", number(body.size as u64));
        let mut own = Names { used: named(body), ..Default::default() };
        own.used.insert(name.into());
        self.csharp_fields(name, body, body.offset, &mut own, out, &mut text);
        out.push_str(&text);
        out.push_str("}\n\n");
    }

    fn csharp_fields(&mut self, class: &str, body: &Body, base: u32, own: &mut Names, out: &mut String, text: &mut String) {
        for p in &body.parts {
            let mut note = p.note.clone();
            let mut name = p.name.clone();
            let field = match &p.what {
                // It has offsets, so nothing has to be there for them.
                Is::Pad => continue,
                // Members may share their bytes, so they can be in the class itself.
                Is::Group { body, dims } if name.is_empty() && dims.is_empty() => {
                    if !note.is_empty() {
                        _ = writeln!(text, "    // {note}");
                    }
                    self.csharp_fields(class, body, base, own, out, text);
                    continue;
                }
                Is::Raw => format!("fixed byte {name}[{}]", number(p.size as u64)),
                Is::Bits { bits, .. } => {
                    name = self.unit(class, p, bits, own, &mut note);
                    format!("{} {name}", whole(p.size as u8, false))
                }
                Is::Group { body, dims } => {
                    let title = self.names.take(format!("{class}_{}", name.trim_end_matches('_')), &|n| listed(SPOKEN, n));
                    self.csharp_record(&title, body, out);
                    if dims.is_empty() { format!("{title} {name}") } else { self.many(class, &name, &title, dims, p.size, &mut note) }
                }
                Is::Field(t) | Is::Base(t) => {
                    let (of, dims) = element(t);
                    let one = self.csharp_type(of);
                    let count: u64 = dims.iter().map(|n| *n as u64).product();
                    if let Type::Pointer(to) = of && let Type::Named(n) = element(to).0 && one == "void*" {
                        note = joined([note, format!("{} *", line(n))]);
                    }
                    match of {
                        _ if dims.is_empty() => format!("{}{one} {name}", if one == "bool" { "[MarshalAs(UnmanagedType.U1)] " } else { "" }),
                        Type::Pointer(_) => {
                            note = joined([note, format!("{one}{}", dims.iter().map(|n| format!("[{n}]")).collect::<String>())]);
                            format!("fixed {} {name}[{count}]", whole(self.ptr() as u8, false))
                        }
                        Type::Prim(Prim::Guid) => self.many(class, &name, &one, &dims, p.size, &mut note),
                        Type::Named(n) if self.is_record(n) => self.many(class, &name, &one, &dims, p.size, &mut note),
                        of => {
                            let unit = match of {
                                Type::Named(_) => {
                                    note = joined([note, one]);
                                    whole((p.size as u64 / count.max(1)) as u8, false).into()
                                }
                                Type::Prim(Prim::Bool(1)) => "byte".into(),
                                _ => one,
                            };
                            if dims.len() > 1 {
                                note = joined([note, format!("{unit}{}", dims.iter().map(|n| format!("[{n}]")).collect::<String>())]);
                            }
                            format!("fixed {unit} {name}[{count}]")
                        }
                    }
                }
            };
            let (before, field) = field.split_once("] ").filter(|_| field.starts_with('[')).map_or((String::new(), field.as_str()), |(a, f)| (format!("{a}] "), f));
            _ = writeln!(text, "    [FieldOffset({})] {before}public {field};{}", number((p.offset - base) as u64), behind(&note));
        }
    }

    /// Several classes in a row, which C# has only as bytes.
    fn many(&mut self, class: &str, name: &str, of: &str, dims: &[u32], size: u32, note: &mut String) -> String {
        let of = format!("{of}{}", dims.iter().map(|n| format!("[{n}]")).collect::<String>());
        self.left_out.push(format!("{class}.{name}: C# has no {of} inside a class, so its bytes are there"));
        *note = joined([of, std::mem::take(note)]);
        format!("fixed byte {name}[{}]", number(size as u64))
    }
}

const LOOSE: How = How { pack: None, align: None, got: 1, firm: 1 };
const TIGHT: How = How { pack: Some(1), align: None, got: 1, firm: 1 };

/// A number of C#.
fn whole(size: u8, signed: bool) -> &'static str {
    match (size, signed) {
        (1, true) => "sbyte",
        (1, false) => "byte",
        (2, true) => "short",
        (2, false) => "ushort",
        (4, true) => "int",
        (4, false) => "uint",
        (_, true) => "long",
        (_, false) => "ulong",
    }
}

/// Every name of a member, with those of parts without one.
fn named(body: &Body) -> HashSet<String> {
    let mut out = HashSet::new();
    for p in &body.parts {
        match &p.what {
            Is::Group { body, .. } if p.name.is_empty() => out.extend(named(body)),
            Is::Bits { bits, .. } => out.extend(bits.iter().map(|b| b.name.clone())),
            _ => _ = out.insert(p.name.clone()),
        }
    }
    out
}

/// Give the bytes that nothing speaks of a name by their place.
fn pads(body: &mut Body, scope: &mut Names, word: &str) {
    let base = body.offset;
    fn go(body: &mut Body, base: u32, scope: &mut Names, word: &str) {
        for p in &mut body.parts {
            match &mut p.what {
                Is::Pad => p.name = scope.take(format!("{word}_{:X}", p.offset - base), &|_| false),
                Is::Group { body, .. } if p.name.is_empty() => go(body, base, scope, word),
                Is::Group { body, .. } => {
                    let mut own = Names { used: named(body), ..Default::default() };
                    pads(body, &mut own, word);
                }
                _ => {}
            }
        }
    }
    go(body, base, scope, word);
}

/// Parts in the order of their bytes, with everything between them.
fn filled(parts: Vec<Part>, from: u32, till: u32, to: To) -> Vec<Part> {
    let mut out: Vec<Part> = vec![];
    let mut at = from;
    let pad = |offset: u32, size: u32| Part { offset, size, name: String::new(), note: String::new(), what: Is::Pad };
    for p in parts {
        if p.offset > at && to != To::CSharp {
            out.push(pad(at, p.offset - at));
        }
        at = at.max(p.offset + p.size);
        out.push(p);
    }
    if till > at && to != To::CSharp {
        out.push(pad(at, till - at));
    }
    out
}

/// What shares its bytes, put so that nothing in one part does. Members come in the order in which they were
/// declared, so what follows without going back belongs together.
fn lanes(parts: Vec<Part>, from: u32, to: To) -> Vec<Part> {
    if to == To::CSharp {
        return parts;
    }
    let mut lanes: Vec<(u32, Vec<Part>)> = vec![];
    for p in parts {
        let till = p.offset + p.size;
        match lanes.last_mut() {
            Some((end, lane)) if p.offset >= *end && p.offset > from => {
                *end = till;
                lane.push(p);
            }
            _ => lanes.push((till, vec![p])),
        }
    }
    let one = |(till, mut lane): (u32, Vec<Part>)| {
        let alone = |p: &Part| p.offset == from && !matches!(&p.what, Is::Bits { bits, .. } if to != To::Rust && (bits.len() > 1 || bits[0].first > 0));
        if lane.len() == 1 && alone(&lane[0]) {
            return lane.remove(0);
        }
        let body = Body { union: false, parts: filled(lane, from, till, to), offset: from, size: till - from, how: LOOSE };
        Part { offset: from, size: till - from, name: String::new(), note: String::new(), what: Is::Group { body, dims: vec![] } }
    };
    lanes.into_iter().map(one).collect()
}

/// Make members of the bases that are none here: in a union, or behind something else.
fn unbased(p: &mut Part, later: bool, scope: &mut Names, w: &Writer) {
    fn go(p: &mut Part, scope: &mut Names, w: &Writer) {
        match &mut p.what {
            Is::Base(ty) => {
                let name = if let Type::Named(n) = &*ty { w.clean(n.rsplit("::").next().unwrap_or(n)) } else { String::new() };
                p.name = scope.take(if name.is_empty() { format!("part_{:X}", p.offset) } else { name }, &|_| false);
                p.what = Is::Field(ty.clone());
            }
            Is::Group { body, .. } => body.parts.iter_mut().for_each(|p| go(p, scope, w)),
            _ => {}
        }
    }
    if later || matches!(p.what, Is::Group { .. }) {
        go(p, scope, w);
    }
}
