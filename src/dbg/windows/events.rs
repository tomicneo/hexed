//! What each debug event does.
use super::{
    cpu::{Part, TRAP},
    engine::{Engine, GO, LINE, Next, PASS},
    exception::{self, BREAKPOINT, BREAKPOINT_32, SINGLE_STEP, SINGLE_STEP_32, THREAD_NAME},
    points::Point,
    record::registers,
    run::{Goal, Kind},
    sys::{self, Owned},
};
use crate::{
    dbg::{Memory, Module, Place, Reason, Status, Then, Trigger, What, recording::Ended},
    re::image,
};
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::*,
    Globalization::{CP_ACP, MultiByteToWideChar},
    System::{Diagnostics::Debug::*, ProcessStatus::K32GetMappedFileNameW},
};

impl Engine {
    /// Answer the pending event, which lets every thread run that we do not hold.
    pub fn answer(&mut self, status: NTSTATUS) {
        let Some(tid) = self.pending else { return };
        if status == DBG_EXCEPTION_NOT_HANDLED {
            self.throws();
        }
        if status != DBG_REPLY_LATER && let Some(t) = self.thread(tid) {
            // If they are not at hand, a window has been opened for it, which ends with news.
            t.told = t.live.as_ref().map_or([0; 18], |c| registers(c));
        }
        self.pending = None;
        self.pending_exception = false;
        self.passes = false;
        let (busy, closing) = (self.window.as_ref().map(|w| w.thread), self.closing());
        let held: Vec<u32> = self.threads.iter().filter(|t| t.held && !closing && Some(t.id) != busy).map(|t| t.id).collect();
        for id in held {
            self.freeze(id);
        }
        let running: Vec<u32> = self.threads.iter().filter(|t| !t.frozen).map(|t| t.id).collect();
        for id in running {
            self.save(id);
            if let Some(t) = self.thread(id) {
                t.live = None;
            }
        }
        unsafe { ContinueDebugEvent(self.view.pid, tid, status) };
    }

    /// The pending exception goes to the program.
    pub fn throws(&mut self) {
        let Some(tid) = self.pending else { return };
        let (ip, leaving) = (self.cpu(tid).map(|c| c.ip()), self.leaving);
        if let Some(t) = self.thread(tid).filter(|t| t.threw.is_none()) {
            t.threw = ip;
            t.thrown += leaving as u32;
            // Its registers were taken down when it was thrown, which can be before ours were cleared.
            if leaving && t.thrown == 1 && !self.unsure.contains(&tid) {
                self.unsure.push(tid);
            }
        }
    }

    pub fn event(&mut self, e: &DEBUG_EVENT) {
        let tid = e.dwThreadId;
        if let Some(t) = self.thread(tid) {
            t.threw = None;
        }
        self.pending = Some(tid);
        self.event_came = Instant::now();
        // Every arm reads the member that belongs to its code.
        let next = unsafe {
            match e.dwDebugEventCode {
                CREATE_PROCESS_DEBUG_EVENT => {
                    let i = &e.u.CreateProcessInfo;
                    let file = Owned::new(i.hFile);
                    self.main = tid;
                    self.view.thread = tid;
                    self.add_thread(tid, i.hThread, i.lpThreadLocalBase as u64, i.lpStartAddress.map_or(0, |f| f as usize as u64));
                    self.add_module(i.lpBaseOfImage as u64, file.as_ref());
                    if self.launched.as_ref().is_some_and(|l| l.hide) {
                        self.mark_debugged(false);
                    }
                    GO
                }
                CREATE_THREAD_DEBUG_EVENT => {
                    let i = &e.u.CreateThread;
                    let start = i.lpStartAddress.map_or(0, |f| f as usize as u64);
                    self.add_thread(tid, i.hThread, i.lpThreadLocalBase as u64, start);
                    if self.thread(tid).is_some_and(|t| t.helper) || !self.watching() { GO } else { self.thread_began(tid, start) }
                }
                EXIT_THREAD_DEBUG_EVENT => {
                    if let Some(start) = self.thread(tid).filter(|t| !t.helper).map(|t| t.start) {
                        self.tell(tid, start, What::Thread { began: false, start });
                    }
                    self.remove_thread(tid);
                    GO
                }
                EXIT_PROCESS_DEBUG_EVENT => {
                    let code = e.u.ExitProcess.dwExitCode;
                    self.answer(DBG_CONTINUE);
                    return self.finish(Status::Exited(code));
                }
                LOAD_DLL_DEBUG_EVENT => {
                    let i = &e.u.LoadDll;
                    let file = Owned::new(i.hFile);
                    self.add_module(i.lpBaseOfDll as u64, file.as_ref());
                    self.module_came(tid, i.lpBaseOfDll as u64)
                }
                UNLOAD_DLL_DEBUG_EVENT => {
                    self.remove_module(e.u.UnloadDll.lpBaseOfDll as u64);
                    GO
                }
                OUTPUT_DEBUG_STRING_EVENT => {
                    let i = &e.u.DebugString;
                    let text = self.debug_string(i.lpDebugStringData as u64, i.fUnicode != 0, i.nDebugStringLength as usize);
                    self.program_said(tid, text)
                }
                EXCEPTION_DEBUG_EVENT if self.ending => PASS,
                EXCEPTION_DEBUG_EVENT => {
                    self.pending_exception = true;
                    let i = &e.u.Exception;
                    self.exception(tid, &i.ExceptionRecord, i.dwFirstChance != 0)
                }
                _ => GO,
            }
        };
        match next {
            Next::Go(status) => self.resume(status),
            Next::Later => self.answer(DBG_REPLY_LATER),
            Next::Halt(..) if self.ending || self.leaving => self.answer(DBG_CONTINUE),
            Next::Halt(reason, tid) => self.halt(reason, tid),
        }
        // Whoever was held for a tap runs again.
        if self.window.is_none() && !self.still && !self.over && !self.closing() {
            self.govern();
        }
    }

