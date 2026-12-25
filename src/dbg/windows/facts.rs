//! What a step gives away for nothing: the way a branch went, where a pointer led, what was read and
//! written, and a call that was stepped over with its arguments and result.
//!
//! An instruction is looked at before it runs, because afterwards the addresses it used may be gone,
//! and again when it is done.
use super::{
    cpu::{Cpu, SP},
    engine::Engine,
    regions,
    run::{calls, repeats},
};
use crate::{
    dbg::{Access, Region, RegionKind, What, Writer, journal::text},
    re::{
        call::Sig,
        eval::{self, Naming, Reading, Values},
        seen::Kinds,
    },
};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, InstructionInfoOptions, Mnemonic, OpAccess, OpKind, Register};
use std::{ops::Range, sync::Arc};
use windows_sys::Win32::System::Memory::MEM_COMMIT;

/// Bytes of a text that are looked at.
const TEXT: usize = 256;
/// So far a call leads ahead at most for what it passes over to be looked at.
const BETWEEN: u64 = 0x1000;

/// One instruction that is about to run.
pub struct Stepped {
    thread: u32,
    code: Instruction,
    touches: Vec<Touch>,
}

struct Touch {
    write: bool,
    /// Whether it writes may depend, as with `cmpxchg`.
    maybe: bool,
    address: u64,
    size: u8,
    base: Option<(u8, i64)>,
    frame: Option<i32>,
    old: u64,
}

/// A call that is being stepped over.
pub struct Called {
    thread: u32,
    at: u64,
    /// Where it comes back to, with a stack pointer that is not lower than this.
    next: u64,
    sp: u64,
    /// The entry that says it was made, and its text until the program moves.
    seq: u64,
    what: Option<What>,
}

impl Engine {
    /// `tid` is about to run `code`, and nothing else.
    pub fn before_step(&mut self, tid: u32, cpu: &Cpu, code: Instruction) {
        self.stepped = None;
        // A recording keeps all of this itself, and repeated instructions would tell it every time.
        if self.recorder.is_some() || code.has_rep_prefix() || code.has_repne_prefix() {
            return;
        }
        let mut info = InstructionInfoFactory::new();
        let info = info.info_options(&code, InstructionInfoOptions::NO_REGISTER_USAGE);
        let size = code.memory_size().size();
        let mut touches = vec![];
        for op in (0..code.op_count()).filter(|_| (1..=64).contains(&size)) {
            let memory = !matches!(
                code.op_kind(op),
                OpKind::Register | OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64 | OpKind::FarBranch16 | OpKind::FarBranch32
            ) && code.try_immediate(op).is_err();
            let (write, maybe) = match info.op_access(op) {
                OpAccess::Read | OpAccess::CondRead => (false, false),
                OpAccess::Write | OpAccess::ReadWrite => (true, false),
                OpAccess::CondWrite | OpAccess::ReadCondWrite => (true, true),
                _ => continue,
            };
            let Some(address) = code.virtual_address(op, 0, |r, _, _| self.address_part(tid, cpu, r)).filter(|_| memory) else { continue };
            let Some(old) = self.value_at(address, size) else { continue };
            let base = if code.op_kind(op) == OpKind::Memory { self.counted(tid, cpu, &code, address) } else { None };
            touches.push(Touch { write, maybe, address, size: size as u8, base, frame: self.in_frame(address), old });
        }
        self.stepped = Some(Stepped { thread: tid, code, touches });
    }

    /// The register that an instruction counts from, and how far it is from there to `address`, which lies
    /// in what the instruction uses. Nothing if anything else takes part.
    fn counted(&self, tid: u32, cpu: &Cpu, i: &Instruction, address: u64) -> Option<(u8, i64)> {
        let base = Some(i.memory_base()).filter(|b| b.is_gpr() && i.memory_index() == Register::None)?;
        let (by, mask) = if base.size() == 8 { (i.memory_displacement64() as i64, u64::MAX) } else { (i.memory_displacement32() as i32 as i64, u32::MAX as u64) };
        let inside = address.wrapping_sub(self.address_part(tid, cpu, base)?.wrapping_add(by as u64)) & mask;
        (inside < i.memory_size().size() as u64).then_some((base.number() as u8, by + inside as i64))
    }

