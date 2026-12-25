//! Structures of the Windows API and of a process's memory.
use super::{How::*, *};
use view::Look;

const fn check(size: (u32, u32), align: (u8, u8), how: How, run: fn(&View, usize) -> Option<Fit>) -> Check {
    Check { size, align, how, run }
}

pub const CHECKS: &[Check] = &[
    check((8, 16), (4, 8), Plain, counted_string),
    check((8, 16), (4, 8), Solid, list_entry),
    check((16, 16), (4, 4), Plain, guid),
    check((16, 16), (4, 4), Shy, filetime),
    check((16, 16), (2, 2), Plain, systemtime),
    check((24, 24), (4, 4), Shy, unix_time),
    check((24, 40), (4, 8), Plain, critical_section),
    check((LDR.0 as u32, LDR.1 as u32), (4, 8), Solid, ldr_entry),
    check((0x488, 0x7D0), (8, 8), Solid, peb),
    check((0x1000, 0x1838), (8, 8), Solid, teb),
    // Aligned to 16 in memory, but dumps store them wherever there is room.
    check((716, 1232), (2, 2), Plain, context),
    check((80, 152), (4, 8), Plain, exception_record),
    check((8, 16), (4, 8), Solid, exception_pointers),
    check((48, 80), (4, 8), Plain, wndclass),
    check((68, 104), (4, 8), Plain, startupinfo),
    check((16, 24), (4, 8), Shy, process_information),
    check((592, 592), (4, 4), Solid, find_data),
    check((556, 568), (4, 8), Solid, process_entry),
    check((20, 32), (4, 8), Shy, overlapped),
    check((16, 16), (4, 4), Plain, sockaddr_in),
    check((28, 28), (4, 4), Plain, sockaddr_in6),
    check((16, 24), (4, 8), Plain, variant),
    check((28, 48), (4, 8), Plain, memory_information),
    check((36, 48), (4, 8), Plain, system_info),
    check((284, 284), (4, 4), Plain, os_version),
    check((24, 32), (4, 8), Shy, std_string),
    check((12, 24), (4, 8), Shy, std_vector),
];

/// Give up on a candidate unless this holds.
macro_rules! need {
    ($e:expr) => {
        if !$e {
            return None;
        }
    };
}
pub(super) use need;

fn quote(s: &str) -> String {
    let short: String = s.chars().take(48).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if short.len() < s.len() { format!("\"{short}...\"") } else { format!("\"{short}\"") }
}

/// Can this be the memory of a running program? Much is never part of a file's initial data.
fn live(v: &View) -> bool {
    v.space.dump || v.space.image.is_none()
}

fn handle(v: u64) -> bool {
    v != 0 && v < 0x10_0000 && v.is_multiple_of(4)
}

/// `UNICODE_STRING` or `ANSI_STRING`.
fn counted_string(v: &View, b: usize) -> Option<Fit> {
    let (len, max) = (v.u16(b)?, v.u16(b + 2)?);
    need!(len > 0 && len <= max);
    let w = v.space.ptr;
    let to = v.at(b + w)?;
    need!(to.ok());
    let padded = w == 4 || v.u32(b + 4)? == 0;
    let spare = max - len;
    let size = w * 2;
    let mut bits = v.space.worth(to) + 3.0;
    if let Look::In(_, at) = to {
        let at = at?;
        let even = len % 2 == 0 && max % 2 == 0;
        let (ty, t) = match even.then(|| v.space.wide(at, len as usize / 2)).flatten().filter(|t| t.bits >= 3.0 * len as f32 / 2.0) {
            Some(t) => ("UNICODE_STRING", t),
            None => ("ANSI_STRING", v.space.narrow(at, len as usize)?),
        };
        let unit = if ty == "UNICODE_STRING" { 2 } else { 1 };
        // Text runs on past `Length` in a view into a longer string, which is rarer.
        bits += t.bits.min(20.0) + if t.ended { 8.0 } else { -4.0 } + if spare == unit || spare == 0 { 6.0 } else { 0.0 } + if padded { 3.0 } else { 0.0 };
        need!(padded || (t.ended && len > 2 * unit));
        // {1, 2, pointer} and the like are common records, and one letter is easily found.
        if len < 3 * unit {
            bits -= if spare == unit || spare == 0 { 6.0 } else { 14.0 };
        }
        if spare > len.max(1024) {
            bits -= 6.0;
        }
        return fit(ty, size, bits, format!("Length {len} fits a {max}-byte buffer, and the pointer leads to {}", quote(&t.text)));
    }
    need!(padded);
    if w == 8 {
        bits += 10.0;
    }
    let ty = if spare == 1 { "ANSI_STRING" } else { "UNICODE_STRING" };
    need!(spare == 1 || (len % 2 == 0 && max % 2 == 0));
    bits += match spare {
        1 | 2 => 12.0,
        0 => 3.0,
        _ if max % 16 == 0 || max == 0xFFFE || max % 100 == 0 || max == 520 => 3.0,
        _ => 0.0,
    };
    // {1, 2}, {4, 6} and so on are more often plain numbers.
    if len < 6 {
        bits -= 8.0;
    }
    fit(ty, size, bits, format!("Length {len} fits a {max}-byte buffer, and a pointer follows"))
}

