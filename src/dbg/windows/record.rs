//! Recording what one thread does, step by step, going back in it, and stepping until something holds.
//!
//! `run.rs` calls `record_step` wherever a step ends, `halt.rs` calls `record_stop`, and wherever
//! the thread is lost `record_end` is called. A finished `Recording` goes into `Shared::recording`.
//!
//! Every step costs a debug event. So a call that leaves the user's modules runs at full speed to where
//! it comes back, and what it did is found by comparing the pages the recording has to do with. Where it
//! calls back into the user's code, that is recorded like the rest.
use super::{
    cpu::{Cpu, RESUME, TRAP},
    engine::{Engine, GO, Next},
    exception::BREAKPOINT,
    run::{Arrival, Goal, Kind, Temp, repeats},
};
use crate::{
    core::ask::Ask,
    dbg::{
        Group, Reason, RecordAsk, Register as Shown,
        recording::{self, Ended, FLAGS, IP, MODE, PAGE, Recording, StepOf},
    },
};
use iced_x86::{Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, MemorySize, Mnemonic, OpAccess, OpKind, Register, UsedMemory};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Memory::MEM_COMMIT;

/// Pages after an address that is handed to a call which are compared, if they can be written.
const BUFFER: u64 = 16;
/// Arguments that are looked at for such addresses.
const ARGUMENTS: usize = 6;
/// Functions handed to calls that are known at a time.
const CALLBACKS: usize = 16;
/// Whoever calls these throws an exception itself.
const THROWS: [&str; 3] = ["RaiseException", "RtlRaiseException", "_CxxThrowException"];
/// Every protection that lets a page be written, also the ones that copy it first.
const WRITABLE: u32 = 0xCC;

/// The recording under way, or the wait for something to hold, which keeps nothing.
pub struct Recorder {
    pub thread: u32,
    job: Job,
    /// Modules that are stepped through, by name. Everything is if there are none.
    own: Vec<String>,
    /// Calls that have left those modules, the innermost last.
    outs: Vec<Out>,
    callbacks: BTreeSet<u64>,
}

enum Job {
    Keep(Box<Tape>),
    Until { ask: Ask, steps: u64, held: bool },
}

struct Tape {
    made: Recording,
    ask: RecordAsk,
    /// Where the function that it began in returns to, and with which stack pointer at least.
    home: Option<(u64, u64)>,
    under: Option<Under>,
    /// Vector registers as they were a step before.
    wide: Vec<(Register, u128)>,
    /// Time taken so far, without that of calls that ran over.
    spent: Duration,
    since: Instant,
}

/// The step under way.
struct Under {
    step: StepOf,
    code: Vec<u8>,
    /// Where it writes, what was there, and whether it may leave that alone, as `cmpxchg` does.
    writes: Vec<(u64, Box<[u8]>, bool)>,
    /// It ends in an exception behind the instruction, if it does.
    traps: bool,
    /// Whether it is a `ret`.
    returns: bool,
    /// Pages before something ran unseen.
    pages: BTreeMap<u64, Box<[u8]>>,
}

/// A call that runs over.
struct Out {
    name: String,
    /// Where it comes back to, with which stack pointer at least, and the one it began with.
    next: u64,
    least_sp: u64,
    sp: u64,
    /// The stack pointer that a function it has called back began with, while that runs.
    back: Option<u64>,
    /// An exception was thrown in it, and where Windows begins to leave the functions that do not take it.
    threw: Option<(u32, u64)>,
}

impl Tape {
    /// Whether the last step has returned to where nothing in the recording has called from: the function
    /// it began in is done, whatever was made out of the stack at the beginning.
    fn returned(&self) -> bool {
        let Some(u) = self.under.as_ref().filter(|u| u.returns) else { return false };
        u.step.reads.first().is_some_and(|slot| !self.made.writes(0..self.made.len()).iter().rev().any(|w| w.range().contains(&slot.0)))
    }
}

