//! The program's memory, with our own `int3`s hidden.
use super::{regions, sys::Owned};
use crate::dbg::{Memory, Region, RegionKind};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    ops::Range,
    sync::{Mutex, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard},
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        Diagnostics::Debug::{FlushInstructionCache, ReadProcessMemory, WriteProcessMemory},
        Memory::*,
    },
};

const INT3: u8 = 0xCC;
const PAGE: u64 = 0x1000;
pub const EXECUTE: u32 = PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
const WRITE: u32 = PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
const READ: u32 = WRITE | PAGE_READONLY | PAGE_EXECUTE_READ;
/// Readers hold the lock for one of these at a time, so the debug loop never waits long.
const CHUNK: usize = 1 << 20;

/// Pages whose protection we have taken away.
struct Cover {
    end: u64,
    /// Theirs, and ours in its place.
    old: u32,
    now: u32,
}

#[derive(Default)]
struct State {
    /// Original byte under each `int3` that is in place.
    patches: BTreeMap<u64, u8>,
    /// The same for those of `marks`, which are gone once they are hit and never mended.
    marks: BTreeMap<u64, u8>,
    /// By the first address. They never overlap.
    covers: BTreeMap<u64, Cover>,
    /// Pages that were covered once, start and end: a fault from then may still arrive.
    opened: BTreeMap<u64, u64>,
    /// The program has ended, although Windows may take a moment to clear its memory.
    gone: bool,
    /// No thread of the program can run, so protections may be lifted for a moment.
    still: bool,
}

#[derive(Default)]
pub struct Remote {
    process: OnceLock<Owned>,
    state: RwLock<State>,
    /// One reader at a time may lift a guard.
    guards: Mutex<()>,
}

impl Memory for Remote {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.read_as(va, out, false)
    }

    fn map(&self) -> Option<Vec<Region>> {
        let (mut out, mut va) = (vec![], 0);
        while let Some(m) = self.query(va) {
            if m.State == MEM_COMMIT {
                out.push(regions::region(&m, RegionKind::Private));
            }
            let Some(end) = (m.BaseAddress as u64).checked_add(m.RegionSize as u64).filter(|e| *e > va) else { break };
            va = end;
        }
        Some(out)
    }
}

impl Remote {
    pub fn open(&self, process: Owned) {
        let _ = self.process.set(process);
    }

    pub fn handle(&self) -> Option<HANDLE> {
        self.process.get().map(|h| h.0)
    }

