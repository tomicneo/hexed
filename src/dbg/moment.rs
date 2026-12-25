//! The one moment that registers, stack, calls, listing, grid and card all show: now, a stop
//! that is over, or a recorded step.
//!
//! `Debugger::observe` makes the present one, `Debugger::look_at` those of the past.
use super::{Frame, Memory, Module, Past, Reason, Region, Register as Shown, SharedMemory, Status, Thread, View, story};
use crate::{
    core::ask::{Func, Scope, Value},
    re::{call, eval::Values, image::Arch},
};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Register};
use std::{ops::Range, sync::Arc};

/// Longest text that is read for a question, in characters.
const TEXT: usize = 256;
/// The general registers as iced numbers them, in both widths.
const NAMES: [[&str; 16]; 2] = [
    ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "", "", "", "", "", "", "", ""],
    ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"],
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum When {
    #[default]
    Now,
    /// `View::stop` of a stop that is over.
    Stop(u64),
    /// A step of the one recording that is kept.
    Step(u32),
}

#[derive(Clone)]
pub struct Moment {
    pub when: When,
    /// How many stops back it is.
    pub back: u32,
    pub view: Arc<View>,
    pub memory: SharedMemory,
    /// Memory that is as it was then, sorted. `None`: all of it.
    pub known: Option<Vec<Range<u64>>>,
    /// Selected call, 0 being the innermost.
    pub frame: usize,
    /// The stop before of the same thread, for `changed(x)`.
    pub last: Option<Arc<Past>>,
}

impl Moment {
    /// The program as it stands.
    pub fn now(view: Arc<View>, memory: SharedMemory) -> Self {
        Self { when: When::Now, back: 0, view, memory, known: None, frame: 0, last: None }
    }

    /// An earlier stop. Only its registers, calls and a piece of the stack were kept. `now` is the
    /// program as it stands, and `memory` its memory, which nothing may be explained with.
    pub fn past(p: &Past, back: u32, now: &View, memory: SharedMemory, last: Option<Arc<Past>>) -> Self {
        let mut view = View {
            revision: now.revision,
            stop: p.stop,
            status: Status::Stopped(p.reason.clone()),
            pid: now.pid,
            arch: now.arch,
            program: now.program.clone(),
            threads: vec![],
            thread: p.thread,
            registers: p.registers.clone(),
            frames: p.frames.to_vec(),
            modules: p.modules.clone(),
            regions: p.regions.clone(),
            breakpoints: now.breakpoints.clone(),
            looks: now.looks,
            readonly: now.readonly,
        };
        let thread = now.threads.iter().find(|t| t.id == p.thread).cloned();
        view.threads = vec![Thread { id: p.thread, ip: view.ip().unwrap_or(0), ..thread.unwrap_or_default() }];
        let (from, stack) = &p.stack;
        Self {
            when: When::Stop(p.stop),
            back,
            view: Arc::new(view),
            memory: Arc::new(Overlay { from: *from, bytes: stack.clone(), under: memory }),
            known: Some(vec![*from..*from + stack.len() as u64]),
            frame: 0,
            last,
        }
    }

    /// As the innermost call sees it, which is the one that the next instruction belongs to.
    pub fn innermost(&self) -> Self {
        Self { frame: 0, ..self.clone() }
    }

    /// Whether these bytes are what was there at this moment.
    pub fn sure(&self, bytes: Range<u64>) -> bool {
        self.known.as_ref().is_none_or(|k| k.iter().any(|r| r.start <= bytes.start && bytes.end <= r.end))
    }

    pub fn region_at(&self, va: u64) -> Option<&Region> {
        let i = self.view.regions.partition_point(|r| r.range.start <= va).checked_sub(1)?;
        self.view.regions.get(i).filter(|r| r.range.contains(&va))
    }

