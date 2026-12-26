//! Keeps a document in step with a running program's memory.
use super::{
    change::Edits,
    doc::{Action, Doc},
};
use crate::{
    core::{
        buffer::{Buffer, Snapshot},
        jobs::{self, Job},
    },
    dbg::{
        Command, Module, Reason, Region, SharedMemory, Status, View,
        live::{self, Known, Layout, ModuleFacts},
        moment::{Moment, When},
    },
    re::{
        image::{self, SymbolKind},
        imports::Exports,
        know::{self, Facts, Loose, LooseKind, Project},
        seen::of_windows,
        sym::{self, Options},
        version::{self, Differences},
    },
};
use eframe::egui::Context;
use iced_x86::{Decoder, DecoderOptions};
use rayon::prelude::*;
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Finds what the user said about a file.
type Projects<'a> = &'a dyn Fn(&Path) -> Option<Project>;

/// Bytes compared after each stop to show what changed; the ones looked at most recently.
const COMPARE: u64 = 1 << 20;

pub struct Live {
    memory: SharedMemory,
    pub layout: Arc<Layout>,
    regions: Arc<[Region]>,
    /// That were loaded when the memory was laid out, for a program that is only looked at.
    modules: Arc<[Module]>,
    /// Document offsets that differ from the previous stop, sorted.
    pub changed: Vec<Range<u64>>,
    stop: u64,
    /// Which moment is shown. While it is an earlier one, the bytes of now with all that can be undone
    /// in them, and what had changed there.
    when: When,
    aside: Option<(Buffer, Vec<Range<u64>>)>,
    /// Buffer generation whose edits have reached the program.
    sent: u64,
    clean: Snapshot,
    known: HashMap<PathBuf, Option<ModuleFacts>>,
    learning: Option<Job<Vec<(PathBuf, Option<ModuleFacts>)>>>,
    /// The program itself against its file: its base, and what a comparison found.
    differs: Option<(u64, Arc<Differences>)>,
    comparing: Option<Job<(u64, Arc<Differences>)>>,
    /// Modules the current description covers.
    described: Vec<(u64, bool)>,
    /// What was said about bytes that no file holds and is true of the bytes that are there now.
    fitting: Vec<(u64, u32)>,
    /// That was looked at for this stop.
    fitted: bool,
    /// Fields that the loader changed, by module, for telling such bytes.
    moved: HashMap<u64, Vec<(u32, u8)>>,
    /// PDB picked by hand for the program itself.
    chosen: Option<PathBuf>,
    /// Corrections about memory that no file is behind. Everything is keyed by address.
    pub own: Project,
    /// Where objects of the classes are right now: address, type and name. Nobody said that about the
    /// place itself, so it is never kept, and gives way to what somebody did say.
    placed: Vec<(u64, String, String)>,
}

/// Where a correction belongs.
pub enum Home {
    File(PathBuf, Action),
    /// The same, but about bytes the file does not have.
    Loose(PathBuf, Loose),
    Memory(Action),
}

/// Take in something said about such bytes, or take it back if there is no text.
pub fn keep_loose(p: &mut Project, said: Loose) {
    p.loose.retain(|l| (l.rva, l.exact, l.kind) != (said.rva, said.exact, said.kind));
    if !said.text.is_empty() {
        p.loose.push(said);
    }
}

/// What tells the tab of a program from that of its file.
pub const IN_MEMORY: &str = ", in memory";

/// A document showing the program's memory.
pub fn open(id: u64, view: &View, memory: SharedMemory, options: Options, chosen: Option<PathBuf>, ctx: &Context) -> std::io::Result<Doc> {
    let layout = Arc::new(Layout::new(&view.regions));
    let buffer = Buffer::live(layout.bytes(memory.clone())?);
    let mut doc = Doc::new(id, buffer, ctx.input(|i| i.time));
    let name = view.program.file_name().map_or("Program".into(), |n| n.to_string_lossy().into_owned());
    doc.name = format!("{name}{IN_MEMORY}");
    doc.symbols_from = options;
    doc.live = Some(Live {
        memory,
        layout,
        regions: view.regions.clone(),
        modules: view.modules.clone(),
        changed: vec![],
        stop: view.stop,
        when: When::Now,
        aside: None,
        sent: doc.buffer.generation,
        clean: doc.buffer.snapshot(),
        known: HashMap::new(),
        learning: None,
        differs: None,
        comparing: None,
        described: vec![],
        fitting: vec![],
        fitted: false,
        moved: HashMap::new(),
        chosen,
        own: Project::default(),
        placed: vec![],
    });
    learn(&mut doc, view, ctx);
    describe(&mut doc, view, &|_| None, ctx);
    doc.live.as_mut().unwrap().outdated();
    Ok(doc)
}