    // A panicking reader cannot leave the state half-written: only the debug loop writes it.
    fn state(&self) -> RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }
    fn state_mut(&self) -> RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(|e| e.into_inner())
    }

    /// The program has ended. Nothing can be read any more.
    pub fn close(&self) {
        self.state_mut().gone = true;
    }

    /// Say whether the program is stopped. Waits for readers that rely on the old answer.
    pub fn set_still(&self, still: bool) {
        self.state_mut().still = still;
    }

    /// The same as `read` for the debug loop while a debug event waits for its answer: no thread can
    /// run then either, although nobody has been told that the program stands still.
    pub fn peek(&self, va: u64, out: &mut [u8]) -> usize {
        self.read_as(va, out, true)
    }

    fn read_as(&self, va: u64, out: &mut [u8], held: bool) -> usize {
        let Some(h) = self.handle() else { return 0 };
        let mut done = 0;
        while done < out.len() {
            let Some(at) = va.checked_add(done as u64) else { break };
            let end = out.len().min(done + CHUNK);
            let part = &mut out[done..end];
            let state = self.state();
            let got = if state.gone { 0 } else { self.fetch(h, at, part, &state, held || state.still) };
            state.hide(at, &mut part[..got]);
            drop(state);
            done += got;
            if done < end {
                break;
            }
        }
        done
    }

    /// Leading bytes that can be read, breakpoints included.
    fn fetch(&self, h: HANDLE, va: u64, out: &mut [u8], state: &State, still: bool) -> usize {
        // Windows reads all or nothing, and leaves guard pages alone.
        if raw_read(h, va, out) {
            return out.len();
        }
        let mut done = 0;
        // Nobody else may lift or restore a guard between a look at the map and a read.
        let _one = self.guards.lock();
        while done < out.len() {
            let Some(at) = va.checked_add(done as u64) else { break };
            let Some(m) = query(h, at) else { break };
            if m.State != MEM_COMMIT {
                break;
            }
            let end = m.BaseAddress as u64 + m.RegionSize as u64;
            let n = (out.len() - done).min((end - at) as usize);
            let part = &mut out[done..done + n];
            let covered = state.cover_at(at).filter(|c| c.now == m.Protect && c.old & READ != 0);
            let open = if m.Protect & PAGE_GUARD != 0 { Some(m.Protect) } else { covered.map(|c| c.old) };
            let ok = match open {
                Some(p) => still && read_opened(h, at, part, p & !PAGE_GUARD),
                None => raw_read(h, at, part),
            };
            if !ok {
                // A page that cannot be brought in, such as one of a truncated file.
                for page in part.chunk_by_mut_page(at) {
                    if !raw_read(h, page.0, page.1) {
                        return done;
                    }
                    done += page.1.len();
                }
                continue;
            }
            done += n;
        }
        done
    }

    /// Write through any protection; breakpoints in the range stay in place. Returns how much.
    pub fn write(&self, va: u64, data: &[u8]) -> usize {
        let Some(h) = self.handle() else { return 0 };
        let mut state = self.state_mut();
        let mut bytes = data.to_vec();
        let range = va..va.saturating_add(data.len() as u64);
        for (a, _) in state.patches.range(range.clone()).chain(state.marks.range(range.clone())) {
            bytes[(a - va) as usize] = INT3;
        }
        let mut done = 0;
        while done < bytes.len() {
            let at = va + done as u64;
            let Some(m) = query(h, at).filter(|m| m.State == MEM_COMMIT) else { break };
            let n = (bytes.len() - done).min((m.BaseAddress as u64 + m.RegionSize as u64 - at) as usize);
            if !force_write(h, at, &bytes[done..done + n], &m) {
                break;
            }
            done += n;
        }
        let State { patches, marks, .. } = &mut *state;
        for (a, orig) in patches.range_mut(range.clone()).chain(marks.range_mut(range)) {
            let i = (a - va) as usize;
            if i < done {
                *orig = data[i];
            }
        }
        done
    }

    /// Put an `int3` at `va`.
    pub fn patch(&self, va: u64) -> Result<(), &'static str> {
        let h = self.handle().ok_or("The program is not running")?;
        let mut state = self.state_mut();
        if state.patches.contains_key(&va) {
            return Ok(());
        }
        let m = query(h, va).filter(|m| m.State == MEM_COMMIT).ok_or("Nothing is mapped at this address")?;
        if state.own(m).Protect & EXECUTE == 0 {
            return Err("This address does not hold code");
        }
        if let Some(orig) = state.marks.remove(&va) {
            state.patches.insert(va, orig);
            return Ok(());
        }
        let mut orig = [0];
        if self.fetch(h, va, &mut orig, &state, true) == 0 || !force_write(h, va, &[INT3], &m) {
            return Err("The code at this address cannot be changed");
        }
        state.patches.insert(va, orig[0]);
        Ok(())
    }

    /// Put many `int3`s in place at once, which are sorted, as far as that goes without trouble: `patch` says
    /// what is wrong with the others. Those where the code does not `fit` are returned and left alone.
    pub fn patch_all(&self, places: &[u64], fits: impl Fn(u64, &[u8]) -> bool) -> Vec<u64> {
        let Some(h) = self.handle() else { return vec![] };
        let mut state = self.state_mut();
        let mut unfit = vec![];
        for on_page in places.chunk_by(|a, b| a & !(PAGE - 1) == b & !(PAGE - 1)) {
            let page = on_page[0] & !(PAGE - 1);
            if !query(h, page).is_some_and(|m| m.State == MEM_COMMIT && state.own(m).Protect & EXECUTE != 0) {
                continue;
            }
            let mut code = [0; PAGE as usize + 16];
            let there = self.fetch(h, page, &mut code, &state, true);
            state.hide(page, &mut code[..there]);
            let mut new = vec![];
            for &at in on_page.iter().filter(|at| !state.patches.contains_key(at) && !state.marks.contains_key(at)) {
                match code[..there].get((at - page) as usize..) {
                    Some(code) if fits(at, code) => new.push((at, INT3)),
                    Some(_) => unfit.push(at),
                    None => {}
                }
            }
            for at in write_bytes(h, page, &new) {
                state.patches.insert(at, code[(at - page) as usize]);
            }
        }
        unfit
    }

    /// Take many out again, which are sorted. Where the program has put something else, that stays.
    pub fn unpatch_all(&self, places: &[u64]) {
        let mut state = self.state_mut();
        let old = places.iter().filter_map(|at| state.patches.remove(at).map(|b| (*at, b))).collect::<Vec<_>>();
        self.restore(&state, &old);
    }

    /// Write the program's own bytes back over what is still an `int3`.
    fn restore(&self, state: &State, old: &[(u64, u8)]) {
        let Some(h) = self.handle() else { return };
        for on_page in old.chunk_by(|a, b| a.0 & !(PAGE - 1) == b.0 & !(PAGE - 1)) {
            let page = on_page[0].0 & !(PAGE - 1);
            // Only as much as is needed, because most of the time it is one byte.
            let (first, last) = (on_page[0].0, on_page[on_page.len() - 1].0);
            let mut now = [0; PAGE as usize];
            let there = self.fetch(h, first, &mut now[..=(last - first) as usize], state, true);
            let ours: Vec<(u64, u8)> = on_page.iter().filter(|(at, _)| now[..there].get((at - first) as usize) == Some(&INT3)).copied().collect();
            write_bytes(h, page, &ours);
        }
    }

    /// Restore the original byte, unless the program has put something else there.
    pub fn unpatch(&self, va: u64) {
        let mut state = self.state_mut();
        let (Some(orig), Some(h)) = (state.patches.remove(&va), self.handle()) else { return };
        let mut now = [0];
        if self.fetch(h, va, &mut now, &state, true) == 1
            && now[0] == INT3
            && let Some(m) = query(h, va)
        {
            force_write(h, va, &[orig], &m);
        }
    }

    /// Put marks into one page of code that nobody writes to, where `fits` finds them right. It gets
    /// the code from there on. Returns where there is one now, among them those under a breakpoint.
    pub fn mark(&self, page: u64, places: &[u64], fits: impl Fn(u64, &[u8]) -> bool) -> Vec<u64> {
        let Some(h) = self.handle() else { return vec![] };
        let mut state = self.state_mut();
        let good = |m: &MEMORY_BASIC_INFORMATION| m.State == MEM_COMMIT && m.Protect & EXECUTE != 0 && m.Protect & (WRITE | PAGE_GUARD) == 0;
        let mut code = [0; PAGE as usize + 16];
        let there = match query(h, page).filter(|m| good(&state.own(*m))) {
            Some(_) if !state.gone => self.fetch(h, page, &mut code, &state, true),
            _ => 0,
        };
        let raw = code;
        state.hide(page, &mut code[..there]);
        let mut put = vec![];
        let mut new = vec![];
        for &at in places {
            let i = (at - page) as usize;
            if state.patches.contains_key(&at) || state.marks.contains_key(&at) {
                put.push(at);
            } else if i < there && raw[i] != INT3 && fits(at, &code[i..]) {
                new.push(at);
            }
        }
        let bytes: Vec<(u64, u8)> = new.iter().map(|&at| (at, INT3)).collect();
        for at in write_bytes(h, page, &bytes) {
            state.marks.insert(at, code[(at - page) as usize]);
            put.push(at);
        }
        put
    }

    /// Take marks out again, which are sorted. Where the program has written something else since,
    /// that stays.
    pub fn unmark(&self, places: &[u64]) {
        let mut state = self.state_mut();
        let old = places.iter().filter_map(|at| state.marks.remove(at).map(|b| (*at, b))).collect::<Vec<_>>();
        self.restore(&state, &old);
    }

    pub fn marked(&self, va: u64) -> bool {
        self.state().marks.contains_key(&va)
    }

    /// A breakpoint goes where a mark is still waiting, which takes over its `int3`.
    pub fn leave_mark(&self, va: u64) {
        let mut state = self.state_mut();
        if let Some(orig) = state.patches.remove(&va) {
            state.marks.insert(va, orig);
        }
    }

    /// Give pages another protection and return the old one, which `query` keeps answering with.
    /// `None` if they do not all have the same, are covered already or cannot be changed.
    pub fn cover(&self, pages: Range<u64>, protect: u32) -> Option<u32> {
        let h = self.handle()?;
        let mut state = self.state_mut();
        let whole = pages.start < pages.end && (pages.start | pages.end) & (PAGE - 1) == 0;
        let m = query(h, pages.start).filter(|m| whole && m.State == MEM_COMMIT && m.Protect & PAGE_GUARD == 0 && m.BaseAddress as u64 + m.RegionSize as u64 >= pages.end)?;
        if state.covers.range(..pages.end).next_back().is_some_and(|(_, c)| c.end > pages.start) || !set_protection(h, &pages, protect) {
            return None;
        }
        state.covers.insert(pages.start, Cover { end: pages.end, old: m.Protect, now: protect });
        Some(m.Protect)
    }

    /// Give the covered pages in here their own protection back.
    pub fn uncover(&self, pages: Range<u64>) {
        let Some(h) = self.handle() else { return };
        let mut state = self.state_mut();
        let first = state.covers.range(..=pages.start).next_back().filter(|(_, c)| c.end > pages.start).map_or(pages.start, |c| *c.0);
        let all: Vec<u64> = state.covers.range(first..pages.end.max(first)).map(|c| *c.0).collect();
        for start in all {
            let Some(c) = state.covers.remove(&start) else { continue };
            // The program may have changed some of them itself, and that holds.
            let mut at = start;
            while at < c.end
                && let Some(m) = query(h, at)
            {
                let end = c.end.min(m.BaseAddress as u64 + m.RegionSize as u64);
                if m.State == MEM_COMMIT && m.Protect == c.now {
                    set_protection(h, &(at..end), c.old);
                }
                at = end;
            }
            let end = state.opened.entry(start).or_default();
            *end = c.end.max(*end);
        }
    }

    /// Whether the page at `va` is covered, and the program has not changed that.
    pub fn covers(&self, va: u64) -> bool {
        let state = self.state();
        state.cover_at(va).is_some_and(|c| self.handle().and_then(|h| query(h, va)).is_some_and(|m| m.Protect == c.now))
    }

    /// Whether a page fault (`how` as Windows tells it: 0 reading, 1 writing, 8 executing) comes from
    /// a cover that is gone, so that the instruction only has to be tried again.
    pub fn outdated(&self, va: u64, how: u64) -> bool {
        let state = self.state();
        if state.opened.range(..=va).next_back().is_none_or(|(_, end)| *end <= va) {
            return false;
        }
        let needs = match how {
            0 => READ,
            1 => WRITE,
            _ => EXECUTE,
        };
        self.handle().and_then(|h| query(h, va)).is_some_and(|m| m.State == MEM_COMMIT && m.Protect & needs != 0 && m.Protect & PAGE_GUARD == 0)
    }

    pub fn patched(&self, va: u64) -> bool {
        self.state().patches.contains_key(&va)
    }

    /// Addresses of all `int3`s in place.
    pub fn placed(&self) -> Vec<u64> {
        self.state().patches.keys().copied().collect()
    }

    /// Forget breakpoints and covers in memory that is gone.
    pub fn forget(&self, range: Range<u64>) {
        let mut state = self.state_mut();
        state.patches.retain(|a, _| !range.contains(a));
        state.marks.retain(|a, _| !range.contains(a));
        state.covers.retain(|a, _| !range.contains(a));
        state.opened.retain(|a, _| !range.contains(a));
    }

    /// Put back breakpoints that the program has overwritten, such as by unpacking code over them, as long as
    /// one still `belongs` there with the code that is there now. The others are gone, and returned.
    /// Goes page by page, because there can be tens of thousands.
    pub fn mend(&self, belongs: impl Fn(u64, &[u8]) -> bool) -> Vec<u64> {
        let Some(h) = self.handle() else { return vec![] };
        let mut gone = vec![];
        let mut state = self.state_mut();
        let mut from = 0;
        while let Some((&first, _)) = state.patches.range(from..).next() {
            let page = first & !(PAGE - 1);
            let mut now = [0; PAGE as usize + 16];
            let there = self.fetch(h, page, &mut now, &state, true);
            let changed: Vec<u64> = state.patches.range(page..=page | (PAGE - 1)).map(|p| *p.0).filter(|a| now[(a - page) as usize] != INT3).collect();
            for a in changed {
                let at = (a - page) as usize;
                if at < there && belongs(a, &now[at..there]) && query(h, a).is_some_and(|m| force_write(h, a, &[INT3], &m)) {
                    state.patches.insert(a, now[at]);
                } else {
                    state.patches.remove(&a);
                    gone.push(a);
                }
            }
            let Some(next) = page.checked_add(PAGE) else { break };
            from = next;
        }
        gone
    }

    /// What is really there, breakpoints included.
    pub fn raw_byte(&self, va: u64) -> Option<u8> {
        let mut b = [0];
        self.handle().filter(|&h| self.fetch(h, va, &mut b, &self.state(), true) == 1).map(|_| b[0])
    }

    /// The memory around `va`, with the protection the program has given it.
    pub fn query(&self, va: u64) -> Option<MEMORY_BASIC_INFORMATION> {
        query(self.handle()?, va).map(|m| self.state().own(m))
    }

    /// The same, but going on past the borders of covers: what Windows would say if there were none.
    pub fn region(&self, va: u64) -> Option<MEMORY_BASIC_INFORMATION> {
        let (h, state) = (self.handle()?, self.state());
        let mut whole: Option<MEMORY_BASIC_INFORMATION> = None;
        let mut at = va;
        while let Some(mut m) = query(h, at) {
            let end = m.BaseAddress as u64 + m.RegionSize as u64;
            while (m.BaseAddress as u64) < end {
                m.RegionSize = (end - m.BaseAddress as u64) as usize;
                let part = state.own(m);
                match &mut whole {
                    None => whole = Some(part),
                    Some(w) if (w.AllocationBase, w.State, w.Protect, w.Type) == (part.AllocationBase, part.State, part.Protect, part.Type) => w.RegionSize += part.RegionSize,
                    done => return *done,
                }
                m.BaseAddress = (part.BaseAddress as u64 + part.RegionSize as u64) as _;
            }
            at = end;
        }
        whole
    }

    pub fn u16(&self, va: u64) -> Option<u16> {
        self.array(va).map(u16::from_le_bytes)
    }
    pub fn u32(&self, va: u64) -> Option<u32> {
        self.array(va).map(u32::from_le_bytes)
    }
    pub fn u64(&self, va: u64) -> Option<u64> {
        self.array(va).map(u64::from_le_bytes)
    }
    pub fn array<const N: usize>(&self, va: u64) -> Option<[u8; N]> {
        let mut b = [0; N];
        (self.read(va, &mut b) == N).then_some(b)
    }
    /// A pointer of the program's own size.
    pub fn pointer(&self, va: u64, size: usize) -> Option<u64> {
        if size == 8 { self.u64(va) } else { self.u32(va).map(u64::from) }
    }
    /// Up to `max` bytes before the terminator.
    pub fn c_string(&self, va: u64, max: usize) -> String {
        let mut b = vec![0; max];
        let n = self.read(va, &mut b);
        let n = b[..n].iter().position(|&c| c == 0).unwrap_or(n);
        String::from_utf8_lossy(&b[..n]).into_owned()
    }
}

