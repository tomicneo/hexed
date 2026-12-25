//! What one instruction does, against the processor, and lines of assembly and prototypes, against
//! the code and the headers of Windows, which are only read.
mod common;

use common::{Fixture, NARROW, Run, WIDE, both, launch};
use hexed::{
    core::{buffer::Snapshot, jobs::Token},
    dbg::{Breakpoint, Command as Do, Place, Reason, Status, moment::Moment},
    re::{
        assemble,
        call::{self, Conv, Form, Sig},
        disasm,
        eval::{self, Goes, Naming, Values},
        image::{self, Image},
        phrase,
        sym::{Options, debug},
        types::{Types, recognise, win32},
    },
};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Formatter, Instruction, Mnemonic, Register};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::Arc,
};

#[derive(Default, Debug)]
struct Seen {
    steps: usize,
    results: usize,
    memory: usize,
    /// Values out of the list of locks that ntdll keeps. Windows sets their highest bit while the
    /// thread stands and clears it before it goes on.
    marked: usize,
    branches: usize,
    /// Branches whose reason names values.
    reasons: usize,
    /// Instructions that write something nobody predicted.
    silent: BTreeMap<String, usize>,
    kinds: HashSet<Mnemonic>,
}

/// Steps through the program from a function on, or from its start, and compares every instruction
/// with what was said before it ran.
fn walk(f: &Fixture, arguments: &str, from: &str, most: usize) -> Seen {
    let bits = if f.path == WIDE.path { 64 } else { 32 };
    let image = image::parse(&std::fs::read(&f.path).unwrap()).unwrap();
    let start = f.exports.get(from).copied().unwrap_or_else(|| image.entry.unwrap() - image.base);
    let r = Run::start(launch(f, arguments), vec![Breakpoint::at(Place::Module(f.name.clone(), start))]);
    let mut v = r.first();
    let memory = r.session.memory();
    let know = Named { slide: v.ip().unwrap().wrapping_sub(image.base + start), image, bits };
    let mut seen = Seen::default();
    while v.alive() && seen.steps < most {
        let now = Moment::now(v.clone(), memory.clone());
        let ip = v.ip().unwrap();
        let mut code = [0; 15];
        let n = memory.read(ip, &mut code);
        let i = Decoder::with_ip(bits, &code[..n], ip, DecoderOptions::NONE).decode();
        let said = eval::read(&code[..n], ip, bits, &now, &know).unwrap_or_else(|| panic!("nothing about {i} at {ip:X}"));
        let result = eval::result(&code[..n], ip, bits, &now);
        v = r.next(Do::StepInto);
        if !matches!(v.status, Status::Stopped(Reason::Step)) {
            continue;
        }
        // Where Windows itself runs in a virtual machine, the step ends one instruction later.
        if matches!(i.mnemonic(), Mnemonic::Cpuid | Mnemonic::Xgetbv | Mnemonic::Rdtsc | Mnemonic::Rdtscp) {
            continue;
        }
        seen.steps += 1;
        seen.kinds.insert(i.mnemonic());
        let next = v.ip().unwrap();
        let context = || format!("{i} at {ip:X} went to {next:X}: {}\n{said:X?}\n{result:X?}", phrase::plain(&said.sentence));
        let words = phrase::plain(&said.sentence);
        assert!(!words.starts_with("will fail"), "{}", context());
        // The place is only named where something begins.
        if let Some((place, _)) = words.strip_prefix("will jump to ").and_then(|w| w.split_once(", because ")) {
            assert_eq!(Some(place), know.image.name_at(next.wrapping_sub(know.slide)), "{}", context());
        }
        match said.goes {
            // What repeats stays, and the system goes where it wants.
            Goes::On => assert!(next == i.next_ip() || (i.has_rep_prefix() || i.has_repne_prefix()) && next == ip || i.flow_control() != FlowControl::Next, "{}", context()),
            Goes::Falls => assert_eq!(next, i.next_ip(), "{}", context()),
            // Through 64-bit code and Windows, back to 32-bit code.
            Goes::Jumps { .. } if i.is_jmp_far() => {}
            Goes::Jumps { to } | Goes::Calls(to) | Goes::Returns(to) => assert_eq!(Some(next), to, "{}", context()),
        }
        if i.is_jcc_short_or_near() {
            seen.branches += 1;
            seen.reasons += phrase::plain(&said.sentence).split_once("because ").is_some_and(|w| !["zf is", "cf is", "sf is", "sf and"].iter().any(|f| w.1.starts_with(f))) as usize;
        }
        let after = Moment::now(v.clone(), memory.clone());
        match result {
            Some((Some(r), value)) => {
                match after.register(r) {
                    Some(there) if there ^ value == 1 << 63 => seen.marked += 1,
                    there => assert_eq!(there, Some(value), "{}", context()),
                }
                seen.results += 1;
            }
            // Nobody knows where the segments of threads begin.
            Some((None, _)) if i.memory_segment() == Register::FS || i.memory_segment() == Register::GS => {}
            Some((None, value)) => {
                let &[(at, size)] = &said.writes[..] else { panic!("{}", context()) };
                let mut b = [0; 8];
                assert_eq!(memory.read(at, &mut b[..size as usize]), size as usize, "{}", context());
                match u64::from_le_bytes(b) {
                    there if there ^ value == 1 << 63 => seen.marked += 1,
                    there => assert_eq!(there, value, "{}", context()),
                }
                seen.memory += 1;
            }
            None if i.op_count() > 0 && i.flow_control() == FlowControl::Next && !matches!(i.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Nop) && i.op0_register().is_gpr() => {
                *seen.silent.entry(format!("{:?}", i.mnemonic())).or_default() += 1;
            }
            None => {}
        }
    }
    drop(memory);
    if v.alive() {
        r.session.send(Do::Stop);
        r.end();
    }
    seen
}

