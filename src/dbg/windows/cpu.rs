//! Registers of one thread, 64-bit or 32-bit (WOW64), by name.
use super::memory::Remote;
use crate::{
    dbg::{Group, Register},
    re::image::Arch,
};
use std::ops::Range;
use windows_sys::Win32::{Foundation::HANDLE, System::Diagnostics::Debug::*};

pub const TRAP: u32 = 1 << 8;
/// Resume flag: do not hit an execution breakpoint in a debug register at this very instruction.
pub const RESUME: u32 = 1 << 16;
/// What `dr6` says about why a thread traps: which debug registers it ran into, or that it did a single step.
pub const TOLD: u64 = 0x400F;
const AVX: u32 = 2;

pub const SP: usize = 4;
pub const BP: usize = 5;

/// Which registers to hand back to Windows.
#[derive(Clone, Copy, PartialEq)]
pub enum Part {
    /// Instruction pointer, stack pointer and flags. Safe at any time, even inside a system call.
    Control,
    General,
    Float,
    Upper,
    Debug,
}

#[repr(C, align(16))]
#[derive(Clone, Default)]
struct Aligned(CONTEXT);

#[derive(Clone, Default)]
pub struct Cpu {
    native: Aligned,
    /// Upper halves of the YMM registers, when the processor has them.
    upper: Option<[u128; 16]>,
    /// The 32-bit side of a WOW64 thread.
    wow: Option<WOW64_CONTEXT>,
    between: bool,
}

/// Room for the variable-size context that carries the YMM registers.
pub struct Exchange {
    _room: Vec<u128>,
    context: *mut CONTEXT,
    avx: bool,
}

impl Exchange {
    pub fn new() -> Self {
        unsafe {
            let avx = GetEnabledXStateFeatures() & (1 << AVX) != 0;
            let flags = CONTEXT_ALL_AMD64 | if avx { CONTEXT_XSTATE_AMD64 } else { 0 };
            let mut len = 0;
            InitializeContext(std::ptr::null_mut(), flags, std::ptr::null_mut(), &mut len);
            let mut room = vec![0u128; (len as usize).max(size_of::<CONTEXT>()) / 16 + 8];
            let mut context = std::ptr::null_mut();
            len = (room.len() * 16) as u32;
            if InitializeContext(room.as_mut_ptr() as _, flags, &mut context, &mut len) == 0 {
                context = std::ptr::null_mut();
            }
            Self { _room: room, context, avx }
        }
    }

    /// Registers of a thread. `wow` is where a 32-bit one goes through 64-bit code.
    pub fn get(&mut self, thread: HANDLE, wow: Option<&Gateway>) -> Option<Cpu> {
        // With it Windows says in the same place whether the thread is in an exception or a system call.
        const ALL: CONTEXT_FLAGS = CONTEXT_ALL_AMD64 | CONTEXT_EXCEPTION_REQUEST_AMD64;
        unsafe {
            let mut cpu = Cpu::default();
            if let Some(c) = self.context.as_mut() {
                c.ContextFlags = ALL;
                if self.avx {
                    c.ContextFlags |= CONTEXT_XSTATE_AMD64;
                    SetXStateFeaturesMask(c, 1 << AVX);
                }
                if GetThreadContext(thread, c) == 0 {
                    return None;
                }
                cpu.native.0 = *c;
                if self.avx {
                    let (mut mask, mut len) = (0, 0);
                    let at = LocateXStateFeature(c, AVX, &mut len) as *const u128;
                    let used = GetXStateFeaturesMask(c, &mut mask) != 0 && mask & (1 << AVX) != 0;
                    // Registers in their initial state are left out, and are zero.
                    cpu.upper = Some(if used && !at.is_null() && len >= 256 { at.cast::<[u128; 16]>().read_unaligned() } else { [0; 16] });
                }
            } else {
                cpu.native.0.ContextFlags = ALL;
                if GetThreadContext(thread, &mut cpu.native.0) == 0 {
                    return None;
                }
            }
            if let Some(gateway) = wow {
                let mut w = WOW64_CONTEXT { ContextFlags: WOW64_CONTEXT_ALL, ..Default::default() };
                if Wow64GetThreadContext(thread, &mut w) == 0 {
                    return None;
                }
                cpu.between = gateway.correct(&cpu.native.0, &mut w);
                cpu.wow = Some(w);
            }
            Some(cpu)
        }
    }