impl State {
    /// Put the program's own bytes over our `int3`s in what was read at `va`.
    fn hide(&self, va: u64, bytes: &mut [u8]) {
        let range = va..va.saturating_add(bytes.len() as u64);
        for (a, orig) in self.patches.range(range.clone()).chain(self.marks.range(range)) {
            let b = &mut bytes[(a - va) as usize];
            // Anything else means the program has overwritten the breakpoint since.
            if *b == INT3 {
                *b = *orig;
            }
        }
    }

    /// The cover over `va`.
    fn cover_at(&self, va: u64) -> Option<&Cover> {
        self.covers.range(..=va).next_back().map(|c| c.1).filter(|c| va < c.end)
    }

    /// What Windows says about memory from `m.BaseAddress` on, as if nothing was covered. It ends
    /// where a cover begins or ends.
    fn own(&self, mut m: MEMORY_BASIC_INFORMATION) -> MEMORY_BASIC_INFORMATION {
        let start = m.BaseAddress as u64;
        let mut end = start + m.RegionSize as u64;
        if let Some(c) = self.cover_at(start) {
            end = end.min(c.end);
            // Unless the program has changed it since.
            if m.Protect == c.now {
                m.Protect = c.old;
            }
        }
        if let Some((next, _)) = self.covers.range(start + 1..end.max(start + 1)).next() {
            end = *next;
        }
        m.RegionSize = (end - start) as usize;
        m
    }
}