fn list_entry(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let (f, k) = (v.ptr(b)?, v.ptr(b + w)?);
    need!(f != 0 && k != 0 && f.is_multiple_of(w as u64) && k.is_multiple_of(w as u64));
    let Some(me) = v.va_of(b) else {
        // The address is unknown, but pages keep their alignment in a dump.
        need!(f == k && v.space.look(f).ok() && f & 0xFFF == (v.start + b as u64) & 0xFFF);
        return fit("LIST_ENTRY", w * 2, v.w(20.0, 32.0), "Both links are the same address, which would be this very place in a dump that starts on a page boundary: an empty list");
    };
    if f == me && k == me {
        return fit("LIST_ENTRY", w * 2, v.w(36.0, 50.0), "Both links point back here: an empty list");
    }
    need!(v.space.look(f).ok() && v.space.look(k).ok() && f != me && k != me);
    let back = v.space.deref(f + w as u64).map(|x| x == me);
    let on = v.space.deref(k).map(|x| x == me);
    match (back, on) {
        (Some(true), Some(true)) => fit("LIST_ENTRY", w * 2, v.w(40.0, 50.0), "The next and the previous entry both point back here"),
        (Some(true), None) => fit("LIST_ENTRY", w * 2, v.w(28.0, 36.0), "The next entry points back here"),
        (None, Some(true)) => fit("LIST_ENTRY", w * 2, v.w(28.0, 36.0), "The previous entry points here"),
        _ => None,
    }
}

fn guid(v: &View, b: usize) -> Option<Fit> {
    let g: &[u8; 16] = v.bytes(b, 16)?.try_into().ok()?;
    // Nearly every position fails here, before the table is consulted.
    let com = g[8..] == [0xC0, 0, 0, 0, 0, 0, 0, 0x46];
    if g[8..16] == [0; 8] && g[..8] == [0; 8] {
        return None;
    }
    if let Some(n) = win32::guid(g) {
        return Some(Fit { ty: Type::Prim(Prim::Guid), len: 16, bits: 60.0, name: n.into(), why: format!("The value of {n}") });
    }
    if com {
        return Some(Fit { ty: Type::Prim(Prim::Guid), len: 16, bits: 50.0, name: String::new(), why: "Ends in C000-000000000046, as COM's own identifiers do".into() });
    }
    // A random GUID: fixed version and variant digits, no structure otherwise.
    let random = |g: &[u8]| {
        let mut seen = [0u64; 4];
        g.iter().for_each(|&x| seen[x as usize / 64] |= 1 << (x % 64));
        matches!(g[7] >> 4, 4 | 5) && g[8] >> 6 == 2 && seen.iter().map(|s| s.count_ones()).sum::<u32>() >= 13 && !g.contains(&0)
    };
    need!(!v.exec && random(g));
    let near = [b.checked_sub(16), Some(b + 16)].into_iter().flatten().filter_map(|i| v.bytes(i, 16)).filter(|g| random(g)).count();
    // Data that is random all round proves nothing.
    let around = [b.checked_sub(32).and_then(|i| v.bytes(i, 32)), v.bytes(b + 16, 32)];
    let calm = around.iter().flatten().all(|a| a.iter().filter(|x| **x == 0).count() >= 3);
    // In program data these odds are measured (`guid_precision` in the tests): 0.97 next to
    // another, 0.93 alone among plain data, 0.7 for version 5, and 0.15 otherwise.
    let bits = match (v.va.is_some() && !v.space.dump, near, calm) {
        (true, 1.., _) => 39.0,
        (true, _, true) => if g[7] >> 4 == 4 { 35.0 } else { 28.0 },
        (true, ..) => 16.0,
        _ => 13.0 + near as f32 * 7.0 + if calm { 7.0 } else { 0.0 },
    };
    Some(Fit { ty: Type::Prim(Prim::Guid), len: 16, bits, name: String::new(), why: "Has the version and variant digits of a random GUID".into() })
}

const TICKS: u64 = 10_000_000;
/// 1995 to 2040.
fn ticks(t: u64) -> bool {
    (124_334_784_000_000_000..138_534_624_000_000_000).contains(&t)
}

fn filetime(v: &View, b: usize) -> Option<Fit> {
    let t = v.u64(b)?;
    need!(ticks(t) && live(v));
    // One date in range is chance; a round one, or several alike, is not.
    let round = if t.is_multiple_of(TICKS) { 23.0 } else if t.is_multiple_of(10_000) { 13.0 } else { 0.0 };
    let close = |i: Option<usize>| i.and_then(|i| v.u64(i)).is_some_and(|o| ticks(o) && o.abs_diff(t) < TICKS * 86400 * 365 * 10);
    let near = close(b.checked_sub(8)) as u32 + close(Some(b + 8)) as u32;
    need!(round > 0.0 || near > 0);
    let why = match (round > 0.0, near > 0) {
        (true, true) => "A whole number of milliseconds in a plausible year, next to a similar time",
        (true, _) => "A whole number of milliseconds in a plausible year",
        _ => "A plausible date, next to a similar one",
    };
    fit("FILETIME", 8, 9.0 + round + near as f32 * 10.0, why)
}

