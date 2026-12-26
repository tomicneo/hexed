//! The tools that only read.
use super::places::*;
use crate::{
    core::{ask::Value, buffer::Snapshot, search::{self, Pattern}},
    dbg::{Armed, Breakpoint, Group, Memory, Place, RegionKind, Status, Then, View, What, moment::When},
    re::{
        disasm,
        image::SymbolKind,
        know::Object,
        phrase,
        source::{amend::{self, Class, Piece, What as Part, Yours}, holds::{Holds, Thing}},
        strings,
        sym::DebugState,
        template::Node,
        types::{self, Kind, Type, Types, read},
    },
    ui::{app::App, classes::{self, Home, guess}, debug::{self, names::Eyes}, session::Asking, source},
};
use iced_x86::{Decoder, DecoderOptions, Formatter, Instruction};
use std::sync::Arc;

/// How many rows of a long list are told at once.
const PAGE: usize = 100;

/// One page of a list, and how it goes on.
pub fn page(all: &[String], skip: usize, what: &str) -> String {
    page_of(all, skip, what, String::clone)
}

/// The same for a list whose rows are only put into words if they are told.
fn page_of<T>(all: &[T], skip: usize, what: &str, row: impl Fn(&T) -> String) -> String {
    let skip = skip.min(all.len());
    let rows: Vec<String> = all[skip..].iter().take(PAGE).map(row).collect();
    if all.is_empty() {
        return format!("No {what}");
    }
    let more = all.len() - skip - rows.len();
    format!("{what}: {}{}\n{}{}", all.len(), if skip > 0 { format!(", from number {skip} on") } else { String::new() }, rows.join("\n"), if more > 0 { format!("\n… {more} more: use skip={}", skip + rows.len()) } else { String::new() })
}

pub fn matches(text: &str, filter: Option<&str>) -> bool {
    filter.is_none_or(|f| text.to_lowercase().contains(&f.trim().to_lowercase()))
}

// ---------------------------------------------------------------- The state

pub fn state(app: &App) -> String {
    let mut out = String::new();
    for (i, d) in app.docs.iter().enumerate() {
        let what = if d.live.is_some() { if app.debug.looks() { "memory of the program that is looked at" } else { "memory of the debugged program" }.into() } else { d.buffer.path.as_ref().map_or("not on disk".into(), |p| path(p)) };
        let format = d.image.as_ref().filter(|_| d.live.is_none()).map_or(String::new(), |i| format!(", {} {}", i.format, i.arch.label()));
        out += &format!("{} {}. {}: {what}, 0x{:X} bytes{format}{}\n", if i == app.active { "*" } else { " " }, i + 1, clean(&d.name), d.len(), if d.buffer.dirty() && d.live.is_none() { ", has unsaved changes" } else { "" });
    }
    if out.is_empty() {
        out += "No file is open\n";
    } else {
        out.insert_str(0, "Open files, * is the active one:\n");
    }
    if let Some(d) = app.doc().filter(|d| !d.is_empty()) {
        let r = d.focus();
        let s = spot_of(app, app.active, r.start);
        out += &format!("The user's cursor: {}", called(app, &s));
        if r.end > r.start + 1 {
            out += &format!(", 0x{:X} bytes selected", r.end - r.start);
        }
        out.push('\n');
        if d.in_code() && d.arch().0 != crate::re::image::Arch::Other {
            out += &listing(app, &s, 4);
        } else {
            out += &dump(&bytes(app, &s, 32), s.va.unwrap_or(s.at));
        }
    }
    format!("{out}\n{}", situation(app, true))
}

/// What the debugged program is doing. `whole`: also what is the same after every step.
pub fn situation(app: &App, whole: bool) -> String {
    let look = app.debug.look();
    let Some(v) = look.now else { return format!("No program is being debugged{}", if crate::dbg::supported() { "" } else { ", and this computer cannot" }) };
    let attached = app.debug.state.attached();
    let program = v.program.file_name().map_or("the program".into(), |n| n.to_string_lossy().into_owned());
    let mut out = format!("{program}, process {}: {}\n", v.pid, debug::describe(v, attached).0);
    if let Status::Failed(why) = &v.status {
        out += &format!("{why}\n");
    }
    if v.looks && v.alive() {
        out += "hexed only reads its memory while it runs on. It is not debugged, so it cannot be paused, stepped or stopped by breakpoints, and has no registers or calls to see. `attach` debugs it\n";
        if v.readonly {
            out += "Windows does not let hexed write to it\n";
        }
    }
    if !v.stopped() {
        return out;
    }
    if let Status::Stopped(crate::dbg::Reason::Breakpoint(id)) = v.status {
        out += &v.breakpoints.iter().find(|b| b.id == id).map_or(String::new(), |b| format!("{}\n", point(app, id, &b.spec, Some(b))));
    }
    if look.past.when != When::Now {
        out += "The user is looking at an earlier stop\n";
    }
    if let Some(s) = look.story.filter(|_| app.debug.explained()) {
        for words in [&s.cause, &s.origin] {
            if !words.is_empty() {
                out += &format!("hexed's explanation: {}\n", phrase::plain(words));
            }
        }
    }
    if let Some(ip) = v.ip() {
        let there = locate(app, ip);
        out += &format!("Thread {} is at {}\n", v.thread, there.map_or(format!("0x{ip:X}, where nothing can be read"), |s| called(app, &s)));
        out += &there.map_or(String::new(), |s| listing(app, &s, if whole { 8 } else { 4 }));
    }
    let shown: Vec<_> = v.registers.iter().filter(|r| if whole { r.group == Group::General } else { r.changed && r.group == Group::General }).collect();
    if !shown.is_empty() {
        out += if whole { "Registers:\n" } else { "Changed registers:\n" };
        shown.iter().for_each(|r| out += &format!("  {} = {:X}{}\n", r.name, r.value, meaning(app, r.value as u64)));
    }
    if whole {
        out += &calls(app, v, 12);
    }
    out
}