trait Pages {
    fn chunk_by_mut_page(&mut self, va: u64) -> impl Iterator<Item = (u64, &mut [u8])>;
}

impl Pages for [u8] {
    fn chunk_by_mut_page(&mut self, va: u64) -> impl Iterator<Item = (u64, &mut [u8])> {
        let head = self.len().min((0x1000 - (va & 0xFFF)) as usize);
        let (first, rest) = self.split_at_mut(head);
        let next = va + head as u64;
        std::iter::once((va, first)).chain(rest.chunks_mut(0x1000).enumerate().map(move |(i, c)| (next + i as u64 * 0x1000, c)))
    }
}

/// Read pages of one protection by giving them the one named `open` for a moment. Only while the
/// program stands still, and by one reader at a time.
fn read_opened(h: HANDLE, va: u64, out: &mut [u8], open: u32) -> bool {
    let mut old = 0;
    unsafe {
        if VirtualProtectEx(h, va as _, out.len(), open, &mut old) == 0 {
            return false;
        }
        let ok = raw_read(h, va, out);
        VirtualProtectEx(h, va as _, out.len(), old, &mut old);
        ok
    }
}

/// Without telling control flow guard, which would take every address in there for a function.
fn set_protection(h: HANDLE, pages: &Range<u64>, protect: u32) -> bool {
    let quiet = if protect & EXECUTE != 0 { PAGE_TARGETS_NO_UPDATE } else { 0 };
    let mut old = 0;
    unsafe { VirtualProtectEx(h, pages.start as _, (pages.end - pages.start) as usize, protect | quiet, &mut old) != 0 }
}