    /// The instruction is done.
    pub fn after_step(&mut self, tid: u32) {
        let Some(s) = self.stepped.take_if(|s| s.thread == tid) else { return };
        let Some(ip) = self.cpu(tid).map(|c| c.ip()) else { return };
        let (at, next) = (s.code.ip(), s.code.next_ip());
        match s.code.flow_control() {
            // One that leads to the next instruction does not say which way it went.
            FlowControl::ConditionalBranch if s.code.near_branch_target() != next && (ip == next || ip == s.code.near_branch_target()) => {
                self.tell(tid, at, What::Branch { taken: ip != next });
            }
            FlowControl::IndirectBranch | FlowControl::IndirectCall => {
                let what = What::Went { to: self.spot(ip), name: self.export_name(ip) };
                self.tell(tid, at, what);
            }
            _ => {}
        }
        for t in s.touches {
            let Some(new) = self.value_at(t.address, t.size.into()) else { continue };
            let write = t.write && !(t.maybe && new == t.old);
            let to = Some(self.spot(t.address)).filter(|s| s.module(&self.known).is_some());
            let (old, new) = if write { (Some(t.old), new) } else { (None, t.old) };
            self.tell(tid, at, What::Access { write, size: t.size, address: t.address, to, base: t.base, frame: t.frame, old, new, writer: Writer::Known });
        }
    }

    /// `tid` is about to call something and to stop behind it.
    pub fn before_call(&mut self, tid: u32, cpu: &Cpu, code: &Instruction) {
        let what = self.call_of(tid, cpu, code);
        self.called = what.map(|what| Called { thread: tid, at: code.ip(), next: code.next_ip(), sp: cpu.sp(), seq: 0, what: Some(what) });
    }

    /// The call that `tid` is about to make.
    pub fn call_of(&mut self, tid: u32, cpu: &Cpu, code: &Instruction) -> Option<What> {
        let target = match code.op0_kind() {
            OpKind::Register => self.address_part(tid, cpu, code.op0_register()),
            OpKind::Memory => code.virtual_address(0, 0, |r, _, _| self.address_part(tid, cpu, r)).and_then(|at| self.value_at(at, self.pointer())),
            _ => Some(code.near_branch_target()).filter(|t| *t != 0),
        }?;
        Some(self.called_with(cpu, target, cpu.sp()))
    }

    /// The call that has just led to `at`.
    pub fn entered(&mut self, cpu: &Cpu, at: u64) -> What {
        self.called_with(cpu, at, cpu.sp() + self.pointer() as u64)
    }

    /// A call with what it is given, before its return address goes on the stack at `sp`.
    fn called_with(&mut self, cpu: &Cpu, target: u64, sp: u64) -> What {
        let size = self.pointer();
        let slot = |i: usize| self.value_at(sp + (i * size) as u64, size).unwrap_or(0);
        // The first four are in registers, with room for them on the stack all the same.
        let args: [u64; 6] = std::array::from_fn(|i| if size == 8 { [1, 2, 8, 9].get(i).map_or_else(|| slot(i), |r| cpu.gpr(*r)) } else { slot(i) });
        let told = args.map(|v| self.kind(v));
        let texts = told.iter().zip(0u8..).filter_map(|((_, t), i)| Some((i, t.clone()?))).collect();
        What::Call { to: self.spot(target), name: self.export_name(target), args, kinds: told.map(|k| k.0), texts }
    }

    /// What a call gives back that `tid` returns from now.
    pub fn result_of(&mut self, tid: u32, cpu: &Cpu, call: u64) -> What {
        let value = cpu.gpr(0);
        let teb = self.thread(tid).map_or(0, |t| t.teb);
        let error = self.value_at(teb + if self.wow() { 0x34 } else { 0x68 }, 4).unwrap_or(0) as u32;
        What::Return { call, value, kind: self.kind(value).0, error }
    }

    /// What was under way has ended in some other way.
    pub fn forget_step(&mut self) {
        (self.stepped, self.called) = (None, None);
    }

    /// The program moves on: what is called now belongs to the stop that comes next.
    pub fn tell_call(&mut self) {
        let Some(mut c) = self.called.take() else { return };
        if let Some(what) = c.what.take() {
            c.seq = self.seq;
            self.tell(c.thread, c.at, what);
        }
        self.called = Some(c);
    }

    /// `tid` has got to `at`, which may be behind the call.
    pub fn after_call(&mut self, tid: u32, at: u64) {
        if self.called.as_ref().is_none_or(|c| (c.thread, c.next) != (tid, at)) {
            return;
        }
        let Some(cpu) = self.cpu(tid) else { return };
        let Some(c) = self.called.take_if(|c| cpu.sp() >= c.sp) else { return };
        let what = self.result_of(tid, &cpu, c.seq);
        self.tell(tid, c.at, what);
    }

    // ---- what a watch or a log without a text says

