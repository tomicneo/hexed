//! Lines and variables of one PDB.
use super::{
    Checksum, SourceFile,
    frame::Flow,
    module::{self, Around, Base, Bytes, Function, Module, Row, Var},
    names::Names,
    vars::{self, Table, Variable},
};
use crate::{
    core::{buffer::Snapshot, jobs::Token},
    re::{
        evidence,
        image::Image,
        know::Locals,
        sym::debug,
        types::{Kind, Type, Types},
    },
};
use pdb2::{FallibleIterator, PDB, StreamIndex};
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicI64, Ordering::Relaxed},
    },
};

/// Number of a file in `Lines::files`.
pub type FileId = u32;

/// Lines and variables of one PDB. Opening it costs little: a module is read when something in it is
/// asked for, and the last ones are kept. The file stays closed in between, so that the program can be
/// built again. Addresses are offsets from the base of the image.
pub struct Lines {
    pdb: PathBuf,
    /// The contents, if the file on disk is a compressed one.
    unpacked: Option<Vec<u8>>,
    key: String,
    image: Arc<Image>,
    snap: Snapshot,
    files: Vec<String>,
    by_name: HashMap<String, FileId>,
    /// Modules that contain code or types of each file.
    users: Vec<Vec<u16>>,
    units: Vec<Unit>,
    /// Which module each stretch of code comes from, by address.
    code: Vec<(Range<u32>, u16)>,
    /// Whether the PDB says that its sources lie on a server.
    pub served: bool,
    table: OnceLock<Table>,
    names: OnceLock<Names>,
    /// Names of inlined functions that were asked for.
    inlined: Mutex<HashMap<u32, String>>,
    modules: Recent<u16, Module>,
    /// The code of functions, and their variables, by where they start.
    flows: Recent<(u32, u32), Flow>,
    vars: Recent<u32, Vec<Var>>,
    problem: Mutex<Problem>,
}

#[derive(Default)]
enum Problem {
    #[default]
    None,
    /// Someone else may have the file for a moment, so it is tried again with the next question.
    Now(String),
    /// Another PDB lies there now.
    Gone,
}

const GONE: &str = "The program was built again since its debug information was read";

/// Nothing of this fails halfway, so what another thread left behind is whole.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What was used last, up to a number of bytes.
struct Recent<K, V> {
    limit: usize,
    inner: Mutex<Shelf<K, V>>,
}

struct Shelf<K, V> {
    /// Counts the uses.
    clock: u64,
    weight: usize,
    /// With its weight and its last use.
    all: HashMap<K, (Arc<V>, usize, u64)>,
}

impl<K: Hash + Eq + Copy, V> Recent<K, V> {
    fn new(limit: usize) -> Self {
        Self { limit, inner: Mutex::new(Shelf { clock: 0, weight: 0, all: HashMap::new() }) }
    }
    fn get(&self, key: K) -> Option<Arc<V>> {
        let s = &mut *lock(&self.inner);
        s.clock += 1;
        let (v, _, used) = s.all.get_mut(&key)?;
        *used = s.clock;
        Some(v.clone())
    }
    fn put(&self, key: K, value: V, weight: usize) -> Arc<V> {
        let value = Arc::new(value);
        let s = &mut *lock(&self.inner);
        s.clock += 1;
        s.weight += weight;
        if let Some(old) = s.all.insert(key, (value.clone(), weight, s.clock)) {
            s.weight -= old.1;
        }
        while s.weight > self.limit
            && let Some(oldest) = s.all.iter().filter(|(k, _)| **k != key).min_by_key(|(_, v)| v.2).map(|(k, _)| *k)
        {
            s.weight -= s.all.remove(&oldest).map_or(0, |v| v.1);
        }
        value
    }
}

struct Unit {
    stream: u16,
    symbols: u32,
    old_lines: u32,
    lines: u32,
}

/// The PDB while it is open.
#[derive(Clone, Copy)]
struct Open<'a, 'm> {
    source: debug::Bytes<'a>,
    map: &'m debug::Map<'a>,
}

/// One function in a stack of inlined ones, and the line in it.
#[derive(Clone, PartialEq, Debug)]
pub struct Level {
    pub function: String,
    pub file: FileId,
    pub line: u32,
}

/// The line of an instruction.
#[derive(Clone, PartialEq, Debug)]
pub struct At {
    /// The innermost function first, then those it is inlined into; the last is a real function.
    pub levels: Vec<Level>,
    /// How many of the inner levels begin with this very instruction. Someone who has just come here
    /// stands before those calls, on the line `levels[begins]`, and goes into one without moving.
    pub begins: usize,
}

