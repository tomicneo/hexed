//! Definitions of types as texts, with the place of each field.
use super::{
    FileId, Lines,
    declare::{self, Declaration, members},
    find::{Place, Roots, find},
    headers::Headers,
    text::{From, Language, Span, Text},
};
use crate::re::types::{Def, Field, Kind, Prim, Type, Types, parse, read};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    ops::Range,
    sync::Arc,
};

/// A field that stands in a text.
#[derive(Clone, PartialEq, Debug)]
pub struct Member {
    /// As in `read::place`, but without indices: `Misc.VirtualSize`.
    pub path: String,
    pub at: Span,
    pub offset: u32,
    pub ty: Type,
    /// In bytes, 0 for an array without a size.
    pub size: u32,
    /// First bit and width.
    pub bits: Option<(u8, u8)>,
}

/// A definition in a text, and where each of its fields stands.
#[derive(Clone)]
pub struct Definition {
    pub text: Arc<Text>,
    /// The name that the text calls it by, and where.
    pub name: String,
    pub at: Span,
    pub lines: Range<u32>,
    pub size: u32,
    pub fields: Vec<Member>,
    /// Names in branches of `#if` that do not apply to this program.
    pub idle: Vec<Span>,
}

impl Definition {
    /// The text for a place inside an instance: the path that `read::place` gives, such as
    /// `u.Entries[3].Size`, and the offset. If the last parts of it are defined elsewhere, the field
    /// that leads there. A header can have other names for the same places, so then the offset decides.
    pub fn field(&self, path: &str, offset: u32) -> Option<&Member> {
        let mut want = String::new();
        let mut depth = 0;
        for c in path.chars() {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                c if depth == 0 => want.push(c),
                _ => {}
            }
        }
        let holds = |f: &&Member| (f.offset..f.offset + f.size.max(1)).contains(&offset);
        while !want.is_empty() {
            // Later elements of an array lie behind the field that the text has for all of them.
            if let Some(f) = self.fields.iter().find(|f| f.path == want).filter(|f| path.contains('[') || holds(f)) {
                return Some(f);
            }
            want.truncate(want.rfind('.').unwrap_or(0));
        }
        self.fields.iter().filter(holds).min_by_key(|f| f.size)
    }

    /// The field whose name is under a byte column.
    pub fn under(&self, line: u32, col: u32) -> Option<&Member> {
        self.on(line).find(|f| f.at.cols.contains(&col))
    }

    /// The fields that stand on a line, in order.
    pub fn on(&self, line: u32) -> impl Iterator<Item = &Member> {
        self.fields.iter().filter(move |f| f.at.line == line)
    }
}

/// The best text for a type, and hexed's own if there is no other. `project` is what the user wrote,
/// `lines` the PDB of the program. Reads files, so it is asked in a background job and kept.
pub fn definition(types: &Types, name: &str, project: &str, lines: Option<&Lines>, roots: &Roots, headers: &Headers) -> Option<Definition> {
    let own = settle(types, name)?;
    let told = lines.and_then(|l| l.definition(&own.name).or_else(|| l.definition(name)));
    let in_pdb = || {
        let lines = lines?;
        match told {
            Some((file, line)) => in_file(types, name, &found(lines, file, roots)?, line),
            None => enumeration(types, own, lines, roots),
        }
    };
    let header = || {
        let path = lines.zip(told).map(|(l, (file, _))| l.files()[file as usize].as_str());
        headers.search(types, name, path).ok()
    };
    in_project(types, name, project).or_else(in_pdb).or_else(header).or_else(|| written(types, name))
}

fn found(lines: &Lines, file: FileId, roots: &Roots) -> Option<Arc<Text>> {
    match find(&lines.source(file), roots) {
        Place::Right(text) | Place::Changed(text) => Some(text),
        _ => None,
    }
}

