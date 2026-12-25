//! A module as it is in memory: compared with its file, or opened as a file of its own.
use super::{app::App, commands::{self, Cmd}, debug::Space, doc::Doc, widgets::plural};
use crate::{
    core::{buffer::{Buffer, Patch, Snapshot}, jobs::{Job, Poll, Token}},
    dbg::{self, Command, Module, Place, Reason, SharedMemory, View, What, live::Layout},
    re::{
        image::{self, Arch, Image},
        imports,
        know::Project,
        rebuild,
        version::{self, Differences, Mapped},
    },
};
use eframe::egui::Context;
use std::{collections::BTreeMap, ops::Range, path::PathBuf, sync::Arc};

/// Larger modules are not copied.
const LIMIT: u64 = 512 << 20;

#[derive(Default)]
pub struct State {
    /// The comparison under way, and the document it is for. The result goes to `Doc::differs`.
    pub job: Option<(u64, Job<Differences>)>,
    /// Memory on its way to become a file.
    pub opening: Option<Job<Result<Opened, String>>>,
    /// Where the module compared in the memory tab starts, and at which stop that was.
    inside: Option<(u64, u64)>,
    /// What the user has changed in the program's memory, by address: the program's byte and the new one.
    edits: BTreeMap<u64, (u8, u8)>,
    /// Changes that the program was started with.
    given: Vec<dbg::Patch>,
}

impl State {
    /// Another program starts, with these changes.
    pub fn started(&mut self, given: Vec<dbg::Patch>) {
        (self.edits, self.given) = (BTreeMap::new(), given);
    }

    /// The user puts something into the program's memory. Called just before.
    pub(super) fn wrote(&mut self, memory: &SharedMemory, va: u64, new: &[u8]) {
        let mut now = vec![0; new.len()];
        let n = memory.read(va, &mut now);
        for ((at, new), now) in (va..).zip(new).zip(&now[..n]) {
            // Unless the program has written there itself since the last time.
            let old = self.edits.get(&at).filter(|e| e.1 == *now).map_or(*now, |e| e.0);
            if old == *new {
                self.edits.remove(&at);
            } else {
                self.edits.insert(at, (old, *new));
            }
        }
    }
}

/// Memory that becomes a file tab.
pub struct Opened {
    name: String,
    bytes: Vec<u8>,
    arch: Arch,
    project: Project,
    /// Where the file of the module is, and often its PDB.
    folder: Option<PathBuf>,
    /// The place that was looked at, which is what it is opened for.
    at: u64,
}

/// Called for every frame. A comparison that is done is shown in the file.
pub fn poll(app: &mut App, ctx: &Context) {
    match app.debug.unpack.opening.as_ref().map(Job::poll) {
        None | Some(Poll::Pending) => {}
        done => {
            app.debug.unpack.opening = None;
            match done {
                Some(Poll::Ready(Ok(o))) => add(app, o),
                Some(Poll::Ready(Err(e))) => app.say(ctx, e, true),
                _ => app.say(ctx, "This memory could not be made a file", true),
            }
        }
    }
    // Marks in memory hold until it changes.
    let stop = app.debug.told.moment.as_ref().map(|m| m.view.stop);
    if app.debug.unpack.job.is_none() && app.debug.unpack.inside.is_some_and(|i| Some(i.1) != stop) {
        app.debug.unpack.inside = None;
        app.docs.iter_mut().filter(|d| d.live.is_some()).for_each(|d| d.differs.clear());
    }
    let found = match app.debug.unpack.job.as_ref().map(|j| j.1.poll()) {
        None | Some(Poll::Pending) => return,
        Some(Poll::Ready(d)) => Some(d),
        Some(Poll::Failed) => None,
    };
    let Some((id, _)) = app.debug.unpack.job.take() else { return };
    if let Some(d) = found {
        show(app, ctx, id, &d);
    }
}

