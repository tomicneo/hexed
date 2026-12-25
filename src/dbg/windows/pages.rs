//! Watching whole pages: ranges too large for a debug register, and code that is new.
//!
//! Both take rights away from pages, so that the program faults where somebody wants to know. What is
//! touched next to a watched range has to go through all the same: it runs in a window with the page
//! open. Code that is not new gets its rights back and gives up that of being written, or the other way
//! round, which needs no window.
use super::{
    engine::{Engine, GO, Next},
    gates::{Call, Under},
    memory::Remote,
    run::{AfterWindow, Goal},
};
use crate::{
    core::buffer::Buffer,
    dbg::{Memory, Module, Reason, Trigger, What, Writer},
    re::{image, version::Mapped},
};
use iced_x86::{Instruction, InstructionInfoFactory, OpAccess, Register};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{EXCEPTION_ACCESS_VIOLATION, STATUS_PENDING},
    System::{Diagnostics::Debug::EXCEPTION_RECORD, Memory::*, Threading::GetProcessDEPPolicy},
};

const PAGE: u64 = 0x1000;
const EXECUTE: u32 = PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
const WRITE: u32 = PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
/// Longer ranges are not watched.
const LONGEST: u32 = 16 << 20;
/// Touches next to a watched range that are put up with in a second.
const UNRELATED: u32 = 2000;
/// How often a page may go back and forth between being written and being run.
const SWAPS: u32 = 1000;
/// Instructions followed one by one in a page that is only new in part, or changes itself.
const FOLLOWED: u32 = 100_000;
/// Code that is remembered, to tell what is new in it.
const AROUND: usize = 128 << 20;
/// How long to look for new code.
pub const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Pages {
    /// Covered without a reason, for tests.
    #[cfg(test)]
    pub covered: Vec<Range<u64>>,
    #[cfg(test)]
    pub touched: u64,
    /// What is covered for watches whenever nothing has it open, and with what.
    placed: Vec<(Range<u64>, u32)>,
    /// There are new ones among them, which Windows can be about to write into already.
    pub grown: bool,
    touch: Option<Touch>,
    /// Why to stop, and for which thread, although no thread waits to be answered.
    late: Option<(Reason, u32)>,
    /// Touches next to each watch, by its id: since when, and how many.
    unrelated: HashMap<u32, (Instant, u32)>,
    /// Watches that were given up, by id, with their range.
    lifted: HashMap<u32, Range<u64>>,
    /// Pages that Windows works with.
    asked: Vec<Asked>,
    /// Bytes that `Launch::patches` has changed. They are not new code of the program.
    pub mine: Vec<Range<u64>>,
    /// The code around the places where searches began and ended, as it was then: address and bytes.
    /// The user has been there, so it is not new when the program comes back.
    known: Vec<(u64, Vec<u8>)>,
    hunt: Option<Hunt>,
    /// The risk of watching a program that is not ours was told.
    warned: bool,
}

/// One instruction that has met a watched page.
struct Touch {
    thread: u32,
    ip: u64,
    accesses: Vec<Access>,
    /// What was opened for it.
    pages: Vec<Range<u64>>,
    /// `rcx` before a repeated instruction.
    count: Option<u64>,
    /// What the watched ranges held, if only that can tell whether it wrote.
    before: Vec<(u32, Vec<u8>)>,
}

struct Access {
    address: u64,
    size: u64,
    write: bool,
    /// For strings that are gone through from the end.
    down: bool,
}

/// A system call that has watched pages to itself.
struct Asked {
    thread: u32,
    pages: Vec<Range<u64>>,
    /// The program's own call.
    at: u64,
    /// Where Windows says how it went. 0 if nothing is read or written.
    status: u64,
    /// What it reads (`false`) and writes (`true`), in this order.
    buffers: Vec<(Range<u64>, bool)>,
    /// The first bytes of each watched range before.
    before: Vec<(u32, u64)>,
    /// The call has returned, and Windows goes on without it.
    pending: bool,
}

/// A search for new code.
struct Hunt {
    since: Instant,
    /// Pages that cannot be run or cannot be written now.
    pages: HashMap<u64, Effort>,
    /// Pages that are left alone.
    open: HashSet<u64>,
    /// The section where the search began.
    here: Range<u64>,
    /// Files by the base of their module. `None` if one cannot be read.
    files: HashMap<u64, Option<Rc<Mapped>>>,
    /// A thread that runs in a page with new bytes in it, but not at them yet, and whether the next step
    /// ends with a trap. An instruction can lie in two such pages.
    follow: Vec<(u32, u64, bool)>,
    /// Code ran from a page that can be written too, or through another view of its memory, which was
    /// told.
    told: [bool; 2],
    /// Pages the program has made executable meanwhile.
    made: u64,
}

/// What the search has spent on a page.
#[derive(Default)]
struct Effort {
    /// How often it changed over from being written to being run.
    swaps: u32,
    /// Instructions followed in it.
    steps: u32,
}

impl Pages {
    pub fn hunting(&self) -> bool {
        self.hunt.is_some()
    }
    pub fn watching(&self) -> bool {
        !self.placed.is_empty()
    }
    /// A module has gone.
    pub fn unload(&mut self, at: &Range<u64>) {
        self.mine.retain(|r| !meet(r, at));
        if let Some(h) = &mut self.hunt {
            h.files.remove(&at.start);
        }
    }
    /// Windows has yet to write into a watched page.
    pub fn waiting(&self) -> bool {
        self.asked.iter().any(|a| a.pending)
    }
}