    // ---- rows of the breakpoints list for events

    /// Whether what happens is news. The threads and modules that are there when hexed comes are not.
    fn watching(&self) -> bool {
        self.launched.is_some() || self.view.stop > 0
    }

    /// What the user wants done about an event, by the row that says the most about it: a place says more
    /// than an exception's code, that more than a text to look for, and a later row more than an earlier.
    fn row_for(&mut self, tid: u32, event: Trigger, at: u64, text: &str) -> Option<(u32, Then)> {
        let lower = text.to_lowercase();
        let meant = |p: &&Point| {
            let kind = matches!((p.spec.trigger, event), (Trigger::Throw(0), Trigger::Throw(_))) || p.spec.trigger == event;
            // What Windows loads before the program begins is of interest only by name.
            let early = event == Trigger::Load && self.booting && p.spec.filter.trim().is_empty();
            p.spec.enabled && kind && !early && (p.spec.place == Place::Anywhere || p.address == Some(at)) && lower.contains(&p.spec.filter.trim().to_lowercase())
        };
        let weight = |p: &Point| (p.spec.place != Place::Anywhere, !matches!(p.spec.trigger, Trigger::Throw(0)), !p.spec.filter.trim().is_empty());
        let mut rows: Vec<_> = self.points.iter().filter(meant).map(|p| (weight(p), p.id)).collect();
        rows.sort();
        self.said = Some(text.into());
        let found = rows.into_iter().rev().find_map(|(_, id)| self.applies(id, tid).map(|then| (id, then)));
        if let Some((id, then)) = found {
            if then == Then::Log && self.points.iter().any(|p| p.id == id && p.template().is_some()) {
                self.write_log(id, tid);
            }
            self.spent(id);
        }
        self.said = None;
        found
    }

    /// Tell of an event and do about it what the user wants.
    fn happened(&mut self, tid: u32, event: Trigger, at: u64, text: &str, what: Option<What>) -> Next {
        let row = self.row_for(tid, event, at, text);
        if let Some(what) = what.filter(|_| !matches!(row, Some((_, Then::Pass)))) {
            self.tell(tid, at, what);
        }
        match row {
            Some((id, Then::Stop)) => Next::Halt(Reason::Breakpoint(id), tid),
            _ => GO,
        }
    }

    fn thread_began(&mut self, tid: u32, start: u64) -> Next {
        let place = self.locate(start);
        self.happened(tid, Trigger::Thread, start, &place, Some(What::Thread { began: true, start }))
    }

    fn module_came(&mut self, tid: u32, base: u64) -> Next {
        let Some(name) = self.view.modules.iter().find(|m| m.base == base).map(|m| m.name.clone()) else { return GO };
        // That it has loaded is told already.
        if self.watching() { self.happened(tid, Trigger::Load, base, &name, None) } else { GO }
    }