fn show(app: &mut App, ctx: &Context, id: u64, d: &Differences) {
    let inside = app.debug.unpack.inside.map_or(0, |i| i.0);
    let Some(doc) = app.docs.iter_mut().find(|x| x.id == id) else { return };
    // The user's own show as edits already.
    let at = |r: &Range<u32>| {
        let start = match &doc.live {
            Some(l) => l.layout.offset(inside + r.start as u64),
            None => doc.image.as_ref().and_then(|i| i.va_to_offset(i.base + r.start as u64)),
        }?;
        Some(start..start + (r.end - r.start) as u64)
    };
    doc.differs = d.theirs.iter().filter_map(at).collect();
    doc.differs.sort_by_key(|r| r.start);
    let text = match doc.differs.len() as u64 {
        0 => "The program has changed nothing in this module".into(),
        n => format!("{}. Press {} for the next one", plural(n, "difference", "differences"), commands::keys_for(Cmd::NextDiff)),
    };
    app.say(ctx, text, false);
}

pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    let done = match cmd {
        Cmd::RunToNew => {
            app.send(Command::RunToNew);
            Ok(())
        }
        Cmd::CompareModule => compare(app, ctx),
        Cmd::ModuleAsFile => open(app, ctx),
        _ => return false,
    };
    if let Err(e) = done {
        app.say(ctx, e, true);
    }
    true
}

/// The module that a document is about: the one the file is loaded as, or the one under the cursor in
/// memory.
fn module<'a>(doc: &Doc, view: &'a View) -> Option<&'a Module> {
    match &doc.live {
        Some(l) => view.module_at(l.layout.address(doc.focus().start)?),
        None => Space::of(doc, None).and_then(|s| view.modules.iter().find(|m| s.is(m))),
    }
}

/// The open file, or the one behind the memory under the cursor, against the same module in the program.
fn compare(app: &mut App, ctx: &Context) -> Result<(), String> {
    let now = app.debug.told.moment.as_ref().ok_or("Pause the program first")?;
    let doc = app.doc().ok_or("Open the file of a module first")?;
    let m = module(doc, &now.view).cloned().ok_or(if doc.live.is_some() { "There is no file behind this memory" } else { "The program has not loaded this file" })?;
    let (file, image, mut yours): (Snapshot, Arc<Image>, Vec<_>) = match (&doc.live, &doc.image) {
        (None, Some(image)) => {
            let yours = |p: Patch| Some(image.offset_to_va(p.offset)?.wrapping_sub(image.base).wrapping_add(m.base)).map(|va| va..va + p.new.len() as u64);
            (doc.buffer.snapshot(), image.clone(), doc.buffer.view().patches(100_000).into_iter().filter_map(yours).collect())
        }
        (Some(_), _) => {
            let (file, image) = on_disk(&m).ok_or_else(|| format!("The file of {} cannot be read", m.name))?;
            (file, Arc::new(image), vec![])
        }
        _ => return Err("This file is not a program".into()),
    };
    let (id, base, memory, inside) = (doc.id, m.base, now.memory.clone(), doc.live.is_some().then_some((m.base, now.view.stop)));
    // The marks of an earlier comparison in memory stay as they are while a file gets its own.
    app.debug.unpack.inside = inside.or(app.debug.unpack.inside);
    let mut put: Vec<(u64, Vec<u8>)> = vec![];
    for (&va, &(_, new)) in app.debug.unpack.edits.range(m.base..m.base + m.size) {
        match put.last_mut() {
            Some((at, b)) if *at + b.len() as u64 == va => b.push(new),
            _ => put.push((va, vec![new])),
        }
    }
    let given = app.debug.unpack.given.clone();
    app.debug.unpack.job = Some((
        id,
        Job::spawn(Doc::wake(ctx), move |t| {
            put.extend(as_loaded(&m, &given).unwrap_or_default());
            yours.extend(put.iter().flat_map(|(va, b)| still_there(&memory, *va, b)));
            version::compare(&file, &image, &|va, out| memory.read(va, out), base, &yours, t)
        }),
    ));
    Ok(())
}