/// PDBs do not say where an `enum` is. It is looked for where the class around it is, or what else is
/// in its namespace.
fn enumeration(types: &Types, def: &Def, lines: &Lines, roots: &Roots) -> Option<Definition> {
    let Kind::Enum { values, .. } = &def.kind else { return None };
    let (scope, short) = split(&def.name);
    let mut places: Vec<(FileId, u32)> = lines.definition(scope).into_iter().collect();
    if places.is_empty() {
        let near = types.libs.iter().flat_map(|l| &l.defs).filter(|d| split(&d.name).0 == scope).filter_map(|d| lines.definition(&d.name));
        places = near.map(|(file, _)| (file, 1)).collect();
        places.sort_unstable();
        places.dedup();
    }
    places.into_iter().take(16).find_map(|(file, line)| {
        let text = found(lines, file, roots)?;
        let all = text.all().get(text.start(line)?..)?;
        // `enum class Name : type {`, by the places of the words.
        let (mut begun, mut named, mut bodies): (Option<usize>, Option<Range<usize>>, Vec<_>) = (None, None, vec![]);
        declare::words(all, |word, r| match word {
            "enum" => (begun, named) = (Some(r.start), None),
            _ if begun.is_none() => {}
            "{" => bodies.extend(begun.take().zip(named.take()).map(|(b, n)| (b, n, r.start))),
            ";" | "(" | ")" => begun = None,
            _ if word == short => named = Some(r),
            _ => {}
        });
        bodies.into_iter().find_map(|(begun, named, open)| {
            let end = open + all[open..].find('}')? + 1;
            let names = declare::constants(all, open..end);
            let same = !values.is_empty() && names.len() == values.len() && values.iter().all(|v| names.contains(&&*v.0));
            let at = |r: Range<usize>| text.start(line).map_or(r.clone(), |s| r.start + s..r.end + s);
            let d = Declaration { range: at(begun..end), body: Some(at(open..end)), names: vec![at(named)], pack: 8, idl: false };
            same.then(|| Definition { name: def.name.to_string(), ..placed(&text, &d, def.size, vec![], vec![]) })
        })
    })
}

/// A name without what is around it, and that: `A<B::C>` and `D` of `A<B::C>::D<E>`.
fn split(name: &str) -> (&str, &str) {
    let (mut depth, mut at, mut end) = (0, 0, name.len());
    for (i, c) in name.bytes().enumerate() {
        match c {
            b'<' => {
                if depth == 0 {
                    end = i;
                }
                depth += 1;
            }
            b'>' => depth -= 1,
            b':' if depth == 0 && name[i..].starts_with("::") => (at, end) = (i + 2, name.len()),
            _ => {}
        }
    }
    (&name[..at.saturating_sub(2)], &name[at..end.max(at)])
}

/// The type that a name in a text means, as `types` calls it. `around` is the function or type that
/// the text is in: in `game::Player::hit`, `Slot` can be `game::Player::Slot`. Arguments of templates
/// are not looked at, so of `Pool` the first is given that there is.
pub fn meant<'a>(types: &'a Types, around: &str, name: &str) -> Option<&'a Def> {
    let mut scope = around;
    loop {
        let full = if scope.is_empty() { name.to_string() } else { format!("{scope}::{name}") };
        if let Some(def) = types.get(&full) {
            return Some(def);
        }
        if scope.is_empty() {
            break;
        }
        scope = split(scope).0;
    }
    // A template in the innermost scope around, or the only type of that name.
    let (outer, short) = split(name);
    let all = || types.libs.iter().flat_map(|l| &l.defs).filter(|d| d.name.contains(short)).filter(|d| {
        let (o, s) = split(&d.name);
        s == short && (o == outer || o.strip_suffix(outer).is_some_and(|o| outer.is_empty() || o.ends_with("::")))
    });
    let near = |d: &&Def| {
        let o = split(&d.name).0;
        let o = o.strip_suffix(outer).unwrap_or(o).trim_end_matches("::");
        (o.is_empty() || around.strip_prefix(o).is_some_and(|r| r.is_empty() || r.starts_with("::"))).then_some(o.len())
    };
    all().filter_map(|d| near(&d).map(|n| (n, d))).max_by_key(|(n, d)| (*n, std::cmp::Reverse(d.name.len()))).map(|(_, d)| d).or_else(|| {
        let mut all = all();
        all.next().filter(|_| all.next().is_none())
    })
}

/// What a name stands for behind its typedefs.
pub(super) fn settle<'a>(types: &'a Types, name: &str) -> Option<&'a Def> {
    let mut def = types.get(name)?;
    for _ in 0..16 {
        match &def.kind {
            Kind::Alias(Type::Named(n)) => match types.get(n) {
                Some(d) => def = d,
                None => return Some(def),
            },
            _ => break,
        }
    }
    Some(def)
}

