//! Structure recognition against ground truth: system files, and dumps of this very process.
use hexed::{
    core::{buffer::Snapshot, jobs::Token},
    re::{
        image::{self, Image, SymbolKind},
        types::{Env, Mark, Origin, Type, Types, recognise, win32},
    },
};
use rayon::prelude::*;
use std::{collections::BTreeMap, path::PathBuf, time::Instant};

fn types(ptr: u8) -> Types {
    Types { libs: vec![win32::lib(ptr), recognise::lib(ptr)] }
}

struct File {
    snap: Snapshot,
    image: Option<Image>,
    types: Types,
}

impl File {
    fn new(data: Vec<u8>) -> Self {
        let image = image::parse(&data);
        let ptr = image.as_ref().map_or(8, |i| i.arch.ptr_size()) as u8;
        Self { snap: Snapshot::from_vec(data), image, types: types(ptr) }
    }
    fn env(&self) -> Env<'_> {
        Env { snap: &self.snap, types: &self.types, image: self.image.as_ref(), big_endian: false }
    }
    fn at(&self, offset: u64) -> Vec<Mark> {
        recognise::at(&self.env(), offset)
    }
    fn survey(&self) -> Vec<Mark> {
        recognise::survey(&self.env(), &Token::default())
    }
}

fn label(t: &Type) -> String {
    match t {
        Type::Named(n) => n.to_string(),
        Type::Array(t, _) => format!("{}[]", label(t)),
        Type::Pointer(t) => format!("{}*", label(t)),
        t => format!("{t:?}"),
    }
}

/// Every n-th program and library Windows ships, 64 and 32 bits.
fn system_files(count: usize) -> Vec<PathBuf> {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()));
    let mut v = vec![];
    for dir in ["System32", "SysWOW64"] {
        let mut all: Vec<PathBuf> = std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| ["dll", "exe"].iter().any(|x| e.eq_ignore_ascii_case(x)))).filter(|p| p.metadata().is_ok_and(|m| m.len() < 24 << 20)).collect();
        all.sort();
        let step = (all.len() * 2 / count).max(1);
        v.extend(all.into_iter().step_by(step));
    }
    v
}

fn crossing(marks: &[Mark]) -> Vec<(Mark, Mark)> {
    let mut v: Vec<&Mark> = marks.iter().collect();
    v.sort_by_key(|m| (m.range.start, std::cmp::Reverse(m.range.end)));
    let mut open: Vec<&Mark> = vec![];
    let mut out = vec![];
    for m in v {
        open.retain(|o| o.range.end > m.range.start);
        out.extend(open.iter().filter(|o| o.range.end < m.range.end).map(|o| ((*o).clone(), m.clone())));
        open.push(m);
    }
    out
}

#[test]
fn system_files_are_marked_exactly() {
    let files = system_files(300);
    if files.is_empty() {
        return;
    }
    let started = Instant::now();
    let results: Vec<_> = files
        .par_iter()
        .filter_map(|p| {
            let f = File::new(std::fs::read(p).ok()?);
            let image = f.image.as_ref()?;
            let t = Instant::now();
            let marks = f.survey();
            let time = t.elapsed();
            let known: Vec<Mark> = marks.iter().filter(|m| m.origin == Origin::Known).cloned().collect();
            assert!(crossing(&known).is_empty(), "{p:?}");
            // Entries of each table of thunks but for the empty one at the end.
            let thunks = |prefix: &str| -> usize { known.iter().filter(|m| m.name.starts_with(prefix)).map(|m| if let Type::Array(_, n) = m.ty { n as usize - 1 } else { 0 }).sum() };
            let table = |name: &str| known.iter().filter(|m| m.name == name).map(|m| if let Type::Array(_, n) = m.ty { n as usize } else { 1 }).sum::<usize>();
            let count = |k: SymbolKind| image.symbols.iter().filter(|s| s.kind == k).count();
            let lookups = known.iter().any(|m| m.name.starts_with("Import lookup table"));
            let imports = if lookups { thunks("Import lookup table") } else { thunks("Import address table") };
            let bad_imports = (imports != count(SymbolKind::Import)).then(|| format!("{p:?}: {imports} imports, goblin has {}", count(SymbolKind::Import)));
            let exports = table("Export name table");
            let named = image.symbols.iter().filter(|s| s.kind == SymbolKind::Export && s.name != "(ordinal only)").count();
            let bad_exports = (exports != named).then(|| format!("{p:?}: {exports} exported names, goblin has {named}"));
            let kinds: BTreeMap<String, usize> = marks.iter().filter(|m| m.origin == Origin::Guess).fold(BTreeMap::new(), |mut m, x| {
                *m.entry(label(&x.ty)).or_default() += 1;
                m
            });
            Some((f.snap.len(), time, known.len(), bad_imports, bad_exports, kinds, imports, exports))
        })
        .collect();
    assert!(results.len() >= 200, "{} files", results.len());
    let bad: Vec<&String> = results.iter().flat_map(|r| r.3.iter().chain(&r.4)).collect();
    let (imports, exports) = (results.iter().map(|r| r.6).sum::<usize>(), results.iter().map(|r| r.7).sum::<usize>());
    println!("{} files, {} exact marks, {imports} imports, {exports} exported names, {:?} in all", results.len(), results.iter().map(|r| r.2).sum::<usize>(), started.elapsed());
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    results.iter().flat_map(|r| &r.5).for_each(|(k, n)| *kinds.entry(k.clone()).or_default() += n);
    println!("guesses: {kinds:?}");
    println!("differences: {bad:#?}");
    assert!(bad.is_empty());
}

