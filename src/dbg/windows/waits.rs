//! Who waits for whom, found out by reading only.
//!
//! `GetThreadWaitChain` would tell more, but it makes a thread in the program that Windows hides from
//! debuggers. When that one runs into a breakpoint nobody hears of it, and the program dies.
use super::{
    engine::{Engine, Thread, own_function},
    memory::Remote,
    sys::Owned,
};
use std::ffi::c_void;
use windows_sys::{
    Wdk::System::Threading::{NtQueryInformationThread, ThreadLastSystemCall},
    Win32::{
        Foundation::{DuplicateHandle, HANDLE, NTSTATUS},
        System::{
            Threading::{GetCurrentProcess, GetThreadId, THREAD_QUERY_LIMITED_INFORMATION},
            WindowsProgramming::CLIENT_ID,
        },
    },
};

#[link(name = "ntdll.dll", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn NtQueryMutant(mutant: HANDLE, class: i32, out: *mut c_void, len: u32, used: *mut u32) -> NTSTATUS;
}
const MUTANT_OWNER: i32 = 1;
const MUTANT_QUERY_STATE: u32 = 1;

/// The call into Windows that a thread waits in.
#[repr(C)]
#[derive(Default)]
struct LastCall {
    argument: u64,
    number: u16,
    time: u64,
}

impl Engine {
    /// Note for every thread, all of which are held, whom it waits for.
    pub fn who_waits(&mut self) {
        let (one, address) = (number(c"NtWaitForSingleObject"), number(c"NtWaitForAlertByThreadId"));
        let ids: Vec<u32> = self.threads.iter().map(|t| t.id).collect();
        let (wow, remote) = (self.wow(), &self.shared.remote);
        for t in &mut self.threads {
            let Some(call) = last_call(t) else { continue };
            let other = match Some(call.number) {
                n if n == one => owner(self.process, call.argument),
                n if n == address => holder(remote, call.argument, wow),
                _ => None,
            };
            t.waits = other.filter(|o| *o != t.id && ids.contains(o));
        }
    }
}

/// The number of a call, from the function in our own `ntdll`, which is the same: `mov r10, rcx; mov eax, n`.
fn number(name: &std::ffi::CStr) -> Option<u16> {
    let at = own_function(name) as *const [u8; 6];
    let b = (!at.is_null()).then(|| unsafe { at.read() })?;
    b.starts_with(&[0x4C, 0x8B, 0xD1, 0xB8]).then(|| u16::from_le_bytes([b[4], b[5]]))
}

fn last_call(t: &Thread) -> Option<LastCall> {
    let mut call = LastCall::default();
    let size = size_of::<LastCall>() as u32;
    (unsafe { NtQueryInformationThread(t.handle, ThreadLastSystemCall, (&raw mut call).cast(), size, &mut 0) } >= 0).then_some(call)
}

/// Whom a wait for a handle of the program is about: the thread it stands for, or the one that has the mutex.
fn owner(program: HANDLE, handle: u64) -> Option<u32> {
    let own = |access| {
        let mut h = std::ptr::null_mut();
        let ok = unsafe { DuplicateHandle(program, handle as HANDLE, GetCurrentProcess(), &mut h, access, 0, 0) } != 0;
        Owned::new(h).filter(|_| ok)
    };
    if let Some(h) = own(THREAD_QUERY_LIMITED_INFORMATION)
        && let id @ 1.. = unsafe { GetThreadId(h.0) }
    {
        return Some(id);
    }
    let h = own(MUTANT_QUERY_STATE)?;
    let mut who = CLIENT_ID::default();
    let done = unsafe { NtQueryMutant(h.0, MUTANT_OWNER, (&raw mut who).cast(), size_of::<CLIENT_ID>() as u32, &mut 0) } >= 0;
    done.then_some(who.UniqueThread as u32)
}

/// Who has the critical section that somebody waits for at `at`. That stands behind a pointer and two counters.
fn holder(remote: &Remote, at: u64, wow: bool) -> Option<u32> {
    let size = if wow { 4 } else { 8 };
    remote.pointer(at.checked_add(size as u64 + 8)?, size).map(|id| id as u32)
}