    pub fn set(&mut self, thread: HANDLE, cpu: &Cpu, part: Part) -> bool {
        unsafe {
            if let (Some(w), false) = (&cpu.wow, matches!(part, Part::Debug | Part::Upper)) {
                let mut w = *w;
                w.ContextFlags = match part {
                    Part::Control => WOW64_CONTEXT_CONTROL,
                    Part::General => WOW64_CONTEXT_CONTROL | WOW64_CONTEXT_INTEGER | WOW64_CONTEXT_SEGMENTS,
                    _ => WOW64_CONTEXT_EXTENDED_REGISTERS,
                };
                return Wow64SetThreadContext(thread, &w) != 0;
            }
            let mut n = cpu.native.clone();
            n.0.ContextFlags = match part {
                Part::Control => CONTEXT_CONTROL_AMD64,
                Part::General => CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64 | CONTEXT_SEGMENTS_AMD64,
                Part::Float => CONTEXT_FLOATING_POINT_AMD64,
                Part::Debug => CONTEXT_DEBUG_REGISTERS_AMD64,
                Part::Upper => {
                    let (Some(c), Some(upper)) = (self.context.as_mut(), &cpu.upper) else { return false };
                    c.ContextFlags = CONTEXT_FLOATING_POINT_AMD64 | CONTEXT_XSTATE_AMD64;
                    if GetThreadContext(thread, c) == 0 || SetXStateFeaturesMask(c, 1 << AVX) == 0 {
                        return false;
                    }
                    let at = LocateXStateFeature(c, AVX, std::ptr::null_mut()) as *mut [u128; 16];
                    if at.is_null() {
                        return false;
                    }
                    at.write_unaligned(*upper);
                    return SetThreadContext(thread, c) != 0;
                }
            };
            SetThreadContext(thread, &n.0) != 0
        }
    }
}

/// `wow64cpu.dll`, through which a 32-bit program enters Windows and comes back.
pub struct Gateway<'a> {
    pub range: Range<u64>,
    pub remote: &'a Remote,
}

impl Gateway<'_> {
    /// Its code that writes down the 32-bit registers, up to the flags: from `r14`, which is the old
    /// stack pointer after the first instruction, into a block at `r13`.
    const SAVES: [u8; 38] = [
        0x49, 0x87, 0xE6, 0x45, 0x8B, 0x06, 0x49, 0x83, 0xC6, 4, 0x45, 0x89, 0x45, 0x3C, 0x45, 0x89, 0x75, 0x48, 0x4D, 0x8D, 0x5E, 4, 0x41, 0x89, 0x7D, 0x20, 0x41, 0x89, 0x75, 0x24, 0x41, 0x89,
        0x5D, 0x28, 0x41, 0x89, 0x6D, 0x38,
    ];
    /// Where its instructions begin.
    const STARTS: [usize; 10] = [0, 3, 6, 10, 14, 18, 22, 26, 30, 34];

    /// Whether a thread is in there. Until its registers are written down Windows tells those from
    /// the last time, which can be long ago: then put the true ones into `w`.
    fn correct(&self, n: &CONTEXT, w: &mut WOW64_CONTEXT) -> bool {
        if n.SegCs != 0x33 || !self.range.contains(&n.Rip) {
            return false;
        }
        let mut code = [0; Self::SAVES.len()];
        let len = self.remote.peek(n.Rip, &mut code);
        let code = &code[..len];
        // On the way to it.
        let (jump, drop_and_jump) = (code.starts_with(&[0x41, 0xFF, 0xA7, 0xF8]), code.starts_with(&[0x48, 0x83, 0xC4, 8, 0xE9]));
        let at = Self::STARTS.into_iter().find(|s| code.starts_with(&Self::SAVES[*s..]));
        // The stack pointer once the address to return to, which is on top, is off the stack.
        let sp = match at {
            _ if jump => n.Rsp + 4,
            _ if drop_and_jump => n.Rsp + 12,
            Some(0) => n.Rsp + 4,
            Some(3 | 6) => n.R14 + 4,
            Some(_) => n.R14,
            None => return true,
        };
        if let Some(ip) = self.remote.u32(sp.wrapping_sub(4)) {
            (w.Eip, w.Esp) = (ip, sp as u32);
            (w.Edi, w.Esi, w.Ebx, w.Ebp) = (n.Rdi as u32, n.Rsi as u32, n.Rbx as u32, n.Rbp as u32);
        }
        true
    }
}

