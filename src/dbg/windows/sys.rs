//! Small safe wrappers around the Win32 calls that more than one file needs.
use crate::re::image::Arch;
use std::path::{Path, PathBuf};
use windows_sys::Win32::{
    Foundation::*,
    Security::*,
    Storage::FileSystem::GetFinalPathNameByHandleW,
    System::{
        SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386, IMAGE_FILE_MACHINE_UNKNOWN},
        Threading::*,
    },
};

/// A handle that closes itself.
pub struct Owned(pub HANDLE);
// Handles are plain numbers that any thread may use.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}

impl Owned {
    /// With no handle this must not even make one for a moment: closing it would overwrite the last error.
    pub fn new(h: HANDLE) -> Option<Self> {
        (!h.is_null() && h != INVALID_HANDLE_VALUE).then(|| Self(h))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}

pub fn last_error() -> u32 {
    unsafe { GetLastError() }
}

/// What went wrong, for people.
pub fn explain(code: u32) -> String {
    match code {
        ERROR_ACCESS_DENIED => "Access was denied. It may need administrator rights".into(),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_INVALID_NAME => "The program was not found".into(),
        ERROR_DIRECTORY => "The folder to start in does not exist".into(),
        ERROR_BAD_EXE_FORMAT | ERROR_EXE_MACHINE_TYPE_MISMATCH => "It is not a program that can run on this computer".into(),
        ERROR_ELEVATION_REQUIRED => "It needs administrator rights. Start hexed as administrator to debug it".into(),
        ERROR_SHARING_VIOLATION => "The file is in use by another program".into(),
        ERROR_VIRUS_INFECTED | ERROR_VIRUS_DELETED => "The virus scanner blocked it".into(),
        _ => {
            let text = std::io::Error::from_raw_os_error(code as i32).to_string();
            text.split(" (os error").next().unwrap_or_default().trim_end_matches(['.', ' ']).to_string()
        }
    }
}

/// Path of an open file, without the `\\?\` prefix.
pub fn file_path(file: HANDLE) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    loop {
        let n = unsafe { GetFinalPathNameByHandleW(file, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            let s = String::from_utf16_lossy(&buf[..n]);
            return Some(match s.strip_prefix(r"\\?\UNC\") {
                Some(share) => format!(r"\\{share}").into(),
                None => s.strip_prefix(r"\\?\").unwrap_or(&s).into(),
            });
        }
        buf.resize(n + 1, 0);
    }
}

/// Whether a file belongs to Windows.
pub fn of_windows(path: &Path) -> bool {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut there = path.components();
    Path::new(&windows).components().all(|w| there.next().is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(w.as_os_str())))
}

pub fn process_path(process: HANDLE) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let mut n = buf.len() as u32;
    (unsafe { QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut n) } != 0).then(|| String::from_utf16_lossy(&buf[..n as usize]).into())
}

pub fn process_arch(process: HANDLE) -> Arch {
    let (mut own, mut native): (IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE) = (0, 0);
    if unsafe { IsWow64Process2(process, &mut own, &mut native) } == 0 {
        return Arch::Other;
    }
    match (own, native) {
        (IMAGE_FILE_MACHINE_I386, _) => Arch::X86,
        (IMAGE_FILE_MACHINE_UNKNOWN, IMAGE_FILE_MACHINE_ARM64) => Arch::Arm64,
        (IMAGE_FILE_MACHINE_UNKNOWN, _) => Arch::X64,
        _ => Arch::Arm,
    }
}

/// Machine field of a program file, to explain why it cannot be started.
pub fn file_machine(path: &Path) -> Option<u16> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 64];
    f.read_exact(&mut head).ok()?;
    if &head[..2] != b"MZ" {
        return None;
    }
    f.seek(SeekFrom::Start(u32::from_le_bytes(head[60..64].try_into().unwrap()) as u64)).ok()?;
    let mut pe = [0u8; 6];
    f.read_exact(&mut pe).ok()?;
    (&pe[..4] == b"PE\0\0").then(|| u16::from_le_bytes([pe[4], pe[5]]))
}

/// A right that Windows gives this user, but keeps switched off until it is asked for. It counts for all of
/// hexed, so it goes back to what it was with this. Does nothing for somebody who does not have it.
pub struct Privilege(Option<(Owned, TOKEN_PRIVILEGES)>);

impl Privilege {
    /// Administrators may debug other users' programs only while this is on.
    pub fn debug() -> Self {
        Self::on("SeDebugPrivilege")
    }

    fn on(name: &str) -> Self {
        unsafe {
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
                return Self(None);
            }
            let token = Owned(token);
            let (mut p, mut before, mut n) = (TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() }, TOKEN_PRIVILEGES::default(), 0);
            p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            let ok = LookupPrivilegeValueW(std::ptr::null(), wide(name).as_ptr(), &mut p.Privileges[0].Luid) != 0
                && AdjustTokenPrivileges(token.0, 0, &p, size_of_val(&before) as u32, &mut before, &mut n) != 0;
            // Only what was really changed is in there.
            Self((ok && before.PrivilegeCount > 0).then_some((token, before)))
        }
    }
}

impl Drop for Privilege {
    fn drop(&mut self) {
        if let Some((token, before)) = &self.0 {
            unsafe { AdjustTokenPrivileges(token.0, 0, before, 0, std::ptr::null_mut(), std::ptr::null_mut()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With one that every user has. That for debugging is only there for administrators.
    #[test]
    fn a_privilege_goes_back_to_what_it_was() {
        // Something is changed only as long as it was off.
        let changes = || Privilege::on("SeTimeZonePrivilege").0.is_some();
        assert!(changes() && changes(), "it stayed on");
        let on = Privilege::on("SeTimeZonePrivilege");
        assert!(!changes());
        drop(on);
        assert!(changes());
        assert!(Privilege::on("SeNoSuchPrivilege").0.is_none());
    }
}
