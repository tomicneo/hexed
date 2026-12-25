//! Programs that could be attached to.
use super::sys::{Owned, process_arch, process_path};
use crate::dbg::Process;
use std::collections::HashMap;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::{
        Diagnostics::ToolHelp::*,
        Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::WindowsAndMessaging::*,
};
use windows_sys::core::BOOL;

pub fn processes() -> Vec<Process> {
    let Some(snapshot) = Owned::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return vec![] };
    let own = unsafe { GetCurrentProcessId() };
    let titles = titles();
    let mut out = vec![];
    let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut e) } != 0;
    while more {
        let pid = e.th32ProcessID;
        // The kernel's own entries come without rights to open them.
        if pid != own
            && pid != 0
            && let Some(h) = Owned::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
        {
            let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            out.push(Process {
                pid,
                name: String::from_utf16_lossy(&e.szExeFile[..end]),
                path: process_path(h.0).unwrap_or_default(),
                title: titles.get(&pid).cloned().unwrap_or_default(),
                arch: process_arch(h.0),
            });
        }
        more = unsafe { Process32NextW(snapshot.0, &mut e) } != 0;
    }
    out.sort_by_cached_key(|p| (p.name.to_lowercase(), p.pid));
    out
}

/// Title of the topmost ordinary window of each process.
fn titles() -> HashMap<u32, String> {
    unsafe extern "system" fn each(w: HWND, out: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(w) != 0 && GetWindow(w, GW_OWNER).is_null() {
                let mut text = [0u16; 256];
                // Never waits for the other program: Windows keeps the title itself.
                let n = GetWindowTextW(w, text.as_mut_ptr(), text.len() as i32);
                let mut pid = 0;
                GetWindowThreadProcessId(w, &mut pid);
                if n > 0 {
                    let out = &mut *(out as *mut HashMap<u32, String>);
                    out.entry(pid).or_insert_with(|| String::from_utf16_lossy(&text[..n as usize]));
                }
            }
        }
        1
    }
    let mut out = HashMap::new();
    unsafe { EnumWindows(Some(each), &raw mut out as LPARAM) };
    out
}