    /// The values that the instruction at `at` uses, for want of anything better to log.
    pub fn values_here(&self, tid: u32, at: u64) -> String {
        let mut out: Vec<String> = vec![];
        for o in self.reading(tid, at).map_or(vec![], |r| r.operands) {
            if let Some(v) = o.value {
                let one = format!("{} = {v:X}", o.text);
                if !out.contains(&one) {
                    out.push(one);
                }
            }
        }
        if out.is_empty() { self.locate(at) } else { out.join(", ") }
    }

    /// What the instruction at `at` will do, where `tid` stands.
    pub fn reading(&self, tid: u32, at: u64) -> Option<Reading> {
        let cpu = self.threads.iter().find(|t| t.id == tid)?.live.clone()?;
        let mut code = [0; 15];
        let n = self.shared.remote.peek(at, &mut code);
        eval::read(&code[..n], at, self.pointer() as u32 * 8, &Here { e: self, tid, cpu: &cpu }, &NoNames)
    }

    /// Remember what is in watched memory, to have the old value once it changes.
    pub fn learn_watched(&mut self) {
        for i in 0..self.points.len() {
            let p = &self.points[i];
            let watched = p.spec.trigger.slot().filter(|(access, _)| *access != Access::Execute).zip(p.address);
            self.points[i].seen = watched.and_then(|((_, size), at)| self.value_at(at, size.into()));
        }
    }

    /// `tid` has just touched what the breakpoint with this id watches. Tells so, unless a step did.
    pub fn tell_access(&mut self, id: u32, tid: u32) {
        let Some(i) = self.points.iter().position(|p| p.id == id) else { return };
        let p = &self.points[i];
        let (Some((access, size)), Some(address), old) = (p.spec.trigger.slot(), p.address, p.seen) else { return };
        let Some(new) = self.value_at(address, size.into()) else { return };
        self.points[i].seen = Some(new);
        let Some(cpu) = self.cpu(tid) else { return };
        if self.stepped.as_ref().is_some_and(|s| s.thread == tid && s.touches.iter().any(|t| t.address < address + size as u64 && t.address + t.size as u64 > address)) {
            return;
        }
        let found = self.toucher(tid, &cpu, address..address + size as u64);
        let write = access == Access::Write || old != Some(new) || found.as_ref().is_some_and(|f| f.1);
        let (at, writer) = found.map_or((cpu.ip(), Writer::JustBefore), |f| (f.0, Writer::Known));
        let to = Some(self.spot(address)).filter(|s| s.module(&self.known).is_some());
        let (old, frame) = (old.filter(|_| write), self.in_frame(address));
        let base = found.and_then(|f| self.counted(tid, &cpu, &self.instruction(f.0)?, address));
        let short = self.fell_short(address);
        self.tell_as(tid, at, What::Access { write, size, address, to, base, frame, old, new, writer }, false, short);
    }

    /// The instruction that has just touched some memory, and whether it writes. The processor tells
    /// only where the thread is now, so it counts only if the address it uses really is there.
    fn toucher(&mut self, tid: u32, cpu: &Cpu, bytes: Range<u64>) -> Option<(u64, bool)> {
        let (ip, size) = (cpu.ip(), self.pointer() as u64);
        let there = |at: u64, n: usize| at < bytes.end && at.wrapping_add(n as u64) > bytes.start;
        // Still at it, or a call has written where to go on.
        if let Some(i) = self.instruction(ip).filter(repeats) {
            return self.touches(tid, cpu, &i, there).map(|w| (ip, w));
        }
        let read = |va: u64, out: &mut [u8]| self.shared.remote.peek(va, out);
        if there(cpu.sp(), size as usize)
            && let Some(ret) = self.value_at(cpu.sp(), size as usize)
            && let Some(i) = call_before(&read, ret, size as u32 * 8)
            && self.leads_to(&i, ip)
        {
            return Some((i.ip(), true));
        }
        // From where instructions are known to begin.
        let start = self.function_at(ip).filter(|s| *s < ip).or_else(|| self.padding_before(ip))?;
        let mut code = vec![0; (ip - start).min(1 << 16) as usize];
        let n = self.shared.remote.peek(start, &mut code);
        let last = Decoder::with_ip(size as u32 * 8, &code[..n], start, DecoderOptions::NONE).into_iter().last().filter(|i| i.next_ip() == ip && !i.is_invalid())?;
        self.touches(tid, cpu, &last, there).map(|w| (last.ip(), w))
    }