impl Engine {
    /// Start recording. The program stands still.
    pub(super) fn record_begin(&mut self, tid: u32, ask: &RecordAsk) -> Result<(), String> {
        self.cpu(tid).ok_or("the thread is gone")?;
        let mut made = Recording::begin(self.view.arch, tid);
        made.found(self.view.frames.clone());
        let home = match &self.view.frames[..] {
            // Without modules of the user nothing bounds it.
            [f, up, ..] if f.ret != 0 && !ask.own.is_empty() => Some((f.ret, up.sp)),
            _ => None,
        };
        let tape = Tape { made, ask: ask.clone(), home, under: None, wide: vec![], spent: Duration::ZERO, since: Instant::now() };
        self.record(tid, Job::Keep(tape.into()), ask.own.clone());
        Ok(())
    }

    /// Step until something holds, without keeping what happens.
    pub(super) fn run_until(&mut self, ask: Ask) {
        self.record(self.view.thread, Job::Until { ask, steps: 0, held: false }, recording::own(&self.view.modules));
    }

    fn record(&mut self, tid: u32, job: Job, own: Vec<String>) {
        // It begins where hexed sends the thread on to.
        self.pass_gates();
        let Some(cpu) = self.cpu(tid) else { return };
        let mut r = Recorder { thread: tid, job, own, outs: vec![], callbacks: BTreeSet::new() };
        // Whoever starts in a library wants to see that one.
        if self.outside(&r, cpu.ip()) && let Some(m) = self.view.module_at(cpu.ip()) {
            r.own.push(m.name.clone());
        }
        if let Job::Keep(tape) = &mut r.job {
            self.note(tid, &cpu, tape);
        }
        self.recorder = Some(r);
        self.go(Goal::Into { thread: tid, begun: false, from: Some(cpu.ip()) }, false);
    }

    /// The thread is at its next instruction, and breakpoints there are counted. `None` leaves the
    /// arrival to the rest of the engine, which stops there.
    pub(super) fn record_step(&mut self, tid: u32, why: Arrival) -> Option<Next> {
        if self.recorder.as_ref()?.thread != tid || matches!(why, Arrival::Point(_) | Arrival::Watch(_)) {
            return None;
        }
        let cpu = self.cpu(tid)?;
        // Out of the way, because it is changed while the engine is asked.
        let mut r = self.recorder.take()?;
        let next = self.stepped_to(&mut r, tid, &cpu);
        self.recorder = Some(r);
        next
    }

    /// The thread was still inside of Windows and only now runs the first instruction.
    pub(super) fn record_begins(&mut self, tid: u32) {
        let Some(cpu) = self.cpu(tid) else { return };
        let Some(mut r) = self.recorder.take_if(|r| r.thread == tid) else { return };
        if let Job::Keep(tape) = &mut r.job && tape.made.is_empty() {
            self.note(tid, &cpu, tape);
        }
        self.recorder = Some(r);
    }

