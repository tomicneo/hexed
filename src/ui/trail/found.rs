//! What a program's memory does not say by itself: where it keeps what everybody starts from, and
//! modules that nothing tells of.
use super::{Hop, Place};
use crate::{
    core::{buffer::Snapshot, jobs::{self, Job, Token}},
    re::{
        image::{Image, Module, Symbol, SymbolKind},
        know::Knowledge,
        links::{Input, bases, exports::Exports, module},
        sym::Source,
        types::{Env, Mark, Marks, Origin, Type, Types, recognise},
    },
    ui::{doc::Doc, look::Look},
};
use eframe::egui::Context;
use std::{collections::BTreeMap, ops::Range, sync::Arc};

/// Seconds the cursor rests before anybody looks for a module around it.
const REST: f64 = 0.3;

#[derive(Default)]
pub struct State {
    pub landmarks: Vec<(String, u64)>,
    /// The revision and the thread that the landmarks are about, and those being looked at.
    told: Option<(u64, u64)>,
    more: Option<((u64, u64), Job<More>)>,
    /// Where the cursor rests, and since when.
    rest: Option<(u64, f64)>,
    /// Addresses without a module that nobody needs to look at again before the next stop, and which
    /// stop this one is.
    tried: Vec<Range<u64>>,
    stop: u64,
    search: Option<(u64, Job<Option<Module>>)>,
    /// A module around the cursor that nothing told of.
    offer: Option<Module>,
}

/// What was found out about the memory of a program.
struct More {
    landmarks: Vec<(String, u64)>,
    /// The image and the marks with what is new in them.
    better: Option<(Arc<Image>, Marks)>,
}

/// Bring up to date what is said about the document. Called for each grid before it draws.
pub fn tend(ctx: &Context, doc: &mut Doc, look: &Look) {
    settle(doc);
    super::typed(doc);
    let Some(image) = doc.image.clone() else { return };
    let thread = look.now.and_then(|v| v.threads.iter().find(|t| t.id == v.thread)).map_or(0, |t| t.teb);
    let now = (doc.revision, thread);
    if !image.is_memory() {
        if doc.trail.found.told != Some(now) {
            doc.trail.found.landmarks = in_file(doc, &image);
            doc.trail.found.told = Some(now);
        }
        return;
    }
    // A module may have been written since, where there was none.
    let stop = look.now.map_or(0, |v| v.stop);
    if doc.trail.found.stop != stop {
        let f = &mut doc.trail.found;
        (f.stop, f.rest, f.search) = (stop, None, None);
        f.tried.clear();
    }
    // What the user said about modules is kept with the memory, and nobody else hands it on.
    if let Some(l) = &doc.live
        && l.own.modules.keys().any(|m| !doc.project.modules.contains_key(m))
    {
        let all = l.own.modules.clone();
        doc.edit_project(ctx, |p| p.modules.extend(all));
    }
    if let Some((of, job)) = &doc.trail.found.more {
        let (of, done) = (*of, job.poll());
        if matches!(done, jobs::Poll::Pending) {
            return around(ctx, doc);
        }
        doc.trail.found.more = None;
        if let jobs::Poll::Ready(m) = done
            && of == now
        {
            doc.trail.found.landmarks = m.landmarks;
            if let Some((image, marks)) = m.better {
                doc.know = Arc::new(Knowledge { image: Some(image.clone()), marks, ..(*doc.know).clone() });
                doc.image = Some(image);
                doc.revision += 1;
            }
        }
        if of == now {
            doc.trail.found.told = Some((doc.revision, thread));
        }
    }
    let now = (doc.revision, thread);
    if doc.trail.found.told != Some(now) && doc.know.image.is_some() {
        let (snap, know, modules) = (doc.buffer.snapshot(), doc.know.clone(), doc.project.modules.clone());
        let listed = look.now.map_or(vec![], |v| v.modules.iter().map(|m| Module { name: m.name.clone(), range: m.base..m.base.saturating_add(m.size), why: "Listed by the loader".into() }).collect());
        doc.trail.found.more = Some((now, Job::spawn(Doc::wake(ctx), move |t| more(&snap, &know, &image, thread, listed, &modules, t))));
    }
    around(ctx, doc);
}

/// Stay on the same base when the memory is laid out anew.
fn settle(doc: &mut Doc) {
    let base = doc.trail.base;
    match doc.trail.based {
        Some((at, p)) if base == Some(at) => {
            let to = p.at(doc);
            doc.trail.base = to;
            doc.trail.based = to.map(|to| (to, p));
        }
        _ => doc.trail.based = base.map(|at| (at, Place::of(doc, at))),
    }
}

