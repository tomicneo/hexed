//! Places where the program is held for a moment: its first code, modules that need patching, and
//! system calls. Checks for a debugger get the answer of a program that runs alone, and those that
//! change or fill memory are seen to by `pages`.
use super::{
    cpu::Part,
    engine::{Engine, GO, Next},
    run::{AfterWindow, Kind, Temp},
    sys::Owned,
};
use crate::{
    dbg::{FirstStop, Launch, Memory, Module, Place, Reason, What},
    re::image,
};
use iced_x86::FlowControl;
use std::{collections::HashMap, path::PathBuf};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

/// The end of a system call that somebody waits for.
pub const LEAVE: u16 = u16::MAX;
const PORT_NOT_SET: u32 = 0xC000_0353;
const BAD_HANDLE: u32 = 0xC000_0008;
const NOT_CLOSABLE: u32 = 0xC000_0235;

/// System calls that matter to somebody.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Call {
    AskProcess,
    AskSystem,
    AskThread,
    SetThread,
    NewThread,
    Close,
    Allocate,
    AllocateEx,
    Protect,
    Free,
    Map,
    MapEx,
    Unmap,
    UnmapEx,
    AskMemory,
    WriteMemory,
    Read,
    Write,
    Control,
    AskFile,
    Wait,
}

/// What a system call matters for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum For {
    /// It can tell that there is a debugger.
    Hiding,
    /// Code can appear with it.
    NewCode,
    /// Watched pages can lose their protection with it, or show that it is not their own.
    Pages,
    /// Windows can write into a watched page.
    Watches,
    /// Windows can be done with writing into one.
    Pending,
}