    fn stepped_to(&mut self, r: &mut Recorder, tid: u32, cpu: &Cpu) -> Option<Next> {
        let (ip, sp) = (cpu.ip(), cpu.sp());
        let mut called_back = false;
        if let Some(out) = r.outs.last_mut().filter(|o| o.back.is_none()) {
            if ip == out.next && self.is_back(tid, sp, out.least_sp) {
                r.outs.pop();
            } else if let Some((code, _)) = out.threw.filter(|t| t.1 == ip) {
                out.threw = None;
                let to = if self.wow() { self.value_at(sp + 4, 4).unwrap_or(0) } else { cpu.gpr(1) };
                // Taken inside of it, or by the code that is recorded, to which no step leads now.
                return Some(if to < out.sp { GO } else { Next::Halt(Reason::Recorded(Ended::Exception(code)), tid) });
            } else if r.callbacks.contains(&ip) && sp < out.sp {
                (out.back, called_back) = (Some(sp), true);
            } else {
                // Somebody else's business on the way.
                return None;
            }
            self.unplant(|t| t.kind == Kind::Goal);
            if let Job::Keep(tape) = &mut r.job {
                tape.since = Instant::now();
            }
        }
        let home = matches!(&r.job, Job::Keep(t) if t.home.is_some_and(|(at, least)| ip == at && self.is_back(tid, sp, least)) || !r.own.is_empty() && r.outs.is_empty() && t.returned());
        if !home && self.outside(r, ip) {
            if let Job::Until { ask, steps, held } = &mut r.job {
                *steps += 1;
                if let Some(next) = self.held(ask, held, tid) {
                    return Some(next);
                }
            }
            return Some(self.run_over(r, tid, cpu));
        }
        match &mut r.job {
            Job::Keep(tape) => {
                self.finish_step(tape, cpu);
                if called_back {
                    let calls = self.unwinder.walk(&self.shared.remote, &self.view.modules, cpu);
                    tape.made.found(calls);
                }
                let over = match () {
                    _ if home => Some(Ended::Returned),
                    _ if tape.made.len() >= tape.ask.steps as usize => Some(Ended::Steps),
                    _ if tape.made.size() >= tape.ask.bytes as usize => Some(Ended::Bytes),
                    _ if tape.spent + tape.since.elapsed() >= Duration::from_millis(tape.ask.millis.into()) => Some(Ended::Time),
                    _ => None,
                };
                if let Some(why) = over {
                    return Some(Next::Halt(Reason::Recorded(why), tid));
                }
                self.note(tid, cpu, tape);
            }
            Job::Until { ask, steps, held } => {
                *steps += 1;
                if let Some(next) = self.held(ask, held, tid) {
                    return Some(next);
                }
            }
        }
        self.goal = Goal::Into { thread: tid, begun: false, from: Some(ip) };
        Some(GO)
    }

    /// Whether what is waited for has come true, or can never be answered.
    fn held(&mut self, ask: &Ask, held: &mut bool, tid: u32) -> Option<Next> {
        match self.ask(tid, None, |s| ask.holds(s))? {
            Ok(false) => None,
            Ok(true) => {
                *held = true;
                Some(Next::Halt(Reason::Until, tid))
            }
            Err(e) => {
                self.remark(format!("What to run until cannot be answered here: {e}"));
                Some(Next::Halt(Reason::Step, tid))
            }
        }
    }

    // ---- calls that leave the user's modules

    fn outside(&self, r: &Recorder, ip: u64) -> bool {
        // Code that is in no module was made by the program itself.
        !r.own.is_empty() && self.view.module_at(ip).is_some_and(|m| !r.own.iter().any(|o| o.eq_ignore_ascii_case(&m.name)))
    }

