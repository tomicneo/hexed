//! What is known of the PDBs behind a document, and what is still being asked of them.
//!
//! Nothing here waits: what is not known yet is noted, asked in the background, and there in a later frame.
use crate::{
    core::jobs::{Job, Poll, Token},
    re::{
        know::Locals,
        source::{At, Code, Definition, FileId, Ink, Lines, Place, Roots, SourceFile, Text, Variable, find, ground},
        sym::PdbId,
        types::TypeLib,
    },
    ui::{doc::Doc, session::same_path},
};
use super::near::{Near, Stamp, stamp};
use eframe::egui::Context;
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::Hash,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Answers that are kept. A question asked while drawing is noted, and all of one frame are answered
/// together by one job.
pub(super) struct Cache<K, V> {
    known: HashMap<K, Option<Arc<V>>>,
    wanted: Vec<K>,
    asked: Option<(Vec<K>, Job<Vec<(K, V)>>)>,
    ctx: Option<Context>,
}

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Self { known: HashMap::new(), wanted: vec![], asked: None, ctx: None }
    }
}

/// More than anybody looks at, and little enough to keep.
const KEPT: usize = 200_000;

impl<K: Hash + Eq + Clone + Send + 'static, V: Send + Sync + 'static> Cache<K, V> {
    /// `None` while it is not known, `Some(None)` if there is no answer.
    pub fn ask(&mut self, k: &K) -> Option<Option<Arc<V>>> {
        if let Some(v) = self.known.get(k) {
            return Some(v.clone());
        }
        if !self.wanted.contains(k) && self.asked.as_ref().is_none_or(|a| !a.0.contains(k)) {
            self.wanted.push(k.clone());
            // The end of a job that runs draws another frame by itself.
            if let Some(ctx) = self.ctx.as_ref().filter(|_| self.asked.is_none()) {
                ctx.request_repaint();
            }
        }
        None
    }

    /// What is known already, without asking.
    pub fn peek(&self, k: &K) -> Option<&V> {
        self.known.get(k)?.as_deref()
    }

    /// Whether it was asked and has no answer yet.
    pub fn waits(&self, k: &K) -> bool {
        self.wanted.contains(k) || self.asked.as_ref().is_some_and(|a| a.0.contains(k))
    }

    pub fn get(&mut self, k: &K) -> Option<Arc<V>> {
        self.ask(k).flatten()
    }

    /// Take in what was found, and ask what was wanted in the frame before. Returns whether there is news.
    pub fn poll(&mut self, ctx: &Context, work: impl FnOnce(Vec<K>, &Token) -> Vec<(K, V)> + Send + 'static) -> bool {
        if self.ctx.is_none() {
            self.ctx = Some(ctx.clone());
        }
        let mut news = false;
        if let Some((keys, job)) = self.asked.take() {
            match job.poll() {
                Poll::Pending => self.asked = Some((keys, job)),
                done => {
                    if self.known.len() > KEPT {
                        self.known.clear();
                    }
                    self.known.extend(keys.into_iter().map(|k| (k, None)));
                    if let Poll::Ready(found) = done {
                        self.known.extend(found.into_iter().map(|(k, v)| (k, Some(Arc::new(v)))));
                    }
                    news = true;
                }
            }
        }
        let wanted = std::mem::take(&mut self.wanted);
        if self.asked.is_none() && !wanted.is_empty() {
            let keys = wanted.clone();
            self.asked = Some((keys, Job::spawn(Doc::wake(ctx), move |t| work(wanted, t))));
        }
        news
    }

    pub fn busy(&self) -> bool {
        self.asked.is_some() || !self.wanted.is_empty()
    }
}

/// A source file on this computer, or why there is none.
pub(super) struct File {
    pub id: FileId,
    pub source: SourceFile,
    pub place: Place,
    /// Lines that became code.
    pub coded: Vec<u32>,
    stamp: Option<Stamp>,
}