/// `cargo test --test recognise -- --ignored --nocapture samples`: what the survey guesses, for reading.
#[test]
#[ignore]
fn samples() {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in system_files(300) {
        let f = File::new(std::fs::read(&p).unwrap());
        for m in f.survey().into_iter().filter(|m| m.origin == Origin::Guess) {
            let b = f.snap.slice(m.range.start..m.range.end.min(m.range.start + 40));
            by.entry(label(&m.ty)).or_default().push(format!("{:>18} {:7X} {:.2} [{}] {} | {:02X?}", p.file_name().unwrap().to_string_lossy(), m.range.start, m.confidence, m.name, m.why, &b[..b.len().min(24)]));
        }
    }
    for (k, v) in by {
        println!("== {k}: {}", v.len());
        v.iter().step_by((v.len() / 10).max(1)).for_each(|l| println!("{l}"));
    }
}

#[cfg(windows)]
mod own_process {
    use super::*;
    use std::{ffi::c_void, sync::OnceLock};

    #[link(name = "dbghelp")]
    unsafe extern "system" {
        fn MiniDumpWriteDump(process: *mut c_void, id: u32, file: *mut c_void, kind: u32, exception: *const c_void, user: *const c_void, callback: *const c_void) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetCurrentThreadId() -> u32;
        fn InitializeCriticalSectionAndSpinCount(cs: *mut c_void, spin: u32) -> i32;
        fn EnterCriticalSection(cs: *mut c_void);
        fn GetSystemTime(t: *mut c_void);
        fn GetStartupInfoW(s: *mut c_void);
        fn GetNativeSystemInfo(s: *mut c_void);
        fn VirtualQuery(at: *const c_void, out: *mut c_void, len: usize) -> usize;
        fn FindFirstFileW(name: *const u16, out: *mut c_void) -> *mut c_void;
        fn FindClose(h: *mut c_void) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, id: u32) -> *mut c_void;
        fn Process32FirstW(h: *mut c_void, e: *mut c_void) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlCaptureContext(c: *mut c_void);
        fn RtlGetVersion(v: *mut c_void) -> i32;
    }

    /// Memory that stays where it is, 16-byte aligned, with unrelated values on both sides.
    fn plant(size: usize) -> *mut u8 {
        let mut v: Vec<u128> = (0..size.div_ceil(16) as u128 + 16).map(|i| if i % 3 == 0 { 0 } else { i * 0x1_0000_0005 }).collect();
        v[8..8 + size.div_ceil(16)].fill(0);
        unsafe { v.leak().as_mut_ptr().add(8).cast() }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    fn put(bytes: &[u8]) -> u64 {
        let p = plant(bytes.len());
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len()) };
        p as u64
    }
    fn words(w: &[u64]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn keep<T>(v: Vec<T>) -> u64 {
        v.leak().as_ptr() as u64
    }

    pub struct Planted {
        pub what: String,
        pub va: u64,
        pub size: u64,
    }

    /// Fill in one of each, by Windows itself wherever it offers to.
    fn plant_all() -> Vec<Planted> {
        let mut v = vec![];
        let mut add = |what: &str, va, size| v.push(Planted { what: what.into(), va, size });
        let text = "\\Device\\HarddiskVolume3\\sample.bin";
        let s = keep(wide(text));
        let n = text.len() as u64 * 2;
        add("UNICODE_STRING", put(&words(&[n | (n + 2) << 16, s])), 16);
        let a = keep(b"GetProcAddress\0".to_vec());
        add("ANSI_STRING", put(&words(&[14 | 15 << 16, a])), 16);
        unsafe {
            for (held, spin) in [(false, 4000), (true, 0), (false, 0)] {
                let cs = plant(40);
                InitializeCriticalSectionAndSpinCount(cs.cast(), spin);
                if held {
                    EnterCriticalSection(cs.cast());
                }
                add("RTL_CRITICAL_SECTION", cs as u64, 40);
            }
            let t = plant(16);
            GetSystemTime(t.cast());
            add("SYSTEMTIME", t as u64, 16);
            let si = plant(104);
            GetStartupInfoW(si.cast());
            add("STARTUPINFOW", si as u64, 104);
            let sys = plant(48);
            GetNativeSystemInfo(sys.cast());
            add("SYSTEM_INFO", sys as u64, 48);
            let ver = plant(284);
            ver.cast::<u32>().write(284);
            RtlGetVersion(ver.cast());
            add("OSVERSIONINFOEXW", ver as u64, 284);
            let mbi = plant(48);
            VirtualQuery(sys.cast(), mbi.cast(), 48);
            add("MEMORY_BASIC_INFORMATION", mbi as u64, 48);
            let fd = plant(592);
            let h = FindFirstFileW(wide("C:\\Windows\\System32\\kernel32.dll").as_ptr(), fd.cast());
            if h as isize != -1 {
                FindClose(h);
                add("WIN32_FIND_DATAW", fd as u64, 592);
            }
            let pe = plant(568);
            pe.cast::<u32>().write(568);
            let h = CreateToolhelp32Snapshot(2, 0);
            if Process32FirstW(h, pe.cast()) != 0 {
                add("PROCESSENTRY32W", pe as u64, 568);
            }
            CloseHandle(h);
            let ctx = plant(1232);
            ctx.add(0x30).cast::<u32>().write(0x10_001F);
            RtlCaptureContext(ctx.cast());
            add("CONTEXT", ctx as u64, 1232);
            let code = GetCurrentProcess as *const () as u64;
            let module = GetModuleHandleW(std::ptr::null()) as u64;
            let rec = put(&words(&[0xC000_0005, 0, code, 2, 1, 0x10]));
            add("EXCEPTION_RECORD", rec, 48);
            add("EXCEPTION_POINTERS", put(&words(&[rec, ctx as u64])), 16);
            let class = keep(wide("HexedTestWindow"));
            add("WNDCLASSEXW", put(&words(&[80 | 3 << 32, code, 0, module, 0, 0x1_0003, 6, 0, class, 0])), 80);
        }
        add("Prim(Guid)", put(&[0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]), 16);
        add("sockaddr_in", put(&[2, 0, 0x1F, 0x90, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]), 16);
        add("sockaddr_in", put(&[2, 0, 1, 0xBB, 93, 184, 216, 34, 0, 0, 0, 0, 0, 0, 0, 0]), 16);
        let mut v6 = [0u8; 28];
        v6[0] = 23;
        v6[2..4].copy_from_slice(&[0x1F, 0x90]);
        v6[23] = 1;
        add("sockaddr_in6", put(&v6), 28);
        let nodes: Vec<u64> = (0..3).map(|_| plant(16) as u64).collect();
        for i in 0..3 {
            unsafe { (nodes[i] as *mut [u64; 2]).write([nodes[(i + 1) % 3], nodes[(i + 2) % 3]]) };
            add("LIST_ENTRY", nodes[i], 16);
        }
        add("SID", put(&[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0]), 16);
        let mut sd = vec![1, 0, 4, 0x80, 0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x24, 0, 0, 0];
        sd.extend([1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0]);
        sd.extend([2, 0, 0x1C, 0, 1, 0, 0, 0, 0, 0, 0x14, 0, 0, 0, 0, 0x10, 1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]);
        let at = put(&sd);
        add("SECURITY_DESCRIPTOR_RELATIVE", at, 20);
        add("ACL", at + 0x24, 28);
        let mut bmp = vec![40, 0, 0, 0, 64, 0, 0, 0, 32, 0, 0, 0, 1, 0, 24, 0];
        bmp.resize(40, 0);
        add("BITMAPINFOHEADER", put(&bmp), 40);
        let mut short = b"hexed".to_vec();
        short.resize(16, 0);
        short.extend(words(&[5, 15]));
        add("std::string", put(&short), 32);
        let long = keep(b"a string too long to be stored inside\0".to_vec());
        add("std::string", put(&words(&[long, 0, 37, 47])), 32);
        let mut bstr = 10u32.to_le_bytes().to_vec();
        bstr.extend(wide("hello").iter().flat_map(|c| c.to_le_bytes()));
        add("VARIANT", put(&words(&[8, keep(bstr) + 4, 0])), 24);
        v
    }

    /// Writes a dump of the given process, reads it back and deletes it.
    fn dump(name: &str, child: &std::process::Child, kind: u32, (pointers, thread): (u64, u32)) -> Vec<u8> {
        use std::os::windows::io::AsRawHandle;
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}.dmp", child.id()));
        let file = std::fs::File::create(&path).unwrap();
        // MINIDUMP_EXCEPTION_INFORMATION is packed to 4 bytes. The pointers are the other process's.
        let info: Vec<u8> = [&thread.to_le_bytes()[..], &pointers.to_le_bytes(), &[1, 0, 0, 0]].concat();
        let ok = unsafe { MiniDumpWriteDump(child.as_raw_handle(), child.id(), file.as_raw_handle(), kind, info.as_ptr().cast(), std::ptr::null(), std::ptr::null()) };
        drop(file);
        let data = std::fs::read(&path);
        let _ = std::fs::remove_file(&path);
        assert!(ok != 0, "MiniDumpWriteDump failed");
        data.unwrap()
    }

    /// Not a test: the process that `dumps` starts and dumps. A process must not dump itself while
    /// it has other threads: one of them may be stopped holding a lock that writing the dump needs.
    #[test]
    #[ignore]
    fn planted_process() {
        if std::env::var_os("HEXED_PLANT").is_none() {
            return;
        }
        for p in plant_all() {
            println!("\nplanted {:X} {} {}", p.va, p.size, p.what);
        }
        println!("\nready {}", unsafe { GetCurrentThreadId() });
        // Until the other side is done, or gone.
        let _ = std::io::stdin().read_line(&mut String::new());
    }

    /// Everything, with access rights and handles; and a small one.
    pub fn dumps() -> &'static (Vec<Planted>, File, File) {
        use std::{
            io::{BufRead, BufReader, Read},
            process::{Command, Stdio},
        };
        static D: OnceLock<(Vec<Planted>, File, File)> = OnceLock::new();
        D.get_or_init(|| {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "own_process::planted_process", "--ignored", "--nocapture"])
                .env("HEXED_PLANT", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let (mut planted, mut thread) = (vec![], None);
            let mut out = BufReader::new(child.stdout.take().unwrap());
            for l in out.by_ref().lines() {
                let l = l.unwrap();
                let w: Vec<&str> = l.split(' ').collect();
                match w[..] {
                    ["planted", va, size, what] => planted.push(Planted { what: what.into(), va: u64::from_str_radix(va, 16).unwrap(), size: size.parse().unwrap() }),
                    ["ready", id] => {
                        thread = id.parse().ok();
                        break;
                    }
                    _ => {}
                }
            }
            let pointers = planted.iter().find(|p| p.what == "EXCEPTION_POINTERS").unwrap().va;
            let at = (pointers, thread.expect("the other process is ready"));
            let full = dump("full", &child, 0x2 | 0x4 | 0x800 | 0x1000, at);
            let small = dump("small", &child, 0, at);
            drop(child.stdin.take());
            std::io::copy(&mut out, &mut std::io::sink()).unwrap();
            child.wait().unwrap();
            (planted, File::new(full), File::new(small))
        })
    }

    #[test]
    fn a_dump_reads_as_an_image() {
        let (_, full, small) = dumps();
        for f in [full, small] {
            let i = f.image.as_ref().expect("recognised");
            assert_eq!((i.format, i.arch.ptr_size()), ("Minidump", 8));
            println!("{} MB, {} sections, {} symbols, {:?}", f.snap.len() >> 20, i.sections.len(), i.symbols.len(), i.facts);
            assert!(i.facts.iter().any(|x| x.0 == "Exception" && x.1.contains("ACCESS_VIOLATION")));
            assert!(i.symbols.iter().any(|s| s.name.eq_ignore_ascii_case("ntdll.dll")));
            // Every range maps both ways.
            for s in &i.sections {
                assert_eq!((i.offset_to_va(s.offset), i.va_to_offset(s.va)), (Some(s.va), Some(s.offset)), "{}", s.name);
            }
        }
        // Memory in the dump is that of the process, which runs the same program and system files.
        let i = full.image.as_ref().unwrap();
        let f = GetCurrentProcess as *const () as u64;
        let own = i.symbols.iter().find(|s| s.name == "GetCurrentThreadId" && s.detail.eq_ignore_ascii_case("kernel32.dll")).unwrap();
        for va in [f, own.va] {
            let at = i.va_to_offset(va).unwrap();
            let live = unsafe { std::slice::from_raw_parts(va as *const u8, 8) };
            assert_eq!(&*full.snap.slice(at..at + 8), live);
            assert!(i.section_at(at).unwrap().exec);
        }
    }

    #[test]
    fn a_dump_marks_its_known_structures() {
        let (_, full, small) = dumps();
        let t = Instant::now();
        let marks = full.survey();
        println!("survey of {} MB: {:?}, {} marks", full.snap.len() >> 20, t.elapsed(), marks.len());
        let known: Vec<Mark> = marks.iter().filter(|m| m.origin == Origin::Known).cloned().collect();
        assert!(crossing(&known).is_empty());
        let count = |t: &str| known.iter().filter(|m| label(&m.ty) == t).count();
        let modules = known.iter().filter(|m| label(&m.ty) == "MINIDUMP_MODULE").count();
        for t in ["MINIDUMP_HEADER", "MINIDUMP_DIRECTORY[]", "MINIDUMP_EXCEPTION_STREAM", "MINIDUMP_SYSTEM_INFO", "PEB", "PEB_LDR_DATA", "RTL_USER_PROCESS_PARAMETERS"] {
            assert_eq!(count(t), 1, "{t}");
        }
        assert!(count("TEB") >= 2 && count("CONTEXT") >= 3 && modules >= 5);
        assert!(count("LDR_DATA_TABLE_ENTRY") >= modules && count("IMAGE_NT_HEADERS64") >= modules, "{} entries, {modules} modules", count("LDR_DATA_TABLE_ENTRY"));
        assert!(small.survey().iter().any(|m| label(&m.ty) == "CONTEXT"));
        let mut guesses: BTreeMap<String, usize> = BTreeMap::new();
        marks.iter().filter(|m| m.origin == Origin::Guess).for_each(|m| *guesses.entry(label(&m.ty)).or_default() += 1);
        println!("guesses: {guesses:?}");
        // What the headers do not say is still recognised at the cursor.
        let i = full.image.as_ref().unwrap();
        for (ty, min) in [("PEB", 0.95), ("TEB", 0.95), ("LDR_DATA_TABLE_ENTRY", 0.95), ("CONTEXT", 0.9), ("IMAGE_NT_HEADERS64", 0.95), ("IMAGE_DOS_HEADER", 0.95)] {
            let m = known.iter().find(|m| label(&m.ty) == ty && i.section_at(m.range.start).is_some()).or(known.iter().find(|m| label(&m.ty) == ty)).unwrap();
            for d in (0..m.range.end - m.range.start).step_by(13) {
                let g = full.at(m.range.start + d);
                let b = full.snap.slice(m.range.start..m.range.start + 0x100);
                assert!(g.iter().any(|g| g.range.start == m.range.start && label(&g.ty) == ty && g.confidence >= min), "{ty}+{d:X} at {:X}: {g:#?} {b:02X?}", m.range.start);
            }
        }
    }

    #[test]
    fn planted_structures_are_found_from_any_offset() {
        let (planted, full, _) = dumps();
        let image = full.image.as_ref().unwrap();
        let mut bad = vec![];
        for p in planted {
            let at = image.va_to_offset(p.va).expect("in the dump");
            // The same page on its own, as if carved out of memory.
            let page = at - p.va % 0x1000;
            let raw = File { snap: Snapshot::from_vec(full.snap.slice(page..page + 0x2000).into_owned()), image: None, types: types(8) };
            let hit = |f: &File, at: u64, o: u64| {
                let g = f.at(at + o);
                g.iter().position(|m| m.range.start == at && label(&m.ty) == p.what).map(|i| (i, g[i].confidence))
            };
            let hits: Vec<_> = (0..p.size).map(|o| hit(full, at, o)).collect();
            let found = hits.iter().flatten().count();
            let first = hits.iter().flatten().filter(|h| h.0 == 0).count();
            let blind = (0..p.size).filter(|&o| hit(&raw, p.va % 0x1000, o).is_some()).count();
            println!("{:28} {found:4}/{:<4} first {first:4}, confidence {:.2}; without addresses {blind:4}", p.what, p.size, hits[0].map_or(0.0, |h| h.1));
            if found != p.size as usize {
                bad.push((&p.what, found, full.at(at)));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}

/// Pseudo-random numbers, the same on each run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Data in which nothing should be found: name, file, and where to look.
fn nothing() -> Vec<(&'static str, File, std::ops::Range<u64>)> {
    let mut v = vec![];
    let mut raw = |name, data: Vec<u8>| {
        let n = data.len() as u64;
        v.push((name, File { snap: Snapshot::from_vec(data), image: None, types: types(8) }, 0..n));
    };
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    raw("zeros", vec![0; 1 << 20]);
    raw("random", (0..1 << 17).flat_map(|_| r.next().to_le_bytes()).collect());
    raw("small numbers, 32 bits", (0..1 << 18).flat_map(|_| ((r.next() % 300) as u32 * (r.next() % 3 != 0) as u32).to_le_bytes()).collect());
    raw("small numbers, 16 bits", (0..1 << 19).flat_map(|_| ((r.next() % 40) as u16).to_le_bytes()).collect());
    raw("small numbers, 8 bits", (0..1 << 20).map(|_| [0, 0, 0, 1, 2, 3, 5, 8][r.next() as usize % 8]).collect());
    raw("counting", (0..1u32 << 18).flat_map(|i| (i * 12).to_le_bytes()).collect());
    raw("floats", (0..1 << 18).flat_map(|i| ((i as f32 * 0.37).sin() * 100.0).to_le_bytes()).collect());
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap_or_default());
    let text = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ui/app.rs")).unwrap();
    raw("text", text.clone());
    raw("wide text", text.iter().flat_map(|&b| [b, 0]).collect());
    let pictures: Vec<u8> = ["Web/Wallpaper/Windows/img0.jpg", "Web/Screen/img100.jpg", "Web/Screen/img103.png"].iter().filter_map(|p| std::fs::read(root.join(p)).ok()).flatten().collect();
    raw("compressed (pictures)", pictures);
    for (name, bare, path) in [("x64 code", "x64 code, no headers", "System32/shell32.dll"), ("x86 code", "x86 code, no headers", "SysWOW64/shell32.dll"), ("x64 code, second file", "x64 code, second file, no headers", "System32/ntdll.dll")] {
        let Ok(data) = std::fs::read(root.join(path)) else { continue };
        let f = File::new(data);
        let Some(s) = f.image.as_ref().and_then(|i| i.sections.iter().find(|s| s.exec).cloned()) else { continue };
        let ptr = f.types.ptr();
        v.push((bare, File { snap: Snapshot::from_vec(f.snap.slice(s.range()).into_owned()), image: None, types: types(ptr) }, 0..s.size));
        v.push((name, f, s.range()));
    }
    v
}

/// Windows' own 32-bit libraries keep read-only data among their code. These finds carry their own
/// proof: a signature and valid references, a GUID Windows has a name for, or a value no code would have.
fn merged(m: &Mark) -> bool {
    m.confidence > 0.97 && (m.why.starts_with("The value of ") || ["FuncInfo", "_RTTIClassHierarchyDescriptor", "_RTTICompleteObjectLocator"].contains(&&*label(&m.ty)) || m.why.starts_with("Ends in C000"))
}

#[test]
fn nothing_is_found_where_there_is_nothing() {
    let mut worst = vec![];
    for (name, f, r) in nothing().into_iter().filter(|n| n.2.end > n.2.start) {
        let n = 20_000u64;
        let hits: Vec<Mark> = (0..n).into_par_iter().filter_map(|i| {
            let mut g = Rng((i + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            f.at(r.start + g.next() % (r.end - r.start)).into_iter().next()
        }).filter(|m| !(name.starts_with("x86") && merged(m))).collect();
        let rate = hits.len() as f64 / n as f64;
        let mut kinds: BTreeMap<String, (usize, f32)> = BTreeMap::new();
        hits.iter().for_each(|m| {
            let k = kinds.entry(label(&m.ty)).or_default();
            *k = (k.0 + 1, k.1.max(m.confidence));
        });
        println!("{name:36} {:.3} %  {kinds:.2?}", rate * 100.0);
        if rate > 0.002 {
            worst.push(format!("{name}: {rate} {kinds:?}"));
        }
    }
    assert!(worst.is_empty(), "{worst:#?}");
}

/// `cargo test --release --test recognise -- --ignored --nocapture timing`
#[test]
#[ignore]
fn timing() {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap());
    for p in ["System32/shell32.dll", "System32/nvcuvid.dll", "System32/ntdll.dll", "System32/mshtml.dll", "System32/edgehtml.dll", "SysWOW64/shell32.dll"] {
        let Ok(data) = std::fs::read(root.join(p)) else { continue };
        let f = File::new(data);
        let runs: Vec<_> = (0..5).map(|_| {
            let t = Instant::now();
            let n = f.survey();
            (t.elapsed(), n.len())
        }).collect();
        println!("{p}: {:.1} MB, survey {:?}, {} marks", f.snap.len() as f64 / 1048576.0, runs.iter().min().unwrap().0, runs[0].1);
        percentiles(&f, 0..f.snap.len());
    }
    #[cfg(windows)]
    {
        let (_, full, _) = own_process::dumps();
        let t = Instant::now();
        let data = full.snap.all().into_owned();
        let read = t.elapsed();
        let t = Instant::now();
        let _ = image::parse(&data);
        println!("dump of {} MB: copied in {read:?}, parsed in {:?}", data.len() >> 20, t.elapsed());
        let t = Instant::now();
        println!("survey {} marks in {:?}", full.survey().len(), t.elapsed());
        percentiles(full, 0..full.snap.len());
    }
}

fn percentiles(f: &File, r: std::ops::Range<u64>) {
    let mut g = Rng(88172645463325252);
    let mut v: Vec<_> = (0..20_000).map(|_| {
        let o = r.start + g.next() % (r.end - r.start);
        let t = Instant::now();
        std::hint::black_box(f.at(o));
        (t.elapsed(), o)
    }).collect();
    v.sort();
    // Other programs get in the way too: what the slowest take when asked again is their own doing.
    let n = v.len();
    let mut again: Vec<_> = v[n - 200..].iter().map(|&(_, o)| ((0..5).map(|_| {
        let t = Instant::now();
        std::hint::black_box(f.at(o));
        t.elapsed()
    }).min().unwrap(), o)).collect();
    again.sort();
    println!("    slowest of all, best of five: {:?} at {:X}", again[199].0, again[199].1);
    let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize].0;
    println!("    at: median {:?}, 90 % {:?}, 99 % {:?}, 99.9 % {:?}, worst {:?} at {:X}", p(0.5), p(0.9), p(0.99), p(0.999), v.last().unwrap().0, v.last().unwrap().1);
}

/// What the cursor meets in the data sections of system files, less certain finds first.
#[test]
#[ignore]
fn at_in_data() {
    let mut by: BTreeMap<String, Vec<(f32, String)>> = BTreeMap::new();
    let (mut n, mut hit) = (0, 0);
    for p in system_files(300) {
        let f = File::new(std::fs::read(&p).unwrap());
        let Some(i) = &f.image else { continue };
        for s in i.sections.iter().filter(|s| !s.exec && s.va != 0 && s.size > 0 && [".rdata", ".data"].contains(&&*s.name)) {
            let mut r = Rng(s.offset + 77);
            for _ in 0..500 {
                let g = f.at(s.offset + r.next() % s.size);
                n += 1;
                hit += !g.is_empty() as usize;
                if let Some(m) = g.first() {
                    let b = f.snap.slice(m.range.start..m.range.end.min(m.range.start + 32));
                    by.entry(label(&m.ty)).or_default().push((m.confidence, format!("{:.2} {:>16} {:X} {} | {:02X?}", m.confidence, p.file_name().unwrap().to_string_lossy(), m.range.start, m.why, &b[..b.len().min(24)])));
                }
            }
        }
    }
    println!("{hit} of {n}");
    for (k, mut v) in by {
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        println!("== {k}: {}, below 0.85: {}", v.len(), v.iter().filter(|x| x.0 < 0.85).count());
        v.iter().take(8).for_each(|l| println!("{}", l.1));
    }
}

/// The same in the memory of a process.
#[test]
#[ignore]
#[cfg(windows)]
fn at_in_memory() {
    let (_, f, _) = own_process::dumps();
    let mut by: BTreeMap<String, Vec<(f32, String)>> = BTreeMap::new();
    let (mut n, mut hit) = (0, 0);
    for s in f.image.as_ref().unwrap().sections.iter().filter(|s| s.write) {
        for o in (s.offset..s.offset + s.size.min(1 << 20)).step_by(8) {
            let g = f.at(o);
            n += 1;
            hit += !g.is_empty() as usize;
            if let Some(m) = g.first().filter(|m| m.range.start == o) {
                let b = f.snap.slice(m.range.start..m.range.end.min(m.range.start + 40));
                by.entry(label(&m.ty)).or_default().push((m.confidence, format!("{:.2} {} {:X} {} | {:02X?}", m.confidence, s.name, m.range.start, m.why, b)));
            }
        }
    }
    println!("{hit} of {n}");
    for (k, mut v) in by {
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        println!("== {k}: {}, below 0.85: {}", v.len(), v.iter().filter(|x| x.0 < 0.85).count());
        let step = (v.len() / 7).max(1);
        v.iter().step_by(step).for_each(|l| println!("{}", l.1));
    }
}

/// How often is a lone "random GUID" in program data one? Chance gives every version digit alike,
/// so counting the digits no GUID has tells how many of those with a 4 are chance too.
#[test]
#[ignore]
fn guid_precision() {
    let mut digits = [[0usize; 16]; 3];
    for p in system_files(600) {
        let f = File::new(std::fs::read(&p).unwrap());
        for s in f.image.iter().flat_map(|i| &i.sections).filter(|s| !s.exec && s.va != 0 && s.name.starts_with(".rdata")) {
            let b = f.snap.slice(s.range());
            let like = |i: usize| b.get(i..i + 16).is_some_and(|g| g[8] >> 6 == 2 && !g.contains(&0) && g.iter().collect::<std::collections::HashSet<_>>().len() >= 13);
            for i in (32..b.len().saturating_sub(48)).step_by(4).filter(|&i| like(i)) {
                let v = b[i + 7] as usize >> 4;
                let near = [i - 16, i + 16].iter().filter(|&&j| like(j) && b[j + 7] >> 4 == 4).count();
                let calm = [&b[i - 32..i], &b[i + 16..i + 48]].iter().all(|a| a.iter().filter(|x| **x == 0).count() >= 3);
                digits[if near > 0 { 2 } else { calm as usize }][v] += 1;
            }
        }
    }
    for (n, d) in ["alone, busy surroundings", "alone, calm surroundings", "next to another"].iter().zip(digits) {
        let chance = d[6..].iter().sum::<usize>() as f64 / 10.0;
        println!("{n}: {d:?}, precision {:.2}", 1.0 - chance / d[4] as f64);
    }
}

/// Reads a dump of another planted process: `HEXED_DUMP` names it, with `name address size` lines beside it in `.txt`.
/// Used for 32-bit programs, which this test cannot be.
#[test]
#[ignore]
fn planted_dump_file() {
    let path = std::env::var("HEXED_DUMP").expect("HEXED_DUMP");
    let f = File::new(std::fs::read(&path).unwrap());
    let i = f.image.as_ref().unwrap();
    println!("{:?} {} sections {:?}", i.arch, i.sections.len(), i.facts);
    let known = f.survey().into_iter().filter(|m| m.origin == Origin::Known).fold(BTreeMap::<String, usize>::new(), |mut k, m| {
        *k.entry(label(&m.ty)).or_default() += 1;
        k
    });
    println!("known: {known:?}");
    let mut missed = 0;
    for l in std::fs::read_to_string(path + ".txt").unwrap().lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let (at, size) = (i.va_to_offset(u64::from_str_radix(w[1], 16).unwrap()).unwrap(), w[2].parse::<u64>().unwrap());
        let page = at - at.min(u64::from_str_radix(w[1], 16).unwrap() % 0x1000);
        let raw = File { snap: Snapshot::from_vec(f.snap.slice(page..page + 0x2000).into_owned()), image: None, types: types(f.types.ptr()) };
        let hit = |f: &File, at: u64| (0..size).filter(|o| f.at(at + o).iter().any(|m| m.range.start == at && label(&m.ty) == w[0])).count();
        let (n, blind) = (hit(&f, at), hit(&raw, at - page));
        println!("{:28} {n:4}/{size:<4} without addresses {blind:4} {:.2}", w[0], f.at(at).iter().find(|m| label(&m.ty) == w[0]).map_or(0.0, |m| m.confidence));
        missed += (n != size as usize) as usize;
    }
    assert_eq!(missed, 0);
}