const CALLS: &[(Call, &str, For)] = &[
    (Call::AskProcess, "NtQueryInformationProcess", For::Hiding),
    (Call::AskSystem, "NtQuerySystemInformation", For::Hiding),
    (Call::AskThread, "NtQueryInformationThread", For::Hiding),
    (Call::SetThread, "NtSetInformationThread", For::Hiding),
    (Call::NewThread, "NtCreateThreadEx", For::Hiding),
    (Call::Close, "NtClose", For::Hiding),
    (Call::Allocate, "NtAllocateVirtualMemory", For::NewCode),
    (Call::AllocateEx, "NtAllocateVirtualMemoryEx", For::NewCode),
    (Call::Map, "NtMapViewOfSection", For::NewCode),
    (Call::MapEx, "NtMapViewOfSectionEx", For::NewCode),
    (Call::Unmap, "NtUnmapViewOfSection", For::NewCode),
    (Call::UnmapEx, "NtUnmapViewOfSectionEx", For::NewCode),
    (Call::Protect, "NtProtectVirtualMemory", For::Pages),
    (Call::Free, "NtFreeVirtualMemory", For::Pages),
    (Call::AskMemory, "NtQueryVirtualMemory", For::Pages),
    (Call::WriteMemory, "NtWriteVirtualMemory", For::NewCode),
    (Call::Read, "NtReadFile", For::Watches),
    (Call::Write, "NtWriteFile", For::Watches),
    (Call::Control, "NtDeviceIoControlFile", For::Watches),
    (Call::AskFile, "NtQueryInformationFile", For::Watches),
    (Call::Wait, "NtWaitForSingleObject", For::Pending),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Gate {
    Call(Call),
    /// The program's own code can begin here.
    First,
}

/// A system call that a thread is in.
#[derive(Debug)]
pub struct Under {
    thread: u32,
    /// Where it returns, the stack pointer is the same again.
    sp: u64,
    pub call: Call,
    pub args: [u64; 10],
}

#[derive(Default)]
pub struct Gates {
    /// Address of each gate, whose number is its place in here. 0 is one that is not used any more.
    pub at: Vec<u64>,
    what: HashMap<u64, Gate>,
    under: Vec<Under>,
    /// Gates that have their turn when the program goes on: thread, gate, and where the thread is. It was
    /// stopped there for another reason, and the user is to see it at the call, or it was there before them.
    pub later: Vec<(u32, u16, u64)>,
    /// Threads that believe to be hidden.
    hidden: Vec<u32>,
    #[cfg(test)]
    pub reached: u64,
}

/// The DLL and the export, by name or `#` and number, that a launch of `rundll32` is about.
fn library(l: &Launch) -> Option<(PathBuf, String)> {
    l.program.file_name().filter(|n| n.eq_ignore_ascii_case("rundll32.exe"))?;
    let (dll, rest) = l.arguments.trim_start().strip_prefix('"')?.split_once("\",")?;
    Some((dll.into(), rest.split_whitespace().next()?.into()))
}

/// Start a DLL through `rundll32`, which calls the export that its arguments begin with. Anything else
/// starts as it is.
pub(super) fn hosted(l: Launch) -> Launch {
    if !Headers::of(&l.program).is_some_and(|h| h.library()) {
        return l;
    }
    let folder = if super::sys::file_machine(&l.program) == Some(0x14C) { "SysWOW64" } else { "System32" };
    let windows = std::env::var_os("SystemRoot").map_or_else(|| "C:\\Windows".into(), PathBuf::from);
    Launch {
        arguments: format!("\"{}\",{}", l.program.display(), l.arguments),
        folder: l.folder.or_else(|| l.program.parent().map(Into::into)),
        program: windows.join(folder).join("rundll32.exe"),
        ..l
    }
}

impl Engine {
    fn gate(&mut self, at: u64, what: Gate) -> u16 {
        self.gates.what.insert(at, what);
        let i = self.gates.at.iter().position(|a| *a == at).or_else(|| self.gates.at.iter().position(|a| *a == 0));
        let i = i.unwrap_or_else(|| {
            self.gates.at.push(0);
            self.gates.at.len() - 1
        });
        self.gates.at[i] = at;
        i as u16
    }

    fn drop_gates(&mut self, gone: impl Fn(Gate) -> bool) {
        let old: Vec<u64> = self.gates.what.extract_if(|_, w| gone(*w)).map(|g| g.0).collect();
        for (i, at) in (0..).zip(&mut self.gates.at).filter(|g| old.contains(g.1)).map(|(i, at)| (i, std::mem::take(at))).collect::<Vec<_>>() {
            self.unplant(|t| t.at == at && t.kind == Kind::Gate(i));
        }
    }

    // ---- the first code

    /// Whether this is about a DLL, whose own code is what the first stop means, not that of its host.
    pub(super) fn starts_library(&self) -> bool {
        self.launched.as_ref().is_some_and(|l| library(l).is_some())
    }

    /// See to it that the first code of the program itself stops, for `FirstStop::Code`. The entry
    /// point stops anyway.
    pub(super) fn first_code(&mut self) {
        // What .NET runs before the entry point is its own.
        if self.starts_library() || self.entry().is_none() {
            return;
        }
        if let Some(base) = self.view.modules.first().map(|m| m.base) {
            for at in self.callbacks(base) {
                self.gate(at, Gate::First);
            }
            self.gates_sync();
        }
    }

    /// The functions that the loader calls before the entry point of the module at `base`.
    fn callbacks(&self, base: u64) -> Vec<u64> {
        let remote = &self.shared.remote;
        let size = self.pointer();
        let list = || {
            let table = self.directory(base, 9)?;
            remote.pointer(table + 3 * size as u64, size).filter(|l| *l != 0)
        };
        let Some(list) = list() else { return vec![] };
        (0..64).map_while(|i| remote.pointer(list + i * size as u64, size).filter(|at| *at != 0)).collect()
    }

    /// Address of a data directory of the module at `base`.
    fn directory(&self, base: u64, index: u64) -> Option<u64> {
        let remote = &self.shared.remote;
        let optional = base + remote.u32(base + 0x3C)? as u64 + 24;
        let first = optional + if remote.u16(optional)? == 0x20B { 112 } else { 96 };
        remote.u32(first + index * 8).filter(|rva| *rva != 0).map(|rva| base + rva as u64)
    }

    /// The library that was asked for has loaded: stop at its first code, or at the export.
    fn enter_library(&mut self, m: &Module) {
        let Some(l) = self.launched.as_ref().filter(|l| matches!(l.first_stop, FirstStop::Entry | FirstStop::Code)) else { return };
        let Some((dll, export)) = library(l) else { return };
        if !dll.file_name().is_some_and(|n| n.eq_ignore_ascii_case(&m.name)) {
            return;
        }
        let mut at = vec![];
        if l.first_stop == FirstStop::Code {
            at = self.callbacks(m.base);
            let remote = &self.shared.remote;
            let entry = remote.u32(m.base + 0x3C).and_then(|pe| remote.u32(m.base + pe as u64 + 24 + 16));
            at.extend(entry.filter(|e| *e != 0).map(|e| m.base + e as u64));
        }
        if at.is_empty() {
            at = match export.strip_prefix('#') {
                Some(number) => number.parse().ok().and_then(|n| self.numbered(m.base, n)).into_iter().collect(),
                // It takes the one for wide text before the others.
                None => ["W", "A", ""].iter().filter_map(|x| self.export(&m.name, &format!("{export}{x}")).ok()?).collect(),
            };
        }
        if at.is_empty() {
            return self.remark(format!("{} has no export {export}, so nothing stops there", m.name));
        }
        for at in at {
            self.gate(at, Gate::First);
        }
    }

    /// Address of the export with this number.
    fn numbered(&self, base: u64, number: u32) -> Option<u64> {
        let remote = &self.shared.remote;
        let table = self.directory(base, 0)?;
        let i = number.checked_sub(remote.u32(table + 16)?).filter(|i| remote.u32(table + 20).is_some_and(|n| *i < n))?;
        let rva = remote.u32(base + remote.u32(table + 28)? as u64 + i as u64 * 4)?;
        Some(base + rva as u64).filter(|_| rva != 0)
    }

    // ---- changes at the start

    /// A module has loaded and nothing in it has run: put `Launch::patches` into it.
    pub(super) fn patch_module(&mut self, m: &Module) {
        self.enter_library(m);
        let mine = |p: &crate::dbg::Patch| match &p.place {
            Place::Module(name, rva) if name.eq_ignore_ascii_case(&m.name) => u32::try_from(*rva).ok().map(|rva| (rva, p.clone())),
            _ => None,
        };
        let all: Vec<_> = self.launched.iter().flat_map(|l| &l.patches).filter_map(mine).collect();
        if all.is_empty() {
            return;
        }
        let remote = self.shared.remote.clone();
        let mut fields = image::relocations(&|rva, out| remote.read(m.base + rva, out));
        fields.sort_unstable();
        // In memory the headers say where it is, in the file where it wanted to be.
        let slide = Headers::of(&m.path).and_then(|h| h.base()).map_or(0, |wanted| m.base.wrapping_sub(wanted));
        for (rva, p) in all {
            // Fields that lie across either end change as a whole.
            let (before, len) = (rva.min(8), p.old.len());
            let from = rva - before;
            let mut b = vec![0; before as usize + len + 8];
            let n = remote.read(m.base + from as u64, &mut b);
            b.truncate(n);
            image::slide(&mut b, from, &fields, slide.wrapping_neg());
            let at = m.base + rva as u64;
            match b.get_mut(before as usize..before as usize + len) {
                Some(there) if *there == p.old[..] && p.new.len() == len => there.copy_from_slice(&p.new),
                _ => {
                    self.remark(format!("The change at {} was left out, because other bytes are there than in the file", self.locate(at)));
                    continue;
                }
            }
            image::slide(&mut b, from, &fields, slide);
            if remote.write(m.base + from as u64, &b) == b.len() {
                self.pages.mine.push(at..at + len as u64);
            } else {
                self.remark(format!("The memory at {} cannot be written, so the change there was left out", self.locate(at)));
            }
        }
    }

    // ---- system calls

    /// The thread is gone, and another one can get its number.
    pub(super) fn forget_gates(&mut self, tid: u32) {
        self.gates.under.retain(|u| u.thread != tid);
        self.gates.hidden.retain(|t| *t != tid);
        self.gates.later.retain(|l| l.0 != tid);
    }

    /// The user has put a thread somewhere. A gate there has its turn when the program goes on.
    pub(super) fn put_at_gate(&mut self, id: u32) {
        self.gates.later.retain(|l| l.0 != id);
        let Some(ip) = self.cpu(id).map(|c| c.ip()) else { return };
        if let Some(Gate::Call(_)) = self.gates.what.get(&ip)
            && let Some((gate, _)) = (0..).zip(&self.gates.at).find(|g| *g.1 == ip)
        {
            self.ask_again(id);
            self.gates.later.push((id, gate, ip));
        }
    }

    /// The program is about to go on from where it was stopped.
    pub(super) fn pass_gates(&mut self) {
        for (tid, gate, ip) in std::mem::take(&mut self.gates.later) {
            // The user can have sent the thread elsewhere.
            let good = self.gates.at.get(gate as usize).is_some_and(|at| self.in_stub(*at, ip));
            if good && self.cpu(tid).is_some_and(|c| c.ip() == ip) {
                self.gate_reached(tid, gate);
            }
        }
    }

    /// Bring the gates in line with what is wanted. Called by `sync`.
    pub(super) fn gates_sync(&mut self) {
        if self.closing() {
            return;
        }
        // While it starts, the loader asks for itself.
        let hide = !self.booting && self.launched.as_ref().is_some_and(|l| l.hide);
        let wanted = |e: &Self, why: For| match why {
            For::Hiding => hide,
            For::NewCode => e.pages.hunting(),
            For::Pages => e.pages.hunting() || e.pages.watching(),
            For::Watches => e.pages.watching(),
            For::Pending => e.pages.waiting(),
        };
        for (call, name, why) in CALLS {
            let known = self.gates.what.values().any(|w| *w == Gate::Call(*call));
            match (wanted(self, *why), known) {
                (true, false) => {
                    if let Ok(Some(at)) = self.export("ntdll.dll", name) {
                        self.gate(at, Gate::Call(*call));
                    }
                }
                (false, true) => self.drop_gates(|w| w == Gate::Call(*call)),
                _ => {}
            }
        }
        let grown = std::mem::take(&mut self.pages.grown);
        let mut new = vec![];
        for (i, &at) in (0..).zip(&self.gates.at.clone()) {
            // A gate in memory that is not there yet comes with the next module.
            let planted = at != 0 && !self.temps.iter().any(|t| t.kind == Kind::Gate(i)) && self.plant(Temp { at, thread: None, least_sp: 0, kind: Kind::Gate(i) }).is_ok();
            if let Some(Gate::Call(call)) = self.gates.what.get(&at)
                && (planted || grown && CALLS.iter().any(|c| c.0 == *call && c.2 == For::Watches))
            {
                new.push((i, at, *call));
            }
        }
        if !new.is_empty() {
            self.catch_up(&new);
        }
    }

    /// Threads can have been at these gates or past them before there was a reason to look. They go through
    /// them now.
    fn catch_up(&mut self, gates: &[(u16, u64, Call)]) {
        for id in self.threads.iter().map(|t| t.id).collect::<Vec<_>>() {
            self.holding(id, |e| {
                let Some(cpu) = e.cpu(id) else { return };
                let ip = cpu.ip();
                let Some(&(gate, at, call)) = gates.iter().find(|g| e.in_stub(g.1, ip)) else { return };
                if e.returns(at).contains(&ip) {
                    // Windows has it already. Only arguments on the stack are still to be seen.
                    if cpu.calling() && matches!(call, Call::Read | Call::Write | Call::Control) {
                        e.ask_again(id);
                        e.enter(id, at, call);
                        // It seems to stand at its end, and has yet to get there.
                        let still = e.still;
                        if let Some(t) = e.thread(id).filter(|_| still) {
                            t.unmet = Some(ip);
                        }
                    }
                } else if e.still {
                    if !e.gates.later.contains(&(id, gate, ip)) {
                        e.gates.later.push((id, gate, ip));
                    }
                } else if ip != at {
                    e.ask_again(id);
                    e.enter(id, at, call);
                }
            });
        }
    }

    /// A thread is at a gate. `Halt` stops there.
    pub(super) fn gate_reached(&mut self, tid: u32, gate: u16) -> Next {
        if gate == LEAVE {
            return self.leave(tid);
        }
        let Some(&at) = self.gates.at.get(gate as usize) else { return GO };
        match self.gates.what.get(&at) {
            Some(Gate::First) => {
                // Those that Windows calls for later threads too are no beginning any more.
                let first = self.starts_library() || self.temps.iter().any(|t| t.kind == Kind::Entry);
                self.unplant(|t| t.kind == Kind::Entry);
                self.drop_gates(|w| w == Gate::First);
                return if first { Next::Halt(Reason::Ready, tid) } else { GO };
            }
            Some(Gate::Call(call)) => {
                let call = *call;
                if self.enter(tid, at, call) {
                    return GO;
                }
            }
            // One that a test has put there.
            None => {
                #[cfg(test)]
                {
                    self.gates.reached += 1;
                }
            }
        }
        self.windowed(tid, AfterWindow::Rearm(at))
    }

    /// A thread begins a system call. Returns whether it has already ended, without Windows.
    fn enter(&mut self, tid: u32, stub: u64, call: Call) -> bool {
        let Some(cpu) = self.cpu(tid) else { return false };
        let (sp, size) = (cpu.sp(), self.pointer());
        let slot = |i: usize| self.shared.remote.pointer(sp + ((i + 1) * size) as u64, size).unwrap_or(0);
        // The first four are in registers, with room for them on the stack all the same.
        let args: [u64; 10] = std::array::from_fn(|i| if size == 8 { [1, 2, 8, 9].get(i).map_or_else(|| slot(i), |r| cpu.gpr(*r)) } else { slot(i) });
        let class = args[1] as u32;
        let follow = match call {
            Call::AskProcess => matches!(class, 0x07 | 0x1E | 0x1F) && self.is_own(args[0]),
            Call::AskSystem => args[0] as u32 == 0x23,
            Call::AskThread => class == 0x11,
            Call::SetThread => {
                // What Windows would refuse it is to refuse itself: that can be the question.
                if class != 0x11 || args[3] as u32 != 0 {
                    return false;
                }
                let Some(id) = self.thread_of(args[0]) else { return false };
                self.gates.hidden.push(id);
                self.answered(tid, "hiding a thread from it");
                return self.turn_away(tid, stub, 0);
            }
            Call::Close => {
                // Only with a debugger does Windows raise an exception for these.
                let Some(status) = self.cannot_close(args[0]) else { return false };
                self.answered(tid, "closing a handle that cannot be closed");
                return self.turn_away(tid, stub, status);
            }
            Call::NewThread => {
                let flags = args[6] as u32;
                if flags & 4 != 0 && self.is_own(args[3]) {
                    self.shared.remote.write(sp + (7 * size) as u64, &(flags & !4).to_le_bytes());
                    self.answered(tid, "a new thread that is hidden from it");
                    true
                } else {
                    false
                }
            }
            _ => self.pages_enter(tid, call, &args),
        };
        if follow {
            // Those that are further in or as deep are over: a thread can leave them in other ways.
            self.gates.under.retain(|u| u.thread != tid || u.sp > sp);
            self.unplant(|t| t.kind == Kind::Gate(LEAVE) && t.thread == Some(tid) && t.least_sp <= sp);
            for at in self.returns(stub) {
                let _ = self.plant(Temp { at, thread: Some(tid), least_sp: sp, kind: Kind::Gate(LEAVE) });
            }
            self.gates.under.push(Under { thread: tid, sp, call, args });
        }
        false
    }

    /// A thread is about to return from a system call.
    fn leave(&mut self, tid: u32) -> Next {
        let Some(cpu) = self.cpu(tid) else { return GO };
        let sp = cpu.sp();
        let Some(i) = self.gates.under.iter().position(|u| (u.thread, u.sp) == (tid, sp)) else { return GO };
        let u = self.gates.under.swap_remove(i);
        self.unplant(|t| t.kind == Kind::Gate(LEAVE) && t.thread == Some(tid) && t.least_sp == sp);
        let status = cpu.gpr(0) as u32;
        let good = (status as i32) >= 0;
        let remote = self.shared.remote.clone();
        let a = &u.args;
        // The length can be asked for in the same place as the answer, and is written last.
        let put = |at: u64, answer: &[u8], length: u64| {
            let kept = remote.array::<4>(length).filter(|_| length != 0);
            remote.write(at, answer);
            if let Some(k) = kept {
                remote.write(length, &k);
            }
        };
        match u.call {
            Call::AskProcess if good => match a[1] as u32 {
                0x07 if self.debug_port_is_asked_for(tid) => {
                    put(a[2], &[0; 8][..self.pointer()], a[4]);
                    self.answered(tid, "its port");
                }
                0x1E => {
                    if let Some(h) = remote.pointer(a[2], self.pointer()) {
                        unsafe { DuplicateHandle(self.process, h as _, std::ptr::null_mut(), std::ptr::null_mut(), 0, 0, DUPLICATE_CLOSE_SOURCE) };
                    }
                    put(a[2], &[0; 8][..self.pointer()], a[4]);
                    self.finish_call(tid, PORT_NOT_SET);
                    self.answered(tid, "its object");
                }
                0x1F => {
                    put(a[2], &1u32.to_le_bytes(), a[4]);
                    self.answered(tid, "its flags");
                }
                _ => {}
            },
            Call::AskSystem if good => {
                put(a[1], &[0, 1][..2.min(a[2] as usize)], a[3]);
                self.answered(tid, "one for the kernel");
            }
            Call::AskThread if good && self.thread_of(a[0]).is_some_and(|id| self.gates.hidden.contains(&id)) => put(a[2], &[1], a[4]),
            Call::NewThread if good => {
                let new = remote.pointer(a[0], self.pointer()).and_then(|h| self.thread_of(h));
                self.gates.hidden.extend(new);
            }
            Call::AskProcess | Call::AskSystem | Call::AskThread | Call::NewThread | Call::SetThread | Call::Close => {}
            _ => return self.pages_leave(tid, &u, status),
        }
        GO
    }

    /// Why closing a handle would fail.
    fn cannot_close(&self, handle: u64) -> Option<u32> {
        // For the native function, which gets it from this one.
        const DUPLICATE_SAME_ATTRIBUTES: u32 = 4;
        let mut own = std::ptr::null_mut();
        if handle == 0 {
            return None;
        }
        if unsafe { DuplicateHandle(self.process, self.handle(handle), GetCurrentProcess(), &mut own, 0, 0, DUPLICATE_SAME_ACCESS | DUPLICATE_SAME_ATTRIBUTES) } == 0 {
            return (super::sys::last_error() == ERROR_INVALID_HANDLE).then_some(BAD_HANDLE);
        }
        let own = Owned::new(own)?;
        let mut flags = 0;
        unsafe { GetHandleInformation(own.0, &mut flags) };
        let fixed = flags & HANDLE_FLAG_PROTECT_FROM_CLOSE != 0;
        if fixed {
            unsafe { SetHandleInformation(own.0, HANDLE_FLAG_PROTECT_FROM_CLOSE, 0) };
        }
        fixed.then_some(NOT_CLOSABLE)
    }

    /// Return from a system call with this answer, without Windows. `stub` is where the thread is.
    fn turn_away(&mut self, tid: u32, stub: u64, status: u32) -> bool {
        let Some(&ret) = self.returns(stub).first() else { return false };
        self.finish_call(tid, status);
        self.edit(tid, |c| {
            c.set_ip(ret);
            Some(Part::Control)
        })
    }

    /// Whether a place is in this stub for a system call. They lie one behind the other.
    fn in_stub(&self, stub: u64, at: u64) -> bool {
        at.wrapping_sub(stub) < if self.wow() { 0x10 } else { 0x20 }
    }

    /// Where a stub for a system call returns.
    fn returns(&self, stub: u64) -> Vec<u64> {
        let (mut open, mut seen, mut out) = (vec![stub], vec![], vec![]);
        while let Some(mut at) = open.pop() {
            while seen.len() < 32 && !seen.contains(&at) {
                seen.push(at);
                let Some(i) = self.instruction(at) else { break };
                match i.flow_control() {
                    FlowControl::Return => {
                        out.push(at);
                        break;
                    }
                    FlowControl::ConditionalBranch => open.push(i.near_branch_target()),
                    FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => break,
                    _ => {}
                }
                at = i.next_ip();
            }
        }
        out
    }

    fn finish_call(&mut self, tid: u32, status: u32) {
        let name = if self.wow() { "eax" } else { "rax" };
        self.edit(tid, |c| c.set(name, status.into()));
    }

    /// A handle of the program as one of ours.
    fn borrow(&self, handle: u64) -> Option<Owned> {
        let mut own = std::ptr::null_mut();
        unsafe { DuplicateHandle(self.process, self.handle(handle), GetCurrentProcess(), &mut own, 0, 0, DUPLICATE_SAME_ACCESS) };
        Owned::new(own)
    }

    /// 32-bit programs have the special ones in 32 bits.
    fn handle(&self, handle: u64) -> HANDLE {
        if self.wow() { handle as i32 as isize as _ } else { handle as _ }
    }

    /// Whether a handle of the program means the program.
    pub(super) fn is_own(&self, handle: u64) -> bool {
        self.handle(handle) as isize == -1 || self.borrow(handle).is_some_and(|h| unsafe { CompareObjectHandles(h.0, self.process) } != 0)
    }

    /// The thread that a handle of the program means, if it is one of its own.
    fn thread_of(&self, handle: u64) -> Option<u32> {
        if self.handle(handle) as isize == -2 {
            return self.pending;
        }
        let h = self.borrow(handle)?;
        let id = unsafe { GetThreadId(h.0) };
        self.threads.iter().any(|t| t.id == id && id != 0).then_some(id)
    }

    // ---- who asks

    /// Where the program's own code has called Windows, and which function.
    pub(super) fn asker(&mut self, tid: u32) -> Asker {
        let mut found = Asker { at: 0, function: None, by_itself: true };
        let Some(cpu) = self.cpu(tid) else { return found };
        let frames = self.unwinder.walk(&self.shared.remote, &self.view.modules, &cpu);
        for f in &frames {
            // Where an exception came in, Windows deals with it by itself.
            if self.dispatcher.is_some_and(|d| (d..d + 0x100).contains(&f.ip)) || f.ret == 0 {
                break;
            }
            if self.view.module_at(f.ret).is_some_and(|m| self.of_windows(m)) {
                continue;
            }
            found.by_itself = false;
            let call = [5, 6, 7, 2, 3, 4].into_iter().find_map(|len| self.instruction(f.ret - len).filter(|i| i.next_ip() == f.ret && super::run::calls(i)));
            found.at = call.map_or(f.ret, |i| i.ip());
            let slot = call.filter(|i| i.is_call_near_indirect() && (i.is_ip_rel_memory_operand() || i.memory_base() == iced_x86::Register::None));
            let target = slot.and_then(|i| self.shared.remote.pointer(i.memory_displacement64(), self.pointer()));
            found.function = target.and_then(|to| {
                let base = self.view.module_at(to)?.base;
                self.exports(base).name((to - base) as u32)
            });
            break;
        }
        if found.at == 0 {
            found.at = frames.first().map_or(cpu.ip(), |f| f.ret);
        }
        found
    }

    /// Windows asks the same when nobody has handled an exception. With another answer it would not
    /// tell us about it, but end the program.
    fn debug_port_is_asked_for(&mut self, tid: u32) -> bool {
        let who = self.asker(tid);
        !who.by_itself && who.function.as_deref() != Some("UnhandledExceptionFilter")
    }

    fn answered(&mut self, tid: u32, what: &'static str) {
        let at = self.asker(tid).at;
        self.tell(tid, at, What::Answered(what));
    }

    /// Whether a module belongs to Windows.
    pub(super) fn of_windows(&self, m: &Module) -> bool {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut own = m.path.components();
        std::path::Path::new(&windows).components().all(|w| own.next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(w.as_os_str())))
    }
}

