//! Marks: an `int3` at the start of a function or block that says once that it ran, and is gone then.
//!
//! There can be tens of thousands, so they have a map of their own in `Remote`, are written page by
//! page, and are never put back where the program has changed something.
use super::{engine::Engine, facts::call_before, memory::Remote};
use crate::{
    core::stats,
    dbg::{Learn, Memory, Module, Place, Placed, Ran},
    re::image::{self, Arch},
};
use iced_x86::{Decoder, DecoderOptions};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
    time::{Duration, Instant},
};

const PAGE: u64 = 0x1000;
/// How long the debug loop puts marks into a program that runs before it looks at anything else.
const SLICE: Duration = Duration::from_millis(4);
/// Bits per byte that no code reaches, but what is packed or encrypted does.
const PACKED: f32 = 7.2;
const SAMPLE: usize = 1 << 20;

#[derive(Default)]
pub struct Marks {
    asked: Learn,
    /// A round is to begin as soon as every thread can be looked at.
    begins: bool,
    /// In the program or on their way to it, and whether a function starts there.
    here: HashMap<u64, bool>,
    /// The same that have yet to be written, by page.
    todo: BTreeMap<u64, Vec<u64>>,
    /// Blocks to mark once their function runs.
    blocks: HashMap<u64, Vec<u64>>,
    /// They ran in this round.
    ran: HashSet<u64>,
    /// It has been said that all marks of this round are in place, or must not be said any more.
    told: bool,
    /// Files of modules, to compare with. `None` for one that cannot be read.
    files: HashMap<u64, Option<Original>>,
}

impl Marks {
    pub fn on(&self) -> bool {
        self.asked.on
    }
    pub fn wait(&self) -> bool {
        self.begins || !self.todo.is_empty()
    }
    pub fn at(&self, at: u64) -> bool {
        self.here.contains_key(&at)
    }
    /// Facts were lost, so the round cannot be complete.
    pub fn spoil(&mut self) {
        self.told = true;
    }
}

impl Engine {
    /// Change what is learned. Works while the program runs.
    pub(super) fn learn(&mut self, l: &Learn) {
        if !l.on {
            self.lift_marks();
            return self.learn_calls(vec![]);
        }
        if !self.taps.marks.on() && self.launched.is_none() {
            self.remark("If hexed is ended by force while it learns, the program will crash".into());
        }
        let marks = &mut self.taps.marks;
        if !marks.on() || marks.asked.round != l.round {
            marks.ran.clear();
            marks.begins = true;
        }
        marks.told = false;
        marks.asked = Learn { calls: vec![], ..l.clone() };
        self.learn_calls(l.calls.clone());
        // Threads can only be looked at while they stand still.
        if self.still {
            self.mark_all();
        } else {
            self.taps.marks.begins = true;
        }
    }

    /// Go on with marks that wait. Called now and then while the program runs.
    pub(super) fn go_on_marking(&mut self) {
        if self.window.is_some() || self.pausing || self.closing() {
            return;
        }
        if self.taps.marks.begins {
            self.freeze_all();
            self.find_marks();
            self.thaw_all();
        }
        self.put_marks(Some(Instant::now() + SLICE));
    }

    fn mark_all(&mut self) {
        self.find_marks();
        self.put_marks(None);
    }