    /// Whether an instruction that is done has touched some memory, and if so, whether by writing.
    fn touches(&self, tid: u32, cpu: &Cpu, i: &Instruction, there: impl Fn(u64, usize) -> bool) -> Option<bool> {
        let size = i.memory_size().size();
        if i.is_stack_instruction() && i.stack_pointer_increment() < 0 && there(cpu.sp(), -i.stack_pointer_increment() as usize) {
            return Some(true);
        }
        let mut info = InstructionInfoFactory::new();
        let info = info.info_options(i, InstructionInfoOptions::NO_REGISTER_USAGE);
        (0..i.op_count()).find_map(|op| {
            let write = match info.op_access(op) {
                OpAccess::Read | OpAccess::CondRead => false,
                OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite | OpAccess::ReadCondWrite => true,
                _ => return None,
            };
            let at = i.virtual_address(op, 0, |r, _, _| self.address_part(tid, cpu, r))?;
            // A string instruction has moved on already.
            let back = if !i.is_string_instruction() { 0 } else if cpu.flags() & (1 << 10) != 0 { size as u64 } else { (size as u64).wrapping_neg() };
            (i.op_kind(op) != OpKind::Register && there(at.wrapping_add(back), size)).then_some(write)
        })
    }

    /// The end of the last `int3`s before `ip` that fill up space between functions.
    pub fn padding_before(&self, ip: u64) -> Option<u64> {
        let start = ip.saturating_sub(0x1000).max(self.shared.remote.query(ip)?.BaseAddress as u64);
        let mut code = vec![0; (ip - start) as usize];
        let n = self.shared.remote.peek(start, &mut code);
        code[..n].windows(2).rposition(|w| w == [0xCC, 0xCC]).map(|i| start + i as u64 + 2)
    }

    /// Whether a call gets to `at`, by itself or through a jump. Always, if it says so only when it runs.
    pub fn leads_to(&self, call: &Instruction, at: u64) -> bool {
        let mut to = call.near_branch_target();
        for _ in 0..3 {
            if to == 0 || to == at {
                return true;
            }
            match self.instruction(to) {
                Some(i) if i.is_jmp_short_or_near() || i.is_jmp_near_indirect() => to = i.near_branch_target(),
                _ => return false,
            }
        }
        false
    }

    /// Whether a function at `to` can be waited for at `next`, behind the call. Code that was written by hand
    /// sometimes calls only to learn where it is, or where the text behind the call is.
    pub fn comes_back(&self, to: u64, next: u64) -> bool {
        if self.instruction(to).is_some_and(|i| i.mnemonic() == Mnemonic::Pop) {
            return false;
        }
        // Between the call and a function shortly behind it the code has to end, or else it is none.
        let Some(between) = to.checked_sub(next).filter(|n| *n <= BETWEEN) else { return true };
        let mut code = vec![0; between as usize];
        let n = self.shared.remote.peek(next, &mut code);
        let ends = |i: Instruction| matches!(i.flow_control(), FlowControl::Return | FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Interrupt | FlowControl::Exception);
        Decoder::with_ip(self.pointer() as u32 * 8, &code[..n], next, DecoderOptions::NONE).into_iter().take_while(|i| !i.is_invalid()).any(ends)
    }

    /// Value of a register that takes part in an address. Segments are where they begin.
    pub(super) fn address_part(&self, tid: u32, cpu: &Cpu, r: Register) -> Option<u64> {
        let teb = || self.threads.iter().find(|t| t.id == tid).map(|t| t.teb);
        match r {
            Register::ES | Register::CS | Register::SS | Register::DS => Some(0),
            Register::GS if !self.wow() => teb(),
            Register::FS if self.wow() => teb(),
            _ => cpu.part(r),
        }
    }

    /// The first eight bytes of something. The program is held, so covered pages can be read too.
    pub(super) fn value_at(&self, va: u64, size: usize) -> Option<u64> {
        let (mut b, n) = ([0; 8], size.min(8));
        (self.shared.remote.peek(va, &mut b[..n]) == n).then(|| u64::from_le_bytes(b))
    }

    /// Where an address on the stack is, from the stack pointer that the innermost function got.
    fn in_frame(&self, va: u64) -> Option<i32> {
        let [f, up, ..] = &self.view.frames[..] else { return None };
        let size = self.pointer() as u64;
        self.region(va).filter(|r| r.kind == RegionKind::Stack && r.range.contains(&up.sp))?;
        // It is where the return address is. 32-bit functions may take their arguments with them.
        let mut b = [0; 128];
        let b = &mut b[..16 * size as usize];
        let start = up.sp.checked_sub(b.len() as u64)?;
        if self.shared.remote.peek(start, b) < b.len() {
            return None;
        }
        let ret = &f.ret.to_le_bytes()[..size as usize];
        let entry = start + b.chunks_exact(size as usize).rposition(|v| v == ret)? as u64 * size;
        i32::try_from(va.wrapping_sub(entry) as i64).ok()
    }