fn systemtime(v: &View, b: usize) -> Option<Fit> {
    let f = |i: usize| v.u16(b + i * 2);
    let (y, m, dow, d) = (f(0)?, f(1)?, f(2)?, f(3)?);
    need!((1970..2100).contains(&y) && (1..=12).contains(&m) && dow < 7 && (1..=31).contains(&d));
    need!(f(4)? < 24 && f(5)? < 60 && f(6)? < 60 && f(7)? < 1000);
    let shift = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][m as usize - 1];
    let yy = y - (m < 3) as u16;
    let day = (yy + yy / 4 - yy / 100 + yy / 400 + shift + d) % 7;
    need!(day == dow);
    let name = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][dow as usize];
    fit("SYSTEMTIME", 16, 45.0, format!("Every field is in range, and {y}-{m:02}-{d:02} was a {name}"))
}

fn unix_time(v: &View, b: usize) -> Option<Fit> {
    // 2000 to 2038. Before 2010 the same bits are everyday floating-point numbers.
    let ok = |t: u64| (946_684_800..0x8000_0000).contains(&t);
    let early = |t: u64| if t < 0x4B80_0000 { 14.0 } else { 0.0 };
    need!(live(v));
    let one = v.u64(b)?;
    if ok(one) && (v.place() + b as u64).is_multiple_of(8) {
        let near = |i: Option<usize>| i.and_then(|i| v.u64(i)).is_some_and(|o| ok(o) && o.abs_diff(one) < 86400 * 365 * 5);
        let n = near(b.checked_sub(8)) as u32 + near(Some(b + 8)) as u32;
        need!(n > 0 && v.space.ptr == 8 || n > 1);
        return Some(Fit { ty: Type::Prim(Prim::UnixTime(8)), len: 8, bits: 14.0 + n as f32 * 10.0 - early(one), name: String::new(), why: "A plausible date in seconds since 1970, next to a similar one".into() });
    }
    let t = v.u32(b)? as u64;
    // Two similar halves are a pair of small numbers.
    need!(ok(t) && v.space.look(t).offset().is_none() && (t >> 16).abs_diff(t & 0xFFFF) > 0x200);
    // Three different times within a day of each other, wherever this one stands among them.
    let near = |i: usize| b.checked_add(i * 4).and_then(|p| p.checked_sub(8)).and_then(|p| v.u32(p)).is_some_and(|o| ok(o as u64) && o as u64 != t && (o as u64).abs_diff(t) < 86400);
    let n = (0..5).filter(|&i| i != 2 && near(i)).count();
    need!(n >= 2 && (near(1) || near(3)));
    let bits = if v.space.ptr == 4 { 10.0 } else { 13.0 } + n as f32 * 7.0 - early(t);
    Some(Fit { ty: Type::Prim(Prim::UnixTime(4)), len: 4, bits, name: String::new(), why: "A plausible date in seconds since 1970, among others from the same day".into() })
}

fn critical_section(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let (lock, depth) = (v.u32(b + w)? as i32, v.u32(b + w + 4)?);
    // LockCount: -1 when free, below that when held.
    need!((-0x1_0000..0).contains(&lock) && depth < 0x1000);
    let debug = v.ptr(b)?;
    let none = debug == v.w(0xFFFF_FFFF, u64::MAX);
    let look = v.space.look(debug);
    need!(none || look.ok());
    let (owner, sem, spin) = (v.ptr(b + w + 8)?, v.ptr(b + 2 * w + 8)?, v.ptr(b + 3 * w + 8)?);
    // The upper bits of SpinCount are flags.
    need!(spin >> 32 == 0 && spin & 0x00FF_FFFF <= 0x2_0000 && (sem == 0 || handle(sem) || v.space.look(sem).ok() || sem == v.w(0xFFFF_FFFF, u64::MAX)));
    let held = lock != -1;
    need!(if depth > 0 { handle(owner) && held } else { owner == 0 || (held && handle(owner)) });
    // RTL_CRITICAL_SECTION_DEBUG names the section it belongs to.
    let back = look.offset().is_some().then(|| v.space.deref(debug + w as u64)).flatten();
    let size = w * 4 + 8;
    let state = if depth > 0 { format!("held by thread {owner:X}") } else { "free".into() };
    if back.is_some() && v.va.is_some() {
        need!(back == v.va_of(b));
        return fit("RTL_CRITICAL_SECTION", size, v.w(45.0, 60.0), format!("Its debug record points back here, and the lock is {state}"));
    }
    let mut bits = if depth > 0 { 24.0 } else { 22.0 };
    bits += if none { v.w(3.0, 6.0) } else { v.space.worth(look) * 0.6 };
    bits += if spin & 0x00FF_FFFF != 0 { 8.0 } else { 0.0 };
    bits += v.w(0.0, 4.0);
    if none && spin == 0 && depth == 0 {
        bits -= 5.0;
    }
    let spins = if spin & 0x00FF_FFFF != 0 { format!(" and spins {} times", spin & 0x00FF_FFFF) } else { String::new() };
    fit("RTL_CRITICAL_SECTION", size, bits, format!("The lock is {state}{spins}, with no recursion out of step"))
}