pub(super) fn fields(def: &Def) -> &[Field] {
    match &def.kind {
        Kind::Struct(f) | Kind::Union(f) => f,
        _ => &[],
    }
}

/// Through arrays to what they hold.
pub(super) fn element(ty: &Type) -> &Type {
    match ty {
        Type::Array(t, _) => element(t),
        t => t,
    }
}

/// A declaration, read with the names of its fields replaced by numbers. So the parser says which of
/// them apply, and what they mean, without having to know where they stand.
pub(super) struct Reading {
    def: Def,
    /// With what it was read from in front, then what was known before.
    types: Types,
    marks: Vec<declare::Member>,
}

const MARK: &str = "hexed_field_";

fn number(name: &str) -> Option<usize> {
    name.strip_prefix(MARK)?.parse().ok()
}

/// `text` with words replaced, as macros are.
fn expanded(text: &str, macros: &HashMap<&str, &str>) -> String {
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    if !macros.is_empty() {
        declare::words(text, |w, r| {
            if let Some(to) = macros.get(w) {
                out += &text[at..r.start];
                out += to;
                at = r.end;
            }
        });
    }
    out + &text[at..]
}

pub(super) fn is_enum(text: &str, d: &Declaration) -> bool {
    d.body.as_ref().is_some_and(|b| text[d.range.start..b.start].split_whitespace().any(|w| w == "enum"))
}

/// Read a declaration in `text`, between other source that it may need.
pub(super) fn reading(before: &str, text: &str, d: &Declaration, after: &str, macros: &HashMap<&str, &str>, ptr: u8, known: &Types) -> Result<Reading, String> {
    let marks = d.body.clone().filter(|_| !is_enum(text, d)).map_or(vec![], |b| members(text, b));
    let mut source = format!("{before}\n#pragma pack({})\n", d.pack);
    let mut at = d.range.start;
    // `struct DEPRECATED_BY("Y") X {`: only what aligns it says something about its layout.
    if let (Some(body), Some(tag)) = (&d.body, d.names.first().filter(|n| d.body.as_ref().is_some_and(|b| n.end <= b.start)))
        && let front = &text[at..tag.start]
        && front.contains('(')
        && !front.to_ascii_lowercase().contains("align")
        && let Some(kind) = front.split_whitespace().find(|w| declare::KINDS.contains(w))
    {
        source += &format!("{}{kind} ", if front.starts_with("typedef") { "typedef " } else { "" });
        at = tag.start.min(body.start);
    }
    for (i, m) in marks.iter().enumerate() {
        source += &expanded(&text[at..m.at.start], macros);
        let _ = write!(source, "{MARK}{i}");
        at = m.at.end;
    }
    source += &expanded(&text[at..d.range.end], macros);
    source.push('\n');
    source += after;
    let (lib, problems) = parse::lenient("Header", &source, ptr, known);
    let own = d.names.iter().filter_map(|n| lib.get(&text[n.clone()])).find(|d| !matches!(d.kind, Kind::Alias(_)));
    // The parser may settle on a name of its own for the tag.
    let own = own.or_else(|| {
        d.names.iter().find_map(|n| match &lib.get(&text[n.clone()])?.kind {
            Kind::Alias(Type::Named(n)) => lib.get(n),
            _ => None,
        })
    });
    let def = own.cloned().ok_or_else(|| problems.into_iter().next().unwrap_or_else(|| "it is only declared".into()))?;
    let types = Types { libs: std::iter::once(Arc::new(lib)).chain(known.libs.iter().cloned()).collect() };
    Ok(Reading { def, types, marks })
}

impl Reading {
    fn own(&self, name: &str) -> Option<&Def> {
        self.types.libs[0].get(name)
    }

    fn size(&self, ty: &Type) -> u32 {
        self.types.size_of(ty).min(u32::MAX as u64) as u32
    }

    /// The fields that the text itself spells out, with their places in `marks`.
    fn walk(&self, def: &Def, base: u32, out: &mut Vec<(usize, Member)>) {
        for f in fields(def) {
            let offset = base + f.offset;
            if let Some((i, m)) = number(&f.name).and_then(|i| Some((i, self.marks.get(i)?))) {
                // `struct { int x; } a, b;` has `x` twice, but it stands there once.
                if out.iter().any(|o| o.0 == i) {
                    continue;
                }
                let mut ty = f.ty.clone();
                self.plain(&mut ty);
                out.push((i, Member { path: m.path.clone(), at: Span::default(), offset, ty, size: self.size(&f.ty), bits: f.bits }));
            }
            // What has marked fields is spelled out here, not elsewhere.
            if let Type::Named(n) = element(&f.ty)
                && let Some(inner) = self.own(n)
                && self.is_here(inner)
            {
                self.walk(inner, offset, out);
            }
        }
    }

