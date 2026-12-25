//! How the program moves on: one instruction, past a breakpoint, or freely.
//!
//! A `Window` is the time in which one thread runs one instruction while all others are held. It
//! is opened for a single step, and to get a thread past an `int3`, whose original byte is put back
//! only for as long as nobody else can run over it.
use super::{
    cpu::{Cpu, Part, RESUME, TRAP},
    engine::{Engine, GO, Next, PATIENCE, own_function},
    gates::LEAVE,
    points,
};
use crate::dbg::{Memory, Reason, Status};
use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use std::{
    ops::Range,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::{DBG_CONTINUE, DBG_EXCEPTION_NOT_HANDLED, NTSTATUS};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Goal {
    Run,
    /// One instruction. `begun` once its window has been opened. A thread that comes back from a
    /// system call traps before it does anything, and then gets another go from `from`.
    Into { thread: u32, begun: bool, from: Option<u64> },
    /// The `Temp`s know when.
    Until { thread: Option<u32>, step: bool },
}

impl Goal {
    pub fn thread(self) -> Option<u32> {
        match self {
            Goal::Run => None,
            Goal::Into { thread, .. } => Some(thread),
            Goal::Until { thread, .. } => thread,
        }
    }
    /// Expected to be over soon.
    pub fn is_step(self) -> bool {
        matches!(self, Goal::Into { .. } | Goal::Until { step: true, .. })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// The program's entry point.
    Entry,
    /// Where a new thread really begins: only from here on it keeps its debug registers.
    Start,
    /// Where the program learns about an exception that hit while our trap flag was set.
    Dispatch,
    /// Where a step or run should end.
    Goal,
    /// The end of a window, where the trap flag would not do.
    Window,
    /// A place where the program is held for a moment, by its number in `gates`.
    Gate(u16),
}

/// What has to happen once the one instruction of a window is done.
#[derive(Clone, PartialEq, Debug)]
#[allow(dead_code, reason = "later packages open the others")]
pub enum AfterWindow {
    /// Put the breakpoint at this address back.
    Rearm(u64),
    /// Protect these pages again.
    Close(Range<u64>),
    /// It is a step like one the user asks for.
    Step,
    /// The tap at this address has let a thread through.
    Tap(u64),
    /// The fault came during a window: keep the trap flag and protect the pages again after it.
    Open(Range<u64>),
}

/// How a thread got to where it is, for `record_step`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrival {
    Trap,
    /// Id of the breakpoint.
    Point(u32),
    Temp,
    /// Id of the watchpoint.
    Watch(u32),
}

/// What has brought a thread to a place.
#[derive(Clone, Copy, PartialEq)]
enum By {
    /// It has hit an `int3` of ours.
    Int3,
    /// A debug register.
    Slot,
    /// Its single step is done.
    Step,
}

/// A breakpoint of our own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Temp {
    pub at: u64,
    pub thread: Option<u32>,
    /// Deeper calls of a recursive function have a lower stack pointer and do not count.
    pub least_sp: u64,
    pub kind: Kind,
}

pub struct Window {
    pub thread: u32,
    pub at: u64,
    /// The `int3` at `at` is out while this is open.
    pub lifted: bool,
    /// Asked for by the user, not only to get past a breakpoint.
    user: bool,
    /// Ends at this address rather than with a trap.
    until: Option<u64>,
    /// The instruction saves the flags, with our trap flag in them: how many bytes.
    saves_flags: Option<usize>,
    /// Watched pages that are open for this one instruction, for `pages_done`. It can touch several.
    pub pages: Vec<Range<u64>>,
    pub opened: Instant,
}

impl Window {
    /// A thread only gets past a breakpoint into a system call. It must not keep the others waiting for
    /// as long as that takes: with many threads at it, or few processors, nobody else would ever run.
    fn enters(&self) -> bool {
        !self.user && self.until.is_some()
    }
    /// That takes microseconds, so it is watched more closely than a timer can.
    pub fn brief(&self) -> bool {
        self.enters() && self.opened.elapsed() < Duration::from_millis(2)
    }
}

impl Engine {
    pub fn instruction(&self, ip: u64) -> Option<Instruction> {
        let mut code = [0; 15];
        let n = self.shared.remote.read(ip, &mut code);
        let i = Decoder::with_ip(self.pointer() as u32 * 8, &code[..n], ip, DecoderOptions::NONE).decode();
        (!i.is_invalid()).then_some(i)
    }

    // ---- what the user can ask for

