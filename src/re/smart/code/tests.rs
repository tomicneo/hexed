use super::*;
use crate::{
    core::buffer::Snapshot,
    re::{
        image::{self, Image},
        smart::{FileModel, Region},
        sym::Source,
    },
};
use std::sync::Arc;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn input<'a>(snap: &'a Snapshot, image: Option<&'a Arc<Image>>, model: Option<&'a FileModel>, arch: Arch, cursor: u64) -> Input<'a> {
    Input { snap, image, model, cursor, selection: None, little_endian: true, arch, known: None }
}

/// Not a check: prints what a file full of real code provokes, for judging by eye.
/// `SURVEY="a.dll;b.dll" SURVEY_N=2000 SURVEY_ID=code.guard cargo test survey -- --ignored --nocapture`
#[test]
#[ignore]
fn survey() {
    let n: usize = std::env::var("SURVEY_N").ok().and_then(|v| v.parse().ok()).unwrap_or(2000);
    let id = std::env::var("SURVEY_ID").unwrap_or_default();
    let show: usize = std::env::var("SURVEY_SHOW").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
    for path in std::env::var("SURVEY").unwrap_or_default().split(';').filter(|p| !p.is_empty()) {
        let snap = Snapshot::from_vec(std::fs::read(path).unwrap());
        let Some(img) = image::parse(&snap.all()).map(Arc::new) else { continue };
        let code: Vec<Range<u64>> = img.sections.iter().filter(|s| s.exec && s.va != 0).map(|s| s.offset..s.offset + s.size.min(s.vsize)).collect();
        let total: u64 = code.iter().map(|r| r.end - r.start).sum();
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        let mut seen = std::collections::BTreeMap::<&str, usize>::new();
        let mut times = vec![];
        let (mut shown, mut count) = (std::collections::HashSet::new(), 0);
        for _ in 0..n {
            let mut o = rng.next() % total.max(1);
            let at = code.iter().find_map(|r| if o < r.end - r.start { Some(r.start + o) } else { o -= r.end - r.start; None }).unwrap();
            let t = std::time::Instant::now();
            let v = detect(&input(&snap, Some(&img), None, img.arch, at));
            times.push(t.elapsed().as_secs_f64() * 1e6);
            count += v.len();
            for i in v {
                *seen.entry(i.id).or_default() += 1;
                let r = i.range.clone().unwrap();
                assert!(r.start < r.end && r.end <= snap.len(), "{i:?}");
                if !id.is_empty() && i.id.contains(&id) && shown.len() < show && shown.insert(r.start) {
                    println!("  [{:.2}] {} | {} | {:X?} @{:X}", i.confidence, i.title, i.detail, i.action, r.start);
                    if std::env::var("SURVEY_ASM").is_ok() {
                        let mode = disasm::Mode { arch: img.arch, thumb: false };
                        for l in disasm::disassemble(&snap, Some(&img), mode, r.start, 14) {
                            println!("        {:X} {} {}", l.va, l.text(), l.comment.unwrap_or_default());
                        }
                    }
                }
            }
        }
        if std::env::var("SURVEY_SLOW").is_ok() {
            // Where does the time go at the slowest positions?
            let env = Env { snap: &snap, image: Some(&img), arch: img.arch, os: Os::Windows, guard_check: [0; 2], guard_dispatch: [0; 2] };
            let mut spent = [0.0; 4];
            let mut n = 0.0;
            for _ in 0..3000 {
                let at = code[0].start + rng.next() % (code[0].end - code[0].start);
                let t0 = std::time::Instant::now();
                let pe = bounds::pe(&env);
                let f = bounds::find(&env, pe.as_ref(), &code[0], at);
                let t1 = std::time::Instant::now();
                let Some(f) = f.filter(|f| f.range.end - f.range.start > 6000) else { continue };
                let b = snap.slice(f.range.start..f.range.start + 8000);
                let mut t = Trace::empty(f.range.start, f.va);
                if img.arch == Arch::Arm64 { arm64::decode(&mut t, &b) } else { x86::decode(&mut t, &env, &b) }
                let t2 = std::time::Instant::now();
                let t = Trace::run(&env, f.range.start, f.va, &b);
                let t3 = std::time::Instant::now();
                std::hint::black_box(summary(&env, pe.as_ref(), &t));
                let t4 = std::time::Instant::now();
                for (s, d) in spent.iter_mut().zip([t1 - t0, t2 - t1, t3 - t2, t4 - t3]) {
                    *s += d.as_secs_f64() * 1e6;
                }
                n += 1.0;
            }
            println!("bounds, decode, decode and walk, summary: {:.0?}", spent.map(|s| s / n));
        }
        times.sort_by(f64::total_cmp);
        let p = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
        println!("{path} {:?}: {:.2} per position, us p50 {:.0} p99 {:.0} max {:.0}\n   {seen:?}", img.arch, count as f64 / n as f64, p(0.5), p(0.99), p(1.0));
    }
}

