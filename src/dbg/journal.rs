//! The run by time: what the log, looking back and samples read. This session only.
//!
//! `Debugger::observe` fills it from `Session::take`.
use super::{Batch, Entry, Module, Spot, What};
use crate::re::{
    call::{self, Sig},
    phrase,
    seen::{Build, Kinds},
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    ops::Range,
    sync::Arc,
};

/// Entries kept, and bytes of text in them. The oldest go first.
const LIMIT: usize = 100_000;
const TEXT: usize = 64 << 20;
/// Calls and logged values kept for each place.
const SAMPLES: usize = 4;

/// What a module is known by in the next run, where its number may be another: name, size and build.
type Home = (String, u64, Option<Build>);

#[derive(Debug)]
pub struct Journal {
    /// In order of `seq`.
    entries: VecDeque<Entry>,
    text: usize,
    /// Goes up with every start, where `seq` begins again.
    pub run: u32,
    /// `seq` of a call to that of its return.
    returns: HashMap<u64, u64>,
    samples: HashMap<Spot, Samples>,
    /// Samples of the last run in modules that have yet to load in this one.
    before: HashMap<Home, Vec<(u64, Vec<String>)>>,
    /// Blocks that logged calls of an allocator returned: start to size.
    blocks: BTreeMap<u64, u64>,
    /// Every module of this session, which the entries' spots point into.
    pub modules: Arc<[Module]>,
    /// Entries that were lost before they got here.
    pub dropped: u64,
}

impl Default for Journal {
    fn default() -> Self {
        Self { entries: VecDeque::new(), text: 0, run: 0, returns: HashMap::new(), samples: HashMap::new(), before: HashMap::new(), blocks: BTreeMap::new(), modules: Arc::new([]), dropped: 0 }
    }
}

/// The last calls made or values logged at one place, at most 4 each. Never written to disk.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Samples {
    /// `seq` of entries of this run.
    pub now: Vec<u64>,
    /// In words, from the run before.
    pub last_run: Vec<String>,
}

impl Journal {
    pub fn push(&mut self, b: &Batch) {
        self.dropped += b.dropped;
        if b.dropped > 0 {
            // One of them may have freed what is taken for a block.
            self.blocks.clear();
        }
        for (i, m) in b.modules.iter().enumerate().skip(self.modules.len()) {
            for (offset, last_run) in self.before.remove(&home(m)).unwrap_or_default() {
                self.samples.entry(Spot { module: i as u16, offset }).or_default().last_run = last_run;
            }
        }
        self.modules = b.modules.clone();
        for e in &b.entries {
            match &e.what {
                What::Return { call, value, .. } if self.get(*call).is_some() => {
                    self.returns.insert(*call, e.seq);
                    if !e.forced {
                        self.allocated(*call, *value);
                    }
                }
                What::Call { .. } | What::Logged { .. } => {
                    let now = &mut self.samples.entry(e.at).or_default().now;
                    if now.len() == SAMPLES {
                        now.remove(0);
                    }
                    now.push(e.seq);
                }
                _ => {}
            }
            self.text += e.text();
            self.entries.push_back(e.clone());
        }
        while self.entries.len() > LIMIT || self.text > TEXT {
            let Some(e) = self.entries.pop_front() else { break };
            self.text -= e.text();
            self.returns.remove(&e.seq);
            if let Some(s) = self.samples.get_mut(&e.at) {
                s.now.retain(|seq| *seq != e.seq);
            }
        }
    }

