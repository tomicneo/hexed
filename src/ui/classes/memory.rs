//! The bytes behind the rows, read page by page and within a budget for each frame.
//!
//! While the program stands they are good for that stop. While it runs a page is read once, and from then
//! on `moving::Watch` tells what has changed in what is on screen, so that nothing here reads at rest. What
//! is looked at anew then is read once more, since nobody has looked after it until now. Only with "Only what
//! changed" all of an object is looked after, by `Round`.
use crate::{
    core::{
        buffer::Snapshot,
        jobs::{self, Job},
    },
    dbg::{
        Memory, Region, SharedMemory,
        moment::{Moment, When},
    },
    re::image::Image,
    ui::moving::Fresh,
};
use eframe::egui::Context;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

const PAGE: u64 = 0x1000;
/// What one frame may read, in bytes and in calls.
const ROOM: usize = 64 << 10;
const CALLS: usize = 16;
/// A file costs next to nothing, but not without end.
const FILE_ROOM: usize = 1 << 20;
/// Pages that are kept before those that nobody asked for just now go.
const PAGES: usize = 1024;
/// Changes that are remembered of one page.
const CHANGES: usize = 256;
/// Seconds between two looks at the memory map of a program that runs.
const MAP: f64 = 1.0;
/// Seconds that what was read of a running program is as good as new.
const NEW: f64 = 0.1;
/// How often the next part of what is not on screen is looked at.
const EVERY: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Byte {
    Known(u8),
    Unreadable,
    /// Not kept of the moment that is shown.
    NotThen,
}