/// Not a check: how often padding alone finds the bounds that better sources confirm.
#[test]
#[ignore]
fn bounds_survey() {
    for path in std::env::var("SURVEY").unwrap_or_default().split(';').filter(|p| !p.is_empty()) {
        let snap = Snapshot::from_vec(std::fs::read(path).unwrap());
        let Some(img) = image::parse(&snap.all()).map(Arc::new) else { continue };
        let env = Env { snap: &snap, image: Some(&img), arch: img.arch, os: Os::Windows, guard_check: [0; 2], guard_dispatch: [0; 2] };
        let pe = bounds::pe(&env);
        let code: Vec<Range<u64>> = img.sections.iter().filter(|s| s.exec && s.va != 0).map(|s| s.offset..s.offset + s.size.min(s.vsize)).collect();
        // Indirect call targets listed for control flow guard are certain function starts.
        let mut starts = vec![];
        if let Some(cfg) = img.va_to_offset(pe.as_ref().unwrap().base).and_then(|_| pe.as_ref().unwrap().dir(&env, 10))
            && img.arch == Arch::X86
        {
            let g = |o| env.u32_at(cfg.start + o).unwrap_or(0) as u64;
            let (at, n, stride) = (img.va_to_offset(g(0x50)), g(0x54), 4 + (g(0x58) >> 28));
            starts.extend(at.into_iter().flat_map(|at| (0..n).filter_map(move |i| Some(at + i * stride))).filter_map(|o| img.va_to_offset(img.base + env.u32_at(o)? as u64)));
            starts.sort_unstable();
        }
        let mut rng = Rng(99);
        let (mut found, mut start_ok, mut end_ok, mut swallowed, mut shown, mut truth, mut n) = (0, 0, 0, 0, 0, 0, 0);
        for _ in 0..4000 {
            let r = &code[0];
            let at = r.start + rng.next() % (r.end - r.start);
            n += 1;
            if img.arch == Arch::X64 {
                let Some(t) = bounds::find(&env, pe.as_ref(), r, at).filter(|f| f.confidence > 0.9) else { continue };
                truth += 1;
                let Some(f) = bounds::padded_for_test(&env, r.clone(), at) else { continue };
                let code = snap.slice(f.range.clone());
                if f.range.end - f.range.start > WINDOW || !sane(&Trace::run(&env, f.range.start, f.va, &code), 0, Some(&f)) {
                    continue;
                }
                found += 1;
                start_ok += (f.range.start == t.range.start) as usize;
                // A trailing int3 may or may not be counted.
                let (a, b) = (f.range.end.min(t.range.end), f.range.end.max(t.range.end));
                let ok = snap.slice(a..b).iter().all(|b| *b == 0xCC);
                end_ok += ok as usize;
                if !ok && shown < 5 {
                    shown += 1;
                    println!("  {:X?} is really {:X?}", f.range, t.range);
                }
            } else {
                let i = detect(&input(&snap, Some(&img), None, img.arch, at)).into_iter().find(|i| i.id == "code.function");
                let Some(f) = i.and_then(|i| i.range) else { continue };
                found += 1;
                let k = starts.partition_point(|s| *s <= f.start);
                truth += (starts.binary_search(&f.start).is_ok()) as usize;
                if starts.get(k).is_some_and(|s| *s < f.end) {
                    swallowed += 1;
                    if shown < 4 {
                        shown += 1;
                        println!("  {:X?} swallows {:X}", f, starts[k]);
                    }
                }
            }
        }
        println!("{path}: {n} asked, {found} found, truth {truth}, start right {start_ok}, end right {end_ok}, swallows another {swallowed} (of {} known)", starts.len());
    }
}

fn le(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Everything said about `code` as a raw blob, at every offset, best confidence per title.
fn blob(code: &[u8], arch: Arch) -> Vec<Insight> {
    let snap = Snapshot::from_vec(code.to_vec());
    let region = Region { range: 0..code.len() as u64, kind: RegionKind::Code, confidence: 0.9, label: String::new() };
    let model = FileModel { regions: vec![region], arch: Some((arch, 0.9)), insights: vec![] };
    let mut out: Vec<Insight> = vec![];
    for c in 0..=code.len() as u64 {
        for i in detect(&input(&snap, None, Some(&model), arch, c)) {
            match out.iter_mut().find(|o| o.title == i.title) {
                Some(o) if o.confidence < i.confidence => *o = i,
                Some(_) => {}
                None => out.push(i),
            }
        }
    }
    out
}

#[track_caller]
fn has(v: &[Insight], id: &str, title: &str) -> Insight {
    v.iter().find(|i| i.id == id && i.title.contains(title)).unwrap_or_else(|| panic!("no {id} with {title:?} in {v:#?}")).clone()
}

/// Our own image with its code replaced; import names and addresses stay real.
fn patched(code: &[u8]) -> (Snapshot, Arc<Image>) {
    let mut img = image::parse(&image::tests::own_binary()).unwrap();
    let slot = img.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.va != 0).unwrap().va;
    img.sections = vec![image::Section { name: "t".into(), offset: 0, size: code.len() as u64, va: slot + 0x10_0000, vsize: code.len() as u64, read: true, exec: true, ..Default::default() }];
    (Snapshot::from_vec(code.to_vec()), Arc::new(img))
}