/// Text of the `UNICODE_STRING` at `b`, or nothing if its buffer was not saved.
fn string_at(v: &View, b: usize) -> Option<Option<String>> {
    let (len, max) = (v.u16(b)?, v.u16(b + 2)?);
    need!(len > 0 && len <= max && len % 2 == 0 && max % 2 == 0);
    match v.at(b + v.space.ptr)? {
        Look::In(_, Some(o)) => v.space.wide(o, len as usize / 2).filter(|t| t.bits > len as f32 * 2.0).map(|t| Some(t.text)),
        l => l.ok().then_some(None),
    }
}

/// Sizes since Windows 8, as far as the fields are documented by the debug information.
pub const LDR: (usize, usize) = (0xA8, 0x120);

fn ldr_entry(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let base = v.ptr(b + 6 * w)?;
    need!(base != 0 && base & 0xFFFF == 0);
    let size = v.u32(b + 8 * w)? as u64;
    let entry = v.ptr(b + 7 * w)?;
    need!(size >= 0x1000 && size & 0xFFF == 0 && (entry == 0 || (base..base.checked_add(size)?).contains(&entry)));
    need!((0..4).all(|i| v.at(b + i * w).is_some_and(|l| l.ok())));
    let (full, short) = (string_at(v, b + 9 * w)?, string_at(v, b + 11 * w)?);
    let mut bits = v.w(16.0, 34.0);
    let why = match (&full, &short) {
        (Some(f), Some(s)) => {
            need!(f.to_lowercase().ends_with(&s.to_lowercase()));
            bits += 30.0;
            format!("Describes {s}, loaded at {base:X}")
        }
        _ => format!("Two strings, and an entry point inside a module at {base:X}"),
    };
    Some(Fit { name: short.unwrap_or_default(), ..fit("LDR_DATA_TABLE_ENTRY", v.w(LDR.0, LDR.1), bits, why)? })
}

fn peb(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    // Mutant is always -1.
    need!(v.ptr(b + w)? == v.w(0xFFFF_FFFF, u64::MAX) && v.u8(b + 2)? <= 1);
    let base = v.ptr(b + 2 * w)?;
    need!(base != 0 && base & 0xFFFF == 0);
    let (major, minor, build, platform) = v.w((0xA4, 0xA8, 0xAC, 0xB0), (0x118, 0x11C, 0x120, 0x124));
    let (major, minor, build) = (v.u32(b + major)?, v.u32(b + minor)?, v.u16(b + build)?);
    need!((5..=11).contains(&major) && minor <= 3 && build >= 2195 && v.u32(b + platform)? == 2);
    need!((3..5).chain([6]).all(|i| v.at(b + i * w).is_some_and(|l| l.null_or_ok())));
    fit("PEB", v.w(0x488, 0x7D0), 60.0, format!("Describes a process for Windows {major}.{minor} build {build}, with its program at {base:X}"))
}

fn teb(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let me = v.ptr(b + 6 * w)?;
    let page = |x: u64| x != 0 && x & 0xFFF == 0;
    need!(page(me) && v.va_of(b).is_none_or(|a| a == me) && (v.va.is_some() || (v.start + b as u64) & 0xFFF == 0));
    let (top, limit) = (v.ptr(b + w)?, v.ptr(b + 2 * w)?);
    need!(page(top) && page(limit) && limit < top && top - limit <= 1 << 30);
    let (pid, tid, peb) = (v.ptr(b + 8 * w)?, v.ptr(b + 9 * w)?, v.ptr(b + 12 * w)?);
    need!(handle(pid) && handle(tid) && page(peb));
    fit("TEB", v.w(0x1000, 0x1838), 60.0, format!("Points to itself, and describes thread {tid} of process {pid} with its stack at {limit:X}"))
}

fn context(v: &View, b: usize) -> Option<Fit> {
    if v.space.ptr == 8 {
        let arm = v.space.image.is_some_and(|i| i.arch == crate::re::image::Arch::Arm64);
        if arm {
            return arm64_context(v, b);
        }
        let flags = v.u32(b + 0x30)?;
        need!(flags & 0x0010_0000 != 0 && flags & !0xF81F_00FF == 0 && flags & 0x1F != 0);
        let ef = v.u32(b + 0x44)?;
        // Bit 1 of EFLAGS is always set, others are never.
        need!(flags & 1 == 0 || (ef & 2 != 0 && ef & 0xFFC0_8028 == 0));
        let (cs, ss) = (v.u16(b + 0x38)?, v.u16(b + 0x42)?);
        let (rsp, rip) = (v.u64(b + 0x98)?, v.u64(b + 0xF8)?);
        let mode = match (cs, ss) {
            (0x33, 0x2B) => "64-bit program",
            (0x23, 0x2B) => "32-bit program",
            (0x10, 0x18) => "kernel",
            _ => return None,
        };
        let mx = v.u32(b + 0x34)?;
        need!(mx & 0xFFFF_0000 == 0 && rsp.is_multiple_of(8) && v.space.look(rsp).ok());
        let bits = 45.0 + if v.space.look(rip).code() { 8.0 } else { 0.0 };
        return fit("CONTEXT", 1232, bits, format!("Segment registers of a {mode}, valid flags, and code at {rip:X}"));
    }
    let flags = v.u32(b)?;
    need!(flags & 0x1_0000 != 0 && flags & !0xF801_007F == 0 && flags & 7 != 0);
    let ef = v.u32(b + 0xC0)?;
    need!(ef & 2 != 0 && ef & 0xFFC0_8028 == 0);
    let seg = |i| v.u32(b + i).map(|s| s & 0xFFFF);
    need!(matches!((seg(0xBC)?, seg(0xC8)?), (0x23, 0x2B) | (0x1B, 0x23) | (8, 0x10)));
    need!(v.at(b + 0xC4)?.ok());
    let eip = v.u32(b + 0xB8)?;
    fit("CONTEXT", 716, 45.0, format!("Segment registers of a 32-bit program, valid flags, and code at {eip:X}"))
}

