//! Why the program stopped, as a person would explain it: what went wrong and with which value,
//! where that value came from, and whose call to look at first.
use super::{Entry, Frame, Memory, Module, Reason, Region, RegionKind, Status, Trigger, View, What, Writer, moment::Moment};
use crate::re::{
    call,
    eval::{self, Goes, Naming, Operand, Reading, Values},
    evidence::Evidence,
    flow::{self, Want},
    heap::{self, Block},
    phrase::{Link, Tone, Word, plain},
};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};
use std::sync::LazyLock;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Story {
    /// What went wrong, such as "strlen reads address 0: rcx is 0". Empty if nothing did and there is
    /// only more to say than the reason.
    pub cause: Vec<Word>,
    /// Where the bad value came from, and who called.
    pub origin: Vec<Word>,
    /// The call to look at first, 0 being the innermost.
    pub blame: Option<usize>,
    /// The value worth asking about, for "Where this came from".
    pub ask: Option<Want>,
}

impl Story {
    /// The remarks that `origin` is made of, each of which can stand without the others.
    pub fn remarks(&self) -> impl Iterator<Item = &[Word]> {
        // `next` puts a bare comma between them. Those of a logged call inside of a remark are links.
        self.origin.split(|w| w.link.is_none() && w.text == ", ").filter(|r| !r.is_empty())
    }
}

/// Values that allocators and compilers fill memory with, by what it was then.
const FILLS: [(u32, &str); 8] = [
    (0xCDCD_CDCD, "memory that was never set"),
    (0xCCCC_CCCC, "a local that was never set"),
    (0xBAAD_F00D, "memory that was never set"),
    (0xDDDD_DDDD, "memory that was freed"),
    (0xFEEE_FEEE, "memory that was freed"),
    (0xFDFD_FDFD, "the guard around a block"),
    (0xABAB_ABAB, "the guard behind a block"),
    (0xDEAD_BEEF, "a marker for bad memory"),
];

/// Functions of the C runtime, which many programs have inside of them. Nobody looks for the mistake
/// there. Those that `runtime` knows by a part of their name are not listed.
const RUNTIME: &[&str] = &[
    "CxxThrowException", "RaiseException", "abort", "alldiv", "alldvrm", "allrem", "aulldiv", "aulldvrm", "aullrem", "calloc", "chkstk", "alloca_probe", "exit", "fclose", "fread", "free", "free_base",
    "fwrite", "invalid_parameter", "invalid_parameter_internal", "invalid_parameter_noinfo", "invalid_parameter_noinfo_noreturn", "invoke_watson", "malloc", "malloc_base", "memchr", "memcmp", "memcpy", "memmove", "memset",
    "operator delete", "operator new", "purecall", "qsort", "raise", "realloc", "strcat", "strchr", "strcmp", "strcpy", "strcpy_s", "strlen", "strncmp", "strncpy", "strnlen", "strstr", "terminate",
    "wcscat", "wcschr", "wcscmp", "wcscpy", "wcslen", "wcsncmp", "wcsncpy", "wcsnlen", "wcsstr",
];

/// The general registers as iced numbers them.
const NAMES: [&str; 16] = ["ax", "cx", "dx", "bx", "sp", "bp", "si", "di", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];

/// Whether an address is in a library of Windows. The program itself counts as the user's, wherever
/// it lies.
pub fn theirs(v: &View, va: u64) -> bool {
    static WINDOWS: LazyLock<String> = LazyLock::new(|| format!("{}\\", std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()).to_lowercase()));
    let theirs = |m: &Module| m.path.to_string_lossy().replace('/', "\\").to_lowercase().starts_with(&**WINDOWS);
    v.module_at(va).is_some_and(|m| v.modules.first().is_none_or(|p| p.base != m.base) && theirs(m))
}

/// The innermost call that is in no library of Windows, by its address: what `caller` means in a
/// condition. An address outside all modules, such as that of a bad call, is passed over as well.
pub fn caller(v: &View, frames: &[Frame]) -> Option<u64> {
    frames.iter().enumerate().map(|(n, f)| f.ip.wrapping_sub((n > 0) as u64)).find(|&at| v.module_at(at).is_some() && !theirs(v, at))
}

/// Called by the bar at each stop, with the evidence about the program's memory.
pub fn tell(ev: &Evidence) -> Option<Story> {
    // Whichever call is selected, it is the innermost that came to grief.
    let m = &ev.moment?.innermost();
    let Status::Stopped(reason) = &m.view.status else { return None };
    let mut t = Teller { ev: Evidence { moment: Some(m), ..*ev }, m, v: &m.view, bits: m.view.arch.ptr_size() as u32 * 8, blame: None };
    t.blame = (0..t.v.frames.len().min(64)).find(|&n| t.yours(n));
    let (cause, ask, mut origin) = match reason {
        Reason::Exception { code, name, detail, first_chance } => {
            let (cause, ask) = t.raised(*code, name).or_else(|| t.failure(*code, detail)).unwrap_or_default();
            let mut origin = ask.as_ref().map(|a| t.from(a)).unwrap_or_default();
            t.called(&mut origin);
            if *first_chance {
                t.handled(&mut origin);
            }
            (cause, ask, origin)
        }
        Reason::Breakpoint(id) => t.watched(*id).or_else(|| t.happened(*id)).unwrap_or_default(),
        Reason::Pause => (vec![], None, t.waiting()),
        Reason::Trap => (t.heap(), None, vec![]),
        _ => Default::default(),
    };
    if !matches!(reason, Reason::Exception { .. }) && t.v.ip().is_some_and(|ip| theirs(t.v, ip)) {
        t.called(&mut origin);
    }
    let blame = t.blame;
    (!cause.is_empty() || !origin.is_empty()).then_some(Story { cause, origin, blame, ask })
}

