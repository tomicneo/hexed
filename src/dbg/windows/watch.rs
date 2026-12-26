//! Looking at a program without debugging it.
//!
//! It goes on as if nobody was there: no thread is stopped or started in it, and nothing of ours is put
//! into it. So nothing comes of itself either. Once a second one thread asks Windows what there is.
//!
//! What Windows refuses stays refused. No rights are switched on for this and no protection is lifted, not
//! even that of a page: a thread of the program could be using it.
use super::{
    Message, Shared,
    memory::Remote,
    regions::Regions,
    sys::{self, Owned},
};
use crate::{
    dbg::{Command, Entry, Module, Spot, Status, Thread, What},
    re::image::{self, Arch},
};
use std::{
    collections::HashMap,
    ffi::c_void,
    ops::Range,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use windows_sys::{
    Wdk::{
        Foundation::{NtQueryObject, ObjectBasicInformation},
        System::Threading::{NtQueryInformationThread, THREADINFOCLASS, ThreadBasicInformation, ThreadQuerySetWin32StartAddress, ThreadSuspendCount},
    },
    Win32::{
        Foundation::*,
        System::{
            Diagnostics::{Debug::WriteProcessMemory, ToolHelp::*},
            Memory::{MEM_COMMIT, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READWRITE, PAGE_WRITECOPY},
            ProcessStatus::*,
            Threading::*,
        },
    },
};

const EVERY: Duration = Duration::from_secs(1);
/// One with a great many regions is left alone for this many times as long as it took to ask.
const REST: u32 = 10;
/// How soon its end is noticed.
const SOON: Duration = Duration::from_millis(100);
/// Remarks that are kept until somebody takes them.
const REMARKS: usize = 1000;

const READ: u32 = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_SYNCHRONIZE;
const WRITE: u32 = PROCESS_VM_OPERATION | PROCESS_VM_WRITE;

struct Watcher {
    shared: Arc<Shared>,
    /// That of `Shared::remote`, which lives as long as this.
    process: HANDLE,
    began: Instant,
    seq: u64,
    regions: Regions,
    /// By the base: what Windows calls its file, which tells it from another that is there later.
    modules: HashMap<u64, (Vec<u16>, Module)>,
    /// As long as we have a handle, no other thread gets its number.
    threads: HashMap<u32, Option<Owned>>,
}

pub fn run(pid: u32, shared: Arc<Shared>, inbox: mpsc::Receiver<Message>) {
    let mut w = match Watcher::open(pid, shared.clone()) {
        Ok(w) => w,
        Err(text) => return shared.change(|v| v.status = Status::Failed(text)),
    };
    if catch_unwind(AssertUnwindSafe(|| w.work(&inbox))).is_err() {
        w.finish(Status::Failed("Looking at the program failed. This is a mistake in hexed".into()));
    }
}

impl Watcher {
    fn open(pid: u32, shared: Arc<Shared>) -> Result<Self, String> {
        if pid == std::process::id() {
            return Err("hexed cannot look at itself".into());
        }
        let open = |access| {
            let h = unsafe { OpenProcess(access, 0, pid) };
            // Asked for before anything else calls Windows, which `Owned` may do even with no handle at all.
            let e = sys::last_error();
            Owned::new(h).ok_or(e)
        };
        let process = open(READ | WRITE).or_else(|e| if e == ERROR_ACCESS_DENIED { open(READ) } else { Err(e) }).map_err(|e| match e {
            ERROR_INVALID_PARAMETER => "This program is not running any more".into(),
            ERROR_ACCESS_DENIED => "Windows does not let hexed read this program. It may need administrator rights".into(),
            _ => sys::explain(e),
        })?;
        // Windows may give less than was asked for without a word.
        let access = granted(process.0).unwrap_or(READ);
        if access & READ != READ {
            return Err("Windows does not let hexed read this program".into());
        }
        if ended(process.0) {
            return Err("This program is not running any more".into());
        }
        let (h, arch, program) = (process.0, sys::process_arch(process.0), sys::process_path(process.0).unwrap_or_default());
        shared.remote.open(process);
        shared.change(|v| (v.arch, v.program, v.readonly) = (arch, program, access & WRITE != WRITE));
        Ok(Self { shared, process: h, began: Instant::now(), seq: 0, regions: Regions::default(), modules: HashMap::new(), threads: HashMap::new() })
    }

    fn work(&mut self, inbox: &mpsc::Receiver<Message>) {
        loop {
            let began = Instant::now();
            self.look();
            let next = Instant::now() + EVERY.max(began.elapsed() * REST);
            loop {
                if ended(self.process) {
                    let mut code = 0;
                    unsafe { GetExitCodeProcess(self.process, &mut code) };
                    return self.finish(Status::Exited(code));
                }
                let left = next.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match inbox.recv_timeout(left.min(SOON)) {
                    Ok(Message::Do(Command::Write(va, data))) => self.write(va, &data),
                    Ok(Message::Do(Command::Detach) | Message::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return self.finish(Status::Detached),
                    // Everything else needs the debugger.
                    Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        }
    }

    /// See what there is now, and say so if it is something else than before.
    fn look(&mut self) {
        let old = self.shared.view();
        let modules = self.modules(&old.program, old.arch).unwrap_or_else(|| old.modules.to_vec());
        // Without them nobody could tell the stacks among the regions.
        let Some((threads, stacks)) = self.threads(old.arch) else { return };
        let regions = self.regions.walk(&self.shared.remote, &stacks);
        // One that is about to be gone has no memory left, which nobody needs to see.
        if ended(self.process) || old.status == Status::Running && modules[..] == old.modules[..] && threads == old.threads && regions[..] == old.regions[..] {
            return;
        }
        self.shared.change(|v| {
            v.status = Status::Running;
            if !threads.iter().any(|t| t.id == v.thread) {
                v.thread = threads.first().map_or(0, |t| t.id);
            }
            v.threads = threads;
            // What stays the same stays shared, so that others need not compare it.
            if modules[..] != v.modules[..] {
                v.modules = modules.into();
            }
            if regions[..] != v.regions[..] {
                v.regions = regions.into();
            }
        });
    }

    // ---- modules

    /// From the lists that the loader keeps in the program. `None` while they cannot be followed, such as
    /// when it is just changing them.
    fn modules(&mut self, program: &PathBuf, arch: Arch) -> Option<Vec<Module>> {
        let mut bases: Vec<HMODULE> = vec![std::ptr::null_mut(); 512];
        loop {
            let (room, mut needed) = (size_of_val(&bases[..]) as u32, 0);
            if unsafe { K32EnumProcessModulesEx(self.process, bases.as_mut_ptr(), room, &mut needed, LIST_MODULES_ALL) } == 0 {
                return None;
            }
            bases.resize(needed as usize / size_of::<HMODULE>(), std::ptr::null_mut());
            if needed <= room {
                break;
            }
        }
        let mut before = std::mem::take(&mut self.modules);
        let mut out: Vec<Module> = vec![];
        for base in bases.into_iter().map(|b| b as u64) {
            // A 32-bit program is in both of its lists.
            if self.modules.contains_key(&base) {
                continue;
            }
            let file = mapped(self.process, base);
            let known = before.remove(&base).filter(|k| k.0 == file).map(|k| k.1);
            let m = known.unwrap_or_else(|| self.module(base, &file, program, arch, out.is_empty()));
            out.push(m.clone());
            self.modules.insert(base, (file, m));
        }
        Some(out)
    }

    fn module(&self, base: u64, file: &[u16], program: &PathBuf, arch: Arch, first: bool) -> Module {
        let remote = &self.shared.remote;
        let path = if first { Some(program.clone()).filter(|p| !p.as_os_str().is_empty()) } else { None };
        let path = path.or_else(|| path_of(file)).or_else(|| loaded_from(self.process, base)).unwrap_or_else(|| "unknown".into());
        let pe = base + remote.u32(base + 0x3C).unwrap_or(0) as u64;
        let mut name = path.file_name().map_or_else(|| "unknown".into(), |n| n.to_string_lossy().into_owned());
        // The same as for the debugger: the plain name belongs to its own kind.
        if arch == Arch::X86 && !first && remote.u16(pe + 4) == Some(0x8664) {
            name.push_str(" (64-bit)");
        }
        let build = image::build(&|rva, out| crate::dbg::Memory::read(&**remote, base + rva, out));
        Module { name, path, base, size: self.size(base, pe), build }
    }

    /// The loader knows it best: a program may have wiped its own header long before anybody looks, as packers
    /// do. A module is never without a page, or no address would belong to it.
    fn size(&self, base: u64, pe: u64) -> u64 {
        let mut info = MODULEINFO::default();
        let known = unsafe { K32GetModuleInformation(self.process, base as _, &mut info, size_of::<MODULEINFO>() as u32) } != 0;
        let size = Some(info.SizeOfImage).filter(|s| known && *s != 0).or_else(|| self.shared.remote.u32(pe + 24 + 56));
        size.unwrap_or(0).max(0x1000) as u64
    }

    // ---- threads

    /// All of its threads, and their stacks in the order of their addresses.
    fn threads(&mut self, arch: Arch) -> Option<(Vec<Thread>, Vec<Range<u64>>)> {
        let pid = self.shared.view().pid;
        let snapshot = Owned::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut before = std::mem::take(&mut self.threads);
        let (mut out, mut stacks) = (vec![], vec![]);
        let mut e = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut more = unsafe { Thread32First(snapshot.0, &mut e) } != 0;
        while more {
            if e.th32OwnerProcessID == pid {
                let id = e.th32ThreadID;
                let open = |access| Owned::new(unsafe { OpenThread(access, 0, id) });
                let h = before.remove(&id).flatten().or_else(|| open(THREAD_QUERY_INFORMATION)).or_else(|| open(THREAD_QUERY_LIMITED_INFORMATION));
                out.push(h.as_ref().map_or_else(|| Thread { id, ..Default::default() }, |h| thread(&self.shared.remote, h.0, id, arch, &mut stacks)));
                self.threads.insert(id, h);
            }
            more = unsafe { Thread32Next(snapshot.0, &mut e) } != 0;
        }
        stacks.sort_by_key(|s| s.start);
        Some((out, stacks))
    }

    // ---- changing it

    /// All of it or nothing, and only where the program itself could write.
    fn write(&mut self, va: u64, data: &[u8]) {
        if let Err(text) = self.try_write(va, data) {
            let v = self.shared.view();
            let e = Entry { micros: self.began.elapsed().as_micros() as u64, thread: v.thread, stop: v.stop, ..Entry::of(self.seq, Spot::bare(0), What::Remark(text)) };
            self.seq += 1;
            let mut b = self.shared.batch();
            if b.entries.len() >= REMARKS {
                b.text -= b.entries.remove(0).text();
                b.dropped += 1;
            }
            b.text += e.text();
            b.entries.push(e);
        }
        self.shared.written();
        self.shared.change(|_| {});
    }

    fn try_write(&self, va: u64, data: &[u8]) -> Result<(), String> {
        if self.shared.view().readonly {
            return Err("Windows does not let hexed write to this program".into());
        }
        let refused = |at: u64| format!("The memory at {at:X} cannot be written");
        let end = va.checked_add(data.len() as u64).ok_or_else(|| refused(va))?;
        let mut at = va;
        while at < end {
            const OPEN: u32 = PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
            let m = self.shared.remote.query(at).filter(|m| m.State == MEM_COMMIT && m.Protect & OPEN != 0 && m.Protect & PAGE_GUARD == 0).ok_or_else(|| refused(at))?;
            at = m.BaseAddress as u64 + m.RegionSize as u64;
        }
        let mut n = 0;
        let ok = unsafe { WriteProcessMemory(self.process, va as _, data.as_ptr() as _, data.len(), &mut n) } != 0;
        if ok && n == data.len() { Ok(()) } else { Err(refused(va + n.min(data.len()) as u64)) }
    }

    /// Nothing can be read from now on.
    fn finish(&mut self, status: Status) {
        self.shared.remote.close();
        self.threads.clear();
        self.shared.change(|v| {
            (v.status, v.thread, v.threads) = (status, 0, vec![]);
            (v.modules, v.regions) = (Arc::new([]), Arc::new([]));
        });
    }
}

fn ended(process: HANDLE) -> bool {
    unsafe { WaitForSingleObject(process, 0) == WAIT_OBJECT_0 }
}

/// What a handle may really be used for.
fn granted(h: HANDLE) -> Option<u32> {
    // The attributes, the access, how often it is open, and more that Windows keeps to itself.
    let mut basic = [0u32; 14];
    (unsafe { NtQueryObject(h, ObjectBasicInformation, basic.as_mut_ptr() as *mut c_void, size_of_val(&basic) as u32, std::ptr::null_mut()) } >= 0).then_some(basic[1])
}

/// The file that is mapped at an address, in the words of Windows, such as `\Device\HarddiskVolume3\…`.
fn mapped(process: HANDLE, base: u64) -> Vec<u16> {
    let mut buf = vec![0u16; 1024];
    let n = unsafe { K32GetMappedFileNameW(process, base as _, buf.as_mut_ptr(), buf.len() as u32) };
    buf.truncate(n as usize);
    buf
}

/// The same as people write it, and as the debugger gets it from the file itself. The loader of a 32-bit
/// program would say `System32` where `SysWOW64` is meant.
fn path_of(file: &[u16]) -> Option<PathBuf> {
    let name = String::from_utf16(file).ok().filter(|n| !n.is_empty())?;
    // Without any access: only its name is wanted.
    let f = std::fs::OpenOptions::new().access_mode(0).open(format!(r"\\?\GLOBALROOT{name}")).ok()?;
    sys::file_path(f.as_raw_handle())
}

fn loaded_from(process: HANDLE, base: u64) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let n = unsafe { K32GetModuleFileNameExW(process, base as _, buf.as_mut_ptr(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]).into())
}

/// What can be said about a thread that runs. Instead of where it is, that is where it began, as for a
/// thread that the debugger has not seen standing yet.
fn thread(remote: &Remote, h: HANDLE, id: u32, arch: Arch, stacks: &mut Vec<Range<u64>>) -> Thread {
    fn ask<T: Default>(h: HANDLE, what: THREADINFOCLASS) -> T {
        let mut out = T::default();
        if unsafe { NtQueryInformationThread(h, what, &raw mut out as *mut c_void, size_of::<T>() as u32, std::ptr::null_mut()) } < 0 { T::default() } else { out }
    }
    // How it ended, its block, its numbers, and how it is scheduled.
    let native = ask::<[u64; 6]>(h, ThreadBasicInformation)[1];
    let mut teb = native;
    if native != 0 {
        if let (Some(top), Some(bottom)) = (remote.u64(native + 8), remote.u64(native + 0x1478)) {
            stacks.push(bottom..top);
        }
        // A 32-bit thread has a second block and a second stack.
        let narrow = native.wrapping_add_signed(remote.u32(native + 0x180C).filter(|o| *o != 0).map_or(0x2000, |o| o as i32) as i64);
        if arch == Arch::X86 && remote.u32(narrow + 0x18) == Some(narrow as u32) {
            teb = narrow;
            if let (Some(top), Some(bottom)) = (remote.u32(narrow + 4), remote.u32(narrow + 0xE0C)) {
                stacks.push(bottom as u64..top as u64);
            }
        }
    }
    Thread { id, name: name(h), ip: ask(h, ThreadQuerySetWin32StartAddress), teb, suspended: ask::<u32>(h, ThreadSuspendCount) > 0, ..Default::default() }
}

fn name(thread: HANDLE) -> String {
    let mut text = std::ptr::null_mut();
    unsafe {
        if GetThreadDescription(thread, &mut text) < 0 || text.is_null() {
            return String::new();
        }
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text as _);
        name
    }
}