impl At {
    /// Which level someone stands on who has just come here.
    pub fn fresh(&self) -> usize {
        self.begins.min(self.levels.len() - 1)
    }

    /// Which level someone stands on after a step over a line, or a return, that began `depth` levels
    /// deep: not in a call that begins here, nor in one that was stepped over and goes on here.
    pub fn over(&self, depth: usize) -> usize {
        self.begins.max(self.levels.len().saturating_sub(depth))
    }
}

/// One place that a line became: in a function, an instance of a template, or where it was inlined.
#[derive(Clone, PartialEq, Debug)]
pub struct Code {
    pub function: String,
    pub inlined: bool,
    /// Where a breakpoint for the line belongs: wherever control comes to it from elsewhere. For the
    /// line that a function begins with it is where the arguments are in place, which can be the first
    /// instruction behind `ranges`; `at` names the next line there.
    pub entries: Vec<u32>,
    pub ranges: Vec<Range<u32>>,
    /// The line goes on from one of `entries` to another, so that one pass meets several. See `rest`.
    pub again: bool,
}

impl Code {
    /// What to leave after a stop at `entry` before the next one is another pass of the line: going on
    /// begins like a step over this code. Mostly empty, then there is nothing to do.
    pub fn rest(&self, entry: u32) -> Vec<Range<u32>> {
        let after = self.ranges.iter().filter(|r| self.again && r.end > entry + 1);
        after.map(|r| r.start.max(entry + 1)..r.end).collect()
    }
}

/// Where some code begins that is a function or a part of one.
#[derive(Clone, PartialEq, Debug)]
pub struct Start {
    pub code: Range<u32>,
    pub file: FileId,
    pub line: u32,
}

/// What is around an instruction.
struct Here {
    unit: u16,
    module: Arc<Module>,
    function: Option<usize>,
    /// The inlined functions, outermost first.
    chain: Vec<u32>,
}

impl Here {
    fn function(&self) -> Option<&Function> {
        self.module.functions.get(self.function?)
    }
}