    /// The thread is about to run code of others. Let it, until it is back or calls the user's code.
    fn run_over(&mut self, r: &mut Recorder, tid: u32, cpu: &Cpu) -> Next {
        let (ip, sp, size) = (cpu.ip(), cpu.sp(), self.pointer());
        let returned = match r.outs.last_mut() {
            Some(o) if o.back.is_some_and(|b| sp > b) => {
                o.back = None;
                true
            }
            _ => false,
        };
        if !returned {
            let name = self.export_name(ip).map_or_else(|| self.spot(ip).text(&self.known), |n| n.to_string());
            let leap = self.leaps_to(&name, cpu);
            let next = leap.or_else(|| self.value_at(sp, size)).unwrap_or(0);
            // A jump out of a function that was called back returns to whoever called that.
            let jumped = r.outs.last().is_some_and(|o| o.back == Some(sp));
            if self.outside(r, next) && !jumped {
                return match &mut r.job {
                    Job::Keep(tape) => {
                        self.finish_step(tape, cpu);
                        Next::Halt(Reason::Recorded(Ended::Returned), tid)
                    }
                    Job::Until { .. } => Next::Halt(Reason::Step, tid),
                };
            }
            // The helper that makes room on the stack returns with less of it, and a jump with any.
            let call = Instruction::with_branch(Code::Call_rel32_32, ip).unwrap_or_default();
            let least_sp = if leap.is_some() { 0 } else { self.least_sp(&call, cpu) };
            r.outs.push(Out { name, next, least_sp, sp, back: None, threw: None });
        }
        let arguments: Vec<u64> = (0..ARGUMENTS).filter_map(|i| {
            match [1, 2, 8, 9].get(i).filter(|_| size == 8) {
                Some(r) => Some(cpu.gpr(*r)),
                None => self.value_at(sp + (size * (i + 1)) as u64, size),
            }
        }).collect();
        for a in &arguments {
            if r.callbacks.len() < CALLBACKS && !self.outside(r, *a) && self.begins_function(*a) {
                r.callbacks.insert(*a);
            }
        }
        let out = r.outs.last().unwrap();
        if let Job::Keep(tape) = &mut r.job {
            tape.spent += tape.since.elapsed();
            let step = tape.made.len() as u32;
            tape.made.watch(sp..sp + PAGE, step);
            for a in arguments {
                let end = self.shared.remote.query(a).filter(|m| m.State == MEM_COMMIT && m.Protect & WRITABLE != 0).map(|m| m.BaseAddress as u64 + m.RegionSize as u64);
                if let Some(end) = end {
                    tape.made.watch(a..end.min(a + BUFFER * PAGE), step);
                }
            }
            if let Some(mut u) = tape.under.take() {
                // What the call itself has written, such as where to return to.
                self.finish_writes(&mut u);
                u.step.blind = Some(out.name.clone());
                self.compare(&mut u, &mut tape.made);
                tape.under = Some(u);
            }
        }
        let goal = |at, least_sp| Temp { at, thread: Some(tid), least_sp, kind: Kind::Goal };
        if let Err(e) = self.plant(goal(out.next, out.least_sp)) {
            return Next::Halt(Reason::Recorded(Ended::Lost(format!("It was not seen where {} comes back to: {e}", out.name))), tid);
        }
        for at in &r.callbacks {
            // One that cannot be stopped at runs unseen, like the rest of the call.
            let _ = self.plant(goal(*at, 0));
        }
        self.goal = Goal::Until { thread: Some(tid), step: true };
        GO
    }

    /// Where a function of Windows leads that never comes back: a jump out of functions.
    fn leaps_to(&self, name: &str, cpu: &Cpu) -> Option<u64> {
        let first = if self.wow() { self.value_at(cpu.sp() + 4, 4)? } else { cpu.gpr(1) };
        match name {
            "RtlUnwind" | "RtlUnwindEx" if !self.wow() => Some(cpu.gpr(2)),
            // Where to is in the buffer that `setjmp` has filled.
            "longjmp" => self.value_at(first + if self.wow() { 0x14 } else { 0x50 }, self.pointer()),
            _ => None,
        }
        .filter(|to| *to != 0)
    }

    /// A call that runs over has thrown an exception which the program takes care of by itself. Returns
    /// whether it is the recorded code that throws, which ends the recording. Otherwise it goes on unless
    /// the exception gets out of that call: Windows is asked to leave functions as soon as it is known who
    /// takes it.
    pub(super) fn record_threw(&mut self, tid: u32, code: u32) -> bool {
        // Those below only tell something.
        if code >> 31 == 0 || self.recorder.as_ref().is_none_or(|r| r.thread != tid) {
            return false;
        }
        let inside = self.recorder.as_ref().and_then(|r| r.outs.last()).is_some_and(|o| o.back.is_none() && !THROWS.contains(&&*o.name));
        let (module, name) = ("ntdll.dll", if self.wow() { "RtlUnwind" } else { "RtlUnwindEx" });
        let Some(at) = inside.then(|| self.export(module, name).ok().flatten()).flatten() else { return true };
        if self.plant(Temp { at, thread: Some(tid), least_sp: 0, kind: Kind::Goal }).is_err() {
            return true;
        }
        if let Some(out) = self.recorder.as_mut().and_then(|r| r.outs.last_mut()) {
            out.threw = Some((code, at));
        }
        false
    }