    pub fn step_over(&mut self) {
        let thread = self.view.thread;
        let Some(cpu) = self.cpu(thread) else { return };
        let into = Goal::Into { thread, begun: false, from: Some(cpu.ip()) };
        self.called = None;
        let here = self.behind(thread).is_none();
        let over = self.instruction(cpu.ip()).filter(|i| here && (calls(i) || repeats(i)));
        let Some(i) = over.filter(|i| self.comes_back(i.near_branch_target(), i.next_ip())) else { return self.go(into, false) };
        match self.plant(Temp { at: i.next_ip(), thread: Some(thread), least_sp: self.least_sp(&i, &cpu), kind: Kind::Goal }) {
            Ok(()) => {
                if !repeats(&i) {
                    self.before_call(thread, &cpu, &i);
                }
                self.go(Goal::Until { thread: Some(thread), step: true }, false)
            }
            // Nothing can come back to there.
            Err(_) => self.go(into, false),
        }
    }

    /// The stack pointer that tells the return of this call from those of deeper ones.
    pub fn least_sp(&self, call: &Instruction, cpu: &Cpu) -> u64 {
        let mut at = call.near_branch_target();
        // The helper of a 32-bit compiler that makes room on the stack returns with less of it.
        for _ in 0..if self.wow() && calls(call) && at != 0 { 48 } else { 0 } {
            let Some(i) = self.instruction(at) else { break };
            match i.mnemonic() {
                Mnemonic::Xchg if [i.op0_register(), i.op1_register()].contains(&Register::ESP) => return 0,
                Mnemonic::Jmp if i.near_branch_target() != 0 => at = i.near_branch_target(),
                Mnemonic::Ret => break,
                _ => at = i.next_ip(),
            }
        }
        cpu.sp()
    }

    pub fn step_out(&mut self) {
        let thread = self.view.thread;
        let (ret, sp) = match &self.view.frames[..] {
            [f, up, ..] if f.ret != 0 => (f.ret, up.sp),
            _ => {
                self.remark("There is no caller to return to".into());
                return self.publish();
            }
        };
        if let Err(e) = self.plant(Temp { at: ret, thread: Some(thread), least_sp: sp, kind: Kind::Goal }) {
            self.remark(format!("Cannot stop at the caller: {e}"));
            return self.publish();
        }
        self.go(Goal::Until { thread: Some(thread), step: true }, false);
    }

    pub fn run_to(&mut self, at: u64) {
        // Where a call of the selected thread comes back to, neither another thread nor a deeper call
        // of the same function is meant.
        let returns = self.view.frames.windows(2).find(|f| f[0].ret == at).map(|f| f[1].sp);
        let thread = returns.map(|_| self.view.thread);
        if let Err(e) = self.plant(Temp { at, thread, least_sp: returns.unwrap_or(0), kind: Kind::Goal }) {
            self.remark(format!("Cannot run to {at:X}: {e}"));
            return self.publish();
        }
        self.go(Goal::Until { thread, step: false }, false);
    }

    /// Put a breakpoint of our own in place, which goes away as its kind says. An error is a clause
    /// for the user, and then nothing was done.
    pub(super) fn plant(&mut self, t: Temp) -> Result<(), String> {
        // It comes with the end of a window that has the place open.
        if !self.lifted(t.at) {
            self.shared.remote.patch(t.at)?;
            self.placed.insert(t.at);
        }
        self.temps.push(t);
        Ok(())
    }

    /// Take away the breakpoints of our own for which this holds.
    pub fn unplant(&mut self, gone: impl Fn(&Temp) -> bool) {
        let places: Vec<u64> = self.temps.extract_if(.., |t| gone(t)).map(|t| t.at).collect();
        for at in places {
            self.settle(at);
        }
    }

    /// Let `tid` run one instruction while all others are held, then see to `then`. The pages of
    /// `Close` and `Open` go into the window, which hands them to `pages_done`.
    /// Called by `taps`, `pages` and `gates`.
    pub(super) fn windowed(&mut self, tid: u32, then: AfterWindow) -> Next {
        if self.closing() {
            return GO;
        }
        match then {
            // `choose` opens a window for whoever stands on a breakpoint that has had its say.
            AfterWindow::Rearm(at) | AfterWindow::Tap(at) => {
                if let Some(t) = self.thread(tid) {
                    t.passed = Some(at);
                }
            }
            AfterWindow::Step => {
                let from = self.cpu(tid).map(|c| c.ip());
                self.goal = Goal::Into { thread: tid, begun: false, from };
            }
            AfterWindow::Close(pages) | AfterWindow::Open(pages) => {
                if self.window.is_none() {
                    self.open_window(tid, false);
                }
                match &mut self.window {
                    Some(w) => w.pages.push(pages),
                    // The thread is gone, and nobody is held any more.
                    None => self.dirty = true,
                }
            }
        }
        GO
    }