#[test]
fn stack_strings() {
    // mov rax,"cmd.exe "; mov [rsp+20h],rax; mov dword [rsp+28h],"/c d"; mov byte [rsp+2Ch],0; ret
    let mut c = vec![0x48, 0xB8];
    c.extend(b"cmd.exe ");
    c.extend([0x48, 0x89, 0x44, 0x24, 0x20, 0xC7, 0x44, 0x24, 0x28]);
    c.extend(b"/c d");
    c.extend([0xC6, 0x44, 0x24, 0x2C, 0, 0xC3]);
    let i = has(&blob(&c, Arch::X64), "code.stackstring", "cmd.exe /c d");
    assert_eq!(i.action.unwrap().1, Suggestion::Copy("cmd.exe /c d".into()));
    // push "exec" and "calc." the way 32-bit shellcode does.
    let mut c = vec![0x31, 0xC0, 0x50, 0x68];
    c.extend(b".exe");
    c.push(0x68);
    c.extend(b"calc");
    c.extend([0x89, 0xE1, 0xC3]);
    has(&blob(&c, Arch::X86), "code.stackstring", "calc.exe");
    // Two constants that only make sense XORed.
    let (key, text) = (0x1122_3344_5566_7788u64, u64::from_le_bytes(*b"kernel32"));
    let mut c = vec![0x48, 0xB8];
    c.extend((text ^ key).to_le_bytes());
    c.extend([0x48, 0xB9]);
    c.extend(key.to_le_bytes());
    c.extend([0x48, 0x31, 0xC8, 0x48, 0x89, 0x44, 0x24, 0x20, 0xC3]);
    has(&blob(&c, Arch::X64), "code.stackstring", "Decrypts to \"kernel32\"");
    // ARM64: movz/movk "http"; str w8,[sp]; movz/movk "s://"; str w8,[sp,#4]; ret
    let c = le(&[0x528E_8D08, 0x72AE_0E88, 0xB900_03E8, 0x5287_4E68, 0x72A5_E5E8, 0xB900_07E8, 0xD65F_03C0]);
    has(&blob(&c, Arch::Arm64), "code.stackstring", "https://");
}

#[test]
fn numbers_on_the_stack_are_not_strings() {
    // Struct initialisation: 0x68, 1, 0x20, 0x100
    let mut c = vec![];
    for (d, v) in [(0x20u8, 0x68u32), (0x24, 1), (0x28, 0x20), (0x2C, 0x100), (0x30, 0x2020_2020), (0x34, 0x2020_2020)] {
        c.extend([0xC7, 0x44, 0x24, d]);
        c.extend(v.to_le_bytes());
    }
    c.push(0xC3);
    assert!(blob(&c, Arch::X64).iter().all(|i| i.id == "code.function"));
}

#[test]
fn xor_loops() {
    // lea rcx,[rip+0Eh]; mov edx,20h; L: xor byte [rcx],5Ah; inc rcx; dec edx; jne L; ret; data
    let mut c = vec![0x48, 0x8D, 0x0D, 0x10, 0, 0, 0, 0xBA, 0x20, 0, 0, 0, 0x80, 0x31, 0x5A, 0x48, 0xFF, 0xC1, 0xFF, 0xCA, 0x75, 0xF6, 0xC3];
    c.extend([0x11; 0x20]);
    let i = has(&blob(&c, Arch::X64), "code.xorloop", "key 5A");
    assert_eq!(i.action.unwrap().1, Suggestion::Decode { range: 23..55, op: Op::Xor, key: vec![0x5A] });
    // Loads, XORs with a register and stores elsewhere: movzx eax,[rcx]; xor al,r8b; mov [rdx],al; inc rcx; inc rdx; cmp rcx,r9; jne
    let c = [0x0F, 0xB6, 0x01, 0x44, 0x30, 0xC0, 0x88, 0x02, 0x48, 0xFF, 0xC1, 0x48, 0xFF, 0xC2, 0x4C, 0x39, 0xC9, 0x75, 0xED, 0xC3];
    has(&blob(&c, Arch::X64), "code.xorloop", "fixed key");
    // mov w9,#5Ah; L: ldrb w8,[x0]; eor w8,w8,w9; strb w8,[x0],#1; subs x1,x1,#1; b.ne L; ret
    let c = le(&[0x5280_0B49, 0x3940_0008, 0x4A09_0108, 0x3800_1408, 0xF100_0421, 0x54FF_FF81, 0xD65F_03C0]);
    has(&blob(&c, Arch::Arm64), "code.xorloop", "key 5A");
}

#[test]
fn hashing_and_copying_loops_are_not_decryption() {
    // FNV: movzx eax,[rcx]; xor edx,eax; imul edx,edx,1000193h; inc rcx; cmp rcx,r8; jne; mov eax,edx; ret
    let c = [0x0F, 0xB6, 0x01, 0x31, 0xC2, 0x69, 0xD2, 0x93, 0x01, 0, 0x01, 0x48, 0xFF, 0xC1, 0x4C, 0x39, 0xC1, 0x75, 0xED, 0x89, 0xD0, 0xC3];
    // memcpy: xor r9d,r9d; L: mov al,[rcx+r9]; mov [rdx+r9],al; inc r9; cmp r9,r8; jne L; ret
    let d = [0x45, 0x31, 0xC9, 0x42, 0x8A, 0x04, 0x09, 0x42, 0x88, 0x04, 0x0A, 0x49, 0xFF, 0xC1, 0x4D, 0x39, 0xC1, 0x75, 0xF0, 0xC3];
    for c in [&c[..], &d[..]] {
        assert!(blob(c, Arch::X64).iter().all(|i| i.id == "code.function"));
    }
}