fn walks(f: &Fixture) {
    let all: Vec<Seen> = std::thread::scope(|s| {
        let runs = [("exit", "", 24_000), ("throw", "thrower", 24_000), ("chain", "chain_a", 14_000), ("names", "marker", 14_000), ("event", "sets_event", 14_000)];
        let runs: Vec<_> = runs.map(|(a, from, most)| s.spawn(move || walk(f, a, from, most))).into();
        runs.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let sum = |of: fn(&Seen) -> usize| all.iter().map(of).sum::<usize>();
    let kinds: HashSet<_> = all.iter().flat_map(|s| &s.kinds).collect();
    let silent: Vec<_> = all.iter().map(|s| &s.silent).collect();
    println!("{}: {:?} steps of {} kinds, {} results, {} in memory and {} marked, {} branches, {} of them explained; no result: {silent:?}", f.name, all.iter().map(|s| s.steps).collect::<Vec<_>>(), kinds.len(), sum(|s| s.results), sum(|s| s.memory), sum(|s| s.marked), sum(|s| s.branches), sum(|s| s.reasons));
    assert!(sum(|s| s.steps) >= 50_000, "{all:?}");
    assert!(kinds.len() > 50);
    assert!(sum(|s| s.marked) < 100);
    assert!(sum(|s| s.results) > 20_000 && sum(|s| s.memory) > 5_000 && sum(|s| s.branches) > 5_000);
}

#[test]
fn the_processor_does_what_was_said_in_64_bit_code() {
    walks(&WIDE);
}

#[test]
fn the_processor_does_what_was_said_in_32_bit_code() {
    if let Some(f) = &*NARROW {
        walks(f);
    }
}

/// As the names of a file and the table of Windows functions make it out, in the manner of `Evidence`.
struct Named {
    image: Image,
    slide: u64,
    bits: u32,
}
impl Naming for Named {
    fn name(&self, va: u64) -> Option<String> {
        self.image.locate(va.wrapping_sub(self.slide))
    }
    fn field(&self, _: u64, _: u8, _: i64) -> Option<String> {
        None
    }
    fn sig(&self, va: u64) -> Option<Arc<Sig>> {
        call::windows(self.image.name_at(va.wrapping_sub(self.slide))?, self.bits).map(Arc::new)
    }
}

#[test]
fn calls_of_a_real_program_with_their_arguments() {
    both(|f| {
        let bits = if f.path == WIDE.path { 64 } else { 32 };
        let r = Run::new(f, "event", vec![Breakpoint::at(f.at("sets_event"))]);
        let mut v = r.first();
        let image = image::parse(&std::fs::read(&f.path).unwrap()).unwrap();
        let know = Named { slide: v.ip().unwrap().wrapping_sub(image.base + f.exports["sets_event"]), image, bits };
        let memory = r.session.memory();
        let mut said = vec![];
        while said.len() < 2 {
            let mut code = [0; 15];
            let n = memory.read(v.ip().unwrap(), &mut code);
            let reading = eval::read(&code[..n], v.ip().unwrap(), bits, &Moment::now(v.clone(), memory.clone()), &know).unwrap();
            assert!(!matches!(reading.goes, Goes::Returns(_)), "{said:?}");
            if matches!(reading.goes, Goes::Calls(_) | Goes::Jumps { .. }) {
                said.push(phrase::plain(&reading.sentence));
            }
            v = r.next(Do::StepOver);
        }
        assert_eq!(said[0], "calls CreateEventA(null, true, false, null)");
        // In 64 bits it ends with a jump there, with the handle that came back.
        let end = if bits == 64 { "jumps to SetEvent(" } else { "calls SetEvent(" };
        assert!(said[1].strip_prefix(end).is_some_and(|s| s.len() > 1), "{said:?}");
        drop(memory);
        r.finish();
    });
}

/// It writes to address 16, and that is known before.
#[test]
fn what_will_fail_in_a_real_program() {
    both(|f| {
        let bits = if f.path == WIDE.path { 64 } else { 32 };
        let r = Run::new(f, "crash", vec![Breakpoint::at(f.at("bad_write"))]);
        let mut v = r.first();
        let memory = r.session.memory();
        let image = image::parse(&std::fs::read(&f.path).unwrap()).unwrap();
        let know = Named { slide: 0, image, bits };
        let now = Moment::now(v.clone(), memory.clone());
        assert!([0x10, 0xFFF0].iter().all(|va| now.missing(*va)));
        assert!([v.ip(), v.sp()].iter().all(|va| !now.missing(va.unwrap())));
        // An earlier stop has only its stack, which says nothing about the rest.
        assert!(!Moment { known: Some(vec![]), ..now }.missing(0x10));
        let mut said = String::new();
        while matches!(v.status, Status::Stopped(Reason::Step | Reason::Breakpoint(_))) {
            let mut code = [0; 15];
            let n = memory.read(v.ip().unwrap(), &mut code);
            said = phrase::plain(&eval::read(&code[..n], v.ip().unwrap(), bits, &Moment::now(v.clone(), memory.clone()), &know).unwrap().sentence);
            v = r.next(Do::StepInto);
        }
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { .. })), "{:?}", v.status);
        assert!(said.starts_with("will fail: ") && said.ends_with(" is 10, where nothing can be"), "{said}");
        drop(memory);
        r.session.send(Do::Stop);
        r.end();
    });
}