    /// Leading bytes that are as they were.
    fn fetch(&self, va: u64, out: &mut [u8]) -> usize {
        let n = match &self.known {
            None => out.len(),
            Some(k) => k.iter().find(|r| r.contains(&va)).map_or(0, |r| (r.end - va).min(out.len() as u64) as usize),
        };
        self.memory.read(va, &mut out[..n])
    }
}

/// What was captured of an earlier stop, on top of the present memory.
struct Overlay {
    from: u64,
    bytes: Arc<[u8]>,
    under: SharedMemory,
}

impl Memory for Overlay {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let n = self.under.read(va, out);
        let end = self.from + self.bytes.len() as u64;
        let (a, b) = (va.max(self.from), va.saturating_add(out.len() as u64).min(end));
        if a >= b || a > va + n as u64 {
            return n;
        }
        out[(a - va) as usize..(b - va) as usize].copy_from_slice(&self.bytes[(a - self.from) as usize..(b - self.from) as usize]);
        n.max((b - va) as usize)
    }
}

/// Only what is as it was at this moment.
impl Memory for Moment {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.fetch(va, out)
    }
}

fn bits(arch: Arch) -> u32 {
    arch.ptr_size() as u32 * 8
}

fn number(v: u64, bits: u32) -> Option<Value> {
    Some(Value::Number { v: v.into(), bytes: (bits / 8) as u8 })
}

/// Text of at least 4 characters in ASCII or UTF-16, and whether more of it may follow what was read.
pub fn text(read: &dyn Fn(u64, &mut [u8]) -> usize, va: u64, long: usize) -> Option<(String, bool)> {
    let mut b = vec![0; 2 * long + 2];
    let n = read(va, &mut b);
    let b = &b[..n];
    let plain = |c: u8| (0x20..0x7F).contains(&c) || matches!(c, b'\t' | b'\n' | b'\r');
    let narrow = b.iter().take_while(|&&c| plain(c)).count();
    let wide = b.chunks_exact(2).take_while(|c| c[1] == 0 && plain(c[0])).count();
    // It has to end, or be longer than what was read.
    let (s, len, open): (String, _, _) = if narrow >= 4 && (narrow == n || b[narrow] == 0) {
        (b.iter().take(narrow.min(long)).map(|&c| c as char).collect(), narrow, narrow == n)
    } else if wide >= 4 && (wide == n / 2 || b[wide * 2..].starts_with(&[0, 0])) {
        (b.chunks_exact(2).take(wide.min(long)).map(|c| c[0] as char).collect(), wide, wide == n / 2)
    } else {
        return None;
    };
    Some((s, open || len > long))
}

/// What both kinds of stop answer the same way.
fn ask(what: &Func, x: &Value, with: &dyn Values, bits: u32, modules: &[Module]) -> Option<Value> {
    let Value::Number { v, .. } = *x else { return None };
    match what {
        Func::Arg => number(call::argument(usize::try_from(v).ok()?.checked_sub(1)?, None, true, with, bits)?, bits),
        Func::Text => Some(text(&|va, out| with.read(va, out), v as u64, TEXT).map_or(Value::Nothing, |t| Value::Text(t.0))),
        Func::Module => Some(modules.iter().find(|m| (v as u64).checked_sub(m.base).is_some_and(|d| d < m.size)).map_or(Value::Nothing, |m| Value::Text(m.name.clone()))),
        Func::Field(_) => None,
    }
}

impl Moment {
    /// The selected call, unless that is the innermost, whose registers are those of the thread.
    fn outer(&self) -> Option<&Frame> {
        self.view.frames.get(self.frame).filter(|_| self.frame > 0)
    }

    /// Where the thread and the process have their blocks.
    fn blocks(&self) -> Option<(u64, u64)> {
        let teb = self.view.threads.iter().find(|t| t.id == self.view.thread)?.teb;
        let size = self.view.arch.ptr_size() as usize;
        let mut b = [0; 8];
        (teb != 0 && self.fetch(teb + 12 * size as u64, &mut b[..size]) == size).then(|| (teb, u64::from_le_bytes(b)))
    }

