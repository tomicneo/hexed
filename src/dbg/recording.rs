//! Steps of one thread, one after another, with everything they read and wrote.
//! Built on every platform, so that tests need no program: `Recording::of` puts one together from
//! steps made by hand, the engine hands them in one at a time.
//!
//! What a step was given and what it left is told by its neighbours, so only changes are kept.
use super::{Command, Entry, Frame, Memory, Module, Spot, What, Writer, journal};
use crate::re::image::Arch;
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, OpKind, Register};
use std::{
    collections::{BTreeMap, HashMap, hash_map},
    ops::Range,
    sync::Arc,
};

/// All registers are kept this often, and between them only what changed.
const FULL: usize = 256;
/// So many pages are compared after a call that was run over.
pub const WATCHED: usize = 256;
pub const PAGE: u64 = 4096;
/// Where the instruction pointer and the flags are in `StepOf::registers`.
pub const IP: usize = 16;
/// The stack pointer, by its number in iced like the other general ones.
const SP: usize = 4;
pub const FLAGS: usize = 17;
/// What says how fractions are calculated and which places of the x87 stack are taken, as the debugger calls it.
pub const MODE: [&str; 4] = ["mxcsr", "fctrl", "fstat", "ftag"];
/// By their numbers in iced: what a function has to leave as it was.
const KEPT: [u16; 2] = [0b0000_0000_1111_1000, 0b1111_0000_1111_1000];

/// What the debugger calls the general registers, the instruction pointer and the flags, in the order of
/// `StepOf::registers`.
pub fn name(i: usize, wide: bool) -> &'static str {
    const NARROW: [&str; 18] = ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "", "", "", "", "", "", "", "", "eip", "eflags"];
    const WIDE: [&str; 18] = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "rip", "rflags"];
    if wide { WIDE[i] } else { NARROW[i] }
}

/// Why a recording is over.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Ended {
    Returned,
    /// Breakpoint and the thread that reached it.
    Breakpoint(u32, u32),
    Exception(u32),
    /// The limits of `RecordAsk`.
    Steps,
    Bytes,
    Time,
    Asked,
    /// The thread was lost sight of. The text is a sentence.
    Lost(String),
}

impl Ended {
    /// As a sentence without its full stop.
    pub fn text(&self) -> String {
        match self {
            Self::Returned => "Recorded to the return".into(),
            Self::Breakpoint(..) => "Recorded to a breakpoint".into(),
            Self::Exception(_) => "Recorded to an exception".into(),
            Self::Steps => "The recording has as many steps as it may have, the function goes on".into(),
            Self::Bytes => "The recording is as large as it may be, the function goes on".into(),
            Self::Time => "The time for recording is up, the function goes on".into(),
            Self::Asked => "Recorded until it was stopped".into(),
            Self::Lost(why) => format!("The recording ended early. {why}"),
        }
    }
}

/// The numbers of the pages that these bytes lie on.
fn pages(bytes: &Range<u64>) -> std::ops::RangeInclusive<u64> {
    bytes.start / PAGE..=bytes.end.max(bytes.start + 1).wrapping_sub(1) / PAGE
}

/// Add a range to others, all of them apart from each other.
fn join(all: &mut Vec<Range<u64>>, mut r: Range<u64>) {
    all.retain(|o| {
        let apart = o.end < r.start || r.end < o.start;
        if !apart {
            r = o.start.min(r.start)..o.end.max(r.end);
        }
        apart
    });
    all.push(r);
}

/// Modules that are not part of Windows, by name: the user's own code. Calls to others are run over.
pub fn own(modules: &[Module]) -> Vec<String> {
    let windows = |m: &&Module| {
        let path = m.path.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
        [r"\windows\system32\", r"\windows\syswow64\", r"\windows\winsxs\"].iter().any(|dir| path.contains(dir))
    };
    modules.iter().filter(|m| !windows(m)).map(|m| m.name.clone()).collect()
}

/// One write, with what was there before.
#[derive(Clone, PartialEq, Debug)]
pub struct Written {
    pub step: u32,
    pub at: u64,
    pub old: Box<[u8]>,
    pub new: Box<[u8]>,
}

impl Written {
    pub fn range(&self) -> Range<u64> {
        self.at..self.at + self.new.len() as u64
    }
}

/// One step as it is handed in: the state before the instruction at `ip`, and what it did.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct StepOf {
    pub ip: u64,
    /// The general registers in the order iced numbers them, then the instruction pointer and flags.
    pub registers: [u64; 18],
    /// Vector registers that are known. `XMM` and `YMM` are the lower and the upper half of one.
    pub wide: Vec<(Register, u128)>,
    /// Address, value and size.
    pub reads: Vec<(u64, u64, u8)>,
    /// Address, old and new bytes.
    pub writes: Vec<(u64, Box<[u8]>, Box<[u8]>)>,
    /// Why what it did is not fully known, such as a system call: a name that can be said to run.
    pub blind: Option<String>,
}

/// The bytes of an instruction, from this step on.
#[derive(Debug)]
struct Code {
    from: u32,
    bytes: Box<[u8]>,
    calls: bool,
}

/// A call that a step went into: where its return address lies, and what that is.
#[derive(Debug)]
struct Call {
    step: u32,
    slot: u64,
    ret: u64,
}