    /// Whether a value that is handed to a call is the address of a function. A breakpoint in the middle
    /// of an instruction, or in data that lies between the code, would break the program.
    fn begins_function(&self, va: u64) -> bool {
        const EXECUTE: u32 = 0xF0;
        let runs = self.shared.remote.query(va).is_some_and(|m| m.State == MEM_COMMIT && m.Protect & EXECUTE != 0);
        let Some([a, b, c, jump, to @ ..]) = self.shared.remote.array::<8>(va.wrapping_sub(3)).filter(|_| runs) else { return false };
        // Compilers fill the room before a function, or it follows the end of another.
        let begins = |va: u64, [a, b, c]: [u8; 3]| va.is_multiple_of(16) && matches!(c, 0xCC | 0x90 | 0xC3) || a == 0xC2 || c == 0xCC && b == 0xCC;
        // Programs that are linked for debugging have a table of jumps to all functions, and hand out those.
        let to = va.wrapping_add(5).wrapping_add_signed(i32::from_le_bytes(to).into());
        begins(va, [a, b, c]) || jump == 0xE9 && self.shared.remote.array(to.wrapping_sub(3)).is_some_and(|before| begins(to, before))
    }

    /// Watch what a step that is not seen through works with, and take down what is there before.
    fn compare(&self, u: &mut Under, made: &mut Recording) {
        let step = made.len() as u32;
        u.step.reads.iter().for_each(|r| made.watch(r.0..r.0 + r.2 as u64, step));
        u.writes.iter().map(|w| (w.0, w.1.len())).chain(u.step.writes.iter().map(|w| (w.0, w.1.len()))).for_each(|(at, n)| made.watch(at..at + n as u64, step));
        u.pages = self.pages(made);
    }

    /// The pages that are compared, as far as they can be read.
    fn pages(&self, made: &Recording) -> BTreeMap<u64, Box<[u8]>> {
        let mut runs: Vec<Range<u64>> = vec![];
        for at in made.watched() {
            match runs.last_mut() {
                Some(r) if r.end == at => r.end += PAGE,
                _ => runs.push(at..at + PAGE),
            }
        }
        let mut all = BTreeMap::new();
        for Range { mut start, end } in runs {
            while start < end {
                let mut b = vec![0; (end - start) as usize];
                let n = self.shared.remote.peek(start, &mut b) / PAGE as usize;
                all.extend((start..).step_by(PAGE as usize).zip(b.chunks_exact(PAGE as usize).take(n).map(Box::from)));
                // On behind the one that could not be read.
                start += (n as u64 + 1) * PAGE;
            }
        }
        all
    }

    // ---- one step

    /// Take down what the next instruction is given.
    fn note(&mut self, tid: u32, cpu: &Cpu, tape: &mut Tape) {
        let ip = cpu.ip();
        let mut code = [0; 15];
        let n = self.shared.remote.peek(ip, &mut code);
        let i = Decoder::with_ip(self.pointer() as u32 * 8, &code[..n], ip, DecoderOptions::NONE).decode();
        let mut u = Under { step: StepOf { ip, registers: registers(cpu), ..Default::default() }, code: vec![], writes: vec![], traps: false, returns: false, pages: BTreeMap::new() };
        if !i.is_invalid() {
            u.code = code[..i.len()].into();
            u.returns = i.flow_control() == FlowControl::Return;
            u.traps = i.flow_control() == FlowControl::Interrupt;
            let mut info = InstructionInfoFactory::new();
            let info = info.info(&i);
            let idle = repeats(&i) && cpu.gpr(1) == 0;
            let memory: &[UsedMemory] = if idle { &[] } else { info.used_memory() };
            for m in memory {
                self.touch(tid, cpu, m, &i, &mut u);
            }
            if enters_kernel(&i) {
                u.step.blind = Some("a system call".into());
            }
            if u.step.blind.is_some() {
                tape.made.watch(cpu.sp()..cpu.sp() + PAGE, tape.made.len() as u32);
                self.compare(&mut u, &mut tape.made);
            }
        }
        let list = cpu.list(None);
        let wide = every(&list);
        // Behind what ran unseen all of them are kept, because there nobody looks further back.
        let all = tape.made.len().checked_sub(1).is_none_or(|last| tape.made.blind(last).is_some());
        u.step.wide = if all { wide.clone() } else { wide.iter().zip(&tape.wide).filter(|(now, was)| now != was).map(|(now, _)| *now).collect() };
        tape.wide = wide;
        tape.made.mode(mode(&list));
        tape.under = Some(u);
    }