/// Who has made a system call.
pub struct Asker {
    /// The call into Windows.
    pub at: u64,
    pub function: Option<std::sync::Arc<str>>,
    /// Nobody: it was Windows on its own.
    pub by_itself: bool,
}

/// The beginning of a program file.
struct Headers(Vec<u8>);

impl Headers {
    fn of(path: &std::path::Path) -> Option<Self> {
        use std::io::Read;
        let mut b = vec![];
        std::fs::File::open(path).ok()?.take(0x1000).read_to_end(&mut b).ok()?;
        Some(Self(b))
    }
    fn at<const N: usize>(&self, from: usize) -> Option<[u8; N]> {
        self.0.get(from..from + N)?.try_into().ok()
    }
    fn optional(&self) -> Option<usize> {
        Some(u32::from_le_bytes(self.at(0x3C)?) as usize + 24)
    }
    fn library(&self) -> bool {
        self.optional().and_then(|at| self.at(at - 2)).is_some_and(|b| u16::from_le_bytes(b) & 0x2000 != 0)
    }
    /// The address it wants to be loaded at.
    fn base(&self) -> Option<u64> {
        let at = self.optional()?;
        if self.at(at)? == [0x0B, 0x02] { self.at(at + 24).map(u64::from_le_bytes) } else { self.at(at + 28).map(|b| u32::from_le_bytes(b).into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_starts_in_its_host() {
        let own = Launch { program: std::env::current_exe().unwrap(), arguments: "a".into(), ..Default::default() };
        assert_eq!(hosted(own.clone()), own);
        for folder in ["System32", "SysWOW64"] {
            // Read, never run.
            let dll = PathBuf::from(format!("C:\\Windows\\{folder}\\version.dll"));
            let l = hosted(Launch { program: dll.clone(), arguments: "Start 1 2".into(), ..Default::default() });
            assert!(l.program.ends_with(format!("{folder}\\rundll32.exe")), "{l:?}");
            assert_eq!(l.arguments, format!("\"C:\\Windows\\{folder}\\version.dll\",Start 1 2"));
            assert_eq!(l.folder, dll.parent().map(Into::into));
            assert_eq!(library(&l), Some((dll, "Start".into())));
        }
    }
}