#[derive(Debug)]
pub struct Recording {
    arch: Arch,
    modules: Arc<[Module]>,
    thread: u32,
    ips: Vec<u64>,
    full: Vec<[u64; 18]>,
    /// One bit for each register that is not as it was a step before, and their values.
    masks: Vec<u32>,
    changes: Vec<u64>,
    /// Where the changes after each of `full` begin.
    starts: Vec<u32>,
    last: [u64; 18],
    /// After the last step.
    after: Option<[u64; 18]>,
    /// In order of steps, as the next three.
    wide: Vec<(u32, Register, u128)>,
    read_by: Vec<u32>,
    reads: Vec<(u64, u64, u8)>,
    writes: Vec<Written>,
    blind: Vec<(u32, String)>,
    /// Watched memory that whatever ran unseen in a step may have changed all the same.
    missed: Vec<(u32, Range<u64>)>,
    /// From which step on `MODE` was what.
    modes: Vec<(u32, [u32; 4])>,
    code: HashMap<u64, Vec<Code>>,
    calls: Vec<Call>,
    /// Calls as they were found at a step by whoever could look for them.
    found: Vec<(u32, Vec<Frame>)>,
    /// Steps in the order of their addresses.
    by_ip: Vec<u32>,
    /// Pages that whatever ran unseen is known to have changed or left alone, and from which step on.
    watched: BTreeMap<u64, u32>,
    /// Those pages after the last step.
    pages: HashMap<u64, Box<[u8]>>,
    /// The stop it led to, 0 for none.
    stop: u64,
    /// Bytes that everything but the changes takes.
    size: usize,
    ended: Ended,
}

impl Recording {
    pub fn of(arch: Arch, modules: Arc<[Module]>, thread: u32, steps: Vec<StepOf>, ended: Ended) -> Recording {
        let mut r = Self::begin(arch, thread);
        steps.into_iter().for_each(|s| r.push(s, &[]));
        r.end(modules, ended);
        r
    }

    // ---- making one

    pub fn begin(arch: Arch, thread: u32) -> Recording {
        Recording {
            arch,
            modules: Arc::new([]),
            thread,
            ips: vec![],
            full: vec![],
            masks: vec![],
            changes: vec![],
            starts: vec![],
            last: [0; 18],
            after: None,
            wide: vec![],
            read_by: vec![],
            reads: vec![],
            writes: vec![],
            blind: vec![],
            missed: vec![],
            modes: vec![],
            code: HashMap::new(),
            calls: vec![],
            found: vec![],
            by_ip: vec![],
            watched: BTreeMap::new(),
            pages: HashMap::new(),
            stop: 0,
            size: 0,
            ended: Ended::Asked,
        }
    }

    /// The next step, with the bytes of its instruction if they are known.
    pub fn push(&mut self, s: StepOf, code: &[u8]) {
        let n = self.ips.len() as u32;
        self.entered(s.ip, s.registers[4]);
        let writes: usize = s.writes.iter().map(|w| size_of::<Written>() + w.1.len() + w.2.len()).sum();
        self.size += 16 + s.wide.len() * size_of::<(u32, Register, u128)>() + s.reads.len() * 28 + writes;
        self.ips.push(s.ip);
        self.masks.push(0);
        if (n as usize).is_multiple_of(FULL) {
            self.full.push(s.registers);
            self.starts.push(self.changes.len() as u32);
        } else {
            for i in (0..18).filter(|i| s.registers[*i] != self.last[*i]) {
                self.masks[n as usize] |= 1 << i;
                self.changes.push(s.registers[i]);
            }
        }
        self.last = s.registers;
        // What such a step works with counts only from then on, unless it was compared too.
        let since = n + s.blind.is_some() as u32;
        self.wide.extend(s.wide.into_iter().map(|(r, v)| (n, r, v)));
        for r in s.reads {
            self.watch(r.0..r.0 + r.2 as u64, since);
            self.read_by.push(n);
            self.reads.push(r);
        }
        for (at, old, new) in s.writes {
            self.watch(at..at + new.len() as u64, since);
            self.writes.push(Written { step: n, at, old, new });
        }
        self.blind.extend(s.blind.map(|b| (n, b)));
        if !code.is_empty() {
            self.keep_code(s.ip, n, code);
        }
    }

    /// Whether the step before was a call that has led here.
    fn entered(&mut self, ip: u64, sp: u64) {
        let Some(step) = self.ips.len().checked_sub(1) else { return };
        let at = self.ips[step];
        let Some(c) = self.code_at(step).filter(|c| c.calls) else { return };
        let ret = at + c.bytes.len() as u64;
        // One that was run over is back already, and `call` to the next instruction calls nothing.
        if ip != ret && sp == self.last[4].wrapping_sub(self.arch.ptr_size() as u64) {
            self.calls.push(Call { step: step as u32, slot: sp, ret });
        }
    }

