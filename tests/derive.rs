//! Names and types worked out from code alone: small images put together here, position
//! independent code that is only ever read, and damaged input.
use hexed::{
    core::{
        buffer::Snapshot,
        jobs::{Job, Token},
    },
    re::{
        image::{self, Arch, Image},
        sym::{Code, Found, derive},
    },
};
use rayon::prelude::*;
use std::{path::Path, sync::Arc};

fn find(data: Vec<u8>) -> (Option<Arc<Image>>, Found) {
    let image = image::parse(&data).map(Arc::new);
    let arch = image.as_ref().map_or(Arch::X64, |i| i.arch);
    let found = raw(data, image.as_ref(), arch, &Token::default());
    (image, found)
}

fn raw(data: Vec<u8>, image: Option<&Arc<Image>>, arch: Arch, token: &Token) -> Found {
    derive::find(&Code { snap: &Snapshot::from_vec(data), image, arch, token })
}

fn name(f: &Found, va: u64) -> &str {
    f.symbols.iter().find(|s| s.va == va).map_or("", |s| &s.name)
}

fn notes(f: &Found) -> Vec<&str> {
    f.notes.iter().map(|n| n.1.as_str()).collect()
}

const BASE: u64 = 0x1_4000_0000;
const TEXT: u64 = BASE + 0x1000;
const RDATA: u64 = BASE + 0x2000;
const DATA: u64 = BASE + 0x3000;

/// An x64 program that imports `apis` from kernel32. Their slots start at `RDATA`.
fn pe(text: &[u8], rdata: &[(usize, Vec<u8>)], data: &[(usize, Vec<u8>)], apis: &[&str]) -> Vec<u8> {
    let mut f = vec![0u8; 0x400 + 0x1000 * 3];
    let mut put = |at: usize, b: &[u8]| f[at..at + b.len()].copy_from_slice(b);
    put(0, b"MZ");
    put(0x3C, &0x80u32.to_le_bytes());
    put(0x80, b"PE\0\0\x64\x86\x03\0");
    put(0x94, &[0xF0, 0, 0x22, 0]);
    put(0x98, &[0x0B, 2]);
    for (at, v) in [(0x98 + 16, 0x1000u32), (0x98 + 32, 0x1000), (0x98 + 36, 0x200), (0x98 + 56, 0x4000), (0x98 + 60, 0x400), (0x98 + 108, 16)] {
        put(at, &v.to_le_bytes());
    }
    put(0x98 + 24, &BASE.to_le_bytes());
    put(0x98 + 48, &[6]);
    put(0x98 + 68, &[3]);
    for (i, (n, flags)) in [(".text", 0x6000_0020u32), (".rdata", 0x4000_0040), (".data", 0xC000_0040)].iter().enumerate() {
        let at = 0x188 + 40 * i;
        put(at, n.as_bytes());
        for (o, v) in [(8, 0x1000), (12, 0x1000 * (i as u32 + 1)), (16, 0x1000), (20, 0x400 + 0x1000 * i as u32), (36, *flags)] {
            put(at + o, &v.to_le_bytes());
        }
    }
    put(0x400, text);
    let r = 0x1400;
    // Slots, their copy, names, and the directory with its one library.
    for (i, api) in apis.iter().enumerate() {
        let at = 0x100 + 0x40 * i;
        put(r + i * 8, &(0x2000 + at as u64).to_le_bytes());
        put(r + 0x80 + i * 8, &(0x2000 + at as u64).to_le_bytes());
        put(r + at + 2, api.as_bytes());
    }
    put(r + 0x700, b"KERNEL32.dll");
    for (i, v) in [0x2080u32, 0, 0, 0x2700, 0x2000].iter().enumerate() {
        put(r + 0x740 + i * 4, &v.to_le_bytes());
    }
    put(0x98 + 120, &0x2740u32.to_le_bytes());
    put(0x98 + 124, &40u32.to_le_bytes());
    rdata.iter().for_each(|(at, b)| put(r + at, b));
    data.iter().for_each(|(at, b)| put(0x2400 + at, b));
    f
}

/// Code at `TEXT`, padded so that functions start on 16 bytes.
#[derive(Default)]
struct Asm(Vec<u8>);