    /// Follow what a call that has returned did to the heap.
    fn allocated(&mut self, call: u64, value: u64) {
        let Some(What::Call { name: Some(name), args, .. }) = self.get(call).map(|e| &e.what) else { return };
        // The block a call takes back, and the size of the one it hands out.
        let (old, new) = match bare(name) {
            "HeapAlloc" | "RtlAllocateHeap" => (None, Some(args[2])),
            "HeapReAlloc" | "RtlReAllocateHeap" => (Some(args[2]), Some(args[3])),
            "HeapFree" | "RtlFreeHeap" => (Some(args[2]), None),
            "malloc" | "??2@YAPEAX_K@Z" | "??2@YAPAXI@Z" | "??_U@YAPEAX_K@Z" | "??_U@YAPAXI@Z" | "CoTaskMemAlloc" => (None, Some(args[0])),
            "calloc" => (None, args[0].checked_mul(args[1])),
            "LocalAlloc" | "GlobalAlloc" => (None, Some(args[1])),
            "realloc" => (Some(args[0]), Some(args[1])),
            "free" | "??3@YAXPEAX@Z" | "??3@YAXPAX@Z" | "??3@YAXPEAX_K@Z" | "??3@YAXPAXI@Z" | "??_V@YAXPEAX@Z" | "??_V@YAXPAX@Z" | "CoTaskMemFree" | "LocalFree" | "GlobalFree" => (Some(args[0]), None),
            _ => return,
        };
        if let Some(size) = new {
            // The old block stays when there was no memory for a new one.
            if value == 0 {
                return;
            }
            let end = value.saturating_add(size.max(1));
            // Whatever was known to be there has been freed without a word.
            while let Some((start, _)) = self.blocks.range(..end).next_back().filter(|(s, n)| s.saturating_add(**n) > value).map(|(s, n)| (*s, *n)) {
                self.blocks.remove(&start);
            }
        }
        if let Some(old) = old {
            self.blocks.remove(&old);
        }
        if let Some(size) = new {
            self.blocks.insert(value, size);
        }
    }

    pub fn get(&self, seq: u64) -> Option<&Entry> {
        self.entries.binary_search_by_key(&seq, |e| e.seq).ok().map(|i| &self.entries[i])
    }

    /// How a call ended, once it has.
    pub fn returned(&self, call: u64) -> Option<&Entry> {
        self.get(*self.returns.get(&call)?)
    }

    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &Entry> + ExactSizeIterator {
        self.entries.iter()
    }

    /// Entries from this `seq` on.
    pub fn since(&self, seq: u64) -> impl DoubleEndedIterator<Item = &Entry> {
        self.entries.range(self.entries.partition_point(|e| e.seq < seq)..)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    /// The `i`th entry that is still there, the oldest being 0.
    pub fn row(&self, i: usize) -> Option<&Entry> {
        self.entries.get(i)
    }

    /// The place of a live address. A module that has gone counts as long as nothing took its place.
    pub fn spot(&self, va: u64) -> Spot {
        let i = self.modules.iter().rposition(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size));
        i.map_or(Spot::bare(va), |i| Spot { module: i as u16, offset: va - self.modules[i].base })
    }

    pub fn samples(&self, at: Spot) -> Option<&Samples> {
        self.samples.get(&at)
    }

    /// The last call of a thread whose result, by its signature, says that it failed. `returned` has
    /// the result.
    pub fn last_failure(&self, thread: u32) -> Option<&Entry> {
        self.failure(thread, signature)
    }

    fn failure(&self, thread: u32, sig: impl Fn(&str) -> Option<Sig>) -> Option<&Entry> {
        self.entries.iter().rev().filter(|e| e.thread == thread && !e.forced).find_map(|e| {
            let What::Return { call, value, .. } = e.what else { return None };
            let call = self.get(call)?;
            matches!(&call.what, What::Call { name: Some(name), .. } if sig(name).is_some_and(|s| call::failed(&s, value))).then_some(call)
        })
    }

    /// The newest access that wrote all of these bytes, unless some were written again after it.
    /// Writes that nothing watched are not in here, so compare `new` with what is there now.
    pub fn writer(&self, bytes: Range<u64>) -> Option<&Entry> {
        let last = |e: &&Entry| matches!(e.what, What::Access { write: true, address, size, .. } if address < bytes.end && address.saturating_add(size as u64) > bytes.start);
        let whole = |e: &&Entry| matches!(e.what, What::Access { address, size, .. } if address <= bytes.start && address.saturating_add(size as u64) >= bytes.end);
        self.entries.iter().rev().find(last).filter(whole)
    }

    /// Start and size of the heap block around an address, from logged calls of the allocator. Only
    /// logged calls take it away again, so the heap itself knows better where it can be read.
    pub fn block(&self, va: u64) -> Option<(u64, u64)> {
        self.blocks.range(..=va).next_back().filter(|(start, size)| va - *start < **size).map(|(start, size)| (*start, *size))
    }

    /// A new start: what is there goes, and samples become those of the last run.
    pub fn started(&mut self) {
        let mut before: HashMap<Home, Vec<(u64, Vec<String>)>> = HashMap::new();
        for (at, s) in &self.samples {
            // An address by itself means something else in the next run.
            let Some(m) = at.module(&self.modules) else { continue };
            // What was not reached in this run is still what was seen last.
            let words = if s.now.is_empty() { s.last_run.clone() } else { s.now.iter().filter_map(|seq| self.get(*seq)).map(|e| self.line(e)).collect() };
            if !words.is_empty() {
                before.entry(home(m)).or_default().push((at.offset, words));
            }
        }
        *self = Self { run: self.run + 1, before, ..Self::default() };
    }

