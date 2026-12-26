//! Values that are written: into the program, or into the file that is looked at.
use super::{ELSE, Step, address, read};
use crate::{
    dbg::{Command, SharedMemory, View, moment::When},
    re::types::{Field, Kind, Prim, Type, Types, parse},
    ui::{app::App, classes::{model::Pinned, objects}, doc::Doc, live},
};
use eframe::egui::Context;
use std::collections::HashMap;

const MOVED: &str = "The object moved. Look again";
const ENDED: &str = "The program has ended";
const THEN: &str = "Go back to now first";
const READS: &str = "Windows does not let hexed write there";
/// Seconds until a written value has to be there.
const THERE: f64 = 0.2;

/// Something written to a program, which only says in its log when that has failed.
pub(super) struct Written {
    pid: u32,
    va: u64,
    is: Vec<u8>,
    at: f64,
    /// The stop it was written at, if the program stood.
    stop: Option<u64>,
}

/// A document never has the same generation twice, also when its bytes are again what they were. This says
/// which one it is like after a step was taken back.
#[derive(Default)]
pub(super) struct Files {
    /// Before the step that led to a generation.
    before: HashMap<(u64, u64), u64>,
    like: HashMap<(u64, u64), u64>,
}

impl Files {
    fn like(&self, doc: u64, generation: u64) -> u64 {
        self.like.get(&(doc, generation)).copied().unwrap_or(generation)
    }
}

/// Where a value goes.
enum Way {
    /// Offset in the document of a file.
    File(usize, u64),
    /// Offset in the document of the memory. `live::writes` sends it, and the bytes show it at once.
    Memory(usize, u64),
    /// Nothing but the program itself. While it runs its document is not up to date.
    Program,
}

/// The offsets that `n` bytes at an address have, if they lie together there.
fn together(n: usize, offset: impl Fn(u64) -> Option<u64>, va: u64) -> Option<u64> {
    let (from, last) = (offset(va)?, offset(va.checked_add(n as u64 - 1)?)?);
    (last.wrapping_sub(from) == n as u64 - 1).then_some(from)
}

/// Which way bytes of the program go that are these until then. Another thread may have changed them since its
/// document was read, and that sends no more than what is new in it.
fn way(app: &App, va: u64, was: &[u8]) -> Way {
    let memory = app.docs.iter().position(|d| Some(d.id) == app.debug.memory_doc).filter(|_| app.debug.view().is_some_and(|v| v.stopped()));
    memory.and_then(|i| Some(Way::Memory(i, live::holds(&app.docs[i], va, was)?))).unwrap_or(Way::Program)
}

/// The first address from which on nothing is written while the program is only looked at: the debugger opens a
/// page that is closed to the program itself, and looking does not. What is not known by now is tried.
fn closed(v: &View, va: u64, n: usize) -> Option<u64> {
    let end = va.saturating_add(n as u64);
    v.regions.iter().filter(|_| v.looks).find(|r| r.range.start < end && va < r.range.end && (!r.write || r.guard)).map(|r| r.range.start.max(va))
}

fn unwritten(at: u64) -> String {
    format!("The memory at {at:X} cannot be written")
}

/// Whether a value can be written, without doing it: which way, what is there now and what will be.
pub(super) fn possible(app: &App, p: &Pinned) -> Result<(), String> {
    prepared(app, p).map(|_| ())
}

