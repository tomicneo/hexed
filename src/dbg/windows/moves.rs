//! Going somewhere else than the program would: the other way at a branch, past an instruction, on from
//! another place, back to the user's own code. And keeping a thread from going anywhere.
use super::{
    cpu::{Cpu, Part, SP},
    engine::Engine,
    memory::EXECUTE,
    run::{Goal, Kind, Temp, calls},
    sys,
};
use crate::{
    dbg::What,
    re::eval::Goes,
};
use iced_x86::{FlowControl, Instruction, InstructionInfoFactory, OpAccess, OpKind, Register};
use std::collections::HashSet;
use windows_sys::Win32::System::{
    Memory::MEM_COMMIT,
    Threading::{GetProcessMitigationPolicy, ProcessUserShadowStackPolicy},
};

/// How many instructions are looked through for the end of a function.
const CODE: usize = 4096;

impl Engine {
    /// Run until the selected thread is back in code that does not belong to Windows.
    pub(super) fn run_out(&mut self) {
        let frames = &self.view.frames;
        let own = |ip: u64| self.view.module_at(ip).is_some_and(|m| !sys::of_windows(&m.path));
        let to = match frames.iter().position(|f| own(f.ip)) {
            Some(0) => Err("This is your own code already".to_string()),
            Some(i) => Ok((frames[i].ip, frames[i].sp)),
            None => Err("None of your own code has called this".into()),
        };
        let thread = self.view.thread;
        let planted = to.and_then(|(at, least_sp)| self.plant(Temp { at, thread: Some(thread), least_sp, kind: Kind::Goal }).map_err(|e| format!("Cannot stop in your code: {e}")));
        match planted {
            Ok(()) => self.go(Goal::Until { thread: Some(thread), step: true }, false),
            Err(e) => self.refuse(e),
        }
    }

    /// Send the branch that is next the other way. The flags stay, because the next branch may ask them too.
    pub(super) fn flip_branch(&mut self) {
        let Some((id, _, i)) = self.next_here() else { return };
        let taken = match self.reading(id, i.ip()).map(|r| r.goes) {
            Some(Goes::Jumps { .. }) if i.flow_control() == FlowControl::ConditionalBranch => true,
            Some(Goes::Falls) => false,
            _ => return self.refuse("There is no branch here that could go another way".into()),
        };
        // `loop` counts whichever way it goes.
        let mut info = InstructionInfoFactory::new();
        let counter = info.info(&i).used_registers().iter().find(|r| r.access() == OpAccess::ReadWrite).map(|r| r.register());
        let to = if taken { i.next_ip() } else { i.near_branch_target() };
        self.move_to(id, to, |cpu| {
            if let Some(r) = counter {
                cpu.set_part(r, cpu.part(r).unwrap_or(0).wrapping_sub(1));
            }
        });
        self.tell_as(id, i.ip(), What::Branch { taken: !taken }, true, false);
        self.look_again();
    }

    /// Go on behind the next instruction as if it had run. A call takes its arguments off the stack where
    /// the function would have, and has this result.
    pub(super) fn skip(&mut self, value: Option<u64>, pops: Option<u16>) {
        let Some((id, cpu, i)) = self.next_here() else { return };
        if !calls(&i) {
            self.move_to(id, i.next_ip(), |_| {});
            return self.look_again();
        }
        let what = self.call_of(id, &cpu, &i);
        let pops = if !self.wow() {
            0
        } else if let Some(n) = pops.or_else(|| self.pops_of(&i, &cpu)) {
            n as u64
        } else {
            return self.refuse("hexed cannot tell how many bytes of arguments this function takes off the stack. Say how many to skip it".into());
        };
        self.move_to(id, i.next_ip(), |cpu| {
            cpu.set_gpr(SP, cpu.sp().wrapping_add(pops));
            if let Some(v) = value {
                cpu.set_gpr(0, v);
            }
        });
        if let (Some(what), Some(cpu)) = (what, self.cpu(id)) {
            let call = self.tell_as(id, i.ip(), what, true, false);
            let result = self.result_of(id, &cpu, call);
            self.tell_as(id, i.ip(), result, true, false);
        }
        self.look_again();
    }

    /// Go on from another place.
    pub(super) fn go_on(&mut self, at: u64) {
        let Some((id, cpu, _)) = self.next_one() else { return };
        if !self.shared.remote.query(at).is_some_and(|m| m.State == MEM_COMMIT && m.Protect & EXECUTE != 0) {
            return self.refuse(format!("There is no code at {at:X}"));
        }
        let same = self.function_at(at).is_some_and(|f| self.function_at(cpu.ip()) == Some(f));
        if self.shadowed() && !same {
            return self.refuse("This program is protected by a shadow stack, so it can only go on within the same function".into());
        }
        self.move_to(id, at, |_| {});
        self.look_again();
    }