    /// A build is forgotten: what was sampled in it goes too.
    pub fn forget(&mut self, b: &Build) {
        let modules = self.modules.clone();
        self.samples.retain(|at, _| at.module(&modules).is_none_or(|m| m.build.as_ref() != Some(b)));
        self.before.retain(|home, _| home.2.as_ref() != Some(b));
    }

    /// An entry as one line of the log.
    pub fn line(&self, e: &Entry) -> String {
        let place = || e.at.text(&self.modules);
        let near = |text: &str| {
            let place = place();
            if text.contains(&place) { String::new() } else { format!(" at {place}") }
        };
        match &e.what {
            What::Branch { taken } => format!("{} {}", place(), if *taken { "jumped" } else { "did not jump" }),
            What::Went { to, name } => format!("{} went to {}", place(), name.as_deref().map_or_else(|| to.text(&self.modules), str::to_string)),
            What::Call { .. } => phrase::plain(&call::say(e, self.returned(e.seq), None, false)),
            What::Return { value, .. } => format!("Returned {value:X}"),
            What::Access { write, address, .. } => format!("{} {} {address:X}", place(), if *write { "wrote to" } else { "read" }),
            What::Logged { text, .. } | What::Said(text) | What::Remark(text) => text.clone(),
            What::Stopped(super::Reason::Trap) => format!("Breakpoint in the program at {}", place()),
            What::Stopped(_) => format!("Stopped at {}", place()),
            What::Threw { name, detail, first_chance, .. } => format!("{name}{}{} {detail}{}", if *first_chance { "" } else { " (not handled)" }, if detail.starts_with("at ") { "" } else { ":" }, near(detail)),
            What::Module { loaded } => {
                let name = e.at.module(&self.modules).map_or("a module", |m| &m.name);
                if *loaded { format!("Loaded {name} at {:X}", e.at.address(&self.modules)) } else { format!("Unloaded {name}") }
            }
            What::Thread { began, .. } => format!("Thread {} {}", e.thread, if *began { "began" } else { "ended" }),
            What::Answered(what) => format!("Answered a check for a debugger: {what}"),
        }
    }
}

fn home(m: &Module) -> Home {
    (m.name.to_lowercase(), m.size, m.build.clone())
}

/// The name of an export without that of its module.
fn bare(name: &str) -> &str {
    name.rsplit_once('!').map_or(name, |n| n.1)
}