impl Live {
    pub fn learning(&self) -> bool {
        self.learning.is_some() || self.comparing.is_some()
    }

    /// What the loaded modules offer, to find out which function a pointer in an import table is.
    pub fn exports(&self, view: &View) -> Vec<Exports> {
        let of = |m: &Module| {
            let image = &self.known.get(&m.path)?.as_ref()?.image;
            let names = image.symbols.iter().filter(|s| s.kind == SymbolKind::Export).filter_map(|s| Some((u32::try_from(s.va.checked_sub(image.base)?).ok()?, s.name.clone())));
            Some(Exports { module: m.name.clone(), base: m.base, names: names.collect() })
        };
        view.modules.iter().filter_map(of).collect()
    }

    /// The files behind the loaded modules, as far as they are known.
    pub fn files<'a>(&'a self, view: &'a View) -> impl Iterator<Item = (&'a Module, &'a ModuleFacts)> {
        view.modules.iter().filter_map(|m| Some((m, self.known.get(&m.path)?.as_ref()?)))
    }

    /// Corrections changed: describe everything again.
    pub fn outdated(&mut self) {
        self.described.clear();
    }

    /// The module file behind an address: its path, the address the file itself uses, and
    /// where the byte is in it.
    fn behind(&self, view: &View, va: u64) -> Option<(PathBuf, u64, Option<u64>)> {
        let m = view.module_at(va)?;
        let k = self.known.get(&m.path)?.as_ref()?;
        let va = va.wrapping_sub(m.base).wrapping_add(k.image.base);
        Some((m.path.clone(), va, k.image.va_to_offset(va)))
    }

    /// Reword something said about bytes that the file behind them does not have: unpacked code, or
    /// code that the program has changed.
    fn loose(&mut self, view: &View, action: &Action) -> Option<Home> {
        let (va, kind, text) = match action {
            Action::Note(at, t) => (self.layout.address(*at)?, LooseKind::Note, t.clone()),
            // One line for the type and one for the name.
            Action::SetType(at, ty, name) => (self.layout.address(*at)?, LooseKind::Type, format!("{ty}\n{name}")),
            Action::ClearType(at) => (self.layout.address(*at)?, LooseKind::Type, String::new()),
            Action::Rename(va, name) => (*va, LooseKind::Name, name.clone()),
            Action::Unname(va) => (*va, LooseKind::Name, String::new()),
            _ => return None,
        };
        let m = view.module_at(va)?;
        let rva = u32::try_from(va - m.base).ok()?;
        let image = &self.known.get(&m.path)?.as_ref()?.image;
        let (here, code) = (image.base.wrapping_add(rva as u64), image.section_of(image.base.wrapping_add(rva as u64)).is_some_and(|s| s.exec));
        let replaced = self.differs.as_ref().is_some_and(|(base, d)| *base == m.base && d.theirs_at(rva));
        // The name of a variable that starts as zero needs no bytes to be found again.
        if !replaced && (!code || image.va_to_offset(here).is_some()) {
            return None;
        }
        let exact = self.exact(m, view.arch.ptr_size() as u32 * 8, rva)?;
        // It is about what is there now, so it shows without waiting for the next stop.
        if !self.fitting.contains(&(m.base, rva)) {
            self.fitting.push((m.base, rva));
        }
        Some(Home::Loose(m.path.clone(), Loose { rva, exact, kind, text }))
    }

    /// Of an instruction in memory as it is now: the same number as `seen::Print::exact`.
    fn exact(&mut self, m: &Module, bits: u32, rva: u32) -> Option<u32> {
        let memory = &self.memory;
        let read = |at: u64, out: &mut [u8]| memory.read(m.base.wrapping_add(at), out);
        let moved = self.moved.entry(m.base).or_insert_with(|| {
            let mut v = image::relocations(&read);
            v.sort_unstable();
            v
        });
        let mut b = [0; 15];
        let n = read(rva as u64, &mut b);
        let from = moved.partition_point(|f| f.0 < rva);
        for &(at, size) in moved[from..].iter().take_while(|f| f.0 < rva + n as u32) {
            let at = (at - rva) as usize;
            let Some(field) = b[..n].get_mut(at..at + size as usize) else { continue };
            slide(field, m.base.wrapping_neg());
        }
        let i = Decoder::with_ip(bits, &b[..n], rva as u64, DecoderOptions::NONE).decode();
        (!i.is_invalid()).then(|| crc32fast::hash(&b[..i.len()]))
    }

    /// Which of the things said about bytes without a file are about what is there now.
    fn fit(&mut self, view: &View, of: Projects) {
        let bits = view.arch.ptr_size() as u32 * 8;
        let mut fitting = vec![];
        for m in view.modules.iter() {
            for l in of(&m.path).map(|p| p.loose).unwrap_or_default() {
                if self.exact(m, bits, l.rva) == Some(l.exact) {
                    fitting.push((m.base, l.rva));
                }
            }
        }
        if fitting != self.fitting {
            self.fitting = fitting;
            self.outdated();
        }
    }

    /// Reword a correction made in this document for the place it belongs.
    pub fn translate(&mut self, view: &View, action: Action) -> Home {
        if let Some(home) = self.loose(view, &action) {
            return home;
        }
        let address = |va: u64, f: &dyn Fn(u64) -> Action| match self.behind(view, va) {
            Some((path, va, _)) => Home::File(path, f(va)),
            None => Home::Memory(f(va)),
        };
        let offset = |at: u64, f: &dyn Fn(u64) -> Action| {
            let va = self.layout.address(at).unwrap_or(0);
            match self.behind(view, va) {
                Some((path, _, Some(at))) => Home::File(path, f(at)),
                _ => Home::Memory(f(va)),
            }
        };
        match action {
            Action::Rename(va, n) => address(va, &|va| Action::Rename(va, n.clone())),
            Action::SetProto(va, p) => address(va, &|va| Action::SetProto(va, p.clone())),
            Action::SetSlot { function, at, name, ty } => address(function, &|function| Action::SetSlot { function, at, name: name.clone(), ty: ty.clone() }),
            Action::SetVar { function, at, name, ty } => address(function, &|to| Action::SetVar { function: to, at: at.clone().moved(to.wrapping_sub(function)), name: name.clone(), ty: ty.clone() }),
            Action::SetHolds { function, register, at } => address(function, &|function| Action::SetHolds { function, register, at: at.clone() }),
            Action::Unname(va) => address(va, &Action::Unname),
            Action::SetType(at, t, n) => offset(at, &|at| Action::SetType(at, t.clone(), n.clone())),
            Action::ClearType(at) => offset(at, &Action::ClearType),
            Action::Note(at, t) => offset(at, &|at| Action::Note(at, t.clone())),
            // Declarations are kept with the program.
            other => match view.main() {
                Some(m) if !m.path.as_os_str().is_empty() => Home::File(m.path.clone(), other),
                _ => Home::Memory(other),
            },
        }
    }

    /// Say where objects of the classes are, while the program stands. Returns whether that is news, and then
    /// the document needs `corrected` again.
    pub fn place(&mut self, objects: Vec<(u64, String, String)>) -> bool {
        let news = self.placed != objects;
        self.placed = objects;
        news
    }

    /// Everything the user said about the program and its modules, in this document's terms. It only
    /// copies, so it can be asked for after each change.
    pub fn corrected(&self, view: &View, of: Projects) -> Project {
        let at = |va: u64| self.layout.offset(va);
        let own = &self.own;
        let mut out = Project { names: own.names.clone(), source: own.source.clone(), protos: own.protos.clone(), slots: own.slots.clone(), vars: own.vars.clone(), holds: own.holds.clone(), objects: own.objects.clone(), modules: own.modules.clone(), ..Default::default() };
        out.types.extend(self.own.types.iter().filter_map(|(va, t)| Some((at(*va)?, t.clone()))));
        out.notes.extend(self.own.notes.iter().filter_map(|(va, t)| Some((at(*va)?, t.clone()))));
        // As `translate` says it, which for a library is not the first one.
        let main = view.main().map(|m| m.base);
        for m in view.modules.iter() {
            let Some(p) = of(&m.path) else { continue };
            if main == Some(m.base) {
                (out.source, out.kept, out.objects) = (p.source, p.kept, p.objects);
            }
            let Some(Some(k)) = self.known.get(&m.path) else { continue };
            let slide = m.base.wrapping_sub(k.image.base);
            let to = |o: u64| at(k.image.offset_to_va(o)?.wrapping_add(slide));
            out.names.extend(p.names.into_iter().map(|(va, n)| (va.wrapping_add(slide), n)));
            out.protos.extend(p.protos.into_iter().map(|(va, t)| (va.wrapping_add(slide), t)));
            out.slots.extend(p.slots.into_iter().map(|((va, at), t)| ((va.wrapping_add(slide), at), t)));
            out.vars.extend(p.vars.into_iter().map(|(va, all)| (va.wrapping_add(slide), all.into_iter().map(|(at, n, t)| (at.moved(slide), n, t)).collect())));
            out.holds.extend(p.holds.into_iter().map(|((va, r), at)| ((va.wrapping_add(slide), r), at)));
            for l in p.loose.into_iter().filter(|l| self.fitting.contains(&(m.base, l.rva))) {
                let va = m.base.wrapping_add(l.rva as u64);
                let Some(o) = at(va) else { continue };
                match l.kind {
                    LooseKind::Note => _ = out.notes.insert(o, l.text),
                    LooseKind::Type => _ = out.types.insert(o, l.text.split_once('\n').map(|(t, n)| (t.into(), n.into())).unwrap_or_default()),
                    LooseKind::Name => _ = out.names.insert(va, l.text),
                }
            }
            out.types.extend(p.types.into_iter().filter_map(|(o, t)| Some((to(o)?, t))));
            out.notes.extend(p.notes.into_iter().filter_map(|(o, t)| Some((to(o)?, t))));
        }
        for (va, ty, name) in &self.placed {
            if let Some(o) = at(*va) {
                out.types.entry(o).or_insert_with(|| (ty.clone(), name.clone()));
            }
        }
        out
    }
}