/// The same file under another spelling is still the same file.
fn same(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn merged(mut v: Vec<Range<u32>>) -> Vec<Range<u32>> {
    v.sort_by_key(|r| r.start);
    let mut out: Vec<Range<u32>> = vec![];
    for r in v {
        match out.last_mut() {
            Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

fn without(from: Vec<Range<u32>>, cut: &[Range<u32>]) -> Vec<Range<u32>> {
    let mut out = vec![];
    for r in from {
        let mut at = r.start;
        for c in cut.iter().filter(|c| c.end > r.start && c.start < r.end) {
            if c.start > at {
                out.push(at..c.start);
            }
            at = at.max(c.end);
        }
        if at < r.end {
            out.push(at..r.end);
        }
    }
    out
}

fn row(rows: &[Row], rva: u32) -> Option<&Row> {
    rows[..rows.partition_point(|r| r.start <= rva)].last().filter(|r| rva < r.end)
}

impl Module {
    /// Which function is around an instruction, by number.
    fn function(&self, rva: u32) -> Option<usize> {
        let i = self.functions.partition_point(|f| f.range.start <= rva).checked_sub(1)?;
        self.functions[i].range.contains(&rva).then_some(i)
    }

    /// Where the frame of a function stands, its arguments are in place and there is a line.
    fn ready(&self, f: &Function) -> u32 {
        let rows = self.own(&f.range);
        let said = Some(f.range.start + f.ready).filter(|_| f.ready > 0);
        // Compilers that do not record it begin a new line there. Optimised code mixes the prologue
        // with the first lines, so there it is the first line that counts.
        let second = rows.get(1).filter(|r| (f.tracked || said.is_none()) && r.line != 0 && rows[0].line != 0).map(|r| r.start);
        let at = second.into_iter().chain(said).min().unwrap_or(f.range.start);
        // Checks for the debugger that a compiler puts in front belong to no line.
        rows.iter().find(|r| r.end > at && r.line != 0).map_or(at, |r| at.max(r.start))
    }
    /// The rows of a function, or of whatever has lines but no function, such as assembler code.
    fn own(&self, code: &Range<u32>) -> &[Row] {
        let i = self.rows.partition_point(|r| r.start < code.start);
        let n = self.rows[i..].partition_point(|r| r.start < code.end);
        &self.rows[i..i + n]
    }
}

impl Function {
    /// The inlined functions around an instruction, outermost first.
    pub fn chain(&self, rva: u32) -> Vec<u32> {
        let mut out: Vec<u32> = vec![];
        // A child always comes after its parent. Nobody inlines hundreds of functions into each other.
        for (i, s) in self.sites.iter().enumerate() {
            if s.parent == out.last().copied() && out.len() < 200 && row(&s.rows, rva).is_some() {
                out.push(i as u32);
            }
        }
        out
    }
}

impl Lines {
    /// `pdb` is the file that `DebugState::Loaded` names, `image` and `snap` the program.
    pub fn open(pdb: &Path, snap: &Snapshot, image: &Arc<Image>, token: &Token) -> Result<Self, String> {
        let data = debug::open(pdb, token)?;
        let key = debug::key(&data)?;
        let mut out = Self {
            pdb: pdb.into(),
            unpacked: None,
            key,
            image: image.clone(),
            snap: snap.clone(),
            files: vec![],
            by_name: HashMap::new(),
            users: vec![],
            units: vec![],
            code: vec![],
            served: false,
            table: OnceLock::new(),
            names: OnceLock::new(),
            inlined: Mutex::default(),
            modules: Recent::new(64 << 20),
            flows: Recent::new(16 << 20),
            vars: Recent::new(16 << 20),
            problem: Mutex::default(),
        };
        debug::with(&data, image, |pdb, _, map| {
            let bad = |_| "it is damaged".to_string();
            let dbi = pdb.debug_information().map_err(bad)?;
            let mut modules = dbi.modules().map_err(bad)?;
            let mut taken = HashSet::new();
            while let Ok(Some(m)) = modules.next() {
                let i = m.info();
                // A stream belongs to one module. More that name it are there to be read again and again.
                let stream = if taken.insert(i.stream.0) { i.stream.0 } else { u16::MAX };
                out.units.push(Unit { stream, symbols: i.symbols_size, old_lines: i.lines_size, lines: i.c13_lines_size });
            }
            if let Ok(mut parts) = dbi.section_contributions() {
                while let Ok(Some(c)) = parts.next() {
                    let start = map.va(c.offset).and_then(|va| u32::try_from(va - image.base).ok());
                    if let Some(start) = start.filter(|_| c.size > 0 && c.characteristics.executable() && c.module < out.units.len()) {
                        out.code.push((start..start.saturating_add(c.size), c.module as u16));
                    }
                }
            }
            out.code.sort_by_key(|c| c.0.start);
            out.served = pdb.named_stream(b"srcsrv").is_ok();
            if let Ok(Some(raw)) = pdb.raw_stream(StreamIndex(3)) {
                out.read_files(&raw);
            }
            Ok(())
        })?;
        if out.files.is_empty() {
            return Err("it names no source files".into());
        }
        if let debug::Data::Unpacked(v) = data {
            out.unpacked = Some(v);
        }
        Ok(out)
    }

    /// The list of files by module, which stands in front of everything else, so that no module has to
    /// be read for it.
    fn read_files(&mut self, dbi: &[u8]) -> Option<()> {
        let mut b = Bytes(dbi);
        b.take(24)?;
        let sizes = [b.u32()?, b.u32()?, b.u32()?, b.u32()?];
        b.take(24)?;
        b.take(sizes[..3].iter().try_fold(0usize, |a, n| a.checked_add(*n as usize))?)?;
        let mut b = Bytes(b.take(sizes[3] as usize)?);
        let count = b.u16()? as usize;
        b.u16()?;
        b.take(count * 2)?;
        let counts: Vec<u16> = (0..count).map(|_| b.u16()).collect::<Option<_>>()?;
        let total: usize = counts.iter().map(|n| *n as usize).sum();
        let mut places = Bytes(b.take(total * 4)?);
        let mut known: HashMap<u32, FileId> = HashMap::new();
        for (module, n) in counts.into_iter().enumerate().take(self.units.len()) {
            for _ in 0..n {
                let at = places.u32()?;
                let id = match known.get(&at) {
                    Some(&id) => id,
                    None => {
                        // A name begins behind the end of another, or a few bytes could be thousands of names.
                        let begins = at == 0 || b.0.get(at as usize - 1) == Some(&0);
                        let Some(name) = b.0.get(at as usize..).filter(|_| begins).and_then(|t| Bytes(t).text()).filter(|n| n.len() <= 1000) else { continue };
                        let next = self.files.len() as FileId;
                        let id = *self.by_name.entry(same(&name)).or_insert(next);
                        if id == next {
                            self.files.push(name);
                            self.users.push(vec![]);
                        }
                        known.insert(at, id);
                        id
                    }
                };
                let users = &mut self.users[id as usize];
                if users.last() != Some(&(module as u16)) {
                    users.push(module as u16);
                }
            }
        }
        Some(())
    }

    /// Every source file, by the path the compiler saw. This is text from the PDB: go through `find`.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// A file with its checksums, for `find`. It asks every module that uses the file.
    pub fn source(&self, file: FileId) -> SourceFile {
        let path = self.files.get(file as usize).cloned().unwrap_or_default();
        let users = self.users.get(file as usize).map_or(&[][..], |u| u);
        let told = self.read(users, |_, _, lines, around| module::checksum(lines, around, file)).unwrap_or_default();
        let mut checksums: Vec<Checksum> = vec![];
        for sum in told.into_iter().flatten().filter(|s| *s != Checksum::None) {
            if !checksums.contains(&sum) {
                checksums.push(sum);
            }
        }
        SourceFile { path, checksums }
    }

    pub fn file(&self, path: &str) -> Option<FileId> {
        self.by_name.get(&same(path)).copied()
    }

    /// Why the PDB could not be read when it was last needed.
    pub fn problem(&self) -> Option<String> {
        match &*lock(&self.problem) {
            Problem::None => None,
            Problem::Now(why) => Some(why.clone()),
            Problem::Gone => Some(GONE.into()),
        }
    }

    fn with<T>(&self, f: impl for<'a> FnOnce(&mut PDB<'a, debug::Bytes<'a>>, Open<'a, '_>) -> T) -> Option<T> {
        if matches!(*lock(&self.problem), Problem::Gone) {
            return None;
        }
        let run = || {
            let data = match &self.unpacked {
                Some(_) => None,
                None => Some(debug::open(&self.pdb, &Token::default()).map_err(Problem::Now)?),
            };
            let data: &[u8] = data.as_deref().or(self.unpacked.as_deref()).unwrap_or(&[]);
            if debug::key(data).map_err(Problem::Now)? != self.key {
                return Err(Problem::Gone);
            }
            debug::with(data, &self.image, |pdb, source, map| Ok(f(pdb, Open { source, map }))).map_err(Problem::Now)
        };
        let (out, problem) = match run() {
            Ok(v) => (Some(v), Problem::None),
            Err(p) => (None, p),
        };
        *lock(&self.problem) = problem;
        out
    }

    /// Read a part of the stream of a module: its symbols, and what it says about lines.
    fn stream<'a, T>(&self, unit: u16, pdb: &mut PDB<'a, debug::Bytes<'a>>, f: impl FnOnce(&[u8], &[u8]) -> T) -> Option<T> {
        let unit = self.units.get(unit as usize).filter(|u| u.stream != u16::MAX)?;
        let stream = pdb.raw_stream(StreamIndex(unit.stream)).ok()??;
        let mut b = Bytes(&stream);
        let symbols = b.take(unit.symbols as usize).unwrap_or(&[]);
        b.take(unit.old_lines as usize);
        let lines = b.take(unit.lines as usize).unwrap_or(&[]);
        Some(f(symbols.get(4..).unwrap_or(&[]), lines))
    }

    fn ptr(&self) -> u32 {
        self.image.arch.ptr_size() as u32
    }

    /// Take from each of some modules what is wanted, side by side. `None` if the PDB cannot be opened;
    /// what is damaged is left out.
    fn read<T: Send>(&self, units: &[u16], f: impl Fn(u16, &[u8], &[u8], &Around) -> T + Sync) -> Option<Vec<T>> {
        if units.is_empty() {
            return Some(vec![]);
        }
        self.with(|pdb, open| {
            // Behind a signature, a version and a size stand the texts, which are found by their offset.
            let strings = pdb.named_stream(b"/names").ok();
            let file = |at: u32| self.file(&Bytes(strings.as_ref()?.get(12..)?.get(at as usize..)?).text()?);
            let around = Around { base: self.image.base, map: open.map, file: &file };
            let one = |pdb: &mut Option<_>, &u: &u16| self.stream(u, pdb.as_mut()?, |symbols, lines| f(u, symbols, lines, &around));
            units.par_iter().map_init(|| PDB::open(open.source).ok(), one).flatten().collect()
        })
    }

    fn keep(&self, unit: u16, m: Module) -> Arc<Module> {
        let weight = m.weight();
        self.modules.put(unit, m, weight)
    }

    fn module(&self, unit: u16) -> Arc<Module> {
        if let Some(m) = self.modules.get(unit) {
            return m;
        }
        match self.read(&[unit], |_, symbols, lines, around| module::read(symbols, lines, self.ptr(), around)) {
            Some(read) => self.keep(unit, read.into_iter().next().unwrap_or_default()),
            // It may work the next time.
            None => Arc::default(),
        }
    }

    /// The names of inlined functions by their numbers. If the PDB has to be opened for one, those that
    /// will be needed `soon` are looked up as well.
    fn named(&self, ids: impl Iterator<Item = u32>, soon: impl Iterator<Item = u32>) -> HashMap<u32, String> {
        let mut out = HashMap::new();
        let mut open = vec![];
        {
            let known = lock(&self.inlined);
            for id in ids {
                match known.get(&id) {
                    Some(n) => drop(out.insert(id, n.clone())),
                    None => open.push(id),
                }
            }
        }
        if open.is_empty() {
            return out;
        }
        open.extend(soon);
        self.with(|_, pdb| {
            let data = pdb.source.all();
            if self.names.get().is_none() && let Some(names) = Names::new(data) {
                let _ = self.names.set(names);
            }
            let new: HashMap<u32, String> = open.into_iter().map(|id| (id, self.names.get().and_then(|n| n.of(data, id)).unwrap_or_default())).collect();
            let mut known = lock(&self.inlined);
            if known.len() > 20_000 {
                known.clear();
            }
            known.extend(new.iter().map(|(id, n)| (*id, n.clone())));
            out.extend(new);
        });
        out
    }

    fn unit(&self, rva: u32) -> Option<u16> {
        self.code[..self.code.partition_point(|c| c.0.start <= rva)].last().filter(|c| rva < c.0.end).map(|c| c.1)
    }

    fn place(&self, rva: u32) -> Option<Here> {
        let unit = self.unit(rva)?;
        let module = self.module(unit);
        let function = module.function(rva);
        let chain = function.map_or(vec![], |f| module.functions[f].chain(rva));
        Some(Here { unit, module, function, chain })
    }

    /// What line an instruction belongs to. For a caller in a call stack ask about the byte before
    /// the address it returns to, which can already belong to the next line.
    pub fn at(&self, rva: u32) -> Option<At> {
        let here = self.place(rva)?;
        let (m, f) = (&here.module, here.function());
        let sites = f.map_or(&[][..], |f| &f.sites);
        let names = self.named(here.chain.iter().map(|s| sites[*s as usize].id), sites.iter().map(|s| s.id));
        let outer = row(&m.rows, rva).filter(|r| r.line != 0)?;
        let mut levels = vec![Level { function: f.map_or(String::new(), |f| f.name.clone()), file: outer.file, line: outer.line }];
        let mut begins = 0;
        for &s in &here.chain {
            let s = &sites[s as usize];
            let r = row(&s.rows, rva).filter(|r| r.line != 0)?;
            levels.push(Level { function: names.get(&s.id).cloned().unwrap_or_default(), file: r.file, line: r.line });
            begins = if s.rows[0].start == rva { begins + 1 } else { 0 };
        }
        levels.reverse();
        Some(At { levels, begins })
    }

    /// The code that a step by line stays within: everything that the line of `levels[level]` became
    /// in that function, and code that belongs to no line. Inlined functions count as part of the
    /// line, unless `into`; then the step ends where one begins.
    pub fn statement(&self, rva: u32, level: usize, into: bool) -> Vec<Range<u32>> {
        let run = || {
            let here = self.place(rva)?;
            let (m, f) = (&here.module, here.function());
            let site = here.chain.iter().map(|s| Some(*s)).rev().chain([None]).nth(level)?;
            let rows = match (f, site) {
                (Some(f), Some(s)) => &f.sites[s as usize].rows,
                (Some(f), None) => m.own(&f.range),
                (None, _) => m.own(&self.code[..self.code.partition_point(|c| c.0.start <= rva)].last()?.0),
            };
            let line = row(rows, rva)?;
            let same = rows.iter().filter(|r| r.line == line.line && r.file == line.file);
            let none = m.own(&f.map_or(rva..rva + 1, |f| f.range.clone())).iter().filter(|r| r.line == 0);
            let out = merged(same.chain(none).map(|r| r.start..r.end).collect());
            Some(match f.filter(|_| into) {
                Some(f) => {
                    let deeper = f.sites.iter().filter(|s| s.parent == site).flat_map(|s| &s.rows);
                    without(out, &merged(deeper.map(|r| r.start..r.end).collect()))
                }
                None => out,
            })
        };
        run().unwrap_or_default()
    }

    /// Something from every module with code of a file.
    fn each<T: Send>(&self, file: FileId, f: impl Fn(&Module) -> Vec<T> + Sync) -> Vec<T> {
        let users = self.users.get(file as usize).map_or(&[][..], |u| u);
        let (mut known, mut rest) = (vec![], vec![]);
        for &u in users {
            match self.modules.get(u) {
                Some(m) => known.push(m),
                None => rest.push(u),
            }
        }
        // What nearly every module uses would only push out the few that are looked at.
        let keep = rest.len() <= 32;
        let read = self.read(&rest, |unit, symbols, lines, around| {
            let m = module::read(symbols, lines, self.ptr(), around);
            let out = f(&m);
            if keep {
                self.keep(unit, m);
            }
            out
        });
        known.par_iter().flat_map_iter(|m| f(m)).chain(read.unwrap_or_default().into_par_iter().flatten_iter()).collect()
    }

    /// Every place that a line became. Empty if it has no code; see `coded`.
    pub fn of(&self, file: FileId, line: u32) -> Vec<Code> {
        self.all_of(file, &[line]).pop().unwrap_or_default()
    }

    /// The same for several lines, in their order, going through the modules of the file once.
    pub fn all_of(&self, file: FileId, lines: &[u32]) -> Vec<Vec<Code>> {
        // How much code is looked through at most. Damaged records can say that every function is all of it.
        let left = AtomicI64::new(1 << 28);
        let found = self.each(file, |m| {
            let mut out: Vec<(usize, Code, Option<u32>)> = vec![];
            let mut add = |f: Option<&Function>, inlined: Option<u32>, rows: &mut dyn Iterator<Item = &Row>| {
                let mut mine: Vec<(usize, Range<u32>)> = rows.filter(|r| r.file == file).filter_map(|r| Some((lines.iter().position(|l| *l == r.line)?, r.start..r.end))).collect();
                mine.sort_by_key(|r| r.0);
                for of_line in mine.chunk_by(|a, b| a.0 == b.0) {
                    let ranges = merged(of_line.iter().map(|r| r.1.clone()).collect());
                    let first = ranges[0].start;
                    let (mut entries, mut again) = (vec![], false);
                    if let Some(f) = f.filter(|f| left.fetch_sub(f.range.len() as i64, Relaxed) > 0) {
                        (entries, again) = self.flow(f).entries(&ranges);
                    }
                    if entries.is_empty() {
                        entries.push(first);
                    }
                    // The line of the opening brace is met before the arguments are in place. Optimised code
                    // says where they are from the first instruction on.
                    if let Some(f) = f.filter(|f| inlined.is_none() && first == f.range.start) {
                        let ready = m.ready(f);
                        if !f.tracked || ranges.iter().any(|r| r.contains(&ready)) {
                            entries[0] = ready;
                        }
                    }
                    let function = f.filter(|_| inlined.is_none()).map_or(String::new(), |f| f.name.clone());
                    out.push((of_line[0].0, Code { function, inlined: inlined.is_some(), entries, ranges, again }, inlined));
                }
            };
            add(None, None, &mut m.rows.iter().filter(|r| r.file == file && m.function(r.start).is_none()));
            for f in &m.functions {
                add(Some(f), None, &mut m.own(&f.range).iter());
                f.sites.iter().for_each(|s| add(Some(f), Some(s.id), &mut s.rows.iter()));
            }
            out
        });
        let names = self.named(found.iter().filter_map(|f| f.2), std::iter::empty());
        let mut out = vec![vec![]; lines.len()];
        for (n, code, id) in found {
            out[n].push(Code { function: id.and_then(|id| names.get(&id).cloned()).unwrap_or(code.function), ..code });
        }
        for codes in &mut out {
            codes.sort_by(|a: &Code, b| (a.ranges[0].start, a.inlined, &a.function).cmp(&(b.ranges[0].start, b.inlined, &b.function)));
            // Functions with the same code can be one, named by every module that had it.
            codes.dedup_by(|b, a| a.ranges == b.ranges && a.inlined == b.inlined);
        }
        out
    }

    /// Every line of a file that became code, in order.
    pub fn coded(&self, file: FileId) -> Vec<u32> {
        let mut out = self.each(file, |m| {
            let sites = m.functions.iter().flat_map(|f| &f.sites).flat_map(|s| &s.rows);
            let mut v: Vec<u32> = m.rows.iter().chain(sites).filter(|r| r.file == file && r.line != 0).map(|r| r.line).collect();
            v.sort_unstable();
            v.dedup();
            v
        });
        out.par_sort_unstable();
        out.dedup();
        out
    }

    /// The file and line that each function begins with, by address, for lists of all of them. It goes
    /// through the whole PDB once, in the background, and keeps nothing.
    pub fn starts(&self, token: &Token) -> Vec<Start> {
        let units: Vec<u16> = (0..self.units.len() as u16).filter(|u| self.units[*u as usize].lines > 0).collect();
        let read = self.read(&units, |_, _, lines, around| if token.cancelled() { vec![] } else { module::starts(lines, around) });
        let mut out: Vec<Start> = read.unwrap_or_default().into_iter().flatten().map(|(code, file, line)| Start { code, file, line }).collect();
        out.par_sort_by_key(|s| (s.code.start, s.code.end, s.file, s.line));
        out.dedup_by_key(|s| s.code.start);
        out
    }

    /// The name and extent of the real function around an instruction.
    pub fn function(&self, rva: u32) -> Option<(String, Range<u32>)> {
        self.place(rva)?.function().map(|f| (f.name.clone(), f.range.clone()))
    }

    /// What the calls in some code lead to, as far as the instructions themselves say it, in their order.
    pub fn calls(&self, code: &[Range<u32>]) -> Vec<u32> {
        let mut out = vec![];
        for r in code.iter().filter(|r| r.end > r.start && self.image.arch.is_x86()) {
            let mut bytes = vec![0; (r.end - r.start).min(1 << 16) as usize];
            let n = evidence::bytes(&self.image, &self.snap, self.image.base + r.start as u64, &mut bytes);
            let all = iced_x86::Decoder::with_ip(self.ptr() as u32 * 8, &bytes[..n], r.start as u64, iced_x86::DecoderOptions::NONE);
            out.extend(all.into_iter().filter(|i| i.is_call_near()).map(|i| i.near_branch_target() as u32));
        }
        out
    }

    /// Where a step into a call of `target` should stop: the frame of the function stands, its arguments
    /// are in place and it has a line. `None` if it has no source, so that a step passes over it.
    pub fn ready(&self, target: u32) -> Option<u32> {
        let mut at = target;
        // Programs that are linked bit by bit, as Visual Studio does it, call functions through jumps.
        for _ in 0..4 {
            if let Some(here) = self.place(at)
                && let Some(f) = here.function().filter(|f| f.range.start == at)
            {
                return here.module.own(&f.range).iter().any(|r| r.line != 0).then(|| here.module.ready(f));
            }
            let mut code = [0; 5];
            let read = self.image.arch.is_x86() && evidence::bytes(&self.image, &self.snap, self.image.base + at as u64, &mut code) == code.len();
            let [0xE9, a, b, c, d] = code else { return None };
            at = Some(at.wrapping_add(5).wrapping_add(u32::from_le_bytes([a, b, c, d]))).filter(|_| read)?;
        }
        None
    }

    fn flow(&self, f: &Function) -> Arc<Flow> {
        let key = (f.range.start, f.range.end);
        if let Some(flow) = self.flows.get(key) {
            return flow;
        }
        if !self.image.arch.is_x86() {
            return Arc::default();
        }
        let ptr = self.ptr();
        let frame = match (f.locals, f.params) {
            (Base::Register(r), _) | (_, Base::Register(r)) => vars::register(r, ptr),
            _ => None,
        };
        let read = |r: Range<u32>| {
            let mut out = vec![0; r.len()];
            let n = evidence::bytes(&self.image, &self.snap, self.image.base + r.start as u64, &mut out);
            out.truncate(n);
            out
        };
        let flow = Flow::new(&f.range, ptr, frame.unwrap_or(if ptr == 8 { iced_x86::Register::RBP } else { iced_x86::Register::EBP }), f.frame as i32, &read);
        let weight = flow.weight();
        self.flows.put(key, flow, weight)
    }

    fn vars(&self, unit: u16, f: &Function) -> Arc<Vec<Var>> {
        if let Some(v) = self.vars.get(f.range.start) {
            return v;
        }
        match self.read(&[unit], |_, symbols, _, around| module::variables(symbols, f, self.ptr(), around)) {
            Some(read) => {
                let vars = read.into_iter().next().unwrap_or_default();
                let weight = 100 + vars.iter().map(Var::weight).sum::<usize>();
                self.vars.put(f.range.start, vars, weight)
            }
            None => Arc::default(),
        }
    }

    /// Everything the source calls by a name at an instruction, the innermost scope first.
    pub fn variables(&self, rva: u32) -> Vec<Variable> {
        let run = || {
            let here = self.place(rva)?;
            let f = here.function().filter(|_| self.image.arch.is_x86())?;
            Some(vars::at(f, &self.vars(here.unit, f), &here.chain, rva, &self.flow(f), self.table()?, self.ptr()))
        };
        run().unwrap_or_default()
    }

    /// What a name from `Text::name` stands for at an instruction, in the function at one of the
    /// levels of `at`: the variable that it begins with, and the way from there. What is no variable
    /// is looked for in `this`, which for a lambda also holds what it has captured: `count` becomes
    /// `this` and `->count`.
    pub fn meant(&self, types: &Types, rva: u32, level: usize, name: &str) -> Option<(Variable, String)> {
        let head = &name[..name.find(['.', '[', '-', ':']).unwrap_or(name.len())];
        let all = self.variables(rva);
        let of = |name: &str| all.iter().find(|v| v.level == level && v.name == name).cloned();
        if let Some(v) = of(head) {
            return Some((v, name[head.len()..].into()));
        }
        let this = of("this")?;
        let Type::Pointer(to) = types.strip(&this.ty) else { return None };
        Some((this.clone(), format!("->{}{}", member(types, to, head, 0)?, &name[head.len()..])))
    }

    /// A variable outside of functions as the code of `function` at an instruction means it. An error
    /// names several of which nothing tells the right one.
    pub fn outside(&self, rva: u32, function: &str, name: &str) -> Result<Option<Variable>, String> {
        let module = self.unit(rva).map(|u| self.module(u)).unwrap_or_default();
        self.table().map_or(Ok(None), |t| t.outside(&module.statics, function, name))
    }

    /// Where a type is defined, if the PDB says so. Compilers for C++ do, rustc does not.
    pub fn definition(&self, name: &str) -> Option<(FileId, u32)> {
        self.table()?.places.get(name).copied()
    }

    /// Read what questions about variables begin with, so that they are quick from then on.
    pub fn warm(&self) {
        self.table();
    }

    fn table(&self) -> Option<&Table> {
        if self.table.get().is_none() {
            // Reading all of it again and again would help nobody, so a failure in it stays.
            let at = |open: &Open, offset| u32::try_from(open.map.va(offset)?.checked_sub(self.image.base)?).ok();
            let table = self.with(|pdb, open| catch_unwind(AssertUnwindSafe(|| vars::table(pdb, self.ptr() as u8, &|name| self.file(name), &|offset| at(&open, offset)))).unwrap_or_default())?;
            let _ = self.table.set(table);
        }
        self.table.get()
    }
}

/// The way to a member that C++ finds by its name alone: in the type, in its bases, or in the object
/// whose function made a lambda.
fn member(types: &Types, ty: &Type, name: &str, depth: usize) -> Option<String> {
    let Type::Named(n) = types.strip(ty) else { return None };
    let (Kind::Struct(fields) | Kind::Union(fields)) = &types.get(n)?.kind else { return None };
    if fields.iter().any(|f| *f.name == *name) {
        return Some(name.into());
    }
    fields.iter().filter(|_| depth < 8).find_map(|f| match types.strip(&f.ty) {
        Type::Pointer(to) if &*f.name == "__this" => Some(format!("__this->{}", member(types, to, name, depth + 1)?)),
        // A base has the name of its type.
        ty @ Type::Named(n) if f.name.is_empty() || n.ends_with(&*f.name) => {
            let inner = member(types, ty, name, depth + 1)?;
            Some(if f.name.is_empty() { inner } else { format!("{}.{inner}", f.name) })
        }
        _ => None,
    })
}

impl Locals for Lines {
    fn slots(&self, function: u64) -> Vec<(i32, String, String)> {
        let run = || {
            let rva = u32::try_from(function.checked_sub(self.image.base)?).ok()?;
            let here = self.place(rva)?;
            let f = here.function().filter(|f| f.range.start == rva && self.image.arch.is_x86())?;
            Some(vars::slots(f, &self.vars(here.unit, f), &self.flow(f), self.table()?, self.ptr()))
        };
        run().unwrap_or_default()
    }

    fn arguments(&self, function: u64) -> Vec<(String, String)> {
        let run = || {
            let rva = u32::try_from(function.checked_sub(self.image.base)?).ok()?;
            let here = self.place(rva)?;
            let f = here.function().filter(|f| f.range.start == rva && self.image.arch.is_x86())?;
            Some(vars::arguments(&self.vars(here.unit, f), self.table()?))
        };
        run().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_used_longest_ago_goes_first() {
        let kept = Recent::new(100);
        for k in 0..10 {
            kept.put(k, k, 40);
            assert!(kept.get(0).is_some(), "it is used all the time");
        }
        assert_eq!((0..10).filter(|k| kept.get(*k).is_some()).collect::<Vec<_>>(), [0, 9]);
        // What is too large by itself is still there for the one who asked.
        assert_eq!(*kept.put(10, 10, 1000), 10);
        kept.put(11, 11, 40);
        assert_eq!((0..12).filter(|k| kept.get(*k).is_some()).collect::<Vec<_>>(), [11]);
    }
}