impl File {
    pub fn text(&self) -> Option<&Arc<Text>> {
        match &self.place {
            Place::Right(t) | Place::Changed(t) => Some(t),
            _ => None,
        }
    }
    /// Only what the program was made from.
    pub fn right(&self) -> Option<&Text> {
        if let Place::Right(t) = &self.place { Some(t) } else { None }
    }
    /// Where the text lies on this computer.
    pub fn path(&self) -> Option<&Path> {
        self.text().and_then(|t| t.path())
    }
    /// Whether the disk could have another answer by now. Somebody else's files are not expected to.
    fn is_old(&self) -> bool {
        match self.path() {
            Some(p) => stamp(p) != self.stamp,
            None => ground::whose(&self.source.path).is_none(),
        }
    }
}

/// An open PDB with the files that were looked for. Shared by everything that asks it.
pub(super) struct Pdb {
    pub lines: Arc<Lines>,
    pub roots: Roots,
    /// Of a module that no document has. Theirs are in `Doc::know`.
    pub types: Option<Arc<TypeLib>>,
    files: Mutex<HashMap<FileId, Arc<File>>>,
}

impl Pdb {
    pub fn new(lines: Arc<Lines>, roots: Roots) -> Self {
        Self { lines, roots, types: None, files: Mutex::default() }
    }

    /// Reads the disk when a file is asked for the first time, so only jobs do that.
    pub fn file(&self, id: FileId) -> Arc<File> {
        let known = |s: &Self| s.files.lock().unwrap().get(&id).cloned();
        known(self).unwrap_or_else(|| {
            let source = self.lines.source(id);
            let place = find(&source, &self.roots);
            let mut made = File { id, source, place, coded: self.lines.coded(id), stamp: None };
            made.stamp = made.path().and_then(stamp);
            let made = Arc::new(made);
            self.files.lock().unwrap().entry(id).or_insert(made).clone()
        })
    }

    /// The file that a path in another PDB means, or one that lies `here`. Reads the disk like `file`.
    pub fn like(&self, path: &str, here: Option<&Path>) -> Option<FileId> {
        self.lines.file(path).or_else(|| {
            let (here, name) = (here?, here?.file_name()?.to_str()?);
            let ids = self.lines.files().iter().zip(0..).filter(|(f, _)| f.rsplit(['/', '\\']).next().is_some_and(|n| n.eq_ignore_ascii_case(name)) && ground::whose(f).is_none());
            ids.map(|(_, id)| id).find(|id| self.file(*id).path().is_some_and(|p| same_path(p, here)))
        })
    }

    /// The same without the files that have changed on the disk since they were read, if there are any.
    fn again(&self) -> Option<Self> {
        let mut files = self.files.lock().unwrap().clone();
        let had = files.len();
        files.retain(|_, f| !f.is_old());
        (files.len() < had).then(|| Self { lines: self.lines.clone(), roots: self.roots.clone(), types: self.types.clone(), files: Mutex::new(files) })
    }

    /// The line of an instruction, the innermost where functions are inlined.
    fn line(&self, rva: u32) -> Option<super::At> {
        let at = self.lines.at(rva)?;
        let (file, line) = (self.file(at.levels[0].file), at.levels[0].line);
        let text = file.text().map_or("", |t| t.line(line).trim());
        Some(super::At { file: file.source.path.as_str().into(), line, text: text.into() })
    }
}

/// What the text says at an instruction.
pub(super) struct Scene {
    pub at: At,
    /// Of every level, from the innermost on.
    pub vars: Vec<Variable>,
    /// The lines that the function of each level goes over, as far as it has code.
    pub spans: Vec<Range<u32>>,
    /// Where the real function around it lies.
    pub code: Range<u32>,
    /// What the line of each level names, and then what the one before it did.
    pub used: Vec<Vec<String>>,
}

/// Of a longer function only this much around the instruction is looked through.
const AROUND: u32 = 1 << 15;

impl Scene {
    pub fn new(lines: &Lines, rva: u32) -> Option<Self> {
        let at = lines.at(rva)?;
        let code = lines.function(rva).map_or(rva..rva + 1, |f| f.1);
        let mut spans: Vec<Range<u32>> = at.levels.iter().map(|l| l.line..l.line + 1).collect();
        for near in (code.start.max(rva.saturating_sub(AROUND))..code.end.min(rva.saturating_add(AROUND))).filter_map(|r| lines.at(r)) {
            // Counted from the real function, which all have in common.
            for (span, l) in spans.iter_mut().rev().zip(near.levels.iter().rev()).zip(at.levels.iter().rev()).take_while(|((_, l), own)| l.function == own.function && l.file == own.file).map(|(x, _)| x) {
                *span = span.start.min(l.line)..span.end.max(l.line + 1);
            }
        }
        Some(Self { vars: lines.variables(rva), used: vec![vec![]; at.levels.len()], at, spans, code })
    }