/// Where a register lives: index among the general ones, bit offset and size in bytes.
fn general(name: &str, wide: bool) -> Option<(usize, u32, u8)> {
    const LEGACY: [&str; 8] = ["ax", "cx", "dx", "bx", "sp", "bp", "si", "di"];
    let b = name.as_bytes();
    if let Some(i) = LEGACY.iter().position(|r| *r == name) {
        return Some((i, 0, 2));
    }
    if let Some(i) = name.get(1..).and_then(|n| LEGACY.iter().position(|r| *r == n)) {
        return match b[0] {
            b'e' => Some((i, 0, 4)),
            b'r' if wide => Some((i, 0, 8)),
            _ => None,
        };
    }
    if let Some(i) = ["al", "cl", "dl", "bl"].iter().position(|r| *r == name) {
        return Some((i, 0, 1));
    }
    if let Some(i) = ["ah", "ch", "dh", "bh"].iter().position(|r| *r == name) {
        return Some((i, 8, 1));
    }
    if !wide {
        return None;
    }
    if let Some(i) = ["spl", "bpl", "sil", "dil"].iter().position(|r| *r == name) {
        return Some((i + 4, 0, 1));
    }
    let rest = name.strip_prefix('r')?;
    let (digits, size) = match rest.as_bytes().last()? {
        b'd' => (&rest[..rest.len() - 1], 4),
        b'w' => (&rest[..rest.len() - 1], 2),
        b'b' => (&rest[..rest.len() - 1], 1),
        _ => (rest, 8),
    };
    digits.parse().ok().filter(|i| (8..16).contains(i)).map(|i| (i, 0, size))
}

pub const FLAGS: [(&str, u32); 9] = [("cf", 0), ("pf", 2), ("af", 4), ("zf", 6), ("sf", 7), ("tf", 8), ("if", 9), ("df", 10), ("of", 11)];

impl Cpu {
    /// All zero.
    #[cfg(test)]
    pub fn blank(arch: Arch) -> Self {
        Self { native: Aligned::default(), upper: None, wow: (arch == Arch::X86).then(WOW64_CONTEXT::default), between: false }
    }

    fn wide(&self) -> bool {
        self.wow.is_none()
    }

    /// It is on its way between 32-bit and 64-bit code. Flags set now may be lost.
    pub fn between(&self) -> bool {
        self.between
    }

    /// It has run into something, and has not run on since then.
    pub fn throwing(&self) -> bool {
        self.native.0.ContextFlags & CONTEXT_EXCEPTION_ACTIVE_AMD64 != 0
    }

    /// Windows is at work for it in a system call.
    pub fn calling(&self) -> bool {
        self.native.0.ContextFlags & CONTEXT_SERVICE_ACTIVE_AMD64 != 0
    }

    /// Whether 64-bit Windows is about to bring an exception to the handlers of this 32-bit thread. For
    /// anything else its 32-bit code would have called it.
    pub fn dispatched(&self, remote: &Remote) -> bool {
        let mut b = [0; 7];
        self.wow.is_some()
            && self.native.0.Rip > u32::MAX as u64
            && !self.between
            && remote.peek(self.ip().wrapping_sub(7), &mut b) == 7
            && !b.ends_with(&[0xFF, 0xD2])
            && b != [0x64, 0xFF, 0x15, 0xC0, 0, 0, 0]
    }