    fn is_here(&self, def: &Def) -> bool {
        fields(def).iter().any(|f| number(&f.name).is_some() || matches!(element(&f.ty), Type::Named(n) if f.name.is_empty() && self.own(n).is_some_and(|d| fields(d).iter().any(|f| number(&f.name).is_some()))))
    }

    /// Types without a name are called after the field, which has a number here.
    fn plain(&self, ty: &mut Type) {
        match ty {
            Type::Named(n) if n.contains(MARK) => {
                let parts: Vec<&str> = n.split("::").map(|p| number(p).and_then(|i| self.marks.get(i)).map_or(p, |m| m.path.rsplit('.').next().unwrap_or(p))).collect();
                *n = parts.join("::").into();
            }
            Type::Pointer(t) | Type::Array(t, _) => self.plain(t),
            _ => {}
        }
    }

    pub fn members(&self) -> Vec<(usize, Member)> {
        let mut out = vec![];
        self.walk(&self.def, 0, &mut out);
        out
    }

    /// The definition that this is in `text`.
    pub fn place(&self, text: &Arc<Text>, d: &Declaration) -> Definition {
        let mut fields = self.members();
        fields.sort_by_key(|f| f.0);
        let idle = self.marks.iter().enumerate().filter(|(i, m)| !m.nested && fields.binary_search_by_key(i, |f| f.0).is_err()).map(|(_, m)| text.span(m.at.clone())).collect();
        let fields = fields.into_iter().map(|(i, m)| Member { at: text.span(self.marks[i].at.clone()), ..m }).collect();
        placed(text, d, self.def.size, fields, idle)
    }
}

fn placed(text: &Arc<Text>, d: &Declaration, size: u32, fields: Vec<Member>, idle: Vec<Span>) -> Definition {
    let name = d.names.first().cloned().unwrap_or(d.range.start..d.range.start);
    // Behind the braces stands the name that people know, in front of them only a tag.
    let known = d.names.iter().find(|n| !text.all()[(*n).clone()].starts_with('_') && !text.all()[(*n).clone()].starts_with("tag")).unwrap_or(&name);
    Definition {
        name: text.all()[known.clone()].to_string(),
        at: text.span(name),
        lines: text.span(d.range.clone()).line..text.span(d.range.end - 1..d.range.end).line + 1,
        size,
        fields,
        idle,
        text: text.clone(),
    }
}

/// A field for comparing.
struct Extent {
    /// From the start of the outermost structure.
    bits: Range<u64>,
    name: String,
    form: Form,
}

/// What a value is, as far as it shows in its bytes.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Number,
    /// Such as a handle, which is a pointer for some and a number for others.
    Hex,
    Float,
    Pointer,
    Other,
}

impl Form {
    fn fits(self, other: Self) -> bool {
        use Form::*;
        self == other || matches!((self, other), (Other, _) | (_, Other) | (Hex, Number | Pointer) | (Number | Pointer, Hex))
    }
}

fn form(types: &Types, ty: &Type) -> Form {
    match types.strip(ty) {
        Type::Array(t, _) | Type::Counted(t, _) => form(types, t),
        Type::Pointer(_) => Form::Pointer,
        Type::Prim(Prim::Float(_)) => Form::Float,
        Type::Prim(Prim::Hex(_)) => Form::Hex,
        Type::Prim(Prim::Guid | Prim::FileTime | Prim::Void) | Type::Function | Type::List(..) => Form::Other,
        // Texts say `DWORD` for what hexed knows to lead somewhere.
        Type::Prim(_) | Type::Offset(..) => Form::Number,
        Type::Named(n) => types.get(n).map_or(Form::Other, |d| if matches!(d.kind, Kind::Enum { .. }) { Form::Number } else { Form::Other }),
    }
}