    /// Reads the files, so only jobs do that.
    fn read(pdb: &Pdb, rva: u32) -> Option<Self> {
        let mut scene = Self::new(&pdb.lines, rva)?;
        for ((l, span), used) in scene.at.levels.iter().zip(&scene.spans).zip(&mut scene.used) {
            let file = pdb.file(l.file);
            let Some(text) = file.text() else { continue };
            let before = file.coded[..file.coded.partition_point(|n| *n < l.line)].last().filter(|n| span.contains(n));
            for n in [Some(&l.line), before].into_iter().flatten() {
                for name in names(text, *n) {
                    if !used.contains(&name) {
                        used.push(name);
                    }
                }
            }
        }
        Some(scene)
    }
}

/// The names in a line, each with the whole way that leads to it, but none that is called.
fn names(text: &Text, line: u32) -> Vec<String> {
    let s = text.line(line);
    let all = text.inks(line).into_iter().filter(|(_, ink)| matches!(ink, Ink::Name | Ink::Keyword));
    let all: Vec<String> = all.filter(|(r, _)| !s[r.end..].trim_start().starts_with('(')).filter_map(|(r, _)| Some(text.name(line, r.start as u32)?.1)).collect();
    let leads = |a: &str, b: &str| b.strip_prefix(a).is_some_and(|r| r.starts_with(['.', '-', '[']));
    all.iter().filter(|a| !all.iter().any(|b| leads(a, b))).cloned().collect()
}

/// An open PDB, with what was asked of it for one document.
pub(super) struct Loaded {
    pub pdb: Arc<Pdb>,
    /// Reads the types that variables have, which takes a while.
    warming: Option<Job<()>>,
    pub codes: Cache<(FileId, u32), Vec<Code>>,
    pub scenes: Cache<u32, Scene>,
}

impl Loaded {
    /// The function that a line belongs to. `coded` is the first one from there on that has code. `None`
    /// while that is not known.
    pub fn around(&mut self, file: FileId, line: u32, coded: u32) -> Option<Option<Around>> {
        let codes = self.codes.ask(&(file, coded))?;
        let Some((name, rva)) = codes.and_then(|c| c.first().map(|c| (c.function.clone(), c.entries[0]))) else { return Some(None) };
        Some(self.scenes.ask(&rva)?.and_then(|scene| Around::new(scene, name, rva, line)))
    }
}

/// A function in a text, whether it runs or not.
pub(super) struct Around {
    pub scene: Arc<Scene>,
    pub rva: u32,
    /// Which of the functions that are inlined there.
    pub level: usize,
}

impl Around {
    /// `None` if the line is above the function, whose code is merely the next there is.
    pub fn new(scene: Arc<Scene>, function: String, rva: u32, line: u32) -> Option<Self> {
        let level = scene.at.levels.iter().position(|l| l.function == function)?;
        (line >= scene.spans[level].start).then_some(Self { scene, rva, level })
    }
}

pub(super) enum State {
    Waiting,
    Opening(Job<Result<Lines, String>>),
    Open(Box<Loaded>),
    Failed(String),
}

/// A module with a PDB, by the addresses of the document.
pub(super) struct Module {
    pub name: String,
    pub base: u64,
    pub size: u64,
    /// Where it lies when it is a file.
    preferred: u64,
    /// The file it is loaded from.
    path: Option<PathBuf>,
    from: PathBuf,
    id: Option<PdbId>,
    pub state: State,
    /// Whether its breakpoints were compared with the lines there are now.
    pub checked: bool,
}

impl Module {
    pub fn open(&self) -> Option<&Loaded> {
        if let State::Open(l) = &self.state { Some(l) } else { None }
    }
    pub fn open_mut(&mut self) -> Option<&mut Loaded> {
        if let State::Open(l) = &mut self.state { Some(l) } else { None }
    }
    fn same(&self, w: &Wanted) -> bool {
        self.base == w.base && self.from == *w.from && self.id == *w.id && self.name == w.name
    }
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
}