    // ---- moving on

    /// Begin to run towards `goal`.
    pub fn go(&mut self, goal: Goal, with_exception: bool) {
        let id = self.view.thread;
        let before = self.cpu(id).map(|c| c.ip());
        self.pass_gates();
        let one = matches!(goal, Goal::Into { .. }) || self.within.is_some();
        if one && self.recorder.is_none() && self.cpu(id).map(|c| c.ip()) != before {
            // hexed has answered a system call in place of Windows, and that was the step.
            return self.halt(Reason::Step, id);
        }
        let status = if (with_exception || self.passes) && self.pending_exception { DBG_EXCEPTION_NOT_HANDLED } else { DBG_CONTINUE };
        // Without a debugger the program would have had to deal with it.
        let goal = self.into_handler(goal, status);
        self.changed |= status == DBG_CONTINUE && self.pending_exception && matches!(self.view.status, Status::Stopped(Reason::Exception { .. } | Reason::Trap));
        let why = self.view.status.clone();
        self.still = false;
        self.shared.remote.set_still(false);
        // A breakpoint where the user already stands does not stop again, unless the program was held
        // just before it got to it. A step from there is a hit, but the user need not be told.
        if let Some(cpu) = self.cpu(id) {
            let ip = cpu.ip();
            let unmet = self.thread(id).is_some_and(|t| t.unmet == Some(ip));
            // One that has yet to get there tells by itself, and the step waits for it.
            if unmet && goal.is_step() && !self.away(id, &cpu) && !cpu.calling() {
                // The resume flag says that a debug register here has had its say.
                self.reach(id, ip, if cpu.flags() & RESUME != 0 { By::Int3 } else { By::Slot });
                if let Some(t) = self.thread(id) {
                    t.unmet = None;
                    // The trap of a debug register may be on its way already.
                    t.owed = if cpu.debug()[4] & 0xF != 0 { Some(ip) } else { t.owed };
                }
            } else if let Some(t) = self.thread(id).filter(|_| !unmet) {
                t.passed = Some(ip);
            }
        }
        self.tell_call();
        if goal.is_step() {
            self.announce = Some(Instant::now() + PATIENCE);
        } else {
            self.view.status = Status::Running;
            self.publish();
        }
        self.goal = goal;
        if status == DBG_EXCEPTION_NOT_HANDLED && let Status::Stopped(Reason::Exception { code, first_chance: false, .. }) = why && self.unhandled(code) {
            return;
        }
        self.resume(status);
    }

    /// The next instruction of a thread that is given its exception is the one that Windows brings that to.
    pub(super) fn into_handler(&mut self, goal: Goal, status: NTSTATUS) -> Goal {
        let (Some(thread), Some(at)) = (self.pending, self.dispatcher) else { return goal };
        if status == DBG_CONTINUE || !goal.is_step() || goal.thread() != Some(thread) {
            return goal;
        }
        self.within = None;
        self.forget_step();
        self.unplant(|t| t.kind == Kind::Goal);
        match self.plant(Temp { at, thread: Some(thread), least_sp: 0, kind: Kind::Goal }) {
            Ok(()) => Goal::Until { thread: Some(thread), step: true },
            Err(_) => Goal::Run,
        }
    }

    /// Let the program run on towards the goal, answering the pending event.
    pub fn resume(&mut self, status: NTSTATUS) {
        if status == DBG_EXCEPTION_NOT_HANDLED {
            self.throws();
        }
        if self.window.is_none() && !self.closing() {
            if self.pausing {
                // No window opens any more, so whoever stands on a breakpoint would run into it again.
                self.freeze_all();
            } else {
                self.choose();
            }
        }
        self.watch_starts();
        if status == DBG_EXCEPTION_NOT_HANDLED {
            self.watch_dispatcher(status);
        }
        self.sync();
        self.give_debug_registers();
        self.answer(status);
    }