fn page_of(va: u64) -> Range<u64> {
    let at = va & !(PAGE - 1);
    at..at + PAGE
}

/// The pages that a range touches.
fn pages_of(r: &Range<u64>) -> Range<u64> {
    r.start & !(PAGE - 1)..r.end.checked_next_multiple_of(PAGE).unwrap_or(!(PAGE - 1))
}

fn meet(a: &Range<u64>, b: &Range<u64>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Parts of a range that have one protection, with it. Gaps are left out.
fn parts(remote: &Remote, r: Range<u64>) -> Vec<(Range<u64>, u32)> {
    let mut out = vec![];
    let mut at = r.start;
    while at < r.end && let Some(m) = remote.query(at) {
        let end = (m.BaseAddress as u64).saturating_add(m.RegionSize as u64).min(r.end);
        if end <= at {
            break;
        }
        if m.State == MEM_COMMIT && m.Protect & PAGE_GUARD == 0 {
            out.push((at..end, m.Protect));
        }
        at = end;
    }
    out
}

impl Engine {
    /// Bring the covered pages in line with what is wanted: none while `closing()`. Called by `sync`,
    /// also after a window with open pages that ended in some other way than `pages_done`.
    pub(super) fn pages_sync(&mut self) {
        let remote = self.shared.remote.clone();
        let closing = self.closing();
        if closing {
            self.hunt_over();
            self.pages.asked.clear();
        }
        self.given_up();
        self.pages.asked.retain(|a| a.pending || self.threads.iter().any(|t| t.id == a.thread));
        #[allow(unused_mut, reason = "tests add to it")]
        let mut want = if closing { vec![] } else { self.watched() };
        #[cfg(test)]
        want.extend(self.pages.covered.iter().filter(|_| !closing).map(|p| (p.clone(), PAGE_NOACCESS)));
        let old = std::mem::replace(&mut self.pages.placed, want);
        for (p, _) in old.iter().filter(|p| !self.pages.placed.contains(p)) {
            remote.uncover(p.clone());
        }
        if self.pages.placed.iter().any(|p| !old.contains(p)) {
            // Before they are covered, so that nobody slips through in between.
            self.pages.grown = true;
            self.gates_sync();
        }
        let open = |p: &Range<u64>| self.window.as_ref().is_some_and(|w| w.pages.contains(p)) || self.pages.asked.iter().any(|a| a.pages.contains(p));
        for (p, protect) in self.pages.placed.iter().filter(|p| !open(&p.0)) {
            // Those that are covered already stay as they are.
            remote.cover(p.clone(), *protect);
        }
        // Pages that nobody is followed in any more, however their window has ended.
        let follow: Vec<u64> = self.pages.hunt.iter().flat_map(|h| &h.follow).map(|f| f.1).collect();
        for page in follow {
            if !self.window.as_ref().is_some_and(|w| w.pages.contains(&page_of(page))) {
                self.keep_from_running(page);
            }
        }
    }

    /// The one instruction that these pages were open for is done, whether with a trap or at the end
    /// of its window. Returns the reason if a watch on them wants to stop.
    pub(super) fn pages_done(&mut self, tid: u32, pages: Range<u64>) -> Option<Reason> {
        let touch = self.pages.touch.take_if(|t| t.thread == tid);
        let stop = touch.and_then(|t| self.judge(t));
        let stop = stop.or_else(|| self.followed(tid, &pages));
        self.pages_sync();
        stop
    }

    /// A window can end without a trap, when its thread seems to wait for something. The instruction may
    /// be done all the same.
    fn given_up(&mut self) {
        let open = self.window.as_ref().map(|w| w.thread);
        let Some(t) = self.pages.touch.take_if(|t| Some(t.thread) != open) else { return };
        let (tid, moved) = (t.thread, self.cpu(t.thread).is_some_and(|c| c.ip() != t.ip));
        if (moved || t.count.is_some()) && !self.closing() && let Some(reason) = self.judge(t) {
            self.pages.late = Some((reason, tid));
        }
    }

    /// First thing for an exception, before the window closes and a step turns into running.
    /// `None` if the fault is the program's own.
    pub(super) fn pages_fault(&mut self, tid: u32, r: &EXCEPTION_RECORD) -> Option<Next> {
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION {
            return None;
        }
        let at = r.ExceptionInformation[1] as u64;
        if !self.shared.remote.covers(at) {
            return None;
        }
        if self.pausing && self.window.is_none() {
            // Everybody is held. It comes back to this when the program goes on.
            return Some(GO);
        }
        let how = r.ExceptionInformation[0] as u64;
        let Some((pages, _)) = self.pages.placed.iter().find(|p| p.0.contains(&at)).cloned() else { return self.hunt_fault(tid, how, at) };
        #[cfg(test)]
        {
            self.pages.touched += 1;
        }
        self.shared.remote.uncover(pages.clone());
        self.touched(tid, how, at, pages.clone());
        Some(self.windowed(tid, AfterWindow::Close(pages)))
    }

    /// Things that depend on time, while the program runs.
    pub(super) fn pages_tick(&mut self) {
        if self.window.is_none() && (self.pages.late.is_some() || self.pages.asked.iter().any(|a| self.is_done(a))) {
            // What has happened just before comes first.
            if !self.gather() {
                return;
            }
            let late = self.pages.late.take();
            if let Some((reason, tid)) = late.or_else(|| self.windows_is_done()) {
                return self.halt(reason, tid);
            }
            if !self.pausing {
                self.choose();
            }
            self.sync();
        }
        if let Some(h) = self.pages.hunt.as_ref().filter(|h| h.since.elapsed() >= PATIENCE) {
            let made = match h.made {
                0 => "Nothing new could be run in that time either".to_string(),
                1 => "One page of code was made or changed".to_string(),
                n => format!("{n} pages of code were made or changed"),
            };
            self.hunt_over();
            self.sync();
            self.remark(format!("No new code has run for {} seconds, so hexed has stopped looking for it. {made}", PATIENCE.as_secs()));
        }
    }

    /// A program that hexed did not start should not be left with pages it cannot use.
    fn warn_once(&mut self) {
        if self.launched.is_none() && !std::mem::replace(&mut self.pages.warned, true) {
            self.remark("Pages of the program are protected for this. If hexed was ended by force now, the program would crash at the next one it uses".into());
        }
    }

    // ---- watches

    /// The pages to cover for all watches, and with what. Says what is in the way of the others.
    fn watched(&mut self) -> Vec<(Range<u64>, u32)> {
        let all: Vec<_> = self.watches();
        self.pages.lifted.retain(|id, r| all.iter().any(|w| (w.0, &w.1) == (*id, r)));
        if all.is_empty() {
            return vec![];
        }
        (0..self.threads.len()).for_each(|i| self.place_thread(i));
        let mut good = vec![];
        for (id, range, write) in all {
            let trouble = if self.wow() {
                "Ranges can be watched in 64-bit programs only. Up to 8 bytes can be watched here too"
            } else if range.is_empty() || range.end - range.start > LONGEST as u64 {
                "Between 1 byte and 16 MB can be watched"
            } else if self.threads.iter().any(|t| t.stacks.iter().any(|s| meet(s, &pages_of(&range)))) {
                "A stack is in use all the time, so only up to 8 bytes of it can be watched"
            } else if parts(&self.shared.remote, range.start..range.start + 1).is_empty() {
                "Nothing is mapped at this address"
            } else if self.pages.lifted.contains_key(&id) {
                "Taken out: the program is too busy next to it"
            } else {
                good.push((range, write));
                ""
            };
            if let Some(p) = self.points.iter_mut().find(|p| p.id == id).filter(|p| p.trouble != trouble) {
                p.trouble = trouble.into();
                self.stale = true;
            }
        }
        if !good.is_empty() {
            self.warn_once();
        }
        // Where the pages of one begin or end, those of another can go on.
        let mut edges: Vec<u64> = good.iter().map(|w| pages_of(&w.0)).flat_map(|p| [p.start, p.end]).collect();
        edges.sort_unstable();
        edges.dedup();
        let mut out = vec![];
        for p in edges.windows(2).map(|e| e[0]..e[1]) {
            let mut on = good.iter().filter(|w| meet(&w.0, &p)).peekable();
            if on.peek().is_none() {
                continue;
            }
            let any = on.any(|w| !w.1);
            for (part, protect) in parts(&self.shared.remote, p) {
                match (any, protect & WRITE != 0, protect & EXECUTE != 0) {
                    (true, ..) if protect & PAGE_NOACCESS == 0 => out.push((part, PAGE_NOACCESS)),
                    (false, true, true) => out.push((part, PAGE_EXECUTE_READ)),
                    (false, true, false) => out.push((part, PAGE_READONLY)),
                    _ => {}
                }
            }
        }
        out
    }

    /// Id and range of each watch, and whether only writing counts.
    fn watches(&self) -> Vec<(u32, Range<u64>, bool)> {
        let of = |p: &super::points::Point| match (p.spec.trigger, p.address) {
            (Trigger::Touch { write, len }, Some(at)) if p.spec.enabled => Some((p.id, at..at.saturating_add(len as u64), write)),
            _ => None,
        };
        self.points.iter().filter_map(of).collect()
    }

    /// `tid` has met a covered page that is open now. Take down what its instruction is about to do.
    fn touched(&mut self, tid: u32, how: u64, at: u64, pages: Range<u64>) {
        // Running is neither reading nor writing.
        let here = (how < 2).then_some(Access { address: at, size: 1, write: how == 1, down: false });
        if self.window.as_ref().is_some_and(|w| w.thread == tid) && let Some(t) = self.pages.touch.as_mut().filter(|t| t.thread == tid) {
            // It can touch several pages.
            t.accesses.extend(here.filter(|_| t.count.is_none()));
            t.pages.push(pages);
            return;
        }
        let Some(cpu) = self.cpu(tid) else { return };
        let ip = cpu.ip();
        let code = self.instruction(ip);
        let teb = self.thread(tid).map_or(0, |t| t.teb);
        let mut unsure = code.is_none();
        let mut accesses: Vec<Access> = vec![];
        if let Some(i) = &code {
            let register = |r: Register, _: usize, _: usize| match r {
                Register::GS => Some(teb),
                _ if r.is_segment_register() => Some(0),
                _ if r.is_gpr() => Some(cpu.gpr(r.full_register().number())).map(|v| if r.size() == 8 { v } else { v & 0xFFFF_FFFF }),
                _ => None,
            };
            for m in InstructionInfoFactory::new().info(i).used_memory() {
                let write = match m.access() {
                    OpAccess::Write | OpAccess::ReadWrite => true,
                    OpAccess::CondWrite | OpAccess::ReadCondWrite if super::run::repeats(i) => true,
                    OpAccess::CondWrite | OpAccess::ReadCondWrite => {
                        unsure = true;
                        false
                    }
                    OpAccess::Read | OpAccess::CondRead => false,
                    _ => continue,
                };
                match m.virtual_address(0, register) {
                    // With a prefix that repeats it, iced leaves the size to us.
                    Some(address) => accesses.push(Access { address, size: m.memory_size().size().max(i.memory_size().size()) as u64, write, down: cpu.flags() & 1 << 10 != 0 }),
                    None => unsure = true,
                }
            }
            // A step that the user has asked for tells all of this by itself.
            if !matches!(self.goal, Goal::Into { thread, begun: true, .. } if thread == tid) {
                self.before_step(tid, &cpu, *i);
            }
        }
        if accesses.is_empty() {
            accesses.extend(here);
        }
        let count = code.filter(super::run::repeats).map(|_| cpu.gpr(1));
        let before = if unsure { self.watches().into_iter().map(|(id, r, _)| (id, self.now(&r))).collect() } else { vec![] };
        self.pages.touch = Some(Touch { thread: tid, ip, accesses, pages: vec![pages], count, before });
    }

    /// The bytes of a range, at most those of a few pages.
    fn now(&self, r: &Range<u64>) -> Vec<u8> {
        let mut b = vec![0; (r.end - r.start).min(16 * PAGE) as usize];
        let n = self.shared.remote.peek(r.start, &mut b);
        b.truncate(n);
        b
    }

    /// The instruction is done: say which watches it has met.
    fn judge(&mut self, t: Touch) -> Option<Reason> {
        let done = t.count.map_or(1, |before| before.wrapping_sub(self.cpu(t.thread).map_or(before, |c| c.gpr(1))));
        let met: Vec<(Range<u64>, bool)> = t
            .accesses
            .iter()
            .filter(|_| done > 0)
            .map(|a| {
                let more = a.size.saturating_mul(done - 1);
                let r = if a.down { a.address.saturating_sub(more)..a.address.saturating_add(a.size) } else { a.address..a.address.saturating_add(a.size).saturating_add(more) };
                (r, a.write)
            })
            .collect();
        let mut hits = vec![];
        for (id, range, write) in self.watches() {
            let access = met.iter().find(|(r, w)| meet(r, &range) && (*w || !write)).map(|(r, w)| (r.start.max(range.start), *w));
            let changed = || t.before.iter().find(|b| b.0 == id).filter(|b| b.1 != self.now(&range)).map(|_| (range.start, true));
            match access.or_else(changed) {
                Some(a) => hits.push((id, a)),
                None if t.pages.iter().any(|p| meet(&pages_of(&range), p)) => self.unrelated(id, range),
                None => {}
            }
        }
        let known = self.stepped.is_some();
        let stepping = matches!(self.goal, Goal::Into { thread, begun: true, .. } if thread == t.thread);
        match hits.first() {
            _ if stepping => {}
            // This knows more: the value from before, and what the address was made from.
            Some(_) if known => self.after_step(t.thread),
            Some((_, (address, write))) => self.tell_touch(t.thread, t.ip, *address, *write, None, Writer::Known),
            None => self.stepped = None,
        }
        hits.into_iter().fold(None, |stop, (id, _)| if self.reached(id, t.thread) { stop.or(Some(Reason::Breakpoint(id))) } else { stop })
    }

    fn tell_touch(&mut self, tid: u32, ip: u64, address: u64, write: bool, old: Option<u64>, writer: Writer) {
        let mut b = [0; 8];
        let size = self.shared.remote.peek(address, &mut b) as u8;
        let to = Some(self.spot(address)).filter(|s| s.module(&self.known).is_some());
        self.tell(tid, ip, What::Access { write, size, address, to, base: None, frame: None, old, new: u64::from_le_bytes(b), writer });
    }

    /// Something else in the pages of a watch was touched. Too much of that would bring the program to
    /// a halt.
    fn unrelated(&mut self, id: u32, range: Range<u64>) {
        let u = self.pages.unrelated.entry(id).or_insert_with(|| (Instant::now(), 0));
        if u.0.elapsed() > Duration::from_secs(1) {
            *u = (Instant::now(), 0);
        }
        u.1 += 1;
        if u.1 <= UNRELATED {
            return;
        }
        self.pages.unrelated.remove(&id);
        self.remark(format!("Nothing watches {} any more: other data in its pages was used more than {UNRELATED} times in a second, which held up the program", self.locate(range.start)));
        self.pages.lifted.insert(id, range);
        self.dirty = true;
    }

    // ---- system calls

    /// A thread begins a system call. Returns whether to come back when it is over.
    pub(super) fn pages_enter(&mut self, tid: u32, call: Call, a: &[u64; 10]) -> bool {
        let remote = self.shared.remote.clone();
        let (pointer, long) = (|at: u64| remote.pointer(at, self.pointer()).unwrap_or(0), |v: u64| v as u32 as u64);
        match call {
            // The program is to find its own protection there, and nothing stays behind in memory that goes.
            Call::Protect | Call::Free if self.is_own(a[0]) => {
                let (base, len) = (pointer(a[1]), pointer(a[2]));
                let range = if len == 0 { self.allocation(base) } else { pages_of(&(base..base.saturating_add(len))) };
                if call == Call::Free {
                    self.forget_code(&range);
                }
                self.lend(tid, range)
            }
            Call::Unmap | Call::UnmapEx if self.is_own(a[0]) => {
                let range = self.allocation(a[1]);
                self.forget_code(&range);
                self.lend(tid, range)
            }
            // Of what it can say, protection is in the basic information. `WriteProcessMemory` asks for that
            // under a number of its own.
            Call::AskMemory => matches!(a[2] as u32, 0 | 8) && self.is_own(a[0]),
            // Code that has run cannot be written, and Windows would refuse to.
            Call::WriteMemory if self.is_own(a[0]) => {
                let range = pages_of(&(a[1]..a[1].saturating_add(a[3])));
                let pages: Vec<u64> = self.pages.hunt.iter().flat_map(|h| h.pages.keys()).copied().filter(|p| range.contains(p)).collect();
                pages.into_iter().for_each(|p| self.keep_from_running(p));
                false
            }
            Call::Allocate | Call::AllocateEx => self.is_own(a[0]),
            Call::Map | Call::MapEx => self.is_own(a[1]),
            Call::Wait => self.pages.waiting(),
            Call::Read | Call::Write | Call::Control | Call::AskFile => {
                let part = |at: u64, len: u64| at..at.saturating_add(long(len));
                let (status, buffers) = match call {
                    Call::Read => (a[4], vec![(part(a[5], a[6]), true)]),
                    Call::Write => (a[4], vec![(part(a[5], a[6]), false)]),
                    Call::AskFile => (a[1], vec![(part(a[2], a[3]), true)]),
                    // Sockets: a list of buffers, each with its length and address.
                    _ if matches!(a[5], 0x12017 | 0x1201B | 0x1201F | 0x12023) => {
                        let (list, count) = (pointer(a[6]), remote.u32(a[6] + 8).unwrap_or(0).min(256) as u64);
                        let one = |i: u64| Some(part(remote.u64(list + i * 16 + 8)?, remote.u32(list + i * 16)? as u64));
                        (a[4], (0..count).filter_map(one).map(|r| (r, matches!(a[5], 0x12017 | 0x1201B))).collect())
                    }
                    _ => (a[4], vec![(part(a[6], a[7]), false), (part(a[8], a[9]), true)]),
                };
                let used: Vec<Range<u64>> = buffers.iter().map(|b| b.0.clone()).chain([status..status + 16, part(a[6], if call == Call::Control { a[7] } else { 0 })]).collect();
                let pages: Vec<_> = self.pages.placed.iter().map(|p| p.0.clone()).filter(|p| used.iter().any(|u| meet(u, p))).collect();
                if pages.is_empty() {
                    return false;
                }
                let before = self.watches().iter().map(|(id, r, _)| (*id, self.first(&buffers, r))).collect();
                pages.iter().for_each(|p| remote.uncover(p.clone()));
                let at = self.asker(tid).at;
                self.pages.asked.push(Asked { thread: tid, pages, at, status, buffers, before, pending: false });
                true
            }
            _ => false,
        }
    }

    /// A thread is taken to begin the system call anew that it is in.
    pub(super) fn ask_again(&mut self, tid: u32) {
        self.pages.asked.retain(|a| a.thread != tid || a.pending);
    }

    /// The first bytes of a watched range that a system call can have to do with.
    fn first(&self, buffers: &[(Range<u64>, bool)], r: &Range<u64>) -> u64 {
        let mut b = [0; 8];
        let at = buffers.iter().filter(|b| meet(&b.0, r)).map(|b| b.0.start.max(r.start)).min().unwrap_or(r.start);
        self.shared.remote.peek(at, &mut b);
        u64::from_le_bytes(b)
    }

    /// Give the pages in a range their own protection for a system call that is about it.
    fn lend(&mut self, tid: u32, range: Range<u64>) -> bool {
        let pages: Vec<_> = self.pages.placed.iter().map(|p| p.0.clone()).filter(|p| meet(p, &range)).collect();
        let lent = !pages.is_empty();
        pages.iter().for_each(|p| self.shared.remote.uncover(p.clone()));
        if let Some(h) = &mut self.pages.hunt {
            let mut open: Vec<u64> = h.pages.extract_if(|p, _| range.contains(p)).map(|p| p.0).collect();
            // From the end, see `block`.
            open.sort_unstable();
            open.into_iter().rev().for_each(|p| self.shared.remote.uncover(page_of(p)));
        }
        if lent {
            self.pages.asked.push(Asked { thread: tid, pages, at: 0, status: 0, buffers: vec![], before: vec![], pending: false });
        }
        lent || self.pages.hunting()
    }

    /// The whole allocation that begins at `base`.
    fn allocation(&self, base: u64) -> Range<u64> {
        let mut end = base;
        while let Some(m) = self.shared.remote.query(end).filter(|m| m.State != MEM_FREE && m.AllocationBase as u64 == base) {
            end = m.BaseAddress as u64 + m.RegionSize as u64;
        }
        base..end
    }

    /// A thread is about to return from a system call that `pages_enter` wanted to know about.
    pub(super) fn pages_leave(&mut self, tid: u32, u: &Under, status: u32) -> Next {
        let good = (status as i32) >= 0;
        if u.call == Call::AskMemory {
            if good {
                self.correct(u.args[1], u.args[3]);
            }
            return GO;
        }
        let mine = self.pages.asked.iter().position(|a| a.thread == tid && !a.pending);
        self.dirty = true;
        let a = &u.args;
        let made = match u.call {
            Call::Allocate => Some((a[1], a[3])),
            Call::AllocateEx | Call::Protect => Some((a[1], a[2])),
            Call::Map => Some((a[2], a[6])),
            Call::MapEx => Some((a[2], a[4])),
            _ => None,
        };
        if let Some((base, len)) = made {
            let pointer = |at: u64| self.shared.remote.pointer(at, self.pointer()).unwrap_or(0);
            let (base, len) = (pointer(base), pointer(len));
            if good || u.call == Call::Protect {
                self.block(pages_of(&(base..base.saturating_add(len))), u.call == Call::Protect);
            }
        }
        let stop = match (u.call, mine) {
            (Call::Wait, _) => self.windows_is_done().map(|d| d.0),
            (Call::Read | Call::Write | Call::Control | Call::AskFile, Some(i)) => {
                if status == STATUS_PENDING as u32 {
                    // The pages stay open until Windows is done with them.
                    self.pages.asked[i].pending = true;
                    return GO;
                }
                let done = self.pages.asked.swap_remove(i);
                if good || status >> 30 == 2 { self.written(done) } else { None }
            }
            (_, Some(i)) => {
                self.pages.asked.swap_remove(i);
                None
            }
            _ => None,
        };
        stop.map_or(GO, |r| Next::Halt(r, tid))
    }

    /// Windows has described the memory at `va` to the program, in `answer`. It is to find its own
    /// protection there, for as far as it goes.
    fn correct(&self, va: u64, answer: u64) {
        let remote = &self.shared.remote;
        let Some(m) = remote.region(va).filter(|m| m.State == MEM_COMMIT) else { return };
        let (size, protect) = if self.wow() { (12, 20) } else { (24, 36) };
        remote.write(answer + size, &m.RegionSize.to_le_bytes()[..self.pointer()]);
        remote.write(answer + protect, &m.Protect.to_le_bytes());
    }

    /// Whether Windows was still busy with it, and is not any more.
    fn is_done(&self, a: &Asked) -> bool {
        a.pending && self.shared.remote.u32(a.status) != Some(STATUS_PENDING as u32)
    }

    /// See to what is done by now. Returns the reason to stop, and the thread that had asked for it.
    fn windows_is_done(&mut self) -> Option<(Reason, u32)> {
        let mut stop = None;
        while let Some(i) = self.pages.asked.iter().position(|a| self.is_done(a)) {
            let a = self.pages.asked.swap_remove(i);
            let tid = a.thread;
            self.dirty = true;
            stop = stop.or(self.written(a).map(|r| (r, tid)));
        }
        stop
    }

    /// Windows has read or written what a system call was about. Say which watches that has met.
    fn written(&mut self, a: Asked) -> Option<Reason> {
        // How much of the room there was it has used.
        let mut left = self.shared.remote.u64(a.status + 8).unwrap_or(0);
        let mut used = vec![];
        for (r, write) in &a.buffers {
            let n = if *write { left.min(r.end - r.start) } else { r.end - r.start };
            left -= if *write { n } else { 0 };
            used.push((r.start..r.start + n, *write));
        }
        let (tid, at) = (a.thread, a.at);
        let mut stop = None;
        for (id, range, only_writes) in self.watches() {
            let old = a.before.iter().find(|b| b.0 == id).map(|b| b.1);
            let met = used.iter().find(|(r, w)| meet(r, &range) && (*w || !only_writes));
            // Until somebody looks, the program can have used the place that says how much for something else.
            let changed = || a.buffers.iter().find(|(r, w)| *w && meet(r, &range)).filter(|_| old.is_some_and(|old| old != self.first(&a.buffers, &range)));
            let Some((r, write)) = met.or_else(changed) else { continue };
            let old = old.filter(|_| *write);
            self.tell_touch(tid, at, r.start.max(range.start), *write, old, Writer::Outside);
            if self.reached(id, tid) {
                stop = stop.or(Some(Reason::Breakpoint(id)));
            }
        }
        stop
    }

    // ---- new code

    /// Run until code is reached that was not there when the program started.
    pub(super) fn run_to_new(&mut self) {
        let (mut flags, mut permanent) = (0, 0);
        if self.wow() && unsafe { GetProcessDEPPolicy(self.process, &mut flags, &mut permanent) } != 0 && flags & 1 == 0 {
            self.remark("New code cannot be found here: this program runs without Data Execution Prevention, so Windows lets it run any memory".into());
            return self.publish();
        }
        let Some(ip) = self.selected_cpu().map(|c| c.ip()) else { return };
        let here = self.remember(ip);
        self.warn_once();
        self.pages.hunt = Some(Hunt {
            since: Instant::now(),
            pages: HashMap::new(),
            open: HashSet::new(),
            here,
            files: HashMap::new(),
            follow: vec![],
            told: [false; 2],
            made: 0,
        });
        self.block(0..if self.wow() { 1 << 32 } else { 1 << 47 }, false);
        if let Some(h) = &mut self.pages.hunt {
            h.made = 0;
        }
        self.dirty = true;
        // The search begins with the system call that the thread may be stopped at.
        self.sync();
        self.go(Goal::Run, false);
    }

    /// Take down the section around `va`, whose code is not new from now on, and return where it is.
    fn remember(&mut self, va: u64) -> Range<u64> {
        let here = self.section(va);
        self.forget_code(&here);
        let mut left = AROUND;
        for (r, _) in parts(&self.shared.remote, here.clone()) {
            let mut b = vec![0; ((r.end - r.start) as usize).min(left)];
            let n = self.shared.remote.peek(r.start, &mut b);
            b.truncate(n);
            left -= n;
            self.pages.known.push((r.start, b));
        }
        // The oldest go first.
        let mut all: usize = self.pages.known.iter().map(|k| k.1.len()).sum();
        self.pages.known.retain(|k| {
            let keep = all <= AROUND;
            all -= if keep { 0 } else { k.1.len() };
            keep
        });
        here
    }

    /// Something else may be there from now on.
    fn forget_code(&mut self, range: &Range<u64>) {
        self.pages.known.retain(|(at, b)| !meet(&(*at..*at + b.len() as u64), range));
    }

    /// The section of a module, or else the piece of memory, that has `va` in it.
    fn section(&self, va: u64) -> Range<u64> {
        let remote = &self.shared.remote;
        let Some(m) = self.view.module_at(va) else {
            let base = remote.query(va).map_or(va, |m| m.AllocationBase as u64);
            return self.allocation(base);
        };
        let pe = m.base + remote.u32(m.base + 0x3C).unwrap_or(0) as u64;
        let table = pe + 24 + remote.u16(pe + 20).unwrap_or(0) as u64;
        let section = (0..remote.u16(pe + 6).unwrap_or(0).min(96) as u64).find_map(|i| {
            let [size, start] = [8, 12].map(|at| remote.u32(table + i * 40 + at).unwrap_or(0) as u64);
            Some(pages_of(&(m.base + start..m.base + start + size))).filter(|r| r.contains(&va))
        });
        section.unwrap_or_else(|| remote.query(va).map_or(page_of(va), |m| m.BaseAddress as u64..m.BaseAddress as u64 + m.RegionSize as u64))
    }

    /// Keep all code in a range from running, until it has been looked at. Code of Windows is left out
    /// unless it was `changed`: there is a lot of it, and it comes from files. So is what cannot change
    /// around the place where the search began. Memory that is not of a module can have a second view, in
    /// which it is written.
    fn block(&mut self, range: Range<u64>, changed: bool) {
        let Some(mut h) = self.pages.hunt.take() else { return };
        let mut va = range.start;
        while va < range.end && let Some(m) = self.shared.remote.query(va) {
            let end = (m.BaseAddress as u64).saturating_add(m.RegionSize as u64);
            if m.State == MEM_COMMIT && m.Protect & EXECUTE != 0 && m.Protect & PAGE_GUARD == 0 {
                let windows = !changed && self.view.modules.iter().any(|x| x.base == m.AllocationBase as u64 && self.of_windows(x));
                let fixed = !changed && m.Protect & WRITE == 0 && m.Type != MEM_MAPPED;
                // From the end, because Windows goes through all that is alike from a page on to describe it.
                let pages = (va / PAGE..end.min(range.end) / PAGE).rev().map(|p| p * PAGE);
                for page in pages.filter(|p| !windows && !(fixed && h.here.contains(p)) && !h.open.contains(p)) {
                    if m.Protect == PAGE_EXECUTE_WRITECOPY {
                        // Its first writing changes the protection. Have that over with.
                        let mut b = [0];
                        self.shared.remote.read(page, &mut b);
                        self.shared.remote.write(page, &b);
                    }
                    if self.shared.remote.cover(page_of(page), silent(m.Protect)).is_some() {
                        h.pages.entry(page).or_default();
                        h.made += 1;
                    }
                }
            }
            if end <= va {
                break;
            }
            va = end;
        }
        self.pages.hunt = Some(h);
    }

    /// Nobody looks for new code any more.
    pub(super) fn hunt_over(&mut self) {
        let Some(h) = self.pages.hunt.take() else { return };
        for page in h.pages.into_keys().chain(h.follow.into_iter().map(|f| f.1)) {
            self.shared.remote.uncover(page_of(page));
        }
        self.dirty = true;
    }

    /// Take the right to run from a page that has it.
    fn keep_from_running(&mut self, page: u64) {
        let Some(h) = &mut self.pages.hunt else { return };
        h.follow.retain(|f| f.1 != page);
        self.shared.remote.uncover(page_of(page));
        let own = self.shared.remote.query(page).map(|m| m.Protect).filter(|p| p & EXECUTE != 0);
        if own.and_then(|p| self.shared.remote.cover(page_of(page), silent(p))).is_some() {
            h.pages.entry(page).or_default();
        }
    }

    /// A fault at a page that is covered to find new code.
    fn hunt_fault(&mut self, tid: u32, how: u64, at: u64) -> Option<Next> {
        let page = at & !(PAGE - 1);
        self.pages.hunt.as_ref().filter(|h| h.pages.contains_key(&page))?;
        let ip = self.cpu(tid)?.ip();
        if how == 1 {
            // It has run and is written now. An instruction that writes into its own page needs both.
            if meet(&page_of(page), &(ip..ip + 15)) {
                return Some(self.follow(tid, page));
            }
            self.keep_from_running(page);
            return Some(GO);
        }
        match self.fresh(page) {
            Some(new) if new.is_empty() => self.let_run(page),
            Some(new) if !self.begins_new(ip, &new) => return Some(self.follow(tid, page)),
            _ => {
                if self.window.is_some() {
                    self.close_window();
                }
                self.clear_trap(tid);
                return Some(Next::Halt(self.found(tid, ip), tid));
            }
        }
        Some(GO)
    }

    fn found(&mut self, tid: u32, ip: u64) -> Reason {
        self.hunt_over();
        self.remember(ip);
        self.tell(tid, ip, What::Stopped(Reason::NewCode));
        Reason::NewCode
    }

    /// Whether the instruction at `ip` has one of these bytes.
    fn begins_new(&self, ip: u64, new: &[u64]) -> bool {
        let len = self.instruction(ip).map_or(1, |i| i.len() as u64);
        new.iter().any(|a| (ip..ip + len).contains(a))
    }

    /// Give a page its code back. While it can be run it cannot be written.
    fn let_run(&mut self, page: u64) {
        self.shared.remote.uncover(page_of(page));
        let place = self.locate(page);
        let Some(m) = self.shared.remote.query(page) else { return };
        let Some(h) = &mut self.pages.hunt else { return };
        let effort = h.pages.entry(page).or_default();
        effort.swaps += 1;
        if m.Protect & WRITE == 0 {
            h.pages.remove(&page);
            if m.Type == MEM_MAPPED && !std::mem::replace(&mut h.told[1], true) {
                self.remark(format!("The code at {place} is in memory that can have a second view. What is written through that into a page that has run already is not noticed"));
            }
        } else if effort.swaps > SWAPS {
            self.leave_alone(page, "keeps changing its own page");
        } else {
            self.shared.remote.cover(page_of(page), PAGE_EXECUTE_READ);
            if !std::mem::replace(&mut h.told[0], true) {
                self.remark(format!("The code at {place} can also be written. Until new code is found, Windows cannot read a file or a socket to there for the program: such calls fail"));
            }
        }
    }

    /// A page takes too much time.
    fn leave_alone(&mut self, page: u64, why: &str) {
        let place = self.locate(page);
        self.shared.remote.uncover(page_of(page));
        if let Some(h) = &mut self.pages.hunt {
            h.pages.remove(&page);
            h.follow.retain(|f| f.1 != page);
            h.open.insert(page);
        }
        self.remark(format!("The code at {place} {why}, so hexed does not look for new code there any more"));
    }

    /// Run one instruction of a page that has new bytes in it, or is about to get some, and see where
    /// that leads.
    fn follow(&mut self, tid: u32, page: u64) -> Next {
        self.shared.remote.uncover(page_of(page));
        let ip = self.cpu(tid).map_or(0, |c| c.ip());
        let trap = self.instruction(ip).is_none_or(|i: Instruction| !super::run::repeats(&i) && !matches!(i.mnemonic(), iced_x86::Mnemonic::Syscall | iced_x86::Mnemonic::Int) && !i.is_jmp_far());
        if let Some(h) = &mut self.pages.hunt {
            h.follow.retain(|f| f.1 != page);
            h.follow.push((tid, page, trap));
            let effort = h.pages.entry(page).or_default();
            effort.steps += 1;
            if effort.steps > FOLLOWED {
                self.leave_alone(page, "ran for long in a page that is only new in part");
                return GO;
            }
        }
        self.windowed(tid, AfterWindow::Close(page_of(page)))
    }

    /// One more instruction of a followed page is done.
    fn followed(&mut self, tid: u32, pages: &Range<u64>) -> Option<Reason> {
        let (_, page, trap) = *self.pages.hunt.as_ref()?.follow.iter().find(|f| f.0 == tid && f.1 == pages.start)?;
        let ip = self.cpu(tid)?.ip();
        if !pages.contains(&ip) || !trap || self.shared.remote.patched(ip) {
            // It gets to the same question again when it comes back.
            self.keep_from_running(page);
            return None;
        }
        if self.fresh(page).is_none_or(|new| self.begins_new(ip, &new)) {
            return Some(self.found(tid, ip));
        }
        self.follow(tid, page);
        None
    }

    /// The bytes of a page that are neither what the file has nor what was there when the user came by.
    /// `None` if all are new.
    fn fresh(&mut self, page: u64) -> Option<Vec<u64>> {
        let mut now = [0; PAGE as usize];
        let n = self.shared.remote.peek(page, &mut now);
        let known = self.pages.known.iter().position(|(at, b)| (*at..=(at + b.len() as u64).saturating_sub(n as u64)).contains(&page));
        let file = match self.view.module_at(page).cloned() {
            Some(m) => {
                let rva = (page - m.base) as u32;
                match self.file_of(&m) {
                    Some(f) if f.has(rva) => Some(f.differing(rva, &now[..n], m.base).into_iter().map(|rva| m.base + rva as u64).collect()),
                    Some(_) => None,
                    None => Some(vec![]).filter(|_| known.is_none()),
                }
            }
            None => None,
        };
        let mut new: Vec<u64> = match (file, known.map(|i| &self.pages.known[i])) {
            (file, None) => file?,
            (file, Some((at, old))) => {
                let old = &old[(page - at) as usize..];
                let differs = |a: &u64| old[(a - page) as usize] != now[(a - page) as usize];
                file.unwrap_or_else(|| (page..page + n as u64).collect()).into_iter().filter(differs).collect()
            }
        };
        new.retain(|a| !self.pages.mine.iter().any(|r| r.contains(a)));
        Some(new)
    }

    fn file_of(&mut self, m: &Module) -> Option<Rc<Mapped>> {
        if let Some(f) = self.pages.hunt.as_ref()?.files.get(&m.base) {
            return f.clone();
        }
        let read = || {
            let snap = Buffer::open(&m.path).ok()?.snapshot();
            let image = image::parse(&snap.all())?;
            Some(Rc::new(Mapped::new(&snap, &image)))
        };
        let f = read();
        if f.is_none() {
            self.remark(format!("The file of {} cannot be read, so new code in it is not noticed", m.name));
        }
        self.pages.hunt.as_mut()?.files.insert(m.base, f.clone());
        f
    }
}

/// The same protection without the right to run.
fn silent(protect: u32) -> u32 {
    if protect & WRITE != 0 { PAGE_READWRITE } else { PAGE_READONLY }
}

#[cfg(test)]
#[path = "pages_tests.rs"]
mod tests;