#[test]
fn api_hashes() {
    // mov r10d,0726774Ch; call rbp; ret
    let v = blob(&[0x41, 0xBA, 0x4C, 0x77, 0x26, 0x07, 0xFF, 0xD5, 0xC3], Arch::X64);
    assert!(has(&v, "code.apihash", "LoadLibraryA").detail.contains("block_api"));
    // push 0EC0E4E8Eh; call ebp; ret
    has(&blob(&[0x68, 0x8E, 0x4E, 0x0E, 0xEC, 0xFF, 0xD5, 0xC3], Arch::X86), "code.apihash", "LoadLibraryA");
    // movz w8,#774Ch; movk w8,#726h,lsl 16; blr x9; ret
    has(&blob(&le(&[0x528E_E988, 0x72A0_E4C8, 0xD63F_0120, 0xD65F_03C0]), Arch::Arm64), "code.apihash", "LoadLibraryA");
}

#[test]
fn environment_checks() {
    // mov rax,gs:[60h]; movzx eax,byte [rax+2]; ret
    let v = blob(&[0x65, 0x48, 0x8B, 0x04, 0x25, 0x60, 0, 0, 0, 0x0F, 0xB6, 0x40, 2, 0xC3], Arch::X64);
    has(&v, "code.antidebug", "PEB.BeingDebugged");
    // mov rdx,gs:[60h]; mov rdx,[rdx+18h]; ret
    has(&blob(&[0x65, 0x48, 0x8B, 0x14, 0x25, 0x60, 0, 0, 0, 0x48, 0x8B, 0x52, 0x18, 0xC3], Arch::X64), "code.peb", "PEB.Ldr");
    // mov eax,fs:[30h]; mov al,[eax+2]; ret
    has(&blob(&[0x64, 0xA1, 0x30, 0, 0, 0, 0x8A, 0x40, 2, 0xC3], Arch::X86), "code.antidebug", "PEB.BeingDebugged");
    // mov eax,fs:[30h]; mov eax,[eax+68h]; and eax,70h; ret
    has(&blob(&[0x64, 0xA1, 0x30, 0, 0, 0, 0x8B, 0x40, 0x68, 0x83, 0xE0, 0x70, 0xC3], Arch::X86), "code.antidebug", "NtGlobalFlag");
    // ldr x8,[x18,#60h]; ldrb w0,[x8,#2]; ret
    has(&blob(&le(&[0xF940_3248, 0x3940_0900, 0xD65F_03C0]), Arch::Arm64), "code.antidebug", "PEB.BeingDebugged");
    // mov eax,1; cpuid; bt ecx,31; sbb eax,eax; ret
    let v = blob(&[0xB8, 1, 0, 0, 0, 0x0F, 0xA2, 0x0F, 0xBA, 0xE1, 0x1F, 0x19, 0xC0, 0xC3], Arch::X64);
    has(&v, "code.antivm", "Hypervisor check");
    has(&v, "code.cpuid", "leaf 1");
    // mov ecx,3; int 29h
    has(&blob(&[0xB9, 3, 0, 0, 0, 0xCD, 0x29], Arch::X64), "code.fastfail", "CORRUPT_LIST_ENTRY");
    // xor eax,eax; int 2Dh; nop; ret
    has(&blob(&[0x31, 0xC0, 0xCD, 0x2D, 0x90, 0xC3], Arch::X64), "code.antidebug", "int 2Dh");
    // xor eax,eax; icebp; ret, and the same byte where nothing leads to it
    has(&blob(&[0x31, 0xC0, 0xF1, 0xC3], Arch::X64), "code.antidebug", "icebp");
    let v = blob(&[0xF1, 0x04, 0, 0xC3], Arch::X64);
    assert!(v.iter().all(|i| i.id != "code.antidebug"), "{v:#?}");
    // mov al,[7FFE02D4h]; ret
    has(&blob(&[0xA0, 0xD4, 0x02, 0xFE, 0x7F, 0xC3], Arch::X86), "code.antidebug", "KdDebuggerEnabled");
    // rdtsc; mov ecx,eax; nop; rdtsc; sub eax,ecx; cmp eax,1000h; ja +1; ret; ret
    let v = blob(&[0x0F, 0x31, 0x89, 0xC1, 0x53, 0x5B, 0x0F, 0x31, 0x29, 0xC8, 0x3D, 0, 0x10, 0, 0, 0x77, 1, 0xC3, 0xC3], Arch::X64);
    has(&v, "code.timing", "elapsed cycles");
}

#[test]
fn ordinary_field_reads_are_not_the_peb() {
    // mov rax,gs:[58h] (TLS); movzx eax,byte [rax+2]; ret
    let v = blob(&[0x65, 0x48, 0x8B, 0x04, 0x25, 0x58, 0, 0, 0, 0x0F, 0xB6, 0x40, 2, 0xC3], Arch::X64);
    assert!(v.iter().all(|i| i.id == "code.function"), "{v:#?}");
    // mov rax,gs:[60h]; mov rax,rcx; movzx eax,byte [rax+2]; ret
    let v = blob(&[0x65, 0x48, 0x8B, 0x04, 0x25, 0x60, 0, 0, 0, 0x48, 0x89, 0xC8, 0x0F, 0xB6, 0x40, 2, 0xC3], Arch::X64);
    assert!(v.iter().all(|i| i.id != "code.antidebug"), "{v:#?}");
}

#[test]
fn system_calls() {
    // mov r10,rcx; mov eax,55h; syscall; ret
    let v = blob(&[0x4C, 0x8B, 0xD1, 0xB8, 0x55, 0, 0, 0, 0x0F, 0x05, 0xC3], Arch::X64);
    assert_eq!(has(&v, "code.syscall", "0x55").action.unwrap().1, Suggestion::Copy("0x55".into()));
    // An svc after a return only separates exception handlers.
    let v = blob(&le(&[0x9100_0000, 0xD65F_03C0, 0xD400_0061, 0x9100_0000, 0xD65F_03C0]), Arch::Arm64);
    assert!(v.iter().all(|i| i.id != "code.syscall"), "{v:#?}");
}

