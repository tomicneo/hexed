//! Layouts checked against cl.exe, the kernel's PDB, windows-sys and this very process.
use hexed::{core::buffer::Snapshot, re::image, re::template::Node, re::types::*};
use std::{collections::HashMap, sync::Arc};

fn lib(ptr: u8) -> Types {
    Types { libs: vec![win32::lib(ptr)] }
}

fn named(name: &str) -> Type {
    Type::Named(name.into())
}

#[derive(PartialEq, Debug, Clone, Copy)]
struct Spot {
    offset: u32,
    size: u64,
    bits: (u8, u8),
}

/// Every field by path, with unnamed types opened up.
fn flatten(types: &Types, ty: &Type, path: &str, base: u32, out: &mut HashMap<String, Spot>) {
    let Type::Named(n) = types.strip(ty) else { return };
    let Some(Def { kind: Kind::Struct(fields) | Kind::Union(fields), .. }) = types.get(n) else { return };
    for f in fields {
        if f.name.is_empty() {
            flatten(types, &f.ty, path, base + f.offset, out);
            continue;
        }
        let full = format!("{path}{}", f.name);
        if matches!(&f.ty, Type::Named(n) if n.contains("::")) {
            flatten(types, &f.ty, &format!("{full}."), base + f.offset, out);
        }
        out.insert(full, Spot { offset: base + f.offset, size: types.size_of(&f.ty), bits: f.bits.unwrap_or((0, 0)) });
    }
}

/// `~` marks internals from the kernel's PDB, which names padding and more alternatives than we do.
fn table(ptr: u8, text: &str) {
    let types = lib(ptr);
    let (mut same, mut count, mut wrong) = (0, 0, vec![]);
    let mut lines = text.lines().peekable();
    while let Some(head) = lines.next() {
        let (name, size) = head.split_once(' ').unwrap();
        let (loose, name) = name.strip_prefix('~').map_or((false, name), |n| (true, n));
        let mut want = HashMap::new();
        while let Some(l) = lines.next_if(|l| l.starts_with(' ')) {
            let mut w = l[1..].split(' ');
            let path = w.next().unwrap().to_string();
            let n: Vec<u64> = w.map(|n| n.parse().unwrap()).collect();
            want.insert(path, Spot { offset: n[0] as u32, size: n[1], bits: if n.len() > 2 { (n[2] as u8, n[3] as u8) } else { (0, 0) } });
        }
        let mut mine = HashMap::new();
        flatten(&types, &named(name), "", 0, &mut mine);
        // Names at the end of hive cells are as long as they are, not one character and padding.
        if types.size_of(&named(name)) != size.parse::<u64>().unwrap() && !name.starts_with("CM_KEY_") {
            wrong.push(format!("{name}: size {} instead of {size}", types.size_of(&named(name))));
        }
        for (path, spot) in &mine {
            match want.get(path) {
                Some(w) if w == spot || name.starts_with("CM_KEY_") && path == "Name" && w.offset == spot.offset => same += 1,
                other => wrong.push(format!("{name}.{path}: {spot:?} instead of {other:?}")),
            }
        }
        if !loose {
            wrong.extend(want.keys().filter(|k| !mine.contains_key(*k)).map(|k| format!("{name}.{k} is missing")));
        }
        count += 1;
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    println!("{count} types, {same} fields");
    assert!(count > 850 && same > 5000, "{count} types, {same} fields");
}

#[test]
fn layouts_x64() {
    table(8, include_str!("data/win32-x64.txt"));
}

#[test]
fn layouts_x86() {
    table(4, include_str!("data/win32-x86.txt"));
}

#[cfg(all(windows, target_pointer_width = "64"))]
mod sys {
    use super::*;
    type Row = (&'static str, usize, Vec<(&'static str, usize)>);

    macro_rules! compare {
        ($($($m:ident)::+ { $($t:ident: $($f:ident)*;)* })*) => {
            #[allow(unused_imports, deprecated)]
            fn rows() -> Vec<Row> {
                let mut rows: Vec<Row> = vec![];
                $({
                    use windows_sys::$($m)::+::*;
                    $(rows.push((stringify!($t), size_of::<$t>(), vec![$((stringify!($f), std::mem::offset_of!($t, $f))),*]));)*
                })*
                rows
            }
        };
    }
    include!("data/windows_sys.rs");

    /// windows-sys is wrong or older here. cl.exe or the kernel's PDB confirm ours in `layouts_x64`:
    /// it counts flexible arrays as one element, loses alignment, and describes older versions.
    const CONFIRMED: &str = "DEVICE_OBJECT ERESOURCE FSRTL_ADVANCED_FCB_HEADER CM_FULL_RESOURCE_DESCRIPTOR CM_PARTIAL_RESOURCE_DESCRIPTOR CM_PARTIAL_RESOURCE_LIST CM_RESOURCE_LIST KFLOATING_SAVE KTIMER KUSER_SHARED_DATA SCATTER_GATHER_LIST XSAVE_FORMAT XSTATE_CONTEXT CERT_CHAIN_PARA IMAGE_LOAD_CONFIG_DIRECTORY32 IMAGE_LOAD_CONFIG_DIRECTORY64 MINIDUMP_CALLBACK_INPUT MINIDUMP_CALLBACK_OUTPUT MINIDUMP_MEMORY64_LIST MINIDUMP_MEMORY_LIST MINIDUMP_MODULE_LIST MINIDUMP_STRING MINIDUMP_THREAD_CALLBACK MINIDUMP_THREAD_EX_CALLBACK MINIDUMP_THREAD_EX_LIST MINIDUMP_THREAD_LIST MINIDUMP_THREAD_NAME_LIST XSTATE_CONFIGURATION SLIST_ENTRY PROCESSOR_RELATIONSHIP IMAGE_HOT_PATCH_INFO PEB PEB_LDR_DATA RTL_USER_PROCESS_PARAMETERS TEB LDR_DATA_TABLE_ENTRY";
    /// Ours has the IPv4 addresses too; the other says "reserved" where `live` checks the fields.
    const DIFFERENT: [&str; 2] = ["ARP_HEADER", "SYSTEM_PROCESS_INFORMATION"];

    #[test]
    fn windows_sys() {
        let table = include_str!("data/win32-x64.txt");
        for name in CONFIRMED.split(' ') {
            assert!(table.lines().any(|l| l.trim_start_matches('~').split(' ').next() == Some(name)), "{name}");
        }
        let types = lib(8);
        let (mut fields, mut wrong) = (0, vec![]);
        let rows = rows();
        for (name, size, offsets) in &rows {
            if DIFFERENT.contains(name) || CONFIRMED.split(' ').any(|c| c == *name) {
                continue;
            }
            if types.size_of(&named(name)) != *size as u64 {
                wrong.push(format!("{name}: size {} instead of {size}", types.size_of(&named(name))));
            }
            let mut mine = HashMap::new();
            flatten(&types, &named(name), "", 0, &mut mine);
            for (f, at) in offsets {
                let f = f.trim_start_matches("r#");
                fields += 1;
                if mine.get(f).map(|s| s.offset as usize) != Some(*at) {
                    wrong.push(format!("{name}.{f}: {:?} instead of {at}", mine.get(f)));
                }
            }
        }
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
        println!("{} types, {fields} fields", rows.len());
    }
}