fn calls(app: &App, v: &View, most: usize) -> String {
    let mut out = String::from("Calls, innermost first:\n");
    for (n, f) in v.frames.iter().take(most).enumerate() {
        out += &format!("  {n}. {}\n", locate(app, f.ip).map_or(format!("0x{:X}", f.ip), |s| called(app, &s)));
    }
    if v.frames.len() > most {
        out += &format!("  … {} more\n", v.frames.len() - most);
    }
    out
}

pub fn file_info(app: &App) -> Result<String, String> {
    let i = file(app)?;
    let d = &app.docs[i];
    let mut out = format!("{}, 0x{:X} bytes\n", clean(&d.name), d.len());
    let slide = slide(app, i);
    if let Some(image) = &d.image {
        out += &format!("Format: {}, {}\nBase: 0x{:X}{}\n", image.format, image.arch.label(), image.base.wrapping_add(slide), if slide != 0 { format!(" in the program, 0x{:X} in the file. All addresses here are those in the program", image.base) } else { String::new() });
        if let Some(e) = image.entry {
            out += &format!("Entry point: 0x{:X}{}\n", e.wrapping_add(slide), image.name_at(e).map_or(String::new(), |n| format!(" {n}")));
        }
        image.facts.iter().for_each(|(k, v)| out += &format!("{k}: {}\n", clean(v)));
        out += "Sections:\n";
        for s in image.sections.iter().take(60) {
            let on = |b, c| if b { c } else { '-' };
            out += &format!("  {:<10} 0x{:X}..0x{:X} offset 0x{:X} {}{}{}\n", clean(&s.name), s.va.wrapping_add(slide), (s.va + s.vsize.max(s.size)).wrapping_add(slide), s.offset, on(s.read, 'r'), on(s.write, 'w'), on(s.exec, 'x'));
        }
        let count = |k| image.symbols.iter().filter(|s| s.kind == k).count();
        out += &format!("Names: {} imports, {} exports, {} others\n", count(SymbolKind::Import), count(SymbolKind::Export), count(SymbolKind::Symbol));
    } else {
        out += "hexed does not know this format. Addresses are offsets in the file\n";
    }
    out += &match &d.know.debug {
        DebugState::None => "The file names no debug information\n".into(),
        DebugState::Missing(id) => format!("Its debug information {} is not on this computer. The user can load it with \"Download symbols\"\n", clean(&id.name)),
        DebugState::Loaded { names, types, .. } => format!("Debug information is loaded: {names} names, {types} types\n"),
        DebugState::Failed { why, .. } => format!("Debug information could not be used: {why}\n"),
    };
    if let Some(m) = &d.model && !m.insights.is_empty() {
        out += "What hexed noticed:\n";
        m.insights.iter().take(20).for_each(|x| out += &format!("  {}: {} ({}% sure)\n", x.title, x.detail, (x.confidence * 100.0) as u32));
    }
    // What the tools for types and classes work on. While a program runs that is what is kept with its main
    // module, whichever of its files is in front.
    let home = classes::subject(app).and_then(|id| classes::home(app, id));
    let said = home.as_ref().and_then(|h| app.project_at(h)).map(|p| p.source.clone()).unwrap_or_default();
    if let Some(home) = home.filter(|_| !said.trim().is_empty()) {
        out += &format!("The user's C declarations, kept with {}:\n{said}\n", kept_with(app, &home));
    }
    if !d.project.source.trim().is_empty() && d.project.source != said {
        out += &format!("Others are kept with {}. No tool changes them as long as the program runs:\n{}\n", clean(&d.name), d.project.source);
    }
    Ok(out)
}

// ---------------------------------------------------------------- Bytes and values

pub fn read_memory(app: &App, at: Option<&str>, count: usize) -> Result<String, String> {
    let s = match spot(app, at) {
        Ok(s) => s,
        // Memory that came since the last look at what there is.
        Err(e) => {
            let there = app.debug.memory().filter(|_| app.debug.view().is_some_and(|v| v.alive())).zip(at.and_then(|t| address(app, t).ok()));
            let b = there.as_ref().map(|(m, va)| read(&**m, *va, count)).unwrap_or_default();
            return if b.is_empty() { Err(e) } else { Ok(dump(&b, there.unwrap().1)) };
        }
    };
    let b = bytes(app, &s, count);
    if b.is_empty() {
        return Err(format!("{} cannot be read", called(app, &s)));
    }
    let less = if b.len() < count { format!("\nOnly 0x{:X} bytes can be read here", b.len()) } else { String::new() };
    Ok(format!("{} in {}\n{}{less}", called(app, &s), clean(&app.docs[s.doc].name), dump(&b, s.va.unwrap_or(s.at))))
}

fn tree(n: &Node, depth: usize, slide: u64, va: &dyn Fn(u64) -> Option<u64>, left: &mut usize, out: &mut String) {
    if *left == 0 {
        return;
    }
    *left -= 1;
    let at = va(n.range.start).map_or(n.range.start, |va| va.wrapping_add(slide));
    *out += &format!("{}{at:X}  {} {} = {}\n", "  ".repeat(depth), clean(&n.ty), clean(&n.name), clean(&n.value));
    n.children.iter().for_each(|c| tree(c, depth + 1, slide, va, left, out));
}

pub fn read_type(app: &App, at: &str, ty: &str) -> Result<String, String> {
    let s = spot(app, Some(at))?;
    let d = &app.docs[s.doc];
    let t = types::parse::expr(ty, &d.know.types)?;
    let n = read::node(&d.env(), "", &t, s.at);
    let (mut out, mut left) = (format!("{} as {}\n", called(app, &s), read::name(&t)), 300);
    tree(&n, 0, slide(app, s.doc), &|o| d.va(o), &mut left, &mut out);
    if left == 0 {
        out += "… and more fields. Read a part of it by its own type\n";
    }
    Ok(out)
}