fn extents(types: &Types, def: &Def, base: u64, deep: bool, depth: usize, out: &mut Vec<Extent>) {
    if depth > 12 || out.len() > 20_000 {
        return;
    }
    for f in fields(def) {
        let at = base + f.offset as u64 * 8;
        // An array with one element or none has as many as fit.
        let len = match &f.ty {
            Type::Array(t, 0 | 1) => types.size_of(t),
            t => types.size_of(t),
        } * 8;
        let bits = f.bits.map_or(at..at + len, |(bit, width)| at + bit as u64..at + bit as u64 + width as u64);
        let inner = match element(&f.ty) {
            Type::Named(n) => settle(types, n).filter(|d| !fields(d).is_empty()),
            Type::List(..) => settle(types, "LIST_ENTRY"),
            _ => None,
        };
        let here = inner.is_some_and(|d| f.name.is_empty() || d.name.contains("::"));
        if !f.name.is_empty() && (deep || !here) {
            out.push(Extent { bits, name: f.name.to_string(), form: form(types, &f.ty) });
        }
        if let Some(d) = inner.filter(|_| deep || here) {
            extents(types, d, at, deep, depth + 1, out);
        }
    }
}

fn hides(name: &str) -> bool {
    let n = name.trim_start_matches('_').to_ascii_lowercase();
    ["reserved", "spare", "unused", "padding", "filler", "unknown"].iter().any(|h| n.starts_with(h))
}

/// Whether a text tells the truth about a structure as hexed knows it: each has a field wherever the
/// other has one, and the text hides none behind a name such as `Reserved`. Gives how many fields
/// have another name. With `same` there can be none, and each must also hold what it does in the text.
pub(super) fn agrees(reading: &Reading, known: &Types, def: &Def, same: bool) -> Result<usize, String> {
    if let (Kind::Enum { values: ours, .. }, Kind::Enum { values: theirs, .. }) = (&def.kind, &reading.def.kind) {
        return match ours.iter().find(|o| !theirs.contains(o)) {
            _ if ours.is_empty() || theirs.is_empty() => Err("it has no values".into()),
            Some((n, _)) => Err(format!("{n} has another value in the text or is not there")),
            None => Ok(0),
        };
    }
    let theirs = &reading.types;
    let run = |types: &Types, def: &Def, deep: bool| {
        let mut out = vec![];
        extents(types, def, 0, deep, 0, &mut out);
        out
    };
    let (ours, all_ours) = (run(known, def, false), run(known, def, true));
    // In the text, what is spelled out there counts, whatever the parser called it.
    let marked: Vec<Extent> = {
        let mut leaves = reading.members();
        let groups: HashSet<String> = leaves.iter().flat_map(|l| l.1.path.match_indices('.').map(|(i, _)| l.1.path[..i].to_string())).collect();
        leaves.retain(|l| !groups.contains(&l.1.path));
        leaves.into_iter().map(|(i, m)| {
            let at = m.offset as u64 * 8;
            let size = match &m.ty {
                Type::Array(t, 0 | 1) => theirs.size_of(t),
                t => theirs.size_of(t),
            } * 8;
            let name = reading.marks[i].path.rsplit('.').next().unwrap_or("").to_string();
            Extent { bits: m.bits.map_or(at..at + size, |(bit, width)| at + bit as u64..at + bit as u64 + width as u64), name, form: form(theirs, &m.ty) }
        }).collect()
    };
    if marked.is_empty() {
        return Err("the text names no fields".into());
    }
    let mut others = 0;
    for Extent { bits, name, form } in &marked {
        let at: Vec<&Extent> = all_ours.iter().filter(|o| o.bits == *bits).collect();
        let namesake = at.iter().find(|o| o.name.eq_ignore_ascii_case(name));
        if at.is_empty() {
            return Err(format!("{name} is at {:X}h in the text, where hexed has nothing like it", bits.start / 8));
        }
        if hides(name) && namesake.is_none() && !at.iter().any(|o| hides(&o.name)) {
            return Err(format!("the text hides a field behind {name}"));
        }
        if same && !namesake.is_some_and(|o| o.form.fits(*form)) {
            return Err(format!("{name} is something else in this program"));
        }
        others += namesake.is_none() as usize;
    }
    let all_theirs = run(theirs, &reading.def, true);
    if let Some(o) = ours.iter().find(|o| !all_theirs.iter().any(|t| t.bits == o.bits)) {
        return Err(format!("{} at {:X}h is not in the text", o.name, o.bits.start / 8));
    }
    // Such as those of a base class.
    if let Some(o) = ours.iter().find(|o| !marked.iter().any(|m| m.bits.start <= o.bits.start && o.bits.end <= m.bits.end)) {
        return Err(format!("{} is not spelled out in the text", o.name));
    }
    // An array without a size counts as one element for some and as none for others.
    let open = fields(&reading.def).last().is_some_and(|f| matches!(f.ty, Type::Array(_, 0 | 1)));
    if reading.def.size != def.size && !open {
        return Err(format!("the text makes it {:X}h bytes, hexed {:X}h", reading.def.size, def.size));
    }
    Ok(others)
}