#[test]
fn switches() {
    // cmp ecx,3; ja out; lea rdx,[table]; movsxd rax,[rdx+rcx*4]; add rax,rdx; jmp rax; out: ret x5; table
    let mut c = vec![0x83, 0xF9, 3, 0x77, 0x10, 0x48, 0x8D, 0x15, 16, 0, 0, 0, 0x48, 0x63, 0x04, 0x8A, 0x48, 0x01, 0xD0, 0xFF, 0xE0, 0xC3, 0xC3, 0xC3, 0xC3, 0xC3, 0xCC, 0xCC];
    assert_eq!(c.len(), 28);
    c.extend(le(&[21, 22, 23, 23].map(|t: i32| (t - 28) as u32)));
    let i = has(&blob(&c, Arch::X64), "code.switch", "4 cases");
    assert!(i.detail.starts_with("3 different targets"), "{}", i.detail);
    assert_eq!(i.action.unwrap().1, Suggestion::Select(28..44));
    // An entry of -15 begins with F1, icebp if the table is taken for code.
    c[28] = 0xF1;
    c[29..32].fill(0xFF);
    // Unwind data counts the table as part of the function, so walk all of it.
    let snap = Snapshot::from_vec(c.clone());
    let env = Env { snap: &snap, image: None, arch: Arch::X64, os: Os::Windows, guard_check: [0; 2], guard_dispatch: [0; 2] };
    let t = Trace::run(&env, 0, 0, &c);
    assert!(t.events.iter().any(|e| matches!(e.1, What::Switch { .. })), "{:?}", t.events);
    assert!(!t.events.iter().any(|e| matches!(e.1, What::Interrupt(1, _))), "{:?}", t.events);
}

#[test]
fn calls_branches_and_arguments() {
    let (_, img) = patched(&[0xC3]);
    let base = img.sections[0].va;
    let import = |n: &str| img.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.name == n).map(|s| s.va).unwrap();
    let mut c: Vec<u8> = vec![0x48, 0x83, 0xEC, 0x28]; // sub rsp,28h
    let call = |c: &mut Vec<u8>, slot: u64| {
        let next = base + c.len() as u64 + 6;
        c.extend([0xFF, 0x15]);
        c.extend((slot.wrapping_sub(next) as u32).to_le_bytes());
    };
    c.extend([0x48, 0x8D, 0x0D, 0x40, 0, 0, 0]); // lea rcx,[rip+40h] -> 4Bh
    let first = c.len() as u64;
    call(&mut c, import("GetModuleHandleW"));
    let test = c.len() as u64;
    c.extend([0x48, 0x85, 0xC0, 0x74, 0x10]); // test rax,rax; je +10h
    c.extend([0x48, 0x8D, 0x15, 0x43, 0, 0, 0, 0x48, 0x89, 0xC1]); // lea rdx,[60h]; mov rcx,rax
    let second = c.len() as u64;
    call(&mut c, import("GetProcAddress"));
    c.extend([0x48, 0x83, 0xC4, 0x28, 0xC3]);
    c.resize(0x4B, 0xCC);
    c.extend("ntdll".encode_utf16().flat_map(u16::to_le_bytes).chain([0, 0]));
    c.resize(0x60, 0xCC);
    c.extend(b"NtClose\0");
    let (snap, img) = patched(&c);
    let at = |o: u64| detect(&input(&snap, Some(&img), None, Arch::X64, o));
    assert!(has(&at(first), "code.call", "Calls GetModuleHandleW").detail.contains("L\"ntdll\""));
    let g = has(&at(test), "code.guard", "Skips GetProcAddress");
    assert!(g.detail.starts_with("Taken when GetModuleHandleW returned 0"), "{}", g.detail);
    assert_eq!(g.action.unwrap().1, Suggestion::Goto(second));
    let a = has(&at(test + 5), "code.argument", "Argument 2 of GetProcAddress");
    assert!(a.detail.contains("\"NtClose\""), "{}", a.detail);
    let f = has(&at(first), "code.function", "sub_");
    assert_eq!(f.action.unwrap().1, Suggestion::Select(0..second + 11));
}

#[test]
fn nothing_outside_code() {
    let code = [0x55, 0x48, 0x89, 0xE5, 0xC3];
    let snap = Snapshot::from_vec(code.to_vec());
    // No image and no survey: we cannot know that this is code.
    assert!(detect(&input(&snap, None, None, Arch::X64, 0)).is_empty());
    let region = Region { range: 0..5, kind: RegionKind::Data, confidence: 0.9, label: String::new() };
    let model = FileModel { regions: vec![region], arch: Some((Arch::X64, 0.9)), insights: vec![] };
    assert!(detect(&input(&snap, None, Some(&model), Arch::X64, 0)).is_empty());
    let empty = Snapshot::from_vec(vec![]);
    assert!(detect(&input(&empty, None, Some(&model), Arch::X64, 0)).is_empty());
}

