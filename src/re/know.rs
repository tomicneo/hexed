//! Everything known about a file, in one place: names, types, and what sits where.
//!
//! Slow facts (debug information, code analysis) are gathered once. `assemble` then adds
//! what the user said, which always wins, and is cheap enough to rerun after each change.
use super::{
    call::{self, Arg, Conv, Form, Sig, Sigs},
    decompile::{Guesses, Storage},
    image::{Arch, Image, Module, Symbol, SymbolKind},
    seen::{Digest, Kinds, Slot},
    sym::{self, DebugState, Found, Loaded, Options, Source},
    types::{Env, Mark, Marks, Origin, Types, parse, recognise, win32},
};
use crate::core::{buffer::Snapshot, jobs::Token};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{
        Bound::{Excluded, Unbounded},
        Range,
    },
    path::Path,
    sync::{Arc, RwLock},
};

/// What the user told us about a file. Saved between sessions.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Project {
    /// Address to name. An empty name hides the one found automatically.
    pub names: BTreeMap<u64, String>,
    /// File offset, type expression and name. The type `""` means "not what you think".
    pub types: BTreeMap<u64, (String, String)>,
    /// C declarations.
    pub source: String,
    /// Remarks on file offsets.
    pub notes: BTreeMap<u64, String>,
    /// Breakpoints, kept between runs.
    pub breakpoints: Vec<crate::dbg::Breakpoint>,
    /// Where modules start that nothing told of, by address, and their names.
    pub modules: BTreeMap<u64, String>,
    /// A PDB picked by hand.
    pub pdb: Option<std::path::PathBuf>,
    /// Address of a function to its C prototype.
    pub protos: BTreeMap<u64, String>,
    /// Function address and offset from the stack pointer at its entry, to name and type.
    pub slots: BTreeMap<(u64, i32), (String, String)>,
    /// Variables of functions that are not on the stack, with name and type, as the pseudocode has them.
    pub vars: Vars,
    /// What registers point to, as in `Knowledge::holds`.
    pub holds: Holds,
    /// Expressions to keep an eye on, at most 12, each optionally with ` as name`.
    pub kept: Vec<String>,
    /// Remarks on code that is only there while the program runs.
    pub loose: Vec<Loose>,
    /// Learn while it runs.
    pub learn: bool,
    /// Where the files are that the PDB names. `beside` stays empty here.
    pub roots: super::source::Roots,
    /// Objects that are open among the classes, in the order of their tabs.
    pub objects: Vec<Object>,
    /// The template that reads the whole file, once the user wrote one. Empty while it is one of the examples.
    pub template: String,
}

/// Something in memory that is one of a class.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Object {
    /// A type expression. Empty while nobody has said what it is.
    pub ty: String,
    /// An `Ask`, written so that it is found again in the next run if that is possible.
    pub at: String,
    /// What the tab is called, if not like its class.
    pub name: String,
    /// Set for a place that means nothing in another run.
    pub pid: Option<u32>,
}

pub type Vars = BTreeMap<u64, Vec<(Storage, String, String)>>;

/// Something said about bytes that no file holds, such as unpacked code. Found again by the bytes.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Loose {
    pub rva: u32,
    /// As `seen::Print::exact`.
    pub exact: u32,
    pub kind: LooseKind,
    pub text: String,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum LooseKind {
    Note,
    Type,
    Name,
}

impl Project {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Default)]
pub struct Facts {
    pub debug: Loaded,
    pub found: Found,
    /// Structures recognised in the file.
    pub marks: Vec<Mark>,
    /// Doubts about the debug information, as a sentence.
    pub warning: Option<String>,
    /// Where functions start for certain, sorted.
    pub starts: Arc<[u64]>,
}

#[derive(Clone, Default)]
pub struct Knowledge {
    /// The headers' image with every name added.
    pub image: Option<Arc<Image>>,
    pub types: Types,
    pub marks: Marks,
    /// Remarks by file offset.
    pub notes: BTreeMap<u64, String>,
    pub debug: DebugState,
    /// Doubts about the debug information, as a sentence.
    pub warning: Option<String>,
    /// Why the user's C declarations could not be read; starts with `line N: `.
    pub error: String,
    /// Signatures of functions, by address.
    pub sigs: Arc<Sigs>,
    /// What registers point to.
    pub holds: Arc<Holds>,
    /// What the user said about stack slots, as in `Project::slots`.
    pub slots: BTreeMap<(u64, i32), (String, String)>,
    /// And about other variables, as in `Project::vars`.
    pub vars: Vars,
    /// What debug information says about them, looked up when asked for.
    pub locals: Option<Arc<dyn Locals>>,
    /// Where functions start for certain, sorted.
    pub starts: Arc<[u64]>,
    /// What the pseudocode made of functions so far. It is there for the whole document, whatever else
    /// becomes known.
    pub guesses: Arc<RwLock<Guesses>>,
}