/// Appends little-endian numbers of the given widths.
fn nums(v: &mut Vec<u8>, n: &[(u64, usize)]) {
    n.iter().for_each(|(x, w)| v.extend(&x.to_le_bytes()[..*w]));
}

fn marked(f: &File) -> Vec<(String, u64, String)> {
    let marks = f.survey();
    assert!(crossing(&marks).is_empty());
    // Every type of a format without Windows headers comes with this module.
    for m in marks.iter().filter(|m| m.origin == Origin::Known) {
        let (base, n) = if let Type::Array(t, n) = &m.ty { (&**t, *n as u64) } else { (&m.ty, 1) };
        if let Type::Named(t) = base {
            let def = f.types.get(t).unwrap_or_else(|| panic!("{t} is not defined"));
            assert!(def.size as u64 * n <= m.range.end - m.range.start, "{t} is {} bytes in {m:?}", def.size);
        }
    }
    marks.into_iter().map(|m| (label(&m.ty), m.range.start, m.name)).collect()
}

#[test]
fn elf_structures() {
    let mut v = b"\x7FELF\x02\x01\x01".to_vec();
    v.resize(16, 0);
    // Type, machine, version, entry, tables, flags, sizes and counts.
    nums(&mut v, &[(3, 2), (62, 2), (1, 4), (0x1000, 8), (64, 8), (0x200, 8), (0, 4), (64, 2), (56, 2), (1, 2), (64, 2), (4, 2), (3, 2)]);
    nums(&mut v, &[(1, 4), (5, 4), (0, 8), (0, 8), (0, 8), (0x400, 8), (0x400, 8), (0x1000, 8)]);
    v.resize(0x100, 0);
    // Two symbols, then names.
    v.resize(0x118, 0);
    nums(&mut v, &[(1, 4), (0x12, 1), (0, 1), (1, 2), (0x1000, 8), (16, 8)]);
    v.extend(b"\0main\0");
    v.resize(0x150, 0);
    v.extend(b"\0.dynsym\0.dynstr\0.shstrtab\0");
    v.resize(0x200 + 64, 0);
    for (name, kind, at, len, link, each) in [(1u64, 11u64, 0x100u64, 48u64, 2u64, 24u64), (9, 3, 0x130, 6, 0, 0), (17, 3, 0x150, 27, 0, 0)] {
        nums(&mut v, &[(name, 4), (kind, 4), (2, 8), (at, 8), (at, 8), (len, 8), (link, 4), (1, 4), (8, 8), (each, 8)]);
    }
    v.resize(0x400, 0);
    let m = marked(&File::new(v));
    for want in [("Elf64_Ehdr", 0, "ELF header"), ("Elf64_Phdr", 64, "Program headers"), ("Elf64_Shdr[]", 0x200, "Section headers"), ("Elf64_Sym[]", 0x100, ".dynsym"), ("Prim(Char(1))[]", 0x130, ".dynstr")] {
        assert!(m.iter().any(|m| (&*m.0, m.1, &*m.2) == want), "{want:?} in {m:?}");
    }
    // Real ones, where the Linux subsystem's drivers are installed.
    for p in ["C:/Windows/System32/lxss/lib/libcuda.so.1.1", "C:/Windows/System32/lxss/lib/libdxcore.so"] {
        if let Ok(b) = std::fs::read(p) {
            let m = marked(&File::new(b));
            println!("{p}: {} marks", m.len());
            for t in ["Elf64_Ehdr", "Elf64_Phdr[]", "Elf64_Shdr[]", "Elf64_Sym[]", "Elf64_Rela[]", "Elf64_Dyn[]", "Elf64_Nhdr"] {
                assert!(m.iter().any(|m| m.0 == t), "{t} in {p}");
            }
        }
    }
}