    /// Where the processor really is, in a 32-bit program often in 64-bit code.
    pub fn native_ip(&self) -> u64 {
        self.native.0.Rip
    }

    pub fn ip(&self) -> u64 {
        self.wow.as_ref().map_or(self.native.0.Rip, |w| w.Eip as u64)
    }
    pub fn set_ip(&mut self, v: u64) {
        match &mut self.wow {
            Some(w) => w.Eip = v as u32,
            None => self.native.0.Rip = v,
        }
    }
    pub fn flags(&self) -> u32 {
        self.wow.as_ref().map_or(self.native.0.EFlags, |w| w.EFlags)
    }
    pub fn set_flags(&mut self, v: u32) {
        match &mut self.wow {
            Some(w) => w.EFlags = v,
            None => self.native.0.EFlags = v,
        }
    }
    pub fn sp(&self) -> u64 {
        self.gpr(SP)
    }

    /// In processor order: ax, cx, dx, bx, sp, bp, si, di, r8 and on.
    pub fn gpr(&self, i: usize) -> u64 {
        match &self.wow {
            Some(w) => [w.Eax, w.Ecx, w.Edx, w.Ebx, w.Esp, w.Ebp, w.Esi, w.Edi].get(i).map_or(0, |v| *v as u64),
            None => {
                let c = &self.native.0;
                [c.Rax, c.Rcx, c.Rdx, c.Rbx, c.Rsp, c.Rbp, c.Rsi, c.Rdi, c.R8, c.R9, c.R10, c.R11, c.R12, c.R13, c.R14, c.R15][i]
            }
        }
    }
    pub fn set_gpr(&mut self, i: usize, v: u64) {
        match &mut self.wow {
            Some(w) => {
                if let Some(r) = [&mut w.Eax, &mut w.Ecx, &mut w.Edx, &mut w.Ebx, &mut w.Esp, &mut w.Ebp, &mut w.Esi, &mut w.Edi].into_iter().nth(i) {
                    *r = v as u32;
                }
            }
            None => {
                let c = &mut self.native.0;
                let all = [
                    &mut c.Rax, &mut c.Rcx, &mut c.Rdx, &mut c.Rbx, &mut c.Rsp, &mut c.Rbp, &mut c.Rsi, &mut c.Rdi, &mut c.R8, &mut c.R9, &mut c.R10, &mut c.R11,
                    &mut c.R12, &mut c.R13, &mut c.R14, &mut c.R15,
                ];
                if let Some(r) = all.into_iter().nth(i) {
                    *r = v;
                }
            }
        }
    }

    /// A general register or a part of one, by the name that iced has for it.
    pub fn part(&self, r: iced_x86::Register) -> Option<u64> {
        use iced_x86::Register as R;
        let v = r.is_gpr().then(|| self.gpr(r.full_register().number()))?;
        let v = if matches!(r, R::AH | R::BH | R::CH | R::DH) { v >> 8 } else { v };
        Some(if r.size() == 8 { v } else { v & ((1 << (r.size() * 8)) - 1) })
    }

    /// Set one of these with 32 or 64 bits as an instruction does: the shorter one clears the rest.
    pub fn set_part(&mut self, r: iced_x86::Register, v: u64) {
        self.set_gpr(r.full_register().number(), if r.size() == 4 { v & 0xFFFF_FFFF } else { v });
    }

    /// dr0 to dr3, dr6 and dr7.
    pub fn debug(&self) -> [u64; 6] {
        let c = &self.native.0;
        [c.Dr0, c.Dr1, c.Dr2, c.Dr3, c.Dr6, c.Dr7]
    }
    pub fn set_debug(&mut self, v: [u64; 6]) {
        let c = &mut self.native.0;
        [c.Dr0, c.Dr1, c.Dr2, c.Dr3, c.Dr6, c.Dr7] = v;
    }