    /// Read what an instruction is about to read or to overwrite.
    fn touch(&self, tid: u32, cpu: &Cpu, m: &UsedMemory, i: &Instruction, u: &mut Under) {
        let (read, write) = match m.access() {
            OpAccess::Read | OpAccess::CondRead => (true, false),
            OpAccess::Write | OpAccess::CondWrite => (false, true),
            OpAccess::ReadWrite | OpAccess::ReadCondWrite => (true, true),
            _ => return,
        };
        // Of one round of a repeated instruction, whose whole is not known.
        let size = if m.memory_size() == MemorySize::Unknown { i.memory_size() } else { m.memory_size() }.size();
        // These find their bit far from where they point, which the decoder does not tell.
        let by = match i.mnemonic() {
            Mnemonic::Bt | Mnemonic::Btc | Mnemonic::Btr | Mnemonic::Bts if i.op1_kind() == OpKind::Register => {
                let (bit, unused) = (cpu.gpr(i.op1_register().full_register().number()) as i64, 64 - 8 * size as u32);
                (bit << unused >> unused).div_euclid(8 * size as i64) * size as i64
            }
            _ => 0,
        };
        let at = m.virtual_address(0, |r, _, _| self.address_part(tid, cpu, r)).filter(|_| size > 0 && m.vsib_size() == 0);
        let at = at.map(|at| at.wrapping_add_signed(by) & (u64::MAX >> (64 - self.pointer() * 8)));
        let Some(at) = at else {
            // Such as `xsave`, which says itself how much it writes, or one address for each lane.
            u.step.blind = Some(format!("{:?}", i.mnemonic()).to_lowercase());
            return;
        };
        let mut b = vec![0; size];
        if self.shared.remote.peek(at, &mut b) < size {
            return;
        }
        if read {
            for (n, part) in (0u64..).zip(b.chunks(8)) {
                let mut v = [0; 8];
                v[..part.len()].copy_from_slice(part);
                u.step.reads.push((at + n * 8, u64::from_le_bytes(v), part.len() as u8));
            }
        }
        if write {
            u.writes.push((at, b.into(), !repeats(i) && matches!(m.access(), OpAccess::CondWrite | OpAccess::ReadCondWrite)));
        }
    }

    /// See what an instruction has written, also if that is what was there before.
    fn finish_writes(&self, u: &mut Under) {
        for (at, old, maybe) in std::mem::take(&mut u.writes) {
            let mut new = vec![0; old.len()];
            if self.shared.remote.peek(at, &mut new) == new.len() && !(maybe && *new == *old) {
                u.step.writes.push((at, old, new.into()));
            }
        }
    }