/// Bring the document up to date with a new view of the program.
pub fn update(doc: &mut Doc, view: &View, of: Projects, ctx: &Context) {
    let Some(l) = &mut doc.live else { return };
    if let Some(found) = jobs::take(&mut l.learning) {
        l.known.extend(found);
    }
    if let Some(found) = jobs::take(&mut l.comparing) {
        if !found.1.theirs.is_empty() {
            l.outdated();
        }
        l.differs = Some(found);
    }
    if l.stop != view.stop && view.stopped() {
        if view.status == Status::Stopped(Reason::NewCode) {
            l.differs = None;
        }
        l.stop = view.stop;
        back(doc);
        refresh(doc, &view.regions);
        doc.live.as_mut().unwrap().fitted = false;
    } else if view.looks && !view.modules.is_empty() && l.modules != view.modules {
        // In a busy program some memory comes and goes every second. Only another module is worth laying it all out
        // again. What else is new is taken in once somebody wants to go there, see `grow`.
        l.modules = view.modules.clone();
        refresh(doc, &view.regions);
        doc.live.as_mut().unwrap().fitted = false;
    }
    let l = doc.live.as_mut().unwrap();
    if !std::mem::replace(&mut l.fitted, true) {
        l.fit(view, of);
    }
    learn(doc, view, ctx);
    compare(doc, view, ctx);
    describe(doc, view, of, ctx);
}