/// Function address and register number, to where in the function it holds a pointer to which type. An
/// empty name says that it does not.
pub type Holds = BTreeMap<(u64, u8), Vec<(Range<u32>, String)>>;

impl Knowledge {
    /// The type that a register points to at `ip`, if that is known.
    pub fn held(&self, ip: u64, register: u8) -> Option<&str> {
        let ((function, _), _) = self.holds.range(..=(ip, u8::MAX)).next_back()?;
        let at = u32::try_from(ip - function).ok()?;
        self.holds.get(&(*function, register))?.iter().find(|(r, _)| r.contains(&at)).map(|x| x.1.as_str()).filter(|n| !n.is_empty())
    }
}

pub trait Locals: Send + Sync {
    /// Offset from the stack pointer at the function's entry, name and type.
    fn slots(&self, function: u64) -> Vec<(i32, String, String)>;
    /// Name and type of what it takes, in order.
    fn arguments(&self, function: u64) -> Vec<(String, String)>;
}

fn ptr(arch: Arch) -> u8 {
    if arch == Arch::Other { 8 } else { arch.ptr_size() as u8 }
}

/// Slow work. `previous` spares rereading debug information that has not changed.
pub fn facts(snap: &Snapshot, headers: Option<&Arc<Image>>, arch: Arch, path: Option<&Path>, opts: &Options, previous: Option<&Facts>, token: &Token) -> Facts {
    let wanted = headers.and_then(|i| sym::debug::wanted(snap, i));
    let debug = match (headers, previous) {
        (Some(_), Some(p)) if matches!(&p.debug.state, DebugState::Loaded { id, from, .. } if opts.chosen.as_ref().map_or(id.is_some() && *id == wanted, |c| c == from)) => p.debug.clone(),
        (Some(i), _) => sym::debug::load(snap, i, path, opts, token),
        _ => Loaded::default(),
    };
    let named = headers.map(|i| Arc::new(i.with_symbols(debug.symbols.clone())));
    let found = sym::derive::find(&sym::Code { snap, image: named.as_ref(), arch, token });
    let image = headers.map(|i| Arc::new(i.with_symbols(found.symbols.iter().chain(&debug.symbols).cloned().collect())));
    let types = Types { libs: debug.types.iter().cloned().chain([win32::lib(ptr(headers.map_or(arch, |i| i.arch))), recognise::lib(ptr(headers.map_or(arch, |i| i.arch)))]).collect() };
    let env = Env { snap, types: &types, image: image.as_deref(), big_endian: headers.is_some_and(|i| i.big_endian) };
    let marks = recognise::survey(&env, token);
    let warning = sym::debug::mismatch(&debug.state, wanted.as_ref());
    let starts = sym::derive::starts(&sym::Code { snap, image: named.as_ref(), arch, token }).into();
    Facts { debug, found, marks, warning, starts }
}

/// The best known of the names at an address.
pub fn symbol_at(image: &Image, va: u64) -> Option<&Symbol> {
    image.symbols.get(image.symbols.partition_point(|s| s.va < va)).filter(|s| s.va == va)
}

/// The signature that debug information gives with the name of a function, if it can be read.
pub fn described(s: &Symbol, types: &Types, bits: u32) -> Option<Sig> {
    let text = s.detail.strip_suffix(')').filter(|_| s.source == Source::Debug && s.detail != sym::debug::UNSAID)?;
    // The parenthesis that belongs to the last one, as types may have some of their own.
    let mut depth = 1;
    let open = text.rfind(|c| {
        depth += (c == ')') as i32 - (c == '(') as i32;
        depth == 0
    })?;
    let (ret, params) = (text[..open].trim(), text[open + 1..].trim());
    // It leaves out `this`, and only the mangled name tells whether there is one.
    let this = match s.raw.as_deref().filter(|r| r.starts_with('?')) {
        _ if !s.name.contains("::") => "",
        Some(r) if !r.contains("?$") => match r.split_once("@@")?.1.chars().next()? {
            'Y' | 'Z' | 'C' | 'D' | 'K' | 'L' | 'S' | 'T' => "",
            _ if matches!(params, "" | "void") => "void *this",
            _ => "void *this, ",
        },
        _ => return None,
    };
    let params = if this.ends_with("this") { "" } else { params };
    // The mangled name says in 32-bit code how it is called, behind the letters for what it is.
    let letter = s.raw.as_deref().filter(|_| bits == 32 && !ret.contains("__")).and_then(|r| r.strip_prefix('?')?.split_once("@@")?.1.chars().nth(1 + !this.is_empty() as usize));
    let called = match letter {
        Some('E') if !this.is_empty() => " __thiscall",
        Some('G') => " __stdcall",
        Some('I') => " __fastcall",
        _ => "",
    };
    // Nobody has said of assembler code what it takes, and then it is this.
    if (ret, params) == ("void", "") && let Some(known) = call::windows(&s.name, bits) {
        return Some(known);
    }
    Some(Sig { name: s.name.clone(), origin: Origin::Known, ..call::parse(&format!("{ret}{called} f({this}{params})"), types, bits).ok()? })
}