#[test]
fn mach_structures() {
    let mut v = vec![];
    // Magic, arm64, dylib; two commands.
    nums(&mut v, &[(0xFEED_FACF, 4), (0x0100_000C, 4), (0, 4), (6, 4), (2, 4), (152 + 24, 4), (0, 4), (0, 4)]);
    nums(&mut v, &[(0x19, 4), (152, 4)]);
    v.extend(b"__TEXT\0\0\0\0\0\0\0\0\0\0");
    nums(&mut v, &[(0, 8), (0x1000, 8), (0, 8), (0x1000, 8), (5, 4), (5, 4), (1, 4), (0, 4)]);
    v.extend(b"__text\0\0\0\0\0\0\0\0\0\0__TEXT\0\0\0\0\0\0\0\0\0\0");
    nums(&mut v, &[(0x200, 8), (0x10, 8), (0x200, 4), (2, 4), (0, 4), (0, 4), (0x8000_0400, 4), (0, 4), (0, 4), (0, 4)]);
    nums(&mut v, &[(2, 4), (24, 4), (0x300, 4), (1, 4), (0x310, 4), (8, 4)]);
    v.resize(0x300, 0);
    nums(&mut v, &[(1, 4), (0xF, 1), (1, 1), (0, 2), (0x200, 8)]);
    v.extend(b"\0_main\0\0");
    v.resize(0x1000, 0);
    let m = marked(&File::new(v));
    for want in [("mach_header_64", 0, "Mach header"), ("segment_command_64", 32, "Segment __TEXT"), ("section_64", 104, "Section __text"), ("symtab_command", 184, "Symbol table command"), ("nlist_64", 0x300, "Symbols")] {
        assert!(m.iter().any(|m| (&*m.0, m.1, &*m.2) == want), "{want:?} in {m:?}");
    }
}