fn arm64_context(v: &View, b: usize) -> Option<Fit> {
    let flags = v.u32(b)?;
    need!(flags & 0x40_0000 != 0 && flags & !0xF840_001F == 0 && flags & 7 != 0);
    let (sp, pc) = (v.u64(b + 0x100)?, v.u64(b + 0x108)?);
    // User mode, no illegal state.
    need!(v.u32(b + 4)? & 0x0010_001F == 0 && sp.is_multiple_of(16) && pc.is_multiple_of(4) && v.space.look(sp).ok() && v.space.look(pc).ok());
    fit("CONTEXT", 912, 46.0, format!("Valid flags, an aligned stack pointer, and code at {pc:X}"))
}

pub fn exception_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0xC000_0005 => "ACCESS_VIOLATION",
        0xC000_0006 => "IN_PAGE_ERROR",
        0xC000_001D => "ILLEGAL_INSTRUCTION",
        0xC000_0025 => "NONCONTINUABLE_EXCEPTION",
        0xC000_008C => "ARRAY_BOUNDS_EXCEEDED",
        0xC000_008E => "FLT_DIVIDE_BY_ZERO",
        0xC000_0094 => "INTEGER_DIVIDE_BY_ZERO",
        0xC000_0095 => "INTEGER_OVERFLOW",
        0xC000_0096 => "PRIVILEGED_INSTRUCTION",
        0xC000_00FD => "STACK_OVERFLOW",
        0xC000_0374 => "HEAP_CORRUPTION",
        0xC000_0409 => "STACK_BUFFER_OVERRUN or fail-fast",
        0xC000_0420 => "ASSERTION_FAILURE",
        0xC06D_007E => "delay-loaded module not found",
        0xC06D_007F => "delay-loaded function not found",
        0x8000_0001 => "GUARD_PAGE_VIOLATION",
        0x8000_0002 => "DATATYPE_MISALIGNMENT",
        0x8000_0003 => "BREAKPOINT",
        0x8000_0004 => "SINGLE_STEP",
        0xE06D_7363 => "C++ exception",
        0xE043_4352 => ".NET exception",
        0x406D_1388 => "thread name",
        _ => return None,
    })
}

fn exception_record(v: &View, b: usize) -> Option<Fit> {
    let code = v.u32(b)?;
    let name = exception_name(code)?;
    need!(live(v));
    let w = v.space.ptr;
    let n = v.u32(b + 8 + 2 * w)? as usize;
    let at = v.at(b + 8 + w)?;
    // Non-continuable, or raised by software.
    need!(v.u32(b + 4)? & !0x81 == 0 && n <= 15 && v.at(b + 8)?.null_or_ok() && at.code());
    // A nested exception is one as well.
    need!(v.at(b + 8)?.offset().is_none_or(|o| v.space.u32_at(o).and_then(exception_name).is_some()));
    let info = |i: usize| v.ptr(b + v.w(20, 32) + i * w);
    let mut bits = 24.0 + v.space.worth(at);
    bits += match code {
        0xC000_0005 | 0x8000_0001 => {
            need!(n == 2 && matches!(info(0)?, 0 | 1 | 8));
            12.0
        }
        0xE06D_7363 => {
            need!((3..=4).contains(&n) && info(0)? >> 8 == 0x19_9305);
            30.0
        }
        _ if n <= 4 => 2.0,
        _ => 0.0,
    };
    let ptr = v.ptr(b + 8 + w)?;
    fit("EXCEPTION_RECORD", v.w(80, 152), bits, format!("Code {code:X} ({name}) at {ptr:X}, with {n} parameters"))
}

fn exception_pointers(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let (rec, ctx) = (v.at(b)?.offset()?, v.at(b + w)?.offset()?);
    let name = exception_name(v.space.u32_at(rec)?)?;
    let flags = v.space.u32_at(ctx + v.w(0, 0x30))?;
    need!(flags & v.w(0x1_0000, 0x10_0000) != 0 && flags & 0x07E0_FF00 == 0);
    fit("EXCEPTION_POINTERS", w * 2, 46.0, format!("Leads to an exception record ({name}) and to a register context"))
}