struct Teller<'a> {
    ev: Evidence<'a>,
    m: &'a Moment,
    v: &'a View,
    bits: u32,
    blame: Option<usize>,
}

type Told = (Vec<Word>, Option<Want>);

fn quiet(text: impl Into<String>) -> Word {
    Word::new(text, Tone::Quiet)
}
fn bad(text: impl Into<String>) -> Word {
    Word::new(text, Tone::Bad)
}
fn number(v: u64) -> Word {
    Word::new(format!("{v:X}"), Tone::Number)
}

/// Start another remark, set off from the one before.
fn next(words: &mut Vec<Word>) {
    if !words.is_empty() {
        words.push(quiet(", "));
    }
}

fn capital(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// Whether it belongs to the C runtime, however it is decorated.
fn runtime(name: &str) -> bool {
    let bare = name.trim_start_matches(['_', '@']);
    let bare = bare.split('@').next().unwrap_or(bare);
    // `_vsnprintf_s` and its many relatives.
    let format = bare.trim_end_matches("_l").trim_end_matches("_s");
    let prints = ["printf", "scanf"].iter().find_map(|f| format.strip_suffix(f)).is_some_and(|f| f.chars().all(|c| "cfnsvw".contains(c)));
    let inside = ["__crt_", "__FrameHandler", "_nolock"].iter().any(|part| name.contains(part)) || bare.starts_with("common_") && bare.contains('<');
    name.trim_start_matches('@').starts_with("__") || name.starts_with("std::") || prints || inside || RUNTIME.contains(&bare)
}

/// `f+1C` in two, if it is that.
fn apart(name: &str) -> Option<(&str, u64)> {
    let (f, at) = name.rsplit_once('+')?;
    Some((f, u64::from_str_radix(at, 16).ok()?)).filter(|_| !f.is_empty())
}

impl Teller<'_> {
    // ---- Who

    /// Name of the function around an address of the program. Where only some functions have names, as
    /// in most libraries, the address may be in another one behind it, so then the distance stays.
    fn function(&self, va: u64) -> Option<String> {
        let name = self.ev.name(va)?;
        Some(match apart(&name) {
            Some((f, at)) if self.reaches(va - at, va) => f.into(),
            _ => name,
        })
    }

    /// Whether the function at `start` is known to go on up to `va`.
    fn reaches(&self, start: u64, va: u64) -> bool {
        let sized = self.ev.image.is_some_and(|i| {
            let start = start.wrapping_sub(self.ev.slide);
            i.symbols[i.symbols.partition_point(|s| s.va < start)..].iter().take_while(|s| s.va == start).any(|s| va.wrapping_sub(self.ev.slide) - start < s.size as u64)
        });
        sized || self.unwound(va).is_some_and(|(begin, _)| begin == start)
    }

    /// The function that call `n` called, if that is still known.
    fn target(&self, n: usize) -> Option<u64> {
        let i = self.call_before(self.v.frames.get(n)?.ip)?;
        match self.read(i.ip(), &Moment { frame: n, ..self.m.clone() })?.1.goes {
            Goes::Calls(to) => to,
            _ => None,
        }
    }

    /// Its name.
    fn callee(&self, n: usize) -> Option<String> {
        self.ev.name(self.target(n)?).filter(|f| apart(f).is_none())
    }

    /// Where call `n` is. A caller is at the instruction before the one it goes on with, which can be
    /// the last of its function.
    fn at(&self, n: usize) -> u64 {
        self.v.frames[n].ip.wrapping_sub((n > 0) as u64)
    }

    /// Whether the mistake may be in call `n`.
    fn yours(&self, n: usize) -> bool {
        let at = self.at(n);
        let region = self.m.region_at(at);
        if self.v.module_at(at).is_none() {
            // Generated code is the program's. An image that no list has is a part of Windows, such as
            // the check of control flow guard.
            return region.is_some_and(|r| r.exec && r.kind != RegionKind::Image);
        }
        let near = self.ev.name(at);
        region.is_none_or(|r| r.exec) && !theirs(self.v, at) && !near.is_some_and(|f| runtime(apart(&f).map_or(&*f, |a| a.0)))
    }

    /// What happened, with who did it if that is a library function.
    fn did(&self, what: &str) -> Word {
        let (Some(ip), Some(b)) = (self.v.ip().filter(|ip| self.m.region_at(*ip).is_some()), self.blame.filter(|b| *b > 0)) else { return bad(capital(what)) };
        // Where its own name is not certain, the one that your code called is.
        let own = self.function(ip);
        match own.clone().filter(|f| apart(f).is_none()).or_else(|| self.callee(b)).or(own) {
            Some(f) => bad(format!("{f} {what}")),
            None => bad(capital(what)),
        }
    }

    fn called(&self, out: &mut Vec<Word>) {
        let Some(n) = self.blame.filter(|n| *n > 0) else { return };
        next(out);
        out.push(quiet("called by "));
        // As Calls has it, unless the function is certain.
        let name = self.function(self.at(n)).filter(|f| apart(f).is_none()).or_else(|| self.ev.name(self.v.frames[n].ip));
        out.push(Word::new(name.unwrap_or_else(|| format!("{:X}", self.v.frames[n].ip)), Tone::Name).to(Link::Call(n)));
    }

    // ---- What went wrong

    /// An exception that code asked for, although it is one that instructions cause.
    fn raised(&self, code: u32, name: &str) -> Option<Told> {
        let ip = self.v.ip()?;
        let (i, raise) = (self.decode(ip), self.call_before(ip)?);
        let to = self.read(raise.ip(), self.m).and_then(|r| if let Goes::Calls(to) = r.1.goes { self.ev.name(to?) } else { None });
        let asked = to.is_some_and(|f| f.contains("Raise"));
        let raised = match code {
            0xC000_0005 | 0xC000_0006 => asked,
            0xC000_0094 | 0xC000_0095 => asked || !matches!(i.mnemonic(), Mnemonic::Div | Mnemonic::Idiv | Mnemonic::Into),
            0xC000_001D | 0xC000_0096 => asked,
            _ => false,
        };
        raised.then(|| (vec![bad("Raises an exception"), quiet(": "), Word::new(name.to_lowercase(), Tone::Plain)], None))
    }

    fn failure(&self, code: u32, detail: &str) -> Option<Told> {
        let only = |text: &str| Some((vec![bad(text)], None));
        match code {
            0xC000_0005 | 0xC000_0006 => self.access(detail),
            0xC000_0094 | 0xC000_0095 => self.division(code == 0xC000_0094),
            0xC000_00FD => {
                let names: Vec<_> = (0..self.v.frames.len().min(64)).filter(|&n| self.yours(n)).filter_map(|n| self.function(self.at(n))).collect();
                let mut out = vec![bad("Runs out of stack")];
                // From one time to the next are all that take part.
                if let Some(a) = names.iter().position(|n| names.iter().filter(|m| *m == n).count() >= 4)
                    && let Some(len) = names[a + 1..].iter().position(|n| *n == names[a])
                {
                    let mut round = names[a..=a + len].to_vec();
                    round.sort();
                    round.dedup();
                    let name = |i: usize| Word::new(&*round[i], Tone::Name);
                    out.push(quiet(": "));
                    match round.len() {
                        1 => out.extend([name(0), quiet(" calls itself")]),
                        2 => out.extend([name(0), quiet(" and "), name(1), quiet(" call each other")]),
                        n => out.extend([name(0), quiet(", "), name(1), quiet(format!(" and {} more call each other", n - 2))]),
                    }
                }
                Some((out, None))
            }
            0xE06D_7363 if detail.starts_with("at ") => only("Throws a C++ exception"),
            0xE06D_7363 => {
                // The colon of `std::runtime_error` has no space behind it.
                let (name, text) = detail.split_once(": ").unwrap_or((detail, ""));
                let mut out = vec![bad("Throws "), Word::new(name, Tone::Name)];
                if !text.is_empty() {
                    out.extend([quiet(": "), Word::new(format!("\"{text}\""), Tone::Text)]);
                }
                Some((out, None))
            }
            0xC000_0409 => match detail.strip_prefix("code ")?.split(' ').next()? {
                "2" => only("Wrote past the end of a buffer on the stack"),
                "3" => only("Found a damaged list"),
                "5" => only("Gave a library function an argument that it refuses"),
                "7" => {
                    // By the function that your code called to that end.
                    let how = self.blame.filter(|n| *n > 0).and_then(|n| self.function(self.at(n - 1)).filter(|f| apart(f).is_none()).or_else(|| self.callee(n)));
                    let how = match how {
                        Some(f) if f.contains("ThrowException") => ", for an exception was thrown out of code that lets none out".into(),
                        Some(f) => format!(" with {}", f.trim_start_matches('_')),
                        None => String::new(),
                    };
                    Some((vec![bad("Ends itself"), quiet(how)], None))
                }
                "A" => self.refused().or_else(|| only("Calls a function that is not meant to be called that way")),
                _ => None,
            },
            0xC000_0374 => only("Found the heap damaged by something that ran earlier"),
            0xC000_001D => {
                let i = self.decode(self.v.ip()?);
                let name = format!("{:?}", i.mnemonic()).to_lowercase();
                match i.mnemonic() {
                    Mnemonic::INVALID => only("Runs into bytes that are no instruction"),
                    // Compilers put these where nothing should ever come by.
                    Mnemonic::Ud0 | Mnemonic::Ud1 | Mnemonic::Ud2 => only(&format!("Stops itself with {name}")),
                    _ => only(&format!("Uses {name}, an instruction that this processor does not have")),
                }
            }
            0xC000_0096 => only("Uses an instruction that only Windows may use"),
            _ => None,
        }
    }

    fn pointer(&self, va: u64) -> Option<u64> {
        let mut b = [0; 8];
        let n = self.bits as usize / 8;
        (Memory::read(self.m, va, &mut b[..n]) == n).then(|| u64::from_le_bytes(b))
    }

    fn decode(&self, va: u64) -> Instruction {
        let mut code = [0; 15];
        let n = Memory::read(self.m, va, &mut code);
        Decoder::with_ip(self.bits, &code[..n], va, DecoderOptions::NONE).decode()
    }

    /// The instruction at an address of the program, and what it does with the values of `with`.
    fn read(&self, va: u64, with: &Moment) -> Option<(Instruction, Reading)> {
        let mut code = [0; 15];
        let n = Memory::read(self.m, va, &mut code);
        Some((self.decode(va), eval::read(&code[..n], va, self.bits, with, &self.ev)?))
    }

    /// The call that comes back to an address, if there is one right before it.
    fn call_before(&self, ret: u64) -> Option<Instruction> {
        // The distance of a direct call can look like an indirect one, so that is tried first.
        [5, 2, 3, 4, 6, 7, 8].into_iter().map(|n| self.decode(ret.wrapping_sub(n))).find(|i| {
            i.next_ip() == ret
                && match i.flow_control() {
                    FlowControl::Call => self.m.region_at(i.near_branch_target()).is_some_and(|r| r.exec),
                    FlowControl::IndirectCall => true,
                    _ => false,
                }
        })
    }

    fn access(&self, detail: &str) -> Option<Told> {
        let (how, at) = detail.split_once(" address ")?;
        let at = u64::from_str_radix(at, 16).ok()?;
        if how == "executing" {
            let (mut out, ask) = self.nowhere(at);
            if self.m.region_at(at).is_some_and(|r| !r.exec) {
                out.push(quiet(", which is not code"));
            }
            return Some((out, ask));
        }
        // Windows cannot tell the address if it is none at all, or misaligned, also to 32-bit programs.
        let hidden = at == u64::MAX;
        let read = self.v.ip().and_then(|ip| self.read(ip, self.m));
        if let Some((i, r)) = &read
            && let Some(told) = self.checked(i).or_else(|| self.astray(i, r).filter(|_| hidden))
        {
            return Some(told);
        }
        // No program has the upper half of all addresses.
        let none = |a: u64| a >> 47 != 0;
        let hit = |o: &Operand| o.address.is_some_and(|a| if hidden { none(a) || o.size >= 16 && a % o.size as u64 != 0 } else { at.wrapping_sub(a) < o.size.max(1) as u64 });
        let found = read.as_ref().and_then(|(i, r)| r.operands.iter().enumerate().find(|(_, o)| hit(o)).map(|(k, o)| (i, k as u32, o)));
        // Elsewhere it is right: of an access that begins in good memory it says where that ended.
        let (at, write, name) = match found {
            Some((_, _, o)) => (o.address.filter(|_| hidden).unwrap_or(at), if hidden { o.write } else { how == "writing" }, o.name.as_deref().filter(|n| n.contains('.'))),
            None => (at, how == "writing", None),
        };
        let mut out = vec![self.did(if write { "writes" } else { "reads" })];
        if let Some(n) = name {
            out.extend([quiet(" "), Word::new(n, Tone::Name), quiet(" at")]);
        }
        // It is none at all, and the instruction does not tell which.
        if hidden && found.is_none() {
            out.push(bad(" memory without a valid address"));
            return Some((out, None));
        }
        out.push(bad(format!(" address {at:X}")));
        // Pushes and calls name no operand.
        let sp = if self.bits == 64 { Register::RSP } else { Register::ESP };
        let from: Vec<Register> = found.map_or_else(|| read.iter().filter(|(_, r)| r.reads.iter().chain(&r.writes).any(|t| at.wrapping_sub(t.0) < t.1 as u64)).map(|_| sp).collect(), |(i, k, _)| addressed(i, k));
        let from: Vec<(Register, u64)> = from.into_iter().filter_map(|r| Some((r, self.m.register(r)?))).collect();
        for (n, (r, v)) in from.iter().enumerate() {
            out.push(quiet(if n == 0 { ": " } else { ", " }));
            self.holds(&mut out, *r, *v);
        }
        match found {
            Some((_, _, o)) if hidden && !none(at) => out.push(quiet(format!(", which has to be a multiple of {}", o.size))),
            _ => self.there(&mut out, at, write),
        }
        // The first is the base. Another one is asked about if it leads nowhere itself, not for being a
        // small number, as counts and distances are.
        let astray = |f: &&(Register, u64)| f.1 >= 0x1_0000 && self.m.region_at(f.1).is_none();
        let ask = from.first().filter(|f| f.1 == 0).or_else(|| from.iter().find(astray)).or(from.first()).map(|f| Want::Register(f.0.full_register().number() as u8));
        Some((out, ask))
    }

    fn register(&self, r: Register) -> String {
        let n = r.full_register().number();
        match (n, self.bits) {
            (8.., _) => NAMES[n].into(),
            (_, 64) => format!("r{}", NAMES[n]),
            _ => format!("e{}", NAMES[n]),
        }
    }

    /// `rax is 0`, and what that value gives away about itself.
    fn holds(&self, out: &mut Vec<Word>, r: Register, v: u64) {
        out.extend([Word::new(self.register(r), Tone::Name), quiet(" is "), number(v)]);
        self.about(out, v);
    }

    fn about(&self, out: &mut Vec<Word>, v: u64) {
        let fill = FILLS.iter().find(|f| f.0 == v as u32 && (self.bits == 32 || f.0 == (v >> 32) as u32));
        let text = &v.to_le_bytes()[..self.bits as usize / 8];
        if let Some((_, what)) = fill {
            out.extend([quiet(", as in "), quiet(*what)]);
        } else if text.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
            out.extend([quiet(", which is the text "), Word::new(format!("\"{}\"", String::from_utf8_lossy(text)), Tone::Text)]);
        }
    }

    /// What is at the address, or right before it.
    fn there(&self, out: &mut Vec<Word>, at: u64, write: bool) {
        if !canonical(at) {
            return out.push(quiet(", which no address can be"));
        }
        if let Some(words) = heap::whose(&self.ev, at).and_then(|b| block(b, at)) {
            return out.extend(words);
        }
        if let Some(r) = self.m.region_at(at) {
            let why = match r {
                Region { guard: true, .. } => ", which is guarded",
                Region { read: false, .. } => ", which nobody may use",
                Region { write: false, .. } if write => ", which is read only",
                _ => return,
            };
            return out.push(quiet(why));
        }
        // Whoever runs off the end of something was in it before.
        let i = self.v.regions.partition_point(|r| r.range.end <= at);
        if let Some(r) = i.checked_sub(1).and_then(|i| self.v.regions.get(i)).filter(|r| at - r.range.end < 0x1000 && at >= 0x1_0000) {
            let past = at - r.range.end;
            out.push(quiet(if past == 0 { ", right behind the ".into() } else { format!(", {past:X} behind the ") }));
            out.push(Word::new("memory", Tone::Plain).to(Link::Address(r.range.start)));
            out.push(quiet(format!(" from {:X} on", r.range.start)));
        }
    }

    /// The program went to an address where nothing can run.
    fn nowhere(&self, at: u64) -> Told {
        let size = self.bits as u64 / 8;
        let goes = || (vec![bad(format!("Goes to address {at:X}"))], None);
        let Some(call) = self.v.sp().and_then(|sp| self.call_before(self.pointer(sp)?)) else {
            // Nobody has called, so it was a `ret` that went there.
            return self.v.sp().map(|sp| sp.wrapping_sub(size)).filter(|slot| self.pointer(*slot) == Some(at)).map_or_else(goes, |slot| self.returns(at, slot));
        };
        if call.flow_control() == FlowControl::Call {
            return (self.leaves(&call, at), None);
        }
        // Arguments and stack slots are named by where the stack pointer was before the call.
        let before = Moment { frame: 1, ..self.m.clone() };
        let on = if call.op0_kind() == OpKind::Memory && call.memory_base().full_register() == Register::RSP { &before } else { self.m };
        let Some(o) = self.read(call.ip(), on).and_then(|r| r.1.operands.into_iter().next()).filter(|o| o.value == Some(at)) else { return goes() };
        // Whoever was called may have jumped on by way of the same register, unless it is one that has
        // to be handed back.
        let kept = |r: Register| self.v.frames.get(1).is_some_and(|f| f.sure & 1 << r.full_register().number() != 0);
        let how = if o.address.is_some() || kept(call.op0_register()) { "Calls" } else { "Goes to" };
        self.through(how, at, &call, &o)
    }

    /// It went to `at` by way of the first operand of an instruction.
    fn through(&self, how: &str, at: u64, i: &Instruction, o: &Operand) -> Told {
        let mut out = vec![bad(format!("{how} address {at:X}")), quiet(": ")];
        if let Some(a) = o.address {
            out.extend([Word::new(o.name.clone().unwrap_or_else(|| short(&o.text)), Tone::Name), quiet(" is "), number(at)]);
            self.about(&mut out, at);
            return (out, Some(Want::Memory(a..a + self.bits as u64 / 8)));
        }
        self.holds(&mut out, i.op0_register(), at);
        (out, Some(Want::Register(i.op0_register().full_register().number() as u8)))
    }

    /// A `ret` took `at` from `slot`.
    fn returns(&self, at: u64, slot: u64) -> Told {
        let mut out = vec![bad(format!("Returns to address {at:X}"))];
        self.about(&mut out, at);
        out.push(quiet(", so the stack was overwritten"));
        (out, Some(Want::Memory(slot..slot + self.bits as u64 / 8)))
    }

    /// What was called went on to `at` by a jump, and so is no call on the stack any more.
    fn leaves(&self, call: &Instruction, at: u64) -> Vec<Word> {
        let to = call.near_branch_target();
        match self.function(to) {
            Some(f) => vec![Word::new(f, Tone::Name).to(Link::Address(to)), bad(format!(" jumps to address {at:X}"))],
            None => vec![bad(format!("Jumps to address {at:X}"))],
        }
    }

    /// The processor refuses to go to what can be no address, and stays where it is.
    fn astray(&self, i: &Instruction, r: &Reading) -> Option<Told> {
        let how = match i.flow_control() {
            FlowControl::Return => {
                let slot = self.v.sp()?;
                return self.pointer(slot).filter(|at| !canonical(*at)).map(|at| self.returns(at, slot));
            }
            FlowControl::IndirectCall => "Calls",
            FlowControl::IndirectBranch => "Jumps to",
            _ => return None,
        };
        let o = r.operands.first()?;
        Some(self.through(how, o.value.filter(|at| !canonical(*at))?, i, o))
    }

    /// With control flow guard, Windows looks up each pointer that is to be called in a table with
    /// a bit for every 16 bytes. For a bad one there is no table, so the failure is that of the lookup.
    fn checked(&self, i: &Instruction) -> Option<Told> {
        let (size, pointer) = if self.bits == 64 { (4, Register::RAX) } else { (3, Register::ECX) };
        let at = self.m.register(pointer)?;
        let shift = self.decode(i.ip().wrapping_sub(size));
        let looks = shift.mnemonic() == Mnemonic::Shr && shift.next_ip() == i.ip() && shift.op0_register() == i.memory_index() && i.memory_index_scale() * 8 == self.bits;
        if !looks || self.yours(0) || self.m.register(i.memory_index())? != at >> shift.immediate8() {
            return None;
        }
        Some((self.looked_up(self.v.sp()?, pointer, at), Some(Want::Register(pointer.full_register().number() as u8))))
    }

    /// The pointer that a check of control flow guard found in `r`. The check goes back to what is at `slot`.
    fn looked_up(&self, slot: u64, r: Register, at: u64) -> Vec<Word> {
        let call = self.pointer(slot).and_then(|ret| self.call_before(ret)).filter(|c| c.flow_control() == FlowControl::Call);
        let mut out = call.map_or_else(|| vec![bad(format!("Goes to address {at:X}"))], |c| self.leaves(&c, at));
        out.push(quiet(": "));
        self.holds(&mut out, r, at);
        out
    }

    /// There was a table to look in, and it says that no function starts at the pointer. By then the
    /// registers are used for something else, but they were put on the stack to be taken back if all
    /// had been well. So what the check would have done next tells where the pointer is.
    fn refused(&self) -> Option<Told> {
        let size = self.bits as u64 / 8;
        let pointer = if self.bits == 64 { Register::RAX } else { Register::ECX };
        let check = self.v.frames.get(self.blame.filter(|n| *n > 0)? - 1)?;
        let (mut ip, mut sp, mut kept) = (check.ip, check.regs[Register::RSP.number()], None);
        for _ in 0..40 {
            let i = self.decode(ip);
            ip = i.next_ip();
            let on_stack = i.op0_kind() == OpKind::Register && i.op0_register().full_register() == Register::RSP;
            match i.mnemonic() {
                Mnemonic::Pop => {
                    if i.op0_register() == pointer {
                        kept = Some(sp);
                    }
                    sp += size;
                }
                Mnemonic::Add if on_stack => sp = sp.wrapping_add(i.immediate(1)),
                Mnemonic::Lea if on_stack && i.memory_base().full_register() == Register::RSP && i.memory_index() == Register::None => sp = sp.wrapping_add(i.memory_displacement64()),
                Mnemonic::Ret | Mnemonic::Jmp => break,
                _ if on_stack || i.is_invalid() => return None,
                _ => {}
            }
        }
        let at = self.pointer(kept?)?;
        let mut out = self.looked_up(sp, pointer, at);
        if self.m.region_at(at).is_some_and(|r| r.exec) {
            out.push(quiet(", where Windows knows of no function that starts"));
        }
        Some((out, Some(Want::Memory(kept?..kept? + size))))
    }

    fn division(&self, zero: bool) -> Option<Told> {
        let (i, r) = self.read(self.v.ip()?, self.m)?;
        let o = r.operands.first()?;
        let mut out = vec![self.did(if zero { "divides by 0" } else { "divides to more than fits" }), quiet(": ")];
        let ask = if let Some(a) = o.address {
            out.extend([Word::new(o.name.clone().unwrap_or_else(|| short(&o.text)), Tone::Name), quiet(" is "), number(o.value?)]);
            Want::Memory(a..a + o.size as u64)
        } else {
            // The name it has in the instruction: only that part of the register counted.
            out.extend([Word::new(short(&o.text), Tone::Name), quiet(" is "), number(o.value?)]);
            Want::Register(i.op0_register().full_register().number() as u8)
        };
        Some((out, Some(ask)))
    }

    // ---- Where it came from

    fn from(&self, want: &Want) -> Vec<Word> {
        let (chain, _) = flow::origin(&self.ev, want);
        if let Some(c) = chain.first() {
            let link = Link::Spot(self.ev.journal.spot(c.at), c.step);
            let mut out = vec![quiet("from ")];
            out.extend(c.text.iter().map(|w| if w.link.is_none() { w.clone().to(link.clone()) } else { w.clone() }));
            match self.v.ip().and_then(|ip| self.lines(c.at, ip)) {
                Some(n) => out.push(quiet(format!(", {n} line{} up", if n == 1 { "" } else { "s" }))),
                None => {
                    let here = self.v.ip().and_then(|ip| self.function(ip));
                    out.extend(self.function(c.at).filter(|f| !plain(&c.text).contains(&**f) && Some(f) != here.as_ref()).map(|f| quiet(format!(" in {f}"))));
                }
            }
            return out;
        }
        // Nobody saw where it came from, but what failed before it is a good guess for a value that
        // says "nothing".
        let value = match want {
            Want::Register(n) => self.v.registers.iter().find(|r| r.name.trim_start_matches(['r', 'e']) == NAMES[*n as usize].trim_start_matches('r')).map(|r| r.value as u64),
            Want::Memory(_) => None,
        };
        let failed = self.ev.journal.last_failure(self.v.thread).filter(|_| matches!(value, Some(0 | u64::MAX | 0xFFFF_FFFF)));
        failed.map_or(vec![], |e| {
            let mut out = vec![quiet("after ")];
            let link = Link::Spot(e.at, None);
            let sig = if let What::Call { name: Some(n), .. } = &e.what { call::windows(n.rsplit('!').next().unwrap_or(n), self.bits) } else { None };
            out.extend(call::say(e, self.ev.journal.returned(e.seq), sig.as_ref(), false).into_iter().map(|w| if w.link.is_none() { w.to(link.clone()) } else { w }));
            out
        })
    }

    /// Instructions from one place down to another in the same stretch of code.
    fn lines(&self, from: u64, to: u64) -> Option<usize> {
        let mut code = vec![0; usize::try_from(to.checked_sub(from)?).ok().filter(|n| (1..0x400).contains(n))?];
        (Memory::read(self.m, from, &mut code) == code.len()).then_some(())?;
        let mut d = Decoder::with_ip(self.bits, &code, from, DecoderOptions::NONE);
        let n = d.iter().count();
        (d.ip() == to).then_some(n)
    }

    /// Who has an `__except` around this. Whether it wants this exception only its filter knows.
    fn handled(&self, out: &mut Vec<Word>) {
        let Some((n, at)) = (0..self.v.frames.len().min(64)).filter(|&n| self.yours(n)).find_map(|n| Some((n, self.guarded(self.at(n))?))) else { return };
        let name = self.function(self.at(n)).unwrap_or_else(|| format!("{at:X}"));
        let known = out.last().is_some_and(|w| w.text == name || w.text == format!(" in {name}"));
        next(out);
        if known {
            out.push(quiet("which may handle it").to(Link::Address(at)));
        } else {
            out.extend([Word::new(name, Tone::Name).to(Link::Address(at)), quiet(" may handle it")]);
        }
    }

    fn word(&self, va: u64) -> Option<u32> {
        let mut b = [0; 4];
        (Memory::read(self.m, va, &mut b) == 4).then(|| u32::from_le_bytes(b))
    }

    /// Where the function around an address begins, and what x64 programs tell about unwinding the
    /// piece of it that the address is in.
    fn unwound(&self, va: u64) -> Option<(u64, u64)> {
        let m = self.v.module_at(va).filter(|_| self.bits == 64)?;
        let rva = (va - m.base) as u32;
        let pe = m.base + self.word(m.base + 0x3C)? as u64;
        let (table, len) = (m.base + self.word(pe + 24 + 112 + 24)? as u64, self.word(pe + 24 + 112 + 28)? as u64 / 12);
        let (mut low, mut high) = (0, len);
        while low < high {
            let mid = (low + high) / 2;
            if self.word(table + mid * 12)? <= rva { low = mid + 1 } else { high = mid }
        }
        let mut entry = table + low.checked_sub(1)? * 12;
        if rva >= self.word(entry + 4)? {
            return None;
        }
        let info = m.base + self.word(entry + 8)? as u64;
        // A piece of a larger function has the entry of that one behind its own codes.
        for _ in 0..32 {
            let own = m.base + self.word(entry + 8)? as u64;
            let head = self.word(own)?;
            if head >> 3 & 4 == 0 {
                break;
            }
            entry = own + 4 + codes(head);
        }
        Some((m.base + self.word(entry)? as u64, info))
    }

    /// The `__except` block that covers an address.
    fn guarded(&self, va: u64) -> Option<u64> {
        let (_, info) = self.unwound(va)?;
        let base = self.v.module_at(va)?.base;
        let head = self.word(info)?;
        // Bit 0 of the flags: it takes part in the search for a handler.
        if head >> 3 & 1 == 0 {
            return None;
        }
        let handler = info + 4 + codes(head);
        if !self.function(base + self.word(handler)? as u64)?.contains("C_specific_handler") {
            return None;
        }
        let rva = (va - base) as u32;
        (0..self.word(handler + 4)?.min(256) as u64).map(|i| handler + 8 + i * 16).find_map(|s| {
            let jump = self.word(s + 12)?;
            (jump != 0 && (self.word(s)?..self.word(s + 4)?).contains(&rva)).then_some(base + jump as u64)
        })
    }

    /// Under a debugger Windows stops at a breakpoint of its own when the heap is not as it should be.
    fn heap(&self) -> Vec<Word> {
        if !self.v.ip().is_some_and(|ip| theirs(self.v, ip)) {
            return vec![];
        }
        let inner = 0..self.blame.map_or(16, |b| b + 1).min(self.v.frames.len());
        let names: Vec<String> = inner.flat_map(|n| [self.function(self.at(n)), self.callee(n)]).flatten().filter(|f| apart(f).is_none()).collect();
        if names.iter().any(|f| ["FreeHeap", "HeapFree"].iter().any(|free| f.contains(free))) {
            vec![bad("Windows found a bad free"), quiet(": the block is damaged or not in use")]
        } else if names.iter().any(|f| f.contains("Heap")) {
            vec![bad("Windows found the heap damaged")]
        } else {
            vec![]
        }
    }

    // ---- Nothing went wrong

    /// What the access did that a watch waited for.
    fn watched(&self, id: u32) -> Option<(Vec<Word>, Option<Want>, Vec<Word>)> {
        let b = self.v.breakpoints.iter().find(|b| b.id == id)?;
        let size = match b.spec.trigger {
            Trigger::Write(n) | Trigger::ReadWrite(n) => n as u64,
            Trigger::Touch { len, .. } => len as u64,
            _ => return None,
        };
        let start = b.address?;
        let entry = self.ev.journal.rows().rev().take(64).find(|e| e.thread == self.v.thread && matches!(e.what, What::Access { address, size: n, .. } if address < start + size && start < address + n as u64))?;
        let What::Access { write, address, size, old, new, writer, .. } = entry.what else { return None };
        let at = entry.at.address(&self.ev.journal.modules);
        let name = match &b.spec.place {
            super::Place::Path(p) => p.clone(),
            _ => self.ev.name(address).or_else(|| self.ev.member(address)).unwrap_or_else(|| format!("{address:X}")),
        };
        let mut out = vec![Word::new(name, Tone::Name).to(Link::Address(address))];
        match old.filter(|_| write) {
            Some(old) => out.extend([quiet(": "), number(old), quiet(" → "), number(new)]),
            None => out.extend([quiet(if write { " is now " } else { " was read, it is " }), number(new)]),
        }
        let by = match writer {
            Writer::Known => "by ",
            Writer::JustBefore => "just before ",
            Writer::Outside => return Some((out, None, vec![quiet("by Windows")])),
        };
        let who = Word::new(self.ev.name(at).unwrap_or_else(|| format!("{at:X}")), Tone::Name).to(Link::Spot(entry.at, None));
        Some((out, Some(Want::Memory(address..address + size as u64)), vec![quiet(by), who]))
    }

    /// What it was that a row for things that happen waited for.
    fn happened(&self, id: u32) -> Option<(Vec<Word>, Option<Want>, Vec<Word>)> {
        let trigger = self.v.breakpoints.iter().find(|b| b.id == id)?.spec.trigger;
        let plain = |text: &str| Word::new(text, Tone::Plain);
        let of = |e: &&Entry| match e.what {
            What::Module { loaded } => loaded && trigger == Trigger::Load,
            What::Thread { began, .. } => began && trigger == Trigger::Thread,
            What::Said(_) => trigger == Trigger::Say,
            _ => false,
        };
        let e = self.ev.journal.rows().rev().take(64).filter(|e| e.thread == self.v.thread).find(of)?;
        let out = match &e.what {
            What::Said(text) => vec![plain("The program prints "), Word::new(format!("\"{}\"", text.trim_end().replace(['\t', '\n', '\r'], " ")), Tone::Text)],
            What::Thread { start, .. } => {
                let name = self.ev.name(*start).unwrap_or_else(|| format!("{start:X}"));
                vec![plain("A thread begins with "), Word::new(name, Tone::Name).to(Link::Address(*start))]
            }
            _ => {
                let modules = &self.ev.journal.modules;
                vec![Word::new(&*e.at.module(modules)?.name, Tone::Name).to(Link::Address(e.at.address(modules))), plain(" has loaded")]
            }
        };
        Some((out, None, vec![]))
    }

    /// Which threads wait for each other or were told to stay where they are.
    fn waiting(&self) -> Vec<Word> {
        let threads = &self.v.threads;
        let find = |id: u32| threads.iter().find(|t| t.id == id);
        // By its name, or as "thread 9120".
        let name = |out: &mut Vec<Word>, id: u32| match find(id).filter(|t| !t.name.is_empty()) {
            Some(t) => out.push(Word::new(&*t.name, Tone::Plain).to(Link::Thread(id))),
            None => out.extend([quiet("thread "), Word::new(id.to_string(), Tone::Number).to(Link::Thread(id))]),
        };
        let mut out = vec![];
        let first = threads.iter().filter(|t| t.id == self.v.thread).chain(threads).find_map(|t| Some((t.id, t.waits?)));
        let mut told = None;
        if let Some((a, b)) = first {
            name(&mut out, a);
            let other = find(b);
            if other.is_some_and(|t| t.waits == Some(a)) {
                out.push(quiet(" and "));
                name(&mut out, b);
                out.push(quiet(" wait for each other"));
            } else {
                out.push(quiet(" waits for "));
                name(&mut out, b);
                if other.is_some_and(|t| t.held) {
                    out.push(quiet(", which is held"));
                    told = Some(b);
                }
            }
        }
        for t in threads.iter().filter(|t| t.held && Some(t.id) != told).take(2) {
            next(&mut out);
            name(&mut out, t.id);
            out.push(quiet(" is held"));
        }
        out
    }
}