    fn watch_starts(&mut self) {
        let Some(at) = self.thread_start.filter(|_| !self.closing()) else { return };
        let slots = self.slots.iter().any(|s| s.is_some());
        let mut fresh = vec![];
        for t in self.threads.iter_mut().filter(|t| t.fresh && (slots || t.early)) {
            t.fresh = false;
            fresh.push(t.id);
        }
        for id in fresh {
            let _ = self.plant(Temp { at, thread: Some(id), least_sp: 0, kind: Kind::Start });
        }
    }

    /// Windows took down the registers, trap flag included, before we could clear it.
    fn watch_dispatcher(&mut self, status: NTSTATUS) {
        let (Some(id), Some(at)) = (self.pending, self.dispatcher) else { return };
        if self.ending || !self.thread(id).is_some_and(|t| std::mem::take(&mut t.stray)) {
            return;
        }
        if self.leaving {
            self.lead_to_handler(id, status);
            if self.pausing {
                self.freeze_all();
            } else {
                self.thaw_all();
            }
        } else {
            let _ = self.plant(Temp { at, thread: Some(id), least_sp: 0, kind: Kind::Dispatch });
        }
    }

    /// Clear our trap flag in the registers that the program's exception handlers get to see.
    fn clean_context(&self, sp: u64) {
        let remote = &self.shared.remote;
        let flags = if self.wow() { remote.u32(sp + 4).map(|c| c as u64 + 0xC0) } else { Some(sp + 0x44) };
        if let Some((at, v)) = flags.and_then(|at| Some((at, remote.u32(at)?))) {
            remote.write(at, &(v & !TRAP).to_le_bytes());
        }
    }

    /// Open the next window that is needed, or let everybody run.
    pub(super) fn choose(&mut self) {
        if let Goal::Into { thread, begun: false, from } = self.goal {
            if self.threads.iter().any(|t| t.id == thread) {
                self.goal = Goal::Into { thread, begun: true, from };
                return self.open_window(thread, true);
            }
            self.goal = Goal::Run;
        }
        let waiting: Vec<u32> = self.threads.iter().filter(|t| t.passed.is_some() && !t.held).map(|t| t.id).collect();
        for id in waiting {
            let cpu = self.cpu(id);
            let ip = cpu.as_ref().map(|c| c.ip());
            let start = self.thread_start;
            let Some(t) = self.thread(id) else { continue };
            if t.passed != ip || t.unborn && ip == start {
                t.passed = None;
                continue;
            }
            if t.threw == ip {
                // It does not run this but goes on in a handler. Should it come back, that is a new hit.
                t.passed = None;
                continue;
            }
            if cpu.is_some_and(|c| c.between()) {
                // It is only about to get there, which is no new hit then.
                (t.passed, t.owed) = (None, ip);
                continue;
            }
            let Some(ip) = ip else { continue };
            if self.wanted(ip) {
                return self.open_window(id, false);
            }
            self.ignore_debug_register(id, ip);
        }
        self.thaw_all();
    }

    /// Let a thread run the instruction at `ip` although a debug register watches it.
    fn ignore_debug_register(&mut self, id: u32, ip: u64) {
        if self.slots.iter().flatten().any(|s| s.executes() && s.address == ip) {
            self.edit(id, |c| {
                c.set_flags(c.flags() | RESUME);
                Some(Part::Control)
            });
        }
        if let Some(t) = self.thread(id) {
            t.passed = None;
        }
    }

    pub fn freeze_all(&mut self) {
        let all: Vec<u32> = self.threads.iter().map(|t| t.id).collect();
        for id in &all {
            self.freeze(*id);
        }
        if self.pending.is_none() {
            // Suspending is only a request until somebody asks for the registers.
            for id in all {
                self.cpu(id);
            }
        }
    }

    pub fn thaw_all(&mut self) {
        self.ran_free = true;
        let all: Vec<u32> = self.threads.iter().filter(|t| t.frozen).map(|t| t.id).collect();
        for id in all {
            self.thaw(id);
        }
    }

    /// Windows is still preparing the thread, or it is between 32-bit and 64-bit code: it has yet to get
    /// to where it seems to be.
    pub(super) fn away(&self, id: u32, cpu: &Cpu) -> bool {
        cpu.between() || self.thread_start == Some(cpu.ip()) && self.threads.iter().any(|t| t.id == id && t.unborn)
    }

    /// Windows is about to bring its exception to the handlers of the thread, which have yet to begin.
    pub(super) fn throws_at(&self, id: u32, ip: u64) -> bool {
        self.threads.iter().any(|t| t.id == id && t.threw == Some(ip))
    }