pub fn evaluate(app: &App, text: &str) -> Result<String, String> {
    let stale = if app.debug.view().is_some_and(|v| v.debugged() && !v.stopped()) { "\nThe program is running, so registers are those of the last stop" } else { "" };
    Ok(match value(app, text)? {
        Value::Number { v, bytes } => format!("{text} = 0x{v:X} ({v}), {bytes} bytes wide{}{stale}", meaning(app, v as u64)),
        Value::Text(t) => format!("{text} = {t:?}{stale}"),
        Value::Nothing => format!("{text} has no answer now"),
    })
}

// ---------------------------------------------------------------- Classes

/// The classes that the user sees in Classes, read from the text as it is now.
pub struct Written {
    /// The document they are about, by its place in the list and by its number.
    pub doc: usize,
    pub id: u64,
    pub home: Home,
    pub yours: Yours,
    objects: Vec<Object>,
}

pub fn written(app: &App) -> Result<Written, String> {
    written_in(app, classes::subject(app).ok_or("No file is open")?)
}

/// Those of one document.
pub fn written_in(app: &App, id: u64) -> Result<Written, String> {
    let (doc, home) = app.docs.iter().position(|d| d.id == id).zip(classes::home(app, id)).ok_or("The file was closed")?;
    let p = app.project_at(&home).ok_or("The file was closed")?;
    let types = &app.docs[doc].know.types;
    Ok(Written { doc, id, home, yours: Yours::read(&p.source, &amend::others(types), types.ptr()), objects: p.objects.clone() })
}

/// The file that classes are kept with, in words.
pub fn kept_with(app: &App, home: &Home) -> String {
    match home {
        Home::Doc(id) => app.docs.iter().find(|d| d.id == *id).map_or(String::new(), |d| clean(&d.name)),
        Home::File(p) => p.file_name().map_or(String::new(), |n| clean(&n.to_string_lossy())),
        Home::Own(_) => "nothing but this run of the program".into(),
    }
}

impl Written {
    /// An address as Classes works it out: in the document that these classes are about. The program that runs
    /// may be another one, with something else at the same place.
    pub fn address(&self, app: &App, text: &str) -> Result<u64, String> {
        let look = app.debug.look();
        let asking = Asking::new(&app.docs[self.doc], &look);
        match asking.read(text).map_err(|e| e.text).and_then(|a| asking.value(&a)).map_err(|e| format!("`{text}`: {e}"))? {
            Value::Number { v, .. } => u64::try_from(v).map_err(|_| format!("`{text}` is too large for an address")),
            _ => Err(format!("`{text}` is not a number")),
        }
    }

    /// Where an object is now. One of an earlier run is nowhere.
    fn found(&self, app: &App, o: &Object) -> Option<u64> {
        let pid = app.debug.view().filter(|v| v.alive()).map(|v| v.pid);
        (o.pid.is_none() || o.pid == pid).then(|| self.address(app, &o.at).ok()).flatten()
    }

    /// Where somebody means who wants to see an object, and in which document. What is not in that of these
    /// classes may still be somewhere else.
    pub fn place(&self, app: &App, text: &str) -> Result<(usize, u64), String> {
        let own = self.address(app, text);
        // Memory that came since the last look has an address but no place in the document.
        if app.docs[self.doc].live.is_some() {
            return Ok((self.doc, own.or_else(|_| address(app, text))?));
        }
        match own.ok().filter(|va| offset_in(app, self.doc, *va).is_some()) {
            Some(va) => Ok((self.doc, va)),
            None => spot(app, Some(text)).map(|s| (s.doc, s.va.unwrap_or(s.at))),
        }
    }
}

/// Where a document has an address.
fn offset_in(app: &App, doc: usize, va: u64) -> Option<u64> {
    let d = &app.docs[doc];
    match &d.image {
        Some(i) => i.va_to_offset(va.wrapping_sub(slide(app, doc))),
        None => Some(va).filter(|va| *va < d.len()),
    }
}

/// A place in words, by the names of one document and with that if it is a file. `called` would take the
/// program's word for an address that both have.
pub fn place_in(app: &App, doc: usize, va: u64) -> String {
    let (d, at) = (&app.docs[doc], offset_in(app, doc, va));
    if d.live.is_some() {
        return at.map_or(format!("0x{va:X}"), |at| called(app, &Spot { doc, at, va: Some(va) }));
    }
    let number = if d.image.is_some() { format!("0x{va:X}") } else { format!("offset 0x{va:X}") };
    if at.is_none() {
        return format!("{number}, which {} does not have", clean(&d.name));
    }
    let name = d.image.as_ref().and_then(|i| i.locate(va.wrapping_sub(slide(app, doc))));
    format!("{} in {}", name.map_or(number.clone(), |n| format!("{} ({number})", clean(&n))), clean(&d.name))
}

pub fn list_classes(app: &App, filter: Option<&str>, skip: usize) -> Result<String, String> {
    let w = written(app)?;
    let y = &w.yours;
    let sized = |name: &str, about: &str| format!("{}  0x{:X} bytes{about}", clean(name), y.types().get(name).map_or(0, |d| d.size));
    let own = |n: &str| {
        let open = w.objects.iter().filter(|o| o.ty == n).count();
        let locked = match y.class(n) {
            Ok(c) if c.locked.is_none() => "",
            Ok(_) => ", can only be changed in the text",
            Err(_) => ", cannot be read",
        };
        sized(n, &format!("{locked}{}", if open > 0 { format!(", {open} open") } else { String::new() }))
    };
    let mut all: Vec<(&str, &str)> = y.names().filter(|n| matches(n, filter)).map(|n| (n, "")).collect();
    // There are thousands of the others, and most are never looked for.
    if filter.is_some() {
        for l in &y.types().libs[1..] {
            all.extend(l.defs.iter().filter(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_)) && d.size > 0 && matches(&d.name, filter)).map(|d| (&*d.name, &*l.name)));
        }
    }
    let what = if filter.is_some() { "classes".into() } else { format!("classes kept with {}", kept_with(app, &w.home)) };
    let mut out = page_of(&all, skip, &what, |(n, of)| if of.is_empty() { own(n) } else { sized(n, &format!(", from {}", clean(of))) });
    if filter.is_none() && skip == 0 {
        out += "\nThose of Windows and of the debug information are only listed with a filter";
        if let Some(p) = y.problems().first() {
            out += &format!("\nSomething in the user's declarations cannot be read: {}", clean(p));
        }
        let row = |(i, o): (usize, &Object)| {
            let now = w.found(app, o).map_or(", which leads nowhere now".into(), |va| format!(", now 0x{va:X}"));
            format!("\n  {}. {} at {}{now}", i + 1, if o.ty.is_empty() { "something".into() } else { clean(&o.ty) }, clean(&o.at))
        };
        if !w.objects.is_empty() {
            out += &format!("\nOpen objects:{}", w.objects.iter().enumerate().map(row).collect::<String>());
        }
    }
    Ok(out)
}