/// A claimed length counts for nothing where the text ends before it.
#[test]
fn long_strings_are_read_to_their_end() {
    let page = |len: u16, text: usize| {
        let mut v = vec![0u8; 0x100];
        nums(&mut v, &[(len as u64, 2), (len as u64, 2), (0, 4), (0x1_4000_1200, 8)]);
        v.resize(0x200, 0);
        v.extend((0..text).map(|i| b"some words of plain text "[i % 25]));
        v.resize(0x1_2000, 0);
        v
    };
    let found = |v: Vec<u8>| {
        // A dump with one range, as that is the smallest image with addresses.
        let mut d = b"MDMP".to_vec();
        nums(&mut d, &[(0xA793, 4), (2, 4), (32, 4), (0, 4), (0, 4), (0, 8), (9, 4), (32, 4), (56, 4), (7, 4), (56, 4), (88, 4)]);
        nums(&mut d, &[(1, 8), (0x1000, 8), (0x1_4000_1000, 8), (v.len() as u64, 8), (9, 2)]);
        d.resize(0x1000, 0);
        d.extend(v);
        let f = File::new(d);
        assert_eq!(f.image.as_ref().unwrap().va_to_offset(0x1_4000_1200), Some(0x1200));
        f.at(0x1104).iter().any(|m| label(&m.ty) == "ANSI_STRING")
    };
    assert!(found(page(40, 40)) && found(page(3000, 3000)));
    assert!(!found(page(0xFFFF, 400)) && !found(page(3000, 400)));
}