/// Where the directories of the module at `start` are, as places in the document.
fn directories(env: &Env, name: &str, start: u64) -> Vec<(String, u64)> {
    let place = |va: u64| env.image?.va_to_offset(va);
    let at = place(start);
    let mut out: Vec<_> = at.map(|at| (name.to_string(), at)).into_iter().collect();
    let listed = at.and_then(|at| module::headers(env, at)).map_or(vec![], |h| h.directories);
    let of = module::of(env, start).map_or(0..0, |m| m.range);
    for (i, (what, region)) in [("exports", "Export directory"), ("imports", "Import directory")].into_iter().enumerate() {
        // Without headers they were found by themselves.
        let found = || {
            let i = env.image?;
            let inside = |at: u64| i.offset_to_va(at).is_some_and(|va| of.contains(&va));
            i.regions.iter().find(|r| r.name == region && inside(r.range.start)).map(|r| r.range.start)
        };
        let to = listed.get(i).filter(|d| d.0 != 0).and_then(|d| place(start.wrapping_add(d.0))).or_else(found);
        out.extend(to.map(|to| (format!("{name} {what}"), to)));
    }
    out
}

fn in_file(doc: &Doc, image: &Image) -> Vec<(String, u64)> {
    let name = |m: &Module| super::stem(if m.name.is_empty() { &doc.name } else { &m.name });
    let env = doc.env();
    let modules = if image.modules.is_empty() { module::of(&env, image.base).into_iter().collect() } else { image.modules.clone() };
    modules.iter().filter(|_| image.format.starts_with("PE") || !image.modules.is_empty()).flat_map(|m| directories(&env, &name(m), m.range.start)).collect()
}

/// The blocks of the thread and the process, the heap, and all modules: those that are `listed`, and
/// `modules`, which the user named.
fn more(snap: &Snapshot, know: &Knowledge, image: &Arc<Image>, thread: u64, listed: Vec<Module>, modules: &BTreeMap<u64, String>, token: &Token) -> More {
    let mut better = image.clone();
    let mut marks: Vec<Mark> = vec![];
    for m in &listed {
        marks.extend(module::marks(&Env { snap, types: &know.types, image: Some(image), big_endian: false }, m.range.start, token));
    }
    // Known even when their headers are gone.
    let apart = |m: &Module| image.modules.iter().all(|o| o.range.end <= m.range.start || m.range.end <= o.range.start);
    let unknown: Vec<Module> = listed.into_iter().filter(apart).collect();
    if !unknown.is_empty() {
        let image = Arc::make_mut(&mut better);
        image.modules.extend(unknown);
        image.modules.sort_by_key(|m| m.range.start);
    }
    for (&start, name) in modules {
        let env = Env { snap, types: &know.types, image: Some(image), big_endian: false };
        let Some((m, regions)) = bases::find(&env, start, token).filter(|f| f.0.range.start == start) else { continue };
        let m = Module { name: name.clone(), ..m };
        // A map of the module alone, or everything would be looked through again.
        let sections = image.sections.iter().filter(|s| m.range.contains(&s.va)).cloned().collect();
        let alone = Image::live(image.arch, start, None, sections, vec![]).with_module(m.clone(), regions.clone());
        marks.extend(recognise::survey(&Env { image: Some(&alone), ..env }, token));
        better = Arc::new(better.with_module(m, regions).with_symbols(exports(snap, &know.types, &alone, &marks)));
    }
    let env = Env { snap, types: &know.types, image: Some(&better), big_endian: false };
    let input = Input { env, marks: &know.marks, here: None };
    let ptr = image.arch.ptr_size() as u64;
    let place = |va: u64| Some(va).filter(|va| *va != 0).and_then(|va| image.va_to_offset(va));
    let pointer = |at: Option<u64>, by: u64| at.and_then(|at| crate::re::links::uint(&input, at + by, ptr));
    let teb = place(thread);
    let peb = place(pointer(teb, 12 * ptr).unwrap_or(0));
    let heap = place(pointer(peb, 6 * ptr).unwrap_or(0));
    let mut landmarks: Vec<(String, u64)> = [("peb", peb), ("teb", teb), ("heap", heap)].into_iter().filter_map(|(n, at)| Some((n.into(), at?))).collect();
    for (at, ty, name, why) in [(teb, "TEB", "Thread block", "Where the thread keeps it"), (peb, "PEB", "Process block", "The thread block leads here")] {
        let size = know.types.get(ty).map_or(0, |d| d.size as u64);
        if let Some(at) = at.filter(|at| size > 0 && at + size <= snap.len()) {
            marks.push(Mark { range: at..at + size, ty: Type::Named(ty.into()), name: name.into(), origin: Origin::Known, confidence: 1.0, why: why.into() });
        }
    }
    let mut last = "";
    for s in &image.sections {
        // Memory that no module is in has no such name.
        if *s.name != *last && s.name.contains('.') {
            landmarks.extend(directories(&env, &super::stem(&s.name), s.va));
        }
        last = &s.name;
    }
    landmarks.extend(modules.iter().flat_map(|(start, name)| directories(&env, &super::stem(name), *start)));
    let known = |m: &Mark| know.marks.at(m.range.start).iter().any(|k| k.range == m.range);
    marks.retain(|m| !known(m));
    let new = !marks.is_empty() || !Arc::ptr_eq(&better, image);
    More { landmarks, better: new.then(|| (better, Marks::new(marks.into_iter().chain(know.marks.all().iter().cloned()).collect()))) }
}