/// Windows wrote these structures, so what we read from them has to make sense.
#[cfg(all(windows, target_arch = "x86_64"))]
mod live {
    use super::*;
    use windows_sys::Win32::{Foundation::*, System::LibraryLoader::*, System::Threading::*};

    /// Our own memory, read by our own layouts.
    struct Live(Types);

    impl Live {
        fn bytes(&self, at: u64, ty: &str) -> Vec<u8> {
            let size = self.0.size_of(&parse::expr(ty, &self.0).unwrap()) as usize;
            assert!(size > 0, "{ty}");
            // SAFETY: only called on structures the system keeps mapped for the life of the process.
            unsafe { std::slice::from_raw_parts(at as *const u8, size) }.to_vec()
        }
        fn at(&self, at: u64, ty: &str, field: &str) -> u64 {
            let mut all = HashMap::new();
            flatten(&self.0, &named(ty), "", 0, &mut all);
            at + all.get(field).unwrap_or_else(|| panic!("{ty}.{field}")).offset as u64
        }
        fn get(&self, at: u64, ty: &str, field: &str) -> u64 {
            let mut all = HashMap::new();
            flatten(&self.0, &named(ty), "", 0, &mut all);
            let spot = all.get(field).unwrap_or_else(|| panic!("{ty}.{field}"));
            let b = &self.bytes(at, ty)[spot.offset as usize..][..spot.size as usize];
            b.iter().rev().fold(0, |v, &b| v << 8 | b as u64)
        }
        fn text(&self, at: u64) -> String {
            let (len, buffer) = (self.get(at, "UNICODE_STRING", "Length") as usize / 2, self.get(at, "UNICODE_STRING", "Buffer"));
            // SAFETY: a UNICODE_STRING owned by the loader.
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(buffer as *const u16, len) })
        }
        fn show(&self, at: u64, ty: &str) -> String {
            let snap = Snapshot::from_vec(self.bytes(at, ty));
            read::value(&Env { snap: &snap, types: &self.0, image: None, big_endian: false }, &parse::expr(ty, &self.0).unwrap(), 0)
        }
    }

    fn teb() -> u64 {
        let teb: u64;
        // SAFETY: reads the pointer every x64 thread has at gs:[0x30].
        unsafe { std::arch::asm!("mov {}, gs:[0x30]", out(reg) teb) };
        teb
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: i32, buffer: *mut u8, len: u32, used: *mut u32) -> i32;
    }

    #[test]
    fn processes_and_threads() {
        let l = Live(lib(8));
        let mut buffer = vec![0u64; 1 << 20];
        // SAFETY: the length is that of the buffer; 5 is SystemProcessInformation.
        assert_eq!(unsafe { NtQuerySystemInformation(5, buffer.as_mut_ptr().cast(), 8 << 20, &mut 0) }, 0);
        let mut at = buffer.as_ptr() as u64;
        let ty = "SYSTEM_PROCESS_INFORMATION";
        while l.get(at, ty, "UniqueProcessId") != std::process::id() as u64 {
            let next = l.get(at, ty, "NextEntryOffset");
            assert!(next > 0);
            at += next;
        }
        let exe = std::env::current_exe().unwrap();
        assert_eq!(l.text(l.at(at, ty, "ImageName")).to_lowercase(), exe.file_name().unwrap().to_string_lossy().to_lowercase());
        let threads = l.get(at, ty, "NumberOfThreads");
        // SAFETY: a plain query.
        let me = unsafe { GetCurrentThreadId() } as u64;
        let size = l.0.size_of(&named("SYSTEM_THREAD_INFORMATION"));
        let first = l.at(at, ty, "Threads");
        let mine = (0..threads).map(|i| first + i * size).find(|&t| l.get(l.at(t, "SYSTEM_THREAD_INFORMATION", "ClientId"), "CLIENT_ID", "UniqueThread") == me).unwrap();
        assert_eq!(l.show(l.at(mine, "SYSTEM_THREAD_INFORMATION", "ThreadState"), "KTHREAD_STATE"), "Running (2)");
        assert!(l.get(at, ty, "WorkingSetSize") > 1 << 20 && l.get(at, ty, "HandleCount") > 0);
    }

    #[test]
    fn peb_teb_and_loader() {
        let l = Live(lib(8));
        let teb = teb();
        // SAFETY: plain queries about ourselves.
        let (pid, tid, exe, ntdll) = unsafe { (GetCurrentProcessId() as u64, GetCurrentThreadId() as u64, GetModuleHandleW(std::ptr::null()) as u64, GetModuleHandleA(c"ntdll.dll".as_ptr().cast()) as u64) };
        assert_eq!(l.get(teb, "NT_TIB", "Self"), teb);
        assert_eq!(l.get(l.at(teb, "TEB", "ClientId"), "CLIENT_ID", "UniqueProcess"), pid);
        assert_eq!(l.get(l.at(teb, "TEB", "RealClientId"), "CLIENT_ID", "UniqueThread"), tid);
        // SAFETY: sets a thread-local number.
        unsafe { SetLastError(ERROR_SHARING_VIOLATION) };
        let last = l.show(l.at(teb, "TEB", "LastErrorValue"), "WIN32_ERROR");
        assert_eq!(last, "ERROR_SHARING_VIOLATION (0x20)");

        let peb = l.get(teb, "TEB", "ProcessEnvironmentBlock");
        assert_eq!(l.get(peb, "PEB", "ImageBaseAddress"), exe);
        assert_eq!(l.get(peb, "PEB", "OSMajorVersion"), 10);
        // KUSER_SHARED_DATA sits at a fixed address and repeats the build number.
        assert_eq!(l.get(peb, "PEB", "OSBuildNumber"), l.get(0x7FFE_0000, "KUSER_SHARED_DATA", "NtBuildNumber") & 0xFFFF);
        let system = l.bytes(l.at(0x7FFE_0000, "KUSER_SHARED_DATA", "NtSystemRoot"), "WCHAR[10]");
        assert!(String::from_utf16_lossy(&system.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).to_uppercase().contains(r":\WINDOWS"));
        assert_eq!(l.get(peb, "PEB", "NumberOfProcessors"), l.get(0x7FFE_0000, "KUSER_SHARED_DATA", "ActiveProcessorCount"));
        // SAFETY: returns a handle.
        assert_eq!(l.get(peb, "PEB", "ProcessHeap"), unsafe { windows_sys::Win32::System::Memory::GetProcessHeap() } as u64);
        assert_eq!(l.get(l.get(peb, "PEB", "ApiSetMap"), "API_SET_NAMESPACE", "Version"), 6);

        let params = l.get(peb, "PEB", "ProcessParameters");
        let image = l.text(l.at(params, "RTL_USER_PROCESS_PARAMETERS", "ImagePathName"));
        assert_eq!(image.to_lowercase(), std::env::current_exe().unwrap().to_string_lossy().to_lowercase());
        assert!(l.text(l.at(params, "RTL_USER_PROCESS_PARAMETERS", "CommandLine")).contains("types"));

        let ldr = l.get(peb, "PEB", "Ldr");
        assert_eq!(l.get(ldr, "PEB_LDR_DATA", "Length"), l.0.size_of(&named("PEB_LDR_DATA")));
        assert_eq!(l.get(ldr, "PEB_LDR_DATA", "Initialized"), 1);
        let first = l.get(l.at(ldr, "PEB_LDR_DATA", "InLoadOrderModuleList"), "LIST_ENTRY", "Flink");
        let second = l.get(first, "LIST_ENTRY", "Flink");
        assert_eq!(l.get(first, "LDR_DATA_TABLE_ENTRY", "DllBase"), exe);
        assert_eq!(l.get(second, "LDR_DATA_TABLE_ENTRY", "DllBase"), ntdll);
        assert_eq!(l.get(second, "LDR_DATA_TABLE_ENTRY", "OriginalBase"), ntdll);
        assert_eq!(l.text(l.at(second, "LDR_DATA_TABLE_ENTRY", "BaseDllName")).to_lowercase(), "ntdll.dll");
        // The loader reads this from the PE header, and so can we.
        let nt = ntdll + l.get(ntdll, "IMAGE_DOS_HEADER", "e_lfanew");
        assert_eq!(l.get(second, "LDR_DATA_TABLE_ENTRY", "SizeOfImage"), l.get(l.at(nt, "IMAGE_NT_HEADERS64", "OptionalHeader"), "IMAGE_OPTIONAL_HEADER64", "SizeOfImage"));
        let ddag = l.get(second, "LDR_DATA_TABLE_ENTRY", "DdagNode");
        assert_eq!(l.show(l.at(ddag, "LDR_DDAG_NODE", "State"), "LDR_DDAG_STATE"), "LdrModulesReadyToRun (9)");
    }
}