    fn open_window(&mut self, id: u32, user: bool) {
        // Hold everybody before anything is lifted.
        self.freeze_all();
        let Some(cpu) = self.cpu(id) else {
            self.goal = Goal::Run;
            return self.thaw_all();
        };
        let ip = cpu.ip();
        // A trap flag would be lost on the way. Let it get there, and step from there.
        let away = user && self.away(id, &cpu);
        // Or its handlers would get to see the flag. It goes on where Windows calls those.
        let handler = self.dispatcher.filter(|_| self.throws_at(id, ip));
        let mut code = self.instruction(ip);
        if handler.is_some() {
            self.within = None;
            self.forget_step();
            if let Some(i) = code.take_if(|_| user) {
                // Unless they have already been and set right what was wrong.
                let _ = self.plant(Temp { at: i.next_ip(), thread: Some(id), least_sp: 0, kind: Kind::Goal });
            }
            code = None;
        }
        // It can also be opened for pages, before the thread could run into the breakpoint.
        let mut met = user;
        if let Some(t) = self.thread(id) {
            t.awaited = away.then_some(ip);
            met |= [t.passed, t.owed].contains(&Some(ip));
        }
        let until = if away { Some(ip) } else if handler.is_some() { handler } else { code.as_ref().and_then(|i| self.end_of(i, id, user)) };
        // Loading a stack segment holds off the trap until after the next instruction.
        let flags_at = match &code {
            Some(i) if i.op_count() > 0 && i.op0_kind() == OpKind::Register && i.op0_register() == Register::SS => self.instruction(i.next_ip()),
            _ => code,
        };
        if user && !away && let Some(i) = code {
            self.before_step(id, &cpu, i);
        }
        let saves_flags = flags_at.and_then(|i| match i.mnemonic() {
            Mnemonic::Pushf => Some(2),
            Mnemonic::Pushfd => Some(4),
            Mnemonic::Pushfq => Some(8),
            _ => None,
        });
        let runs = !away && handler.is_none();
        if runs {
            self.met(ip);
        }
        self.window = Some(Window { thread: id, at: ip, lifted: met && runs, user, until, saves_flags, pages: vec![], opened: Instant::now() });
        self.settle(ip);
        if handler.is_none() {
            self.ignore_debug_register(id, ip);
        }
        if let Some(at) = until {
            // A system call may change the memory map.
            self.ran_free = true;
            let _ = self.plant(Temp { at, thread: Some(id), least_sp: 0, kind: Kind::Window });
        } else {
            self.edit(id, |c| {
                c.set_flags(c.flags() | TRAP);
                Some(Part::Control)
            });
            if let Some(t) = self.thread(id) {
                t.trap = true;
                t.early = t.unborn;
            }
        }
        self.sync();
        self.thaw(id);
    }

    /// Where an instruction ends up that the trap flag does not work for.
    fn end_of(&mut self, i: &Instruction, id: u32, user: bool) -> Option<u64> {
        let cpu = self.cpu(id)?;
        let remote = &self.shared.remote;
        let into_64 = || i.is_jmp_far() && i.far_branch_selector() == 0x33;
        match i.mnemonic() {
            // The kernel would keep the flag for one instruction too long, and show it in r11.
            Mnemonic::Syscall => {
                if loads_registers(i.ip()) {
                    // Goes on wherever the context says.
                    return remote.u64(cpu.value("r10")?.0 + 0xF8);
                }
                Some(i.next_ip())
            }
            Mnemonic::Int if i.immediate8() == 0x2E => Some(i.next_ip()),
            // A 32-bit program enters the kernel through 64-bit code, which returns to its caller.
            _ if self.wow() && into_64() => remote.pointer(cpu.sp(), 4),
            // Do not trap on every round only to get past a breakpoint.
            _ if !user && repeats(i) => Some(i.next_ip()),
            _ => None,
        }
    }

    /// The instruction is done, or will not be. The breakpoint goes back in. The pages that were open
    /// for it are returned, and are covered again with the next `sync` at the latest.
    pub fn close_window(&mut self) -> Vec<Range<u64>> {
        let Some(w) = self.window.take() else { return vec![] };
        self.shut(&w);
        let Some(cpu) = self.cpu(w.thread) else { return w.pages };
        let ip = cpu.ip();
        if let Some(t) = self.thread(w.thread) {
            t.passed = (ip == w.at).then_some(ip);
        }
        if let (Some(size), true) = (w.saves_flags, ip != w.at) {
            let sp = cpu.sp();
            if let Some(b) = self.shared.remote.array::<2>(sp).filter(|_| size > 0) {
                self.shared.remote.write(sp, &[b[0], b[1] & !((TRAP >> 8) as u8)]);
            }
        }
        w.pages
    }