#[test]
fn random_bytes_say_nothing_special() {
    let mut rng = Rng(7);
    let data: Vec<u8> = (0..1 << 16).map(|_| rng.next() as u8).collect();
    let snap = Snapshot::from_vec(data);
    for arch in [Arch::X86, Arch::X64, Arch::Arm64] {
        let region = Region { range: 0..snap.len(), kind: RegionKind::Code, confidence: 0.6, label: String::new() };
        let model = FileModel { regions: vec![region], arch: Some((arch, 0.6)), insights: vec![] };
        let mut n = 0;
        for c in (0..snap.len()).step_by(41).chain([snap.len() - 1, snap.len(), snap.len() + 9, u64::MAX]) {
            n += detect(&input(&snap, None, Some(&model), arch, c)).iter().filter(|i| i.id != "code.function").count();
        }
        assert!(n <= 8, "{arch:?}: {n}");
    }
}

#[test]
fn garbage_never_panics() {
    let mut rng = Rng(3);
    let own = image::tests::own_binary();
    let real = image::parse(&own).unwrap();
    let text = real.sections.iter().find(|s| s.exec).unwrap().range();
    // Real code with noise exercises far more paths than noise alone.
    for round in 0..60u64 {
        let from = text.start + rng.next() % (text.end - text.start - 4096);
        let mut c = own[from as usize..from as usize + 4096].to_vec();
        for _ in 0..round * 4 {
            let i = rng.next() as usize % c.len();
            c[i] = rng.next() as u8;
        }
        let (snap, img) = patched(&c);
        for arch in [Arch::X86, Arch::X64, Arch::Arm64] {
            let mut i = (*img).clone();
            i.arch = arch;
            i.sections[0].va = [0x1000, u32::MAX as u64 - 2048, u64::MAX - 8192][round as usize % 3];
            let img = Arc::new(i);
            for c in (0..4096).step_by(97) {
                let mut inp = input(&snap, Some(&img), None, arch, c);
                detect(&inp);
                inp.selection = Some(c..c + rng.next() % 5000);
                detect(&inp);
            }
        }
    }
}

#[test]
fn alarms_are_rare_in_ordinary_code() {
    let snap = Snapshot::from_vec(image::tests::own_binary());
    let img = Arc::new(image::parse(&snap.all()).unwrap());
    let text = img.sections.iter().find(|s| s.exec).unwrap().range();
    let mut rng = Rng(11);
    let (mut loud, mut functions) = (vec![], 0);
    for _ in 0..3000 {
        let at = text.start + rng.next() % (text.end - text.start);
        for i in detect(&input(&snap, Some(&img), None, img.arch, at)) {
            functions += (i.id == "code.function") as usize;
            // Not API hashes: the tests in names.rs compile real ones into this very binary.
            if matches!(i.id, "code.antidebug" | "code.antivm" | "code.syscall") {
                loud.push(format!("{at:X} {} {}", i.title, i.detail));
            }
        }
    }
    assert!(functions > 2700, "{functions}");
    assert!(loud.len() <= 6, "{loud:#?}");
}

/// Not a check: at every indirect jump inside a function, is the switch recognised?
#[test]
#[ignore]
fn switch_survey() {
    for path in std::env::var("SURVEY").unwrap_or_default().split(';').filter(|p| !p.is_empty()) {
        let snap = Snapshot::from_vec(std::fs::read(path).unwrap());
        let Some(img) = image::parse(&snap.all()).map(Arc::new) else { continue };
        let r = img.sections.iter().filter(|s| s.exec).max_by_key(|s| s.size).unwrap().range();
        let b = snap.slice(r.clone());
        let (mut all, mut hit, mut shown) = (0, 0, 0);
        for i in 0..b.len().saturating_sub(8) {
            let jump = match img.arch {
                Arch::Arm64 => i % 4 == 0 && matches!(b[i], 0 | 0x20 | 0x40 | 0x60) && b[i + 1] == 1 && b[i + 2] == 0x1F && b[i + 3] == 0xD6,
                Arch::X64 => b[i] == 0xFF && matches!(b[i + 1], 0xE0..=0xE3 | 0xE6..=0xE7) && (b[i - 1] == 0xC8 || b[i - 1] == 0xD0 || b[i - 1] == 0xCA || b[i - 1] == 0xC1 || b[i - 1] == 0xD1 || b[i - 1] == 0xC2),
                _ => b[i] == 0xFF && b[i + 1] == 0x24 && b[i + 2] & 0xC7 == 0x85,
            };
            let at = r.start + i as u64;
            if !jump || i < 60 {
                continue;
            }
            let v = detect(&input(&snap, Some(&img), None, img.arch, at));
            all += 1;
            match v.iter().find(|i| i.id == "code.switch") {
                Some(s) => {
                    hit += 1;
                    if hit % 50 == 1 {
                        println!("  [{:.2}] {} | {} @{at:X}", s.confidence, s.title, s.detail);
                    }
                }
                None if shown < 4 => {
                    shown += 1;
                    if v.is_empty() {
                        let env = Env { snap: &snap, image: Some(&img), arch: img.arch, os: Os::Windows, guard_check: [0; 2], guard_dispatch: [0; 2] };
                        let f = bounds::find(&env, None, &r, at);
                        println!("  bounds {f:X?}");
                        if let Some(f) = f {
                            let t = Trace::run(&env, f.range.start, f.va, &snap.slice(f.range.clone()));
                            println!("  odd {:?}", t.x86.iter().filter(|i| i.is_invalid() || x86::odd(i, true)).map(|i| format!("{:X} {:?}", i.ip(), i.code())).collect::<Vec<_>>());
                        }
                    }
                    println!("  missed {at:X} {:?}", v.iter().map(|i| &i.title).collect::<Vec<_>>());
                    let from = if img.arch == Arch::Arm64 { at - 44 } else { v.iter().find(|i| i.id == "code.function").and_then(|i| i.range.clone()).map_or(at, |r| r.start) };
                    let all: Vec<_> = disasm::disassemble(&snap, Some(&img), disasm::Mode { arch: img.arch, thumb: false }, from, 3000).into_iter().take_while(|l| l.offset <= at).collect();
                    for l in all.iter().rev().take(12).rev() {
                        println!("      {:X} {}", l.va, l.text());
                    }
                }
                None => {}
            }
        }
        println!("{path}: {hit} of {all}");
    }
}