impl Asm {
    fn here(&self) -> u64 {
        TEXT + self.0.len() as u64
    }
    fn raw(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend(b);
        self
    }
    /// An instruction whose last four bytes are the distance to `to`.
    fn rel(&mut self, op: &[u8], to: u64) -> &mut Self {
        self.0.extend(op);
        let d = to.wrapping_sub(self.here() + 4) as u32;
        self.0.extend(d.to_le_bytes());
        self
    }
    fn function(&mut self) -> u64 {
        while self.0.len() % 16 != 0 {
            self.0.push(0xCC);
        }
        self.here()
    }
}

#[test]
fn imports_name_the_code_and_data_around_them() {
    let apis = ["EnterCriticalSection", "GetProcAddress", "CreateThread", "GetTickCount"];
    let slot = |i: u64| RDATA + 8 * i;
    let mut a = Asm::default();
    // Room for the entry point, which needs the addresses of the rest.
    a.raw(&[0xCC; 0x80]);
    let stub = a.function();
    a.rel(&[0xFF, 0x25], slot(3));
    let hop = a.function();
    a.rel(&[0xE9], stub);
    let worker = a.function();
    a.raw(&[0x48, 0x83, 0xEC, 0x28, 0x33, 0xC0, 0x48, 0x83, 0xC4, 0x28, 0xC3]);
    a.function();
    let mut e = Asm::default();
    e.raw(&[0x48, 0x83, 0xEC, 0x38]);
    e.rel(&[0x48, 0x8D, 0x0D], DATA + 0x40).rel(&[0xFF, 0x15], slot(0));
    e.rel(&[0x48, 0x8D, 0x15], RDATA + 0x800).rel(&[0xFF, 0x15], slot(1)).rel(&[0x48, 0x89, 0x05], DATA + 0x80);
    // CreateThread(0, 0, worker, ..)
    e.raw(&[0x33, 0xD2, 0x33, 0xC9]).rel(&[0x4C, 0x8D, 0x05], worker).rel(&[0xFF, 0x15], slot(2));
    e.rel(&[0xE8], hop);
    e.raw(&[0x48, 0x83, 0xC4, 0x38, 0xC3]);
    assert!(e.0.len() < 0x80);
    a.0[..e.0.len()].copy_from_slice(&e.0);
    let (image, f) = find(pe(&a.0, &[(0x800, b"RtlGetVersion\0".to_vec())], &[], &apis));
    assert_eq!(image.unwrap().entry, Some(TEXT));
    assert_eq!(name(&f, stub), "GetTickCount");
    assert!(name(&f, hop).contains("GetTickCount"), "{:?}", name(&f, hop));
    assert!(name(&f, worker).starts_with("ThreadProc"), "{:?}", name(&f, worker));
    assert_eq!(name(&f, DATA + 0x80), "RtlGetVersion");
    let lock = f.marks.iter().find(|m| m.range.start == 0x2400 + 0x40).expect("the lock is typed");
    assert_eq!(lock.range.end - lock.range.start, 40);
    assert!(lock.why.contains("EnterCriticalSection"), "{lock:?}");
    assert!(lock.confidence < 1.0 && lock.confidence > 0.5);
    // Nothing is said about places that nothing points to.
    assert!(f.symbols.iter().all(|s| s.va >= BASE && s.va < BASE + 0x4000 && !s.detail.is_empty()), "{:?}", f.symbols);
}