/// Where the bytes come from.
pub enum Source<'a> {
    Live(&'a Moment),
    Then(&'a Moment),
    File { snap: &'a Snapshot, image: Option<&'a Image> },
}

struct Page {
    bytes: Box<[Byte]>,
    /// Read before something happened that may have changed it. Shown until it is read again.
    stale: bool,
    /// When it was read last as a whole.
    read: f64,
    /// Where it changed, when, and before which stop that was.
    changes: Vec<(Range<u16>, f64, u64)>,
}

/// Document, process and moment. With another one nothing here means anything any more.
type Whose = (u64, u32, When);

#[derive(Default)]
pub struct Pages {
    pages: HashMap<u64, Page>,
    /// Asked for and not read yet. Behind a lock, since reading only borrows.
    asked: Mutex<BTreeSet<u64>>,
    /// How often something was asked for that was not there.
    misses: AtomicUsize,
    /// Goes up when bytes are not what they were.
    news: u64,
    doc: u64,
    generation: u64,
    running: bool,
    key: Option<(Whose, u64, u64)>,
    /// `View::stop`, 0 for a file.
    stop: u64,
    /// The frame that was read in last, and what it has read.
    spent: (u64, usize, usize),
    regions: Arc<[Region]>,
    map: Mutex<Option<Job<Option<Vec<Region>>>>>,
    mapped: f64,
    /// What is asked for, as long as somebody wants to know. Behind a lock like `asked`.
    noted: Mutex<Option<Vec<Range<u64>>>>,
    /// Since when changes count, and what is looked at for them beside what is on screen, page by page.
    since: Option<f64>,
    also: Vec<Range<u64>>,
    /// Not all of that is read yet.
    behind: bool,
    round: Option<Arc<Round>>,
}

/// Stretches of memory that are apart from each other, of which only so much is taken in.
#[derive(Default)]
pub(super) struct Spans {
    /// Each with its end.
    all: BTreeMap<u64, u64>,
    pub bytes: u64,
}

impl Spans {
    /// Take in a range, until there are `room` bytes in all. What is in already costs nothing. Returns whether
    /// the whole of it is in now.
    pub fn add(&mut self, r: Range<u64>, room: u64) -> bool {
        // What it goes on from, if there is something.
        let (start, mut at) = self.all.range(..=r.start).next_back().filter(|(_, b)| **b >= r.start).map_or((r.start, r.start), |(a, b)| (*a, *b));
        while at < r.end && self.bytes < room {
            let next = self.all.range(at..).next().map(|(a, b)| (*a, *b));
            let to = r.end.min(next.map_or(u64::MAX, |n| n.0)).min(at.saturating_add(room - self.bytes));
            (self.bytes, at) = (self.bytes + (to - at), to);
            if let Some((a, b)) = next.filter(|n| n.0 == at) {
                self.all.remove(&a);
                at = b;
            }
        }
        if at > start {
            self.all.insert(start, at);
        }
        at >= r.end
    }

    pub fn has(&self, r: &Range<u64>) -> bool {
        self.all.range(..=r.start).next_back().is_some_and(|(_, b)| *b >= r.end)
    }

    /// Page by page: behind a page that cannot be read the next one may be there, so none is asked for together.
    pub fn parts(&self) -> impl Iterator<Item = Range<u64>> {
        self.all.iter().flat_map(|(a, b)| {
            let r = *a..*b;
            pages(&r).map(move |p| p.max(r.start)..p.saturating_add(PAGE).min(r.end)).filter(|r| r.start < r.end)
        })
    }
}

/// Goes round all of an object that is not on screen and tells what has changed, on a thread of its own. There
/// may be much of it, so each time only the next part is read. Dropped, it ends.
struct Round {
    memory: SharedMemory,
    /// By address the bytes that are known, and how many of those could be read.
    shown: Mutex<BTreeMap<u64, (Vec<u8>, usize)>>,
    fresh: Mutex<Vec<Fresh>>,
    /// Bytes to read each time.
    room: AtomicUsize,
}

impl Round {
    fn start(ctx: &Context, memory: SharedMemory) -> Arc<Self> {
        let w = Arc::new(Self { memory, shown: Default::default(), fresh: Default::default(), room: AtomicUsize::new(ROOM) });
        let (weak, ctx): (Weak<Self>, _) = (Arc::downgrade(&w), ctx.clone());
        std::thread::spawn(move || {
            let mut at = 0;
            loop {
                std::thread::sleep(EVERY);
                let Some(w) = weak.upgrade() else { return };
                if w.look(&mut at) {
                    ctx.request_repaint();
                }
            }
        });
        w
    }

    /// Look at the next part, from `at` on. Returns whether anything is not as it was.
    fn look(&self, at: &mut u64) -> bool {
        let (mut left, mut first, mut news) = (self.room.load(Relaxed), None, false);
        loop {
            // Nothing waits for the program while it is read.
            let next = {
                let shown = self.shown.lock().unwrap();
                shown.range(*at..).next().or_else(|| shown.iter().next()).map(|(va, old)| (*va, old.clone()))
            };
            let Some((va, old)) = next.filter(|n| first != Some(n.0) && n.1.0.len() <= left) else { return news };
            first.get_or_insert(va);
            left -= old.0.len();
            *at = va + 1;
            let mut bytes = old.0.clone();
            let readable = self.memory.read(va, &mut bytes).min(bytes.len());
            bytes[readable..].copy_from_slice(&old.0[readable..]);
            if (&bytes, readable) == (&old.0, old.1) {
                continue;
            }
            // Somebody may want to know something else by now.
            if let Some(e) = self.shown.lock().unwrap().get_mut(&va).filter(|e| **e == old) {
                *e = (bytes.clone(), readable);
                let mut fresh = self.fresh.lock().unwrap();
                fresh.retain(|f| f.va != va);
                fresh.push(Fresh { va, bytes, readable });
                news = true;
            }
        }
    }
}

/// The pages that hold a range.
fn pages(r: &Range<u64>) -> impl Iterator<Item = u64> + use<> {
    let last = r.end.saturating_sub(1).max(r.start) / PAGE;
    (r.start / PAGE..=last).filter({
        let any = r.start < r.end;
        move |_| any
    }).map(|n| n * PAGE)
}

impl Page {
    fn new(bytes: Vec<Byte>, now: f64) -> Self {
        Self { bytes: bytes.into(), stale: false, read: now, changes: vec![] }
    }

    /// Take in bytes from `at` on, and remember where they are others than before.
    /// Returns whether they are.
    fn take(&mut self, at: usize, new: &[Byte], now: f64, stop: u64) -> bool {
        let (mut from, mut any) = (None, false);
        for i in 0..=new.len() {
            let differs = i < new.len() && self.bytes[at + i] != new[i];
            match (from, differs) {
                (None, true) => from = Some(i),
                (Some(a), false) => {
                    let r = (at + a) as u16..(at + i) as u16;
                    self.changes.retain(|c| c.0.start < r.start || c.0.end > r.end);
                    if self.changes.len() >= CHANGES {
                        self.changes.remove(0);
                    }
                    self.changes.push((r, now, stop));
                    (from, any) = (None, true);
                }
                _ => {}
            }
        }
        self.bytes[at..at + new.len()].copy_from_slice(new);
        any
    }
}

impl Pages {
    /// What is read from now on, before anything is asked. `generation` is that of the bytes of a file, which
    /// nothing else tells.
    pub(super) fn about(&mut self, ctx: &Context, from: Option<&Source>, doc: u64, generation: u64, running: bool) {
        (self.doc, self.generation, self.running) = (doc, generation, running);
        if let Some(from) = from {
            self.turn(from, ctx.input(|i| i.time));
        }
    }

    /// Bytes of another moment have to be read again, and those of another program are none of these.
    fn turn(&mut self, from: &Source, now: f64) {
        let (whose, stop, revision) = match from {
            // The moment is that of the last stop, so none of this changes while the program runs.
            Source::Live(m) | Source::Then(m) => ((self.doc, m.view.pid, m.when), m.view.stop, m.view.revision),
            Source::File { .. } => ((self.doc, 0, When::Now), 0, self.generation),
        };
        if self.key != Some((whose, stop, revision)) {
            if self.key.is_none_or(|k| k.0 != whose) {
                self.pages.clear();
                self.asked.get_mut().unwrap().clear();
            }
            self.pages.values_mut().for_each(|p| p.stale = true);
            (self.key, self.stop) = (Some((whose, stop, revision)), stop);
        }
        self.look_around(from, now);
    }

    /// Read what is wanted and not there yet, as far as one frame can afford.
    pub fn tick(&mut self, ctx: &Context, from: &Source, wanted: &[Range<u64>]) {
        self.tick_at(from, wanted, ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    }

    fn tick_at(&mut self, from: &Source, wanted: &[Range<u64>], now: f64, frame: u64) {
        self.turn(from, now);
        if self.spent.0 != frame {
            self.spent = (frame, 0, 0);
        }
        let need = |p: &u64| self.needs(*p);
        let mut todo: Vec<u64> = wanted.iter().flat_map(pages).filter(need).collect();
        // What is on screen comes first, then what it leads to.
        let first = todo.iter().copied().collect::<BTreeSet<_>>();
        todo = first.iter().copied().collect();
        todo.extend(self.asked.lock().unwrap().iter().filter(|p| need(p) && !first.contains(p)));
        // And last what nobody sees.
        let (own, seen) = (todo.len(), todo.iter().copied().collect::<BTreeSet<_>>());
        todo.extend(self.also.iter().flat_map(pages).filter(|p| need(p) && !seen.contains(p)).collect::<BTreeSet<_>>());
        let mut i = 0;
        while i < todo.len() {
            let n = todo[i..].iter().zip(0u64..).take_while(|(p, k)| **p == todo[i].wrapping_add(k * PAGE)).count();
            let read = match from {
                Source::Live(m) => self.live(m, todo[i], n, now),
                Source::Then(m) => self.then(m, todo[i], now),
                Source::File { snap, image } => self.file(snap, *image, todo[i], now),
            };
            if read == 0 {
                break;
            }
            i += read;
        }
        let asked = self.asked.get_mut().unwrap();
        *asked = todo[i.min(own)..own].iter().copied().collect();
        self.behind = i.max(own) < todo.len();
        if self.pages.len() > PAGES {
            let keep: BTreeSet<u64> = wanted.iter().chain(&self.also).flat_map(pages).chain(todo).collect();
            self.pages.retain(|p, _| keep.contains(p));
        }
    }

    /// The memory map. That of a program that runs is asked for on a thread of its own.
    fn look_around(&mut self, from: &Source, now: f64) {
        let (Source::Live(m) | Source::Then(m)) = from else {
            return self.regions = [].into();
        };
        let job = self.map.get_mut().unwrap();
        if !self.running || matches!(from, Source::Then(_)) {
            (*job, self.mapped) = (None, f64::NEG_INFINITY);
            if !Arc::ptr_eq(&self.regions, &m.view.regions) {
                self.regions = m.view.regions.clone();
            }
            return;
        }
        if let Some(map) = jobs::take(job).flatten() {
            // Only a stop tells what memory is used for.
            let old = &m.view.regions;
            let kind = |va: u64| old.get(old.partition_point(|r| r.range.end <= va)).filter(|r| r.range.contains(&va)).map(|r| r.kind);
            let new: Vec<_> = map.into_iter().map(|r| Region { kind: kind(r.range.start).unwrap_or(r.kind), ..r }).collect();
            // It is another one only if something in it is, which others go by.
            if *self.regions != *new {
                self.regions = new.into();
            }
        } else if self.regions.is_empty() {
            self.regions = m.view.regions.clone();
        }
        if job.is_none() && now - self.mapped >= MAP {
            let memory = m.memory.clone();
            // Nobody waits for it. It is there with the next frame that is drawn for some other reason.
            *job = Some(Job::spawn(|| {}, move |_| memory.map()));
            self.mapped = now;
        }
    }

    /// Whether this frame may read so much more. How much of it, in pages.
    fn afford(&mut self, n: usize) -> usize {
        let (_, bytes, calls) = &mut self.spent;
        let n = if *calls < CALLS { n.min((ROOM - (*bytes).min(ROOM)) / PAGE as usize) } else { 0 };
        if n > 0 {
            (*bytes, *calls) = (*bytes + n * PAGE as usize, *calls + 1);
        }
        n
    }

    fn put(&mut self, page: u64, bytes: Vec<Byte>, now: f64) {
        let stop = self.stop + self.running as u64;
        match self.pages.get_mut(&page) {
            Some(p) => {
                // Nobody knows whether that was before changes began to count, so it does not.
                let at = self.since.filter(|t| p.read < *t).map_or(now, f64::next_down);
                self.news += p.take(0, &bytes, at, stop) as u64;
                (p.stale, p.read) = (false, now);
            }
            None => _ = self.pages.insert(page, Page::new(bytes, now)),
        }
    }

    fn needs(&self, page: u64) -> bool {
        self.pages.get(&page).is_none_or(|p| p.stale)
    }

    /// From when on changes count, if they are asked for. What they are measured by is what is there then.
    pub(super) fn since(&mut self, t: Option<f64>) {
        if self.since == t {
            return;
        }
        self.since = t;
        let Some(t) = t else { return };
        for p in self.pages.values_mut() {
            // Of a program that runs only what is on screen is known as it is now.
            if self.running { p.stale = true } else if !p.stale { p.read = t }
        }
    }

    /// What is looked at for changes beside what is on screen. It is read when there is room for it, and kept.
    pub(super) fn also(&mut self, all: &Spans) {
        self.also = all.parts().collect();
        self.behind = self.also.iter().any(|r| self.needs(r.start / PAGE * PAGE));
    }

    /// Look after all that `also` names while the program runs, `room` bytes at a time.
    pub(super) fn around(&mut self, ctx: &Context, memory: &SharedMemory, room: u64) {
        let Some(since) = self.since.filter(|_| !self.also.is_empty()) else { return self.rest() };
        let w = self.round.take().filter(|w| Arc::ptr_eq(&w.memory, memory)).unwrap_or_else(|| Round::start(ctx, memory.clone()));
        w.room.store((room as usize).max(PAGE as usize), Relaxed);
        let mut shown = w.shown.lock().unwrap();
        shown.retain(|va, old| self.also.binary_search_by_key(va, |r| r.start).is_ok_and(|i| self.also[i].end - va == old.0.len() as u64));
        for r in &self.also {
            let at = r.start / PAGE * PAGE;
            // What it was at the beginning has to be known first.
            if let Some(p) = self.pages.get(&at).filter(|p| !p.stale && p.read >= since && !shown.contains_key(&r.start)) {
                let bytes = &p.bytes[(r.start - at) as usize..(r.end - at) as usize];
                let readable = bytes.iter().take_while(|b| matches!(b, Byte::Known(_))).count();
                shown.insert(r.start, (bytes.iter().map(|b| if let Byte::Known(b) = b { *b } else { 0 }).collect(), readable));
            }
        }
        drop(shown);
        self.round = Some(w);
    }

    /// Nobody needs to know any more what changes.
    pub(super) fn rest(&mut self) {
        self.round = None;
    }

    /// Take in what has changed since it was asked last where nobody sees it.
    pub(super) fn told(&mut self, now: f64) {
        let all = self.round.as_ref().map(|w| std::mem::take(&mut *w.fresh.lock().unwrap()));
        all.iter().flatten().for_each(|f| self.fresh(f, now));
    }

    /// Nobody has looked after these bytes until now, so what was read of them a while ago is read again.
    pub(super) fn renew(&mut self, r: &Range<u64>, now: f64) {
        for at in pages(r) {
            if let Some(p) = self.pages.get_mut(&at).filter(|p| now - p.read > NEW) {
                p.stale = true;
                self.asked.get_mut().unwrap().insert(at);
            }
        }
    }

    /// Note from now on what is asked for, or no longer. Returns what was noted until now.
    pub(super) fn follow(&self, on: bool) -> Vec<Range<u64>> {
        std::mem::replace(&mut *self.noted.lock().unwrap(), on.then(Vec::new)).unwrap_or_default()
    }
    pub(super) fn follows(&self) -> bool {
        self.noted.lock().unwrap().is_some()
    }

    /// Up to `n` pages from `at` on, in one piece. Returns how many are known now.
    fn live(&mut self, m: &Moment, at: u64, n: usize, now: f64) -> usize {
        let n = self.afford(n);
        if n == 0 {
            return 0;
        }
        let mut buf = vec![0; n * PAGE as usize];
        let got = m.memory.read(at, &mut buf).min(buf.len());
        // Behind the first byte that cannot be read, only the start of the next page is worth asking for.
        let done = got.div_ceil(PAGE as usize).max(1);
        // What was not to be had leaves room for others.
        self.spent.1 -= (n - done) * PAGE as usize;
        for (i, part) in buf.chunks_exact(PAGE as usize).take(done).enumerate() {
            let known = got.saturating_sub(i * PAGE as usize).min(part.len());
            let bytes = part.iter().enumerate().map(|(k, b)| if k < known { Byte::Known(*b) } else { Byte::Unreadable }).collect();
            self.put(at.wrapping_add(i as u64 * PAGE), bytes, now);
        }
        done
    }

    /// One page, as far as it was kept of an earlier moment.
    fn then(&mut self, m: &Moment, at: u64, now: f64) -> usize {
        if self.afford(1) == 0 {
            return 0;
        }
        let end = at.saturating_add(PAGE);
        let whole = [at..end];
        let known = m.known.as_deref().unwrap_or(&whole);
        let mut out = vec![Byte::NotThen; PAGE as usize];
        for r in &known[known.partition_point(|r| r.end <= at)..] {
            let r = r.start.max(at)..r.end.min(end);
            if r.start >= r.end {
                break;
            }
            let mut buf = vec![0; (r.end - r.start) as usize];
            let got = Memory::read(m, r.start, &mut buf).min(buf.len());
            let from = (r.start - at) as usize;
            for (i, b) in buf.iter().enumerate() {
                out[from + i] = if i < got { Byte::Known(*b) } else { Byte::Unreadable };
            }
        }
        self.put(at, out, now);
        1
    }

    /// One page of a file, which without an image has its offsets for addresses.
    fn file(&mut self, snap: &Snapshot, image: Option<&Image>, at: u64, now: f64) -> usize {
        if self.spent.1 >= FILE_ROOM {
            return 0;
        }
        self.spent.1 += PAGE as usize;
        let place = |va: u64| image.map_or(Some(va), |i| i.va_to_offset(va)).filter(|o| *o < snap.len());
        let mut out = vec![Byte::Unreadable; PAGE as usize];
        let mut i = 0;
        while i < out.len() {
            let Some(offset) = place(at.wrapping_add(i as u64)) else {
                i += 1;
                continue;
            };
            let mut n = out.len() - i;
            while n > 1 && place(at.wrapping_add((i + n - 1) as u64)) != Some(offset + n as u64 - 1) {
                n /= 2;
            }
            for (o, b) in out[i..].iter_mut().zip(snap.slice(offset..offset + n as u64).iter()) {
                *o = Byte::Known(*b);
            }
            i += n;
        }
        self.put(at, out, now);
        1
    }

    /// Bytes that the watcher found to be others by now.
    pub(in crate::ui) fn fresh(&mut self, f: &Fresh, now: f64) {
        let mut at = 0;
        while at < f.bytes.len() {
            let va = f.va.wrapping_add(at as u64);
            let within = (va % PAGE) as usize;
            let n = (PAGE as usize - within).min(f.bytes.len() - at);
            if let Some(p) = self.pages.get_mut(&(va - within as u64)) {
                let new: Vec<Byte> = f.bytes[at..at + n].iter().enumerate().map(|(i, b)| if at + i < f.readable { Byte::Known(*b) } else { Byte::Unreadable }).collect();
                self.news += p.take(within, &new, now, self.stop + 1) as u64;
            }
            at += n;
        }
    }

    /// Calls `f` with each part of a range and its bytes, if that is there. Returns whether all of it was.
    /// What is not, or is old, is asked for.
    fn parts(&self, va: u64, n: usize, mut f: impl FnMut(usize, &[Byte])) -> bool {
        let (mut at, mut all) = (0, true);
        if let Some(noted) = &mut *self.noted.lock().unwrap() {
            noted.push(va..va.saturating_add(n as u64));
        }
        while at < n {
            let here = va.wrapping_add(at as u64);
            let within = (here % PAGE) as usize;
            let len = (PAGE as usize - within).min(n - at);
            let page = self.pages.get(&(here - within as u64));
            if page.is_none_or(|p| p.stale) {
                self.asked.lock().unwrap().insert(here - within as u64);
            }
            match page {
                Some(p) => f(at, &p.bytes[within..within + len]),
                None => {
                    all = false;
                    self.misses.fetch_add(1, Relaxed);
                }
            }
            at += len;
        }
        all
    }

    /// Whether all of it is there.
    pub fn read(&self, va: u64, out: &mut [u8]) -> bool {
        let mut known = true;
        let n = out.len();
        self.parts(va, n, |at, bytes| {
            for (o, b) in out[at..].iter_mut().zip(bytes) {
                match b {
                    Byte::Known(b) => *o = *b,
                    _ => known = false,
                }
            }
        }) && known
    }

    pub fn bytes(&self, va: u64, n: usize) -> Vec<Byte> {
        let mut out = vec![Byte::Unreadable; n];
        self.parts(va, n, |at, bytes| out[at..at + bytes.len()].copy_from_slice(bytes));
        out
    }

    /// Whether anything is known of all these bytes, if only that they cannot be read. What is old is there,
    /// and asked for again.
    pub fn there(&self, r: &Range<u64>) -> bool {
        self.parts(r.start, (r.end - r.start) as usize, |_, _| {})
    }

    fn changes(&self, r: &Range<u64>) -> impl Iterator<Item = (f64, u64)> {
        pages(r).filter_map(|p| Some((p, self.pages.get(&p)?))).flat_map(move |(at, p)| {
            let (a, b) = (r.start.saturating_sub(at), r.end.saturating_sub(at));
            p.changes.iter().filter(move |c| (c.0.start as u64) < b && a < c.0.end as u64).map(|c| (c.1, c.2))
        })
    }

    /// When any of these bytes changed last.
    pub fn changed(&self, r: &Range<u64>) -> Option<f64> {
        self.changes(r).map(|c| c.0).max_by(f64::total_cmp)
    }

    /// How many stops ago any of them changed last.
    pub(super) fn age(&self, r: &Range<u64>) -> Option<u32> {
        self.changes(r).map(|c| c.1).max().map(|at| self.stop.saturating_sub(at).min(u32::MAX as u64) as u32)
    }

    /// Whether something was asked for that is not read yet, or is to be looked at for changes.
    pub fn missing(&self) -> bool {
        self.asks() || self.behind
    }

    /// Whether something that is needed for the rows is not read yet.
    pub(super) fn asks(&self) -> bool {
        !self.asked.lock().unwrap().is_empty()
    }

    /// To tell whether anything was missing for an answer: it is another number afterwards then.
    pub(super) fn misses(&self) -> usize {
        self.misses.load(Relaxed)
    }

    /// Another number whenever `changed` may say something else.
    pub(super) fn news(&self) -> u64 {
        self.news
    }

    /// The same as `Memory`, for `Eyes`. What is not there yet is noted and read in the next frame.
    pub fn eyes(&self) -> &(dyn Memory + '_) {
        self
    }

    /// The memory map as it is now, asked for at most once a second.
    pub fn regions(&self) -> &Arc<[Region]> {
        &self.regions
    }
}

impl Memory for Pages {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let (mut n, mut open) = (0, true);
        let len = out.len();
        self.parts(va, len, |at, bytes| {
            // Only what follows on without a hole.
            open &= at == n;
            for (o, b) in out[at..].iter_mut().zip(bytes) {
                match b {
                    Byte::Known(b) if open => (*o, n) = (*b, n + 1),
                    _ => open = false,
                }
            }
        });
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbg::View;

    /// One stretch of memory, and how often it was read.
    struct Fake(u64, Mutex<Vec<u8>>, AtomicUsize);
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            self.2.fetch_add(1, Relaxed);
            let all = self.1.lock().unwrap();
            let Some(d) = va.checked_sub(self.0).and_then(|at| all.get(at as usize..)) else { return 0 };
            let n = d.len().min(out.len());
            out[..n].copy_from_slice(&d[..n]);
            n
        }
    }

    fn fake(at: u64, bytes: Vec<u8>) -> Arc<Fake> {
        Arc::new(Fake(at, Mutex::new(bytes), AtomicUsize::new(0)))
    }

    fn moment(m: &Arc<Fake>, stop: u64) -> Moment {
        Moment::now(Arc::new(View { pid: 7, stop, revision: stop, ..Default::default() }), m.clone())
    }

    /// One frame that reads once.
    fn frame(ctx: &Context, p: &mut Pages, from: &Source, wanted: &[Range<u64>]) {
        ctx.run_ui(Default::default(), |ui| p.tick(ui.ctx(), from, wanted)).textures_delta.clear();
    }

    #[test]
    fn a_page_is_read_once_and_then_only_after_a_stop() {
        let (ctx, m, mut p) = (Context::default(), fake(0x1000, vec![7; 0x2000]), Pages::default());
        let now = moment(&m, 1);
        let mut out = [0; 4];
        assert!(!p.read(0x1FFE, &mut out) && p.missing(), "nobody has read it");
        frame(&ctx, &mut p, &Source::Live(&now), &[0x1FF0..0x2010]);
        assert!(p.read(0x1FFE, &mut out) && out == [7; 4] && !p.missing());
        assert_eq!(m.2.load(Relaxed), 1, "two pages in one piece");
        for _ in 0..5 {
            frame(&ctx, &mut p, &Source::Live(&now), &[0x1FF0..0x2010]);
        }
        assert_eq!(m.2.load(Relaxed), 1);
        m.1.lock().unwrap()[0xFFF] = 9;
        assert_eq!(p.changed(&(0x1FF0..0x2010)), None);
        let next = moment(&m, 2);
        frame(&ctx, &mut p, &Source::Live(&next), &[0x1FF0..0x2010]);
        assert!(p.read(0x1FFE, &mut out) && out == [7, 9, 7, 7]);
        assert!(p.changed(&(0x1FFF..0x2000)).is_some() && p.changed(&(0x1FF0..0x1FFF)).is_none() && p.changed(&(0x2000..0x2010)).is_none());
        assert_eq!(p.age(&(0x1FF8..0x2000)), Some(0));
        let later = moment(&m, 4);
        frame(&ctx, &mut p, &Source::Live(&later), &[0x1FF0..0x2010]);
        assert_eq!(p.age(&(0x1FF8..0x2000)), Some(2));
    }

    #[test]
    fn what_cannot_be_read_is_never_zero() {
        // Ends in the middle of a page, and the page behind is another matter.
        let (ctx, m, mut p) = (Context::default(), fake(0x1000, vec![7; 0x1800]), Pages::default());
        let now = moment(&m, 1);
        frame(&ctx, &mut p, &Source::Live(&now), &[0x1000..0x5000]);
        assert_eq!(p.bytes(0x27FE, 4), [Byte::Known(7), Byte::Known(7), Byte::Unreadable, Byte::Unreadable]);
        assert_eq!(p.bytes(0x4000, 1), [Byte::Unreadable]);
        assert!(p.there(&(0x1000..0x5000)) && !p.missing());
        assert!(!p.read(0x27FE, &mut [0; 4]));
        assert_eq!(Memory::read(&p, 0x27FE, &mut [0; 4]), 2);
        // The start of each page that follows was tried.
        assert_eq!(m.2.load(Relaxed), 3);
        // The end of all addresses is one like any other.
        frame(&ctx, &mut p, &Source::Live(&now), &[u64::MAX - 7..u64::MAX]);
        assert_eq!(p.bytes(u64::MAX - 3, 2), [Byte::Unreadable; 2]);
    }

    #[test]
    fn a_frame_reads_only_so_much() {
        let (ctx, m, mut p) = (Context::default(), fake(0x10_0000, vec![7; 0x10_0000]), Pages::default());
        let now = moment(&m, 1);
        let apart: Vec<_> = (0..40).map(|i| 0x10_0000 + i * 0x2000..0x10_0008 + i * 0x2000).collect();
        frame(&ctx, &mut p, &Source::Live(&now), &apart);
        assert_eq!(m.2.load(Relaxed), CALLS);
        assert!(p.missing() && p.there(&apart[0]) && !p.there(&apart[39]));
        for _ in 0..2 {
            frame(&ctx, &mut p, &Source::Live(&now), &apart);
        }
        assert_eq!((m.2.load(Relaxed), p.missing()), (40, false));
        // More of it in one piece than a frame may take.
        let mut p = Pages::default();
        frame(&ctx, &mut p, &Source::Live(&now), &[0x10_0000..0x12_0000]);
        assert!(p.there(&(0x10_0000..0x11_0000)) && !p.there(&(0x11_0000..0x11_0001)));
        // Where nothing can be read only the calls count.
        let mut p = Pages::default();
        frame(&ctx, &mut p, &Source::Live(&now), &[0x50_0000..0x54_0000]);
        assert!(p.there(&(0x50_0000..0x51_0000)) && !p.there(&(0x51_0000..0x51_0001)));
    }

    #[test]
    fn stretches_grow_together_and_have_an_end() {
        let mut s = Spans::default();
        assert!(s.add(0x10..0x20, 0x100) && s.add(0x30..0x40, 0x100) && s.add(0x18..0x34, 0x100));
        assert_eq!((s.bytes, s.all.iter().map(|(a, b)| (*a, *b)).collect::<Vec<_>>()), (0x30, vec![(0x10, 0x40)]));
        assert!(s.add(0x12..0x3F, 0x30), "what is in already costs nothing");
        assert!(s.has(&(0x10..0x40)) && !s.has(&(0x10..0x41)) && !s.has(&(0..0x11)));
        // Only as much of it as there is room for, also around what is in.
        assert!(!s.add(0..0x1000, 0x50));
        assert_eq!((s.bytes, s.all.iter().map(|(a, b)| (*a, *b)).collect::<Vec<_>>()), (0x50, vec![(0, 0x50)]));
        assert!(!s.add(0x5000..0x5001, 0x50) && !s.has(&(0x5000..0x5001)));
        // Page by page, up to the last address there is.
        let mut s = Spans::default();
        s.add(0xFF8..0x2008, u64::MAX);
        s.add(u64::MAX - 8..u64::MAX, u64::MAX);
        assert_eq!(s.parts().collect::<Vec<_>>(), [0xFF8..0x1000, 0x1000..0x2000, 0x2000..0x2008, u64::MAX - 8..u64::MAX]);
        // The same as if each byte were put in by itself.
        let (mut seed, mut s, mut all) = (7u64, Spans::default(), BTreeSet::new());
        for _ in 0..500 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let (a, n) = (seed >> 40 & 0x3FF, seed >> 56 & 0xF);
            s.add(a..a + n, u64::MAX);
            all.extend(a..a + n);
            assert_eq!(s.bytes, all.len() as u64);
        }
        assert!((0..0x410).all(|a| s.has(&(a..a + 1)) == all.contains(&a)));
    }

    #[test]
    fn what_nobody_sees_is_read_last_and_counts_from_when_it_was_asked() {
        let (m, mut p) = (fake(0x10_0000, vec![7; 0x10_0000]), Pages::default());
        let (now, mut all) = (moment(&m, 1), Spans::default());
        // This was read at an earlier stop, and is another one by the time it is asked for.
        p.tick_at(&Source::Live(&now), &[0x13_0000..0x13_0008], 1.0, 1);
        m.1.lock().unwrap()[0x3_0000] = 8;
        let now = moment(&m, 2);
        all.add(0x10_0000..0x14_0000, u64::MAX);
        p.turn(&Source::Live(&now), 5.0);
        p.since(Some(5.0));
        p.also(&all);
        assert!(p.missing() && !p.asks());
        for n in 1..=5 {
            p.tick_at(&Source::Live(&now), &[0x18_0000..0x18_0008], 5.0, 1 + n);
            assert!(p.there(&(0x18_0000..0x18_0008)) && p.missing() == (n < 5), "{n}");
        }
        assert!(p.changed(&(0x13_0000..0x13_0001)).is_some_and(|t| t < 5.0), "that was before");
        // What comes to be now does count, wherever it is.
        m.1.lock().unwrap()[0x2_0000] = 9;
        let next = moment(&m, 3);
        p.turn(&Source::Live(&next), 6.0);
        p.also(&all);
        (10..15).for_each(|n| p.tick_at(&Source::Live(&next), &[], 6.0, n));
        assert_eq!((p.changed(&(0x12_0000..0x12_0001)), p.missing()), (Some(6.0), false));
    }

    #[test]
    fn a_round_comes_to_everything_and_reads_little_each_time() {
        let m = fake(0x1000, vec![7; 0x8000]);
        let w = Round { memory: m.clone(), shown: Default::default(), fresh: Default::default(), room: AtomicUsize::new(0x2000) };
        let mut at = 0;
        assert!(!w.look(&mut at));
        w.shown.lock().unwrap().extend((1..=8).map(|i| (i * 0x1000, (vec![7; 0x1000], 0x1000))));
        m.1.lock().unwrap()[0x7010] = 9;
        assert_eq!((0..8).map(|_| w.look(&mut at)).collect::<Vec<_>>(), [false, false, false, true, false, false, false, false]);
        assert_eq!(m.2.load(Relaxed), 16, "two pages each time");
        assert_eq!(w.fresh.lock().unwrap().iter().map(|f| (f.va, f.bytes[0x10], f.readable)).collect::<Vec<_>>(), [(0x8000, 9, 0x1000)]);
        // With little to look at nothing is read twice.
        w.shown.lock().unwrap().retain(|va, _| *va == 0x1000);
        w.look(&mut at);
        assert_eq!(m.2.load(Relaxed), 17);
    }

    #[test]
    fn what_was_asked_for_is_noted() {
        let p = Pages::default();
        p.there(&(0..4));
        assert!(!p.follows() && p.follow(true).is_empty() && p.follows());
        p.there(&(0x10..0x14));
        Memory::read(&p, 0x20, &mut [0; 8]);
        assert_eq!(p.follow(false), [0x10..0x14, 0x20..0x28]);
        assert!(!p.follows());
    }

    #[test]
    fn what_the_watcher_tells_is_taken_in() {
        let (ctx, m, mut p) = (Context::default(), fake(0x1000, vec![7; 0x2000]), Pages::default());
        let now = moment(&m, 3);
        p.running = true;
        frame(&ctx, &mut p, &Source::Live(&now), &[0x1FF0..0x2010]);
        let mut bytes = vec![7; 8];
        bytes[3..6].copy_from_slice(&[1, 2, 3]);
        p.fresh(&Fresh { va: 0x1FFC, bytes, readable: 6 }, 5.0);
        assert_eq!(p.bytes(0x1FFE, 6), [Byte::Known(7), Byte::Known(1), Byte::Known(2), Byte::Known(3), Byte::Unreadable, Byte::Unreadable]);
        assert_eq!((p.changed(&(0x1FF0..0x1FFF)), p.changed(&(0x1FFF..0x2000)), p.changed(&(0x2002..0x2003))), (None, Some(5.0), Some(5.0)));
        assert_eq!(m.2.load(Relaxed), 1, "and nothing was read for it");
    }

    #[test]
    fn only_what_was_kept_of_an_earlier_moment() {
        let (ctx, m, mut p) = (Context::default(), fake(0x1000, vec![7; 0x1000]), Pages::default());
        let then = Moment { when: When::Stop(1), known: Some(vec![0x1010..0x1014, 0x1020..0x1022]), ..moment(&m, 2) };
        frame(&ctx, &mut p, &Source::Then(&then), &[0x1000..0x1030]);
        assert_eq!(p.bytes(0x1012, 4), [Byte::Known(7), Byte::Known(7), Byte::NotThen, Byte::NotThen]);
        assert_eq!(p.bytes(0x1020, 3), [Byte::Known(7), Byte::Known(7), Byte::NotThen]);
        // Another moment is not a change of this one.
        frame(&ctx, &mut p, &Source::Live(&moment(&m, 2)), &[0x1000..0x1030]);
        assert_eq!((p.bytes(0x1000, 1), p.changed(&(0x1000..0x1030))), (vec![Byte::Known(7)], None));
    }

    #[test]
    fn a_file_without_an_image_begins_at_nothing() {
        let (ctx, mut p) = (Context::default(), Pages::default());
        let snap = Snapshot::from_vec((0..100).collect());
        frame(&ctx, &mut p, &Source::File { snap: &snap, image: None }, &[0..0x80]);
        assert_eq!(p.bytes(98, 3), [Byte::Known(98), Byte::Known(99), Byte::Unreadable]);
        let snap = Snapshot::from_vec((1..101).collect());
        p.generation = 1;
        frame(&ctx, &mut p, &Source::File { snap: &snap, image: None }, &[0..0x80]);
        assert_eq!(p.bytes(98, 1), [Byte::Known(99)]);
        assert!(p.changed(&(0..1)).is_some());
    }
}