fn wndclass(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let size = v.w(48, 80);
    need!(v.u32(b)? == size as u32 && v.u32(b + 4)? & !0x0003_EFEB == 0);
    let proc = v.at(b + 8)?;
    let extra = |i: usize| v.u32(b + 8 + w + i).is_some_and(|n| n < 0x1_0000);
    need!(proc.code() && extra(0) && extra(4));
    let class = v.ptr(b + 16 + 6 * w)?;
    let at = v.space.look(class);
    let mut bits = 14.0 + v.space.worth(proc) + v.w(4.0, 8.0);
    let text = match at {
        Look::In(_, Some(o)) => Some(v.space.text(o)?),
        // An atom from RegisterClass.
        Look::No | Look::Null if !(0xC000..0x1_0000).contains(&class) => return None,
        _ => None,
    };
    let wide = text.as_ref().is_none_or(|t| t.0);
    let why = match text {
        Some((_, t)) => {
            bits += 16.0;
            format!("Starts with its own size, {size}, and names the window class {}", quote(&t.text))
        }
        None => format!("Starts with its own size, {size}, followed by a pointer to code"),
    };
    fit(if wide { "WNDCLASSEXW" } else { "WNDCLASSEXA" }, size, bits, why)
}

fn startupinfo(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let size = v.w(68, 104);
    // `lpReserved` is null in what programs write, and an address in what Windows returns.
    need!(v.ptr(b)? == size as u64 && v.at(b + w)?.null_or_ok());
    let (desktop, title) = (v.at(b + 2 * w)?, v.at(b + 3 * w)?);
    need!(desktop.null_or_ok() && title.null_or_ok());
    let f = b + 4 * w;
    let flags = v.u32(f + 28)?;
    need!(flags & !0xFFFF == 0 && v.u16(f + 32)? <= 11 && (v.u16(f + 34)? == 0) == (v.ptr(f + v.w(36, 40))? == 0));
    let std = |i: usize| v.ptr(b + size - (3 - i) * w).is_some_and(|h| h == 0 || handle(h) || h == v.w(0xFFFF_FFFF, u64::MAX) || h < 0x2_0000);
    need!((0..3).all(std) && (0..7).all(|i| v.u32(f + i * 4).is_some_and(|n| n < 0x1_0000 || n >= 0xFFFF_0000 || n == 0x8000_0000)));
    // A size on its own, then nothing: that much could be any small record.
    let content = desktop.ok() as u32 + title.ok() as u32 + (flags != 0) as u32;
    let text = [desktop, title].into_iter().filter_map(|l| l.offset()).find_map(|o| v.space.text(o));
    let ansi = text.as_ref().is_some_and(|t| !t.0);
    let bits = v.w(16.0, 24.0) + content as f32 * 4.0 + if text.is_some() { 12.0 } else { 0.0 };
    let why = format!("Starts with its own size, {size}, then window settings that are all in range");
    fit(if ansi { "STARTUPINFOA" } else { "STARTUPINFOW" }, size, bits, why)
}

fn process_information(v: &View, b: usize) -> Option<Fit> {
    need!(live(v));
    let w = v.space.ptr;
    let (p, t) = (v.ptr(b)?, v.ptr(b + w)?);
    let (pid, tid) = (v.u32(b + 2 * w)? as u64, v.u32(b + 2 * w + 4)? as u64);
    need!(handle(p) && handle(t) && handle(pid) && handle(tid) && p != t && pid != tid);
    need!(p < 0x1_0000 && t < 0x1_0000 && p.abs_diff(t) <= 0x40 && pid >= 0x200 && tid >= 0x200 && pid % 16 + tid % 16 != 0);
    fit("PROCESS_INFORMATION", v.w(16, 24), v.w(15.0, 23.0), "Two neighbouring handles, then two numbers of the kind Windows gives processes and threads")
}

const FILE_ATTRIBUTES: u32 = 0x0077_FFF7;

fn find_data(v: &View, b: usize) -> Option<Fit> {
    let attr = v.u32(b)?;
    need!(attr != 0 && attr & !FILE_ATTRIBUTES == 0);
    let time = |i: usize| v.bytes(b + i, 8).map(|t| u64::from_le_bytes(t.try_into().unwrap()));
    let (made, read, wrote) = (time(4)?, time(12)?, time(20)?);
    // FAT keeps no creation or access time.
    need!(ticks(wrote) && (made == 0 || made > 1 << 56 && made < 1 << 58) && (read == 0 || ticks(read)) && v.u32(b + 28)? < 0x1000);
    let at = v.start + b as u64 + 44;
    let (wide, len, name) = match v.space.text(at) {
        Some((w, t)) => (w, if w { 592 } else { 320 }, t.text),
        // Names of one or two letters, "." and "..".
        None => (true, 592, v.space.wide(at, 1).filter(|t| t.bits > 5.0)?.text),
    };
    need!(!name.contains(['/', ':', '*', '?', '"', '<', '>', '|', '\\']));
    fit(if wide { "WIN32_FIND_DATAW" } else { "WIN32_FIND_DATAA" }, len, 48.0, format!("File attributes, three plausible times, and the file name {}", quote(&name)))
}

fn process_entry(v: &View, b: usize) -> Option<Fit> {
    let size = v.w(556, 568);
    need!(v.u32(b)? == size && v.u32(b + 4)? == 0);
    let f = b + v.w(12, 16);
    let w = v.space.ptr;
    let pid = v.u32(b + 8)?;
    // Heap, module, then threads and parent.
    need!(v.ptr(f)? == 0 && v.u32(f + w)? == 0 && v.u32(f + w + 4)? < 0x1_0000 && pid % 4 == 0);
    let name = v.space.text(v.start + (f + w + 20) as u64).filter(|t| t.0)?.1.text;
    fit("PROCESSENTRY32W", size as usize, 50.0, format!("Starts with its own size, {size}, and names the process {} ({pid})", quote(&name)))
}