    /// The step under way is done, or as far as it ever will be.
    fn finish_step(&self, tape: &mut Tape, cpu: &Cpu) {
        let Some(mut u) = tape.under.take() else { return };
        if u.step.blind.is_none() {
            self.finish_writes(&mut u);
        } else {
            // Below the stack pointer nothing means anything, so of that only the place is kept.
            let sp = cpu.sp();
            let dead = self.threads.iter().flat_map(|t| &t.stacks).find(|s| s.contains(&sp)).map_or(0..0, |s| s.start..sp);
            let (now, mut left) = (self.pages(&tape.made), sp..0);
            for at in tape.made.watched().collect::<Vec<_>>() {
                let Some((old, new)) = u.pages.get(&at).zip(now.get(&at)) else {
                    tape.made.missed(at..at + PAGE);
                    continue;
                };
                for r in differences(old, new) {
                    let (from, to) = (at + r.start as u64, at + r.end as u64);
                    let live = if dead.contains(&from) { to.min(sp) } else { from };
                    if live > from {
                        left = left.start.min(from)..left.end.max(live);
                    }
                    if to > live {
                        let r = (live - at) as usize..r.end;
                        u.step.writes.push((live, old[r.clone()].into(), new[r].into()));
                    }
                }
            }
            if !left.is_empty() {
                tape.made.missed(left);
            }
        }
        tape.made.push(u.step, &u.code);
    }

    // ---- the end

    /// The program is about to stop, for whatever reason, which ends a recording too.
    pub(super) fn record_stop(&mut self, reason: &Reason, tid: u32) {
        self.record_over(
            match reason {
                Reason::Recorded(why) => why.clone(),
                Reason::Breakpoint(id) => Ended::Breakpoint(*id, tid),
                Reason::Exception { code, .. } => Ended::Exception(*code),
                Reason::Trap => Ended::Exception(BREAKPOINT),
                _ => Ended::Asked,
            },
            self.view.stop + 1,
        );
    }

    /// Hand over what there is. Does nothing if nothing is recorded.
    pub(super) fn record_end(&mut self, why: Ended) {
        self.record_over(why, 0);
    }

    fn record_over(&mut self, why: Ended, stop: u64) {
        let Some(r) = self.recorder.take() else { return };
        let mut tape = match r.job {
            Job::Keep(tape) => tape,
            Job::Until { steps, held, .. } => {
                let steps = format!("{steps} {}", if steps == 1 { "step" } else { "steps" });
                return self.remark(if held { format!("It was true after {steps}") } else { format!("It was not true in {steps}") });
            }
        };
        // It was held before it got to run the next one.
        if matches!(self.goal, Goal::Into { begun: false, .. }) {
            tape.under = None;
        }
        if let Some(cpu) = self.cpu(r.thread) {
            if let Some(u) = tape.under.as_mut().filter(|_| matches!(why, Ended::Exception(_))) {
                if u.step.ip == cpu.ip() {
                    // It has not come to that.
                    u.writes.clear();
                } else if u.step.blind.is_none() && !u.traps {
                    // Nor has it run this one: it was still inside of Windows, which throws elsewhere.
                    tape.under = None;
                }
            } else {
                // It never got the time to run it.
                tape.under.take_if(|u| u.step.blind.is_none() && u.step.registers == registers(&cpu));
            }
            self.finish_step(&mut tape, &cpu);
            let (pages, list) = (self.pages(&tape.made), cpu.list(None));
            tape.made.mode(mode(&list));
            tape.made.leave(registers(&cpu), every(&list), pages, stop);
        } else if let Some(u) = tape.under.take() {
            tape.made.push(u.step, &u.code);
        }
        if matches!(why, Ended::Steps | Ended::Bytes | Ended::Time | Ended::Lost(_)) {
            self.remark(why.text());
        }
        tape.made.end(self.view.modules.clone(), why);
        *self.shared.recording.lock().unwrap_or_else(|e| e.into_inner()) = Some(tape.made.into());
        self.stale = true;
    }

    // ---- going back