    /// Work out where marks belong now, take away the others, and tell which functions run already.
    fn find_marks(&mut self) {
        let asked = std::mem::take(&mut self.taps.marks.asked);
        let starts: BTreeSet<u64> = asked.starts.iter().filter_map(|p| self.resolve(p)).collect();
        let mut blocks: HashMap<u64, Vec<u64>> = HashMap::with_capacity(asked.blocks.len());
        for (p, offsets) in &asked.blocks {
            if let Some(at) = self.resolve(p) {
                blocks.insert(at, offsets.iter().filter(|o| **o != 0).map(|o| at + *o as u64).collect());
            }
        }
        let marks = &mut self.taps.marks;
        marks.asked = asked;
        marks.blocks = blocks;
        marks.todo.clear();
        // A function that is on some stack already does not have to start to run.
        let fresh = std::mem::take(&mut marks.begins) && marks.ran.is_empty();
        let running = if fresh { self.on_stacks(&starts) } else { vec![] };
        let marks = &mut self.taps.marks;
        let mut want: HashMap<u64, bool> = starts.iter().filter(|a| !marks.ran.contains(a) && !running.contains(a)).map(|a| (*a, true)).collect();
        for block in marks.ran.iter().chain(&running).filter_map(|f| marks.blocks.get(f)).flatten() {
            if !marks.ran.contains(block) {
                want.entry(*block).or_insert(false);
            }
        }
        let old = std::mem::take(&mut marks.here);
        let mut gone: Vec<u64> = old.keys().filter(|a| !want.contains_key(a)).copied().collect();
        gone.sort_unstable();
        self.shared.remote.unmark(&gone);
        for at in running {
            self.announce(at, true);
            self.has_run(at);
        }
        for (at, start) in want {
            if old.contains_key(&at) && self.shared.remote.marked(at) {
                self.taps.marks.here.insert(at, start);
                self.announce(at, start);
            } else {
                self.want_mark(at, start);
            }
        }
    }

    fn want_mark(&mut self, at: u64, start: bool) {
        let marks = &mut self.taps.marks;
        if marks.here.insert(at, start).is_none() {
            marks.todo.entry(at & !(PAGE - 1)).or_default().push(at);
        }
    }

    fn announce(&mut self, at: u64, start: bool) {
        let (at, round) = (self.spot(at), self.taps.marks.asked.round);
        self.shared.batch().marked.push(Placed { at, round, start });
    }

    fn has_run(&mut self, at: u64) {
        let marks = &mut self.taps.marks;
        marks.ran.insert(at);
        let (round, order) = (marks.asked.round, marks.ran.len() as u32);
        let at = self.spot(at);
        self.shared.batch().ran.push(Ran { at, round, order });
        self.stale = true;
    }

    /// Write the marks that wait, for so long.
    fn put_marks(&mut self, until: Option<Instant>) {
        while let Some((page, places)) = self.taps.marks.todo.pop_first() {
            self.put_page(page, places);
            if until.is_some_and(|t| Instant::now() >= t) {
                break;
            }
        }
        let marks = &mut self.taps.marks;
        if marks.on() && !marks.wait() && !std::mem::replace(&mut marks.told, true) {
            self.shared.batch().complete = Some(marks.asked.round);
            self.stale = true;
        }
    }

    fn put_page(&mut self, page: u64, places: Vec<u64>) {
        let module = self.view.module_at(page).cloned();
        let bits = self.pointer() as u32 * 8;
        let remote = &self.shared.remote;
        let mut file = [0; PAGE as usize + 16];
        // Code that is not in any file is taken as it is.
        let same = module.as_ref().map(|m| {
            let original = self.taps.marks.files.entry(m.base).or_insert_with(|| Original::open(m, remote));
            original.as_mut().and_then(|o| o.read((page - m.base) as u32, &mut file).then_some(&*o))
        });
        let fits = |at: u64, code: &[u8]| {
            let i = Decoder::with_ip(bits, code, at, DecoderOptions::NONE).decode();
            let from = (at - page) as usize;
            !i.is_invalid()
                && match (&same, &module) {
                    (None, _) | (_, None) => true,
                    (Some(None), _) => false,
                    (Some(Some(o)), Some(m)) => (0..i.len()).all(|n| code[n] == file[from + n] || o.moves((at - m.base) as u32 + n as u32)),
                }
        };
        let put = remote.mark(page, &places, fits);
        for at in places {
            match (put.contains(&at), self.taps.marks.here.get(&at)) {
                (true, Some(&start)) => {
                    self.placed.insert(at);
                    self.announce(at, start);
                }
                _ => drop(self.taps.marks.here.remove(&at)),
            }
        }
    }