/// The changes that `m` was started with, as the loader has put them into memory.
fn as_loaded(m: &Module, given: &[dbg::Patch]) -> Option<Vec<(u64, Vec<u8>)>> {
    let here = |p: &dbg::Patch| match &p.place {
        Place::Module(name, rva) if name.eq_ignore_ascii_case(&m.name) => Some((u32::try_from(*rva).ok()?, p.new.clone())),
        _ => None,
    };
    let all: Vec<_> = given.iter().filter_map(here).collect();
    if all.is_empty() {
        return None;
    }
    let mut file = Buffer::open(&m.path).ok()?;
    let image = image::parse(&file.view().all())?;
    for (rva, new) in &all {
        if let Some(at) = image.va_to_offset(image.base + *rva as u64) {
            file.overwrite(at, new, false);
        }
    }
    let file = Mapped::new(&file.snapshot(), &image);
    Some(all.into_iter().map(|(rva, new)| (m.base + rva as u64, file.bytes(rva, new.len(), m.base))).collect())
}

/// Where memory still has what was put there. The program can have written over it.
fn still_there(memory: &SharedMemory, va: u64, put: &[u8]) -> Vec<Range<u64>> {
    let mut now = vec![0; put.len()];
    let n = memory.read(va, &mut now);
    let mut out: Vec<Range<u64>> = vec![];
    for at in (va..).zip(put.iter().zip(&now[..n])).filter(|(_, (a, b))| a == b).map(|b| b.0) {
        match out.last_mut() {
            Some(r) if r.end == at => r.end += 1,
            _ => out.push(at..at + 1),
        }
    }
    out
}

fn on_disk(m: &Module) -> Option<(Snapshot, Image)> {
    let file = Buffer::open(&m.path).ok()?.snapshot();
    let image = image::parse(&file.all())?;
    Some((file, image))
}

/// The module under the cursor, or else the memory there, as a file. Where nothing is under the
/// cursor, the module that the program is in.
fn open(app: &mut App, ctx: &Context) -> Result<(), String> {
    let now = app.debug.told.moment.as_ref().ok_or("Pause the program first")?;
    let view = now.view.clone();
    let doc = app.doc();
    let here = doc.and_then(|d| d.live.as_ref()?.layout.address(d.focus().start)).or(view.ip());
    let m = doc.and_then(|d| module(d, &view)).or_else(|| view.module_at(here?)).cloned();
    let region = here.and_then(|va| view.regions.iter().find(|r| r.range.contains(&va)));
    let range = match (&m, region) {
        (Some(m), _) => m.base..m.base + m.size,
        (None, Some(r)) => r.range.clone(),
        _ => return Err("The program has no memory here".into()),
    };
    if range.end - range.start > LIMIT {
        return Err(format!("More than {} cannot be opened as a file", super::widgets::size(LIMIT)));
    }
    let mut project = app.docs.iter().find(|d| d.live.is_some()).map(|d| moved(&d.project, &d.live.as_ref().unwrap().layout, &range)).unwrap_or_default();
    if m.is_none() {
        names_to_notes(&mut project, range.start);
    }
    let entry = m.as_ref().and_then(|m| first_new(app, m));
    let at = here.filter(|va| range.contains(va)).map_or(0, |va| va - range.start);
    let memory = now.memory.clone();
    app.debug.unpack.opening = Some(Job::spawn(Doc::wake(ctx), move |t| {
        let arch = view.arch;
        match m {
            Some(m) => Ok(Opened { name: format!("{} from memory", m.name), bytes: rebuilt(&memory, &view.modules, &m, arch, entry, t)?, arch, project, folder: m.path.parent().map(Into::into), at }),
            None => Ok(Opened { name: format!("memory {:X}", range.start), bytes: read(&memory, &range), arch, project, folder: None, at }),
        }
    }));
    Ok(())
}

/// Where new code of a module ran first, which is where a program begins that has unpacked itself.
fn first_new(app: &App, m: &Module) -> Option<u32> {
    let j = &app.debug.told.journal;
    let new = j.rows().rev().find(|e| e.what == What::Stopped(Reason::NewCode))?;
    new.at.module(&j.modules).filter(|x| x.base == m.base)?;
    new.at.offset.try_into().ok()
}