    fn keep_code(&mut self, ip: u64, from: u32, bytes: &[u8]) {
        let same = |c: &Code| *c.bytes == bytes[..c.bytes.len().min(bytes.len())];
        let versions = self.code.entry(ip).or_default();
        if versions.last().is_some_and(same) {
            return;
        }
        let i = Decoder::with_ip(self.arch.ptr_size() as u32 * 8, bytes, ip, DecoderOptions::NONE).decode();
        if !i.is_invalid() {
            versions.push(Code { from, bytes: bytes[..i.len()].into(), calls: matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) });
        }
    }

    /// The calls as they are at the step that comes next.
    pub fn found(&mut self, calls: Vec<Frame>) {
        self.found.push((self.ips.len() as u32, calls));
    }

    /// `MODE` at the step that comes next.
    pub fn mode(&mut self, now: [u32; 4]) {
        if self.modes.last().is_none_or(|m| m.1 != now) {
            self.modes.push((self.ips.len() as u32, now));
            self.size += size_of::<(u32, [u32; 4])>();
        }
    }

    /// These bytes were not compared, or left out, when something ran unseen in the step that comes next.
    pub fn missed(&mut self, bytes: Range<u64>) {
        self.missed.push((self.ips.len() as u32, bytes));
        self.size += size_of::<(u32, Range<u64>)>();
    }

    /// From this step on these bytes are compared whenever something runs unseen.
    pub fn watch(&mut self, bytes: Range<u64>, step: u32) {
        for page in pages(&bytes) {
            if self.watched.len() < WATCHED {
                self.watched.entry(page).or_insert(step);
            }
        }
    }
    /// The first addresses of the pages that are compared, in order.
    pub fn watched(&self) -> impl Iterator<Item = u64> + '_ {
        self.watched.keys().map(|p| p * PAGE)
    }

    pub fn end(&mut self, modules: Arc<[Module]>, ended: Ended) {
        (self.modules, self.ended) = (modules, ended);
        self.by_ip = (0..self.ips.len() as u32).collect();
        self.by_ip.sort_by_key(|s| self.ips[*s as usize]);
    }

    /// What is there after the last step: registers, vector registers, pages, and the stop that begins.
    pub fn leave(&mut self, registers: [u64; 18], wide: Vec<(Register, u128)>, pages: impl IntoIterator<Item = (u64, Box<[u8]>)>, stop: u64) {
        let n = self.ips.len() as u32;
        self.entered(registers[IP], registers[4]);
        self.wide.extend(wide.into_iter().map(|(r, v)| (n, r, v)));
        self.pages = pages.into_iter().map(|(at, b)| (at / PAGE, b)).collect();
        (self.after, self.stop) = (Some(registers), stop);
    }

    /// About how many bytes it takes, without the few pages that are compared.
    pub fn size(&self) -> usize {
        self.size + self.changes.len() * 8
    }

    // ---- reading it

    pub fn len(&self) -> usize {
        self.ips.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ips.is_empty()
    }
    pub fn ended(&self) -> &Ended {
        &self.ended
    }
    pub fn thread(&self) -> u32 {
        self.thread
    }
    pub fn arch(&self) -> Arch {
        self.arch
    }
    pub fn modules(&self) -> &Arc<[Module]> {
        &self.modules
    }
    /// `View::stop` of the stop it led to. While that is the last one, nothing has run since.
    pub fn stop(&self) -> u64 {
        self.stop
    }

    pub fn ip(&self, step: usize) -> u64 {
        self.ips[step]
    }
    /// Before the step, in the order of `StepOf::registers`.
    pub fn registers(&self, step: usize) -> [u64; 18] {
        let block = step / FULL;
        let mut all = self.full[block];
        let mut at = self.starts[block] as usize;
        for mask in &self.masks[block * FULL + 1..step + 1] {
            let mut mask = *mask;
            while mask != 0 {
                all[mask.trailing_zeros() as usize] = self.changes[at];
                at += 1;
                mask &= mask - 1;
            }
        }
        all
    }
    /// The same, and after the last step too if that is known.
    pub fn state(&self, step: usize) -> Option<[u64; 18]> {
        if step < self.len() { Some(self.registers(step)) } else { self.after.filter(|_| step == self.len()) }
    }

    /// As it was kept last, or else next. `None` when that is not known.
    pub fn wide(&self, step: usize, register: Register) -> Option<u128> {
        let at = self.wide.partition_point(|w| w.0 as usize <= step);
        let is = |w: &&(u32, Register, u128)| w.1 == register;
        let clear = |r: Range<usize>| self.unseen(r).is_none();
        let before = self.wide[..at].iter().rfind(is).filter(|w| clear(w.0 as usize..step));
        before.or_else(|| self.wide[at..].iter().find(is).filter(|w| clear(step..w.0 as usize))).map(|w| w.2)
    }
    /// The values of `MODE`.
    pub fn mode_at(&self, step: usize) -> Option<[u32; 4]> {
        self.modes[..self.modes.partition_point(|m| m.0 as usize <= step)].last().map(|m| m.1)
    }
    /// Address, value and size.
    pub fn reads(&self, step: usize) -> &[(u64, u64, u8)] {
        let at = |step: usize| self.read_by.partition_point(|s| (*s as usize) < step);
        &self.reads[at(step)..at(step + 1)]
    }
    /// Every read of these steps, with its step, the last one first.
    pub fn reads_back(&self, steps: Range<usize>) -> impl Iterator<Item = (usize, (u64, u64, u8))> + '_ {
        let at = |step: usize| self.read_by.partition_point(|s| (*s as usize) < step);
        (at(steps.start)..at(steps.end.max(steps.start))).rev().map(|i| (self.read_by[i] as usize, self.reads[i]))
    }
    /// All writes of these steps, in order.
    pub fn writes(&self, r: Range<usize>) -> &[Written] {
        let at = |step: usize| self.writes.partition_point(|w| (w.step as usize) < step);
        &self.writes[at(r.start)..at(r.end.max(r.start))]
    }
    /// Steps at which this instruction was about to run.
    pub fn at(&self, ip: u64) -> &[u32] {
        let from = self.by_ip.partition_point(|s| self.ips[*s as usize] < ip);
        let n = self.by_ip[from..].partition_point(|s| self.ips[*s as usize] == ip);
        &self.by_ip[from..from + n]
    }
    pub fn blind(&self, step: usize) -> Option<&str> {
        self.unseen(step..step + 1).map(|b| b.1)
    }
    /// The first of these steps of which not everything is known, and what ran there.
    pub fn unseen(&self, steps: Range<usize>) -> Option<(usize, &str)> {
        self.blinds(steps).next()
    }
    /// All of these steps of which not everything is known, with what ran there.
    pub fn blinds(&self, steps: Range<usize>) -> impl DoubleEndedIterator<Item = (usize, &str)> {
        let at = |step: usize| self.blind.partition_point(|b| (b.0 as usize) < step);
        self.blind[at(steps.start)..at(steps.end.max(steps.start))].iter().map(|b| (b.0 as usize, &*b.1))
    }
    /// One of these steps in which something ran that may have written to these bytes unnoticed.
    pub fn unwatched(&self, bytes: &Range<u64>, steps: Range<usize>) -> Option<(usize, &str)> {
        let since = pages(bytes).map(|p| self.since(p)).max().unwrap_or(0);
        self.unseen(steps.start..steps.end.min(since)).or_else(|| {
            let missed = self.missed_in(steps).iter().rfind(|m| m.1.start < bytes.end && m.1.end > bytes.start)?;
            self.unseen(missed.0 as usize..missed.0 as usize + 1)
        })
    }
    /// From which step on a page was compared.
    fn since(&self, page: u64) -> usize {
        self.watched.get(&page).map_or(usize::MAX, |s| *s as usize)
    }
    fn missed_in(&self, steps: Range<usize>) -> &[(u32, Range<u64>)] {
        let at = |step: usize| self.missed.partition_point(|m| (m.0 as usize) < step);
        &self.missed[at(steps.start)..at(steps.end.max(steps.start))]
    }

    fn code_at(&self, step: usize) -> Option<&Code> {
        self.code.get(&self.ips[step])?.iter().rfind(|c| c.from as usize <= step)
    }
    pub fn code(&self, step: usize) -> Option<&[u8]> {
        self.code_at(step).map(|c| &*c.bytes)
    }
    /// The instruction of a step. `None` for one that was made without its bytes.
    pub fn instruction(&self, step: usize) -> Option<Instruction> {
        let c = self.code_at(step)?;
        Some(Decoder::with_ip(self.arch.ptr_size() as u32 * 8, &c.bytes, self.ips[step], DecoderOptions::NONE).decode())
    }

    /// Whether anything in this range of addresses ran.
    pub fn ran(&self, r: Range<u64>) -> bool {
        let from = self.by_ip.partition_point(|s| self.ips[*s as usize] < r.start);
        self.by_ip.get(from).is_some_and(|s| self.ips[*s as usize] < r.end)
    }

    /// What puts the program back to a step from where the recording has led. Without `memory` only the
    /// registers go back.
    pub fn rewind(&self, step: usize, memory: bool) -> Command {
        let mut bytes = BTreeMap::new();
        for w in self.writes(step..self.len()).iter().rev().filter(|_| memory) {
            bytes.extend((w.at..).zip(w.old.iter().copied()));
        }
        let mut writes: Vec<(u64, Vec<u8>)> = vec![];
        for (at, b) in bytes {
            match writes.last_mut() {
                Some((from, all)) if *from + all.len() as u64 == at => all.push(b),
                _ => writes.push((at, vec![b])),
            }
        }
        let wide = self.arch.ptr_size() == 8;
        let was = self.registers(step);
        let mut registers: Vec<(String, u128)> = (0..18).filter(|i| !name(*i, wide).is_empty()).map(|i| (name(i, wide).into(), was[i].into())).collect();
        for (first, count, prefix, end) in [(Register::ST0, 8, "st", ""), (Register::XMM0, 16, "xmm", ""), (Register::YMM0, 16, "ymm", "h")] {
            for n in 0..count {
                let was = self.wide(step, first + n).filter(|v| self.wide(self.len(), first + n) != Some(*v));
                registers.extend(was.map(|v| (format!("{prefix}{n}{end}"), v)));
            }
        }
        // `goes_back` has seen to it that the taken places are the same.
        let modes = self.mode_at(step).zip(self.mode_at(self.len())).filter(|(was, now)| was != now);
        registers.extend(modes.into_iter().flat_map(|(was, _)| MODE.iter().zip(was)).take(3).map(|(name, v)| (name.to_string(), v.into())));
        Command::Rewind { writes, registers }
    }

    /// Whether the program can be put back to a step from where the recording has led, or what is in the
    /// way, as a clause. `all` is with its memory.
    pub fn goes_back(&self, step: usize, all: bool) -> Result<(), String> {
        if all && let Some((_, name)) = self.unseen(step..self.len()) {
            return Err(format!("{name} ran in between, and not everything it did is known"));
        }
        // Where the top of the stack is, and which places are taken.
        let x87 = |step: usize| self.mode_at(step).map(|m| (m[2] >> 11 & 7, m[3]));
        if x87(step) != x87(self.len()) {
            return Err("there are other values on the floating point stack of the processor now than there were".into());
        }
        Ok(())
    }

    /// The call stack before a step, innermost first.
    pub fn frames(&self, step: usize) -> Vec<Frame> {
        let Some(now) = self.state(step) else { return vec![] };
        let (sp, size) = (now[4], self.arch.ptr_size() as u64);
        let sure = KEPT[(size == 8) as usize];
        // What was found last still holds, unless the function it began in has returned since.
        let last = self.found.iter().filter(|f| f.0 as usize <= step);
        let alive = |f: &&(u32, Vec<Frame>)| f.1.get(1).is_none_or(|up| up.sp.wrapping_sub(size) >= sp);
        let (from, mut out) = last.clone().rfind(alive).or(last.clone().next()).map_or((0, vec![]), |f| (f.0, f.1.clone()));
        // The innermost of them is made anew below, and those that were returned to run now.
        out.drain(..out.len().min(1));
        while out.first().is_some_and(|up| up.sp.wrapping_sub(size) < sp) {
            out.remove(0);
        }
        let mut calls: Vec<&Call> = vec![];
        for c in self.calls.iter().filter(|c| c.step >= from && (c.step as usize) < step) {
            calls.retain(|o| o.slot > c.slot);
            calls.push(c);
        }
        calls.retain(|c| c.slot >= sp);
        let above = out.first().map_or(0, |up| up.ip);
        let mut frames = vec![Frame { ip: now[IP], sp, ret: calls.last().map_or(above, |c| c.ret), regs: std::array::from_fn(|i| now[i]), sure: u16::MAX }];
        for (n, c) in calls.iter().enumerate().rev() {
            let was = self.registers(c.step as usize);
            let ret = if n > 0 { calls[n - 1].ret } else { above };
            frames.push(Frame { ip: c.ret, sp: c.slot + size, ret, regs: std::array::from_fn(|i| was[i]), sure });
        }
        frames.append(&mut out);
        frames
    }

    /// Memory before a step. `still`: nothing has run since the last one, so what the program has now is
    /// what it had then.
    pub fn then(&self, step: usize, still: bool) -> Then {
        let mut t = Then { sheets: HashMap::new(), whole: still && self.unseen(step..self.len()).is_none() };
        for (page, bytes) in &self.pages {
            t.set(page * PAGE, bytes, self.unseen(step..self.len().min(self.since(*page))).is_none());
        }
        let mut missed = vec![];
        self.missed_in(step..self.len()).iter().for_each(|m| join(&mut missed, m.1.clone()));
        missed.into_iter().for_each(|r| t.doubt(r));
        for w in self.writes(step..self.len()).iter().rev() {
            t.set(w.at, &w.old, false);
        }
        for (ip, versions) in &self.code {
            if let Some(c) = versions.iter().rfind(|c| c.from as usize <= step) {
                t.set(*ip, &c.bytes, true);
            }
        }
        // What was found there next is what was there already, and what was found last is still there.
        for ahead in [true, false] {
            let steps = if ahead { step..self.len() } else { 0..step };
            let (mut missed, mut lost) = (self.missed_in(steps.clone()), vec![]);
            self.accesses(steps, ahead, |at, bytes, by| {
                let between = if ahead { step..by } else { by..step };
                while let Some((m, rest)) = if ahead { missed.split_first() } else { missed.split_last() }.filter(|m| between.contains(&(m.0.0 as usize))) {
                    join(&mut lost, m.1.clone());
                    missed = rest;
                }
                let sure = |va: u64| self.unseen(between.start..between.end.min(self.since(va / PAGE))).is_none() && !lost.iter().any(|r| r.contains(&va));
                t.learn(at, bytes, ahead, sure);
            });
        }
        // The step itself has seen it.
        self.accesses(step..self.len().min(step + 1), true, |at, bytes, _| t.set(at, bytes, true));
        t
    }

    /// What steps read and wrote, with the step: what was there before them going ahead in time, and what
    /// was there after them going back.
    fn accesses(&self, steps: Range<usize>, ahead: bool, mut f: impl FnMut(u64, &[u8], usize)) {
        let from = self.read_by.partition_point(|s| (*s as usize) < steps.start);
        let to = self.read_by.partition_point(|s| (*s as usize) < steps.end);
        // An instruction reads before it writes.
        let reads = (from..to).map(|i| (self.read_by[i], false, i));
        let writes = self.writes(steps);
        let mut order: Vec<(u32, bool, usize)> = reads.chain(writes.iter().enumerate().map(|(i, w)| (w.step, true, i))).collect();
        order.sort();
        if !ahead {
            order.reverse();
        }
        for (step, write, i) in order {
            if write {
                let w = &writes[i];
                f(w.at, if ahead { &w.old } else { &w.new }, step as usize);
            } else {
                let (at, value, size) = self.reads[i];
                f(at, &value.to_le_bytes()[..size as usize], step as usize);
            }
        }
    }

    /// Where an address is, counted from the module it is in.
    pub fn spot(&self, va: u64) -> Spot {
        let i = self.modules.iter().position(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size));
        i.map_or(Spot::bare(va), |i| Spot { module: i as u16, offset: va - self.modules[i].base })
    }

    /// Where an indirect jump or call of a step went to, also if it was run over.
    fn target(&self, step: usize, i: &Instruction) -> Option<u64> {
        let r = self.registers(step);
        match i.op0_kind() {
            OpKind::Register => Some(r[i.op0_register().full_register().number()]),
            OpKind::Memory => self.reads(step).first().map(|r| r.1),
            _ => None,
        }
    }

    /// The step at which the call that a step made is back at `next`, if it came back. That can be right behind
    /// the last one.
    pub fn back(&self, step: usize, next: u64) -> Option<usize> {
        let sp = self.registers(step)[SP];
        let same = |s: &usize| self.state(*s).is_some_and(|r| r[IP] == next && r[SP] >= sp);
        let there = self.at(next);
        let later = there[there.partition_point(|s| *s as usize <= step)..].iter().map(|s| *s as usize);
        later.chain([self.len()]).find(same)
    }

    /// The call that a step made, and its return, as the log has them. `still` is as in `then`, `now` the
    /// memory that the program has now.
    pub fn call(&self, step: usize, still: bool, now: &dyn Memory) -> Option<(Entry, Option<Entry>)> {
        let i = self.instruction(step)?;
        let to = if i.is_call_near() { i.near_branch_target() } else { self.target(step, &i)? };
        let (r, then, size) = (self.registers(step), self.then(step, still), self.arch.ptr_size() as usize);
        let slot = |n: usize| {
            let mut b = [0; 8];
            then.read(r[SP] + (n * size) as u64, &mut b[..size], now);
            u64::from_le_bytes(b)
        };
        let args: [u64; 6] = std::array::from_fn(|n| if size == 8 { [1, 2, 8, 9].get(n).map_or_else(|| slot(n), |i| r[*i]) } else { slot(n) });
        let texts = args.iter().zip(0u8..).filter_map(|(a, n)| {
            let mut b = [0; 256];
            let long = then.read(*a, &mut b, now);
            Some((n, journal::text(&b[..long])?.1))
        });
        let entry = |step: usize, what| Entry { thread: self.thread, stop: self.stop, ..Entry::of(step as u64, self.spot(self.ips[step]), what) };
        let made = entry(step, What::Call { to: self.spot(to), name: self.blind(step).map(Into::into), args, kinds: Default::default(), texts: texts.collect() });
        let value = self.back(step, i.next_ip()).and_then(|s| self.state(s)).map(|r| r[0]);
        Some((made, value.map(|value| entry(step, What::Return { call: step as u64, value, kind: Default::default(), error: 0 }))))
    }

    /// What the steps tell about the code, for `Store::fold`: the ways branches went, where pointers
    /// led, and what was read and written.
    pub fn entries(&self) -> impl Iterator<Item = Entry> + '_ {
        let told = (0..self.len()).filter_map(|n| Some((n, self.instruction(n)?))).flat_map(|(n, i)| self.told(n, &i));
        told.zip(0..).map(|((step, what), seq)| Entry { thread: self.thread, stop: self.stop, ..Entry::of(seq, self.spot(self.ips[step]), what) })
    }

    fn told(&self, n: usize, i: &Instruction) -> Vec<(usize, What)> {
        let mut out = vec![];
        let next = self.state(n + 1).map(|r| r[IP]);
        match i.flow_control() {
            FlowControl::ConditionalBranch if i.near_branch_target() != i.next_ip() => {
                if let Some(ip) = next.filter(|ip| *ip == i.next_ip() || *ip == i.near_branch_target()) {
                    out.push((n, What::Branch { taken: ip != i.next_ip() }));
                }
            }
            FlowControl::IndirectBranch | FlowControl::IndirectCall => {
                let name = self.blind(n).map(Into::into);
                out.extend(self.target(n, i).map(|to| (n, What::Went { to: self.spot(to), name })));
            }
            _ => {}
        }
        // A repeated instruction would tell the same thousands of times, and what ran unseen is not its doing.
        if i.has_rep_prefix() || i.has_repne_prefix() || self.blind(n).is_some() {
            return out;
        }
        let r = self.registers(n);
        let base = i.memory_base();
        let plain = base.is_gpr() && i.memory_index() == Register::None;
        let by = if base.size() == 8 { i.memory_displacement64() as i64 } else { i.memory_displacement32() as i32 as i64 };
        let from = |at: u64| (plain && r[base.full_register().number()].wrapping_add_signed(by) == at).then(|| (base.number() as u8, by));
        let access = |write, at: u64, size, old, new| What::Access { write, size, address: at, to: Some(self.spot(at)).filter(|s| s.module != Spot::BARE), base: from(at), frame: None, old, new, writer: Writer::Known };
        out.extend(self.reads(n).iter().map(|&(at, value, size)| (n, access(false, at, size, None, value))));
        let number = |b: &[u8]| b.iter().take(8).rfold(0, |v, b| v << 8 | *b as u64);
        out.extend(self.writes(n..n + 1).iter().map(|w| (n, access(true, w.at, w.new.len().min(64) as u8, Some(number(&w.old)), number(&w.new)))));
        out
    }
}