/// A dump of a big process has tens of thousands of ranges. Finding one must not mean trying each.
#[test]
fn many_memory_ranges() {
    const N: u64 = 20_000;
    let mut v = b"MDMP".to_vec();
    let list = 32 + 24;
    let data = list + 16 + N * 16 + 56;
    nums(&mut v, &[(0xA793, 4), (2, 4), (32, 4), (0, 4), (0, 4), (0, 8), (9, 4), (16 + N * 16, 4), (list, 4), (7, 4), (56, 4), (data - 56, 4)]);
    nums(&mut v, &[(N, 8), (data, 8)]);
    let va = |i: u64| 0x1_0000_0000 + i * 0x3000;
    (0..N).for_each(|i| nums(&mut v, &[(va(i), 8), (256, 8)]));
    nums(&mut v, &[(9, 2)]);
    v.resize(data as usize, 0);
    // Each range starts with an empty list.
    for i in 0..N {
        nums(&mut v, &[(va(i), 8), (va(i), 8)]);
        v.resize((data + (i + 1) * 256) as usize, 0);
    }
    let t = Instant::now();
    let f = File::new(v);
    let i = f.image.as_ref().unwrap();
    assert_eq!(i.sections.len() as u64, N);
    let parsed = t.elapsed();
    let t = Instant::now();
    let found = (0..N).filter(|&n| i.va_to_offset(va(n) + 5) == Some(data + n * 256 + 5) && i.offset_to_va(data + n * 256 + 5) == Some(va(n) + 5)).count() as u64;
    let looked = t.elapsed();
    let slow = |v: u64| i.sections.iter().find(|s| v >= s.va && v - s.va < s.vsize).map(|s| s.offset + (v - s.va));
    let t = Instant::now();
    (0..200).for_each(|n| assert!(std::hint::black_box(slow(va(n * 100))).is_some()));
    let linear = t.elapsed() / 200;
    assert_eq!((found, i.va_to_offset(va(3) + 256)), (N, None));
    let t = Instant::now();
    let lists = (0..500).filter(|n| f.at(data + n * 40 * 256 + 9).first().is_some_and(|m| label(&m.ty) == "LIST_ENTRY")).count();
    println!("{N} ranges: parsed in {parsed:?}, a lookup takes {:?} (one after another: {linear:?}), at {:?}", looked / (N as u32 * 2), t.elapsed() / 500);
    assert_eq!(lists, 500);
}