    /// A thread has got to `at`: whatever mark is there has done its work.
    pub(super) fn met(&mut self, at: u64) {
        let Some(start) = self.taps.marks.here.remove(&at) else { return };
        self.shared.remote.unmark(&[at]);
        // It may have come by before its mark was written.
        let early = self.taps.marks.todo.get_mut(&(at & !(PAGE - 1))).and_then(|t| t.iter().position(|a| *a == at).map(|i| t.swap_remove(i)));
        if early.is_some() {
            self.announce(at, start);
        }
        self.has_run(at);
        let blocks = self.taps.marks.blocks.get(&at).filter(|_| start).cloned().unwrap_or_default();
        if blocks.is_empty() {
            return;
        }
        // Before the program goes on, so that none is missed.
        let mut pages: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for b in blocks {
            let marks = &mut self.taps.marks;
            if !marks.ran.contains(&b) && marks.here.insert(b, false).is_none() {
                pages.entry(b & !(PAGE - 1)).or_default().push(b);
            }
        }
        for (page, places) in pages {
            self.put_page(page, places);
        }
    }

    /// Take every mark out of the program, and put none into what it loads later.
    pub(super) fn lift_marks(&mut self) {
        let mut all: Vec<u64> = std::mem::take(&mut self.taps.marks).here.into_keys().collect();
        all.sort_unstable();
        self.shared.remote.unmark(&all);
    }

    /// A module has come. Nothing in it has run yet.
    pub(super) fn learn_module(&mut self, name: &str) {
        let of_it = |p: &Place| matches!(p, Place::Module(m, _) | Place::Export(m, _) if m.eq_ignore_ascii_case(name));
        let marks = &self.taps.marks;
        if marks.on() && !marks.begins && marks.asked.starts.iter().any(of_it) {
            self.mark_all();
        }
        self.find_calls();
    }

    /// A module has gone, with everything in it.
    pub(super) fn unlearn_module(&mut self, at: &Range<u64>) {
        let marks = &mut self.taps.marks;
        marks.here.retain(|a, _| !at.contains(a));
        marks.todo.retain(|page, _| !at.contains(page));
        marks.ran.retain(|a| !at.contains(a));
        marks.files.remove(&at.start);
        self.taps.give_up(|a| at.contains(&a));
        self.find_calls();
    }

    /// Functions among `starts` that some thread is in, or comes back to.
    fn on_stacks(&mut self, starts: &BTreeSet<u64>) -> Vec<u64> {
        if starts.is_empty() {
            return vec![];
        }
        let mut found = HashSet::new();
        for id in self.threads.iter().map(|t| t.id).collect::<Vec<_>>() {
            let Some(cpu) = self.cpu(id) else { continue };
            for (i, f) in self.unwinder.walk(&self.shared.remote, &self.view.modules, &cpu).iter().enumerate() {
                // A call can be the last instruction of its function.
                let ip = f.ip - (i > 0) as u64;
                let start = self.function_at(ip).or_else(|| {
                    // Without a table the call that led there says it, or else the space before the function.
                    let call = call_before(&|va, out| self.shared.remote.peek(va, out), f.ret, self.pointer() as u32 * 8)?;
                    let near = starts.range(..=ip).next_back().copied().filter(|s| ip - s < 1 << 16)?;
                    let sure = if call.near_branch_target() != 0 { self.leads_to(&call, near) } else { self.padding_before(ip) == Some(near) };
                    sure.then_some(near)
                });
                found.extend(start.filter(|s| starts.contains(s)));
            }
        }
        found.into_iter().collect()
    }