    /// Put bytes and registers back to what they were at a step of the recording that has led here. With no
    /// bytes at all only the registers go back, which works across anything.
    pub(super) fn rewind(&mut self, writes: &[(u64, Vec<u8>)], registers: &[(String, u128)]) -> Result<(), String> {
        let tid = self.view.thread;
        let made = self.shared.recording.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or("nothing was recorded")?;
        if made.stop() != self.view.stop || made.thread() != tid {
            return Err("the program has gone on since that was recorded".into());
        }
        let wide = !self.wow();
        let named = |n: &str| registers.iter().find(|r| r.0 == n).map(|r| r.1 as u64);
        let mut was = [0; 18];
        for (i, v) in was.iter_mut().enumerate().filter(|(i, _)| wide || !(8..16).contains(i)) {
            let name = recording::name(i, wide);
            *v = named(name).ok_or_else(|| format!("it is not known what {name} was"))?;
        }
        let step = made.at(was[IP]).iter().map(|s| *s as usize).rfind(|s| made.registers(*s) == was).ok_or("no recorded step was like that")?;
        made.goes_back(step, !writes.is_empty())?;
        if self.shadowed() && made.frames(step).len() != made.frames(made.len()).len() {
            return Err("the processor keeps its own list of calls for this program, which cannot be changed, and other calls were under way then".into());
        }
        for (at, bytes) in writes {
            let n = self.shared.remote.write(*at, bytes);
            if n < bytes.len() {
                return Err(format!("the memory at {:X} cannot be written", at + n as u64));
            }
        }
        for (name, v) in registers {
            if !self.edit(tid, |c| c.set(name, *v)) {
                return Err(format!("the register {name} cannot be changed"));
            }
        }
        // The program is as it was, unless that was not asked for.
        self.changed |= made.unseen(step..made.len()).is_some();
        self.unwinder.forget();
        self.moved(tid);
        self.halt(Reason::Step, tid);
        Ok(())
    }
}

/// In the order of `StepOf::registers`. Our own marks in the flags are nobody's business.
pub(super) fn registers(cpu: &Cpu) -> [u64; 18] {
    let last = if cpu.arch().ptr_size() == 8 { 16 } else { 8 };
    let mut all: [u64; 18] = std::array::from_fn(|i| if i < last { cpu.gpr(i) } else { 0 });
    (all[IP], all[FLAGS]) = (cpu.ip(), (cpu.flags() & !(TRAP | RESUME)) as u64);
    all
}

fn enters_kernel(i: &Instruction) -> bool {
    matches!(i.mnemonic(), Mnemonic::Syscall | Mnemonic::Sysenter) || i.mnemonic() == Mnemonic::Int && i.immediate8() == 0x2E || i.is_jmp_far() && i.far_branch_selector() == 0x33
}

/// Vector registers under the names that `StepOf::wide` has for them.
fn every(list: &[Shown]) -> Vec<(Register, u128)> {
    let numbered = |prefix: &str, end: &str, r: &Shown| r.name.strip_prefix(prefix)?.strip_suffix(end)?.parse::<u32>().ok();
    let name = |r: &Shown| match r.group {
        Group::Vector => numbered("xmm", "", r).map(|n| Register::XMM0 + n).or_else(|| Some(Register::YMM0 + numbered("ymm", "h", r)?)),
        Group::Float => Some(Register::ST0 + numbered("st", "", r)?),
        _ => None,
    };
    list.iter().filter_map(|r| Some((name(r)?, r.value))).collect()
}

fn mode(list: &[Shown]) -> [u32; 4] {
    MODE.map(|name| list.iter().find(|r| r.name == name).map_or(0, |r| r.value as u32))
}

/// Every run of bytes that is not what it was, in memory of the same size.
fn differences(old: &[u8], new: &[u8]) -> Vec<Range<usize>> {
    let (mut out, mut i) = (vec![], 0);
    while i < old.len() {
        // Most of it is the same.
        if i % 64 == 0 && old[i..].iter().zip(&new[i..]).take(64).all(|(a, b)| a == b) {
            i += 64;
            continue;
        }
        let from = i;
        while i < old.len() && old[i] != new[i] {
            i += 1;
        }
        if i > from { out.push(from..i) } else { i += 1 }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_differs_is_a_write() {
        let old = [0; 300];
        let mut new = old;
        for i in [3, 4, 64, 130, 131, 299] {
            new[i] = 1;
        }
        assert_eq!(differences(&old, &new), [3..5, 64..65, 130..132, 299..300]);
        assert!(differences(&old, &old).is_empty());
    }
}