/// Up to `each` instructions from every part of these files that holds code.
fn code(files: &[&str], bits: u32, each: usize) -> Vec<Instruction> {
    let folder = if bits == 64 { "C:/Windows/System32" } else { "C:/Windows/SysWOW64" };
    let mut out = vec![];
    for name in files {
        let Ok(data) = std::fs::read(Path::new(folder).join(name)) else { continue };
        let Some(image) = image::parse(&data) else { continue };
        for s in image.sections.iter().filter(|s| s.exec) {
            let start = s.offset as usize;
            let bytes = &data[start..(start + s.size as usize).min(data.len())];
            out.extend(Decoder::with_ip(bits, bytes, s.va, DecoderOptions::NONE).into_iter().filter(|i| !i.is_invalid()).take(each).filter(|i| !odd(i, bits)));
        }
    }
    out
}

#[test]
fn a_million_instructions_assemble_to_what_they_were() {
    let files = ["ntdll.dll", "kernelbase.dll", "ucrtbase.dll", "msmpeg2vdec.dll", "opengl32.dll", "combase.dll", "d3dcompiler_47.dll"];
    let mut done = 0;
    for bits in [64, 32] {
        let all = code(&files, bits, 150_000);
        done += all.len();
        let wrong: Vec<String> = std::thread::scope(|s| {
            let parts: Vec<_> = all.chunks(all.len().div_ceil(6)).map(|part| s.spawn(move || part.iter().filter_map(|i| wrong(i, bits)).take(200).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        println!("{bits} bits: {} instructions of {} kinds", all.len(), all.iter().map(|i| i.code()).collect::<HashSet<_>>().len());
        assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), all.len(), wrong[..wrong.len().min(40)].join("\n"));
    }
    assert!(done >= 1_000_000, "{done}");
}

/// What only data has that is read as code: addresses of 16 bits, which `assemble` writes longer,
/// and jumps that reach one byte further because of a prefix without a meaning.
fn odd(i: &Instruction, bits: u32) -> bool {
    let narrow = i.memory_displ_size() == 2 && i.memory_base() == Register::None && i.memory_index() == Register::None || i.memory_base() == Register::BX && i.mnemonic() == Mnemonic::Xlatb;
    bits == 32 && narrow || i.is_jcc_short() && i.near_branch_target().wrapping_sub(i.ip() + 2) as i64 > 127
}

fn wrong(i: &Instruction, bits: u32) -> Option<String> {
    let mut fmt = disasm::formatter(None);
    let mut write = |i: &Instruction| {
        let mut s = String::new();
        fmt.format(i, &mut s);
        s
    };
    let text = write(i);
    let bytes = match assemble::line(&text, i.ip(), bits, &|_| None) {
        Ok(b) => b,
        Err(m) => return Some(format!("{text}: {m:?} ({:?}, {} bytes)", i.code(), i.len())),
    };
    let back = write(&Decoder::with_ip(bits, &bytes, i.ip(), DecoderOptions::NONE).decode());
    // A jump that need not be long is made short, which its text says.
    // And `st(0)` is `st`.
    let same = back.replace("short ", "").replace("st(0)", "st") == text.replace("short ", "").replace("st(0)", "st");
    (!same || bytes.len() > i.len()).then(|| format!("{text}: {back} in {} instead of {} bytes ({:?})", bytes.len(), i.len(), i.code()))
}

/// Nonsense is refused, whatever it is.
#[test]
fn whatever_is_typed() {
    let pieces = [
        "mov", "rep ", "movsb", "jmp", "far", "short ", "ret", "xlat", "imul", "vaddps", " ", ", ", "eax", "rbx", "xmm1", "k1", "st(", "0", "1F4", "0x", "-", "+", "*4", "[", "]", "{", "}", "{z}", "dword ptr ", "gs:", "\"", "é", "::", "<", ">",
        "(", ")", "int ", "char ", "const ", "unsigned ", "*", "&", "...", "WINAPI ", "__thiscall ", "STDAPI", "STDAPI_", "_In_", "_When_", "key", "/*", "//", "=", ";", "\t",
    ];
    let types = [types(32), types(64)];
    let mut x = 5u64;
    for _ in 0..200_000 {
        let mut text = String::new();
        // xorshift64
        (x ^= x << 13, x ^= x >> 7, x ^= x << 17);
        for n in 0..1 + x % 9 {
            text += pieces[(x >> (6 * n)) as usize % pieces.len()];
        }
        for (types, bits) in types.iter().zip([32, 64]) {
            if let Err(m) = assemble::line(&text, 0x40_0000, bits, &|_| None) {
                assert!(text.get(m.at.clone()).is_some() && !m.text.is_empty(), "{text}: {m:?}");
            }
            if let Err(e) = call::parse(&text, types, bits) {
                assert!(!e.is_empty(), "{text}");
            }
        }
    }
}

fn types(bits: u32) -> Types {
    let ptr = (bits / 8) as u8;
    Types { libs: vec![win32::lib(ptr), recognise::lib(ptr)] }
}

/// The functions a header declares.
fn declared(header: &str) -> Vec<String> {
    let plain: String = header.replace("\\\r\n", " ").replace("\\\n", " ").lines().map(|l| l.split("//").next().unwrap()).filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
    let mut rest = plain.as_str();
    let mut text = String::new();
    while let Some((before, after)) = rest.split_once("/*") {
        text.push_str(before);
        rest = after.split_once("*/").map_or("", |a| a.1);
    }
    text.push_str(rest);
    text.split(';')
        .map(|s| s[s.rfind(['{', '}']).map_or(0, |n| n + 1)..].trim())
        .filter(|s| ["WINAPI", "APIENTRY", "NTAPI", "WSAAPI", "__cdecl"].iter().any(|c| s.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == *c)))
        .filter(|s| s.contains('(') && !["typedef", "=", "operator", "DEFINE_ENUM_FLAG_OPERATORS"].iter().any(|w| s.contains(w)))
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        // Two versions of a line, of which the preprocessor would leave one.
        .filter(|s| !s.contains("LRESULT CALLBACK") && !s.contains("hBCryptKey, _In_opt_ HCRYPTPROV"))
        .collect()
}

#[test]
fn prototypes_as_the_windows_headers_write_them() {
    let kits = Path::new("C:/Program Files (x86)/Windows Kits/10/Include");
    let Some(kit) = std::fs::read_dir(kits).ok().and_then(|d| d.flatten().map(|e| e.path()).filter(|p| p.join("um/fileapi.h").exists()).max()) else {
        eprintln!("NOT TESTED: the headers of Windows, because they are not here");
        return;
    };
    let headers = ["fileapi", "processthreadsapi", "memoryapi", "synchapi", "handleapi", "libloaderapi", "winreg", "winuser", "wingdi", "wincrypt", "winsvc", "winhttp", "wininet", "winsock2", "tlhelp32", "psapi", "winbase", "consoleapi", "debugapi", "errhandlingapi", "heapapi", "ioapiset", "namedpipeapi", "sysinfoapi", "winver", "bcrypt"];
    for bits in [64, 32] {
        let types = types(bits);
        let (mut read, mut compared) = (0, 0);
        let (mut refused, mut differ) = (vec![], vec![]);
        for h in headers {
            let Ok(text) = std::fs::read(kit.join("um").join(h).with_extension("h")) else { continue };
            for one in declared(&String::from_utf8_lossy(&text)) {
                let sig = match call::parse(&one, &types, bits) {
                    Ok(s) => s,
                    Err(e) => {
                        refused.push(format!("{h}: {e}: {one}"));
                        continue;
                    }
                };
                read += 1;
                let Some(known) = call::windows(&sig.name, bits).filter(|k| k.name == sig.name) else { continue };
                compared += 1;
                let text = |s: &Sig| s.params.iter().map(|p| matches!(p.form, Form::Text | Form::Wide) && !p.out).collect::<Vec<_>>();
                if known.params.len() != sig.params.len() || known.bits32 != sig.bits32 {
                    differ.push(format!("{h}: {:?} {} arguments, not {:?} {}: {one}", known.bits32, known.params.len(), sig.bits32, sig.params.len()));
                } else if known.params.iter().zip(&sig.params).any(|(a, b)| matches!(a.form, Form::Text | Form::Wide) && !matches!(b.form, Form::Text | Form::Wide | Form::Any)) {
                    differ.push(format!("{h}: text {:?}, not {:?}: {one}", text(&known), text(&sig)));
                }
            }
        }
        println!("{bits} bits: {read} prototypes read, {compared} of them in the table, {} refused, {} differ", refused.len(), differ.len());
        let show = |l: &[String]| l.iter().take(60).map(|l| l.chars().take(330).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(refused.is_empty() && differ.is_empty(), "refused:\n{}\ndiffer:\n{}", show(&refused), show(&differ));
        assert!(read > 2_000 && compared > 1_000);
    }
}

/// A stopped program made by hand.
#[derive(Default)]
struct Machine {
    registers: HashMap<Register, u64>,
    memory: Vec<(u64, Vec<u8>)>,
    flags: u32,
}

impl Values for Machine {
    fn register(&self, r: Register) -> Option<u64> {
        let v = *self.registers.get(&r.full_register())?;
        Some(if r.size() == 8 { v } else { v & ((1 << (8 * r.size())) - 1) })
    }
    fn flags(&self) -> Option<u32> {
        Some(self.flags)
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let Some((start, bytes)) = self.memory.iter().find(|(s, b)| (*s..s + b.len() as u64).contains(&va)) else { return 0 };
        let from = &bytes[(va - start) as usize..];
        let n = from.len().min(out.len());
        out[..n].copy_from_slice(&from[..n]);
        n
    }
    fn missing(&self, va: u64) -> bool {
        self.read(va, &mut [0]) == 0
    }
}

/// Some functions, and a type. Between them there are names such as `main+50`, as an image has.
struct Known(BTreeMap<u64, (&'static str, Option<Arc<Sig>>)>);
impl Naming for Known {
    fn name(&self, va: u64) -> Option<String> {
        let (at, n) = self.0.range(..=va).next_back().filter(|n| va - n.0 < 0x100)?;
        Some(if *at == va { n.0.into() } else { format!("{}+{:X}", n.0, va - at) })
    }
    fn field(&self, _: u64, base: u8, disp: i64) -> Option<String> {
        (base == 3 && disp == 0x18).then(|| "Player.health".into())
    }
    fn sig(&self, va: u64) -> Option<Arc<Sig>> {
        self.0.get(&va)?.1.clone()
    }
}

/// The code that `lines` assemble to, and where each begins.
fn program(lines: &[&str], bits: u32) -> (Vec<u8>, Vec<u64>) {
    let (mut code, mut at) = (vec![], vec![]);
    for l in lines {
        let ip = 0x40_0000 + code.len() as u64;
        at.push(ip);
        code.extend(assemble::line(l, ip, bits, &|n| (n == "check").then_some(0x40_0100)).unwrap_or_else(|m| panic!("{l}: {m:?}")));
    }
    code.resize(0x100, 0xCC);
    (code, at)
}

/// What is said about the last of these lines, with 0x100 bytes of memory at 500000, the stack at
/// 600000, and texts at 700000 and 700010.
fn say(lines: &[&str], registers: &[(Register, u64)], stack: &[u64], flags: u32, bits: u32) -> eval::Reading {
    let (code, at) = program(lines, bits);
    let ip = *at.last().unwrap();
    let word = |v: &u64| v.to_le_bytes()[..bits as usize / 8].to_vec();
    let own = code[(ip - 0x40_0000) as usize..].to_vec();
    let with = Machine {
        registers: registers.iter().copied().chain([(Register::RSP, 0x60_0000)]).collect(),
        memory: vec![(0x40_0000 - 0x100, [vec![0xCC; 0x100], code].concat()), (0x50_0000, [0, 0, 0, 0, 5, 0, 0, 0].repeat(32)), (0x60_0000, stack.iter().chain(&[0; 16]).flat_map(word).collect()), (0x70_0000, b"abc\0............secret\0.........%d of %s\0".to_vec())],
        flags,
    };
    let check = call::parse("int check(char *key, int len)", &types(bits), bits).unwrap();
    let strcmp = call::windows("strcmp", bits).unwrap();
    let create = call::windows("CreateFileA", bits).unwrap();
    let printf = call::windows("printf", bits).unwrap();
    let scale = call::parse("void scale(float by, int n, double d, int m, float e, double g)", &types(bits), bits).unwrap();
    let know = Known([(0x40_0000, ("main", None)), (0x40_0400, ("printf", Some(Arc::new(printf)))), (0x40_0500, ("scale", Some(Arc::new(scale)))), (0x40_0100, ("check", Some(Arc::new(check)))), (0x40_0200, ("strcmp", Some(Arc::new(strcmp)))), (0x40_0300, ("CreateFileA", Some(Arc::new(create)))), (0x50_0020, ("score", None))].into());
    eval::read(&own, ip, bits, &with, &know).unwrap()
}

const ZF: u32 = 0x40;
const SF: u32 = 0x80;
const CF: u32 = 1;
const OF: u32 = 0x800;

#[test]
fn why_a_branch_is_taken() {
    use Register::*;
    // The lines, registers, flags, and what is said about the last line.
    type Row = (&'static [&'static str], &'static [(Register, u64)], u32, &'static str);
    let rows: &[Row] = &[
        (&["cmp dword ptr [rbx+18], 0", "je 400050"], &[(RBX, 0x50_0000)], ZF, "will jump, because Player.health is 0"),
        (&["cmp dword ptr [rbx+1C], 0", "je 400050"], &[(RBX, 0x50_0000)], 0, "will not jump, because [rbx+0x1C] is 5, not 0"),
        (&["cmp dword ptr [rbx+18], 0", "je check"], &[(RBX, 0x50_0000)], ZF, "will jump to check, because Player.health is 0"),
        (&["cmp eax, ecx", "jne 400050"], &[(RAX, 5), (RCX, 7)], CF | SF, "will jump, because eax is 5 and ecx is 7"),
        (&["cmp eax, 8", "jl 400050"], &[(RAX, 0xFFFF_FFFD)], SF, "will jump, because eax is -3, less than 8"),
        (&["cmp eax, 8", "jb 400050"], &[(RAX, 0xFFFF_FFFD)], SF, "will not jump, because eax is FFFFFFFD, more than 8"),
        (&["test eax, eax", "mov ecx, 1", "jne 400050"], &[(RAX, 0)], ZF, "will not jump, because eax is 0"),
        (&["test eax, eax", "js 400050"], &[(RAX, 0xFFFF_FFFE)], SF, "will jump, because eax is -2"),
        (&["test eax, 8", "je 400050"], &[(RAX, 0x17)], ZF, "will jump, because eax & 8 is 0"),
        (&["dec ecx", "jne 400050"], &[(RCX, 4)], 0, "will jump, because ecx is 4, not 0"),
        // The register is not what it was, and flags that somebody changed contradict the values.
        (&["test eax, eax", "mov eax, 1", "jne 400050"], &[(RAX, 1)], ZF, "will not jump, because zf is 1"),
        (&["cmp eax, 8", "je 400050"], &[(RAX, 5)], ZF, "will jump, because zf is 1"),
        (&["cmp eax, 8", "jl 400050"], &[(RAX, 5)], CF | SF | OF, "will not jump, because sf and of are equal"),
        (&["mov eax, 1", "jecxz 400050"], &[(RCX, 0)], 0, "will jump, because ecx is 0"),
    ];
    for (lines, registers, flags, said) in rows {
        assert_eq!(phrase::plain(&say(lines, registers, &[], *flags, 64).sentence), *said, "{lines:?}");
    }
}

#[test]
fn what_an_instruction_does() {
    use Register::*;
    type Row = (&'static str, &'static [(Register, u64)], &'static str);
    let rows: &[Row] = &[
        ("mov dword ptr [rbx+18], 1F4", &[(RBX, 0x50_0000)], "writes 1F4 to Player.health"),
        ("sub dword ptr [rbx+1C], eax", &[(RBX, 0x50_0000), (RAX, 3)], "writes 2 to [rbx+0x1C]"),
        ("mov eax, [rbx+1C]", &[(RBX, 0x50_0000)], "reads 5 from [rbx+0x1C]"),
        ("mov eax, 1", &[], "sets eax to 1"),
        ("xor eax, eax", &[], "sets eax to 0"),
        ("lea rcx, [rbx+10]", &[(RBX, 0x70_0000)], "sets rcx to \"secret\""),
        ("mov rcx, rbx", &[(RBX, 0x50_0020)], "sets rcx to score"),
        ("push 5", &[], "puts 5 on the stack"),
        ("sub rsp, 28", &[], "makes room for 28 bytes on the stack"),
        ("add rsp, -80", &[], "makes room for 80 bytes on the stack"),
        ("add rsp, 28", &[], "takes 28 bytes off the stack"),
        ("pop rcx", &[], "takes 7 off the stack into rcx"),
        ("cmp dword ptr [rbx+1C], 8", &[(RBX, 0x50_0000)], "compares [rbx+0x1C] (5) with 8"),
        ("test eax, eax", &[(RAX, 5)], "looks whether eax (5) is 0"),
        ("test eax, 8", &[(RAX, 0x17)], "looks whether eax & 8 (0) is 0"),
        ("test byte ptr [rbx+1C], 1", &[(RBX, 0x50_0000)], "looks whether [rbx+0x1C] & 1 (1) is 0"),
        ("test eax, ecx", &[(RAX, 6), (RCX, 3)], "looks whether eax & ecx (2) is 0"),
        ("div ecx", &[(RAX, 5), (RCX, 0), (RDX, 0)], "will fail: it divides by 0"),
        ("mov eax, [rbx+18]", &[(RBX, 0)], "will fail: Player.health is 18, where nothing can be"),
        ("mov dword ptr [rax], 5", &[(RAX, 0x9999_0000)], "will fail: [rax] is 99990000, where nothing is"),
        ("call rax", &[(RAX, 0)], "will fail: it goes to 0, where nothing can be"),
        ("call rax", &[(RAX, 0x9999_0000)], "will fail: it goes to 99990000, where nothing is"),
        ("call [rax+10]", &[(RAX, 0)], "will fail: [rax+0x10] is 10, where nothing can be"),
        ("jmp [rax+10]", &[(RAX, 0)], "will fail: [rax+0x10] is 10, where nothing can be"),
        ("jmp [rbx]", &[(RBX, 0x50_0000)], "will fail: it goes to 500000000, where nothing is"),
        ("ret", &[], "will fail: it returns to 7, where nothing can be"),
        // The next page of the stack comes when it is touched.
        ("mov [rsp-2000], eax", &[(RAX, 5)], "writes 5 to [rsp-0x2000]"),
        ("rep movsb", &[(RSI, 0x70_0000), (RDI, 0x50_0020), (RCX, 0x10)], "copies 10 bytes from 700000 to score"),
        ("rep stosd", &[(RAX, 0), (RDI, 0x50_0000), (RCX, 4)], "fills 10 bytes at 500000 with 0"),
        ("jmp check", &[(RCX, 0x70_0000), (RDX, 4)], "jumps to check(\"abc\", 4)"),
        ("nop", &[], ""),
    ];
    for (line, registers, said) in rows {
        assert_eq!(phrase::plain(&say(&[line], registers, &[7], 0, 64).sentence), *said, "{line}");
    }
}

#[test]
fn a_call_with_its_arguments() {
    use Register::{R8, R9, RCX, RDX};
    let r = say(&["call check"], &[(RCX, 0x70_0000), (RDX, 0xABCD_0000_0004)], &[], 0, 64);
    assert_eq!(phrase::plain(&r.sentence), r#"calls check("abc", 4)"#);
    let rows = |r: &eval::Reading| r.operands.iter().filter(|o| o.span.is_empty()).map(|o| (o.name.clone().unwrap(), o.text.clone(), o.address)).collect::<Vec<_>>();
    assert_eq!(rows(&r), [("key".into(), "rcx".into(), None), ("len".into(), "rdx".into(), None)]);
    assert!(r.sentence.iter().any(|w| w.text == "\"abc\"" && w.link == Some(phrase::Link::Address(0x70_0000))));
    let r = say(&["call check"], &[], &[0x70_0010, 6], 0, 32);
    assert_eq!(phrase::plain(&r.sentence), r#"calls check("secret", 6)"#);
    assert_eq!(rows(&r), [("key".into(), "[esp]".into(), Some(0x60_0000)), ("len".into(), "[esp+4]".into(), Some(0x60_0004))]);
    // The return address lies on top when a function ends with a jump to another one.
    let r = say(&["jmp check"], &[], &[0x40_0050, 0x70_0010, 6], 0, 32);
    assert_eq!(phrase::plain(&r.sentence), r#"jumps to check("secret", 6)"#);
    assert_eq!(rows(&r)[0], ("key".into(), "[esp+4]".into(), Some(0x60_0004)));
    let r = say(&["call 400200"], &[(RCX, 0x70_0000), (RDX, 0x70_0010)], &[], 0, 64);
    assert_eq!(phrase::plain(&r.sentence), r#"calls strcmp("abc", "secret")"#);
    // Behind the room for the first four.
    let r = say(&["call 400300"], &[(RCX, 0x70_0000), (RDX, 0x8000_0000), (R8, 1), (R9, 0)], &[0, 0, 0, 0, 3, 0x80, 0], 0, 64);
    assert_eq!(phrase::plain(&r.sentence), r#"calls CreateFileA("abc", GENERIC_READ, FILE_SHARE_READ, null, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, 0)"#);
    assert_eq!(rows(&r)[4].1, "[rsp+0x20]");
    assert_eq!(phrase::plain(&say(&["ret"], &[], &[0x40_0050], 0, 64).sentence), "returns to main+50");
}

/// The format text says how many arguments follow, and what they are.
#[test]
fn any_number_of_arguments() {
    use Register::{R8, RCX, RDX};
    for (bits, stack) in [(64, &[][..]), (32, &[0x70_0020, 5, 0x70_0010])] {
        let r = say(&["call 400400"], &[(RCX, 0x70_0020), (RDX, 5), (R8, 0x70_0010)], stack, 0, bits);
        assert_eq!(phrase::plain(&r.sentence), r#"calls printf("%d of %s", 5, "secret")"#);
        let named: Vec<_> = r.operands.iter().filter_map(|o| o.name.as_deref().filter(|_| o.span.is_empty())).collect();
        assert_eq!(named, ["format", "%d", "%s"]);
    }
    let r = say(&["call 400400"], &[(RDX, 5)], &[], 0, 64);
    assert_eq!(phrase::plain(&r.sentence), "calls printf(…, …)");
}

/// On the stack they are there to be read.
#[test]
fn numbers_with_a_fraction_as_arguments() {
    use Register::{R8, R9, RCX, RDX};
    let (e, g) = (1.5f32.to_bits() as u64, 10f64.to_bits());
    let r = say(&["call 400500"], &[(RCX, 1), (RDX, 2), (R8, 3), (R9, 4)], &[0, 0, 0, 0, e, g], 0, 64);
    assert_eq!(phrase::plain(&r.sentence), "calls scale(a number, 2, a number, 4, 1.5, 10.0)");
    assert!(r.sentence.iter().all(|w| w.text != "10.0" || w.link.is_none()), "no address");
    let r = say(&["call 400500"], &[], &[e, 7, 0, g >> 32, 4, e, 0, g >> 32], 0, 32);
    assert_eq!(phrase::plain(&r.sentence), "calls scale(1.5, 7, 10.0, 4, 1.5, 10.0)");
}

#[test]
fn both_ways_to_a_signature_agree() {
    // From the table, and from what a person would write.
    for (name, prototype) in [
        ("Sleep", "void WINAPI Sleep(DWORD dwMilliseconds)"),
        ("CreateFileW", "HANDLE WINAPI CreateFileW(LPCWSTR path, DWORD access, DWORD share, LPSECURITY_ATTRIBUTES security, DWORD how, DWORD flags, HANDLE template)"),
        ("strlen", "size_t strlen(const char *s)"),
        ("MessageBoxA", "int __stdcall MessageBoxA(HWND owner, LPCSTR text, LPCSTR title, UINT type)"),
    ] {
        for bits in [32, 64] {
            let (a, b) = (call::windows(name, bits).unwrap(), call::parse(prototype, &types(bits), bits).unwrap());
            assert_eq!((a.params.len(), a.bits32), (b.params.len(), b.bits32), "{name}");
            assert_eq!(b.bits32 == Conv::Unknown, bits == 64);
        }
    }
}

/// A file with the names of its headers, and of the PDB beside it.
fn with_names(path: &Path) -> (Snapshot, Arc<Image>) {
    let snap = Snapshot::from_vec(std::fs::read(path).unwrap());
    let image = Arc::new(image::parse(&snap.slice(0..snap.len())).unwrap());
    let found = debug::load(&snap, &image, Some(path), &Options::default(), &Token::default()).symbols;
    (snap, Arc::new(image.with_symbols(found)))
}

/// The listing's own text is what the field starts with, names and all. They lead where they did,
/// also when they are typed at another place, or it says that several have that name.
#[test]
fn the_listing_can_be_typed_again() {
    let files = [Some(WIDE.path.clone()), NARROW.as_ref().map(|f| f.path.clone()), Some("C:/Windows/System32/kernelbase.dll".into()), Some("C:/Windows/SysWOW64/kernelbase.dll".into()), Some("C:/Windows/System32/msvcp_win.dll".into())];
    std::thread::scope(|s| {
        for path in files.iter().flatten() {
            s.spawn(|| again(path));
        }
    });
}

fn again(path: &Path) {
    let (snap, image) = with_names(path);
    let bits = disasm::bitness(image.arch);
    let mode = disasm::Mode { arch: image.arch, thumb: false };
    let text_of = |code: &[u8], ip: u64| {
        let mut s = String::new();
        disasm::formatter(None).format(&Decoder::with_ip(bits, code, ip, DecoderOptions::NONE).decode(), &mut s);
        s.replace("short ", "")
    };
    let (mut named, mut elsewhere, mut several) = (0, 0, 0);
    let (mut bad, mut seen) = (vec![], HashSet::new());
    for s in image.sections.iter().filter(|s| s.exec) {
        // The first part of a large one is often no code.
        let part = s.size.min(0x7_0000);
        for i in disasm::disassemble(&snap, Some(&image), mode, s.offset + s.size - part, part as usize / 4) {
            let old = snap.slice(i.offset..i.offset + i.len).to_vec();
            let text = i.text();
            if i.flow == disasm::Flow::Invalid {
                assert_eq!(assemble::again(&text, &old, i.va, image.arch, Some(&image)), Ok(old), "{text}");
                continue;
            }
            if i.offset + i.len > s.offset + s.size || !i.tokens.iter().any(|t| t.0 == disasm::Tok::Name) {
                continue;
            }
            named += 1;
            assert_eq!(assemble::again(&text, &old, i.va, image.arch, Some(&image)).as_ref(), Ok(&old), "{text}");
            // With another space it is no longer the same line.
            let changed = text.replacen(' ', "  ", 1);
            match assemble::again(&changed, &old, i.va, image.arch, Some(&image)) {
                Ok(b) if b.len() <= old.len() && text_of(&b, i.va) == text_of(&old, i.va) => {}
                other => bad.push(format!("{changed}: {other:X?} instead of {old:X?}")),
            }
            if !matches!(i.flow, disasm::Flow::Call | disasm::Flow::Jump) || !seen.insert(text.clone()) || seen.len() > 400 {
                continue;
            }
            elsewhere += 1;
            match assemble::again(&text, &[0x90], i.va, image.arch, Some(&image)) {
                Ok(b) if text_of(&b, i.va) == text_of(&old, i.va) => {}
                Err(m) if m.text.contains("places are called") => several += 1,
                other => bad.push(format!("{text} at another place: {other:X?} instead of {old:X?}")),
            }
        }
    }
    println!("{}: {named} instructions with names, {elsewhere} of them typed elsewhere, {several} times with a name that several have", path.display());
    assert!(bad.is_empty(), "{}: {}:\n{}", path.display(), bad.len(), bad[..bad.len().min(30)].join("\n"));
    assert!(named > 900 && elsewhere > 50 && several * 4 < elsewhere, "{named} {elsewhere} {several}");
}