/// Whether somebody who should know says what the function with this name takes.
fn is_described(s: &Symbol, bits: u32) -> bool {
    s.source == Source::Debug && s.detail.ends_with(')') && s.detail != sym::debug::UNSAID || call::windows(&s.name, bits).is_some()
}

/// Like `symbol_at` for one address after another in order, of which the next is often near.
fn walk<'a>(image: &'a Image) -> impl FnMut(u64) -> Option<&'a Symbol> {
    let mut rest = &image.symbols[..];
    move |va| {
        let mut n = 1;
        while rest.get(n).is_some_and(|s| s.va < va) {
            n *= 2;
        }
        let n = n.saturating_add(1).min(rest.len());
        rest = &rest[rest[..n].partition_point(|s| s.va < va)..];
        rest.first().filter(|s| s.va == va)
    }
}

/// What all calls of a function had in common. `None` when it would say nothing.
fn seen_sig(name: String, args: &[Kinds], value: Kinds) -> Option<Sig> {
    let form = |k: Kinds| match k {
        k if k.has(Kinds::TEXT) => Form::Text,
        k if k.has(Kinds::WIDE) => Form::Wide,
        k if k.has(Kinds::HANDLE) => Form::Handle,
        k if k.has(Kinds::SMALL) => Form::Number,
        _ => Form::Any,
    };
    let known = args.iter().rposition(|&k| form(k) != Form::Any).map_or(0, |i| i + 1);
    let names = ["arg 1", "arg 2", "arg 3", "arg 4", "arg 5", "arg 6"];
    let params: Vec<Arg> = args[..known].iter().zip(names).map(|(&k, name)| Arg { name: name.into(), form: form(k), ty: None, out: false }).collect();
    let sig = Sig { name, ret: form(value), returns: None, params, last_error: false, bits32: Conv::Unknown, origin: Origin::Seen };
    (known > 0 || sig.ret != Form::Any).then_some(sig)
}

/// What the user's names cover. It still says what others call it and what it takes.
struct Covered<'a>(BTreeMap<u64, Vec<&'a Symbol>>);

impl<'a> Covered<'a> {
    fn new(headers: Option<&'a Arc<Image>>, facts: &'a Facts, project: &Project) -> Self {
        let mut covered: BTreeMap<u64, Vec<&Symbol>> = BTreeMap::new();
        if project.names.values().any(|n| !n.is_empty()) {
            let all = facts.debug.symbols.iter().chain(headers.iter().flat_map(|i| &i.symbols)).chain(&facts.found.symbols);
            for s in all.filter(|s| project.names.get(&s.va).is_some_and(|n| !n.is_empty())) {
                covered.entry(s.va).or_default().push(s);
            }
        }
        Self(covered)
    }
    fn at(&self, va: u64) -> impl Iterator<Item = &'a Symbol> {
        self.0.get(&va).into_iter().flatten().copied()
    }
}

/// `seen` is what running the file has shown, as far as all sightings agree. It says more than
/// hexed can work out, and less than the file, its debug information or the user.
pub fn assemble(len: u64, headers: Option<&Arc<Image>>, arch: Arch, facts: &Facts, seen: Option<&Digest>, project: &Project) -> Knowledge {
    let covered = Covered::new(headers, facts, project);
    let image = headers.map(|i| pictured(i, facts, seen, project, &covered));
    typed(image, len, headers, arch, facts, seen, project, &covered)
}

/// The same with the image of `old`, which is most of the work in a large program. Only for when the
/// headers, facts, sightings, names and modules are those that `old` was made from.
pub fn retype(old: &Knowledge, len: u64, headers: Option<&Arc<Image>>, arch: Arch, facts: &Facts, seen: Option<&Digest>, project: &Project) -> Knowledge {
    typed(old.image.clone(), len, headers, arch, facts, seen, project, &Covered::new(headers, facts, project))
}