/// See whether the program itself is still what its file says: at the first stop or the first look, and again when it
/// has made new code. Not for the libraries, whose memory is large and hardly ever changed.
fn compare(doc: &mut Doc, view: &View, ctx: &Context) {
    let l = doc.live.as_mut().unwrap();
    let Some(m) = view.main().filter(|_| (view.stopped() || view.looks) && l.comparing.is_none()) else { return };
    let Some(Some(f)) = l.known.get(&m.path) else { return };
    if l.differs.as_ref().is_some_and(|d| d.0 == m.base) {
        return;
    }
    let (f, base, memory) = (f.clone(), m.base, l.memory.clone());
    // Whoever changed a byte, what the file says about it does not hold any more.
    l.comparing = Some(Job::spawn(Doc::wake(ctx), move |t| (base, Arc::new(version::compare(&f.snap, &f.image, &|va, out| memory.read(va, out), base, &[], t)))));
}

/// Show memory as it was at a moment, as far as that is known. Addresses stay laid out as they are
/// now, because nothing could be read where there is no memory any more.
pub fn show(doc: &mut Doc, m: &Moment) {
    let Some(l) = doc.live.as_mut().filter(|l| l.when != m.when) else { return };
    if m.when == When::Now {
        return back(doc);
    }
    l.when = m.when;
    let Ok(bytes) = l.layout.bytes(m.memory.clone()) else { return };
    // What differs from the moment shown before is not what the program changed.
    let changed = std::mem::take(&mut l.changed);
    let was = put(doc, Buffer::live(bytes));
    doc.live.as_mut().unwrap().aside.get_or_insert((was, changed));
}