/// The parts of a class, and the library it is from if the user has not written it.
fn parts(y: &Yours, name: &str) -> Result<(String, u32, Option<&'static str>, Vec<Piece>, Option<String>), String> {
    let why = match y.class(name) {
        Ok(c) => return Ok((c.name.clone(), c.size, c.locked, c.pieces.clone(), None)),
        Err(e) => e.to_string(),
    };
    let l = y.types().libs.iter().find(|l| l.get(name).is_some()).filter(|l| l.name != "Yours").ok_or(why.clone())?;
    let (d, types) = (l.get(name).ok_or(why.clone())?, y.types());
    let (Kind::Struct(fields) | Kind::Union(fields)) = &d.kind else { return Err(why) };
    let mut end = 0;
    let mut all = vec![];
    for f in fields {
        let part = |what, offset, size, ty: Type| Piece { what, offset, size, ty, bits: f.bits, name: f.name.to_string(), comment: String::new(), decl: 0..0, inner: vec![], locked: None };
        if f.offset > end {
            all.push(Piece { bits: None, name: String::new(), ..part(Part::Gap, end, f.offset - end, Type::Function) });
        }
        let size = types.size_of(&f.ty).min(u32::MAX as u64) as u32;
        end = end.max(f.offset.saturating_add(size));
        all.push(part(Part::Field, f.offset, size, f.ty.clone()));
    }
    Ok((d.name.to_string(), d.size, None, all, Some(l.name.clone())))
}

/// One line about a class.
struct Row<'a> {
    piece: &'a Piece,
    name: String,
    offset: u32,
    size: u32,
}

/// The rows of a class. With an object unknown bytes are shown in steps as wide as a pointer.
fn rows<'a>(pieces: &'a [Piece], path: &str, step: Option<u32>, out: &mut Vec<Row<'a>>) {
    /// More of one run say little, and `read_memory` shows them better.
    const STEPS: u32 = 64;
    for p in pieces {
        let name = if path.is_empty() || p.name.is_empty() { format!("{path}{}", p.name) } else { format!("{path}.{}", p.name) };
        let row = |offset, size| Row { piece: p, name: name.clone(), offset, size };
        match step.filter(|_| p.what == Part::Unknown) {
            Some(step) => {
                let (mut at, end) = (p.offset, p.offset + p.size);
                for _ in 0..STEPS {
                    // Pointers lie where their size divides the offset.
                    let next = (at / step + 1).saturating_mul(step).min(end);
                    if at < end {
                        out.push(row(at, next - at));
                    }
                    at = next;
                }
                if at < end {
                    out.push(row(at, end - at));
                }
            }
            None => out.push(row(p.offset, p.size)),
        }
        // Of an array these are only those of its first element.
        if !matches!(p.ty, Type::Array(..)) {
            rows(&p.inner, &name, step, out);
        }
    }
}

/// An object in memory, or in a file if no program runs.
struct Seen<'a> {
    app: &'a App,
    types: &'a Types,
    doc: usize,
    base: u64,
}

impl Seen<'_> {
    fn read(&self, va: u64, out: &mut [u8]) -> bool {
        let d = &self.app.docs[self.doc];
        if d.live.is_some() {
            return self.app.debug.memory().is_some_and(|m| m.read(va, out) == out.len());
        }
        let b = offset_in(self.app, self.doc, va).map(|at| d.buffer.view().slice(at..at.saturating_add(out.len() as u64).min(d.len())));
        b.filter(|b| b.len() == out.len()).map(|b| out.copy_from_slice(&b)).is_some()
    }

    /// What a field holds, on one line.
    fn value(&self, r: &Row) -> Option<String> {
        let read = |va: u64, out: &mut [u8]| self.read(va, out);
        let h = Holds { types: self.types, read: &read };
        let t = Thing { bits: r.piece.bits, ..Thing::at(r.piece.ty.clone(), self.base.wrapping_add(r.offset as u64)) };
        if !self.read(t.at?, &mut [0]) {
            return Some("cannot be read".into());
        }
        let text = source::values::short(&h, &self.app.docs[self.doc], &t)?;
        // Where a pointer leads is worth as much as what is there.
        if let Some(va) = h.pointer(&t).filter(|va| *va != 0) {
            return Some(format!("0x{va:X}{}", text.strip_prefix(&format!("{va:X}")).map_or_else(|| format!(" {text}"), String::from)));
        }
        // Somebody may have taken an address for a number.
        let number = source::values::number_of(&h, &t).filter(|_| r.size == self.types.ptr() as u32).zip(h.raw(&t)).filter(|n| n.1 > 0xFFFF);
        Some(number.map_or(text.clone(), |(hex, n)| format!("{text} ({hex}{})", meaning(self.app, n))))
    }

    /// What unknown bytes may be, as Classes says it.
    fn hint(&self, va: u64, b: &[u8]) -> String {
        let ptr = self.types.ptr();
        let d = &self.app.docs[self.doc];
        let (view, memory, look) = (self.app.debug.view(), self.app.debug.memory(), self.app.debug.look());
        if let Some((v, m)) = view.as_ref().zip(memory.as_ref()).filter(|_| d.live.is_some()) {
            let eyes = Eyes { view: v, image: d.image.as_deref(), doc: Some(d), moment: look.moment, ev: None, memory: Some(&**m as &dyn Memory), bytes: None, session: None, locked: "", missing: "" };
            let mut cache = guess::Cache::default();
            let mut say = |at: usize, b: &[u8]| guess::hint(&mut cache, &eyes, va + at as u64, b, ptr).map(|h| format!("  maybe {}: {}", clean(&h.types(", ")), clean(&h.text)));
            // Two small ones may lie where one pointer would.
            let all = say(0, b).or_else(|| (b.len() == 8).then(|| [0, 4].iter().filter_map(|&i| say(i, &b[i..i + 4])).collect()));
            if let Some(all) = all.filter(|t| !t.is_empty()) {
                return all;
            }
        }
        if b.len() != ptr as usize {
            return String::new();
        }
        let mut n = [0; 8];
        n[..b.len()].copy_from_slice(b);
        let to = u64::from_le_bytes(n);
        match locate(self.app, to).filter(|_| to > 0xFFFF) {
            Some(_) => format!("  maybe a pointer to 0x{to:X}{}", meaning(self.app, to)),
            None => String::new(),
        }
    }
}