#[test]
fn arguments_a_function_does_not_have() {
    assert!(names::arity_is_sorted());
    for (name, n) in [("CreateFileW", 7), ("CreateFileA", 7), ("CloseHandle", 1), ("GetLastError", 0), ("SomethingUnknown", 4)] {
        assert_eq!(names::arity(name), n, "{name}");
    }
    // The address of a string in the stack slot of a fifth argument, then a call.
    let call = |name: &str| {
        let (_, img) = patched(&[0xC3]);
        let slot = img.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.name == name).map(|s| s.va).unwrap();
        let mut c = vec![0x48, 0x83, 0xEC, 0x48]; // sub rsp,48h
        c.extend([0x48, 0x8D, 0x05, 0x35, 0, 0, 0]); // lea rax,[rip+35h] -> 40h
        c.extend([0x48, 0x89, 0x44, 0x24, 0x20]); // mov [rsp+20h],rax
        c.extend([0xB9, 5, 0, 0, 0]); // mov ecx,5
        c.extend([0xFF, 0x15]);
        c.extend((slot.wrapping_sub(img.sections[0].va + c.len() as u64 + 4) as u32).to_le_bytes());
        c.extend([0x48, 0x83, 0xC4, 0x48, 0xC3]);
        c.resize(0x40, 0xCC);
        c.extend(b"left over\0");
        let (snap, img) = patched(&c);
        let v = [4, 11].map(|o| detect(&input(&snap, Some(&img), None, Arch::X64, o))).concat();
        v.iter().any(|i| i.id == "code.argument")
    };
    assert!(call("CreateFileW"));
    assert!(!call("CloseHandle"));
}

#[test]
fn addresses_among_32_bit_code() {
    for (lead, title) in [(&[0xCC, 0x8B, 0xFF, 0x55, 0x8B, 0xEC][..], "Function pointer, to 0x"), (&[0x90, 0x8B, 0x45, 0x08], "Jump table entry, to 0x")] {
        let mut c = vec![0xC3; 0x400];
        let mut img = image::parse(&image::tests::own_binary()).unwrap();
        (img.arch, img.symbols) = (Arch::X86, vec![]);
        img.sections = vec![image::Section { name: ".text".into(), offset: 0, size: 0x400, va: 0x40_1000, vsize: 0x400, read: true, exec: true, ..Default::default() }];
        for k in 0..5 {
            let to = 0x100 + 0x20 * k;
            c[to - 1..to - 1 + lead.len()].copy_from_slice(lead);
            c[0x300 + 4 * k..][..4].copy_from_slice(&(0x40_1000 + to as u32).to_le_bytes());
        }
        let (snap, img) = (Snapshot::from_vec(c), Arc::new(img));
        has(&detect(&input(&snap, Some(&img), None, Arch::X86, 0x306)), "code.table", title);
    }
}

#[test]
fn traps_only_where_code_is_plain() {
    // Thirty-two ordinary functions, with int 2Dh in the middle.
    let plain = b"\x48\x89\x5C\x24\x08\x57\x48\x83\xEC\x20\x48\x8B\xD9\x48\x8B\xFA\x48\x85\xC9\x74\x0C\x48\x8B\x01\xFF\x50\x08\x84\xC0\x75\x04\x33\xC0\xEB\x03\x48\x8B\xC7\x48\x8B\x5C\x24\x30\x48\x83\xC4\x20\x5F\xC3";
    let mut c = [&plain[..], &[0xCC; 15]].concat().repeat(32);
    c[0x400..0x440].fill(0xCC);
    c[0x408..0x416].copy_from_slice(&[0x48, 0x83, 0xEC, 0x28, 0x33, 0xC0, 0xCD, 0x2D, 0x90, 0x48, 0x83, 0xC4, 0x28, 0xC3]);
    let seen = |c: &[u8], at: Range<u64>| at.filter(|&o| blob_at(c, o).iter().any(|i| i.id == "code.antidebug")).count();
    assert!(seen(&c, 0x408..0x410) > 0);
}