fn source(src: &str, ptr: u8) -> Types {
    let win = win32::lib(ptr);
    let mine = parse::c("Yours", src, ptr, &Types { libs: vec![win.clone()] }).unwrap_or_else(|e| panic!("{e}\n{src}"));
    Types { libs: vec![Arc::new(mine), win] }
}

/// (size, offsets of some fields)
fn layout(src: &str, name: &str, ptr: u8, fields: &[(&str, u32)]) -> u64 {
    let types = source(src, ptr);
    let mut all = HashMap::new();
    flatten(&types, &named(name), "", 0, &mut all);
    for (f, at) in fields {
        assert_eq!(all.get(*f).map(|s| s.offset), Some(*at), "{name}.{f} in {src}");
    }
    types.size_of(&named(name))
}

/// Odd corners of MSVC's layout; every number here came from cl.exe.
#[test]
fn msvc_layout_quirks() {
    for (src, size, fields) in [
        ("struct D { char c; __declspec(align(16)) struct { int a; } al; char d; int : 0; char e; };", 48, &[("al", 16), ("d", 32), ("e", 33)][..]),
        ("#pragma pack(push,1)\nstruct D { char c; __declspec(align(8)) int x; char d; };\n#pragma pack(pop)", 16, &[("x", 8)]),
        ("#pragma pack(1)\nstruct D { char c; __int64 a : 4; int b : 4; __int64 z : 40; __int64 y : 30; };", 29, &[]),
        ("struct D { int a : 3; int : 0; int b : 2; char c : 1; char : 0; char d : 2; };", 12, &[]),
        ("struct D { char c; int : 5; char b; };", 12, &[("b", 8)]),
        ("union D { int a : 3; int b : 20; char c; };", 4, &[]),
        ("struct D { char c; int : 0; char b; };", 2, &[("b", 1)]),
        ("struct D { int a : 3; int : 0; char b; };", 8, &[("b", 4)]),
        ("#pragma pack(1)\nstruct D { char a; int b : 3; int : 0; char c; };", 6, &[("c", 5)]),
        ("struct D { char a; double b; short c[3]; void *p; };", 32, &[("b", 8), ("c", 16), ("p", 24)]),
    ] {
        assert_eq!(layout(src, "D", 8, fields), size, "{src}");
    }
    assert_eq!(layout("struct D { char a; void *p; __int64 q; };", "D", 4, &[("p", 4), ("q", 8)]), 16);
}