    /// The memory around an address: as it was at the last stop, or else as it is.
    fn region(&self, va: u64) -> Option<Region> {
        let i = self.view.regions.partition_point(|r| r.range.end <= va);
        let known = self.view.regions.get(i).filter(|r| r.range.contains(&va)).cloned();
        known.or_else(|| self.shared.remote.query(va).filter(|m| m.State == MEM_COMMIT).map(|m| regions::region(&m, RegionKind::Private)))
    }

    /// What kind of thing a value is, and the text it points to.
    fn kind(&mut self, v: u64) -> (Kinds, Option<String>) {
        let signed = if self.wow() { v as i32 as i64 } else { v as i64 };
        if v == 0 {
            return (Kinds::of(Kinds::ZERO), None);
        }
        if (-0x1_0000..0x1_0000).contains(&signed) {
            return (Kinds::of(Kinds::SMALL), None);
        }
        let stacks = self.threads.iter().flat_map(|t| t.stacks.iter().cloned());
        let Some(r) = self.regions.at(&self.shared.remote, stacks, v).filter(|r| r.read) else { return (Kinds::UNKNOWN, None) };
        let place = match r.kind {
            _ if r.exec => Kinds::CODE,
            RegionKind::Image => Kinds::DATA,
            RegionKind::Stack => Kinds::STACK,
            RegionKind::Heap => Kinds::HEAP,
            RegionKind::Mapped | RegionKind::Private => 0,
        };
        let mut b = [0; TEXT];
        let n = if r.exec { 0 } else { self.shared.remote.peek(v, &mut b) };
        match text(&b[..n]) {
            Some((bit, t)) => (Kinds::of(place | bit), Some(t)),
            None => (Kinds::of(place), None),
        }
    }

    pub(super) fn export_name(&mut self, va: u64) -> Option<Arc<str>> {
        let base = self.view.module_at(va)?.base;
        self.exports(base).name((va - base) as u32)
    }
}

/// A thread at one instruction, for `eval`.
struct Here<'a> {
    e: &'a Engine,
    tid: u32,
    cpu: &'a Cpu,
}

impl Values for Here<'_> {
    fn register(&self, r: Register) -> Option<u64> {
        self.e.address_part(self.tid, self.cpu, r)
    }
    fn flags(&self) -> Option<u32> {
        Some(self.cpu.flags())
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.e.shared.remote.peek(va, out)
    }
}

/// Names are for whoever reads the log.
struct NoNames;

impl Naming for NoNames {
    fn name(&self, _: u64) -> Option<String> {
        None
    }
    fn field(&self, _: u64, _: u8, _: i64) -> Option<String> {
        None
    }
    fn sig(&self, _: u64) -> Option<Arc<Sig>> {
        None
    }
}

/// Whether a call can have come back to `at`.
pub fn behind_call(read: &dyn Fn(u64, &mut [u8]) -> usize, at: u64, bits: u32) -> bool {
    call_before(read, at, bits).is_some()
}

/// The call that ends where `at` begins, if there can be one.
pub fn call_before(read: &dyn Fn(u64, &mut [u8]) -> usize, at: u64, bits: u32) -> Option<Instruction> {
    let mut code = [0; 7];
    let from = at.checked_sub(7).filter(|_| at > 0xFFFF)?;
    if read(from, &mut code) < code.len() {
        return None;
    }
    [5, 6, 2, 3, 7, 4].into_iter().find_map(|n| {
        let i = Decoder::with_ip(bits, &code[7 - n..], at - n as u64, DecoderOptions::NONE).decode();
        (i.len() == n && calls(&i)).then_some(i)
    })
}

/// The stack pointer in the order of `Cpu::gpr`, which is that of iced.
const _: () = assert!(SP == Register::RSP as usize - Register::RAX as usize);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_recognised() {
        let wide: Vec<u8> = "C:\\a.txt\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(text(&wide), Some((Kinds::WIDE, "C:\\a.txt".into())));
        assert_eq!(text(b"abc\0\xFF"), Some((Kinds::TEXT, "abc".into())));
        assert_eq!(text("gr\u{FC}n\0".as_bytes()), Some((Kinds::TEXT, "gr\u{FC}n".into())));
        assert_eq!(text(&"\u{FC}".as_bytes().repeat(9)[..17]), Some((Kinds::TEXT, "\u{FC}".repeat(8))));
        for b in [&b""[..], b"\0", b"a\0", b"a\0\0\0", b"\x01\x02\x03\0", b"\xC4\xE4\xF6\0"] {
            assert_eq!(text(b), None, "{b:?}");
        }
    }
}