/// What can be found out by running it is offered where the file alone does not say it.
#[test]
fn a_program_can_answer_for_itself() {
    let (_, img) = patched(&[0xC3]);
    let base = img.sections[0].va;
    // lea rcx,[30h]; mov edx,20h; L: xor byte [rcx],5Ah; inc rcx; dec edx; jne L; ret
    let mut c = vec![0x48, 0x8D, 0x0D, 0x29, 0, 0, 0, 0xBA, 0x20, 0, 0, 0, 0x80, 0x31, 0x5A, 0x48, 0xFF, 0xC1, 0xFF, 0xCA, 0x75, 0xF6, 0xC3];
    c.resize(0x60, 0x11);
    let look = |c: &[u8], at: u64| {
        let (snap, img) = patched(c);
        detect(&input(&snap, Some(&img), None, Arch::X64, at))
    };
    let i = has(&look(&c, 12), "code.xorloop", "Self-decrypting loop, key 5A");
    assert!(matches!(i.action, Some((_, Suggestion::Decode { .. }))), "known all the way, so it can be undone right here");
    // xor [rcx],r8b instead: only the program has the key.
    c[12..15].copy_from_slice(&[0x44, 0x30, 0x01]);
    let i = has(&look(&c, 12), "code.xorloop", "Self-decrypting loop");
    assert_eq!(i.action, Some(("Run past it".into(), Suggestion::Probe(Probe::RunPast(base + 0x16)))));
    // What it decrypts begins right behind it, and is no code yet.
    let end = c.len();
    c[3] = 0x0F;
    c[0x16..end].fill(0x06);
    assert_eq!(has(&look(&c, 12), "code.xorloop", "Self-decrypting loop").action, i.action);
    assert!(look(&c, 0x18).is_empty());
    // Without a program around it there is nothing to run.
    assert!(!matches!(has(&blob(&c, Arch::X64), "code.xorloop", "XOR loop").action, Some((_, Suggestion::Probe(_)))));

    // lea rdx,[20h]; call [strcmp]; ret
    let slot = img.symbols.iter().find(|s| s.kind == SymbolKind::Import).unwrap().va;
    let mut c = vec![0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x15, 0x15, 0, 0, 0, 0xFF, 0x15];
    c.extend((slot.wrapping_sub(base + 17) as u32).to_le_bytes());
    c.extend([0x48, 0x83, 0xC4, 0x28, 0xC3]);
    c.resize(0x20, 0xCC);
    c.extend(b"s3cret-key\0");
    let (snap, img) = patched(&c);
    let called = |name: &str| {
        let import = image::Symbol { name: name.into(), va: slot, kind: SymbolKind::Import, source: Source::User, ..Default::default() };
        let img = img.with_symbols(vec![import]);
        detect(&input(&snap, Some(&Arc::new(img)), None, Arch::X64, 11))
    };
    for name in ["strcmp", "lstrcmpA", "_stricmp", "memcmp"] {
        let i = has(&called(name), "code.call", "Compares with a constant text");
        assert!(i.detail.contains(name) && i.detail.contains("s3cret-key"), "{}", i.detail);
        assert_eq!(i.action, Some(("Log both".into(), Suggestion::Probe(Probe::LogBoth(base + 11)))));
    }
    assert!(called("lstrcpyA").iter().all(|i| !matches!(i.action, Some((_, Suggestion::Probe(_))))));
}

/// `detect` inside a raw blob of 64-bit code.
fn blob_at(code: &[u8], at: u64) -> Vec<Insight> {
    let snap = Snapshot::from_vec(code.to_vec());
    let region = Region { range: 0..code.len() as u64, kind: RegionKind::Code, confidence: 0.9, label: String::new() };
    let model = FileModel { regions: vec![region], arch: Some((Arch::X64, 0.9)), insights: vec![] };
    detect(&input(&snap, None, Some(&model), Arch::X64, at))
}

#[test]
#[cfg(windows)]
fn fast_fail_in_a_driver_stops_the_system() {
    for (path, said) in [("drivers/bowser.sys", "stops the system with a bug check"), ("kernel32.dll", "ends the process at once")] {
        let Ok(d) = std::fs::read(format!("C:/Windows/System32/{path}")) else { continue };
        let img = image::parse(&d).map(Arc::new).unwrap();
        let code: Vec<u64> = img.sections.iter().filter(|s| s.exec).flat_map(|s| s.range()).filter(|&o| d.get(o as usize..o as usize + 2) == Some(&[0xCD, 0x29])).collect();
        let snap = Snapshot::from_vec(d);
        let v: Vec<Insight> = code.iter().take(200).flat_map(|&o| detect(&input(&snap, Some(&img), None, Arch::X64, o))).filter(|i| i.id == "code.fastfail").collect();
        assert!(!v.is_empty() && v.iter().all(|i| i.detail.contains(said)), "{path}: {v:?}");
    }
}

/// The licensing client keeps encrypted functions among the plain ones.
#[test]
#[cfg(windows)]
fn encrypted_code_has_no_traps() {
    let mut asked = 0;
    for path in ["ClipUp.exe", "drivers/ClipSp.sys"] {
        let Ok(d) = std::fs::read(format!("C:/Windows/System32/{path}")) else { continue };
        let img = image::parse(&d).map(Arc::new).unwrap();
        let traps: Vec<u64> = img.sections.iter().filter(|s| s.exec).flat_map(|s| s.range()).filter(|&o| matches!(d.get(o as usize..o as usize + 2), Some([0xF1, _] | [0xCD, 0x2D]))).collect();
        let snap = Snapshot::from_vec(d);
        for &o in traps.iter().step_by(traps.len() / 1500 + 1) {
            let near = snap.slice(o.saturating_sub(1024)..o + 1024);
            if crate::core::stats::entropy(&crate::core::stats::histogram(&near)) > 7.5 {
                asked += 1;
                let v = detect(&input(&snap, Some(&img), None, img.arch, o));
                assert!(v.iter().all(|i| !i.title.starts_with("Debugger trap")), "{path} at {o:X}: {v:?}");
            }
        }
    }
    println!("{asked} positions");
}