fn prepared(app: &App, p: &Pinned) -> Result<(Way, Vec<u8>, Vec<u8>), String> {
    let ended = || if p.pid.is_some() { ENDED.to_string() } else { "The file was closed".into() };
    let i = app.docs.iter().position(|d| d.id == p.doc).ok_or_else(ended)?;
    let d = &app.docs[i];
    let n = p.is.len();
    if n == 0 {
        return Err("There is nothing to write".into());
    }
    let (way, now) = if d.live.is_none() {
        let slide = objects::look(app, d).on(d).slide;
        if p.pid.is_some() || !found(app, d, p) {
            return Err(MOVED.into());
        }
        let Some(at) = d.image.as_ref().and_then(|i| together(n, |va| i.va_to_offset(va.wrapping_sub(slide)), p.va)) else { return Err("The file does not have these bytes".into()) };
        (Way::File(i, at), d.buffer.view().slice(at..at + n as u64).into_owned())
    } else {
        let (Some(view), Some(memory)) = (app.debug.view().filter(|v| v.alive()), app.debug.memory()) else { return Err(ENDED.into()) };
        if app.debug.past.when != When::Now {
            return Err(THEN.into());
        }
        if view.readonly {
            return Err(READS.into());
        }
        if p.pid != Some(view.pid) || !found(app, d, p) {
            return Err(MOVED.into());
        }
        if let Some(at) = closed(&view, p.va, n) {
            return Err(unwritten(at));
        }
        let now = there(&memory, p.va, n).ok_or_else(|| format!("The memory at {:X} cannot be read", p.va))?;
        (way(app, p.va, &now), now)
    };
    if now.len() != n {
        return Err("The file does not have these bytes".into());
    }
    let is = match p.bits {
        // The others in the same number are what they are by now.
        Some((from, width)) => {
            let mask = (if width >= 64 { u64::MAX } else { (1 << width) - 1 }).checked_shl(from as u32).unwrap_or(0).to_le_bytes();
            now.iter().zip(&p.is).enumerate().map(|(i, (now, is))| { let m = mask.get(i).copied().unwrap_or(0); now & !m | is & m }).collect()
        }
        None => p.is.clone(),
    };
    Ok((way, now, is))
}

fn there(memory: &SharedMemory, va: u64, n: usize) -> Option<Vec<u8>> {
    let mut out = vec![0; n];
    (memory.read(va, &mut out) == n).then_some(out)
}

/// Write a value to where it was seen. Anything else than what the user looked at is left alone.
pub(super) fn write(app: &mut App, ctx: &Context, p: &Pinned) -> Result<(), String> {
    if app.debug.past.when == When::Now {
        // What was typed into the bytes came first.
        app.flush_writes();
    }
    let (way, was, is) = prepared(app, p)?;
    if was == is {
        return Ok(());
    }
    match way {
        Way::File(i, at) => {
            let d = &mut app.docs[i];
            let before = d.buffer.generation;
            d.write(at, &is, false, ctx.input(|i| i.time));
            let (doc, generation) = (d.id, d.buffer.generation);
            let h = &mut app.classes.history;
            let before = h.files.like(doc, before);
            h.files.before.insert((doc, generation), before);
            h.record(Step::File { doc, generation });
        }
        way => {
            let Some(pid) = p.pid else { return Err(MOVED.into()) };
            put(app, ctx, way, pid, p.va, &was, &is);
            app.classes.history.record(Step::Bytes { pid, va: p.va, was, is });
        }
    }
    Ok(())
}

fn put(app: &mut App, ctx: &Context, way: Way, pid: u32, va: u64, was: &[u8], is: &[u8]) {
    let now = ctx.input(|i| i.time);
    let stop = app.debug.view().filter(|v| v.stopped()).map(|v| v.stop);
    match way {
        Way::Memory(i, at) => {
            app.docs[i].write(at, is, false, now);
            app.flush_writes();
        }
        _ => {
            for (i, (was, is)) in was.iter().zip(is).enumerate().filter(|(_, (a, b))| a != b) {
                app.program.edits.note(va.wrapping_add(i as u64), *was, *is);
            }
            app.send(Command::Write(va, is.to_vec()));
        }
    }
    let all = &mut app.classes.history.written;
    all.retain(|w| w.va != va);
    all.push(Written { pid, va, is: is.to_vec(), at: now, stop });
    ctx.request_repaint_after_secs(THERE as f32);
}