/// Each part of a class on a line, with what an object holds there.
fn told(r: &Row, seen: Option<&Seen>) -> String {
    let (p, at) = (r.piece, format!("+{:<4X}", r.offset));
    let mut out = match p.what {
        Part::Gap => format!("{at} padding, 0x{:X} bytes", r.size),
        Part::Unknown => {
            // A name by the offset says nothing that is not there already.
            let name = if amend::automatic(&p.name, p.offset) || p.name.is_empty() || r.offset != p.offset { String::new() } else { format!(" {}", clean(&p.name)) };
            let Some(s) = seen.filter(|_| r.size <= 8) else { return format!("{at} unknown{name}, 0x{:X} bytes{}", r.size, remark(p)) };
            let (mut b, va) = (vec![0; r.size as usize], s.base.wrapping_add(r.offset as u64));
            if s.read(va, &mut b) { format!("{at} unknown{name} {}{}", hex(&b), s.hint(va, &b)) } else { format!("{at} unknown{name}, cannot be read") }
        }
        Part::Table => format!("{at} table of virtual functions"),
        Part::Base => format!("{at} base {}", clean(&read::name(&p.ty))),
        Part::Field => {
            let ty = clean(&read::name(&p.ty));
            // The stars belong to the name in C.
            let plain = ty.trim_end_matches('*');
            format!("{at} {} {}{}{}", plain.trim_end(), &ty[plain.len()..], clean(&r.name), p.bits.map_or(String::new(), |b| format!(" : {}", b.1)))
        }
    };
    if !matches!(p.what, Part::Gap | Part::Unknown) && let Some(v) = seen.and_then(|s| s.value(r)) {
        out += &format!(" = {}", clean(&v));
    }
    if r.offset == p.offset { out + &remark(p) } else { out }
}

fn remark(p: &Piece) -> String {
    if p.comment.is_empty() { String::new() } else { format!("  // {}", clean(&p.comment)) }
}

/// A class as it stands in the text, without an object.
pub fn layout(y: &Yours, name: &str) -> Result<String, String> {
    let (name, size, _, pieces, _) = parts(y, name)?;
    let mut all = vec![];
    rows(&pieces, "", None, &mut all);
    Ok(page_of(&all, 0, &format!("{}, 0x{size:X} bytes. Its parts", clean(&name)), |r| told(r, None)))
}

pub fn read_class(app: &App, name: &str, at: Option<&str>, skip: usize) -> Result<String, String> {
    let w = written(app)?;
    let y = &w.yours;
    let (name, size, locked, pieces, from) = parts(y, name.trim())?;
    let mut about = format!("{}, 0x{size:X} bytes", clean(&name));
    if let Some(l) = from {
        about += &format!(", from {}. To change it, declare it under another name", clean(&l));
    }
    if let Some(why) = locked {
        about += &format!(". It can only be changed as a whole: {why}");
    }
    let there = match at {
        Some(t) => Some(w.place(app, t)?),
        None => w.objects.iter().filter(|o| o.ty == name).find_map(|o| w.found(app, o)).map(|va| (w.doc, va)),
    };
    let seen = there.map(|(doc, base)| Seen { app, types: y.types(), doc, base });
    about += &match &seen {
        Some(s) => {
            let gone = if s.read(s.base, &mut [0]) { "" } else { ", where the memory cannot be read" };
            format!("\nAt {}{gone}", place_in(app, s.doc, s.base))
        }
        None => "\nNo object of it is open. Give `at` to see values".into(),
    };
    let mut all = vec![];
    rows(&pieces, "", seen.as_ref().map(|_| y.types().ptr().max(1) as u32), &mut all);
    // Whoever has to change it in its text needs to see that.
    let only = |c: &Class| c.locked.is_some() || c.union || c.pieces.iter().any(|p| p.locked.is_some() || p.bits.is_some() || !p.inner.is_empty());
    let text = y.class(&name).ok().filter(|c| skip == 0 && only(c)).and_then(|c| y.source().get(c.range.clone()));
    let text = text.map_or(String::new(), |t| format!("\nIts text, since `edit_class` cannot change all of it:\n{}", t.trim()));
    Ok(format!("{about}\n{}{text}", page_of(&all, skip, "parts", |r| told(r, seen.as_ref()))))
}

// ---------------------------------------------------------------- Code