    /// Put everything back that was taken away for a window.
    fn shut(&mut self, w: &Window) {
        self.unplant(|t| t.kind == Kind::Window);
        self.settle(w.at);
        self.dirty |= !w.pages.is_empty();
    }

    /// Look after a window that takes long: give up holding everybody when the thread may be waiting
    /// for one of them.
    pub fn check_window(&mut self, impatient: bool) {
        let Some(w) = &self.window else { return };
        let (id, at, until, user, lifted, age) = (w.thread, w.at, w.until, w.user, w.lifted, w.opened.elapsed());
        if !w.enters() && age < Duration::from_millis(30) {
            return;
        }
        // Hold it for a moment to see where it is.
        self.freeze(id);
        let ip = self.cpu(id).map(|c| c.ip());
        let suspended = self.threads.iter().find(|t| t.id == id).is_some_and(|t| Self::suspend_count(t) > 0);
        let moved = ip != Some(at);
        let over = if moved {
            // In a system call. Without one its trap is on the way and only needs time.
            until.is_some() || age > Duration::from_millis(if impatient { 200 } else { 1000 })
        } else {
            // Suspended by somebody else, or stopped inside a system call that has yet to return.
            suspended || age > Duration::from_millis(100)
        };
        if !over {
            self.thaw(id);
            return;
        }
        if let Some(w) = self.window.take() {
            self.shut(&w);
        }
        if let (true, Some(at)) = (user, until) {
            let _ = self.plant(Temp { at, thread: Some(id), least_sp: 0, kind: Kind::Goal });
            self.goal = Goal::Until { thread: Some(id), step: true };
        } else if !user && !moved {
            self.clear_trap(id);
        }
        // Otherwise the trap flag stays, and the step ends whenever the thread gets to run.
        self.sync();
        let again = lifted && !moved && self.shared.remote.patched(at);
        if let Some(t) = self.thread(id) {
            t.passed = None;
            // It has yet to run the instruction. When it does, that is no new hit.
            t.owed = again.then_some(at);
        }
        // For a pause everybody stays held.
        if !self.pausing {
            self.choose();
            self.sync();
        }
    }

    // ---- arriving

    /// A thread is at an `int3` of ours.
    pub fn arrived(&mut self, tid: u32, at: u64) -> Next {
        let born = self.thread_start == Some(at) && self.thread(tid).is_some_and(|t| std::mem::take(&mut t.unborn));
        if born && self.thread(tid).is_some_and(|t| t.early && !t.trap) {
            self.edit(tid, |c| {
                c.set_flags(c.flags() & !TRAP);
                Some(Part::Control)
            });
        }
        let ended = self.window.as_ref().is_some_and(|w| w.user && w.until == Some(at));
        let stepped = self.thread(tid).is_some_and(|t| t.trap);
        let mut watch = None;
        if self.window.is_some() {
            watch = self.end_window(tid);
            self.clear_trap(tid);
        }
        // Only now the step begins that was asked for. The thread can also have stood behind this one already.
        let mut begins = self.thread(tid).is_some_and(|t| t.awaited.take_if(|a| *a == at).is_some());
        if stepped && self.goal == (Goal::Into { thread: tid, begun: true, from: Some(at + 1) }) {
            begins = true;
            self.clear_trap(tid);
            self.forget_step();
        }
        if begins {
            self.unplant(|t| t.kind == Kind::Goal && (t.at, t.thread) == (at, Some(tid)));
            self.record_begins(tid);
            self.goal = Goal::Into { thread: tid, begun: false, from: Some(at) };
        } else if watch.is_none() && self.thread(tid).is_some_and(|t| t.owed.take_if(|o| *o == at).is_some()) {
            if let Some(t) = self.thread(tid) {
                t.passed = Some(at);
            }
            return GO;
        }
        self.landed(tid, at, if ended && !begins { By::Step } else { By::Int3 }, watch, begins)
    }

    /// Close the window and say whether a watch on the pages that it had open wants to stop.
    fn end_window(&mut self, tid: u32) -> Option<Reason> {
        self.close_window().into_iter().fold(None, |stop, p| stop.or(self.pages_done(tid, p)))
    }

