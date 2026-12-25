//! The tools that only read.
use super::places::*;
use crate::{
    core::{ask::Value, buffer::Snapshot, search::{self, Pattern}},
    dbg::{Armed, Breakpoint, Group, Place, RegionKind, Status, Then, View, What, moment::When},
    re::{
        disasm,
        image::SymbolKind,
        phrase,
        strings,
        sym::DebugState,
        template::Node,
        types::{self, read},
    },
    ui::{app::App, debug, source},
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
        let what = if d.live.is_some() { "memory of the debugged program".into() } else { d.buffer.path.as_ref().map_or("not on disk".into(), |p| path(p)) };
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
    let attached = matches!(app.debug.state.origin, Some(debug::Origin::Attach(_)));
    let program = v.program.file_name().map_or("the program".into(), |n| n.to_string_lossy().into_owned());
    let mut out = format!("{program}, process {}: {}\n", v.pid, debug::describe(v, attached).0);
    if let Status::Failed(why) = &v.status {
        out += &format!("{why}\n");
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
    if !d.project.source.trim().is_empty() {
        out += &format!("The user's C declarations:\n{}\n", d.project.source);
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
    let stale = if app.debug.view().is_some_and(|v| v.alive() && !v.stopped()) { "\nThe program is running, so registers are those of the last stop" } else { "" };
    Ok(match value(app, text)? {
        Value::Number { v, bytes } => format!("{text} = 0x{v:X} ({v}), {bytes} bytes wide{}{stale}", meaning(app, v as u64)),
        Value::Text(t) => format!("{text} = {t:?}{stale}"),
        Value::Nothing => format!("{text} has no answer now"),
    })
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
    let i = if live { memory(app).ok_or("No program is being debugged, or its memory was not shown yet")? } else { file(app)? };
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

pub fn alive(app: &App) -> Result<Arc<View>, String> {
    app.debug.view().filter(|v| v.alive()).ok_or("No program is being debugged. Use `launch` to start the active file".into())
}

pub fn stopped(app: &App) -> Result<Arc<View>, String> {
    let v = alive(app)?;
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
        let mut out = format!("{} {}  {}", if t.id == v.thread { "*" } else { " " }, t.id, locate(app, t.ip).map_or(format!("0x{:X}", t.ip), |s| called(app, &s)));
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
    Ok(format!("* is the selected one\n{}", v.threads.iter().map(row).collect::<Vec<_>>().join("\n")))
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
    match app.debug.view().filter(|v| v.alive()) {
        Some(v) => v.breakpoints.iter().map(|b| (b.id, b.spec.clone(), Some(b.clone()))).collect(),
        None => app.debug.breakpoints.iter().enumerate().map(|(i, b)| (i as u32 + 1, b.clone(), None)).collect(),
    }
}

pub fn breakpoints(app: &App) -> String {
    let all: Vec<String> = points(app).iter().map(|(n, b, a)| point(app, *n, b, a.as_ref())).collect();
    page(&all, 0, "breakpoints")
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