/// Where the function around a place begins.
pub fn function(app: &App, s: &Spot) -> Result<Spot, String> {
    let d = &app.docs[s.doc];
    let start = d.va(s.at).and_then(|va| source::function_at(d, va)).and_then(|va| d.image.as_ref()?.va_to_offset(va));
    start.map(|at| spot_of(app, s.doc, at)).ok_or_else(|| format!("There is no code at {}", called(app, s)))
}

pub fn disassemble(app: &App, at: Option<&str>, count: usize, whole: bool) -> Result<String, String> {
    let mut s = spot(app, at)?;
    if whole {
        s = function(app, &s)?;
    }
    let text = listing(app, &s, count);
    if text.is_empty() {
        return Err(format!("There is nothing to read at {}", called(app, &s)));
    }
    Ok(format!("{} in {}. > is the next instruction of the program, * a breakpoint\n{text}", called(app, &s), clean(&app.docs[s.doc].name)))
}

/// Pseudocode with the address of the instruction that each line begins with.
pub fn pseudocode(p: &crate::re::decompile::Pseudo, slide: u64) -> String {
    let (mut out, mut at) = (String::new(), 0);
    let mut marks = p.marks.iter().peekable();
    for line in p.text.split_inclusive('\n') {
        let end = at + line.len() as u32;
        let mut va = None;
        while let Some(m) = marks.next_if(|m| m.range.start < end) {
            va = va.or(m.at);
        }
        out += &format!("{:>12} | {line}", va.map_or(String::new(), |va| format!("{:X}", va.wrapping_add(slide))));
        at = end;
    }
    out
}

pub fn symbols(app: &App, filter: Option<String>, kind: String, skip: usize) -> Result<Work, String> {
    let i = file(app)?;
    let (d, slide) = (&app.docs[i], slide(app, i));
    let (image, name) = (d.image.clone().ok_or("hexed does not know this format, so there are no names")?, clean(&d.name));
    Ok(Box::new(move |_| {
        let code = |va| image.section_of(va).is_some_and(|s| s.exec);
        let wanted = |s: &&crate::re::image::Symbol| match kind.as_str() {
            "import" => s.kind == SymbolKind::Import,
            "export" => s.kind == SymbolKind::Export,
            "function" => s.kind != SymbolKind::Import && code(s.va),
            "data" => s.kind != SymbolKind::Import && !code(s.va),
            _ => true,
        };
        let row = |s: &crate::re::image::Symbol| {
            let kind = match s.kind {
                SymbolKind::Import => "import",
                SymbolKind::Export => "export",
                SymbolKind::Symbol => if code(s.va) { "function" } else { "data" },
            };
            format!("{:X}  {kind:<8} {}{}", s.va.wrapping_add(slide), clean(&s.name), if s.detail.is_empty() { String::new() } else { format!("  ({})", clean(&s.detail)) })
        };
        let all: Vec<_> = image.symbols.iter().filter(wanted).filter(|s| matches(&s.name, filter.as_deref()) || matches(&s.detail, filter.as_deref())).collect();
        Ok(page_of(&all, skip, &format!("names in {name}"), |s| row(s)))
    }))
}

/// Slow work, for a job.
pub type Work = Box<dyn FnOnce(&crate::core::jobs::Token) -> Result<String, String> + Send>;

pub fn strings(app: &App, filter: Option<&str>, skip: usize) -> Result<Work, String> {
    let i = file(app)?;
    let (d, slide, filter) = (&app.docs[i], slide(app, i), filter.map(String::from));
    let (snap, image, name) = (d.buffer.snapshot(), d.image.clone(), clean(&d.name));
    Ok(Box::new(move |t| {
        let hits = strings::extract(&snap, 5, t);
        let at = |o: u64| image.as_ref().and_then(|i| i.offset_to_va(o)).map_or_else(|| format!("offset:0x{o:X}"), |va| format!("{:X}", va.wrapping_add(slide)));
        let all: Vec<String> = hits.iter().filter(|h| matches(&h.text, filter.as_deref())).map(|h| format!("{}  {}{:?}", at(h.offset), if h.wide { "utf16 " } else { "" }, h.text)).collect();
        Ok(page(&all, skip, &format!("texts in {name}")))
    }))
}

pub fn search(app: &App, pattern: &str, mode: &str, live: bool, skip: usize) -> Result<Work, String> {
    let i = if live { memory(app).ok_or("There is no program to look into, or its memory was not shown yet")? } else { file(app)? };
    let mode = match mode {
        "text" => search::Mode::Text,
        "utf16" => search::Mode::Utf16,
        "regex" => search::Mode::Regex,
        _ => search::Mode::Hex,
    };
    let p = Pattern::parse(mode, pattern, false).map_err(|e| if e.is_empty() { "The pattern is empty".into() } else { format!("The pattern cannot be read: {e}") })?;
    let (d, slide) = (&app.docs[i], slide(app, i));
    let (snap, image, name) = (d.buffer.snapshot(), d.image.clone(), clean(&d.name));
    Ok(Box::new(move |t| {
        let found = search::find_all(&snap, &p, t);
        let row = |m: &search::Match| {
            let va = image.as_ref().and_then(|i| i.offset_to_va(m.start));
            let at = va.map_or_else(|| format!("offset:0x{:X}", m.start), |va| format!("{:X}", va.wrapping_add(slide)));
            let near = va.and_then(|va| image.as_ref()?.locate(va)).map_or(String::new(), |n| format!("  {}", clean(&n)));
            format!("{at}{near}  {}", hex(&snap.slice(m.start..(m.start + m.len.clamp(1, 16)).min(snap.len()))))
        };
        // Only what is told needs to be put into words.
        let skip = skip.min(found.len());
        let shown: Vec<String> = found.iter().skip(skip).take(PAGE).map(row).collect();
        let more = found.len() - skip - shown.len();
        Ok(if found.is_empty() { format!("Not found in {name}") } else { format!("{} matches in {name}\n{}{}", found.len(), shown.join("\n"), if more > 0 { format!("\n… {more} more: use skip={}", skip + shown.len()) } else { String::new() }) })
    }))
}