    /// The last error of the thread.
    fn error(&self) -> Option<u64> {
        let teb = self.view.threads.iter().find(|t| t.id == self.view.thread)?.teb;
        let mut b = [0; 4];
        let at = if self.view.arch.ptr_size() == 4 { 0x34 } else { 0x68 };
        (teb != 0 && self.fetch(teb + at, &mut b) == 4).then(|| u32::from_le_bytes(b).into())
    }

    /// What a call gave back, if one has returned since the stop before and nothing ran after it.
    fn result(&self) -> Option<u64> {
        let (p, v) = (self.last.as_ref().filter(|_| self.frame == 0)?, &self.view);
        let (ip, sp, was) = (v.ip()?, v.sp()?, registers(&p.registers));
        let out = p.frames.first().is_some_and(|f| f.ret == ip) && sp > was.sp?;
        let over = || {
            // Code is where it was. Nothing else in the present memory can be relied on.
            let mut b = [0; 15];
            let n = self.memory.read(was.ip?, &mut b);
            let i = Decoder::with_ip(bits(v.arch), &b[..n], was.ip?, DecoderOptions::NONE).decode();
            Some(matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) && i.next_ip() == ip && sp >= was.sp?)
        };
        (matches!(v.status, Status::Stopped(Reason::Step | Reason::Until)) && (out || over() == Some(true))).then(|| v.register(if bits(v.arch) == 32 { "eax" } else { "rax" })).flatten()
    }
}

/// Where a thread was.
struct Was {
    ip: Option<u64>,
    sp: Option<u64>,
}

fn registers(all: &[Shown]) -> Was {
    let of = |names: [&str; 2]| all.iter().find(|r| names.contains(&r.name)).map(|r| r.value as u64);
    Was { ip: of(["rip", "eip"]), sp: of(["rsp", "esp"]) }
}

fn named(all: &[Shown], name: &str) -> Option<Value> {
    all.iter().find(|r| r.name.eq_ignore_ascii_case(name)).map(|r| Value::Number { v: r.value, bytes: r.size })
}

/// A register or part of one, given the whole one.
fn part(r: Register, whole: u64) -> u64 {
    let v = if matches!(r, Register::AH | Register::BH | Register::CH | Register::DH) { whole >> 8 } else { whole };
    if r.size() < 8 { v & ((1 << (r.size() * 8)) - 1) } else { v }
}

fn valued(all: &[Shown], r: Register, bits: u32) -> Option<u64> {
    let whole = if bits == 32 { r.full_register32() } else { r.full_register() };
    let whole = format!("{whole:?}");
    all.iter().find(|r| r.name.eq_ignore_ascii_case(&whole)).map(|x| part(r, x.value as u64))
}

