//! The beginning and the end: launching, attaching, hiding, ending, letting go.
use super::{
    Target,
    cpu::{TOLD, TRAP},
    engine::{Engine, GO, Next, wait},
    points::Point,
    run::{Goal, Kind, Temp, loads_registers},
    sys::{self, Owned},
};
use crate::{
    dbg::{FirstStop, Launch, Memory, Reason, Status, recording::Ended},
    re::image::Arch,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation, ProcessWow64Information};
use windows_sys::Win32::{Foundation::*, System::{Diagnostics::Debug::*, Threading::*}};

/// Bits of `ContextFlags`: the kind of processor, and which registers are there.
const CONTEXT_AMD64: u32 = 0x10_0000;
#[allow(non_upper_case_globals, reason = "as Windows calls it")]
const CONTEXT_i386: u32 = 0x1_0000;
const CONTEXT_DEBUG: u32 = 0x10;

/// Letting go takes no longer than this, whatever the program does. Whoever drops the session waits longer.
const LETTING_GO: Duration = Duration::from_secs(3);
/// Unless a thread is known to have something of ours on its way, which would end the program afterwards. On a
/// computer with far too much to do, it can be seconds before that thread gets its turn.
const OWED: Duration = Duration::from_secs(8);
/// How long whoever drops the session waits for that. It must be longer, or our breakpoints stay behind.
pub const LONGEST: Duration = Duration::from_secs(12);

impl Engine {
    pub fn start(&mut self, target: Target) -> Result<(), String> {
        match target {
            Target::Launch(what) => self.launch(what)?,
            Target::Attach(pid) => self.attach(pid)?,
        }
        self.changed = self.launched.as_ref().is_some_and(|l| !l.patches.is_empty());
        for p in &mut self.points {
            p.compile(self.view.arch);
        }
        self.view.breakpoints = self.points.iter().map(Point::armed).collect();
        self.publish();
        Ok(())
    }