/// Why a step was not taken back.
pub(super) enum No {
    /// It never can be again.
    Lost(&'static str),
    /// Something else comes first, and then it can be.
    Wait(&'static str),
}

/// Put back what was there before a step, as long as nobody else has written there.
pub(super) fn back(app: &mut App, ctx: &Context, pid: u32, va: u64, from: &[u8], to: &[u8]) -> Result<(), No> {
    let Some(memory) = app.debug.memory().filter(|_| app.debug.view().is_some_and(|v| v.alive() && v.pid == pid)) else { return Err(No::Lost(ENDED)) };
    // What is shown is a picture of another moment. Written into that, it would only be thrown away.
    if app.debug.past.when != When::Now {
        return Err(No::Wait(THEN));
    }
    if app.debug.view().is_some_and(|v| v.readonly) {
        return Err(No::Wait(READS));
    }
    app.flush_writes();
    // One that was just written may not have reached the program yet.
    let on_its_way = app.classes.history.written.iter().any(|w| w.pid == pid && w.va == va && w.is == from);
    if !on_its_way && there(&memory, va, from.len()).as_deref() != Some(from) {
        return Err(No::Lost(ELSE));
    }
    put(app, ctx, way(app, va, from), pid, va, from, to);
    Ok(())
}

/// Take a step in a file back, or do it again, if nothing else was done to it since.
pub(super) fn file(app: &mut App, ctx: &Context, doc: u64, generation: u64, redo: bool) -> Result<(), No> {
    let Some(d) = app.docs.iter_mut().find(|d| d.id == doc) else { return Err(No::Lost("The file was closed")) };
    let files = &mut app.classes.history.files;
    let before = files.before.get(&(doc, generation)).copied();
    let (from, to) = if redo { (before, Some(generation)) } else { (Some(generation), before) };
    if from != Some(files.like(doc, d.buffer.generation)) || !d.undo(redo, ctx.input(|i| i.time)) {
        return Err(No::Lost(ELSE));
    }
    if let Some(to) = to {
        files.like.insert((doc, d.buffer.generation), to);
    }
    Ok(())
}

/// See whether what was written is there.
pub(super) fn tend(app: &mut App, ctx: &Context) {
    if app.classes.history.written.is_empty() {
        return;
    }
    let (view, memory, now) = (app.debug.view(), app.debug.memory(), ctx.input(|i| i.time));
    for w in std::mem::take(&mut app.classes.history.written) {
        let (Some(v), Some(memory)) = (view.as_ref().filter(|v| v.alive() && v.pid == w.pid), &memory) else { continue };
        if there(memory, w.va, w.is.len()).as_deref() == Some(&w.is) {
            continue;
        }
        // The one that carries it out may be busy for longer than that.
        let on_its_way = app.debug.session.as_ref().is_some_and(|s| s.writing());
        if on_its_way || now - w.at < THERE {
            ctx.request_repaint_after_secs((THERE - (now - w.at)).max(0.05) as f32);
            app.classes.history.written.push(w);
            continue;
        }
        // It went on in between, and may have written there itself.
        let stands = v.stopped().then_some(v.stop);
        if w.stop.is_some() && w.stop != stands {
            continue;
        }
        // There is nothing to take back then.
        let done = &mut app.classes.history.done;
        if matches!(done.back(), Some(Step::Bytes { pid, va, is, .. }) if (*pid, *va, is) == (w.pid, w.va, &w.is)) {
            done.pop_back();
        }
        // Without the debugger a write that is refused is told by the one that looks, in the same words.
        let refused = w.stop.map(|_| w.va).or_else(|| closed(v, w.va, w.is.len()));
        app.say(ctx, refused.map_or_else(|| "The program changed it again at once".into(), unwritten), true);
    }
}

// ---- Whether it is still there

/// Whether the way to a value still leads to the same address, and to a value of the same type.
fn found(app: &App, d: &Doc, p: &Pinned) -> bool {
    let (Some(start), Some(y)) = (address(app, d, &p.at), read(app, d.id)) else { return false };
    let types = y.types();
    let ty = if p.class.is_empty() { None } else { parse::expr(&p.class, types).ok() };
    let ptr = types.ptr() as usize;
    let look = objects::look(app, d);
    let asking = crate::ui::session::Asking::new(d, &look);
    let pointer = |va: u64| {
        let mut b = [0; 8];
        (crate::core::ask::Scope::read(&asking.here(), va, &mut b[..ptr]) == ptr).then(|| u64::from_le_bytes(b)).filter(|v| *v != 0)
    };
    places(types, &pointer, (start, ty), &p.path.0).iter().any(|s| {
        s.va == p.va && match &s.ty {
            Some(ty) => s.bits == p.bits && (types.strip(ty) == types.strip(&p.ty) || calls(types, ty) && calls(types, &p.ty) || p.bits.is_none() && loose(types, ty) && loose(types, &p.ty)),
            None => p.bits.is_none(),
        }
    })
}

/// A place that a row stands for. Without a type nothing is known of its bytes.
#[derive(Clone)]
struct Spot {
    va: u64,
    ty: Option<Type>,
    bits: Option<(u8, u8)>,
    /// What it is a part of, which the offsets in it may be counted from as well.
    around: Option<(u64, Type)>,
}

/// Every place that a row can mean, going down from the object: `20>/18`, `40/[3]/8`, `10:x`. What is behind a
/// pointer has a number too, `20>/[0]`, and `20>/=` is the same place once more.
fn places(types: &Types, pointer: &dyn Fn(u64) -> Option<u64>, (va, ty): (u64, Option<Type>), path: &str) -> Vec<Spot> {
    let mut all = vec![Spot { va, ty, bits: None, around: None }];
    let mut behind = false;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if part == "=" {
            continue;
        }
        let (part, leads) = part.strip_suffix('>').map_or((part, false), |p| (p, true));
        let mut next = vec![];
        for s in &all {
            if let Some(n) = part.strip_prefix('[').and_then(|p| p.strip_suffix(']')) {
                let element = match &s.ty {
                    // Only a table of functions is counted without anybody having said what it is.
                    None if behind => Type::Pointer(Box::new(Type::Function)),
                    Some(t) if behind => t.clone(),
                    Some(t) => match types.strip(t) {
                        Type::Array(t, _) | Type::Counted(t, _) => (**t).clone(),
                        _ => continue,
                    },
                    None => continue,
                };
                let Ok(n) = n.parse::<u64>() else { continue };
                next.push(Spot { va: s.va.wrapping_add(n.wrapping_mul(types.size_of(&element))), ty: Some(element), bits: None, around: s.around.clone() });
                continue;
            }
            let (offset, name) = part.split_once(':').unwrap_or((part, ""));
            // One without a name has its number there, which says no more than the offset.
            let name = if name.starts_with('#') { "" } else { name };
            let Ok(offset) = u32::from_str_radix(offset, 16) else { continue };
            let from = std::iter::once((s.va, s.ty.clone())).chain(s.around.iter().map(|a| (a.0, Some(a.1.clone()))));
            for (base, ty) in from {
                let va = base.wrapping_add(offset as u64);
                let members = ty.as_ref().map(|t| members(types, t, offset, name, 0)).unwrap_or_default();
                let around = ty.map(|t| (base, t));
                if members.is_empty() {
                    next.push(Spot { va, ty: None, bits: None, around: around.clone() });
                }
                next.extend(members.into_iter().map(|f| Spot { va, ty: Some(f.ty), bits: f.bits, around: around.clone() }));
            }
        }
        if leads {
            next = next.iter().filter_map(|s| {
                let to = match s.ty.as_ref().map(|t| types.strip(t)) {
                    Some(Type::Pointer(t)) => Some((**t).clone()),
                    None => None,
                    Some(_) => return None,
                };
                Some(Spot { va: pointer(s.va)?, ty: to.filter(|t| types.size_of(t) > 0), bits: None, around: None })
            }).collect();
        }
        next.truncate(64);
        (all, behind) = (next, leads);
    }
    all
}

/// The fields at an offset. Those of a structure without a name are fields of the one around it. A field that
/// only covers the offset says that nothing else begins there.
fn members(types: &Types, ty: &Type, offset: u32, name: &str, depth: u8) -> Vec<Field> {
    let Type::Named(n) = types.strip(ty) else { return vec![] };
    let Some(Kind::Struct(fields) | Kind::Union(fields)) = types.get(n).map(|d| &d.kind) else { return vec![] };
    let mut out = vec![];
    for f in fields {
        let end = f.offset as u64 + types.size_of(&f.ty);
        if f.name.is_empty() && f.bits.is_none() && depth < 8 && (f.offset as u64..end).contains(&(offset as u64)) {
            out.extend(members(types, &f.ty, offset - f.offset, name, depth + 1));
        }
        let called = name.is_empty() || *f.name == *name || name.rsplit_once('.').is_some_and(|(_, n)| *f.name == *n);
        if f.offset == offset && called || f.offset < offset && (offset as u64) < end && !f.name.is_empty() {
            out.push(f.clone());
        }
    }
    out
}

/// A pointer of a table of functions, which is a `void *` for those who declared the table.
fn calls(types: &Types, ty: &Type) -> bool {
    matches!(types.strip(ty), Type::Pointer(t) if matches!(types.strip(t), Type::Function | Type::Prim(Prim::Void)))
}

/// Bytes that are written down only to say how many there are.
fn loose(types: &Types, ty: &Type) -> bool {
    match types.strip(ty) {
        Type::Array(t, _) => matches!(types.strip(t), Type::Prim(p) if p.size() == 1),
        Type::Prim(Prim::Hex(_)) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "struct Vec { float x, y; }; struct Player { void *table; int id; float speed; union { int a; float b; }; BYTE unknown_14[12]; Player *next; Vec at[3]; unsigned low : 3; unsigned high : 5; };";

    #[test]
    fn the_way_to_a_row_is_found_again() {
        let types = Types { libs: vec![parse::c("Yours", SOURCE, 8, &Types::default()).unwrap().into()] };
        let pointer = |va: u64| (va == 0x1020).then_some(0x5000);
        let at = |path: &str| places(&types, &pointer, (0x1000, Some(Type::Named("Player".into()))), path);
        let one = |path: &str, va: u64, ty: &str| {
            let ty = parse::expr(ty, &types).unwrap();
            at(path).iter().any(|s| s.va == va && s.ty.as_ref().is_some_and(|t| types.strip(t) == types.strip(&ty)))
        };
        assert!(one("8", 0x1008, "int") && one("c", 0x100C, "float") && !one("8", 0x1008, "float"));
        assert!(one("10:a", 0x1010, "int") && !one("10:a", 0x1010, "float") && one("10:b", 0x1010, "float"));
        assert!(one("20>/8", 0x5008, "int") && one("20>/28/[2]/4", 0x5000 + 0x28 + 20, "float"));
        // Counted from the class, as rows of what is written out in it can be.
        assert!(one("28/[1]/4", 0x1034, "float"));
        assert!(at("18").iter().all(|s| s.va == 0x1018 && s.ty.as_ref().is_none_or(|t| loose(&types, t))), "in the middle of unknown bytes");
        assert!(at("20>/20>").is_empty(), "nothing can be read there");
        assert_eq!(at("40:high")[0].bits, Some((3, 5)));
        assert!(["x", "[1]", "8>", "8/[0]"].iter().all(|p| at(p).is_empty()), "that is no way");
        // What is behind a pointer, once more, and members without a name.
        assert!(one("20>/[0]", 0x5000, "Player") && one("20>/=/8", 0x5008, "int") && one("20>/[2]/8", 0x5000 + 2 * 0x48 + 8, "int"));
        assert!(one("10:#4", 0x1010, "int") && one("10:#4", 0x1010, "float"));
        assert!(places(&types, &|_| Some(0x7000), (0x1000, None), "0>/[3]").iter().all(|s| s.va == 0x7018 && s.ty == Some(Type::Pointer(Box::new(Type::Function)))), "a table of functions");
        // Bytes that nobody has said anything about.
        assert_eq!(places(&types, &pointer, (0x1000, None), "20>/18").iter().map(|s| s.va).collect::<Vec<_>>(), [0x5018]);
    }
}