/// The definition of a type that starts around a line of a source file, as a PDB says. Which fields it
/// has, and where they are, is taken from `types`; the text only says where they stand.
fn in_file(types: &Types, name: &str, text: &Arc<Text>, line: u32) -> Option<Definition> {
    if text.language != Language::C {
        return None;
    }
    let def = settle(types, name)?;
    let short = split(&def.name).1.trim_start_matches('_');
    let start = text.start(line)?;
    // Some compilers name the line of the word `struct`, some that of the name. The rest of the file
    // need not make sense.
    let rest = &text.all()[start..];
    let (mut depth, mut from, mut open, mut end, mut named) = (0u32, None, None, None, None);
    let limit = rest.len().min(1 << 20);
    let limit = (limit..=rest.len()).find(|&i| rest.is_char_boundary(i))?;
    declare::words(&rest[..limit], |word, r| {
        if end.is_some() {
            return;
        }
        match word {
            "{" => {
                depth += 1;
                open.get_or_insert(r.start);
            }
            "}" => depth = depth.saturating_sub(1),
            ";" if depth == 0 => end = Some(r.end),
            _ if open.is_none() && word.trim_start_matches('_').trim_start_matches("tag").eq_ignore_ascii_case(short.trim_start_matches("tag")) => named = Some(r.clone()),
            _ => {}
        }
        from.get_or_insert(r.start);
    });
    let (from, open, end) = (from?, open?, end?);
    let close = rest[..end].rfind('}')? + 1;
    let named = named.or_else(|| {
        // `typedef struct { ... } Name;`
        let at = close + rest[close..end].find(short)?;
        Some(at..at + short.len())
    })?;
    let at = |r: Range<usize>| r.start + start..r.end + start;
    let d = Declaration { range: at(from..end), body: Some(at(open..close)), names: vec![at(named)], pack: 8, idl: false };
    let mut out = vec![];
    let mut idle = vec![];
    for m in members(text.all(), at(open..close)).into_iter().filter(|m| !m.nested) {
        let span = text.span(m.at.clone());
        match by_path(types, def, &m.path) {
            Some((offset, ty, bits)) => out.push(Member { path: m.path, at: span, offset, size: types.size_of(&ty) as u32, ty, bits }),
            None => idle.push(span),
        }
    }
    (!out.is_empty() || fields(def).is_empty()).then(|| Definition { name: def.name.to_string(), ..placed(text, &d, def.size, out, idle) })
}

/// A field by its path, through members without a name.
fn by_path(types: &Types, def: &Def, path: &str) -> Option<(u32, Type, Option<(u8, u8)>)> {
    fn go(types: &Types, def: &Def, path: &str, base: u32, depth: usize) -> Option<(u32, Type, Option<(u8, u8)>)> {
        let (head, rest) = path.split_once('.').map_or((path, None), |(h, r)| (h, Some(r)));
        let inner = |f: &Field, rest: &str| match element(&f.ty) {
            Type::Named(n) if depth < 24 => go(types, settle(types, n)?, rest, base + f.offset, depth + 1),
            _ => None,
        };
        fields(def).iter().find_map(|f| match rest {
            _ if f.name.is_empty() => inner(f, path),
            Some(rest) if &*f.name == head => inner(f, rest),
            None if &*f.name == head => Some((base + f.offset, f.ty.clone(), f.bits)),
            _ => None,
        })
    }
    go(types, def, path, 0, 0)
}

/// The definition in what the user wrote in this project, if it is there.
fn in_project(types: &Types, name: &str, source: &str) -> Option<Definition> {
    let def = settle(types, name)?;
    let text = Arc::new(Text::new("This project", From::Yours, source.to_string()));
    let (all, _) = declare::declarations(text.all());
    let d = all.iter().find(|d| d.body.is_some() && d.names.iter().any(|n| text.all()[n.clone()] == *def.name))?;
    let read = reading(&source[..d.range.start], source, d, &source[d.range.end..], &HashMap::new(), types.ptr(), types).ok()?;
    Some(read.place(&text, d))
}