fn overlapped(v: &View, b: usize) -> Option<Fit> {
    // STATUS_PENDING, nothing transferred yet, and an event to wait for.
    let w = v.space.ptr;
    need!(v.ptr(b)? == 0x103 && v.ptr(b + w)? == 0 && v.u32(b + 2 * w + 4)? == 0);
    need!(handle(v.ptr(b + 2 * w + 8)?));
    fit("OVERLAPPED", v.w(20, 32), v.w(23.0, 28.0), "Status pending (103), nothing transferred yet, and an event handle")
}

fn known_port(p: u16) -> bool {
    matches!(p, 20..=25 | 53 | 67 | 68 | 80 | 110 | 123 | 135 | 137..=139 | 143 | 443 | 445 | 465 | 587 | 993 | 995 | 1080 | 1433 | 1900 | 3128 | 3306 | 3389 | 4444 | 5000 | 5060 | 5353 | 5355 | 5432 | 5900 | 5985 | 6379 | 6667 | 8000 | 8080 | 8443 | 8888 | 9001 | 9050 | 27015)
}

fn sockaddr_in(v: &View, b: usize) -> Option<Fit> {
    need!(v.u16(b)? == 2 && v.zero(b + 8, 8));
    let port = u16::from_be_bytes(v.bytes(b + 2, 2)?.try_into().ok()?);
    let a: [u8; 4] = v.bytes(b + 4, 4)?.try_into().ok()?;
    // A small integer in either order is not an address.
    need!(port != 0 && (a == [0; 4] || (a[0] != 0 && a[1..] != [0, 0, 0] && a[0] < 240 || a == [255; 4])));
    let mut bits = 14.0;
    bits += match a {
        [0, 0, 0, 0] => -4.0,
        [127, 0, 0, 1] => 16.0,
        [10, ..] | [192, 168, ..] | [172, 16..=31, ..] | [169, 254, ..] => 9.0,
        [255, 255, 255, 255] => 0.0,
        [_, _, 0, 0] | [_, 0, _, 0] => -4.0,
        _ => 5.0,
    };
    bits += if known_port(port) { 8.0 } else if port >= 1024 { 2.0 } else { 0.0 };
    // {2, 1} and the like: two small numbers read as port 256.
    if port % 256 == 0 {
        bits -= 6.0;
    }
    fit("sockaddr_in", 16, bits, format!("IPv4 address {}.{}.{}.{} port {port}, with the padding empty", a[0], a[1], a[2], a[3]))
}

fn sockaddr_in6(v: &View, b: usize) -> Option<Fit> {
    need!(v.u16(b)? == 23 && v.u32(b + 4)? & 0xFFF0_0000 == 0 || v.u16(b)? == 23 && v.bytes(b + 4, 4)?[0] == 0);
    let port = u16::from_be_bytes(v.bytes(b + 2, 2)?.try_into().ok()?);
    let a: [u8; 16] = v.bytes(b + 8, 16)?.try_into().ok()?;
    let ip = std::net::Ipv6Addr::from(a);
    let scope = v.u32(b + 24)?;
    let flow = v.u32(b + 4)?;
    let kind = match a {
        _ if ip.is_loopback() => 26.0,
        [0xFE, 0x80, 0, 0, 0, 0, 0, 0, ..] => 30.0,
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, x, ..] if x != 0 => 30.0,
        [0x20, 1, ..] | [0x26 | 0x2A | 0x24, ..] | [0xFC | 0xFD, ..] => 8.0,
        _ => return None,
    };
    need!(port != 0 && scope < 0x1000 && flow == 0);
    fit("sockaddr_in6", 28, 14.0 + kind + if known_port(port) { 6.0 } else { 0.0 }, format!("IPv6 address {ip} port {port}"))
}

fn variant(v: &View, b: usize) -> Option<Fit> {
    // Only strings leave enough to go by: a BSTR has its length in front.
    need!(v.u16(b)? == 8 && v.zero(b + 2, 6));
    let at = v.at(b + 8)?.offset()?;
    let len = v.space.u32_at(at.checked_sub(4)?)? as usize;
    need!(len > 0 && len < 0x1_0000 && len % 2 == 0);
    let t = v.space.wide(at, len / 2).filter(|t| t.ended)?;
    fit("VARIANT", v.w(16, 24), 30.0 + t.bits.min(20.0), format!("Type 8 is a string, and the pointer leads to one with its length in front: {}", quote(&t.text)))
}

fn memory_information(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let (base, alloc) = (v.ptr(b)?, v.ptr(b + w)?);
    let r = b + v.w(12, 24);
    let (size, state, prot, ty) = (v.ptr(r)?, v.u32(r + w)?, v.u32(r + w + 4)?, v.u32(r + w + 8)?);
    let protection = |p: u32| p & 0xFF != 0 && (p & 0xFF).is_power_of_two() && p & !0x7FF == 0;
    need!(state == 0x1000 && matches!(ty, 0x2_0000 | 0x4_0000 | 0x100_0000) && protection(prot));
    need!(size != 0 && size & 0xFFF == 0 && base & 0xFFF == 0 && alloc != 0 && alloc & 0xFFFF == 0 && alloc <= base && protection(v.u32(b + 2 * w)?));
    fit("MEMORY_BASIC_INFORMATION", v.w(28, 48), 55.0, format!("{size:X} committed bytes at {base:X}, with valid protection flags"))
}