/// The names a module without headers gives to its functions.
fn exports(snap: &Snapshot, types: &Types, image: &Image, marks: &[Mark]) -> Vec<Symbol> {
    let marks = Marks::new(marks.to_vec());
    let input = Input { env: Env { snap, types, image: Some(image), big_endian: false }, marks: &marks, here: None };
    let Some(e) = image.va_to_offset(image.base).and_then(|at| Exports::around(&input, at)) else { return vec![] };
    let count = (e.names.end - e.names.start) / 4;
    (0..count)
        .filter_map(|i| {
            let slot = crate::re::links::uint(&input, e.ordinals.start + i * 2, 2)?;
            let rva = crate::re::links::uint(&input, e.function(slot)?.start, 4)?;
            Some(Symbol { name: e.name_of(&input, i)?, kind: SymbolKind::Export, va: image.base.wrapping_add(rva), source: Source::File, ..Default::default() })
        })
        .collect()
}

/// Look for a module around the cursor once that rests where none is known.
fn around(ctx: &Context, doc: &mut Doc) {
    let now = ctx.input(|i| i.time);
    let at = doc.view.cursor;
    let Some(va) = doc.va(at) else { return };
    if doc.trail.found.rest.is_none_or(|r| r.0 != va) {
        doc.trail.found.rest = Some((va, now));
        if doc.trail.found.offer.as_ref().is_some_and(|m| !m.range.contains(&va)) {
            doc.trail.found.offer = None;
        }
    }
    let env = doc.env();
    let part = env.image.and_then(|i| i.section_at(at)).map(|s| s.va..s.va + s.vsize);
    let f = &mut doc.trail.found;
    if let Some((of, job)) = &f.search {
        match job.poll() {
            jobs::Poll::Pending => return,
            jobs::Poll::Ready(Some(m)) => {
                f.tried.push(m.range.clone());
                f.offer = Some(m).filter(|m| m.range.contains(&va));
            }
            _ => f.tried.push(*of..*of + 1),
        }
        f.search = None;
    }
    let Some(part) = part.filter(|p| f.offer.is_none() && !f.tried.iter().any(|t| t.contains(&va) || p.contains(&t.start) && t.end - t.start == 1)) else { return };
    let since = now - f.rest.map_or(now, |r| r.1);
    if since < REST {
        return ctx.request_repaint_after_secs((REST - since) as f32 + 0.01);
    }
    if module::of(&doc.env(), va).is_some() {
        doc.trail.found.tried.push(part);
        return;
    }
    let (snap, know, image) = (doc.buffer.snapshot(), doc.know.clone(), doc.image.clone());
    let look = move |t: &Token| bases::find(&Env { snap: &snap, types: &know.types, image: image.as_deref(), big_endian: false }, va, t).map(|f| f.0);
    doc.trail.found.search = Some((va, Job::spawn(Doc::wake(ctx), move |t| look(t))));
}

/// The module found around the cursor, as a sentence, and what takes it.
pub(super) fn offer(doc: &Doc) -> Option<(String, Hop)> {
    let m = doc.trail.found.offer.as_ref()?;
    let name = if m.name.is_empty() { "A module" } else { &m.name };
    Some((format!("{name} starts at {:X}, {}", m.range.start, m.why), Hop::Accept))
}

/// The user takes the module that was offered. Gives its name.
pub(super) fn accept(doc: &mut Doc, ctx: &Context) -> Option<String> {
    let m = doc.trail.found.offer.take()?;
    let name = if m.name.is_empty() { format!("module_{:X}", m.range.start) } else { m.name };
    if let Some(l) = &mut doc.live {
        l.own.modules.insert(m.range.start, name.clone());
    }
    doc.edit_project(ctx, |p| _ = p.modules.insert(m.range.start, name.clone()));
    Some(name)
}
