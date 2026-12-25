//! Simple instructions that hexed carries out for a thread that has run into an `int3`. The usual way
//! holds every other thread while the one runs its instruction, which takes several times as long.
//!
//! What can fail, waits for something or is not in here is left to the processor.
use super::{
    cpu::{Cpu, Part, RESUME, SP, TRAP},
    engine::Engine,
    run::{Goal, calls},
};
use iced_x86::{Instruction, Mnemonic, OpKind, Register};
use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_EXECUTE_READ, PAGE_READONLY, PAGE_READWRITE};

/// Carry, parity, adjust, zero, sign and overflow.
const STATUS: u32 = 0x8D5;

/// What has to be written: where, what, and how many bytes.
type Store = (u64, u64, usize);

/// Do what `i` does to the registers, and say what it writes. `None`: `cpu` is spoilt and the
/// processor has to do it. `read` gives a pointer if reading it goes unnoticed.
fn carry(i: &Instruction, cpu: &mut Cpu, may_call: bool, read: impl Fn(u64) -> Option<u64>) -> Option<Option<Store>> {
    let size = cpu.arch().ptr_size();
    let value = |cpu: &Cpu, op: u32| match i.op_kind(op) {
        OpKind::Register => cpu.part(i.op_register(op)).filter(|_| i.op_register(op).size() >= 4),
        _ => i.try_immediate(op).ok(),
    };
    // As in the processor, writing 32 bits clears the rest.
    let set = |cpu: &mut Cpu, r: Register, v: u64| {
        (r.is_gpr32() || r.is_gpr64()).then(|| cpu.set_part(r, v))
    };
    let push = |cpu: &mut Cpu, v: u64| {
        let sp = cpu.sp().wrapping_sub(size as u64);
        cpu.set_gpr(SP, sp);
        Some((cpu.sp(), v, size))
    };
    let mut store = None;
    let mut next = i.next_ip();
    match i.mnemonic() {
        Mnemonic::Nop | Mnemonic::Endbr32 | Mnemonic::Endbr64 => {}
        Mnemonic::Jmp if i.is_jmp_short_or_near() => next = i.near_branch_target(),
        Mnemonic::Mov if i.op0_kind() == OpKind::Register => set(cpu, i.op0_register(), value(cpu, 1)?)?,
        // Room for the arguments, where functions begin by putting registers away.
        Mnemonic::Mov if i.op0_kind() == OpKind::Memory && i.op1_kind() == OpKind::Register => {
            let plain = i.memory_base().full_register() == Register::RSP && i.memory_index() == Register::None && i.segment_prefix() == Register::None;
            let at = i.virtual_address(0, 0, |r, _, _| if r == Register::SS { Some(0) } else { cpu.part(r) }).filter(|_| plain)?;
            store = Some((at, value(cpu, 1)?, i.op1_register().size()));
        }
        Mnemonic::Lea => {
            // Where a segment begins has no part in it.
            let at = i.virtual_address(1, 0, |r, _, _| if r.is_segment_register() { Some(0) } else { cpu.part(r) })?;
            set(cpu, i.op0_register(), at)?;
        }
        m @ (Mnemonic::Add | Mnemonic::Sub | Mnemonic::Cmp | Mnemonic::And | Mnemonic::Or | Mnemonic::Xor | Mnemonic::Test) if i.op0_kind() == OpKind::Register => {
            let bits = i.op0_register().size() * 8;
            let mask = u64::MAX >> (64 - bits);
            let (a, b) = (value(cpu, 0)?, value(cpu, 1)? & mask);
            let r = match m {
                Mnemonic::Add => a.wrapping_add(b),
                Mnemonic::Sub | Mnemonic::Cmp => a.wrapping_sub(b),
                Mnemonic::And | Mnemonic::Test => a & b,
                Mnemonic::Or => a | b,
                _ => a ^ b,
            } & mask;
            let (carry, overflow, adjust) = match m {
                Mnemonic::Add => (r < a, !(a ^ b) & (a ^ r), a ^ b ^ r),
                Mnemonic::Sub | Mnemonic::Cmp => (a < b, (a ^ b) & (a ^ r), a ^ b ^ r),
                _ => (false, 0, 0),
            };
            let flags = carry as u32
                | ((r as u8).count_ones() % 2 == 0) as u32 * (1 << 2)
                | adjust as u32 & 1 << 4
                | (r == 0) as u32 * (1 << 6)
                | (r >> (bits - 1) & 1) as u32 * (1 << 7)
                | (overflow >> (bits - 1) & 1) as u32 * (1 << 11);
            if !matches!(m, Mnemonic::Cmp | Mnemonic::Test) {
                set(cpu, i.op0_register(), r)?;
            }
            cpu.set_flags(cpu.flags() & !STATUS | flags);
        }
        Mnemonic::Push if i.stack_pointer_increment() == -(size as i32) && !matches!(i.op0_kind(), OpKind::Memory) => {
            let v = value(cpu, 0)?;
            store = push(cpu, v);
        }
        Mnemonic::Call if may_call && calls(i) && !i.is_call_far() && !i.is_call_far_indirect() => {
            next = match i.op0_kind() {
                OpKind::Register => value(cpu, 0)?,
                OpKind::Memory => {
                    let at = i.virtual_address(0, 0, |r, _, _| if matches!(r, Register::DS | Register::SS) { Some(0) } else { cpu.part(r) })?;
                    read(at)?
                }
                _ => i.near_branch_target(),
            };
            store = push(cpu, i.next_ip());
        }
        _ => return None,
    }
    cpu.set_ip(next);
    cpu.set_flags(cpu.flags() & !RESUME);
    Some(store)
}