    /// `tid` has got to `at`. Whatever waits there has its say, and then it stops or goes on. `watch`
    /// is why to stop already, `begins` says that this is where a step starts and not where one ends.
    fn landed(&mut self, tid: u32, at: u64, by: By, watch: Option<Reason>, begins: bool) -> Next {
        if by == By::Step {
            self.after_step(tid);
        }
        // A repeated string instruction is still the same hit.
        let same = by == By::Step && self.thread(tid).is_some_and(|t| t.passed == Some(at));
        let here = if same { None } else { self.reach(tid, at, by) };
        let why = match (&watch, &here) {
            (Some(Reason::Breakpoint(id)), _) => Arrival::Watch(*id),
            (None, Some(Reason::Breakpoint(id))) => Arrival::Point(*id),
            (None, None | Some(Reason::Step)) if by == By::Step => Arrival::Trap,
            (None, None | Some(Reason::Step)) => Arrival::Temp,
            (Some(r), _) | (None, Some(r)) => return Next::Halt(r.clone(), tid),
        };
        if !begins && let Some(next) = self.record_step(tid, why) {
            return next;
        }
        let there = by == By::Step || here == Some(Reason::Step);
        if there && !begins && let Some(next) = self.within_step(tid, why) {
            return next;
        }
        let end = (by == By::Step).then_some(Reason::Step);
        if let Some(why) = watch.or(here).or(end) {
            return Next::Halt(why, tid);
        }
        self.carry_out(tid, at);
        GO
    }

    /// Whether a call that is to come back with this stack pointer at least can have done so with `sp`. Deeper
    /// calls have less, and another fiber has a stack of its own.
    pub(super) fn is_back(&mut self, tid: u32, sp: u64, least_sp: u64) -> bool {
        // As many bytes of arguments a function takes off the stack at most.
        let arguments = 1..=0x10010;
        least_sp == 0 || sp == least_sp || arguments.contains(&sp.wrapping_sub(least_sp)) && self.stack_of(tid, sp) == self.stack_of(tid, least_sp)
    }

    /// Everything at `at` learns that `tid` is there: taps, breakpoints, and those of our own. Once,
    /// however it got there, because `passed` lets it go on from here. Returns why to stop.
    fn reach(&mut self, tid: u32, at: u64, by: By) -> Option<Reason> {
        let sp = self.cpu(tid).map_or(0, |c| c.sp());
        let start = self.thread_start;
        if let Some(t) = self.thread(tid) {
            t.unborn &= start != Some(at);
            t.passed = Some(at);
        }
        let halted = |next: Next| if let Next::Halt(r, _) = next { Some(r) } else { None };
        let mut stop = self.tap_reached(tid, at).and_then(halted);
        let points: Vec<u32> = self.points.iter().filter(|p| p.address == Some(at) && if by == By::Int3 { p.software() } else { p.executes() }).map(|p| p.id).collect();
        for id in points {
            // The first one that wants to stop is the reason.
            if self.reached(id, tid) && stop.is_none() {
                stop = Some(Reason::Breakpoint(id));
            }
        }
        let mut here: Vec<Temp> = self.temps.iter().filter(|t| t.at == at && t.thread.is_none_or(|t| t == tid)).copied().collect();
        here.retain(|t| self.is_back(tid, sp, t.least_sp));
        let mut kinds: Vec<Kind> = here.iter().map(|t| t.kind).collect();
        // Gates come last: they can send the thread on, and whoever stops here is to see it here.
        kinds.sort_by_key(|k| matches!(k, Kind::Gate(_)));
        let shown = by == By::Step && self.recorder.is_none() && self.within.is_none();
        for kind in kinds {
            match kind {
                // A step to there is only a step.
                Kind::Entry if by == By::Step => {}
                Kind::Entry => stop = stop.or(Some(Reason::Ready)),
                Kind::Goal => {
                    self.after_call(tid, at);
                    stop = stop.or(Some(Reason::Step));
                }
                Kind::Start => {
                    if let Some(t) = self.thread(tid) {
                        t.slots = u64::MAX;
                    }
                }
                Kind::Dispatch => self.clean_context(sp),
                Kind::Gate(gate) if (shown || stop.is_some()) && gate != LEAVE => self.gates.later.push((tid, gate, at)),
                Kind::Gate(gate) => {
                    let next = self.gate_reached(tid, gate);
                    stop = stop.or(halted(next));
                }
                Kind::Window => {}
            }
        }
        self.unplant(|t| here.contains(t) && matches!(t.kind, Kind::Entry | Kind::Start | Kind::Dispatch | Kind::Goal));
        stop
    }