/// Whether a 64-bit processor takes it for an address.
fn canonical(va: u64) -> bool {
    matches!(va >> 47, 0 | 0x1_FFFF)
}

/// Size of the unwind codes behind a header.
fn codes(head: u32) -> u64 {
    (head as u64 >> 16 & 0xFF).div_ceil(2) * 4
}

/// The registers that the address of memory operand `k` is made from.
fn addressed(i: &Instruction, k: u32) -> Vec<Register> {
    let own = match i.op_kind(k) {
        OpKind::Memory => [i.memory_base(), i.memory_index()],
        OpKind::MemorySegRSI => [Register::RSI, Register::None],
        OpKind::MemorySegESI => [Register::ESI, Register::None],
        OpKind::MemorySegRDI | OpKind::MemoryESRDI => [Register::RDI, Register::None],
        OpKind::MemorySegEDI | OpKind::MemoryESEDI => [Register::EDI, Register::None],
        _ => [Register::None; 2],
    };
    own.into_iter().filter(|r| r.is_gpr()).collect()
}

/// `[rcx+8]` of `qword ptr [rcx+8]`.
fn short(operand: &str) -> String {
    operand.rsplit_once("ptr ").map_or(operand, |o| o.1).into()
}

/// What the heap says about an address.
fn block(b: Block, at: u64) -> Option<Vec<Word>> {
    let Block::In { start, size, free } = b else { return None };
    let inside = at.wrapping_sub(start);
    let where_ = if inside < size { format!(", {inside:X} inside a ") } else { ", behind a ".into() };
    Some(vec![quiet(where_), Word::new(if free { "freed block" } else { "block" }, if free { Tone::Bad } else { Tone::Plain }).to(Link::Address(start)), quiet(format!(" of {size} bytes"))])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_of_the_runtime_are_told_from_yours() {
        for f in ["_CxxThrowException", "__report_gsfailure", "@__security_check_cookie@4", "_strlen", "strlen", "std::terminate", "__scrt_common_main_seh", "_abort", "_invalid_parameter_internal", "sprintf", "_vsnprintf_s", "_snwprintf_s_l", "FindHandler<__FrameHandler4>", "common_vsprintf<__crt_stdio_output::standard_base, char>", "_fwrite_nolock"] {
            assert!(runtime(f), "{f}");
        }
        for f in ["strlen_checked", "main", "WinMain", "Player::free", "_start_game", "aborted", "log_printf", "common_name", "FindHandler", "snapshot_s"] {
            assert!(!runtime(f), "{f}");
        }
    }

    #[test]
    fn blocks_in_words() {
        let say = |b, at| block(b, at).map(|w| plain(&w));
        let b = |free| Block::In { start: 0x1000, size: 48, free };
        assert_eq!(say(b(true), 0x1018).unwrap(), ", 18 inside a freed block of 48 bytes");
        assert_eq!(say(b(false), 0x1030).unwrap(), ", behind a block of 48 bytes");
        assert_eq!(say(Block::Unknown, 0x1030), None);
    }

    #[test]
    fn addresses_a_processor_takes() {
        assert!([0, 0x7FFF_FFFF_FFFF, 0xFFFF_8000_0000_0000, u64::MAX].iter().all(|a| canonical(*a)));
        assert!([0x8000_0000_0000, 0x4141_4141_4141_4141].iter().all(|a| !canonical(*a)));
    }
}