    fn program_said(&mut self, tid: u32, text: String) -> Next {
        self.happened(tid, Trigger::Say, 0, &text, Some(What::Said(text.clone())))
    }

    pub fn exception(&mut self, tid: u32, r: &EXCEPTION_RECORD, first: bool) -> Next {
        let leads = self.leaving && self.temps.iter().any(|t| t.thread != Some(tid));
        if leads || self.window.as_ref().is_some_and(|w| w.thread != tid) {
            // It waits until the one instruction under way is done, or somebody else is in its handler.
            self.freeze(tid);
            return Next::Later;
        }
        let code = r.ExceptionCode as u32;
        let at = r.ExceptionAddress as u64;
        let sent = self.thread(tid).and_then(|t| t.sent.take());
        // Sent to right behind the breakpoint it still is where that has its say.
        let stayed = sent == Some(at + 1) && self.shared.remote.patched(at);
        let late = sent.is_some() && !stayed && self.cpu(tid).map(|c| c.ip()) == sent;
        match code {
            BREAKPOINT | BREAKPOINT_32 if first && late => GO,
            BREAKPOINT | BREAKPOINT_32 if first => self.breakpoint(tid, at, code),
            SINGLE_STEP | SINGLE_STEP_32 if first => match self.single_step(tid) {
                Some(next) => next,
                None => self.other_exception(tid, r, first),
            },
            _ => {
                if let Some(next) = self.pages_fault(tid, r) {
                    return next;
                }
                let [how, address] = [0, 1].map(|i| r.ExceptionInformation[i] as u64);
                if first && r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION && self.shared.remote.outdated(address, how) {
                    return GO;
                }
                self.forget_step();
                if self.window.is_some() {
                    self.close_window();
                }
                self.clear_trap(tid);
                if self.recorder.is_some() && matches!(self.goal, Goal::Into { thread, begun: true, .. } if thread == tid) {
                    self.goal = Goal::Run;
                    // It goes on in a handler, where no step follows it.
                    self.within = None;
                }
                let next = self.other_exception(tid, r, first);
                if self.goal == Goal::Run && !matches!(next, Next::Halt(..)) && self.recorder.as_ref().is_some_and(|r| r.thread == tid) {
                    self.record_end(Ended::Exception(code));
                }
                self.step_on(tid, at, next)
            }
        }
    }

    /// If the very instruction at `at` that a step is about has thrown, and the program goes on with that, so
    /// does the step. What a function throws that it runs over is the business of that function.
    fn step_on(&mut self, tid: u32, at: u64, next: Next) -> Next {
        // A recording takes care of its own steps.
        if let Next::Go(status) = next
            && self.recorder.as_ref().is_none_or(|r| r.thread != tid)
            && self.steps_at(tid, at)
            && !self.closing()
        {
            self.goal = self.into_handler(Goal::Into { thread: tid, begun: false, from: None }, status);
        }
        next
    }

    fn steps_at(&mut self, tid: u32, at: u64) -> bool {
        match self.goal {
            Goal::Into { thread, begun, .. } => thread == tid && begun,
            Goal::Until { thread, step: true } if thread == Some(tid) => {
                if self.within.as_ref().is_some_and(|w| w.covers(at)) {
                    return true;
                }
                let (Some(i), Some(cpu)) = (self.instruction(at), self.cpu(tid)) else { return false };
                // A deeper call of the same function has a lower stack pointer.
                let ends: Vec<u64> = self.temps.iter().filter(|t| (t.kind, t.thread, t.at) == (Kind::Goal, Some(tid), i.next_ip())).map(|t| t.least_sp).collect();
                ends.into_iter().any(|least_sp| self.is_back(tid, cpu.sp(), least_sp))
            }
            _ => false,
        }
    }