    /// Keep a thread from running, or no longer. Works while the program runs.
    pub(super) fn hold(&mut self, id: u32, on: bool) {
        let Some(t) = self.thread(id).filter(|t| !t.helper && t.held != on) else { return };
        t.held = on;
        if !self.still && !self.closing() {
            if on && self.window.as_ref().is_none_or(|w| w.thread != id) {
                self.freeze(id);
            } else if !on && self.window.is_none() && !self.pausing {
                // It may stand on a breakpoint that it has yet to get past.
                self.choose();
                self.sync();
            }
        }
        self.show_threads();
    }

    /// The same if it is sure that this is where the thread stands.
    fn next_here(&mut self) -> Option<(u32, Cpu, Instruction)> {
        if self.behind(self.view.thread).is_some() {
            self.refuse("The thread is still busy with the breakpoint just before this. Step once first".into());
            return None;
        }
        self.next_one()
    }

    /// The selected thread and the instruction it is about to run.
    fn next_one(&mut self) -> Option<(u32, Cpu, Instruction)> {
        let id = self.view.thread;
        let cpu = self.cpu(id)?;
        match self.instruction(cpu.ip()) {
            Some(i) if !self.away(id, &cpu) && !self.throws_at(id, cpu.ip()) => Some((id, (*cpu).clone(), i)),
            Some(_) => {
                self.refuse("The thread is inside Windows. Let it come back first".into());
                None
            }
            None => {
                self.refuse("There is no instruction here".into());
                None
            }
        }
    }

    /// Have a thread go on from somewhere else, with other registers if need be.
    fn move_to(&mut self, id: u32, to: u64, also: impl FnOnce(&mut Cpu)) {
        self.sends(id, to);
        self.edit(id, |cpu| {
            also(cpu);
            cpu.set_ip(to);
            Some(Part::General)
        });
        if !self.save(id) {
            self.remark("Windows did not let the thread go on from there".into());
        }
        self.changed = true;
        self.moved(id);
    }

    /// The user is about to have a thread go on at `to`.
    pub(super) fn sends(&mut self, id: u32, to: u64) {
        let late = self.behind(id).is_some();
        if let Some(t) = self.thread(id).filter(|t| late || t.sent.is_some()) {
            t.sent = Some(to);
        }
    }

    /// A thread stands somewhere else now. Whatever it had met or thrown was where it stood before.
    pub(super) fn moved(&mut self, id: u32) {
        self.passes = false;
        if let Some(t) = self.thread(id) {
            (t.passed, t.unmet, t.owed) = (None, None, None);
        }
        self.put_at_gate(id);
    }

    /// Show the thread as it is after a change.
    pub fn look_again(&mut self) {
        let id = self.view.thread;
        if let Some(t) = self.thread(id) {
            t.shown = t.live.clone();
        }
        self.look_at_selected();
        self.publish();
    }

    /// Say why nothing is done.
    fn refuse(&mut self, why: String) {
        self.remark(why);
        self.publish();
    }

    /// Bytes of arguments that a 32-bit function takes off the stack itself, which its `ret` says.
    fn pops_of(&self, call: &Instruction, cpu: &Cpu) -> Option<u16> {
        let goal = |i: &Instruction| match i.op0_kind() {
            OpKind::Register => cpu.part(i.op0_register()),
            OpKind::Memory => i.virtual_address(0, 0, |r, _, _| if r.is_segment_register() { Some(0) } else { cpu.part(r) }).and_then(|at| self.shared.remote.pointer(at, 4)),
            _ => Some(i.near_branch_target()),
        };
        let mut open = vec![goal(call)?];
        let mut seen = HashSet::new();
        while let Some(at) = open.pop() {
            if seen.len() > CODE {
                return None;
            }
            let Some(i) = self.instruction(at).filter(|_| seen.insert(at)) else { continue };
            match i.flow_control() {
                FlowControl::Return => return Some(if i.op_count() > 0 { i.immediate16() } else { 0 }),
                FlowControl::ConditionalBranch => open.extend([i.near_branch_target(), i.next_ip()]),
                FlowControl::UnconditionalBranch => open.push(i.near_branch_target()),
                // Through a pointer that stays the same, such as that of an import. Other registers are not known by now.
                FlowControl::IndirectBranch if i.op0_kind() == OpKind::Memory && i.memory_base() == Register::None && i.memory_index() == Register::None => open.extend(goal(&i)),
                FlowControl::IndirectBranch | FlowControl::Interrupt | FlowControl::Exception => {}
                _ => open.push(i.next_ip()),
            }
        }
        None
    }

    /// Whether the processor compares every return with a stack of its own, where a call that hexed only
    /// pretends would be missed.
    pub(super) fn shadowed(&self) -> bool {
        *self.shadow.get_or_init(|| {
            let mut policy = 0u32;
            unsafe { GetProcessMitigationPolicy(self.process, ProcessUserShadowStackPolicy, &raw mut policy as _, size_of_val(&policy)) != 0 && policy & 1 != 0 }
        })
    }
}