fn read(memory: &SharedMemory, r: &Range<u64>) -> Vec<u8> {
    let mut bytes = vec![0; (r.end - r.start) as usize];
    // A page that cannot be read does not cost those behind it.
    for (i, page) in bytes.chunks_mut(0x1000).enumerate() {
        memory.read(r.start + i as u64 * 0x1000, page);
    }
    bytes
}

/// A module as a file that every tool can work on. `entry` is where it is to begin.
pub fn rebuilt(memory: &SharedMemory, modules: &[Module], m: &Module, arch: Arch, entry: Option<u32>, t: &Token) -> Result<Vec<u8>, String> {
    let range = m.base..m.base + m.size;
    let mut bytes = read(memory, &range);
    if let Some((file, image)) = on_disk(m) {
        let file = Mapped::new(&file, &image);
        file.forget_guards(&mut bytes, m.base);
        // Some programs wipe their headers, which nothing needs once they run.
        if !bytes.starts_with(b"MZ") {
            let headers = file.headers(m.base);
            let n = headers.len().min(bytes.len());
            bytes[..n].copy_from_slice(&headers[..n]);
        }
    }
    let read = |va: u64, out: &mut [u8]| memory.read(va, out);
    let loaded: Vec<_> = modules.iter().map(|m| (m.name.clone(), m.base)).collect();
    let mut offered = if t.cancelled() { vec![] } else { imports::exports(&read, &loaded) };
    // Nothing imports from itself. Such pointers are tables of its own functions.
    offered.retain(|e| e.base != m.base && e.module != m.name);
    let imports = imports::name(&read, &offered, range, arch.ptr_size() as u32 * 8);
    rebuild::file(&bytes, m.base, &imports, entry)
}

/// What the user said about a part of the program's memory, for a file that has only that part, byte for
/// byte. Addresses stay what they are.
fn moved(all: &Project, layout: &Layout, range: &Range<u64>) -> Project {
    let here = |va: &u64| range.contains(va);
    let to = |at: &u64| layout.address(*at).filter(here).map(|va| va - range.start);
    Project {
        names: all.names.range(range.clone()).map(|(va, n)| (*va, n.clone())).collect(),
        protos: all.protos.range(range.clone()).map(|(va, p)| (*va, p.clone())).collect(),
        slots: all.slots.iter().filter(|s| here(&s.0.0)).map(|(k, s)| (*k, s.clone())).collect(),
        vars: all.vars.range(range.clone()).map(|(va, v)| (*va, v.clone())).collect(),
        holds: all.holds.iter().filter(|s| here(&s.0.0)).map(|(k, s)| (*k, s.clone())).collect(),
        types: all.types.iter().filter_map(|(at, t)| Some((to(at)?, t.clone()))).collect(),
        notes: all.notes.iter().filter_map(|(at, t)| Some((to(at)?, t.clone()))).collect(),
        source: all.source.clone(),
        ..Default::default()
    }
}

/// Memory without a file has no addresses once it is a file, and so no names. What was said about a
/// function becomes a note where it begins, at its distance from `start`.
fn names_to_notes(p: &mut Project, start: u64) {
    let mut said = std::mem::take(&mut p.names);
    said.append(&mut p.protos);
    for (va, text) in said {
        p.notes.entry(va - start).and_modify(|note| *note = format!("{text}: {note}")).or_insert(text);
    }
    (p.slots, p.vars, p.holds) = Default::default();
}

fn add(app: &mut App, o: Opened) {
    app.add(Buffer::from_vec(o.bytes));
    if let Some(d) = app.doc_mut() {
        d.name = o.name;
        d.project = o.project;
        d.symbols_from.folders.extend(o.folder);
        // Raw memory does not say what code it holds.
        d.disasm.arch = Some(o.arch);
        d.view.move_to(o.at, false, d.len());
    }
}