    pub fn launch(&mut self, what: Launch) -> Result<(), String> {
        if what.program.as_os_str().is_empty() {
            return Err("No program was chosen".into());
        }
        if !what.program.is_file() {
            return Err("The program was not found".into());
        }
        match sys::file_machine(&what.program) {
            Some(0xAA64) => return Err("It is a 64-bit ARM program".into()),
            Some(0x1C0..=0x1C4) => return Err("It is an ARM program".into()),
            Some(0x14C | 0x8664) => {}
            Some(_) => return Err("It is made for another kind of processor".into()),
            None => return Err("It is not a Windows program".into()),
        }
        let what = super::gates::hosted(what);
        let folder = what.folder.clone().or_else(|| what.program.parent().map(Into::into)).filter(|f| !f.as_os_str().is_empty()).map(sys::wide);
        let mut line = sys::wide(format!("\"{}\" {}", what.program.display(), what.arguments).trim_end());
        let start = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let console = if what.windowless { CREATE_NO_WINDOW } else { CREATE_NEW_CONSOLE };
        let mut info = PROCESS_INFORMATION::default();
        let ok = unsafe {
            CreateProcessW(
                sys::wide(&what.program).as_ptr(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                DEBUG_ONLY_THIS_PROCESS | console | CREATE_DEFAULT_ERROR_MODE,
                std::ptr::null(),
                folder.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
                &start,
                &mut info,
            )
        };
        if ok == 0 {
            return Err(sys::explain(sys::last_error()));
        }
        drop(Owned(info.hThread));
        self.view.pid = info.dwProcessId;
        self.open(Owned(info.hProcess));
        self.launched = Some(what);
        Ok(())
    }

    pub fn attach(&mut self, pid: u32) -> Result<(), String> {
        let open = || Owned::new(unsafe { OpenProcess(PROCESS_ALL_ACCESS, 0, pid) }).ok_or_else(sys::last_error);
        if pid == std::process::id() {
            return Err("hexed cannot debug itself".into());
        }
        // Kept until Windows has attached us, which opens the program once more.
        let mut _rights = None;
        let process = open()
            .or_else(|e| {
                if e != ERROR_ACCESS_DENIED {
                    return Err(e);
                }
                _rights = Some(sys::Privilege::debug());
                open()
            })
            .map_err(|e| if e == ERROR_INVALID_PARAMETER { "This program is not running any more".into() } else { sys::explain(e) })?;
        match sys::process_arch(process.0) {
            Arch::X64 | Arch::X86 => {}
            Arch::Arm64 => return Err("It is a 64-bit ARM program".into()),
            _ => return Err("It is an ARM program".into()),
        }
        let mut code = 0;
        if unsafe { GetExitCodeProcess(process.0, &mut code) } != 0 && code != STILL_ACTIVE as u32 {
            return Err("This program is not running any more".into());
        }
        let mut debugged = 0;
        if unsafe { CheckRemoteDebuggerPresent(process.0, &mut debugged) } != 0 && debugged != 0 {
            return Err("Another debugger is already attached".into());
        }
        if unsafe { DebugActiveProcess(pid) } == 0 {
            return Err(sys::explain(sys::last_error()));
        }
        // From here on it must survive whatever happens to us.
        unsafe { DebugSetProcessKillOnExit(0) };
        self.view.pid = pid;
        self.view.program = sys::process_path(process.0).unwrap_or_default();
        self.open(process);
        self.deadline = Some(Instant::now() + Duration::from_secs(3));
        Ok(())
    }

    pub fn open(&mut self, process: Owned) {
        self.process = process.0;
        self.view.arch = sys::process_arch(process.0);
        // Readers keep their own handle, which may outlive this session.
        let mut own = std::ptr::null_mut();
        unsafe {
            let me = GetCurrentProcess();
            DuplicateHandle(me, process.0, me, &mut own, 0, 0, DUPLICATE_SAME_ACCESS);
        }
        if let Some(own) = Owned::new(own) {
            self.shared.remote.open(own);
        }
        self._process = Some(process);
    }

    /// The loader is done with its own setup; nothing of the program has run yet.
    pub fn booted(&mut self, tid: u32) -> Next {
        self.booting = false;
        let what = self.launched.clone().unwrap_or_default();
        if what.hide {
            self.mark_debugged(false);
            // The gates for what it may ask come now.
            self.dirty = true;
        }
        if what.first_stop == FirstStop::Code {
            self.first_code();
        }
        match (what.first_stop, self.entry()) {
            (stop, _) if stop == FirstStop::Never || stop != FirstStop::Loader && self.starts_library() => {
                self.view.status = Status::Running;
                self.publish();
                GO
            }
            (FirstStop::Entry | FirstStop::Code | FirstStop::Main, Some(at)) => {
                let _ = self.plant(Temp { at, thread: None, least_sp: 0, kind: Kind::Entry });
                GO
            }
            _ => Next::Halt(Reason::Ready, tid),
        }
    }

    /// Entry point of the program, unless .NET starts it in its own way.
    pub fn entry(&self) -> Option<u64> {
        let remote = &self.shared.remote;
        let base = self.view.modules.first()?.base;
        let pe = base + remote.u32(base + 0x3C)? as u64;
        let rva = remote.u32(pe + 24 + 16).filter(|e| *e != 0)?;
        let directories = pe + 24 + if remote.u16(pe + 24)? == 0x20B { 112 } else { 96 };
        let net = remote.u32(directories + 14 * 8)?;
        (net == 0).then_some(base + rva as u64)
    }

    /// Addresses of the process environment block and its 32-bit twin.
    pub fn pebs(&self) -> (Option<u64>, Option<u64>) {
        let mut basic = PROCESS_BASIC_INFORMATION::default();
        let mut wow = 0usize;
        unsafe {
            NtQueryInformationProcess(self.process, ProcessBasicInformation, &raw mut basic as _, size_of_val(&basic) as u32, std::ptr::null_mut());
            NtQueryInformationProcess(self.process, ProcessWow64Information, &raw mut wow as _, size_of::<usize>() as u32, std::ptr::null_mut());
        }
        (Some(basic.PebBaseAddress as u64).filter(|p| *p != 0), Some(wow as u64).filter(|p| *p != 0))
    }

    /// Set or clear the marks that tell a program about its debugger.
    pub fn mark_debugged(&mut self, on: bool) {
        let remote = &self.shared.remote;
        let (wide, narrow) = self.pebs();
        // Offsets of NtGlobalFlag, ProcessHeap, and in the heap its signature, Flags and ForceFlags.
        for (peb, size, global, heap, signature, flags) in [(wide, 8, 0xBC, 0x30, 0x10, 0x70), (narrow, 4, 0x68, 0x18, 8, 0x40)] {
            let Some(peb) = peb else { continue };
            if on {
                // Only the loader that starts the program has to know.
                if (size == 4) == self.wow() {
                    remote.write(peb + 2, &[1]);
                }
                continue;
            }
            remote.write(peb + 2, &[0]);
            if let Some(f) = remote.u32(peb + global).filter(|f| f & 0x70 != 0) {
                remote.write(peb + global, &(f & !0x70).to_le_bytes());
            }
            const AIDS: u32 = 0x4000_0060;
            if let Some(heap) = remote.pointer(peb + heap, size).filter(|h| *h != 0)
                && remote.u32(heap + signature) == Some(0xFFEE_FFEE)
                && let (Some(f), Some(force)) = (remote.u32(heap + flags), remote.u32(heap + flags + 4))
                && (f | force) & AIDS != 0
            {
                remote.write(heap + flags, &(f & !AIDS).to_le_bytes());
                remote.write(heap + flags + 4, &0u32.to_le_bytes());
            }
        }
    }

    /// While stopped, the program can still be ended from outside.
    pub fn check_alive(&mut self) {
        let mut code = 0;
        if unsafe { GetExitCodeProcess(self.process, &mut code) } != 0 && code != STILL_ACTIVE as u32 {
            self.end();
        }
    }

    /// End the program and wait for its last event.
    pub fn end(&mut self) {
        self.ending = true;
        self.still = false;
        self.shared.remote.set_still(false);
        unsafe {
            DebugSetProcessKillOnExit(1);
            TerminateProcess(self.process, 1);
        }
        self.thaw_all();
        self.answer(DBG_CONTINUE);
        let until = Instant::now() + Duration::from_secs(3);
        while !self.over && Instant::now() < until {
            if let Some(e) = wait(50) {
                self.event(&e);
            }
        }
        if !self.over {
            self.finish(Status::Exited(1));
        }
    }

    /// An exception that nobody has handled goes back to the program, which is its end.
    ///
    /// Windows first collects an error report, which takes seconds and has nothing to do with the
    /// program: no code of it runs any more, and its exit code is that of the exception. So a program
    /// of ours is ended right away, unless it has told error reporting what to do in this case.
    /// Returns whether it was.
    pub fn unhandled(&mut self, code: u32) -> bool {
        let (offset, size) = if self.wow() { (0x230, 4) } else { (0x358, 8) };
        let (wide, narrow) = self.pebs();
        let registered = if self.wow() { narrow } else { wide }.and_then(|peb| self.shared.remote.pointer(peb + offset, size));
        if self.launched.is_none() || registered != Some(0) {
            self.remark("Windows collects an error report now. The program ends when that is done".into());
            return false;
        }
        self.ending = true;
        unsafe { TerminateProcess(self.process, code) };
        self.thaw_all();
        self.answer(DBG_CONTINUE);
        true
    }

    /// The session is dropped.
    pub fn let_go(&mut self) {
        if self.launched.is_some() {
            self.end();
        } else {
            self.detach();
            self.finish(Status::Detached);
        }
    }

    /// Take everything of ours out of the program and let it run on.
    pub fn detach(&mut self) {
        unsafe { DebugSetProcessKillOnExit(0) };
        // Let the one instruction under way finish, so that its trap does not hit the program.
        self.pausing = true;
        let begun = Instant::now();
        while self.window.is_some() && !self.still && !self.over && begun.elapsed() < Duration::from_secs(1) {
            if let Some(e) = wait(1) {
                self.event(&e);
            }
            self.check_window(true);
        }
        if self.over {
            return;
        }
        self.leaving = true;
        // Threads that begin from now on are not to be held: nobody would let them go again.
        self.pausing = false;
        self.window = None;
        self.goal = Goal::Run;
        // Threads whose exception handler is about to see our trap flag. None may get there while nobody
        // waits for it.
        self.freeze_all();
        self.within = None;
        self.record_end(Ended::Lost("The program was let go".into()));
        let mut marked: Vec<u32> = self.temps.iter().filter(|t| t.kind == Kind::Dispatch).filter_map(|t| t.thread).collect();
        self.temps.clear();
        self.threads.iter_mut().for_each(|t| t.held = false);
        self.lift_marks();
        self.taps.clear();
        self.dirty = true;
        self.sync();
        self.shared.remote.uncover(0..u64::MAX);
        if self.slots.iter().any(|s| s.is_some()) {
            self.slots = [None; 4];
            self.slots_version += 1;
        }
        // Whoever ran into one that we have not heard of yet has it marked in dr6, and so has a thread
        // that has done its single step.
        let all: Vec<(u32, u64)> = self.threads.iter().map(|t| (t.id, if t.trap || t.stray { TOLD } else { 0xF })).collect();
        self.due = all.into_iter().filter(|(id, told)| self.cpu(*id).is_some_and(|c| c.debug()[4] & told != 0)).map(|t| t.0).collect();
        self.give_debug_registers();
        let trapped: Vec<u32> = self.threads.iter().filter(|t| t.trap).map(|t| t.id).collect();
        for id in trapped {
            self.holding(id, |e| e.clear_trap(id));
        }
        let status = if self.pending_exception && matches!(self.view.status, Status::Stopped(Reason::Exception { .. })) { DBG_EXCEPTION_NOT_HANDLED } else { DBG_CONTINUE };
        self.still = false;
        self.shared.remote.set_still(false);
        if status == DBG_EXCEPTION_NOT_HANDLED {
            marked.extend(self.pending.filter(|id| self.thread(*id).is_some_and(|t| t.stray)));
        }
        for id in marked {
            self.lead_to_handler(id, status);
        }
        self.thaw_all();
        self.answer(status);
        // Threads that ran into something of ours just before it was removed still need our help.
        self.unsure = self.threads.iter().map(|t| t.id).collect();
        // Faults at pages that were covered can come from anywhere, so ask twice, with some time in
        // between. A program that is never quiet is asked all the same.
        const SOON: Duration = Duration::from_millis(5);
        let (mut asked, mut good, mut patience, mut apart) = (Instant::now(), 0, SOON, false);
        while !self.over && good < 2 && begun.elapsed() < if self.owing { OWED } else { LETTING_GO } {
            if let Some(e) = wait(5) {
                self.event(&e);
            }
            if asked.elapsed() >= patience {
                apart = !apart;
                // On a crowded computer a thread that is stopped again too soon never gets its turn.
                (good, patience) = if self.settled(apart) { (good + 1, SOON) } else { (0, (patience * 2).min(SOON * 32)) };
                asked = Instant::now();
            }
        }
        self.thaw_all();
        if !self.over {
            unsafe { DebugActiveProcessStop(self.view.pid) };
            self.threads.clear();
        }
    }

    /// Let a thread run alone until its exception comes in, answering the pending event, and clear our
    /// trap flag there. Nobody else could get past the breakpoint any more.
    pub fn lead_to_handler(&mut self, id: u32, status: NTSTATUS) {
        let Some(at) = self.dispatcher else { return };
        self.freeze_all();
        let _ = self.plant(Temp { at, thread: Some(id), least_sp: 0, kind: Kind::Dispatch });
        self.thaw(id);
        self.answer(status);
        // The program itself may have suspended it.
        let until = Instant::now() + Duration::from_millis(500);
        while !self.over && !self.temps.is_empty() && Instant::now() < until {
            if let Some(e) = wait(1) {
                self.event(&e);
            }
        }
        self.unplant(|_| true);
    }

    /// No thread is on its way to telling us about a breakpoint that is gone, or to an exception handler
    /// with registers from before. If some are, they go on `apart` from the others, which could keep them
    /// from the processor, or else all do, because they could wait for one of them.
    fn settled(&mut self, apart: bool) -> bool {
        // All at once: on a crowded computer each has to get its turn before it stands still. Those that
        // begin meanwhile are held too, or what they tell might never end.
        self.pausing = true;
        self.freeze_all();
        while !self.over && let Some(e) = wait(0) {
            self.event(&e);
        }
        self.pausing = false;
        // Whoever ran into an `int3` stands right behind it. At its place there is only the program's own
        // instruction by now, unless a debug register was there. One that is about to load registers can
        // have ours in them, where nobody sees them. One that is seen elsewhere has nothing to tell, and
        // need not be asked again.
        for id in std::mem::take(&mut self.unsure) {
            let Some((ip, native)) = self.cpu(id).map(|c| (c.ip(), c.native_ip())) else { continue };
            // An exception that comes after another was thrown with what is there now.
            let before = self.throws_at(id, ip) && self.thread(id).is_some_and(|t| t.thrown < 2);
            if self.placed.contains(&ip.wrapping_sub(1)) || self.watched.contains(&ip) || before || loads_registers(native) {
                self.unsure.push(id);
            } else {
                self.clean_stack(id);
            }
        }
        for id in self.threads.iter().filter(|t| t.early).map(|t| t.id).collect::<Vec<_>>() {
            self.clean_start(id);
        }
        self.due.retain(|id| self.threads.iter().any(|t| t.id == *id));
        let good = self.check_debug_registers();
        // The trap of its last step can be on its way although nothing else shows it: that is not in the debug
        // registers of a 32-bit thread, and one that never gets the processor is not seen to move either.
        let ids: Vec<u32> = self.threads.iter().filter(|t| t.late || t.stray).map(|t| t.id).collect();
        let late = ids.into_iter().filter(|id| self.thread(*id).is_some_and(|t| t.late) || self.cpu(*id).is_some_and(|c| c.throwing())).collect::<Vec<_>>();
        self.owing = !self.due.is_empty() || !late.is_empty();
        let open: Vec<u32> = self.unsure.iter().chain(&self.due).chain(&late).copied().collect();
        let settled = good && open.is_empty();
        if apart && !open.is_empty() {
            open.into_iter().for_each(|id| self.thaw(id));
        } else {
            self.thaw_all();
        }
        settled
    }

    /// Windows prepares a thread before it begins, and has the registers to begin with on its stack until
    /// then. If a step was made meanwhile, our trap flag is in those as well.
    fn clean_start(&mut self, id: u32) {
        let (Some(start), Some(cpu), Some(i)) = (self.thread_start, self.cpu(id), self.threads.iter().position(|t| t.id == id)) else { return };
        self.place_thread(i);
        // In the two kinds of `CONTEXT`: which registers it has, the place, the flags, and its size up to there.
        let (kind, has, ip, flags, size) = if self.wow() { (CONTEXT_i386, 0, 0xB8, 0xC0, 0xC4) } else { (CONTEXT_AMD64, 0x30, 0xF8, 0x44, 0x100) };
        let stack = self.threads[i].stacks[self.wow() as usize].clone();
        // The 32-bit stack pointer may not have been told yet where Windows has put them.
        let from = cpu.sp().min(stack.end.saturating_sub(0x4000)).max(stack.start) & !0xF;
        let mut b = vec![0; stack.end.saturating_sub(from) as usize];
        // The lower end may not be there yet.
        for (n, page) in b.chunks_mut(0x1000).enumerate() {
            self.shared.remote.read(from + n as u64 * 0x1000, page);
        }
        for at in (0..b.len().saturating_sub(size)).step_by(4) {
            let u32 = |n: usize| u32::from_le_bytes(b[at + n..at + n + 4].try_into().unwrap());
            let place = if self.wow() { u32(ip) as u64 } else { u32(ip) as u64 | (u32(ip + 4) as u64) << 32 };
            if place == start && u32(has) & 0xFF_0001 == kind | 1 && u32(flags) & TRAP != 0 {
                self.shared.remote.write(from + (at + flags) as u64, &(u32(flags) & !TRAP).to_le_bytes());
            }
        }
    }

    /// For an exception handler, and for functions that Windows calls in between, it writes the registers
    /// of a thread down on its stack and loads them again afterwards. Take our debug registers out of
    /// those.
    pub fn clean_stack(&mut self, id: u32) {
        let (Some(cpu), Some(i)) = (self.cpu(id), self.threads.iter().position(|t| t.id == id)) else { return };
        self.place_thread(i);
        let t = &self.threads[i];
        // Offsets in the two kinds of `CONTEXT`: which registers it has, and dr0.
        let (kind, has, debug, step) = if self.wow() { (CONTEXT_i386, 0, 4, 4) } else { (CONTEXT_AMD64, 0x30, 0x48, 16) };
        let size = self.pointer();
        let stack = &t.stacks[self.wow() as usize];
        let from = cpu.sp() & !0xF;
        if !stack.contains(&from) {
            return;
        }
        let mut b = vec![0; (stack.end - from) as usize];
        let n = self.shared.remote.read(from, &mut b);
        let u32 = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let register = |at: usize| if size == 8 { u32(at) as u64 | (u32(at + 4) as u64) << 32 } else { u32(at) as u64 };
        for at in (0..n.saturating_sub(0xD0)).step_by(step) {
            let there = u32(at + has);
            if there & (0xFF_0000 | CONTEXT_DEBUG) != kind | CONTEXT_DEBUG {
                continue;
            }
            let [d0, d1, d2, d3, _, d7] = std::array::from_fn(|i| register(at + debug + i * size));
            // Much on a stack looks a little like that. Whatever is switched on has to be ours.
            let on = |i: usize| d7 >> (2 * i) & 3 != 0;
            if d7 & 0xFF != 0 && [d0, d1, d2, d3].iter().enumerate().all(|(i, d)| if on(i) { self.watched.contains(d) } else { *d == 0 }) {
                self.shared.remote.write(from + (at + debug) as u64, &vec![0; 6 * size]);
            }
        }
    }

    pub fn finish(&mut self, status: Status) {
        if self.over {
            return;
        }
        self.over = true;
        self.record_end(Ended::Lost(if matches!(status, Status::Exited(_)) { "The program has ended" } else { "The program was let go" }.into()));
        if matches!(status, Status::Exited(_)) {
            self.shared.remote.close();
        }
        self.threads.clear();
        self.window = None;
        let v = &mut self.view;
        v.status = status;
        v.thread = 0;
        v.threads.clear();
        v.registers.clear();
        v.frames.clear();
        v.modules = Arc::new([]);
        v.regions = Arc::new([]);
        for p in &mut self.points {
            p.address = None;
            p.trouble.clear();
        }
        self.publish();
    }
}