/// Show the bytes of now again, as they were left.
fn back(doc: &mut Doc) {
    let l = doc.live.as_mut().unwrap();
    l.when = When::Now;
    if let Some((buffer, changed)) = l.aside.take() {
        l.changed = changed;
        put(doc, buffer);
    }
}

/// Add to a number as it stands in memory, of 4 or 8 bytes.
pub(super) fn slide(field: &mut [u8], by: u64) {
    let mut v = [0; 8];
    v[..field.len()].copy_from_slice(field);
    field.copy_from_slice(&u64::from_le_bytes(v).wrapping_add(by).to_le_bytes()[..field.len()]);
}

/// Where the document of the memory has just these bytes now, if they lie together in it. Only what differs from
/// them is ever sent, so elsewhere nothing may be written through it.
pub fn holds(doc: &Doc, va: u64, bytes: &[u8]) -> Option<u64> {
    let l = doc.live.as_ref().filter(|l| l.when == When::Now)?;
    let (from, last) = (l.layout.offset(va)?, l.layout.offset(va.checked_add(bytes.len() as u64 - 1)?)?);
    (last.wrapping_sub(from) == bytes.len() as u64 - 1 && *doc.buffer.view().slice(from..last + 1) == *bytes).then_some(from)
}

/// Somebody wrote to the program without the document. That is in the picture of this stop from now on, or
/// typing the old value there would seem to change nothing, and what the user did would pass for the program's work.
pub fn wrote(doc: &mut Doc, va: u64, bytes: &[u8]) {
    let Some(l) = &mut doc.live else { return };
    let shown = l.aside.is_none();
    let buffer = l.aside.as_mut().map_or(&mut doc.buffer, |a| &mut a.0);
    let mut from = 0;
    while from < bytes.len() {
        let Some(at) = l.layout.offset(va.wrapping_add(from as u64)) else {
            from += 1;
            continue;
        };
        // As far as it lies together.
        let n = (from + 1..bytes.len()).take_while(|i| l.layout.offset(va.wrapping_add(*i as u64)) == Some(at + (i - from) as u64)).count() + 1;
        buffer.overwrite(at, &bytes[from..from + n], from > 0);
        from += n;
    }
    if shown {
        (l.sent, l.clean) = (buffer.generation, buffer.snapshot());
    }
}

/// Exchange the bytes of the document for others that the program need not be told about.
fn put(doc: &mut Doc, mut buffer: Buffer) -> Buffer {
    // A generation is never used twice, or views would take the one for the other.
    buffer.generation = doc.buffer.generation + 1;
    let l = doc.live.as_mut().unwrap();
    (l.sent, l.clean) = (buffer.generation, buffer.snapshot());
    std::mem::replace(&mut doc.buffer, buffer)
}

/// Take in what memory there is right now. A program that runs has got more since it stood, but only a
/// stop tells what that is used for.
pub fn grow(doc: &mut Doc, view: &View) {
    let now = doc.live.as_ref().filter(|l| l.when == When::Now);
    let Some(map) = now.and_then(|l| l.memory.map().or_else(|| view.looks.then(|| view.regions.to_vec()))) else { return };
    let kind = |va: u64| view.regions.get(view.regions.partition_point(|r| r.range.end <= va)).filter(|r| r.range.contains(&va)).map(|r| r.kind);
    refresh(doc, &map.into_iter().map(|r| Region { kind: kind(r.range.start).unwrap_or(r.kind), ..r }).collect());
}

/// The debugger has the program now, so its memory is read through that. What is shown stays where it is.
pub fn hand_over(doc: &mut Doc, memory: SharedMemory) {
    if let Some(l) = &mut doc.live {
        l.memory = memory;
        reread(doc);
    }
}