pub fn references(app: &App, at: Option<&str>) -> Result<Work, String> {
    let mut s = spot(app, at)?;
    let mut slide = slide(app, s.doc);
    // The file tells the same as the memory of the program, and is much smaller.
    if app.docs[s.doc].live.is_some() && let Some(va) = s.va {
        let look = app.debug.look();
        let own = app.docs.iter().enumerate().filter(|(_, d)| d.live.is_none()).find_map(|(i, d)| Some((i, d.image.as_ref()?.va_to_offset(va.wrapping_sub(look.on(d).slide))?)));
        if let Some((i, at)) = own {
            (s, slide) = (Spot { doc: i, at, va: Some(va) }, look.on(&app.docs[i]).slide);
        }
    }
    let d = &app.docs[s.doc];
    let va = d.va(s.at).ok_or("This file has no addresses, so nothing in it can refer to one")?;
    let find = crate::ui::app::references(d, va).ok_or("This file has no addresses, so nothing in it can refer to one")?;
    let (image, what, name) = (d.image.clone(), called(app, &s), clean(&d.name));
    Ok(Box::new(move |t| {
        let row = |x: &crate::re::xref::Xref| {
            let near = image.as_ref().and_then(|i| i.locate(x.va)).map_or(String::new(), |n| format!("  in {}", clean(&n)));
            format!("{:X}{near}  {}", x.va.wrapping_add(slide), clean(&x.text))
        };
        let all: Vec<String> = find(t).iter().map(row).collect();
        Ok(page(&all, 0, &format!("references to {what} in {name}")))
    }))
}

// ---------------------------------------------------------------- The program

/// The program, also if it is only looked at.
pub fn alive(app: &App) -> Result<Arc<View>, String> {
    app.debug.view().filter(|v| v.alive()).ok_or("No program is being debugged. Use `launch` to start the active file".into())
}

/// The program, if the debugger has it.
pub fn debugged(app: &App) -> Result<Arc<View>, String> {
    let v = alive(app)?;
    if v.looks { Err(format!("The program is only looked at, not debugged. Use `attach` with process {} first", v.pid)) } else { Ok(v) }
}

/// Whether a breakpoint at a place could do something. Those that are kept stay as they are while their program
/// is only looked at.
pub fn reachable(app: &App, p: &Place) -> Result<(), String> {
    match app.debug.view().filter(|v| v.only_looks_at(p)) {
        Some(_) => debugged(app).map(|_| ()),
        None => Ok(()),
    }
}

pub fn stopped(app: &App) -> Result<Arc<View>, String> {
    let v = debugged(app)?;
    if v.stopped() { Ok(v) } else { Err("The program is running. Use `pause` or `wait_for_stop` first".into()) }
}

pub fn registers(app: &App, all: bool) -> Result<String, String> {
    let v = stopped(app)?;
    let mut out = format!("Thread {}\n", v.thread);
    for r in v.registers.iter().filter(|r| r.group == Group::General) {
        out += &format!("{} = {:X}{}{}\n", r.name, r.value, if r.changed { " (changed)" } else { "" }, meaning(app, r.value as u64));
    }
    let flags: Vec<String> = v.registers.iter().filter(|r| r.group == Group::Flags).map(|r| format!("{}={:X}", r.name, r.value)).collect();
    out += &format!("{}\n", flags.join(" "));
    if all {
        for r in v.registers.iter().filter(|r| !matches!(r.group, Group::General | Group::Flags)) {
            out += &format!("{} = {:X}\n", r.name, r.value);
        }
    }
    Ok(out)
}

pub fn stack(app: &App, count: usize) -> Result<String, String> {
    let v = stopped(app)?;
    let (sp, size) = (v.sp().ok_or("The stack pointer is not known")?, v.arch.ptr_size());
    let m = app.debug.memory().ok_or("The memory cannot be read")?;
    let mut out = calls(app, &v, 40);
    out += "Values at the stack pointer:\n";
    for (i, c) in read(&*m, sp, count * size).chunks_exact(size).enumerate() {
        let mut b = [0; 8];
        b[..size].copy_from_slice(c);
        let n = u64::from_le_bytes(b);
        out += &format!("  +{:<3X} {:X}  {n:X}{}\n", i * size, sp + (i * size) as u64, meaning(app, n));
    }
    Ok(out)
}

pub fn threads(app: &App) -> Result<String, String> {
    let v = alive(app)?;
    let row = |t: &crate::dbg::Thread| {
        let mut out = format!("{} {}  {}", if t.id == v.thread && !v.looks { "*" } else { " " }, t.id, locate(app, t.ip).map_or(format!("0x{:X}", t.ip), |s| called(app, &s)));
        if !t.name.is_empty() {
            out += &format!("  {:?}", clean(&t.name));
        }
        if t.held || t.suspended {
            out += if t.held { "  held by the user" } else { "  suspended" };
        }
        if let Some(w) = t.waits {
            out += &format!("  waits for thread {w}");
        }
        out
    };
    let what = if v.looks { "Each with where it began, since only the debugger knows where it is" } else { "* is the selected one" };
    Ok(format!("{what}\n{}", v.threads.iter().map(row).collect::<Vec<_>>().join("\n")))
}

pub fn modules(app: &App, filter: Option<&str>) -> Result<String, String> {
    let v = alive(app)?;
    let all: Vec<String> = v.modules.iter().filter(|m| matches(&m.name, filter)).map(|m| format!("{:X}..{:X}  {}  {}", m.base, m.base + m.size, clean(&m.name), path(&m.path))).collect();
    Ok(page(&all, 0, "modules"))
}