/// The fields behind a table of functions are moved by all of what they are aligned to. From cl.exe as well.
#[test]
fn fields_make_room_for_a_table() {
    const S: &str = "struct __declspec(align(16)) S { int s; }; ";
    type Laid<'a> = (u64, &'a [(&'a str, u32)]);
    let all: [(&str, [Laid; 2]); 13] = [
        ("struct D { virtual void f(); int a; double b; };", [(24, &[("a", 8), ("b", 16)]), (24, &[("a", 8), ("b", 16)])]),
        ("struct D { virtual void f(); int a; };", [(16, &[("a", 8)]), (8, &[("a", 4)])]),
        ("struct D { virtual void f(); int a; __declspec(align(16)) int b; };", [(48, &[("a", 16), ("b", 32)]), (48, &[("a", 16), ("b", 32)])]),
        ("struct __declspec(align(32)) D { virtual void f(); int a; };", [(32, &[("a", 8)]), (32, &[("a", 4)])]),
        ("#pragma pack(push,4)\nstruct D { virtual void f(); int a; double b; };\n#pragma pack(pop)", [(20, &[("a", 8), ("b", 12)]), (16, &[("a", 4), ("b", 8)])]),
        ("#pragma pack(push,1)\nstruct D { virtual void f(); char a; double b; };\n#pragma pack(pop)", [(17, &[("a", 8), ("b", 9)]), (13, &[("a", 4), ("b", 5)])]),
        ("struct P { char p; double q; }; struct D : P { virtual void f(); int a; };", [(32, &[("p", 8), ("q", 16), ("a", 24)]), (32, &[("p", 8), ("q", 16), ("a", 24)])]),
        ("struct A { virtual void f(); int a; double b; }; struct D : A { int c; };", [(32, &[("a", 8), ("c", 24)]), (32, &[("a", 8), ("c", 24)])]),
        ("struct A { virtual void f(); char a; }; struct D : A { double c; };", [(24, &[("a", 8), ("c", 16)]), (16, &[("a", 4), ("c", 8)])]),
        ("struct D { virtual void f(); long long a : 3; int b; };", [(24, &[("b", 16)]), (24, &[("b", 16)])]),
        (&format!("{S}struct D {{ virtual void f(); char c; S s; }};"), [(48, &[("c", 16), ("s", 32)]), (48, &[("c", 16), ("s", 32)])]),
        (&format!("{S}struct D : S {{ virtual void f(); char c; }};"), [(32, &[("s", 16), ("c", 20)]), (32, &[("s", 16), ("c", 20)])]),
        ("struct D { virtual void f(); };", [(8, &[]), (4, &[])]),
    ];
    for (src, both) in all {
        for (ptr, (size, fields)) in [8, 4].into_iter().zip(both) {
            assert_eq!(layout(src, "D", ptr, fields), size, "{ptr}: {src}");
        }
    }
}

/// What people paste: IDA, Ghidra, headers with annotations, C++.
#[test]
fn reads_what_people_paste() {
    let ida = "struct __declspec(align(8)) Player // sizeof=0x30\n{\n  _DWORD id;\n  _BYTE gap4[4];\n  void (__fastcall *update)(Player *this, float);\n  __int64 (__stdcall *fns[2])();\n  char name[16];\n};";
    assert_eq!(layout(ida, "Player", 8, &[("update", 8), ("fns", 16), ("name", 32)]), 48);
    let sal = "typedef _Struct_size_bytes_(Size) struct _REQ {\n  _In_ ULONG Size;\n  _Field_size_(Size) PUCHAR Data;\n  UNICODE_STRING Name; LIST_ENTRY Links;\n} REQ, *PREQ;\nstruct Q { PREQ first; REQ inside; };";
    assert_eq!(layout(sal, "Q", 8, &[("inside", 8)]), 56);
    assert_eq!(layout(sal, "Q", 4, &[("inside", 4)]), 28);
    let enums = "#define N 0x10\nenum class Color : uint8_t { Red, Green = 1 << 2, Blue };\nstruct S { Color c; Color more[N]; enum { A, B = N + 1 } kind; };";
    assert_eq!(layout(enums, "S", 8, &[("more", 1), ("kind", 20)]), 24);
    let types = source(enums, 8);
    let Some(Def { kind: Kind::Enum { values, .. }, size: 1, .. }) = types.get("Color") else { panic!() };
    assert_eq!(values.iter().map(|v| v.1).collect::<Vec<_>>(), [0, 4, 5]);
}

/// The words for offsets are only that in front of `(type`, not of a function.
#[test]
fn words_for_offsets_are_free_for_functions() {
    for src in [
        "typedef LIST_ENTRY (*GETLIST)(int); struct A { GETLIST f; };",
        "struct A { LIST_ENTRY (*next)(int); };",
        "typedef DWORD RVA; typedef RVA (*GETRVA)(void *); struct A { GETRVA f; };",
        "typedef DWORD ROOT; ROOT root(void); struct A { ROOT (__stdcall *get)(void); };",
        "RVA (*rva_of)(void *); struct A { void *p; };",
    ] {
        let types = parse::c("Yours", src, 8, &lib(8)).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert_eq!(types.get("A").map(|d| d.size), Some(8), "{src}");
    }
    let types = source("struct A { ROOT(char[]) name; RVA(DWORD[n]) list; DWORD n; LIST_ENTRY(A, links) links; };", 8);
    let ty = |at| read::name(&read::place(&types, &parse::expr("A", &types).unwrap(), 0, at).unwrap().ty);
    assert_eq!([ty(0), ty(4), ty(16)], ["ROOT(char[])", "RVA(DWORD[n])", "LIST_ENTRY(A, links)"]);
}

/// Marks inside of each other are found as by looking at them all.
#[test]
fn marks_around_a_place() {
    let mut r = 7u64;
    let mut next = |n: u64| {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (r >> 33) % n
    };
    let one = |at: u64, len: u64| Mark { range: at..at + len, ty: Type::Prim(Prim::Void), name: String::new(), origin: Origin::Known, confidence: 1.0, why: String::new() };
    for _ in 0..50 {
        let all = Marks::new((0..200).map(|_| { let len = 1 << next(9); one(next(1000), len) }).chain([one(0, 900)]).collect());
        for at in 0..1100u64 {
            let around: Vec<&Mark> = all.all().iter().filter(|m| m.range.contains(&at)).collect();
            assert_eq!(all.at(at), around);
            assert_eq!(all.innermost(at), around.last().copied());
            assert_eq!(all.after(at), all.all().iter().map(|m| m.range.start).find(|&s| s > at));
            let range = at..at + 1 + next(40);
            let touching = all.all().iter().filter(|m| m.range.start < range.end && m.range.end > range.start);
            assert_eq!(all.within(range.clone()).collect::<Vec<_>>(), touching.collect::<Vec<_>>());
        }
    }
}

#[test]
fn errors_say_what_and_where() {
    for (src, line, word) in [
        ("struct A {\n  int x;\n  FOO_T y;\n};", 3, "FOO_T"),
        ("struct A {\n  UNICODE_STRNG y;\n};", 2, "UNICODE_STRING"),
        ("struct A { int x;", 1, ""),
        ("struct A {\n int x[0x7fffffff][0x7fffffff];\n};", 2, ""),
        ("struct A {\n A inner;\n};", 2, "A"),
        ("struct A { int x : 40; };", 1, ""),
    ] {
        let e = parse::c("t", src, 8, &lib(8)).expect_err(src);
        assert!(e.starts_with(&format!("line {line}: ")) && e.contains(word), "{src:?} gave {e:?}");
    }
}

/// Broken input gives an error or a result, never a panic or a hang.
#[test]
fn garbage_is_harmless() {
    let seed = "typedef struct _A { union { int a : 3; struct { char b[4], *c; } u; }; void (*f)(int, struct B *); __declspec(align(8)) enum E { X = 1 << 3, Y } e; } A, *PA;\n#pragma pack(push, 1)\n#if 1\nstruct Z { A a[2]; };\n#endif\n#define K (sizeof(A) / 2)\nunion U { Z z; char k[K]; };";
    assert_eq!(parse::c("t", seed, 8, &lib(8)).map(|l| l.name), Ok("t".into()));
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |n: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng % n as u64) as usize
    };
    let known = lib(8);
    let start = std::time::Instant::now();
    for round in 0..4000 {
        let mut s = seed.as_bytes().to_vec();
        for _ in 0..1 + next(6) {
            let (a, b) = (next(s.len()), next(s.len()));
            match next(4) {
                0 => s[a] = b"{}()[];:*,#=<~\"'\\/ \n0A"[next(22)],
                1 => drop(s.drain(a.min(b)..(a.min(b) + next(20)).min(s.len()))),
                2 => {
                    let part = s[a.min(b)..(a.min(b) + 30).min(s.len())].to_vec();
                    s.splice(a..a, part);
                }
                _ => s.truncate(s.len() - next(3)),
            }
        }
        let s = String::from_utf8_lossy(&s).into_owned();
        if let Err(e) = parse::c("t", &s, if round % 2 == 0 { 8 } else { 4 }, &known) {
            assert!(e.starts_with("line "), "{e}");
        }
        let _ = parse::expr(&s[..s.floor_char_boundary(next(40))], &known);
    }
    for nested in ["struct A { ".repeat(5000), "(".repeat(5000), format!("struct A {{ int {}x; }};", "*".repeat(5000)), format!("struct A {{ int x{}; }};", "[2]".repeat(5000)), format!("int x[{}1];", "-".repeat(50000))] {
        let _ = parse::c("t", &nested, 8, &known);
        let _ = parse::expr(&nested, &known);
    }
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn expressions_and_names_round_trip() {
    let types = lib(8);
    for (text, back) in [
        ("UNICODE_STRING", "UNICODE_STRING"),
        ("struct _PEB *", "_PEB *"),
        ("WCHAR[16]", "WCHAR[16]"),
        ("LIST_ENTRY*[4]", "LIST_ENTRY *[4]"),
        ("unicode_string", "UNICODE_STRING"),
        ("tagMSG", "MSG"),
        ("PUNICODE_STRING", "UNICODE_STRING *"),
        ("char **", "char **"),
        ("int[2][3]", "int32_t[2][3]"),
        ("const unsigned char *", "uint8_t *"),
        ("std::string", "std::string"),
        ("RVA(char[])", "RVA(char[])"),
        ("RVA(void())[5]", "RVA(void ())[5]"),
        ("RVA(RVA(void())[NumberOfFunctions])", "RVA(RVA(void ())[NumberOfFunctions])"),
        ("SELF ( UNICODE_STRING* )", "SELF(UNICODE_STRING *)"),
        ("OFFSET(ACL)", "OFFSET(ACL)"),
        ("OFFSET16(WCHAR[Length/2])", "OFFSET16(WCHAR[Length / 2])"),
        ("ROOT(DWORD[(Size-8)/4][2])", "ROOT(DWORD[(Size - 8) / 4][2])"),
        ("FILEOFFSET64(void (*)())", "FILEOFFSET64(void (*)())"),
        ("VA64(int[4])*", "VA64(int32_t[4]) *"),
        ("VA32(char)", "VA32(char)"),
        ("TABLE(void())", "TABLE(void ())"),
        ("LIST_ENTRY(LDR_DATA_TABLE_ENTRY,InLoadOrderLinks)", "LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InLoadOrderLinks)"),
    ] {
        let ty = parse::expr(text, &types).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(read::name(&ty), back, "{text}");
        assert_eq!(parse::expr(back, &types).map(|t| (types.size_of(&t), read::name(&t))), Ok((types.size_of(&ty), back.into())), "{back}");
    }
    for p in [Prim::Int(1, false), Prim::Int(8, true), Prim::Hex(4), Prim::Bool(1), Prim::Bool(2), Prim::Bool(4), Prim::Float(4), Prim::Float(8), Prim::Char(1), Prim::Char(2), Prim::Guid, Prim::FileTime, Prim::UnixTime(4), Prim::UnixTime(8), Prim::Rva, Prim::FileOffset] {
        let ty = parse::expr(&read::name(&Type::Prim(p)), &types).unwrap();
        assert_eq!(types.strip(&ty), &Type::Prim(p));
    }
    for bad in ["", "NOPE_T", "int[", "int[-1]", "*", "int[99999999999]", "RVA()", "RVA(NOPE_T)", "RVA(char[)", "DWORD[Count]", "LIST_ENTRY(NOPE_T, X)", &("RVA(".repeat(99) + &")".repeat(99))] {
        assert!(parse::expr(bad, &types).is_err(), "{bad}");
    }
}

fn show(types: &Types, ty: &str, bytes: &[u8]) -> String {
    let snap = Snapshot::from_vec(bytes.to_vec());
    read::value(&Env { snap: &snap, types, image: None, big_endian: false }, &parse::expr(ty, types).unwrap(), 0)
}

fn tree(types: &Types, ty: &str, bytes: &[u8]) -> Node {
    let snap = Snapshot::from_vec(bytes.to_vec());
    read::node(&Env { snap: &snap, types, image: None, big_endian: false }, "it", &parse::expr(ty, types).unwrap(), 0)
}

fn child<'a>(n: &'a Node, path: &str) -> &'a Node {
    path.split('.').fold(n, |n, name| n.children.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no {name} in {:?}", n.children.iter().map(|c| &c.name).collect::<Vec<_>>())))
}