/// Show what the program has now, whatever was typed. That is no change the program made.
pub fn reread(doc: &mut Doc) {
    let Some(regions) = doc.live.as_ref().map(|l| l.regions.clone()) else { return };
    refresh(doc, &regions);
    doc.live.as_mut().unwrap().changed.clear();
}

/// Whether something was typed that cannot be written. The bytes of the program are shown again instead.
pub fn unwritten(doc: &mut Doc) -> bool {
    let typed = doc.live.as_ref().is_some_and(|l| l.sent != doc.buffer.generation);
    if typed {
        reread(doc);
    }
    typed
}

/// Take in the memory after another stop, with the view staying on its addresses.
fn refresh(doc: &mut Doc, regions: &Arc<[Region]>) {
    let l = doc.live.as_mut().unwrap();
    let (old, was) = (doc.buffer.snapshot(), l.layout.clone());
    if l.regions != *regions {
        l.layout = Arc::new(Layout::new(regions));
        l.regions = regions.clone();
        l.described.clear();
    }
    let Ok(bytes) = l.layout.bytes(l.memory.clone()) else { return };
    let top = (doc.view.scroll * doc.view.cols as f64) as u64;
    // What was looked at last time, nearest the cursor first, compared address by address.
    let mut seen = doc.buffer.seen();
    seen.sort_by_key(|r| r.start.abs_diff(doc.view.cursor).min(r.end.abs_diff(doc.view.cursor)));
    doc.buffer.refresh(bytes);
    let mut changed: Vec<Range<u64>> = vec![];
    let mut left = COMPARE;
    for r in seen {
        let r = r.start..r.end.min(r.start + left);
        left -= r.end - r.start;
        let mut at = r.start;
        while at < r.end {
            // A page at a time: regions may have moved in the document.
            let end = r.end.min((at / 4096 + 1) * 4096);
            if let Some(to) = was.address(at).and_then(|va| l.layout.offset(va)) {
                let (a, b) = (old.slice(at..end), doc.buffer.view().slice(to..to + (end - at)));
                for (i, _) in a.iter().zip(b.iter()).enumerate().filter(|(_, (x, y))| x != y) {
                    let p = to + i as u64;
                    match changed.last_mut() {
                        Some(c) if c.end == p => c.end += 1,
                        _ => changed.push(p..p + 1),
                    }
                }
            }
            at = end;
        }
        if left == 0 {
            break;
        }
    }
    changed.sort_by_key(|r| r.start);
    l.changed = changed;
    if was != l.layout {
        // Stay on the same address, not the same offset.
        let len = doc.buffer.len();
        let to = |o: u64| was.address(o).and_then(|va| l.layout.offset(va)).unwrap_or(o.min(len));
        doc.view.cursor = to(doc.view.cursor);
        doc.view.anchor = doc.view.anchor.map(to);
        doc.disasm.light.map(to);
        doc.disasm.anchor = to(doc.disasm.anchor);
        let row = to(top) as f64 / doc.view.cols.max(1) as f64;
        doc.view.target += row.floor() - doc.view.scroll.floor();
        doc.view.scroll = row.floor() + doc.view.scroll.fract();
        doc.bookmarks.iter_mut().for_each(|b| {
            let n = b.end - b.start;
            b.start = to(b.start);
            b.end = b.start + n;
        });
        doc.search.matches = Arc::default();
    }
    l.sent = doc.buffer.generation;
    l.clean = doc.buffer.snapshot();
}

/// Read the files behind newly loaded modules, in the background.
fn learn(doc: &mut Doc, view: &View, ctx: &Context) {
    let l = doc.live.as_mut().unwrap();
    if l.learning.is_some() {
        return;
    }
    let main = view.main().map(|m| m.path.clone());
    let new: Vec<PathBuf> = view.modules.iter().map(|m| m.path.clone()).filter(|p| !p.as_os_str().is_empty() && !l.known.contains_key(p)).collect();
    if new.is_empty() {
        return;
    }
    let options = doc.symbols_from.clone();
    let chosen = l.chosen.clone();
    l.learning = Some(Job::spawn(Doc::wake(ctx), move |t| {
        new.into_par_iter()
            .map(|p| {
                let full = Some(&p) == main.as_ref();
                let options = Options { chosen: chosen.clone().filter(|_| full), ..options.clone() };
                let f = if t.cancelled() { None } else { module(&p, full, &options, t) };
                (p, f)
            })
            .collect()
    }));
}