/// `WCHAR Name[16]` or `void (*Name)()`: the parts before and after the name.
fn spelled(ty: &Type) -> (String, String) {
    let mut dims = String::new();
    let mut t = ty;
    while let Type::Array(inner, n) = t {
        dims += &if *n == 0 { "[]".to_string() } else { format!("[{n}]") };
        t = inner;
    }
    if let Type::Pointer(f) = t && **f == Type::Function {
        return ("void (*".into(), format!("{dims})()"));
    }
    let name = match t {
        Type::Prim(Prim::Void) => "void".into(),
        t => read::name(t),
    };
    let gap = if name.ends_with('*') { "" } else { " " };
    (name + gap, dims)
}

/// The definition written out, one field per line, each with its offset.
fn written(types: &Types, name: &str) -> Option<Definition> {
    let def = settle(types, name)?;
    let word = |d: &Def| if matches!(d.kind, Kind::Union(_)) { "union" } else { "struct" };
    let mut text = String::new();
    let mut marks: Vec<(Range<usize>, Member)> = vec![];
    let start;
    match &def.kind {
        Kind::Struct(_) | Kind::Union(_) => {
            text += word(def);
            text.push(' ');
            start = text.len();
            let _ = writeln!(text, "{} {{ // {:X}h bytes", def.name, def.size);
            write_fields(types, def, 0, "", 1, &mut text, &mut marks);
            text += "};\n";
        }
        Kind::Enum { values, .. } => {
            text += "enum ";
            start = text.len();
            let _ = writeln!(text, "{} : uint{}_t {{", def.name, def.size * 8);
            for (name, value) in values.iter() {
                let _ = if *value < 10 { writeln!(text, "    {name} = {value},") } else { writeln!(text, "    {name} = 0x{value:X},") };
            }
            text += "};\n";
        }
        Kind::Alias(ty) => {
            let (before, after) = spelled(ty);
            text = format!("typedef {before}");
            start = text.len();
            let _ = writeln!(text, "{}{after};", def.name);
        }
    }
    let text = Arc::new(Text::new(def.name.to_string(), From::Written, text));
    Some(Definition {
        name: def.name.to_string(),
        at: text.span(start..start + def.name.len()),
        lines: 1..text.count() + 1,
        size: def.size,
        fields: marks.into_iter().map(|(r, m)| Member { at: text.span(r), ..m }).collect(),
        idle: vec![],
        text,
    })
}

fn write_fields(types: &Types, def: &Def, base: u32, path: &str, depth: usize, text: &mut String, marks: &mut Vec<(Range<usize>, Member)>) {
    let room = "    ".repeat(depth);
    for f in fields(def) {
        // Tens of thousands of lines help nobody.
        if marks.len() > 20_000 {
            return;
        }
        let offset = base + f.offset;
        let inner = match element(&f.ty) {
            Type::Named(n) if depth < 12 && (f.name.is_empty() || n.contains("::")) => types.get(n).filter(|d| !fields(d).is_empty() && (f.name.is_empty() || d.name.starts_with(&*def.name))),
            _ => None,
        };
        let own = if f.name.is_empty() || path.is_empty() { format!("{path}{}", f.name) } else { format!("{path}.{}", f.name) };
        let (mut before, after) = spelled(&f.ty);
        if let Some(d) = inner {
            let _ = writeln!(text, "{room}{} {{", if matches!(d.kind, Kind::Union(_)) { "union" } else { "struct" });
            write_fields(types, d, offset, &own, depth + 1, text, marks);
            before = "} ".into();
        }
        text.push_str(&room);
        text.push_str(if f.name.is_empty() && inner.is_some() { "}" } else { &before });
        let at = text.len();
        text.push_str(&f.name);
        if !f.name.is_empty() {
            marks.push((at..text.len(), Member { path: own, at: Span::default(), offset, ty: f.ty.clone(), size: types.size_of(&f.ty) as u32, bits: f.bits }));
        }
        text.push_str(&after);
        if let Some((_, width)) = f.bits {
            let _ = write!(text, " : {width}");
        }
        text.push(';');
        if inner.is_none() {
            let _ = write!(text, " // {offset:X}h");
        }
        text.push('\n');
    }
}