impl Engine {
    /// Have done with the `int3` at `at` that `tid` has run into, if that is possible without holding
    /// the others. Nothing wants to stop there. Otherwise a window opens for the thread.
    pub(super) fn carry_out(&mut self, tid: u32, at: u64) {
        if self.window.is_some() || !self.wanted(at) || matches!(self.goal, Goal::Into { thread, .. } if thread == tid) {
            return;
        }
        let Some(cpu) = self.cpu(tid).filter(|c| c.ip() == at && c.flags() & TRAP == 0 && !c.between()) else { return };
        let Some(i) = self.instruction(at) else { return };
        let mut new = (*cpu).clone();
        let may_call = calls(&i) && !self.shadowed();
        let size = self.pointer();
        let read = |at| self.shared.remote.pointer(at, size).filter(|_| self.unnoticed(at, size, false));
        let Some(store) = carry(&i, &mut new, may_call, read) else { return };
        if let Some((to, v, n)) = store
            && !(self.unnoticed(to, n, true) && self.shared.remote.write(to, &v.to_le_bytes()[..n]) == n)
        {
            return;
        }
        let done = self.edit(tid, |c| {
            *c = new;
            Some(Part::General)
        });
        if let Some(t) = self.thread(tid).filter(|_| done) {
            t.passed = None;
        }
    }

    /// Whether these bytes are ordinary memory whose use nobody waits for: not a guard page, and not
    /// watched by the user.
    fn unnoticed(&self, at: u64, len: usize, write: bool) -> bool {
        let remote = &self.shared.remote;
        let end = at.wrapping_add(len as u64);
        let watched = self.slots.iter().flatten().any(|s| !s.executes() && s.address < end && s.address + 8 > at);
        let good = |p| p == PAGE_READWRITE || !write && matches!(p, PAGE_READONLY | PAGE_EXECUTE_READ);
        !watched && at & 0xFFF <= 0x1000 - len as u64 && remote.query(at).is_some_and(|m| m.State == MEM_COMMIT && good(m.Protect)) && !remote.covers(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions};

    /// What functions begin with does not have to hold every thread. That the outcome is right is
    /// compared with the processor in `tests/logs.rs`.
    #[test]
    fn what_functions_begin_with() {
        let carried = |code: &[u8]| {
            let mut cpu = Cpu::default();
            let i = Decoder::with_ip(64, code, 0x1000, DecoderOptions::NONE).decode();
            carry(&i, &mut cpu, true, |_| Some(0x2000)).map(|store| (cpu.ip(), store.is_some()))
        };
        // push rbx; mov [rsp+8],rbx; sub rsp,28; mov rax,rsp; endbr64; jmp
        for (code, next, writes) in [
            (&[0x53][..], 0x1001, true),
            (&[0x48, 0x89, 0x5C, 0x24, 8], 0x1005, true),
            (&[0x48, 0x83, 0xEC, 0x28], 0x1004, false),
            (&[0x48, 0x8B, 0xC4], 0x1003, false),
            (&[0xF3, 0x0F, 0x1E, 0xFA], 0x1004, false),
            (&[0xEB, 0x10], 0x1012, false),
            (&[0xE8, 0, 1, 0, 0], 0x1105, true),
            (&[0xFF, 0x15, 0, 1, 0, 0], 0x2000, true),
        ] {
            assert_eq!(carried(code), Some((next, writes)), "{code:X?}");
        }
        // cmp dword [rip+..],0; lock inc [rcx]; push word; mov [rcx],eax; syscall; ret; mov al,1
        for code in [&[0x83, 0x3D, 0, 1, 0, 0, 0][..], &[0xF0, 0xFF, 0x01], &[0x66, 0x53], &[0x89, 0x01], &[0x0F, 0x05], &[0xC3], &[0xB0, 0x01]] {
            assert_eq!(carried(code), None, "{code:X?}");
        }
    }
}