/// `full` also analyses the code, which is worth it for the program itself but not for every library.
/// Of those that came with the program it is known where functions start, to learn from them too.
fn module(path: &Path, full: bool, options: &Options, token: &jobs::Token) -> Option<ModuleFacts> {
    let snap = Buffer::open(path).ok()?.snapshot();
    let image = Arc::new(image::parse_with(&snap.all(), token)?);
    let facts = if full {
        know::facts(&snap, Some(&image), image.arch, Some(path), options, None, token)
    } else {
        let mut facts = Facts { debug: sym::debug::load(&snap, &image, Some(path), options, token), ..Default::default() };
        if !of_windows(path) {
            let named = Arc::new(image.with_symbols(facts.debug.symbols.clone()));
            facts.starts = sym::derive::starts(&sym::Code { snap: &snap, image: Some(&named), arch: image.arch, token }).into();
        }
        facts
    };
    Some(ModuleFacts { snap, image, facts: Arc::new(facts) })
}

/// Rebuild names and types when modules or the memory layout changed.
fn describe(doc: &mut Doc, view: &View, of: Projects, ctx: &Context) {
    let l = doc.live.as_mut().unwrap();
    let now: Vec<(u64, bool)> = view.modules.iter().map(|m| (m.base, l.known.contains_key(&m.path))).chain([(0, true)]).collect();
    if l.described == now {
        return;
    }
    l.described = now;
    let differs = |m: &Module| l.differs.as_ref().filter(|d| d.0 == m.base).map(|d| d.1.clone()).unwrap_or_default();
    let known: Vec<Known> = view.modules.iter().filter_map(|m| Some(Known { module: m.clone(), file: l.known.get(&m.path)?.clone()?, differs: differs(m) })).collect();
    let image = Arc::new(live::image(view, &l.layout, &known));
    let facts = live::facts(&l.layout, &known);
    doc.project = l.corrected(view, of);
    doc.little_endian = true;
    doc.describe(ctx, image, facts);
}