    /// The legacy x87/SSE area, in the layout of the `fxsave` instruction.
    fn fx(&self) -> &[u8; 512] {
        match &self.wow {
            Some(w) => &w.ExtendedRegisters,
            // Both are plain bytes of the same size.
            None => unsafe { &*(&raw const self.native.0.Anonymous).cast() },
        }
    }
    fn fx_mut(&mut self) -> &mut [u8; 512] {
        match &mut self.wow {
            Some(w) => &mut w.ExtendedRegisters,
            None => unsafe { &mut *(&raw mut self.native.0.Anonymous).cast() },
        }
    }
    fn fx_value(&self, at: usize, size: usize) -> u128 {
        let mut b = [0; 16];
        b[..size].copy_from_slice(&self.fx()[at..at + size]);
        u128::from_le_bytes(b)
    }

    /// Value and size in bytes of any general register, sub-register, flag or segment.
    pub fn value(&self, name: &str) -> Option<(u64, u8)> {
        let wide = self.wide();
        if let Some((i, shift, size)) = general(name, wide) {
            let v = self.gpr(i) >> shift;
            return Some((if size == 8 { v } else { v & ((1 << (size * 8)) - 1) }, size));
        }
        if let Some((_, bit)) = FLAGS.iter().find(|f| f.0 == name) {
            return Some(((self.flags() >> bit & 1) as u64, 1));
        }
        match name {
            "rip" | "rflags" if !wide => None,
            "rip" => Some((self.ip(), 8)),
            "eip" => Some((self.ip() & 0xFFFF_FFFF, 4)),
            "rflags" | "eflags" => Some((self.flags() as u64, 4)),
            _ => self.segment(name).map(|v| (v as u64, 2)),
        }
    }

    fn segment(&self, name: &str) -> Option<u16> {
        let n = &self.native.0;
        let all = match &self.wow {
            Some(w) => [w.SegCs, w.SegDs, w.SegEs, w.SegFs, w.SegGs, w.SegSs].map(|v| v as u16),
            None => [n.SegCs, n.SegDs, n.SegEs, n.SegFs, n.SegGs, n.SegSs],
        };
        ["cs", "ds", "es", "fs", "gs", "ss"].iter().position(|s| *s == name).map(|i| all[i])
    }

    /// Change a register by name. `None` if there is no such register or it cannot be written.
    pub fn set(&mut self, name: &str, v: u128) -> Option<Part> {
        let wide = self.wide();
        if let Some((i, shift, size)) = general(name, wide) {
            let v = v as u64;
            let mask = if size == 8 { u64::MAX } else { (1 << (size * 8)) - 1 };
            // As in the processor, writing 32 bits clears the rest.
            let old = if size == 4 { 0 } else { self.gpr(i) & !(mask << shift) };
            self.set_gpr(i, old | (v & mask) << shift);
            return Some(Part::General);
        }
        if let Some((_, bit)) = FLAGS.iter().find(|f| f.0 == name) {
            self.set_flags(self.flags() & !(1 << bit) | ((v != 0) as u32) << bit);
            return Some(Part::Control);
        }
        let index = |prefix: &str, end: &str, n: usize| name.strip_prefix(prefix)?.strip_suffix(end)?.parse::<usize>().ok().filter(|i| *i < n);
        let vectors = if wide { 16 } else { 8 };
        let (at, size) = match name {
            "rip" if wide => {
                self.set_ip(v as u64);
                return Some(Part::Control);
            }
            "eip" if !wide => {
                self.set_ip(v as u32 as u64);
                return Some(Part::Control);
            }
            "rflags" | "eflags" => {
                self.set_flags(v as u32);
                return Some(Part::Control);
            }
            "fctrl" => (0, 2),
            "fstat" => (2, 2),
            "mxcsr" => {
                self.native.0.MxCsr = v as u32;
                (24, 4)
            }
            _ => {
                if let Some(i) = index("ymm", "h", vectors) {
                    self.upper.as_mut()?[i] = v;
                    return Some(Part::Upper);
                } else if let Some(i) = index("xmm", "", vectors) {
                    (160 + i * 16, 16)
                } else if let Some(i) = index("st", "", 8) {
                    (32 + i * 16, 10)
                } else {
                    (32 + index("mm", "", 8)? * 16, 8)
                }
            }
        };
        self.fx_mut()[at..at + size].copy_from_slice(&v.to_le_bytes()[..size]);
        Some(Part::Float)
    }