fn system_info(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    let arch = v.u16(b)?;
    need!(matches!(arch, 0 | 5 | 9 | 12) && v.u16(b + 2)? == 0 && matches!(v.u32(b + 4)?, 0x1000 | 0x4000 | 0x1_0000));
    need!(v.ptr(b + 8)? == 0x1_0000 && v.ptr(b + 8 + w)? & 0xFFFF == 0xFFFF);
    let n = v.u32(b + 8 + 3 * w)?;
    need!((1..=1024).contains(&n) && v.u32(b + 16 + 3 * w)? == 0x1_0000);
    fit("SYSTEM_INFO", v.w(36, 48), 60.0, format!("Page size, address limits and {n} processors"))
}

fn os_version(v: &View, b: usize) -> Option<Fit> {
    let size = v.u32(b)?;
    let (ty, len) = match size {
        284 => ("OSVERSIONINFOEXW", 284),
        276 => ("OSVERSIONINFOW", 276),
        156 => ("OSVERSIONINFOEXA", 156),
        148 => ("OSVERSIONINFOA", 148),
        _ => return None,
    };
    let (major, minor, build) = (v.u32(b + 4)?, v.u32(b + 8)?, v.u32(b + 12)?);
    need!((5..=11).contains(&major) && minor <= 3 && (2195..60000).contains(&build) && v.u32(b + 16)? == 2);
    fit(ty, len, 50.0, format!("Starts with its own size, {size}, then Windows {major}.{minor} build {build}"))
}

fn std_string(v: &View, b: usize) -> Option<Fit> {
    need!(live(v));
    let w = v.space.ptr;
    let (n, cap) = (v.ptr(b + 16)? as usize, v.ptr(b + 16 + w)? as usize);
    need!(n > 0 && n <= cap && cap <= 1 << 24);
    let len = 16 + 2 * w;
    let base = v.w(4.0, 10.0);
    let at = v.start + b as u64;
    let short = |ty: &str, text: String, bits: f32| fit(ty, len, base + bits, format!("Length {n} and capacity {cap} match the text {} stored inside", quote(&text)));
    if cap == 15 {
        let t = v.space.narrow(at, n).filter(|t| t.ended && !t.text.contains('\0'))?;
        return short("std::string", t.text, 8.0 + 4.0 * n as f32);
    }
    if cap == 7 {
        let t = v.space.wide(at, n).filter(|t| t.ended && t.bits >= 6.0 * n as f32)?;
        return short("std::wstring", t.text, 8.0 + t.bits);
    }
    need!(cap >= 8);
    let to = v.at(b)?;
    let o = to.offset()?;
    let (ty, t) = match v.space.narrow(o, n).filter(|t| cap > 15 && t.ended) {
        Some(t) => ("std::string", t),
        None => ("std::wstring", v.space.wide(o, n).filter(|t| t.ended && t.bits >= 6.0 * n as f32)?),
    };
    if n < 4 {
        return None;
    }
    // Fresh strings get room for a multiple of 16 bytes with the terminator; only growth breaks that.
    let unit = if ty == "std::string" { 15 } else { 7 };
    let room = if cap & unit == unit { 8.0 } else { 0.0 };
    fit(ty, len, base + v.space.worth(to) + room + t.bits.min(20.0), format!("Length {n} and capacity {cap} match the text it points to: {}", quote(&t.text)))
}

fn std_vector(v: &View, b: usize) -> Option<Fit> {
    need!(v.space.dump);
    let w = v.space.ptr;
    let (first, last, end) = (v.ptr(b)?, v.ptr(b + w)?, v.ptr(b + 2 * w)?);
    need!(first < last && last <= end && end - first <= 1 << 24 && first.is_multiple_of(2 * w as u64));
    let (Look::In(s, Some(_)), Look::In(t, _)) = (v.space.look(first), v.space.look(end - 1)) else { return None };
    // Elements live in one block of ordinary memory, not in a module or on a stack.
    // They grow by half, so more spare room than that means something else.
    need!((end - first) * 2 <= (last - first) * 3 + 64);
    need!(s.va == t.va && s.write && s.name == "memory" && (last - first).is_multiple_of(4) && (end - first).is_multiple_of(4));
    // Part of a longer rising row of pointers.
    let rising = |x: Option<u64>| x.is_some_and(|x| x.abs_diff(first) < 1 << 24);
    need!(!rising(b.checked_sub(w).and_then(|p| v.ptr(p))) && !rising(v.ptr(b + 3 * w)));
    // An allocator hands out blocks with a header in front, on 16 bytes.
    let bits = v.w(16.0, 21.0) + if last == end { 3.0 } else { 0.0 };
    fit("std::vector", w * 3, bits, format!("Begin, end and capacity in one block: {} bytes used of {}", last - first, end - first))
}