    pub fn breakpoint(&mut self, tid: u32, at: u64, code: u32) -> Next {
        if self.shared.remote.patched(at) {
            self.edit(tid, |c| {
                c.set_ip(at);
                Some(Part::Control)
            });
            return self.arrived(tid, at);
        }
        let marked = self.shared.remote.marked(at);
        if marked || self.placed.contains(&at) && self.shared.remote.raw_byte(at).is_some_and(|b| b != 0xCC) {
            self.met(at);
            // A mark, or hit just before we removed it: run what is there now.
            self.edit(tid, |c| {
                c.set_ip(at);
                Some(Part::Control)
            });
            // A debug register there had its say before the `int3` could.
            if let Some(t) = self.thread(tid) {
                t.passed = Some(at);
            }
            return GO;
        }
        if self.thread(tid).is_some_and(|t| t.helper) {
            self.booting = false;
            // It is on its way out; show the program's own threads instead.
            return if self.view.stop == 0 { Next::Halt(Reason::Ready, self.main) } else { GO };
        }
        if self.booting && self.launched.is_some() {
            // A 32-bit program gets one from the 64-bit loader first.
            if self.wow() && code == BREAKPOINT {
                return GO;
            }
            return self.booted(tid);
        }
        if self.leaving {
            return PASS;
        }
        if self.window.is_some() {
            self.close_window();
        }
        self.clear_trap(tid);
        let row = self.row_for(tid, Trigger::Throw(BREAKPOINT), at, &exception::name(BREAKPOINT));
        if !matches!(row, Some((_, Then::Pass))) {
            self.tell(tid, at, What::Stopped(Reason::Trap));
        }
        match row {
            Some((_, Then::Log | Then::Pass)) if !self.record_threw(tid, BREAKPOINT) => self.step_on(tid, at, PASS),
            Some((_, Then::Log | Then::Pass)) => {
                self.passes = true;
                Next::Halt(Reason::Trap, tid)
            }
            _ => Next::Halt(Reason::Trap, tid),
        }
    }

    pub fn other_exception(&mut self, tid: u32, r: &EXCEPTION_RECORD, first: bool) -> Next {
        let code = r.ExceptionCode as u32;
        let remote = self.shared.remote.clone();
        if code == THREAD_NAME && first && r.NumberParameters >= 3 {
            let [kind, text, id] = [0, 1, 2].map(|i| r.ExceptionInformation[i] as u64);
            if kind as u32 == 0x1000 {
                let id = if id as u32 == u32::MAX { tid } else { id as u32 };
                let name = remote.c_string(text, 256);
                if let Some(t) = self.thread(id) {
                    t.name = name;
                } else if self.names.len() < 1000 {
                    self.names.push((id, name));
                }
                self.show_threads();
            }
            return GO;
        }
        let name = exception::name(code);
        let place = self.locate(r.ExceptionAddress as u64);
        let detail = exception::detail(r, place.clone(), &remote, self.pointer());
        // Both kinds of page fault say which address they were about.
        let address = (matches!(r.ExceptionCode, EXCEPTION_ACCESS_VIOLATION | EXCEPTION_IN_PAGE_ERROR) && r.NumberParameters >= 2).then(|| r.ExceptionInformation[1] as u64);
        // One that nobody has handled stops whatever the rows say.
        let row = if first && !self.leaving { self.row_for(tid, Trigger::Throw(code), r.ExceptionAddress as u64, &format!("{name}: {detail}")) } else { None };
        let row = row.map(|r| r.1);
        if row != Some(Then::Pass) {
            self.tell(tid, r.ExceptionAddress as u64, What::Threw { code, name: name.clone(), detail: detail.clone(), first_chance: first, address });
        }
        let quiet = matches!(row, Some(Then::Log | Then::Pass));
        let routine = first && exception::routine(code);
        // Behind one that recorded code throws, a handler takes over that no step leads to.
        if self.leaving || (quiet || routine && row.is_none()) && !self.record_threw(tid, code) {
            return PASS;
        }
        self.passes = routine || quiet;
        Next::Halt(Reason::Exception { code, name, detail, first_chance: first }, tid)
    }

    /// Stop asking for a trap. One that is already on its way is ignored later.
    pub fn clear_trap(&mut self, tid: u32) {
        if !self.thread(tid).is_some_and(|t| std::mem::take(&mut t.trap)) {
            return;
        }
        self.edit(tid, |c| {
            c.set_flags(c.flags() & !TRAP);
            Some(Part::Control)
        });
        if let Some(t) = self.thread(tid) {
            t.stray = true;
        }
    }

    // ---- modules