/// The image with everybody's names and the modules the user told of.
fn pictured(headers: &Arc<Image>, facts: &Facts, seen: Option<&Digest>, project: &Project, covered: &Covered) -> Arc<Image> {
    let ptr = ptr(headers.arch);
    // Collected, so that the list of all symbols is made in the right size at once.
    let ran: Vec<Symbol> = seen.map_or(vec![], |d| {
        let symbol = |(&va, s): (&u64, &Slot)| {
            let to = if s.file.is_empty() { "this file" } else { &s.file };
            Symbol { name: s.name.clone(), va, size: ptr as u32, source: Source::Seen, detail: format!("calls through it went to {to}"), ..Default::default() }
        };
        d.slots.iter().map(symbol).collect()
    });
    let user = project.names.iter().map(|(&va, name)| {
        // The library is asked for its own name.
        let raw = covered.at(va).find(|s| s.kind == SymbolKind::Import).map(|s| s.raw.clone().unwrap_or_else(|| s.name.as_str().into()));
        Symbol { name: name.clone(), kind: SymbolKind::Symbol, va, source: Source::User, raw, ..Default::default() }
    });
    // Few before many, which spares sorting a pass over the many.
    let mut image = headers.with_symbols(ran.into_iter().chain(facts.found.symbols.iter().chain(&facts.debug.symbols).cloned()).chain(user).collect());
    for (&start, name) in &project.modules {
        // As far as the memory around it goes, or the next one the user named.
        let next = project.modules.range((Excluded(start), Unbounded)).next().map_or(u64::MAX, |n| *n.0);
        let end = headers.extent(start).min(next);
        image = image.with_module(Module { name: name.clone(), range: start..end, why: "You said so".into() }, vec![]);
    }
    Arc::new(image)
}

/// Everything beside the image: types, what sits where, and what functions take.
#[allow(clippy::too_many_arguments)]
fn typed(image: Option<Arc<Image>>, len: u64, headers: Option<&Arc<Image>>, arch: Arch, facts: &Facts, seen: Option<&Digest>, project: &Project, covered: &Covered) -> Knowledge {
    let ptr = ptr(headers.map_or(arch, |i| i.arch));
    let bits = ptr as u32 * 8;
    let mut types = Types { libs: facts.debug.types.iter().cloned().chain([win32::lib(ptr), recognise::lib(ptr)]).collect() };
    let mut error = String::new();
    if !project.source.trim().is_empty() {
        match parse::c("Yours", &project.source, ptr, &types) {
            Ok(lib) => types.libs.insert(0, Arc::new(lib)),
            // One line that cannot be read does not take away all the others.
            Err(e) => {
                error = e;
                let lib = parse::lenient("Yours", &project.source, ptr, &types).0;
                types.libs.insert(0, Arc::new(lib));
            }
        }
    }
    let mut marks: Vec<Mark> = facts.marks.iter().chain(&facts.debug.marks).chain(&facts.found.marks).cloned().collect();
    marks.retain(|m| !project.types.get(&m.range.start).is_some_and(|t| t.0.is_empty()));
    for (&at, (ty, name)) in project.types.iter().filter(|(_, t)| !t.0.is_empty()) {
        if let Ok(ty) = parse::expr(ty, &types) {
            let end = (at + types.size_of(&ty)).min(len);
            marks.push(Mark { range: at..end, ty, name: name.clone(), origin: Origin::User, confidence: 1.0, why: String::new() });
        }
    }
    let mut notes: BTreeMap<u64, String> = facts.found.notes.iter().cloned().collect();
    notes.extend(project.notes.clone());
    let mut sigs = Sigs::new();
    for (&va, name) in &project.names {
        let sig = covered.at(va).find_map(|s| described(s, &types, bits).or_else(|| call::windows(&s.name, bits)));
        sigs.extend(sig.map(|s| (va, Arc::new(Sig { name: name.clone(), ..s }))));
    }
    if let (Some(d), Some(image)) = (seen, &image) {
        let mut symbol = walk(image);
        for &va in d.args.keys().chain(d.values.keys()).collect::<BTreeSet<_>>() {
            let known = symbol(va);
            if known.into_iter().chain(covered.at(va)).any(|s| is_described(s, bits)) {
                continue;
            }
            // As `image.name_at` would say, which takes longer than all the rest.
            let name = match known {
                Some(s) => s.name.clone(),
                None if image.entry == Some(va) => "entry".into(),
                None => format!("sub_{va:X}"),
            };
            let sig = seen_sig(name, d.args.get(&va).map_or(&[], |a| &a[..]), d.values.get(&va).copied().unwrap_or_default());
            sigs.extend(sig.map(|s| (va, Arc::new(s))));
        }
    }
    sigs.extend(project.protos.iter().filter_map(|(&va, p)| Some((va, Arc::new(call::parse(p, &types, bits).ok()?)))));
    Knowledge {
        image,
        types,
        marks: Marks::new(marks),
        notes,
        debug: facts.debug.state.clone(),
        warning: facts.warning.clone(),
        error,
        sigs: Arc::new(sigs),
        holds: Arc::new(project.holds.clone()),
        slots: project.slots.clone(),
        vars: project.vars.clone(),
        locals: None,
        starts: facts.starts.clone(),
        guesses: Arc::default(),
    }
}
