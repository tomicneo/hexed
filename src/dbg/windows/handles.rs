//! What a handle of the program stands for.
//!
//! Windows can keep whoever asks about a handle waiting for as long as somebody reads from what is behind
//! it. So one thread of its own does the asking, and pipes and devices are not asked for their names.
use super::{
    memory::Remote,
    sys::{self, Owned},
};
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use windows_sys::{
    Wdk::{
        Foundation::{NtQueryObject, OBJECT_INFORMATION_CLASS, ObjectTypeInformation},
        Storage::FileSystem::{FileFsDeviceInformation, NtQueryVolumeInformationFile},
        System::SystemServices::FILE_FS_DEVICE_INFORMATION,
    },
    Win32::{
        Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, UNICODE_STRING},
        Storage::FileSystem::FILE_DEVICE_DISK,
        System::{
            IO::IO_STATUS_BLOCK,
            Threading::{GetCurrentProcess, GetProcessId, GetThreadId},
        },
    },
};

/// Kinds of files that `windows-sys` has only among things that nobody else needs.
const FILE_DEVICE_NAMED_PIPE: u32 = 0x11;
const FILE_DEVICE_NETWORK_FILE_SYSTEM: u32 = 0x14;
const FILE_DEVICE_CONSOLE: u32 = 0x50;
const OBJECT_NAME: OBJECT_INFORMATION_CLASS = 1;
/// The window is not drawn meanwhile. Answers take microseconds.
const PATIENCE: Duration = Duration::from_millis(50);

#[derive(Default)]
pub struct Handles(Mutex<Known>);

/// What was asked at one stop. Numbers of handles are used again, so nothing of it holds at the next.
#[derive(Default)]
struct Known {
    stop: u64,
    names: HashMap<u64, Option<String>>,
    helper: Option<Helper>,
}

struct Helper {
    ask: mpsc::Sender<u64>,
    answers: mpsc::Receiver<Option<String>>,
    /// The question it has yet to answer although nobody waits for that any more, and the stop it is about.
    late: Option<(u64, u64)>,
}

impl Handles {
    /// A path or name for a handle that is open at this stop.
    pub fn name(&self, program: &Arc<Remote>, stop: u64, value: u64) -> Option<String> {
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Known { stop: of, names, helper } = &mut *known;
        if *of != stop {
            *of = stop;
            names.clear();
        }
        let h = helper.get_or_insert_with(|| Helper::new(program.clone()));
        if let Some((when, what)) = h.late
            && let Ok(name) = h.answers.try_recv()
        {
            h.late = None;
            if when == stop {
                names.insert(what, name);
            }
        }
        if let Some(name) = names.get(&value) {
            return name.clone();
        }
        if h.late.is_some() {
            return None;
        }
        h.ask.send(value).ok()?;
        match h.answers.recv_timeout(PATIENCE) {
            Ok(name) => names.entry(value).or_insert(name).clone(),
            Err(_) => {
                h.late = Some((stop, value));
                None
            }
        }
    }
}

impl Helper {
    /// The thread ends with the session, or once it gets loose.
    fn new(program: Arc<Remote>) -> Self {
        let (ask, questions) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let _ = std::thread::Builder::new().name("handles".into()).spawn(move || {
            for value in questions {
                if answer.send(look(&program, value)).is_err() {
                    break;
                }
            }
        });
        Self { ask, answers, late: None }
    }
}

fn look(program: &Remote, value: u64) -> Option<String> {
    let mut own = std::ptr::null_mut();
    // Those with the highest bits set mean the thread or process that uses them. Windows overlooks the
    // lowest two, but then it is some other number.
    let process = program.handle().filter(|_| value as i32 > 0 && value >> 32 == 0 && value % 4 == 0)?;
    unsafe { DuplicateHandle(process, value as usize as HANDLE, GetCurrentProcess(), &mut own, 0, 0, DUPLICATE_SAME_ACCESS) };
    let own = Owned::new(own)?;
    let kind = words(own.0, ObjectTypeInformation)?;
    let of = |what: &str, id: u32| if id == 0 { what.to_string() } else { format!("{what} {id}") };
    Some(match kind.as_str() {
        "File" => return file(own.0),
        "Process" => of("process", unsafe { GetProcessId(own.0) }),
        "Thread" => of("thread", unsafe { GetThreadId(own.0) }),
        "Key" => words(own.0, OBJECT_NAME).map_or_else(|| "key".into(), |name| key(&name)),
        _ => {
            let kind = if kind == "Mutant" { "mutex".into() } else { kind.to_lowercase() };
            // Without the folder that Windows keeps the names of this session in.
            match words(own.0, OBJECT_NAME) {
                Some(name) => format!("{kind} {}", name.split_once(r"\BaseNamedObjects\").map_or(name.as_str(), |n| n.1)),
                None => kind,
            }
        }
    })
}

fn file(h: HANDLE) -> Option<String> {
    let (mut status, mut device) = (IO_STATUS_BLOCK::default(), FILE_FS_DEVICE_INFORMATION::default());
    let known = unsafe { NtQueryVolumeInformationFile(h, &mut status, &raw mut device as _, size_of_val(&device) as u32, FileFsDeviceInformation) } >= 0;
    match device.DeviceType {
        _ if !known => None,
        FILE_DEVICE_DISK | FILE_DEVICE_NETWORK_FILE_SYSTEM => sys::file_path(h).map(|p| p.display().to_string()),
        FILE_DEVICE_NAMED_PIPE => Some("pipe".into()),
        FILE_DEVICE_CONSOLE => Some("console".into()),
        _ => Some("device".into()),
    }
}

/// The text that Windows puts at the start of its answer, unless it is empty.
fn words(h: HANDLE, class: OBJECT_INFORMATION_CLASS) -> Option<String> {
    // A name can be as long as a path.
    let mut room = vec![0u64; 0x2000];
    let size = size_of_val(&room[..]) as u32;
    unsafe {
        if NtQueryObject(h, class, room.as_mut_ptr() as *mut c_void, size, std::ptr::null_mut()) < 0 {
            return None;
        }
        let text = &*(room.as_ptr() as *const UNICODE_STRING);
        let units = if text.Buffer.is_null() { &[][..] } else { std::slice::from_raw_parts(text.Buffer, text.Length as usize / 2) };
        (!units.is_empty()).then(|| String::from_utf16_lossy(units))
    }
}

/// A key the way people write it.
fn key(name: &str) -> String {
    let short = [(r"\REGISTRY\MACHINE", "HKLM"), (r"\REGISTRY\USER", "HKU")].into_iter().find_map(|(long, short)| {
        let rest = name.get(..long.len()).filter(|n| n.eq_ignore_ascii_case(long)).map(|_| &name[long.len()..])?;
        Some(format!("{short}{rest}"))
    });
    short.unwrap_or_else(|| name.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_short() {
        assert_eq!(key(r"\REGISTRY\MACHINE\SOFTWARE\hexed"), r"HKLM\SOFTWARE\hexed");
        assert_eq!(key(r"\Registry\User\S-1-5"), r"HKU\S-1-5");
        assert_eq!(key(r"\REGISTRY\MACHINE"), "HKLM");
        assert_eq!(key(r"\other"), r"\other");
    }
}