#[test]
fn values_read_well() {
    let t = lib(8);
    let le = |v: u64| v.to_le_bytes();
    for (ty, bytes, text) in [
        ("IMAGE_FILE_MACHINE", &le(0x8664)[..2], "AMD64 (0x8664)"),
        ("IMAGE_FILE_MACHINE", &le(0x1234)[..2], "0x1234"),
        ("PAGE_PROTECTION", &le(0x104)[..4], "READWRITE | GUARD"),
        ("IMAGE_SECTION_FLAGS", &le(0x6000_0020)[..4], "CNT_CODE | MEM_EXECUTE | MEM_READ"),
        ("IMAGE_SECTION_FLAGS", &le(0x4060_0004)[..4], "ALIGN_32BYTES | MEM_READ | 0x4"),
        ("NTSTATUS", &le(0xC000_0022)[..4], "STATUS_ACCESS_DENIED (0xC0000022)"),
        ("HRESULT", &le(0x8007_0005)[..4], "E_ACCESSDENIED (0x80070005)"),
        ("HRESULT", &le(0x8007_0020)[..4], "ERROR_SHARING_VIOLATION (0x80070020)"),
        ("WIN32_ERROR", &le(5)[..4], "ERROR_ACCESS_DENIED (5)"),
        ("uint32_t", &le(9)[..4], "9"),
        ("int32_t", &le(0xFFFF_FFFE)[..4], "-2 (0xFFFFFFFE)"),
        ("HANDLE", &le(0x1F4), "0x1F4"),
        ("PVOID", &le(0), "null"),
        ("BOOL", &le(1)[..4], "true"),
        ("float", &1.5f32.to_le_bytes(), "1.5"),
        ("char[8]", b".text\0\0\0", "\".text\""),
        ("WCHAR[4]", b"a\0\\\0\0\0z\0", "L\"a\\\\\""),
        ("time32_t", &le(1_700_000_000)[..4], "2023-11-14 22:13:20"),
        ("FILETIME", &le(133_444_736_000_000_000), "2023-11-14 22:13:20"),
        ("SYSTEMTIME", &[0xE7, 7, 11, 0, 2, 0, 14, 0, 22, 0, 13, 0, 20, 0, 5, 0], "2023-11-14 22:13:20.005"),
        ("GUID", &[0, 4, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46], "{00020400-0000-0000-C000-000000000046} (IDispatch)"),
        ("SID", &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0], "S-1-5-32-544"),
        ("SOCKADDR_IN", &[2, 0, 1, 0xBB, 192, 168, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0], "192.168.0.1:443"),
        ("BE16", &[1, 0xBB], "443 (0x1BB)"),
        ("LARGE_INTEGER", &le(u64::MAX), "-1 (0xFFFFFFFFFFFFFFFF)"),
        ("BYTE[3]", &[1, 2, 0xFF], "01 02 FF"),
        ("WORD[3]", &[1, 0, 2, 0, 3, 0], "1, 2, 3"),
        ("LIST_ENTRY", &[0; 16], "all zero"),
    ] {
        assert_eq!(show(&t, ty, bytes), text, "{ty}");
    }
}