/// Where to look for the files of a program with this PDB.
pub(super) fn beside(path: Option<&Path>, pdb: &Path, saved: Roots) -> Roots {
    let beside = [path, Some(pdb)].into_iter().flatten().filter_map(Path::parent).map(Path::to_path_buf).collect();
    Roots { beside, ..saved }
}

/// A module that a document has now.
pub(super) struct Wanted<'a> {
    pub name: &'a str,
    pub base: u64,
    pub size: u64,
    pub path: Option<&'a Path>,
    pub from: &'a PathBuf,
    pub id: &'a Option<PdbId>,
    pub image: &'a Arc<crate::re::image::Image>,
    pub snap: &'a dyn Fn() -> crate::core::buffer::Snapshot,
}

/// Definitions by the name of their type. Files are read for them.
pub(super) type Defs = Mutex<HashMap<String, Option<Arc<Definition>>>>;

/// Kept with the document, as `Doc::lines`: its PDB, or for the memory of a program those of its modules.
#[derive(Default)]
pub struct Known {
    pub(super) modules: Vec<Module>,
    /// The program itself among them, also if it has no PDB.
    pub(super) main: Option<Range<u64>>,
    /// The call that is shown, where this document has it.
    pub(super) stop: Option<super::follow::Stop>,
    pub(super) files: Arc<Vec<String>>,
    /// Goes up whenever something could be answered better than before.
    pub(super) version: u64,
    lines: RefCell<Cache<u64, super::At>>,
    /// Made anew with the types of the document.
    pub(super) defs: Arc<Defs>,
    defs_for: (u64, u64),
    /// Addresses of the line that is pointed at, as of the frame before and of this one.
    pub(super) lit: Vec<Range<u64>>,
    pub(super) pointed: Vec<Range<u64>>,
    /// The modules whose names of stack slots the listing has.
    named: Vec<u64>,
    /// Those that are known without being part of a document.
    pub(super) near: Arc<Near>,
}

impl Known {
    pub(super) fn module(&self, va: u64) -> Option<(usize, &Module)> {
        self.modules.iter().enumerate().find(|(_, m)| va.wrapping_sub(m.base) < m.size)
    }

    /// The open PDB of an address, and the address as that counts.
    pub(super) fn at(&self, va: u64) -> Option<(usize, &Loaded, u32)> {
        let (i, m) = self.module(va)?;
        Some((i, m.open()?, u32::try_from(va - m.base).ok()?))
    }

    /// The PDBs whose variables can be asked for without a wait, with the start of their modules.
    pub(super) fn ready(&self) -> impl Iterator<Item = (u64, &Lines)> {
        self.modules.iter().filter_map(|m| Some((m.base, m.open().filter(|l| l.warming.is_none())?))).map(|(base, l)| (base, &*l.pdb.lines))
    }