fn raw_read(h: HANDLE, va: u64, out: &mut [u8]) -> bool {
    let mut n = 0;
    unsafe { ReadProcessMemory(h, va as _, out.as_mut_ptr() as _, out.len(), &mut n) != 0 && n == out.len() }
}

pub fn query(h: HANDLE, va: u64) -> Option<MEMORY_BASIC_INFORMATION> {
    let mut m = MEMORY_BASIC_INFORMATION::default();
    let n = unsafe { VirtualQueryEx(h, va as _, &mut m, size_of::<MEMORY_BASIC_INFORMATION>()) };
    (n != 0 && m.RegionSize != 0).then_some(m)
}

/// Write single bytes of one page, each by itself, so that nothing between them is touched. Returns
/// where that worked.
fn write_bytes(h: HANDLE, page: u64, bytes: &[(u64, u8)]) -> Vec<u64> {
    let Some(m) = query(h, page).filter(|_| !bytes.is_empty()) else { return vec![] };
    let quiet = PAGE_TARGETS_NO_UPDATE | if m.Type == MEM_PRIVATE { PAGE_EXECUTE_READWRITE } else { PAGE_EXECUTE_WRITECOPY };
    // Memory that is shared must stay so, which it would not as a copy.
    let direct = m.Protect & (PAGE_READWRITE | PAGE_EXECUTE_READWRITE) != 0 && m.Protect & PAGE_GUARD == 0;
    unsafe {
        let mut old = 0;
        if !direct && VirtualProtectEx(h, page as _, PAGE as usize, quiet, &mut old) == 0 {
            return vec![];
        }
        let done = bytes.iter().filter(|(at, b)| WriteProcessMemory(h, *at as _, b as *const u8 as _, 1, std::ptr::null_mut()) != 0).map(|b| b.0).collect();
        if !direct {
            let back = old | if old & EXECUTE != 0 { PAGE_TARGETS_NO_UPDATE } else { 0 };
            VirtualProtectEx(h, page as _, PAGE as usize, back, &mut old);
        }
        FlushInstructionCache(h, page as _, PAGE as usize);
        done
    }
}

/// Write inside the one region `m`, which may be read-only.
fn force_write(h: HANDLE, va: u64, data: &[u8], m: &MEMORY_BASIC_INFORMATION) -> bool {
    let at = va as *const c_void;
    let mut n = 0;
    unsafe {
        let writable = PAGE_READWRITE | PAGE_EXECUTE_READWRITE;
        let direct = m.Protect & writable != 0 && m.Protect & PAGE_GUARD == 0;
        let mut old = 0;
        // Copy-on-write, so that no other program sharing the file sees the change.
        let open = if m.Type == MEM_PRIVATE { PAGE_EXECUTE_READWRITE } else { PAGE_EXECUTE_WRITECOPY };
        if !direct && VirtualProtectEx(h, at, data.len(), open, &mut old) == 0 && VirtualProtectEx(h, at, data.len(), PAGE_READWRITE, &mut old) == 0 {
            return false;
        }
        let ok = WriteProcessMemory(h, at, data.as_ptr() as _, data.len(), &mut n) != 0 && n == data.len();
        if !direct {
            VirtualProtectEx(h, at, data.len(), old, &mut old);
        }
        FlushInstructionCache(h, at, data.len());
        ok
    }
}