/// Damaged files: whatever is found, nothing may crash or hang, and no mark may lie outside.
#[test]
fn survives_damage() {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap_or_default());
    let mut originals: Vec<Vec<u8>> = ["System32/version.dll", "SysWOW64/version.dll", "System32/shlwapi.dll", "SysWOW64/oleaut32.dll", "System32/lxss/lib/libdxcore.so"].iter().filter_map(|p| std::fs::read(root.join(p)).ok()).collect();
    #[cfg(windows)]
    originals.push(own_process::dumps().2.snap.all().into_owned());
    let run = |seed: u64, original: &Vec<u8>| {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut b = original.clone();
        if seed % 5 == 0 {
            b.truncate(r.next() as usize % b.len());
        }
        let f = File::new(original.clone());
        // Damage lands where it matters: in what the headers lead to.
        let targets: Vec<u64> = f.survey().iter().filter(|m| m.origin == Origin::Known).map(|m| m.range.start).collect();
        for _ in 0..1 + r.next() % 24 {
            let at = (targets[r.next() as usize % targets.len()] + r.next() % 64) as usize & !3;
            let value = [0, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0xFFFF_FFF0, r.next() as u32, r.next() as u32 % 0x10000, b.len() as u32][r.next() as usize % 9];
            if let Some(d) = b.get_mut(at..at + 4) {
                d.copy_from_slice(&value.to_le_bytes());
            }
        }
        if b.is_empty() {
            return;
        }
        let mut f = File::new(b);
        let t = Instant::now();
        for pass in 0..2 {
            let marks = f.survey();
            assert!(marks.iter().all(|m| m.range.start < m.range.end && m.range.end <= f.snap.len()));
            assert!(marks.len() < 2_000_000);
            for _ in 0..50 {
                let o = if marks.is_empty() { r.next() % f.snap.len() } else { marks[r.next() as usize % marks.len()].range.start + r.next() % 40 };
                assert!(f.at(o).iter().all(|m| m.range.contains(&o) && m.range.end <= f.snap.len()));
            }
            // Edited after it was read: the image no longer matches the bytes.
            if pass == 0 {
                let mut b = f.snap.all().into_owned();
                b.truncate(b.len() / 2 + 1);
                f.snap = Snapshot::from_vec(b);
            }
        }
        assert!(t.elapsed().as_secs() < 20, "seed {seed} took {:?}", t.elapsed());
    };
    let jobs: Vec<(u64, &Vec<u8>)> = originals.iter().flat_map(|o| (0..60).map(move |s| (s, o))).collect();
    jobs.par_iter().for_each(|(s, o)| run(*s, o));
    println!("{} damaged files", jobs.len());
}

/// `HEXED_FILE=x cargo test --test recognise -- --ignored --nocapture describe`: every mark in one file.
#[test]
#[ignore]
fn describe() {
    let f = File::new(std::fs::read(std::env::var("HEXED_FILE").expect("HEXED_FILE")).unwrap());
    let marks = f.survey();
    println!("{:?}, {} marks", f.image.as_ref().map(|i| (i.format, i.arch)), marks.len());
    for m in &marks {
        println!("{:8X}..{:<8X} {:?} {:.2} {:32} {} {}", m.range.start, m.range.end, m.origin, m.confidence, label(&m.ty), m.name, m.why);
    }
}