#[test]
fn run_time_types_name_tables_and_methods() {
    let mut a = Asm::default();
    let ctor = a.function();
    a.rel(&[0x48, 0x8D, 0x05], RDATA + 0x908).raw(&[0x48, 0x89, 0x01, 0x48, 0x8B, 0xC1, 0xC3]);
    let one = a.function();
    a.raw(&[0xB8, 1, 0, 0, 0, 0xC3]);
    let two = a.function();
    a.raw(&[0xB8, 2, 0, 0, 0, 0xC3]);
    a.function();
    let words = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let ptrs = |v: &[u64]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let ty = |n: &str| [ptrs(&[RDATA + 0xF00, 0]), n.as_bytes().to_vec(), vec![0]].concat();
    let rdata = [
        (0x900, ptrs(&[RDATA + 0xA00, one, two, 0])),
        // Locator, hierarchy, list of bases, and a descriptor for each.
        (0xA00, words(&[1, 0, 0, 0x3100, 0x2A20, 0x2A00])),
        (0xA20, words(&[0, 0, 2, 0x2A40])),
        (0xA40, words(&[0x2A60, 0x2A80, 0])),
        (0xA60, words(&[0x3100, 1, 0, u32::MAX, 0, 0x40, 0x2A20])),
        (0xA80, words(&[0x3140, 0, 0, u32::MAX, 0, 0x40, 0x2AA0])),
        (0xAA0, words(&[0, 0, 1, 0x2AB0])),
        (0xAB0, words(&[0x2A80, 0])),
    ];
    let data = [(0x100, ty(".?AVSquare@shapes@@")), (0x140, ty(".?AVShape@shapes@@"))];
    let (_, f) = find(pe(&a.0, &rdata, &data, &["Sleep"]));
    assert_eq!(name(&f, RDATA + 0x908), "shapes::Square::vftable");
    let detail = &f.symbols.iter().find(|s| s.va == RDATA + 0x908).unwrap().detail;
    assert!(detail.contains("shapes::Shape"), "{detail}");
    assert_eq!(name(&f, one), "shapes::Square::vfunc_0");
    assert_eq!(name(&f, two), "shapes::Square::vfunc_1");
    // One function that sets a table may be a constructor or a destructor.
    assert!(!name(&f, ctor).contains('~'));
    assert!(f.marks.iter().any(|m| m.range.start == 0x1400 + 0xA00), "{:?}", f.marks);
}

/// A table as Go 1.20 and later write it, for functions at `TEXT` and 32 bytes on.
#[test]
fn go_function_table() {
    let mut a = Asm(vec![0xCC; 0x40]);
    a.0[0] = 0xC3;
    a.0[0x20] = 0xC3;
    let mut t = vec![0xF1, 0xFF, 0xFF, 0xFF, 0, 0, 1, 8];
    let names = b"\0main.main\0main.helper\0";
    let list = 0x48 + 0x20 + 0x20;
    for v in [2u64, 1, TEXT, 0x48, 0x68, 0x68, 0x68, list] {
        t.extend(v.to_le_bytes());
    }
    t.resize(0x48, 0);
    t.extend(names);
    t.resize(list as usize, 0);
    // Pairs of code and record offsets, the end of code, then the records.
    for v in [0u32, 0x18, 0x20, 0x48, 0x40] {
        t.extend(v.to_le_bytes());
    }
    t.resize(list as usize + 0x18, 0);
    for (code, name) in [(0u32, 1u32), (0x20, 11)] {
        let end = t.len() + 0x30;
        t.extend(code.to_le_bytes());
        t.extend(name.to_le_bytes());
        t.resize(end, 0);
    }
    t.resize(0x200, 0);
    let (_, f) = find(pe(&a.0, &[(0x800, t)], &[], &["Sleep"]));
    assert_eq!((name(&f, TEXT), name(&f, TEXT + 0x20)), ("main.main", "main.helper"), "{:?}", f.symbols);
}