#[test]
fn standard_library_strings() {
    let mut short = b"hello\0\0\0\0\0\0\0\0\0\0\0".to_vec();
    short.extend(5u64.to_le_bytes());
    short.extend(15u64.to_le_bytes());
    assert_eq!(show(&lib(8), "std::string", &short), "\"hello\"");
    let mut small = b"hello\0\0\0\0\0\0\0\0\0\0\0".to_vec();
    small.extend(5u32.to_le_bytes());
    small.extend(15u32.to_le_bytes());
    assert_eq!(show(&lib(4), "std::string", &small), "\"hello\"");
    short[24] = 3;
    assert_eq!(show(&lib(8), "std::string", &short), "not a valid string");
}

#[test]
fn arrays_as_long_as_their_count() {
    let t = lib(8);
    let mut bytes = vec![2, 0, 0, 0];
    bytes.extend([20u32, 0, 2, 23, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
    let n = tree(&t, "TOKEN_PRIVILEGES", &bytes);
    let list = child(&n, "Privileges");
    assert_eq!((&*list.ty, list.children.len(), list.range.clone()), ("LUID_AND_ATTRIBUTES[2]", 2, 4..28));
    assert_eq!(child(list, "[0].Attributes").value, "ENABLED");
    // A count that reaches past the end is not one.
    bytes[0] = 200;
    assert_eq!(child(&tree(&t, "TOKEN_PRIVILEGES", &bytes), "Privileges").children.len(), 1);
    let mut name = vec![0; 12];
    name.extend(6u32.to_le_bytes());
    name.extend(b"A\0b\0c\0d\0");
    assert_eq!(child(&tree(&t, "KEY_BASIC_INFORMATION", &name), "Name").value, "L\"Abc\"");
}

#[test]
fn trees() {
    let t = lib(8);
    // Unnamed unions dissolve, bitfields show their bytes.
    let mut code = vec![0u8; 16];
    code[4] = 0b0010_0000;
    let n = tree(&source("struct S { int a; union { struct { unsigned lo : 4; unsigned hi : 4; }; unsigned all; }; char *p; };", 8), "S", &code);
    assert_eq!(n.children.iter().map(|c| &*c.name).collect::<Vec<_>>(), ["a", "lo", "hi", "all", "p"]);
    assert_eq!((&*child(&n, "hi").value, child(&n, "hi").range.clone()), ("2", 4..5));
    // Long arrays stop early.
    let n = tree(&t, "WORD[1300]", &[1; 2600]);
    assert_eq!((n.children.len(), &*n.children[100].name, n.children[100].range.clone()), (101, "… 1,200 more", 200..2600));
    // Past the end is unreadable, not zero.
    let n = tree(&t, "LIST_ENTRY", &[1; 12]);
    assert_eq!((&*child(&n, "Flink").value, &*child(&n, "Blink").value), ("0x101010101010101", "unreadable"));
    assert!(n.value.ends_with("(cut off)"), "{}", n.value);
    for ty in ["PEB", "KUSER_SHARED_DATA", "CONTEXT", "DWORD[400000000]", "PEB[100000]"] {
        let snap = Snapshot::from_vec(vec![0x41; 5000]);
        let env = Env { snap: &snap, types: &t, image: None, big_endian: false };
        let ty = parse::expr(ty, &t).unwrap();
        for at in [0, 4999, 5000, 5001, u64::MAX - 3, u64::MAX] {
            fn count(n: &Node, len: u64) -> usize {
                assert!(n.range.start <= n.range.end && n.range.end <= len, "{} {:?}", n.name, n.range);
                1 + n.children.iter().map(|c| count(c, len)).sum::<usize>()
            }
            assert!(count(&read::node(&env, "x", &ty, at), 5000) < 12_000);
        }
    }
}

/// Every type in the library can be shown, whatever the bytes.
#[test]
fn every_type_reads_every_byte() {
    for ptr in [8, 4] {
        let t = lib(ptr);
        for fill in [0u8, 0xFF, 0x41] {
            let snap = Snapshot::from_vec(vec![fill; 9000]);
            for big_endian in [false, true] {
                let env = Env { snap: &snap, types: &t, image: None, big_endian };
                for d in &t.libs[0].defs {
                    read::node(&env, "x", &Type::Named(d.name.clone()), 8000);
                }
            }
        }
    }
}

/// Offsets that know their target, in a small file made for it.
#[test]
fn offsets_lead_where_their_type_says() {
    let source = "
        struct Item { DWORD Id; SELF(char[]) Name; };
        struct Head {
            WORD Count, Bytes;
            OFFSET(Item[Count]) Items;
            OFFSET16(char[]) Title; WORD Pad;
            FILEOFFSET(WORD[(Bytes - 2) / 2]) Words;
            struct { DWORD Where : 31; DWORD IsText : 1; } Flagged;
            union { ROOT(char[]) Off : 31; DWORD Raw; };
        };
        struct Node { DWORD Id; LIST_ENTRY(Node, Links) Links; };
        typedef RVA(char[]) NAME_RVA;";
    let base = lib(8);
    let mine = parse::c("Mine", source, 8, &base).unwrap();
    let t = Types { libs: [Arc::new(mine)].into_iter().chain(base.libs).collect() };
    let mut d = vec![0u8; 256];
    let mut put = |at: usize, b: &[u8]| d[at..at + b.len()].copy_from_slice(b);
    // The head starts at 16, two items at 64, words at 100, texts behind.
    put(16, &[2, 0, 8, 0, 48, 0, 0, 0, 128, 0, 0, 0, 100, 0, 0, 0]);
    put(64, &[7, 0, 0, 0, 12, 0, 0, 0, 8, 0, 0, 0, 0xFC, 0xFF, 0xFF, 0xFF]);
    put(80, b"first\0");
    put(144, b"title\0");
    // A list: its head at 200, entries whose links are at 176 and 224.
    for (at, next, prev) in [(200usize, 176u64, 224u64), (176, 224, 200), (224, 200, 176)] {
        put(at, &next.to_le_bytes());
        put(at + 8, &prev.to_le_bytes());
    }
    let snap = Snapshot::from_vec(d);
    let env = Env { snap: &snap, types: &t, image: None, big_endian: false };
    let head = parse::expr("Head", &t).unwrap();
    let lead = |at: u64| read::lead(&env, &read::place(&t, &head, 16, 16 + at).unwrap());
    let said = |at: u64| lead(at).map(|l| (l.target, l.say, l.count.map(|c| c.1)));
    assert_eq!(said(4), Some((Some(64), "2 × Item".into(), Some(2))));
    assert_eq!(said(8), Some((Some(144), "\"title\"".into(), None)));
    assert_eq!(said(12), Some((Some(100), "3 × WORD".into(), Some(3))));
    assert_eq!(said(0), None);
    let n = read::node(&env, "it", &head, 16);
    assert_eq!((&*child(&n, "Items").value, child(&n, "Items").target), ("0x30 → 2 × Item", Some(64)));
    let items = read::node(&env, "it", &parse::expr("Item[2]", &t).unwrap(), 64);
    assert_eq!((&*child(&items, "[0].Name").value, child(&items, "[0].Name").target), ("0xC → \"first\"", Some(80)));
    assert_eq!(child(&items, "[1].Name").target, Some(72));
    let list = |at: u64| read::node(&env, "", &parse::expr("LIST_ENTRY(Node, Links)", &t).unwrap(), at);
    assert_eq!((&*list(200).value, list(200).target), ("2 × Node", Some(168)));
    assert_eq!(list(200).children.iter().map(|c| c.target).collect::<Vec<_>>(), [Some(168), Some(216)]);

    for (bad, why) in [("struct A { RVA(char[Nope]) X; };", "'Nope' has no known value"), ("struct A { DWORD N[Nope]; };", "'Nope' has no known value"), ("typedef DWORD A[Nope];", "'Nope' has no known value"), ("struct A { RVA(char X; };", "expected ')'")] {
        let e = parse::c("Mine", bad, 8, &lib(8)).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
}

#[test]
fn places() {
    let t = lib(8);
    let at = |ty: &str, offset: u64| read::place(&t, &parse::expr(ty, &t).unwrap(), 0x1000, 0x1000 + offset).map(|p| (p.path, read::name(&p.ty), p.range.start - 0x1000..p.range.end - 0x1000));
    let is = |path: &str, ty: &str, r| Some((path.to_string(), ty.to_string(), r));
    assert_eq!(at("IMAGE_NT_HEADERS64", 6), is("FileHeader.NumberOfSections", "WORD", 6..8));
    assert_eq!(at("IMAGE_NT_HEADERS64", 24 + 112 + 13), is("OptionalHeader.DataDirectory[1].Size", "DWORD", 148..152));
    assert_eq!(at("IMAGE_SECTION_HEADER[4]", 43), is("[1].Name", "char[8]", 40..48));
    assert_eq!(at("UNICODE_STRING", 5), is("", "UNICODE_STRING", 0..16));
    assert_eq!(at("IMAGE_IMPORT_DESCRIPTOR", 1), is("Characteristics", "RVA(IMAGE_THUNK_DATA)", 0..4));
    assert_eq!(at("PEB", 3).unwrap().0, "BitField");
    assert_eq!(at("UNICODE_STRING", 16), None);
    let start = std::time::Instant::now();
    for i in 0..100_000 {
        at("KUSER_SHARED_DATA", i % 2700);
    }
    println!("{:?} per place", start.elapsed() / 100_000);
}

/// Our own test binary: headers, names, imports and text that a pointer leads to.
#[test]
#[cfg(windows)]
fn own_binary() {
    let mut data = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let image = image::parse(&data).unwrap();
    let t = lib(image.arch.ptr_size() as u8);
    let rdata = image.sections.iter().find(|s| s.name == ".rdata").unwrap();
    // Plant a UNICODE_STRING and a long std::string.
    let at = rdata.offset as usize + 0x1000;
    let va = rdata.va + 0x1000;
    let text: Vec<u8> = r"\Device\Null".encode_utf16().flat_map(u16::to_le_bytes).collect();
    data[at + 256..][..24].copy_from_slice(&text);
    data[at..][..8].copy_from_slice(&[24, 0, 26, 0, 0, 0, 0, 0]);
    data[at + 8..][..8].copy_from_slice(&(va + 256).to_le_bytes());
    data[at + 300..][..26].copy_from_slice(b"a string longer than that\0");
    for (i, v) in [va + 300, 0, 25, 31].into_iter().enumerate() {
        data[at + 16 + i * 8..][..8].copy_from_slice(&u64::to_le_bytes(v));
    }
    let pe = u32::from_le_bytes(data[60..64].try_into().unwrap()) as u64;
    let snap = Snapshot::from_vec(data);
    let env = Env { snap: &snap, types: &t, image: Some(&image), big_endian: false };
    let node = |ty: &str, at: u64| read::node(&env, "it", &parse::expr(ty, &t).unwrap(), at);

    let n = node("UNICODE_STRING", at as u64);
    assert_eq!((&*n.value, n.target), (r#"L"\\Device\\Null""#, Some(at as u64 + 256)));
    let n = node("std::string", at as u64 + 16);
    assert_eq!((&*n.value, n.target), ("\"a string longer than that\"", Some(at as u64 + 300)));
    let n = node("PVOID", at as u64 + 16);
    assert_eq!(n.value, format!("0x{:X} → \"a string longer than that\"", va + 300));

    let nt = node("IMAGE_NT_HEADERS64", pe);
    assert!(nt.value.starts_with("\"PE\", Machine AMD64, NumberOfSections "), "{}", nt.value);
    let entry = child(&nt, "OptionalHeader.AddressOfEntryPoint");
    assert_eq!(entry.target, image.va_to_offset(image.entry.unwrap()));
    let import = child(&nt, "OptionalHeader.DataDirectory.[1] Import");
    let first = node("IMAGE_IMPORT_DESCRIPTOR", import.target.unwrap());
    assert!(first.value.to_lowercase().contains(".dll\""), "{}", first.value);
    let thunk = node("IMAGE_THUNK_DATA", child(&first, "OriginalFirstThunk").target.unwrap());
    assert!(thunk.value.starts_with('"') && thunk.target.is_some(), "{}", thunk.value);
    let sections = node("IMAGE_SECTION_HEADER[2]", nt.range.end);
    assert!(sections.children[0].value.starts_with("\".text\", "), "{}", sections.children[0].value);
}

/// The same with an image, where every number may be an address; also one at an impossible base.
#[test]
#[cfg(windows)]
fn every_type_reads_a_real_file() {
    let data = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let mut image = image::parse(&data).unwrap();
    let t = lib(8);
    let places: Vec<u64> = image.sections.iter().map(|s| s.offset + 0x210).chain([0, data.len() as u64 - 40]).collect();
    let snap = Snapshot::from_vec(data);
    for base in [image.base, 0, u64::MAX - 0x1800] {
        image.base = base;
        let env = Env { snap: &snap, types: &t, image: Some(&image), big_endian: false };
        for d in &t.libs[0].defs {
            for &at in &places {
                read::node(&env, "x", &Type::Named(d.name.clone()), at);
            }
        }
    }
}

#[test]
fn constants_and_guids() {
    let first = |v, n| win32::constants(v, n).first().copied();
    assert_eq!(first(0xC000_0005, 4), Some(("NTSTATUS", "STATUS_ACCESS_VIOLATION")));
    assert_eq!(first(0xFFFF_FFFF_C000_0005, 8), Some(("NTSTATUS", "STATUS_ACCESS_VIOLATION")));
    assert_eq!(first(0x8007_0005, 4), Some(("HRESULT", "E_ACCESSDENIED")));
    assert_eq!(first(0x5A4D, 2).unwrap().0, "PE");
    assert_eq!(first(0x4550, 4).unwrap().0, "PE");
    assert_eq!(first(10053, 4), Some(("Win32 error", "WSAECONNABORTED")));
    // Everyday numbers mean nothing.
    for v in (0..1000).chain([0x1000, 0x8000, 0x10000, 0x4000_0000, 0x8000_0000, 0xFFFF_FFFF]) {
        assert_eq!(win32::constants(v, 4), [], "{v:#x}");
        assert_eq!(win32::constants(v, 8), [], "{v:#x}");
    }
    assert_eq!(win32::guid(&[0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]), Some("IUnknown"));
    assert_eq!(win32::guid(&[0; 16]), None);
}

#[test]
fn library_is_quick_and_complete() {
    let start = std::time::Instant::now();
    let t = lib(8);
    println!("x64 built in {:?}, {} definitions", start.elapsed(), t.libs[0].defs.len());
    let start = std::time::Instant::now();
    lib(4);
    println!("x86 built in {:?}", start.elapsed());
    for name in "IMAGE_DOS_HEADER _IMAGE_NT_HEADERS64 IMAGE_COR20_HEADER UNWIND_INFO PEB _TEB LDR_DATA_TABLE_ENTRY CONTEXT CONTEXT_ARM64 EXCEPTION_RECORD DRIVER_OBJECT _IRP IO_STACK_LOCATION SECURITY_DESCRIPTOR TOKEN_PRIVILEGES STARTUPINFOEXW WIN32_FIND_DATAW MSG LOGFONTW BITMAPINFOHEADER SOCKADDR_IN6 IPV4_HEADER TCP_HEADER BLOBHEADER BCRYPT_RSAKEY_BLOB MINIDUMP_HEADER VARIANT IDispatchVtbl TypeDescriptor RTTICompleteObjectLocator FuncInfo std::vector std::shared_ptr STARTUPINFO WNDCLASSEX IUnknown _s_FuncInfo hostent sockaddr_in DWORD NTSTATUS".split(' ') {
        for ptr in [8, 4] {
            assert!(parse::expr(name, &lib(ptr)).is_ok(), "{name} is missing for {ptr}-byte pointers");
        }
    }
    // Every alias leads somewhere.
    for ptr in [8, 4] {
        let t = lib(ptr);
        for d in &t.libs[0].defs {
            if let Type::Named(n) = t.strip(&Type::Named(d.name.clone())) {
                assert!(matches!(t.get(n), Some(d) if !matches!(d.kind, Kind::Alias(_))), "{} leads to {n}", d.name);
            }
        }
    }
}