/// Edits made in the document since the last call, as commands for the program. `edits` remembers them:
/// the document forgets its own whenever the program moves on.
pub fn writes(doc: &mut Doc, edits: &mut Edits) -> Vec<Command> {
    let Some(l) = &mut doc.live else { return vec![] };
    if l.sent == doc.buffer.generation {
        return vec![];
    }
    l.sent = doc.buffer.generation;
    // Compare with what the program was last given, so undo is sent too.
    let now = doc.buffer.snapshot();
    let patched = |s: &Snapshot| s.patches(100_000).into_iter().map(|p| p.offset..p.offset + p.new.len() as u64).collect::<Vec<_>>();
    let mut ranges = patched(&now);
    ranges.extend(patched(&l.clean));
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<(u64, Vec<u8>)> = vec![];
    let mut done = 0;
    for r in ranges {
        // The two lists overlap.
        let r = r.start.max(done)..r.end;
        if r.is_empty() {
            continue;
        }
        done = r.end;
        let (new, old) = (now.slice(r.clone()), l.clean.slice(r.clone()));
        for (i, (&n, &o)) in new.iter().zip(old.iter()).enumerate().filter(|(_, (n, o))| n != o) {
            let Some(va) = l.layout.address(r.start + i as u64) else { continue };
            // What is typed into an earlier stop never gets to the program.
            if l.when == When::Now {
                edits.note(va, o, n);
            }
            match out.last_mut() {
                Some((at, b)) if *at + b.len() as u64 == va => b.push(n),
                _ => out.push((va, vec![n])),
            }
        }
    }
    let out = out.into_iter().map(|(va, b)| Command::Write(va, b)).collect();
    l.clean = now;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbg::{Memory, RegionKind};
    use std::sync::Mutex;

    /// Two regions of memory that tests can change.
    struct Fake(Mutex<HashMap<u64, u8>>);
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let m = self.0.lock().unwrap();
            out.iter_mut().enumerate().for_each(|(i, b)| *b = m.get(&(va + i as u64)).copied().unwrap_or(0));
            out.len()
        }
    }

    fn region(range: Range<u64>) -> Region {
        Region { range, kind: RegionKind::Private, read: true, write: true, exec: false, guard: false }
    }

    #[test]
    fn follows_the_program_from_stop_to_stop() {
        let ctx = Context::default();
        let mem = Arc::new(Fake(Mutex::new(HashMap::from([(0x20010, 7)]))));
        let mut view = View { regions: vec![region(0x10000..0x12000), region(0x20000..0x21000)].into(), status: Status::Stopped(Reason::Step), stop: 1, ..Default::default() };
        let mut doc = open(1, &view, mem.clone(), Options::default(), None, &ctx).unwrap();
        let at = |d: &Doc, va| d.live.as_ref().unwrap().layout.offset(va).unwrap();
        doc.view.cursor = at(&doc, 0x20010);
        assert_eq!(doc.buffer.view().byte(doc.view.cursor), Some(7));

        // The program changes a byte we looked at, and one we did not.
        mem.0.lock().unwrap().extend([(0x20010, 8), (0x10005, 1)]);
        assert_eq!(doc.buffer.view().byte(doc.view.cursor), Some(7), "one stop is one consistent picture");
        view.stop = 2;
        update(&mut doc, &view, &|_| None, &ctx);
        let o = at(&doc, 0x20010);
        assert_eq!(doc.buffer.view().byte(o), Some(8));
        assert_eq!(doc.live.as_ref().unwrap().changed, [o..o + 1]);

        // A new region below moves everything in the document; the cursor stays on its address.
        view.regions = [region(0x4000..0x5000)].iter().chain(&*view.regions).cloned().collect();
        view.stop = 3;
        update(&mut doc, &view, &|_| None, &ctx);
        assert_eq!(doc.view.cursor, at(&doc, 0x20010));
        assert_ne!(doc.view.cursor, o);
        assert!(doc.live.as_ref().unwrap().changed.is_empty());
        assert!(!doc.buffer.dirty());
    }

    /// What an analysis says about a function of a module that no file is behind.
    #[test]
    fn what_registers_hold_reaches_the_listing() {
        let ctx = Context::default();
        let view = View { regions: vec![region(0x10000..0x11000)].into(), status: Status::Stopped(Reason::Step), stop: 1, ..Default::default() };
        let mut doc = open(1, &view, Arc::new(Fake(Mutex::default())), Options::default(), None, &ctx).unwrap();
        let l = doc.live.as_mut().unwrap();
        let said = Action::SetHolds { function: 0x10010, register: 3, at: vec![(0..8, "Player".into())] };
        let Home::Memory(a) = l.translate(&view, said) else { panic!("no file is behind it") };
        crate::ui::session::edit(&mut l.own, a);
        l.outdated();
        update(&mut doc, &view, &|_| None, &ctx);
        while doc.activity().is_some() || doc.know.holds.is_empty() {
            doc.poll(&ctx, &Default::default());
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!([(0x10010, 3), (0x10017, 3), (0x10018, 3), (0x10010, 4), (0x1000F, 3)].map(|(ip, r)| doc.know.held(ip, r)), [Some("Player"), Some("Player"), None, None, None]);
    }

    #[test]
    fn edits_and_undo_reach_the_program() {
        let ctx = Context::default();
        let view = View { regions: vec![region(0x10000..0x11000)].into(), status: Status::Stopped(Reason::Step), stop: 1, ..Default::default() };
        let mut doc = open(1, &view, Arc::new(Fake(Mutex::default())), Options::default(), None, &ctx).unwrap();
        let mut edits = Edits::default();
        assert!(writes(&mut doc, &mut edits).is_empty());
        doc.write(0x20, &[1, 2, 3], false, 0.0);
        let mut w = |d: &mut Doc| writes(d, &mut edits).into_iter().map(|c| match c { Command::Write(a, b) => (a, b), c => panic!("{c:?}") }).collect::<Vec<_>>();
        assert_eq!(w(&mut doc), [(0x10020, vec![1, 2, 3])]);
        assert!(w(&mut doc).is_empty());
        doc.write(0x21, &[9], false, 0.0);
        assert_eq!(w(&mut doc), [(0x10021, vec![9])]);
        doc.undo(false, 0.0);
        doc.undo(false, 0.0);
        assert_eq!(w(&mut doc), [(0x10020, vec![0, 0, 0])]);
        // The size of memory is not ours to change.
        doc.buffer.insert(0, &[1], false);
        doc.buffer.delete(0..4);
        assert_eq!(doc.len(), 0x1000);
    }
}