/// `push hash; call ebp`, the way Metasploit's stagers ask for functions.
#[test]
fn shellcode_without_an_image() {
    // cld; and rsp, -16; mov rdx, gs:[rdx+60h]; mov rdx, [rdx+18h]; mov rdx, [rdx+20h]
    let mut x64 = vec![0xFC, 0x48, 0x83, 0xE4, 0xF0, 0x48, 0x31, 0xD2, 0x65, 0x48, 0x8B, 0x52, 0x60, 0x48, 0x8B, 0x52, 0x18, 0x48, 0x8B, 0x52, 0x20];
    // ror r9d, 13; add r9d, eax
    x64.extend([0x41, 0xC1, 0xC9, 0x0D, 0x41, 0x01, 0xC1]);
    let at: Vec<usize> = [0x0726_774Cu32, 0x006B_8029, 0x56A2_B5F0]
        .map(|h| {
            // mov r10d, hash; call rbp
            x64.extend([0x41, 0xBA]);
            x64.extend(h.to_le_bytes());
            x64.extend([0xFF, 0xD5]);
            x64.len() - 8
        })
        .to_vec();
    let f = raw(x64, None, Arch::X64, &Token::default());
    let all = notes(&f);
    assert!(all.iter().any(|n| n.contains("PEB") || n.contains("Process environment block")), "{all:?}");
    for (at, api) in at.iter().zip(["LoadLibraryA", "WSAStartup", "ExitProcess"]) {
        assert!(f.notes.iter().any(|n| n.0 >= *at as u64 && n.0 < *at as u64 + 8 && n.1.contains(api)), "{api}: {:?}", f.notes);
    }

    // x86, whatever the caller guessed: mov edx, fs:[30h], a ROR 13 loop, and names hashed alone.
    let mut x86 = vec![0x55, 0x8B, 0xEC, 0x64, 0x8B, 0x15, 0x30, 0, 0, 0, 0x8B, 0x52, 0x0C, 0x33, 0xFF, 0xAC, 0x84, 0xC0, 0x74, 0x07, 0xC1, 0xCF, 0x0D, 0x03, 0xF8, 0xEB, 0xF4];
    for h in [0xEC0E_4E8Eu32, 0x7C0D_FCAA, 0x0E8A_FE98] {
        x86.push(0x68);
        x86.extend(h.to_le_bytes());
        x86.extend([0xE8, 0xDB, 0xFF, 0xFF, 0xFF]);
    }
    let f = raw(x86, None, Arch::X64, &Token::default());
    for api in ["LoadLibraryA", "GetProcAddress", "WinExec"] {
        assert!(notes(&f).iter().any(|n| n.contains(api) && n.contains("ROR")), "{api}: {:?}", f.notes);
    }
}

