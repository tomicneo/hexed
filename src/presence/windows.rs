//! Named pipes. Overlapped, because a plain handle can neither give up nor read and write at once.
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    time::Duration,
};

#[repr(C)]
struct Overlapped {
    internal: [usize; 2],
    offset: u64,
    event: RawHandle,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(security: *mut c_void, manual: i32, set: i32, name: *const u16) -> RawHandle;
    fn SetEvent(event: RawHandle) -> i32;
    fn ReadFile(file: RawHandle, to: *mut u8, len: u32, done: *mut u32, o: *mut Overlapped) -> i32;
    fn WriteFile(file: RawHandle, from: *const u8, len: u32, done: *mut u32, o: *mut Overlapped) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const RawHandle, all: i32, millis: u32) -> u32;
    fn CancelIoEx(file: RawHandle, o: *mut Overlapped) -> i32;
    fn GetOverlappedResult(file: RawHandle, o: *mut Overlapped, done: *mut u32, wait: i32) -> i32;
}

const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
/// The other end may learn who we are, but not act as us.
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
const ERROR_IO_PENDING: i32 = 997;
const FOREVER: u32 = u32::MAX;

/// Where Discord listens. Every further client running at the same time takes the next number.
pub fn places(_: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    (0..10).map(|i| format!(r"\\?\pipe\discord-ipc-{i}").into()).collect()
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: no pointers are passed, and the handle belongs to nobody else.
    unsafe {
        let h = CreateEventW(null_mut(), 1, 0, null_mut());
        if h.is_null() { Err(io::Error::last_os_error()) } else { Ok(OwnedHandle::from_raw_handle(h)) }
    }
}

pub struct Pipe {
    file: File,
    closing: OwnedHandle,
}

impl Pipe {
    /// Fails at once when nobody is listening.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).custom_flags(FILE_FLAG_OVERLAPPED).security_qos_flags(SECURITY_IDENTIFICATION).open(path)?;
        Ok(Self { file, closing: event()? })
    }

    /// Wait for some bytes, or for `shut`.
    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        // SAFETY: `finish` returns only once the system is done with `buf`.
        self.finish(FOREVER, |file, o| unsafe { ReadFile(file, buf.as_mut_ptr(), buf.len() as u32, null_mut(), o) })
    }

    pub fn write(&self, data: &[u8], limit: Duration) -> io::Result<()> {
        // SAFETY: as above, for `data`.
        let n = self.finish(limit.as_millis() as u32, |file, o| unsafe { WriteFile(file, data.as_ptr(), data.len() as u32, null_mut(), o) })?;
        if n == data.len() { Ok(()) } else { Err(io::ErrorKind::WriteZero.into()) }
    }

    pub fn shut(&self) {
        // SAFETY: the handle is ours and open.
        unsafe { SetEvent(self.closing.as_raw_handle()) };
    }

    /// Start an operation and see it through, calling it off after `millis` or on `shut`.
    fn finish(&self, millis: u32, start: impl FnOnce(RawHandle, *mut Overlapped) -> i32) -> io::Result<usize> {
        let done = event()?;
        let file = self.file.as_raw_handle();
        let mut o = Overlapped { internal: [0; 2], offset: 0, event: done.as_raw_handle() };
        let mut n = 0;
        // SAFETY: the handles stay open throughout, and the last call waits until the system no
        // longer uses `o`, also after the operation was called off.
        unsafe {
            if start(file, &mut o) == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_IO_PENDING) {
                    return Err(e);
                }
                let either = [done.as_raw_handle(), self.closing.as_raw_handle()];
                if WaitForMultipleObjects(2, either.as_ptr(), 0, millis) != 0 {
                    CancelIoEx(file, &mut o);
                }
            }
            if GetOverlappedResult(file, &mut o, &mut n, 1) == 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
        }
    }
}