    /// Whether the PDB of a module is still being read.
    pub(super) fn opening(&self, name: &str) -> bool {
        let m = self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name));
        m.is_some_and(|m| matches!(m.state, State::Waiting | State::Opening(_)) || m.open().is_some_and(|l| l.warming.is_some()))
    }

    /// Have the text around the stop read.
    pub(super) fn look(&mut self) {
        if let Some((i, _, rva)) = self.stop.and_then(|s| self.at(s.va))
            && let Some(l) = self.modules[i].open_mut()
        {
            l.scenes.ask(&rva);
        }
    }

    pub(super) fn line(&self, va: u64) -> Option<super::At> {
        self.at(va)?;
        self.lines.borrow_mut().get(&va).map(|a| (*a).clone())
    }

    /// The program whose PDB names a file.
    pub(super) fn program_of(&self, file: &str) -> Option<PathBuf> {
        self.modules.iter().find(|m| m.open().is_some_and(|l| l.pdb.lines.file(file).is_some()))?.path.clone()
    }

    pub(super) fn busy(&self) -> bool {
        self.lines.borrow().busy()
            || self.modules.iter().any(|m| match &m.state {
                State::Waiting | State::Opening(_) => true,
                State::Open(l) => l.warming.is_some() || l.codes.busy() || l.scenes.busy(),
                State::Failed(_) => false,
            })
    }

    /// All open PDBs, for a job.
    pub(super) fn open(&self) -> Vec<Of> {
        self.modules.iter().filter_map(|m| Some(Of { name: m.name.clone(), base: m.base, size: m.size, pdb: m.open()?.pdb.clone() })).collect()
    }

    /// Bring the modules up to date, opening one PDB after the other. `roots` is what the user said
    /// about a program's files, `share` finds a PDB that another document has open. Returns whether
    /// there are new names of stack slots.
    pub(super) fn sync(&mut self, ctx: &Context, wanted: &[Wanted], roots: &dyn Fn(&Path) -> Option<Roots>, share: &dyn Fn(&Path, &Option<PdbId>) -> Shared, revision: u64) -> bool {
        if self.modules.len() != wanted.len() || !self.modules.iter().zip(wanted).all(|(m, w)| m.same(w)) {
            let mut old = std::mem::take(&mut self.modules);
            self.modules = wanted
                .iter()
                .map(|w| match old.iter().position(|m| m.same(w)) {
                    Some(i) => old.swap_remove(i),
                    None => Module { name: w.name.into(), base: w.base, size: w.size, preferred: w.image.base, path: w.path.map(Path::to_path_buf), from: w.from.clone(), id: w.id.clone(), state: State::Waiting, checked: false },
                })
                .collect();
            self.changed();
        }
        let mut opening = self.modules.iter().any(|m| matches!(m.state, State::Opening(_)));
        let mut news = false;
        for (m, w) in self.modules.iter_mut().zip(wanted) {
            let saved = || w.path.and_then(roots).unwrap_or_default();
            match &mut m.state {
                State::Waiting if !opening => match share(w.from, w.id) {
                    Shared::Open(pdb) => (m.state, news) = (loaded(pdb, ctx), true),
                    Shared::Soon => opening = true,
                    Shared::No => {
                        let (from, snap, image) = (w.from.clone(), (w.snap)(), w.image.clone());
                        m.state = State::Opening(Job::spawn(Doc::wake(ctx), move |t| Lines::open(&from, &snap, &image, t)));
                        opening = true;
                    }
                },
                State::Opening(job) => match job.poll() {
                    Poll::Pending => {}
                    Poll::Ready(Ok(lines)) => {
                        let pdb = Pdb::new(Arc::new(lines), beside(w.path, w.from, saved()));
                        (m.state, news) = (loaded(Arc::new(pdb), ctx), true);
                    }
                    Poll::Ready(Err(why)) => (m.state, news) = (State::Failed(why), true),
                    Poll::Failed => (m.state, news) = (State::Failed("The PDB could not be read".into()), true),
                },
                State::Open(l) => {
                    // The user has shown where the files are.
                    let now = saved();
                    if (&l.pdb.roots.moved, &l.pdb.roots.picked, &l.pdb.roots.folders) != (&now.moved, &now.picked, &now.folders) {
                        let roots = beside(w.path, w.from, now);
                        l.pdb = Arc::new(Pdb::new(l.pdb.lines.clone(), roots));
                        news = true;
                    } else if l.warming.as_ref().is_some_and(|j| !matches!(j.poll(), Poll::Pending)) {
                        l.warming = None;
                    }
                }
                _ => {}
            }
        }
        if news {
            self.changed();
        }
        if self.defs_for != (revision, self.version) {
            (self.defs, self.defs_for) = (Arc::default(), (revision, self.version));
        }
        let ready = |m: &Module| m.open().is_some_and(|l| l.warming.is_none() && !l.pdb.lines.files().is_empty());
        let settled = self.modules.iter().all(|m| matches!(m.state, State::Failed(_)) || m.open().is_some_and(|l| l.warming.is_none()));
        let named: Vec<u64> = self.modules.iter().filter(|m| ready(m)).map(|m| m.base).collect();
        // Names of a module that is gone are not asked for any more, so only new ones count.
        let other = settled && named.iter().any(|m| !self.named.contains(m));
        if settled {
            self.named = named;
        }
        other
    }

    fn changed(&mut self) {
        self.version += 1;
        *self.lines.borrow_mut() = Cache::default();
        let mut files: Vec<String> = self.modules.iter().filter_map(Module::open).flat_map(|l| l.pdb.lines.files()).cloned().collect();
        // The user's own files among a thousand of others.
        files.sort_by_key(|f| ground::whose(f).is_some());
        self.files = Arc::new(files);
    }

    /// The user is back from somewhere else, where files may have been edited.
    pub(super) fn again(&mut self) {
        let mut news = false;
        for l in self.modules.iter_mut().filter_map(Module::open_mut) {
            if let Some(pdb) = l.pdb.again() {
                (l.pdb, news) = (Arc::new(pdb), true);
            }
        }
        if news {
            self.changed();
        }
    }

    /// Ask what was wanted in the frame before.
    pub(super) fn poll(&mut self, ctx: &Context) {
        let all = self.open();
        self.lines.borrow_mut().poll(ctx, move |vas, t| {
            let line = |va: u64| all.iter().find_map(|m| m.pdb.line(m.rva(va)?));
            vas.into_iter().take_while(|_| !t.cancelled()).filter_map(|va| Some((va, line(va)?))).collect()
        });
        for l in self.modules.iter_mut().filter_map(Module::open_mut) {
            let pdb = l.pdb.clone();
            l.codes.poll(ctx, move |keys, t| {
                let mut files: Vec<FileId> = keys.iter().map(|k| k.0).collect();
                files.sort_unstable();
                files.dedup();
                let of = |file: FileId| {
                    let lines: Vec<u32> = keys.iter().filter(|k| k.0 == file).map(|k| k.1).collect();
                    let codes = pdb.lines.all_of(file, &lines);
                    lines.into_iter().map(move |l| (file, l)).zip(codes)
                };
                files.iter().take_while(|_| !t.cancelled()).flat_map(|f| of(*f)).collect()
            });
            let pdb = l.pdb.clone();
            l.scenes.poll(ctx, move |rvas, _| rvas.into_iter().filter_map(|r| Some((r, Scene::read(&pdb, r)?))).collect());
        }
    }

    pub(super) fn locals(&self) -> Option<Arc<dyn Locals>> {
        let all: Vec<_> = self.modules.iter().filter(|m| self.named.contains(&m.base)).filter_map(|m| Some((m.base, m.size, m.preferred, m.open()?.pdb.lines.clone()))).collect();
        (!all.is_empty()).then(|| Arc::new(Slots(all)) as _)
    }
}