fn noise(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// Any 32-bit number is the hash of something. Random ones must not be taken for one.
#[test]
fn noise_has_no_hashes() {
    let mut s = 0x9E37_79B9_7F4A_7C15;
    for arch in [Arch::X64, Arch::X86, Arch::Arm64] {
        let data: Vec<u8> = (0..1 << 17).flat_map(|_| noise(&mut s).to_le_bytes()).collect();
        let f = raw(data, None, arch, &Token::default());
        let hashes: Vec<_> = notes(&f).into_iter().filter(|n| n.contains("hash")).collect();
        assert!(hashes.is_empty(), "{arch:?} {hashes:?}");
        assert!(f.symbols.is_empty() && f.marks.is_empty());
    }
}

/// Damaged images must neither panic nor take long.
#[test]
fn damaged_images() {
    let mut a = Asm::default();
    a.raw(&[0x48, 0x83, 0xEC, 0x28]).rel(&[0x48, 0x8D, 0x0D], DATA + 0x40).rel(&[0xFF, 0x15], RDATA).raw(&[0x48, 0x83, 0xC4, 0x28, 0xC3]);
    let mut samples = vec![pe(&a.0, &[], &[], &["EnterCriticalSection"])];
    if let Ok(own) = std::fs::read(r"C:\Windows\System32\version.dll") {
        samples.push(own);
    }
    let start = std::time::Instant::now();
    for good in samples {
        (0..if good.len() < 0x8000 { 600u64 } else { 50 }).into_par_iter().for_each(|round| {
            let mut s = 0x1234_5678_9ABC_DEF1 ^ (round + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut b = good.clone();
            let head = if round % 3 == 0 { b.len() } else { 0x400 };
            for _ in 0..1 + noise(&mut s) % 12 {
                let at = noise(&mut s) as usize % head;
                b[at] = [0, 0xFF, 0x7F, 0x80, noise(&mut s) as u8][noise(&mut s) as usize % 5];
            }
            if round % 5 == 0 {
                b.truncate(noise(&mut s) as usize % b.len());
            }
            find(b);
        });
    }
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn next_to_nothing() {
    for n in [0, 1, 3, 4, 5, 64] {
        for arch in [Arch::X64, Arch::X86, Arch::Arm64, Arch::Other] {
            raw(vec![0x65; n], None, arch, &Token::default());
        }
    }
}

/// Cancelled work stops early: 32 MB of code takes seconds in a debug build.
#[test]
fn cancelling() {
    let mut s = 7;
    let data: Vec<u8> = (0..4 << 20).flat_map(|_| noise(&mut s).to_le_bytes()).collect();
    let (tx, rx) = std::sync::mpsc::channel();
    let job = Job::spawn(|| {}, move |token| {
        tx.send(None).unwrap();
        let start = std::time::Instant::now();
        raw(data, None, Arch::X64, token);
        tx.send(Some(start.elapsed())).unwrap();
    });
    rx.recv().unwrap();
    drop(job);
    let took = rx.recv().unwrap().unwrap();
    assert!(took.as_secs_f32() < 2.0, "{took:?}");
}

/// This program has no debug information in itself, but Rust says where it can panic.
#[test]
fn own_program() {
    let (image, f) = find(std::fs::read(std::env::current_exe().unwrap()).unwrap());
    let image = image.unwrap();
    assert!(notes(&f).iter().any(|n| n.contains("derive.rs")), "{:?}", f.notes.len());
    if cfg!(windows) {
        assert!(f.symbols.iter().any(|s| s.name == "main"));
        assert!(f.symbols.iter().filter(|s| s.name != "main").all(|s| image.va_to_offset(s.va).is_some() || image.sections.iter().any(|x| s.va >= x.va && s.va < x.va + x.vsize)), "a name outside the image");
    }
    // At most one name for an address, and one note for a place.
    let mut at: Vec<u64> = f.symbols.iter().map(|s| s.va).collect();
    at.sort_unstable();
    assert!(at.windows(2).all(|w| w[0] != w[1]));
    assert!(f.notes.windows(2).all(|w| w[0].0 < w[1].0));
}

/// What the system's libraries say about themselves must not be contradicted.
#[test]
fn system_libraries() {
    for (file, check) in [("ntdll", false), ("shell32", true)] {
        let Ok(data) = std::fs::read(Path::new(r"C:\Windows\System32").join(file).with_extension("dll")) else { continue };
        let (image, f) = find(data);
        let image = image.unwrap();
        assert!(f.symbols.len() > 100, "{file}: {}", f.symbols.len());
        for s in image.symbols.iter().filter(|s| s.kind == image::SymbolKind::Export && !s.name.starts_with("ORDINAL")) {
            let n = name(&f, s.va);
            assert!(!n.starts_with("sub_"), "{file}: {} is called {n}", s.name);
        }
        if check {
            assert!(f.symbols.iter().any(|s| s.detail.contains("loaded on first use")));
            assert!(f.symbols.iter().any(|s| s.name.ends_with("::vftable")));
            assert!(f.marks.iter().any(|m| m.why.contains("AcquireSRWLock") || m.why.contains("CriticalSection")));
        }
    }
}

/// What GCC and Clang write instead, as in programs built with MinGW.
#[test]
fn run_time_types_of_gcc() {
    let mut a = Asm::default();
    let own = a.function();
    a.raw(&[0xC3]);
    let area = a.function();
    a.raw(&[0xB8, 1, 0, 0, 0, 0xC3]);
    a.function();
    let ptrs = |v: &[u64]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let names = ["N10__cxxabiv117__class_type_infoE", "N10__cxxabiv120__si_class_type_infoE", "N6shapes5ShapeE", "N6shapes6SquareE"];
    let text = |i: u64| RDATA + 0x800 + 0x40 * i;
    let ty = |i: u64| RDATA + 0xA00 + 0x20 * i;
    let table = |i: u64| RDATA + 0xB00 + 0x20 * i;
    let mut rdata: Vec<(usize, Vec<u8>)> = names.iter().enumerate().map(|(i, n)| (0x800 + 0x40 * i, n.as_bytes().to_vec())).collect();
    for (i, (kind, base, f)) in [(1, ty(0), own), (1, ty(0), own), (0, 0, area), (1, ty(2), area)].into_iter().enumerate() {
        let i = i as u64;
        rdata.push((0xA00 + 0x20 * i as usize, ptrs(&[table(kind) + 16, text(i), base])));
        rdata.push((0xB00 + 0x20 * i as usize, ptrs(&[0, ty(i), f, 0])));
    }
    let (_, f) = find(pe(&a.0, &rdata, &[], &["Sleep"]));
    assert_eq!(name(&f, table(3) + 16), "shapes::Square::vtable", "{:?}", f.symbols);
    assert!(f.symbols.iter().any(|s| s.va == table(3) + 16 && s.detail.contains(": shapes::Shape")));
    assert_eq!(name(&f, ty(2)), "shapes::Shape::typeinfo");
    assert_eq!(name(&f, area), "shapes::Shape::vfunc_0");
}