/// A page as it was, and which of its bytes are set and which of them are certain.
struct Sheet {
    bytes: [u8; PAGE as usize],
    set: [u64; 64],
    sure: [u64; 64],
    /// What the nearest step before it, and the nearest one ahead, have to do with them has been looked at.
    met: [[u64; 64]; 2],
}

/// Memory at a step of a recording, as far as it tells.
pub struct Then {
    sheets: HashMap<u64, Box<Sheet>>,
    /// Whatever it does not tell is as it is now.
    whole: bool,
}

impl Then {
    fn sheet(&mut self, page: u64) -> &mut Sheet {
        match self.sheets.entry(page) {
            hash_map::Entry::Occupied(e) => e.into_mut(),
            hash_map::Entry::Vacant(e) => e.insert(Box::new(Sheet { bytes: [0; PAGE as usize], set: [0; 64], sure: [0; 64], met: [[0; 64]; 2] })),
        }
    }

    fn set(&mut self, at: u64, bytes: &[u8], sure: bool) {
        for (va, b) in (at..).zip(bytes) {
            let (s, i) = (self.sheet(va / PAGE), (va % PAGE) as usize);
            s.bytes[i] = *b;
            s.set[i / 64] |= 1 << (i % 64);
            s.sure[i / 64] |= (sure as u64) << (i % 64);
        }
    }