/// As the selected call sees it: of an outer one only those registers are known that its callees
/// have put away or left alone.
impl Scope for Moment {
    fn name(&self, name: &str) -> Option<Value> {
        let bits = bits(self.view.arch);
        let register = match self.outer() {
            None => named(&self.view.registers, name),
            // Known to be a register, and that nobody can say what it was.
            Some(f) => named(&self.view.registers, name).map(|_| match NAMES[(bits == 64) as usize].iter().position(|n| n.eq_ignore_ascii_case(name)) {
                Some(i) if f.sure & 1 << i != 0 => number(f.regs[i], bits).unwrap(),
                _ if ["rip", "eip"].iter().any(|n| n.eq_ignore_ascii_case(name)) => number(f.ip, bits).unwrap(),
                _ if ["rsp", "esp"].iter().any(|n| n.eq_ignore_ascii_case(name)) => number(f.sp, bits).unwrap(),
                _ => Value::Nothing,
            }),
        };
        let word = |v: Option<u64>, bits| Some(v.and_then(|v| number(v, bits)).unwrap_or(Value::Nothing));
        register.or_else(|| match name {
            "thread" => number(self.view.thread.into(), 32),
            "error" => word(self.error(), 32),
            "result" => word(self.result(), bits),
            "teb" => word(self.blocks().map(|b| b.0), bits),
            "peb" => word(self.blocks().map(|b| b.1), bits),
            "caller" => word(story::caller(&self.view, &self.view.frames), bits),
            // Only a breakpoint has these.
            "hits" | "said" => Some(Value::Nothing),
            _ => None,
        })
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.fetch(va, out)
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        // Arguments are found where a function begins, and only the innermost one can be there.
        if *what == Func::Arg && self.frame > 0 {
            return Some(Value::Nothing);
        }
        ask(what, x, self, bits(self.view.arch), &self.view.modules)
    }
    fn before(&self) -> Option<&dyn Scope> {
        self.last.as_deref().filter(|_| self.frame == 0).map(|p| p as &dyn Scope)
    }
}

/// What is left of a stop: the registers, and the stack from the stack pointer on.
impl Scope for Past {
    fn name(&self, name: &str) -> Option<Value> {
        named(&self.registers, name).or_else(|| match name {
            "thread" => number(self.thread.into(), 32),
            "error" | "result" | "hits" | "said" | "caller" | "teb" | "peb" => Some(Value::Nothing),
            _ => None,
        })
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let (from, stack) = &self.stack;
        let there = va.checked_sub(*from).and_then(|at| stack.get(at as usize..)).unwrap_or_default();
        let n = there.len().min(out.len());
        out[..n].copy_from_slice(&there[..n]);
        n
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        ask(what, x, self, self.bits(), &self.modules)
    }
}

impl Past {
    fn bits(&self) -> u32 {
        if self.registers.iter().any(|r| r.name == "eip") { 32 } else { 64 }
    }
}

impl Values for Past {
    fn register(&self, r: Register) -> Option<u64> {
        valued(&self.registers, r, self.bits())
    }
    fn flags(&self) -> Option<u32> {
        self.registers.iter().find(|r| matches!(r.name, "eflags" | "rflags")).map(|r| r.value as u32)
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        Scope::read(self, va, out)
    }
}

/// Also as the selected call sees it. Whoever reads the next instruction asks `innermost`.
impl Values for Moment {
    fn register(&self, r: Register) -> Option<u64> {
        let Some(f) = self.outer() else { return valued(&self.view.registers, r, bits(self.view.arch)) };
        let i = r.full_register();
        if i == Register::RIP {
            return Some(part(r, f.ip));
        }
        if i == Register::RSP {
            return Some(part(r, f.sp));
        }
        (i.is_gpr64() && f.sure & 1 << i.number() != 0).then(|| part(r, f.regs[i.number()]))
    }
    fn flags(&self) -> Option<u32> {
        self.view.register(if bits(self.view.arch) == 32 { "eflags" } else { "rflags" }).filter(|_| self.frame == 0).map(|f| f as u32)
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.fetch(va, out)
    }
    fn missing(&self, va: u64) -> bool {
        // After quick steps the map of memory can be older than the memory.
        self.known.is_none() && !self.view.regions.is_empty() && self.region_at(va).is_none() && self.fetch(va, &mut [0]) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dbg::{Group, Memory, Reason, Register as Shown}, re::image::Arch};

    struct Fill;
    impl Memory for Fill {
        fn read(&self, _: u64, out: &mut [u8]) -> usize {
            out.fill(7);
            out.len()
        }
    }