pub fn memory_map(app: &App, filter: &str, skip: usize) -> Result<String, String> {
    let v = alive(app)?;
    let wanted = |r: &&crate::dbg::Region| match filter {
        "image" => r.kind == RegionKind::Image,
        "private" => r.kind == RegionKind::Private,
        "stack" => r.kind == RegionKind::Stack,
        "heap" => r.kind == RegionKind::Heap,
        "mapped" => r.kind == RegionKind::Mapped,
        "executable" => r.exec,
        _ => true,
    };
    let row = |r: &crate::dbg::Region| {
        let on = |b, c| if b { c } else { '-' };
        let of = v.module_at(r.range.start).map_or(String::new(), |m| format!("  {}", clean(&m.name)));
        format!("{:X}..{:X}  {}{}{}{}  {:?}{of}", r.range.start, r.range.end, on(r.read, 'r'), on(r.write, 'w'), on(r.exec, 'x'), if r.guard { " guard" } else { "" }, r.kind)
    };
    let all: Vec<String> = v.regions.iter().filter(wanted).map(row).collect();
    Ok(page(&all, skip, "regions"))
}

/// A place that may not be loaded yet.
pub fn placed(app: &App, p: &Place) -> String {
    let va = app.debug.view().filter(|v| v.alive()).and_then(|v| v.address(p));
    let text = match p {
        Place::Address(a) => format!("0x{a:X}"),
        Place::Module(m, rva) => {
            let of_file = || app.docs.iter().enumerate().find(|(_, d)| d.live.is_none() && d.name.eq_ignore_ascii_case(m)).and_then(|(i, d)| Some(spot_of(app, i, d.image.as_ref().and_then(|x| x.va_to_offset(x.base.wrapping_add(*rva)))?)));
            return va.and_then(|va| locate(app, va)).or_else(of_file).map_or(format!("{m}+0x{rva:X}"), |s| called(app, &s));
        }
        Place::Export(m, n) => format!("{m}!{}", clean(n)),
        Place::Path(t) => clean(t),
        Place::Anywhere => "anywhere".into(),
    };
    va.map_or(text.clone(), |va| if matches!(p, Place::Address(_)) { locate(app, va).map_or(text, |s| called(app, &s)) } else { format!("{text} (0x{va:X})") })
}

/// A breakpoint in one line.
pub fn point(app: &App, n: u32, b: &Breakpoint, armed: Option<&Armed>) -> String {
    let kind = debug::kind(b.trigger);
    let mut out = format!("{n}. {}{}", if kind.is_empty() { String::new() } else { format!("{kind} at ") }, placed(app, &b.place));
    if !b.enabled {
        out += ", off";
    }
    if !b.condition.is_empty() {
        out += &format!(", when {}", clean(&b.condition));
    }
    match b.then {
        Then::Stop => {}
        Then::Log => out += &if b.log.is_empty() { ", logs the call and goes on".into() } else { format!(", logs \"{}\" and goes on", clean(&b.log)) },
        Then::Pass => out += ", goes on",
    }
    if b.once {
        out += ", once";
    }
    if let Some(a) = armed {
        out += &format!(", reached {} times", a.hits);
        if !a.error.is_empty() {
            out += &format!(". Does not work: {}", a.error);
        } else if a.address.is_none() && b.place != Place::Anywhere {
            out += ". Waits for its module to be loaded";
        }
    }
    out
}

/// All breakpoints with the numbers that the tools use.
pub fn points(app: &App) -> Vec<(u32, Breakpoint, Option<Armed>)> {
    match app.debug.view().filter(|v| v.debugged()) {
        Some(v) => v.breakpoints.iter().map(|b| (b.id, b.spec.clone(), Some(b.clone()))).collect(),
        None => app.debug.breakpoints.iter().enumerate().map(|(i, b)| (i as u32 + 1, b.clone(), None)).collect(),
    }
}

pub fn breakpoints(app: &App) -> String {
    let all: Vec<String> = points(app).iter().map(|(n, b, a)| point(app, *n, b, a.as_ref())).collect();
    let note = if app.debug.looks() && !all.is_empty() { "\nNone of them does anything while the program is only looked at" } else { "" };
    page(&all, 0, "breakpoints") + note
}

pub fn log(app: &App, count: usize, filter: Option<&str>) -> String {
    let j = app.debug.look().journal;
    // What was only learned in passing is no news.
    let told = |e: &&crate::dbg::Entry| !matches!(e.what, What::Branch { .. } | What::Went { .. } | What::Return { .. });
    let row = |e: &crate::dbg::Entry| format!("{:.3}s thread {}  {}{}", e.micros as f64 / 1e6, e.thread, clean(&j.line(e)), if e.times > 1 { format!("  ({} times)", e.times) } else { String::new() });
    // Every row has to be put into words to be searched, and the window waits for it.
    const FAR: usize = 20_000;
    let mut all: Vec<String> = j.rows().rev().filter(told).take(FAR).map(row).filter(|r| matches(r, filter)).take(count).collect();
    all.reverse();
    if all.is_empty() { format!("Nothing{} in the last {FAR} entries of the log", if filter.is_some() { " like that" } else { "" }) } else { all.join("\n") }
}

/// The instructions that some bytes make at a place.
pub fn code(app: &App, s: &Spot, b: &[u8]) -> String {
    let d = &app.docs[s.doc];
    let arch = d.arch().0;
    if arch.is_x86() {
        let mut f = disasm::formatter(None);
        let one = |i: Instruction| {
            let mut t = String::new();
            f.format(&i, &mut t);
            t
        };
        return listed(Decoder::with_ip(disasm::bitness(arch), b, s.va.unwrap_or(s.at), DecoderOptions::NONE).iter().map(one));
    }
    let snap = Snapshot::from_vec(b.to_vec());
    listed(disasm::disassemble(&snap, None, d.mode(), 0, b.len()).iter().map(|i| i.text()))
}

/// Instructions in a row, and how many there is no room for.
fn listed(mut all: impl Iterator<Item = String>) -> String {
    let first: Vec<String> = all.by_ref().take(64).collect();
    let more = all.count();
    first.join("; ") + &if more > 0 { format!(" … and {more} more instructions that are not shown") } else { String::new() }
}