    pub fn add_module(&mut self, base: u64, file: Option<&Owned>) {
        let remote = &self.shared.remote;
        let path = file.and_then(|f| sys::file_path(f.0)).or_else(|| {
            let mut buf = [0u16; 1024];
            let n = unsafe { K32GetMappedFileNameW(self.process, base as _, buf.as_mut_ptr(), buf.len() as u32) };
            (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]).into())
        });
        let path = path.unwrap_or_else(|| if self.view.modules.is_empty() { self.view.program.clone() } else { "unknown".into() });
        let pe = base + remote.u32(base + 0x3C).unwrap_or(0) as u64;
        let machine = remote.u16(pe + 4).unwrap_or(0);
        let size = remote.u32(pe + 24 + 56).unwrap_or(0x1000) as u64;
        let mut name = path.file_name().map_or_else(|| "unknown".into(), |n| n.to_string_lossy().into_owned());
        // A 32-bit program has two of some modules. The plain name belongs to its own kind.
        let foreign = self.wow() && machine == 0x8664;
        if foreign && !self.view.modules.is_empty() {
            name.push_str(" (64-bit)");
        }
        if name.eq_ignore_ascii_case("kernel32.dll") && self.booting && self.launched.as_ref().is_some_and(|l| l.hide) {
            // The heap is set up without debugging aids by now. The loader only tells us that it
            // is done if it believes in a debugger.
            self.mark_debugged(true);
        }
        self.exports.remove(&base);
        if name.eq_ignore_ascii_case("ntdll.dll") {
            let exports = self.exports(base);
            let at = |name| exports.find(name).map(|rva| base + rva as u64);
            (self.thread_start, self.dispatcher) = (at("RtlUserThreadStart"), at("KiUserExceptionDispatcher"));
        }
        if name.eq_ignore_ascii_case("wow64cpu.dll (64-bit)") {
            self.gateway = base..base + size;
        }
        let build = image::build(&|rva, out| self.shared.remote.read(base + rva, out));
        let m = Module { name, path, base, size, build };
        self.view.modules = self.view.modules.iter().filter(|x| x.base != base).chain([&m]).cloned().collect();
        self.unwinder.forget();
        self.know_module(&m);
        self.tell(self.pending.unwrap_or(self.main), base, What::Module { loaded: true });
        self.patch_module(&m);
        self.points_changed();
        self.learn_module(&m.name);
    }

    /// Give a module its place in the session's list, which only grows.
    fn know_module(&mut self, m: &Module) {
        let i = self.known.iter().position(|k| k == m).unwrap_or_else(|| {
            self.known.push(m.clone());
            self.shared.batch().modules = self.known.as_slice().into();
            self.known.len() - 1
        });
        if i < crate::dbg::Spot::BARE as usize {
            self.loaded.insert(m.base, i as u16);
        }
    }

    pub fn remove_module(&mut self, base: u64) {
        let Some(i) = self.view.modules.iter().position(|m| m.base == base) else { return };
        let m = self.view.modules[i].clone();
        self.view.modules = self.view.modules.iter().filter(|x| x.base != base).cloned().collect();
        self.shared.remote.forget(m.base..m.base + m.size);
        self.tell(self.pending.unwrap_or(self.main), base, What::Module { loaded: false });
        self.loaded.remove(&base);
        self.exports.remove(&base);
        self.functions.remove(&base);
        self.unwinder.forget();
        // Other code can be there next.
        self.temps.retain(|t| !(m.base..m.base + m.size).contains(&t.at));
        self.pages.unload(&(m.base..m.base + m.size));
        self.unlearn_module(&(m.base..m.base + m.size));
        self.points_changed();
    }

    pub fn locate(&self, va: u64) -> String {
        self.view.module_at(va).map_or_else(|| format!("{va:X}"), |m| format!("{}+{:X}", m.name, va - m.base))
    }

    /// What the program wrote, cut where it gets too long.
    pub fn debug_string(&self, va: u64, wide: bool, chars: usize) -> String {
        let mut b = vec![0; chars.min(LINE * 2) * (1 + wide as usize)];
        let n = self.shared.remote.read(va, &mut b);
        b.truncate(n);
        let text = if wide {
            let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
            String::from_utf16_lossy(&units)
        } else {
            b.truncate(b.iter().position(|c| *c == 0).unwrap_or(b.len()));
            String::from_utf8(b).unwrap_or_else(|e| {
                let b = e.into_bytes();
                let mut out = vec![0u16; b.len()];
                let n = unsafe { MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, out.as_mut_ptr(), out.len() as i32) };
                String::from_utf16_lossy(&out[..n.max(0) as usize])
            })
        };
        let mut text = text.trim_end().to_string();
        if text.len() > LINE {
            text.truncate((0..=LINE).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0));
            text.push('…');
        }
        text
    }
}