    /// What the step nearest to it, ahead or before, found or left there. If those two do not agree although
    /// nobody was seen changing it, it is not known when that was.
    fn learn(&mut self, at: u64, bytes: &[u8], ahead: bool, sure: impl Fn(u64) -> bool) {
        for (va, b) in (at..).zip(bytes) {
            let (s, i) = (self.sheet(va / PAGE), (va % PAGE) as usize);
            let (n, bit) = (i / 64, 1 << (i % 64));
            let met = s.met[ahead as usize][n] & bit != 0;
            s.met[ahead as usize][n] |= bit;
            let (known, same) = (s.sure[n] & bit != 0, s.bytes[i] == *b);
            if met || !sure(va) {
                continue;
            }
            if ahead || !known {
                self.set(va, &[*b], true);
            } else if !same {
                self.doubt(va..va + 1);
            }
        }
    }

    /// Somebody may have changed these bytes. What the program has there now says nothing about then.
    fn doubt(&mut self, bytes: Range<u64>) {
        for page in pages(&bytes) {
            let Some(s) = self.sheets.get_mut(&page) else { continue };
            for va in bytes.start.max(page * PAGE)..bytes.end.min((page + 1) * PAGE) {
                let i = (va % PAGE) as usize;
                s.sure[i / 64] &= !(1 << (i % 64));
            }
        }
    }