/// An open PDB and where its module is, for a job.
#[derive(Clone)]
pub(super) struct Of {
    pub name: String,
    pub base: u64,
    pub size: u64,
    pub pdb: Arc<Pdb>,
}

impl Of {
    pub fn rva(&self, va: u64) -> Option<u32> {
        va.checked_sub(self.base).filter(|d| *d < self.size).and_then(|d| d.try_into().ok())
    }
}

/// Whether another document has the same PDB.
pub(super) enum Shared {
    No,
    Soon,
    Open(Arc<Pdb>),
}

impl Known {
    pub(super) fn share(&self, from: &Path, id: &Option<PdbId>) -> Shared {
        match self.modules.iter().find(|m| m.from == from && m.id == *id).map(|m| &m.state) {
            Some(State::Open(l)) => Shared::Open(l.pdb.clone()),
            Some(State::Opening(_)) => Shared::Soon,
            _ => Shared::No,
        }
    }
}

fn loaded(pdb: Arc<Pdb>, ctx: &Context) -> State {
    let lines = pdb.lines.clone();
    // Without files there are only names, which know no variables.
    let warming = (!lines.files().is_empty()).then(|| Job::spawn(Doc::wake(ctx), move |_| lines.warm()));
    State::Open(Box::new(Loaded { pdb, warming, codes: Cache::default(), scenes: Cache::default() }))
}

/// Names of stack slots, for the modules where they lie in the document.
struct Slots(Vec<(u64, u64, u64, Arc<Lines>)>);

impl Locals for Slots {
    fn slots(&self, function: u64) -> Vec<(i32, String, String)> {
        let of = self.0.iter().find(|m| function.wrapping_sub(m.0) < m.1);
        of.map_or(vec![], |m| m.3.slots(function.wrapping_sub(m.0).wrapping_add(m.2)))
    }

    fn arguments(&self, function: u64) -> Vec<(String, String)> {
        let of = self.0.iter().find(|m| function.wrapping_sub(m.0) < m.1);
        of.map_or(vec![], |m| m.3.arguments(function.wrapping_sub(m.0).wrapping_add(m.2)))
    }
}
