//! Exceptions in words.
use super::memory::Remote;
use windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD;

pub const BREAKPOINT: u32 = 0x8000_0003;
pub const SINGLE_STEP: u32 = 0x8000_0004;
/// The same two from 32-bit code.
pub const BREAKPOINT_32: u32 = 0x4000_001F;
pub const SINGLE_STEP_32: u32 = 0x4000_001E;
pub const CPP: u32 = 0xE06D_7363;
/// How a program told its debugger a thread's name before Windows 10.
pub const THREAD_NAME: u32 = 0x406D_1388;

pub fn name(code: u32) -> String {
    let known = match code {
        0xC000_0005 => "Access violation",
        0xC000_00FD => "Stack overflow",
        0xC000_001D => "Illegal instruction",
        0xC000_0096 => "Privileged instruction",
        0xC000_0094 => "Integer division by zero",
        0xC000_0095 => "Integer overflow",
        0xC000_008C => "Array bounds exceeded",
        0xC000_008D => "Float denormal operand",
        0xC000_008E => "Float division by zero",
        0xC000_008F => "Float inexact result",
        0xC000_0090 => "Float invalid operation",
        0xC000_0091 => "Float overflow",
        0xC000_0092 => "Float stack check",
        0xC000_0093 => "Float underflow",
        0xC000_02B4 | 0xC000_02B5 => "SIMD float exception",
        0xC000_0006 => "Page could not be read",
        0xC000_0008 => "Invalid handle",
        0xC000_0025 => "Exception that cannot be continued",
        0xC000_0026 => "Invalid exception handler result",
        0xC000_0194 => "Possible deadlock",
        0xC000_0374 => "Heap corruption",
        0xC000_0409 => "Fail fast",
        0xC000_0420 => "Assertion failed",
        0xC000_041D => "Unhandled exception in a callback",
        0xC000_0602 => "Fail fast",
        0xC000_0135 => "A DLL was not found",
        0xC000_0139 => "A DLL lacks a needed function",
        0xC000_0142 => "A DLL failed to start",
        0x8000_0001 => "Guard page touched",
        0x8000_0002 => "Misaligned data",
        BREAKPOINT | BREAKPOINT_32 => "Breakpoint",
        SINGLE_STEP | SINGLE_STEP_32 => "Single step",
        CPP => "C++ exception",
        0xE043_4352 | 0xE043_4F4D => ".NET exception",
        0x0EED_FADE => "Delphi exception",
        0x4001_0005 => "Ctrl+C",
        0x4001_0008 => "Ctrl+Break",
        0x4008_0201 | 0x4008_0202 => "WinRT error",
        0x0000_06BA => "RPC server unavailable",
        _ => return format!("Exception {code:08X}"),
    };
    known.into()
}

/// Exceptions that programs use in normal operation. They pass by unless nobody handles them.
pub fn routine(code: u32) -> bool {
    matches!(code, CPP | 0xE043_4352 | 0xE043_4F4D | 0x0EED_FADE | 0x4001_0005 | 0x4001_0008 | 0x4008_0201 | 0x4008_0202 | 0x0000_06BA)
}

pub fn detail(r: &EXCEPTION_RECORD, place: String, remote: &Remote, pointer: usize) -> String {
    let code = r.ExceptionCode as u32;
    let info = &r.ExceptionInformation[..(r.NumberParameters as usize).min(15)];
    match (code, info) {
        (0xC000_0005 | 0xC000_0006, [how, at, ..]) => {
            let how = match how {
                0 => "reading",
                1 => "writing",
                _ => "executing",
            };
            format!("{how} address {at:X}")
        }
        (0xC000_0409, [why, ..]) => format!("code {why:X} at {place}"),
        (CPP, _) => thrown(info, remote, pointer).unwrap_or_else(|| format!("at {place}")),
        _ => format!("at {place}"),
    }
}

/// Type and message of a thrown C++ object, from the tables the compiler left for `catch`.
fn thrown(info: &[usize], remote: &Remote, pointer: usize) -> Option<String> {
    let (object, throw) = (*info.get(1)? as u64, *info.get(2)? as u64);
    // Tables hold offsets from the module on x64 and plain addresses on x86.
    let base = if pointer == 8 { *info.get(3)? as u64 } else { 0 };
    let list = base + remote.u32(throw + 12)? as u64;
    let count = remote.u32(list)?.min(16) as u64;
    let mut types = vec![];
    for i in 0..count {
        let catchable = base + remote.u32(list + 4 + i * 4)? as u64;
        let descriptor = base + remote.u32(catchable + 4)? as u64;
        types.push(remote.c_string(descriptor + 2 * pointer as u64, 512));
    }
    let name = undecorate(types.first()?);
    let what = types.iter().any(|t| t == ".?AVexception@std@@").then(|| remote.pointer(object + pointer as u64, pointer)).flatten();
    match what.filter(|w| *w != 0).map(|w| remote.c_string(w, 256)).filter(|w| !w.is_empty()) {
        Some(w) => Some(format!("{name}: {w}")),
        None => Some(name),
    }
}

/// `.?AVruntime_error@std@@` to `std::runtime_error`. Anything fancier stays as it is.
fn undecorate(s: &str) -> String {
    let simple = [".?AV", ".?AU"].iter().find_map(|p| s.strip_prefix(p)).and_then(|s| s.strip_suffix("@@")).filter(|s| !s.contains(['?', '$']));
    match (simple, s) {
        (Some(path), _) => path.split('@').rev().collect::<Vec<_>>().join("::"),
        (None, ".H") => "int".into(),
        (None, ".PEAD" | ".PAD" | ".PEBD" | ".PBD") => "text".into(),
        _ => s.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names() {
        assert_eq!(undecorate(".?AVruntime_error@std@@"), "std::runtime_error");
        assert_eq!(undecorate(".?AUPlain@@"), "Plain");
        assert_eq!(undecorate(".?AV?$vec@H@std@@"), ".?AV?$vec@H@std@@");
        assert_eq!(undecorate(".H"), "int");
    }
}