    /// A trap: our single step, a debug register, or both. `None` if it is the program's own.
    pub fn single_step(&mut self, tid: u32) -> Option<Next> {
        let cpu = self.cpu(tid)?;
        let mut debug = cpu.debug();
        // Windows loses a change of these if the thread is just running into one of them.
        let want = points::registers(&self.slots);
        let outdated = !points::same(&debug, &want);
        let told: Vec<usize> = (0..4).filter(|i| debug[4] >> i & 1 != 0).collect();
        let here = points::told(&debug, &want);
        let mut hits: Vec<_> = (0..4).filter(|i| here >> i & 1 != 0).filter_map(|i| self.slots[i]).collect();
        // The other way round they can come back long after, with registers that Windows had written down.
        let outgoing = !told.is_empty() && (!self.outgoing.is_empty() || told.iter().any(|&i| self.watched.contains(&debug[i])));
        if debug[4] != 0 {
            // The processor never clears it.
            debug[4] = 0;
            self.edit(tid, |c| {
                c.set_debug(debug);
                Some(Part::Debug)
            });
        }
        self.due.retain(|id| *id != tid);
        let t = self.thread(tid)?;
        t.traps = 0;
        if outdated {
            t.slots = u64::MAX;
        }
        let ours = std::mem::take(&mut t.trap);
        let stray = std::mem::take(&mut t.stray);
        // It was removed while its trap was on the way, and may be gone from the registers as well.
        let mut late = std::mem::take(&mut t.late) || outgoing;
        let forgotten = std::mem::take(&mut t.hazy) && cpu.debug()[4] == 0;
        let ip = cpu.ip();
        if ours && cpu.flags() & TRAP != 0 {
            // This one was on its way before we set the flag.
            self.edit(tid, |c| {
                c.set_flags(c.flags() & !TRAP);
                Some(Part::Control)
            });
        }
        if forgotten && !ours && !stray {
            late = true;
            hits.extend(self.slots.iter().flatten().filter(|s| s.executes() && s.address == ip));
        }
        if cpu.flags() & RESUME != 0 {
            // We have set it because the breakpoint here has had its say.
            late |= hits.extract_if(.., |s| s.executes()).count() > 0;
        }
        let mut watch = self.end_window(tid);
        for s in hits.iter().filter(|s| !s.executes()) {
            self.tell_access(s.id, tid);
            if self.reached(s.id, tid) && watch.is_none() {
                watch = Some(Reason::Breakpoint(s.id));
            }
        }
        let mut executes = hits.iter().any(|s| s.executes());
        // Windows does not always say that it was a debug register.
        let owed = self.thread(tid).is_some_and(|t| t.owed.take() == Some(ip));
        if owed && let Some(t) = self.thread(tid) {
            t.passed = Some(ip);
            executes = false;
        }
        if let Goal::Into { thread, begun: true, from } = self.goal
            && ours
            && thread == tid
        {
            if from == Some(ip) && watch.is_none() && !self.instruction(ip).is_some_and(|i| repeats(&i)) {
                self.goal = Goal::Into { thread, begun: false, from: None };
                self.record_begins(tid);
                if self.thread(tid).is_some_and(|t| t.unmet.take_if(|u| *u == ip).is_some()) {
                    // Only now it is back from the system call. The user need not be told, as in `go`.
                    self.reach(tid, ip, By::Slot);
                }
                if let Some(t) = self.thread(tid) {
                    t.passed = Some(ip);
                }
                return Some(GO);
            }
            return Some(self.landed(tid, ip, By::Step, watch, false));
        }
        if executes || watch.is_some() {
            return Some(self.landed(tid, ip, By::Slot, watch, false));
        }
        (ours || stray || late || owed || !hits.is_empty() || self.closing()).then_some(GO)
    }
}

pub fn calls(i: &Instruction) -> bool {
    i.is_call_near() || i.is_call_near_indirect() || i.is_call_far() || i.is_call_far_indirect()
}

/// String instructions that the processor repeats.
pub fn repeats(i: &Instruction) -> bool {
    i.is_string_instruction() && (i.has_rep_prefix() || i.has_repne_prefix())
}

/// Whether this is in a function of 64-bit Windows that makes a thread go on with registers from its stack.
pub fn loads_registers(at: u64) -> bool {
    [c"NtContinue", c"NtContinueEx"].map(own_function).iter().any(|s| *s != 0 && (*s..*s + 0x20).contains(&at))
}