    /// Memory that is as it was then, sorted. `None`: all of it.
    pub fn known(&self) -> Option<Vec<Range<u64>>> {
        if self.whole {
            return None;
        }
        let mut pages: Vec<_> = self.sheets.iter().collect();
        pages.sort_unstable_by_key(|p| p.0);
        let mut out: Vec<Range<u64>> = vec![];
        for (page, s) in pages {
            for i in (0..PAGE as usize).filter(|i| s.sure[i / 64] >> (i % 64) & 1 != 0) {
                let va = page * PAGE + i as u64;
                match out.last_mut() {
                    Some(r) if r.end == va => r.end += 1,
                    _ => out.push(va..va + 1),
                }
            }
        }
        Some(out)
    }

    /// What is told of these bytes, on top of what `under` has there now.
    pub fn read(&self, va: u64, out: &mut [u8], under: &dyn Memory) -> usize {
        let there = under.read(va, out);
        let mut n = 0;
        while n < out.len() {
            let at = va.wrapping_add(n as u64);
            let i = (at % PAGE) as usize;
            match self.sheets.get(&(at / PAGE)).filter(|s| s.set[i / 64] >> (i % 64) & 1 != 0) {
                Some(s) => out[n] = s.bytes[i],
                None if n >= there => break,
                None => {}
            }
            n += 1;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_found_by_address_and_writes_by_step() {
        let step = |ip, n: u8| StepOf { ip, writes: (0..n).map(|i| (0x100 + i as u64, [0].into(), [i].into())).collect(), ..Default::default() };
        let r = Recording::of(Arch::X64, Arc::new([]), 7, vec![step(1, 0), step(2, 2), step(1, 1), step(3, 0)], Ended::Returned);
        assert_eq!((r.len(), r.thread(), r.ended()), (4, 7, &Ended::Returned));
        assert_eq!((r.at(1), r.at(9)), (&[0, 2][..], &[][..]));
        assert_eq!(r.writes(0..4).len(), 3);
        assert_eq!(r.writes(2..4).iter().map(|w| w.step).collect::<Vec<_>>(), [2]);
        assert!(r.writes(3..4).is_empty());
        assert_eq!(r.wide(0, Register::XMM0), None);
    }

    /// Whatever is stored, the registers of every step are those that were handed in.
    #[test]
    fn registers_are_those_that_were_handed_in() {
        let mut seed = 7u64;
        let mut state = [0; 18];
        let steps: Vec<StepOf> = (0..1000)
            .map(|n| {
                for _ in 0..n % 4 {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    state[(seed >> 60) as usize + (n % 3) / 2 * 2] = seed;
                }
                StepOf { ip: state[IP], registers: state, ..Default::default() }
            })
            .collect();
        let all: Vec<_> = steps.iter().map(|s| s.registers).collect();
        let r = Recording::of(Arch::X64, Arc::new([]), 1, steps, Ended::Asked);
        assert_eq!((0..r.len()).map(|n| r.registers(n)).collect::<Vec<_>>(), all);
        assert_eq!(r.state(1000), None);
        assert!(r.size() < 1000 * 40, "{}", r.size());
    }

    #[test]
    fn a_vector_register_is_known_around_the_steps_that_name_it() {
        let mut steps = vec![StepOf::default(); 10];
        steps[3].wide = vec![(Register::XMM1, 5)];
        steps[4].wide = vec![(Register::XMM1, 6)];
        steps[6].blind = Some("a system call".into());
        let r = Recording::of(Arch::X64, Arc::new([]), 1, steps, Ended::Asked);
        assert_eq!([0, 3, 4, 6, 7].map(|n| r.wide(n, Register::XMM1)), [Some(5), Some(5), Some(6), Some(6), None]);
    }

    struct Fill;
    impl Memory for Fill {
        fn read(&self, _: u64, out: &mut [u8]) -> usize {
            out.fill(0xEE);
            out.len()
        }
    }

    #[test]
    fn memory_is_what_it_was_or_not_claimed() {
        let write = |at: u64, old: u8, new: u8| (at, [old].into(), [new].into());
        let mut steps = vec![StepOf::default(); 6];
        steps[1].writes = vec![write(0x1000, 1, 2)];
        steps[2].reads = vec![(0x9000, 0x77, 1)];
        // This page has been touched, so what ran unseen is known to have written this and no more.
        steps[3] = StepOf { blind: Some("recv".into()), writes: vec![write(0x1001, 3, 4)], ..Default::default() };
        steps[4].reads = vec![(0x20000, 0x55, 1)];
        steps[5].writes = vec![write(0x1000, 2, 9)];
        let r = Recording::of(Arch::X64, Arc::new([]), 1, steps, Ended::Asked);
        let at = |step: usize, va: u64| {
            let t = r.then(step, true);
            let mut b = [0];
            assert_eq!(t.read(va, &mut b, &Fill), 1);
            (b[0], t.known().is_none_or(|k| k.iter().any(|r| r.contains(&va))))
        };
        assert_eq!([0, 1, 2, 5].map(|s| at(s, 0x1000)), [(1, true), (1, true), (2, true), (2, true)]);
        assert_eq!([0, 3, 4].map(|s| at(s, 0x1001)), [(3, true), (3, true), (4, true)]);
        assert_eq!([0, 3].map(|s| at(s, 0x9000)), [(0x77, true); 2]);
        assert_eq!(at(4, 0x20000), (0x55, true));
        // First seen after the call, which may have put it there.
        assert_eq!(at(3, 0x20000), (0xEE, false));
        // After the call the program is as it is now, unless something has run since.
        assert_eq!(at(4, 0x30000), (0xEE, true));
        assert!(r.then(4, false).known().is_some_and(|k| !k.iter().any(|r| r.contains(&0x30000))));
        let mut b = [0; 4];
        assert_eq!((r.then(1, true).read(0xFFF, &mut b, &()), r.then(1, true).read(0x1000, &mut b, &()), b[..2] == [1, 3]), (0, 2, true));
    }

    /// What was not compared is not known, and neither is what changed without anybody seeing it.
    #[test]
    fn what_was_missed_is_not_claimed() {
        let read = |at: u64, v: u64| StepOf { reads: vec![(at, v, 1)], ..Default::default() };
        let blind = |s: StepOf| StepOf { blind: Some("recv".into()), ..s };
        let mut r = Recording::begin(Arch::X64, 1);
        // 0 and 2 read a byte that the call between them left there, 3 is a call through a pointer beside another value.
        r.push(read(0x1000, 1), &[]);
        r.missed(0x1000..0x1010);
        r.push(blind(StepOf::default()), &[]);
        r.push(read(0x1000, 2), &[]);
        r.push(blind(read(0x5000, 7)), &[]);
        // Between 4 and 6 this one changes by itself.
        r.push(read(0x5008, 3), &[]);
        r.push(StepOf::default(), &[]);
        r.push(read(0x5008, 4), &[]);
        r.leave([0; 18], vec![], [(0x1000, vec![2; 4096].into()), (0x5000, vec![4; 4096].into())], 9);
        r.end(Arc::new([]), Ended::Asked);
        let at = |step: usize, va: u64| {
            let t = r.then(step, false);
            let mut b = [0];
            t.read(va, &mut b, &Fill);
            t.known().unwrap().iter().any(|r| r.contains(&va)).then_some(b[0])
        };
        assert_eq!([0, 1, 2, 6].map(|s| at(s, 0x1000)), [Some(1), Some(1), Some(2), Some(2)]);
        assert_eq!([0, 1, 2].map(|s| at(s, 0x1004)), [None, None, Some(2)]);
        assert_eq!([0, 3, 4, 5, 6].map(|s| at(s, 0x5008)), [None, None, Some(3), None, Some(4)]);
        assert_eq!(r.unwatched(&(0x100F..0x1011), 0..7), Some((1, "recv")));
        assert_eq!(r.unwatched(&(0x1010..0x1011), 0..7), None);
        assert_eq!((r.unwatched(&(0x5000..0x5001), 3..7), r.unwatched(&(0x5000..0x5001), 4..7)), (Some((3, "recv")), None));
        // Two pages, of which one was never compared.
        assert_eq!(r.unwatched(&(0x1FFC..0x2004), 0..7), Some((1, "recv")));
    }

    #[test]
    fn ranges_grow_together() {
        let mut all = vec![];
        for r in [5..6, 1..2, 9..12, 2..5, 20..21] {
            join(&mut all, r);
        }
        all.sort_by_key(|r| r.start);
        assert_eq!(all, [1..6, 9..12, 20..21]);
    }

    /// How fractions are calculated goes back with the registers, and what is on their stack cannot.
    #[test]
    fn the_modes_of_the_processor_go_back() {
        let mut r = Recording::begin(Arch::X64, 1);
        for m in [[0x1F80, 0x27F, 0, 0], [0x1F80, 0x27F, 0, 0], [0x3F80, 0x27F, 0, 0], [0x3F80, 0x27F, 0x3800, 0x80]] {
            r.mode(m);
            r.push(StepOf::default(), &[]);
        }
        r.mode([0x3F80, 0x27F, 0, 0]);
        r.leave([0; 18], vec![], [], 9);
        r.end(Arc::new([]), Ended::Asked);
        assert_eq!([1, 2, 4].map(|n| r.mode_at(n).unwrap()[0]), [0x1F80, 0x3F80, 0x3F80]);
        let back = |n| {
            let Command::Rewind { registers, .. } = r.rewind(n, true) else { panic!() };
            registers.into_iter().filter(|r| MODE.contains(&&*r.0)).collect::<Vec<_>>()
        };
        assert_eq!(back(1), [("mxcsr".into(), 0x1F80), ("fctrl".into(), 0x27F), ("fstat".into(), 0)]);
        assert_eq!(back(2), []);
        assert!(r.goes_back(2, true).is_ok() && r.goes_back(3, true).unwrap_err().contains("floating point stack"));
    }

    /// `call +1; nop` at 0x100, a function at 0x106 that returns.
    #[test]
    fn calls_come_and_go() {
        let mut r = Recording::begin(Arch::X64, 1);
        r.found(vec![Frame { ip: 0x100, sp: 0x800, ret: 0x99, ..Default::default() }, Frame { ip: 0x99, sp: 0x900, ..Default::default() }]);
        for (ip, sp, code) in [(0x100, 0x800, &[0xE8, 1, 0, 0, 0][..]), (0x106, 0x7F8, &[0xC3]), (0x105, 0x800, &[0x90])] {
            let mut registers = [0; 18];
            (registers[3], registers[4], registers[IP]) = (ip, sp, ip);
            r.push(StepOf { ip, registers, ..Default::default() }, code);
        }
        r.end(Arc::new([]), Ended::Asked);
        let calls = |n| r.frames(n).iter().map(|f| (f.ip, f.sp, f.ret)).collect::<Vec<_>>();
        assert_eq!(calls(0), [(0x100, 0x800, 0x99), (0x99, 0x900, 0)]);
        assert_eq!(calls(1), [(0x106, 0x7F8, 0x105), (0x105, 0x800, 0x99), (0x99, 0x900, 0)]);
        assert_eq!((r.frames(1)[1].regs[3], r.frames(1)[1].sure & 9), (0x100, 8), "what a function has to give back");
        assert_eq!(calls(2), [(0x105, 0x800, 0x99), (0x99, 0x900, 0)]);
    }

    #[test]
    fn what_steps_tell_about_the_code() {
        let module = Module { name: "a.exe".into(), base: 0x1000, size: 0x1000, ..Default::default() };
        let mut r = Recording::begin(Arch::X64, 5);
        let mut push = |ip: u64, code: &[u8], reads, writes, blind: Option<&str>| {
            let mut registers = [0; 18];
            (registers[3], registers[IP]) = (0x1800, ip);
            r.push(StepOf { ip, registers, reads, writes, blind: blind.map(Into::into), ..Default::default() }, code);
        };
        // jz +2; mov [rbx+8],eax; call [rbx], which was run over; and one that nothing is known of.
        push(0x1000, &[0x74, 2], vec![], vec![], None);
        push(0x1004, &[0x89, 0x43, 8], vec![], vec![(0x1808, [1, 0, 0, 0].into(), [2, 0, 0, 0].into())], None);
        push(0x1007, &[0xFF, 0x13], vec![(0x1800, 0x7000, 8)], vec![(0x500, [0].into(), [1].into())], Some("recv"));
        push(0x1009, &[], vec![], vec![], None);
        r.end([module].into(), Ended::Asked);
        let all: Vec<Entry> = r.entries().collect();
        assert!(all.iter().enumerate().all(|(n, e)| (e.seq, e.thread) == (n as u64, 5)));
        assert_eq!(all[0].what, What::Branch { taken: true });
        assert!(matches!(all[1].what, What::Access { write: true, size: 4, address: 0x1808, to: Some(Spot { module: 0, offset: 0x808 }), base: Some((3, 8)), old: Some(1), new: 2, .. }), "{:?}", all[1]);
        assert_eq!(all[2].what, What::Went { to: Spot::bare(0x7000), name: Some("recv".into()) });
        assert_eq!((all.len(), all[2].at), (3, Spot { module: 0, offset: 7 }));
    }
}