    #[test]
    fn only_what_is_known_can_be_read() {
        let view = View { registers: vec![Shown { name: "rax", group: Group::General, value: 0x1_0000_0205, size: 8, changed: false }], ..Default::default() };
        let mut m = Moment::now(Arc::new(view), Arc::new(Fill));
        assert!(m.sure(0..u64::MAX));
        assert_eq!(Scope::name(&m, "RAX"), Some(Value::Number { v: 0x1_0000_0205, bytes: 8 }));
        let all = [Register::RAX, Register::EAX, Register::AX, Register::AH, Register::AL].map(|r| m.register(r).unwrap());
        assert_eq!(all, [0x1_0000_0205, 0x205, 0x205, 2, 5]);
        assert_eq!(m.register(Register::RCX), None);
        m.known = Some(vec![0x10..0x18]);
        assert!(m.sure(0x10..0x18) && !m.sure(0x14..0x1C));
        assert_eq!(Scope::read(&m, 0x14, &mut [0; 8]), 4);
        assert_eq!(Scope::read(&m, 0x20, &mut [0; 8]), 0);
    }

    fn reg(name: &'static str, value: u128) -> Shown {
        Shown { name, group: Group::General, value, size: 8, changed: false }
    }

    fn stop(ip: u128, sp: u64, ret: u64, stack: &[u8]) -> Past {
        let frames = [Frame { ip: ip as u64, sp, ret, ..Default::default() }].into();
        Past { stop: 4, thread: 9, reason: Reason::Step, registers: vec![reg("rip", ip), reg("rsp", sp.into()), reg("rcx", 0x5008)], frames, stack: (sp, stack.into()), modules: [].into(), regions: [].into() }
    }

    #[test]
    fn an_earlier_stop_knows_only_what_was_kept() {
        let modules = vec![Module { name: "demo.exe".into(), base: 0x1000, size: 0x100, ..Default::default() }];
        let p = Past { modules: modules.into(), ..stop(0x1000, 0x5000, 0, b"12345678hidden\0\0") };
        let now = View { stop: 7, pid: 5, threads: vec![Thread { id: 9, name: "main".into(), ip: 1, teb: 0x9000, ..Default::default() }], ..Default::default() };
        let m = Moment::past(&p, 3, &now, Arc::new(Fill), None);
        assert_eq!((m.when, m.back, m.view.ip(), &*m.view.threads[0].name, m.view.threads[0].ip), (When::Stop(4), 3, Some(0x1000), "main", 0x1000));
        // The window may show the present memory around it, but nothing is explained with that.
        let mut b = [0; 4];
        assert_eq!((m.memory.read(0x4FFE, &mut b), b), (4, [7, 7, b'1', b'2']));
        assert_eq!((m.memory.read(0x500E, &mut b), b), (4, [0, 0, 7, 7]));
        assert_eq!((Memory::read(&m, 0x4FFE, &mut b), Memory::read(&m, 0x500E, &mut b)), (0, 2));
        assert_eq!(m.name("error"), Some(Value::Nothing), "the block of the thread was not kept");
        let rcx = m.name("rcx").unwrap();
        assert_eq!(m.call(&Func::Text, &rcx), Some(Value::Text("hidden".into())));
        assert_eq!(Scope::call(&p, &Func::Text, &rcx), Some(Value::Text("hidden".into())));
        let at = |v| Value::Number { v, bytes: 8 };
        assert_eq!((m.call(&Func::Module, &at(0x10FF)), m.call(&Func::Module, &at(0x1100))), (Some(Value::Text("demo.exe".into())), Some(Value::Nothing)));
        assert_eq!(m.call(&Func::Text, &at(0x8000)), Some(Value::Nothing));
    }