/// The text at the start of `b`, and which kind it is: at least two characters that can be shown.
pub(super) fn text(b: &[u8]) -> Option<(u16, String)> {
    let shown = |s: &str| s.chars().nth(1).is_some() && s.chars().all(|c| !c.is_control() || matches!(c, '\t' | '\r' | '\n'));
    if b.len() >= 4 && b[0] != 0 && b[1] == 0 {
        let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
        return String::from_utf16(&units).ok().filter(|s| shown(s)).map(|s| (Kinds::WIDE, s));
    }
    let b = b.split(|c| *c == 0).next()?;
    let s = match std::str::from_utf8(b) {
        Ok(s) => s,
        // The end may cut through a character.
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&b[..e.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    shown(s).then(|| (Kinds::TEXT, s.into()))
}

/// What Windows says about a function in the stream.
pub fn signature(name: &str) -> Option<Sig> {
    // Results read the same in 32 bits.
    call::windows(bare(name), 64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::call::Form;

    fn batch(first: u64, n: usize) -> Batch {
        let modules = vec![Module { name: "demo.exe".into(), base: 0x40_0000, size: 0x1000, ..Default::default() }];
        Batch { entries: (first..).take(n).map(|i| Entry::of(i, Spot::bare(i), What::Said(format!("line {i}")))).collect(), modules: modules.into(), ..Default::default() }
    }

    #[test]
    fn entries_are_found_and_the_oldest_go_first() {
        let mut j = Journal::default();
        j.push(&batch(0, LIMIT));
        j.push(&Batch { dropped: 3, ..batch(LIMIT as u64, 10) });
        assert_eq!((j.len(), j.dropped), (LIMIT, 3));
        assert!(j.get(9).is_none());
        assert_eq!(j.get(10), j.rows().next());
        assert_eq!(j.row(LIMIT - 1).map(|e| e.seq), Some(LIMIT as u64 + 9));
        assert_eq!(j.line(j.get(77).unwrap()), "line 77");
        assert_eq!(j.since(LIMIT as u64 + 8).map(|e| e.seq).collect::<Vec<_>>(), [LIMIT as u64 + 8, LIMIT as u64 + 9]);
        j.started();
        assert!(j.is_empty() && j.run == 1);
    }

    fn game(base: u64, stamp: u32) -> Module {
        Module { name: "game.exe".into(), base, size: 0x1000, build: Some(Build { stamp, size: 0x1000, sum: 0, debug: None }), ..Default::default() }
    }

    fn entries(modules: &[Module], entries: Vec<Entry>) -> Batch {
        Batch { entries, modules: modules.to_vec().into(), ..Default::default() }
    }

    fn call(seq: u64, name: &str, args: [u64; 6]) -> Entry {
        Entry::of(seq, Spot { module: 0, offset: 0x10 }, What::Call { to: Spot::bare(1), name: Some(name.into()), args, kinds: Default::default(), texts: Box::new([]) })
    }

    fn back(seq: u64, call: u64, value: u64) -> Entry {
        Entry::of(seq, Spot::bare(1), What::Return { call, value, kind: Default::default(), error: 0 })
    }

    fn logged(seq: u64, text: &str) -> Entry {
        Entry::of(seq, Spot { module: 0, offset: 0x20 }, What::Logged { id: 1, text: text.into() })
    }

    #[test]
    fn a_place_remembers_its_last_samples_into_the_next_run() {
        let at = |module| Spot { module, offset: 0x20 };
        let mut j = Journal::default();
        j.push(&entries(&[game(0x1_0000, 1)], (0..6).map(|i| logged(i, &format!("hp {i}"))).collect()));
        assert_eq!(j.samples(at(0)), Some(&Samples { now: vec![2, 3, 4, 5], last_run: vec![] }));
        j.started();
        assert_eq!(j.samples(at(0)), None, "it has yet to load");
        // It comes second this time, and elsewhere.
        let modules = [game(0x5_0000, 2), game(0x9_0000, 1)];
        j.push(&entries(&modules, vec![]));
        assert_eq!(j.samples(at(0)), None, "another build of the same name");
        assert_eq!(j.samples(at(1)).unwrap().last_run, ["hp 2", "hp 3", "hp 4", "hp 5"]);
        // Not reached in this run either, it is still what was seen last.
        j.started();
        j.push(&entries(&modules[1..], vec![logged(0, "hp 9")]));
        assert_eq!(j.samples(at(0)).map(|s| (s.now.len(), s.last_run.len())), Some((1, 4)));
        j.forget(modules[1].build.as_ref().unwrap());
        assert_eq!(j.samples(at(0)), None);
        // What has gone from the log is no sample either.
        j.push(&entries(&modules[1..], vec![logged(1, "hp 10")]));
        j.push(&Batch { modules: modules[1..].to_vec().into(), ..batch(2, LIMIT) });
        assert_eq!(j.samples(at(0)).unwrap().now, [0u64; 0]);
    }

    #[test]
    fn the_last_failure_goes_by_what_the_function_says() {
        let mut j = Journal::default();
        let on = |thread, e: Entry| Entry { thread, ..e };
        j.push(&entries(&[], vec![
            on(1, call(0, "open", [0; 6])), on(1, back(1, 0, u64::MAX)),
            on(2, call(2, "open", [0; 6])), on(2, back(3, 2, 0)),
            // -1 says nothing here, and what the user made it return is not its result.
            on(1, call(4, "other", [0; 6])), on(1, back(5, 4, u64::MAX)),
            on(1, call(6, "open", [0; 6])), Entry { forced: true, ..on(1, back(7, 6, u64::MAX)) },
        ]));
        let of = |ret, last_error| Sig { name: String::new(), ret, returns: None, params: vec![], last_error, bits32: Default::default(), origin: crate::re::types::Origin::Known };
        let sig = |name: &str| (name == "open").then(|| of(Form::Handle, true));
        let failure = |thread| j.failure(thread, sig).map(|e| e.seq);
        assert_eq!([failure(1), failure(2), failure(3)], [Some(0), Some(2), None]);
        assert_eq!(j.returned(0).map(|e| e.seq), Some(1));
        assert!(call::failed(&of(Form::Status, false), 0xC000_0022) && !call::failed(&of(Form::Status, false), 0x103));
        assert!(call::failed(&of(Form::Bool, true), 0xFFFF_FFFF_0000_0000) && !call::failed(&of(Form::Bool, true), 1) && !call::failed(&of(Form::Bool, false), 0));
    }

    #[test]
    fn the_writer_is_the_last_one_that_wrote_all_of_it() {
        let access = |seq, write, address, size| Entry::of(seq, Spot::bare(seq), What::Access { write, size, address, to: None, base: None, frame: None, old: None, new: 0, writer: super::super::Writer::Known });
        let mut j = Journal::default();
        j.push(&entries(&[], vec![access(0, true, 0x100, 8), access(1, false, 0x100, 8), access(2, true, 0x110, 8), access(3, true, 0x114, 2)]));
        let writer = |r| j.writer(r).map(|e| e.seq);
        assert_eq!([writer(0x100..0x108), writer(0x104..0x106), writer(0x110..0x114), writer(0x114..0x116)], [Some(0), Some(0), Some(2), Some(3)]);
        assert_eq!([writer(0x110..0x118), writer(0x0FF..0x101), writer(0x200..0x201)], [None; 3], "partly by one, partly by another");
    }

    #[test]
    fn blocks_come_from_logged_allocators() {
        let mut j = Journal::default();
        j.push(&entries(&[], vec![
            call(0, "ntdll.dll!RtlAllocateHeap", [1, 0, 0x40, 0, 0, 0]), back(1, 0, 0x5000),
            call(2, "ucrtbase.dll!malloc", [0x20, 0, 0, 0, 0, 0]), back(3, 2, 0x6000),
            call(4, "malloc", [0x20, 0, 0, 0, 0, 0]), back(5, 4, 0),
        ]));
        assert_eq!([0x5000, 0x503F, 0x5040, 0x6010, 0].map(|va| j.block(va)), [Some((0x5000, 0x40)), Some((0x5000, 0x40)), None, Some((0x6000, 0x20)), None]);
        // One is freed, and a new one lies over the other, which must have been.
        j.push(&entries(&[], vec![call(6, "HeapFree", [1, 0, 0x5000, 0, 0, 0]), back(7, 6, 1), call(8, "malloc", [0x100, 0, 0, 0, 0, 0]), back(9, 8, 0x5F80)]));
        assert_eq!([0x5000, 0x6010, 0x6090].map(|va| j.block(va)), [None, Some((0x5F80, 0x100)), None]);
        j.push(&Batch { dropped: 1, ..Default::default() });
        assert_eq!(j.block(0x6010), None, "a lost entry may have freed it");
    }

    #[test]
    fn long_texts_are_limited_as_well() {
        let mut j = Journal::default();
        let said = |i| Entry::of(i, Spot::bare(0), What::Said("x".repeat(1 << 20)));
        for i in 0..100 {
            j.push(&Batch { entries: vec![said(i)], ..Default::default() });
        }
        assert_eq!((j.len(), j.row(0).unwrap().seq), (TEXT >> 20, 100 - (TEXT >> 20) as u64));
    }

    #[test]
    fn places_read_as_module_and_offset() {
        let mut j = Journal::default();
        j.push(&batch(0, 1));
        let at = j.spot(0x40_0123);
        assert_eq!(at, Spot { module: 0, offset: 0x123 });
        assert_eq!(at.address(&j.modules), 0x40_0123);
        assert_eq!(j.spot(0x40_1000), Spot::bare(0x40_1000));
        let threw = |detail: &str| What::Threw { code: 5, name: "Access violation".into(), detail: detail.into(), first_chance: false, address: None };
        assert_eq!(j.line(&Entry::of(1, at, threw("reading address 0"))), "Access violation (not handled): reading address 0 at demo.exe+123");
        assert_eq!(j.line(&Entry::of(1, at, threw("running demo.exe+123"))), "Access violation (not handled): running demo.exe+123");
        assert_eq!(j.line(&Entry::of(1, Spot { module: 0, offset: 0 }, What::Module { loaded: true })), "Loaded demo.exe at 400000");
        assert_eq!(j.line(&Entry::of(1, at, What::Stopped(super::super::Reason::Trap))), "Breakpoint in the program at demo.exe+123");
    }
}