    /// Everything worth showing. `before` is the same thread at its previous stop.
    pub fn list(&self, before: Option<&Cpu>) -> Vec<Register> {
        let mut v = self.values();
        if let Some(b) = before {
            for (r, old) in v.iter_mut().zip(b.values()) {
                r.changed = r.value != old.value;
            }
        }
        v
    }

    fn values(&self) -> Vec<Register> {
        const G64: [(&str, usize); 16] = [
            ("rax", 0), ("rbx", 3), ("rcx", 1), ("rdx", 2), ("rsi", 6), ("rdi", 7), ("rbp", 5), ("rsp", 4), ("r8", 8), ("r9", 9), ("r10", 10), ("r11", 11), ("r12", 12),
            ("r13", 13), ("r14", 14), ("r15", 15),
        ];
        const G32: [(&str, usize); 8] = [("eax", 0), ("ebx", 3), ("ecx", 1), ("edx", 2), ("esi", 6), ("edi", 7), ("ebp", 5), ("esp", 4)];
        const ST: [&str; 8] = ["st0", "st1", "st2", "st3", "st4", "st5", "st6", "st7"];
        const XMM: [&str; 16] = [
            "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5", "xmm6", "xmm7", "xmm8", "xmm9", "xmm10", "xmm11", "xmm12", "xmm13", "xmm14", "xmm15",
        ];
        const YMM: [&str; 16] = [
            "ymm0h", "ymm1h", "ymm2h", "ymm3h", "ymm4h", "ymm5h", "ymm6h", "ymm7h", "ymm8h", "ymm9h", "ymm10h", "ymm11h", "ymm12h", "ymm13h", "ymm14h", "ymm15h",
        ];
        let wide = self.wide();
        let ptr = if wide { 8 } else { 4 };
        let mut out = Vec::with_capacity(96);
        let mut add = |name, group, value: u128, size| out.push(Register { name, group, value, size, changed: false });
        for (name, i) in if wide { &G64[..] } else { &G32[..] } {
            add(name, Group::General, self.gpr(*i) as u128, ptr);
        }
        add(if wide { "rip" } else { "eip" }, Group::General, self.ip() as u128, ptr);
        // Our own marks are not the program's business, nor the user's.
        let flags = self.flags() & !RESUME;
        add(if wide { "rflags" } else { "eflags" }, Group::Flags, flags as u128, ptr);
        for (name, bit) in FLAGS {
            add(name, Group::Flags, (flags >> bit & 1) as u128, 0);
        }
        for name in ["cs", "ds", "es", "fs", "gs", "ss"] {
            add(name, Group::Segment, self.segment(name).unwrap_or_default() as u128, 2);
        }
        for (i, name) in ST.into_iter().enumerate() {
            add(name, Group::Float, self.fx_value(32 + i * 16, 10), 10);
        }
        add("fctrl", Group::Float, self.fx_value(0, 2), 2);
        add("fstat", Group::Float, self.fx_value(2, 2), 2);
        add("ftag", Group::Float, self.fx_value(4, 1), 1);
        let vectors = if wide { 16 } else { 8 };
        for (i, name) in XMM.into_iter().enumerate().take(vectors) {
            add(name, Group::Vector, self.fx_value(160 + i * 16, 16), 16);
        }
        if let Some(upper) = &self.upper {
            for (i, name) in YMM.into_iter().enumerate().take(vectors) {
                add(name, Group::Vector, upper[i], 16);
            }
        }
        add("mxcsr", Group::Vector, self.fx_value(24, 4), 4);
        for (name, v) in ["dr0", "dr1", "dr2", "dr3", "dr6", "dr7"].into_iter().zip(self.debug()) {
            add(name, Group::Debug, v as u128, ptr);
        }
        out
    }

    pub fn arch(&self) -> Arch {
        if self.wide() { Arch::X64 } else { Arch::X86 }
    }
}