    /// Where the function around `ip` starts, by the table of a 64-bit module.
    pub(super) fn function_at(&mut self, ip: u64) -> Option<u64> {
        let m = self.view.module_at(ip).filter(|_| self.view.arch == Arch::X64)?.clone();
        let remote = &self.shared.remote;
        let entry = |b: [u8; 12]| [0, 4, 8].map(|i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()));
        let all = self.functions.entry(m.base).or_insert_with(|| {
            let pe = m.base + remote.u32(m.base + 0x3C).unwrap_or(0) as u64;
            let [table, size] = [160, 164].map(|at| remote.u32(pe + at).unwrap_or(0));
            let mut b = vec![0; size.min(m.size as u32) as usize];
            let n = remote.read(m.base + table as u64, &mut b);
            b[..n].as_chunks().0.iter().map(|b| entry(*b)).collect()
        });
        let rva = (ip - m.base) as u32;
        let mut f = *all[..all.partition_point(|f| f[0] <= rva)].last().filter(|f| rva < f[1])?;
        // Pieces of a function lead to the one before them.
        for _ in 0..32 {
            let info = m.base + (f[2] & !1) as u64;
            let head = remote.array::<4>(info)?;
            if f[2] & 1 == 0 && head[0] >> 3 & 4 == 0 {
                break;
            }
            f = entry(remote.array(if f[2] & 1 != 0 { info } else { info + 4 + (head[2] as u64).div_ceil(2) * 4 })?);
        }
        Some(m.base + f[0] as u64)
    }
}

/// The code of a module as its file has it.
struct Original {
    file: File,
    /// Where each section with code in it is in memory and in the file.
    sections: Vec<(Range<u32>, u32)>,
    /// Where the loader adds the slide, sorted, with sizes.
    moved: Vec<(u32, u8)>,
}

impl Original {
    fn open(m: &Module, remote: &Remote) -> Option<Self> {
        let mut file = File::open(&m.path).ok()?;
        let pe = m.base + remote.u32(m.base + 0x3C)? as u64;
        let table = pe + 24 + remote.u16(pe + 20)? as u64;
        let mut sections = vec![];
        for i in 0..remote.u16(pe + 6)?.min(96) as u64 {
            let s = remote.array::<40>(table + i * 40)?;
            let [size, rva, len, at] = [8, 12, 16, 20].map(|n| u32::from_le_bytes(s[n..n + 4].try_into().unwrap()));
            let len = len.min(size.next_multiple_of(PAGE as u32));
            if s[39] & 0x20 != 0 && len > 0 && !packed(&mut file, at, len) {
                sections.push((rva..rva.checked_add(len)?, at));
            }
        }
        let mut moved = image::relocations(&|rva, out| remote.read(m.base + rva, out));
        moved.sort_unstable();
        Some(Self { file, sections, moved })
    }

    /// What the file has for the memory from `rva` on. What lies behind a section stays zero. `false`
    /// if there is no code to rely on.
    fn read(&mut self, rva: u32, out: &mut [u8]) -> bool {
        let Some((s, at)) = self.sections.iter().find(|s| s.0.contains(&rva)) else { return false };
        let n = out.len().min((s.end - rva) as usize);
        out[n..].fill(0);
        self.file.seek(SeekFrom::Start((at + (rva - s.start)) as u64)).is_ok() && self.file.read_exact(&mut out[..n]).is_ok()
    }

    fn moves(&self, rva: u32) -> bool {
        let i = self.moved.partition_point(|m| m.0 <= rva);
        i > 0 && rva - self.moved[i - 1].0 < self.moved[i - 1].1 as u32
    }
}

fn packed(file: &mut File, at: u32, len: u32) -> bool {
    let mut b = vec![0; SAMPLE.min(len as usize)];
    let read = file.seek(SeekFrom::Start(at as u64)).is_ok() && file.read_exact(&mut b).is_ok();
    // A handful of bytes says nothing.
    !read || b.len() >= PAGE as usize && stats::entropy(&stats::histogram(&b)) > PACKED
}