    #[test]
    fn an_outer_call_has_its_own_registers() {
        let mut regs = [0; 16];
        (regs[3], regs[6]) = (0x1_2345, 0xBAD);
        let frames = vec![Frame { ip: 1, sp: 2, ..Default::default() }, Frame { ip: 0x77, sp: 0x88, regs, sure: 1 << 3, ..Default::default() }];
        let registers = ["rax", "rbx", "rsi", "rsp", "rip", "rflags"].map(|n| reg(n, 5)).into();
        let mut m = Moment::now(Arc::new(View { registers, frames, ..Default::default() }), Arc::new(()));
        assert_eq!((m.register(Register::EBX), m.flags()), (Some(5), Some(5)));
        m.frame = 1;
        let n = |v| Some(Value::Number { v, bytes: 8 });
        assert_eq!(["rbx", "RIP", "rsp"].map(|r| m.name(r)), [n(0x1_2345), n(0x77), n(0x88)]);
        assert_eq!(["rsi", "rax", "rflags"].map(|r| m.name(r)), [const { Some(Value::Nothing) }; 3], "nobody can tell");
        assert_eq!(m.name("nothing"), None);
        assert_eq!([Register::BX, Register::RSP, Register::RIP, Register::RSI].map(|r| m.register(r)), [Some(0x2345), Some(0x88), Some(0x77), None]);
        assert_eq!((m.flags(), m.innermost().register(Register::RBX)), (None, Some(5)));
    }

    /// A call at 0x1000 and nothing at 0x2000.
    struct Calls;
    impl Memory for Calls {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            out.fill(0x90);
            if va == 0x1000 {
                out[..5].copy_from_slice(&[0xE8, 0, 1, 0, 0]);
            }
            out.len()
        }
    }

    #[test]
    fn a_result_is_there_only_right_after_a_call() {
        let at = |ip: u128, sp: u128, reason, last: Past| {
            let view = View { status: Status::Stopped(reason), registers: vec![reg("rax", 42), reg("rip", ip), reg("rsp", sp)], ..Default::default() };
            Moment { last: Some(Arc::new(last)), ..Moment::now(Arc::new(view), Arc::new(Calls)) }.name("result")
        };
        let result = Some(Value::Number { v: 42, bytes: 8 });
        assert_eq!(at(0x1005, 0x5000, Reason::Step, stop(0x1000, 0x5000, 0, &[])), result, "stepped over");
        assert_eq!(at(0x3000, 0x5008, Reason::Step, stop(0x2000, 0x5000, 0x3000, &[])), result, "stepped out");
        for m in [
            at(0x1105, 0x4FF8, Reason::Step, stop(0x1000, 0x5000, 0, &[])),
            at(0x2001, 0x5000, Reason::Step, stop(0x2000, 0x5000, 0x3000, &[])),
            at(0x1005, 0x5000, Reason::Breakpoint(1), stop(0x1000, 0x5000, 0, &[])),
        ] {
            assert_eq!(m, Some(Value::Nothing));
        }
    }

    #[test]
    fn flags_and_the_stop_before_can_be_asked() {
        let reg = |name, group, value| Shown { name, group, value, size: 8, changed: false };
        for (arch, name) in [(Arch::X64, "rflags"), (Arch::X86, "eflags")] {
            let m = Moment::now(Arc::new(View { arch, registers: vec![reg(name, Group::Flags, 0x246)], ..Default::default() }), Arc::new(()));
            assert_eq!(m.flags(), Some(0x246));
            assert!(m.before().is_none());
        }
        let past = Past {
            stop: 1,
            thread: 1,
            reason: Reason::Step,
            registers: vec![reg("rax", Group::General, 5)],
            frames: Box::new([]),
            stack: (0x100, vec![1, 2, 3].into()),
            modules: [].into(),
            regions: [].into(),
        };
        let m = Moment { last: Some(Arc::new(past)), ..Moment::now(Arc::default(), Arc::new(())) };
        let before = m.before().unwrap();
        assert_eq!(before.name("RAX"), Some(Value::Number { v: 5, bytes: 8 }));
        let mut b = [0; 4];
        assert_eq!((before.read(0x101, &mut b), b), (2, [2, 3, 0, 0]));
        assert_eq!((before.read(0xFF, &mut b), before.read(0x103, &mut b)), (0, 0));
    }
}
