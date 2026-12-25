//! Why a program stopped, told about programs that fail on purpose, built from `fixtures/story.cpp`.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::{
    core::{ask::{Ask, Value}, buffer::Buffer, jobs::Token},
    dbg::{
        Armed, Breakpoint, Command as Do, Entry, Group, Module, Place, Reason, Register, Spot, Status, Thread, Trigger, View, What, Writer,
        journal::Journal,
        live::{self, Known, Layout, ModuleFacts},
        moment::Moment,
        story::{self, Story},
    },
    re::{
        evidence::Evidence,
        flow::Want,
        image::{self, Arch, Image},
        know::{self, Knowledge},
        phrase::{Link, plain},
        seen::Store,
        sym,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

/// The program, and the way it was built where that is not the usual one.
struct Told {
    f: Fixture,
    bits: u32,
}

/// The same program built with control flow guard: Windows checks every pointer that is called.
fn guarded(bits: u32) -> Option<Fixture> {
    let plain = build("story", bits)?;
    let dir = plain.path.parent()?.with_extension("cf");
    let path = dir.join(&plain.name);
    let _turn = (!path.exists()).then(common::turn);
    if !path.exists() {
        let mut cl = cc::windows_registry::find(if bits == 64 { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" }, "cl.exe")?;
        let work = dir.with_extension(std::process::id().to_string());
        std::fs::create_dir_all(&work).unwrap();
        cl.current_dir(&work).args(["/nologo", "/O2", "/Ob1", "/Oy", "/GS-", "/EHsc", "/MT", "/std:c++17", "/Zi", "/guard:cf"]);
        cl.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/story.cpp")).arg(format!("/Fe:{}", plain.name));
        let out = cl.args(["/link", "/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL:NO", "/OPT:NOICF", "/guard:cf"]).output().ok()?;
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        common::into_place(&work, &dir);
    }
    Some(Fixture { exports: exports(&path), path, ..plain })
}

static WIDE_STORY: LazyLock<Told> = LazyLock::new(|| Told { f: build("story", 64).expect("the x64 compiler"), bits: 64 });
static NARROW_STORY: LazyLock<Option<Told>> = LazyLock::new(|| {
    let f = build("story", 32);
    if f.is_none() {
        eprintln!("NOT TESTED: 32-bit programs, because there is no x86 compiler");
    }
    Some(Told { f: f?, bits: 32 })
});
static GUARDED: LazyLock<Vec<Told>> = LazyLock::new(|| [64, 32].into_iter().filter_map(|bits| Some(Told { f: guarded(bits)?, bits })).collect());

/// What the file of a module says: the names of exports, and for the program itself what its PDB has.
fn facts(path: &Path) -> Option<ModuleFacts> {
    static ALL: Mutex<Vec<(PathBuf, ModuleFacts)>> = Mutex::new(vec![]);
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = all.iter().find(|f| f.0 == path) {
        return Some(f.1.clone());
    }
    let bytes = std::fs::read(path).ok()?;
    let image = Arc::new(image::parse(&bytes)?);
    let snap = Buffer::from_vec(bytes).snapshot();
    let facts = if path.with_extension("pdb").exists() { know::facts(&snap, Some(&image), image.arch, Some(path), &sym::Options::default(), None, &Token::default()) } else { Default::default() };
    all.push((path.into(), ModuleFacts { snap, image, facts: Arc::new(facts) }));
    Some(all.last()?.1.clone())
}

/// The program's memory with the names that the files of all its modules give, as in the window.
fn names(v: &View) -> Image {
    let known: Vec<Known> = v
        .modules
        .iter()
        .filter_map(|m| {
            // What a 32-bit program calls System32 is another folder.
            let path = if v.arch == Arch::X86 { m.path.to_string_lossy().to_lowercase().replace("\\system32\\", "\\syswow64\\").into() } else { m.path.clone() };
            Some(Known { module: m.clone(), file: facts(&path)?, differs: Default::default() })
        })
        .collect();
    live::image(v, &Layout::new(&v.regions), &known)
}

fn everywhere(check: impl Fn(&Told)) {
    check(&WIDE_STORY);
    if let Some(t) = &*NARROW_STORY {
        check(t);
    }
}

impl Told {
    /// What is said about where it stands.
    fn story(&self, r: &Run, v: &Arc<View>) -> Option<Story> {
        let m = Moment::now(v.clone(), r.session.memory());
        let journal = r.journal();
        let image = Arc::new(names(v));
        let snap = Buffer::from_vec(vec![]).snapshot();
        story::tell(&Evidence { know: &Knowledge::default(), image: Some(&image), snap: &snap, slide: 0, moment: Some(&m), modules: &v.modules, journal: &journal, recording: None, store: &Store::default() })
    }

    /// The function around an address.
    fn function(&self, v: &View, va: u64) -> String {
        names(v).locate(va).unwrap_or_default().split('+').next().unwrap().trim_start_matches('_').into()
    }

    /// Let it fail, and check what is said, whose call is blamed, and which value is asked about.
    #[track_caller]
    fn fails(&self, how: &str, blamed: &str, cause: impl Fn(&str) -> bool, asks: bool) -> (Arc<View>, Story) {
        let r = Run::new(&self.f, how, vec![]);
        let v = r.first();
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { .. })), "{how}: {:?}", v.status);
        let s = self.story(&r, &v).unwrap_or_else(|| panic!("{how}: nothing to say about {:?}", v.status));
        let (said, origin) = (plain(&s.cause), plain(&s.origin));
        println!("{} {how}: {said} | {origin}", self.bits);
        assert!(cause(&said), "{how}: {said}");
        let n = s.blame.unwrap_or_else(|| panic!("{how}: nobody is blamed"));
        assert_eq!(self.function(&v, v.frames[n].ip - (n > 0) as u64), blamed, "{how}, call {n}");
        assert_eq!(s.ask.is_some(), asks, "{how}: {:?}", s.ask);
        // Said once, and as a link, when it is not the innermost.
        assert_eq!(s.origin.iter().any(|w| w.link == Some(Link::Call(n))), n > 0, "{how}: {origin}");
        (v, s)
    }
}

#[test]
fn a_field_of_nothing() {
    everywhere(|t| {
        let (v, s) = t.fails("null", "null_field", |s| s.starts_with("Reads address 4: ") && s.ends_with(" is 0"), true);
        let Some(Want::Register(n)) = s.ask else { panic!() };
        assert_eq!(v.frames[0].regs[n as usize], 0, "the register it names has that value");
    });
}

#[test]
fn a_freed_block() {
    everywhere(|t| {
        let at = if t.bits == 64 { "Reads address DDDDDDDDDDDDDDE1: " } else { "Reads address DDDDDDE1: " };
        t.fails("freed", "freed_block", |s| s.starts_with(at) && s.contains(", as in memory that was freed"), true);
    });
}

#[test]
fn a_stack_that_runs_out() {
    everywhere(|t| {
        t.fails("stack", "runs_out", |s| s == "Runs out of stack: runs_out calls itself", false);
    });
}

#[test]
fn a_call_to_nowhere() {
    everywhere(|t| {
        let (v, s) = t.fails("call", "bad_call", |s| s.starts_with("Goes to address 0: ") && s.ends_with(" is 0"), true);
        assert_eq!((v.ip(), s.blame), (Some(0), Some(1)));
        // The value it called, wherever the compiler had it.
        match s.ask {
            Some(Want::Register(n)) => assert_eq!(v.frames[0].regs[n as usize], 0),
            Some(Want::Memory(m)) => assert_eq!(m.end - m.start, t.bits as u64 / 8),
            a => panic!("{a:?}"),
        }
    });
}

#[test]
fn a_division_by_nothing() {
    everywhere(|t| {
        t.fails("divide", "divides", |s| s.starts_with("Divides by 0: ") && s.ends_with(" is 0"), true);
    });
}

#[test]
fn an_exception_nobody_takes() {
    everywhere(|t| {
        let (v, _) = t.fails("throw", "throws", |s| s == "Throws std::runtime_error: \"no such door\"", false);
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { first_chance: false, .. })), "C++ exceptions pass by until nobody takes them");
    });
}

#[test]
fn a_program_that_gives_up() {
    everywhere(|t| {
        t.fails("abort", "gives_up", |s| s == "Ends itself with abort", false);
    });
}

#[test]
fn a_damaged_stack() {
    everywhere(|t| {
        t.fails("cookie", "overruns", |s| s == "Wrote past the end of a buffer on the stack", false);
    });
}

#[test]
fn past_the_end_of_a_buffer() {
    everywhere(|t| {
        let (v, s) = t.fails("past", "past_the_end", |s| s.starts_with("Writes address ") && s.contains(", right behind the memory from "), true);
        let start = s.cause.iter().find_map(|w| if let Some(Link::Address(a)) = w.link { Some(a) } else { None }).unwrap();
        assert!(v.regions.iter().any(|r| r.range == (start..start + 0x1000)), "it leads to the buffer");
    });
}

#[test]
fn an_address_that_is_none() {
    everywhere(|t| {
        let want = if t.bits == 64 { "Reads address 4141414141414145: " } else { "Reads address 41414145: " };
        t.fails("text", "no_address", |s| s.starts_with(want) && s.contains(", which is the text \"AAAA") && s.ends_with(", which no address can be") == (t.bits == 64), true);
    });
}

#[test]
fn inside_a_library_function() {
    everywhere(|t| {
        let (_, s) = t.fails("strlen", "measures", |s| s.contains("strlen reads address 10: ") && s.ends_with(" is 10"), true);
        assert!(s.blame > Some(0) && plain(&s.origin).ends_with("called by measures"), "{s:?}");
    });
}

#[test]
fn who_would_take_it() {
    // Only the tables of x64 programs tell without looking at the stack.
    let (_, s) = WIDE_STORY.fails("guarded", "guarded", |s| s.starts_with("Reads address 4: "), true);
    assert_eq!(plain(&s.origin), "guarded may handle it");
    let r = Run::new(&WIDE_STORY.f, "guarded", vec![]);
    let v = r.first();
    // It is on its way there, not yet done.
    let Some(Link::Address(at)) = s.origin[0].link else { panic!() };
    assert_eq!(WIDE_STORY.function(&v, at), "guarded");
    r.session.send(Do::ContinueWithException);
    assert_eq!(r.end(), 77);
}

/// The registers that a caller had are those it has again when the call returns.
#[test]
fn callers_have_the_registers_they_had() {
    everywhere(|t| {
        let r = Run::new(&t.f, "registers", vec![Breakpoint { once: true, ..Breakpoint::at(t.f.at("marker")) }]);
        let v = r.first();
        assert!(matches!(v.status, Status::Stopped(Reason::Breakpoint(_))), "{:?}", v.status);
        let names: [&str; 16] = if t.bits == 64 {
            ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]
        } else {
            ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "", "", "", "", "", "", "", ""]
        };
        let frames = v.frames.clone();
        assert!(names.iter().enumerate().filter(|n| !n.1.is_empty()).all(|(i, n)| frames[0].sure & 1 << i != 0 && Some(frames[0].regs[i]) == v.register(n)), "the innermost has those of the thread");
        let mut told = 0;
        for (n, f) in frames.iter().enumerate().skip(1).take(4) {
            let v = r.next(Do::StepOut);
            assert_eq!(v.ip(), Some(f.ip), "call {n}");
            for i in (0..16).filter(|i| f.sure & 1 << i != 0) {
                assert_eq!(v.register(names[i]), Some(f.regs[i]), "{} bits, {} of call {n}", t.bits, names[i]);
                told += 1;
            }
            // Of these it hands nothing back.
            assert_eq!(f.sure & 0b111, 0);
            let all = if t.bits == 64 { 0xF0F8 } else { 1 << 4 };
            assert_eq!(f.sure & all, all, "{} bits, call {n}: {:b}", t.bits, f.sure);
        }
        println!("{} bits: {told} registers of callers", t.bits);
        r.session.send(Do::Stop);
        r.end();
    });
}

#[test]
fn a_pause_in_windows_names_your_call() {
    everywhere(|t| {
        let r = Run::new(&t.f, "sleep", vec![]);
        r.until("it runs", |v| v.status == Status::Running && v.modules.len() > 2);
        // The main thread has to get there first.
        let s = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            let v = r.next(Do::Pause);
            let s = t.story(&r, &v);
            if s.is_none() {
                r.set(Do::Continue);
            }
            s.map(|s| (v, s))
        });
        let (v, s) = s.expect("it sleeps");
        assert!(s.cause.is_empty() && plain(&s.origin) == "called by waits", "{s:?}");
        assert!(story::theirs(&v, v.ip().unwrap()) && !story::theirs(&v, v.frames[s.blame.unwrap()].ip));
        r.session.send(Do::Stop);
        r.end();
    });
}

// ---- By hand

fn hand(v: View, entries: Vec<Entry>) -> Option<Story> {
    let mut journal = Journal::default();
    let modules: Arc<[Module]> = [Module { name: "game.exe".into(), base: 0x40_0000, size: 0x1000, ..Default::default() }].into();
    journal.push(&hexed::dbg::Batch { entries, modules: modules.clone(), ..Default::default() });
    let v = View { modules, ..v };
    let m = Moment::now(Arc::new(v), Arc::new(()));
    let snap = Buffer::from_vec(vec![]).snapshot();
    let image = Arc::new(Image::live(Arch::X64, 0, None, vec![], vec![]));
    story::tell(&Evidence { know: &Knowledge::default(), image: Some(&image), snap: &snap, slide: 0, moment: Some(&m), modules: &m.view.modules, journal: &journal, recording: None, store: &Store::default() })
}

fn say(s: &Option<Story>) -> (String, String) {
    s.as_ref().map_or(Default::default(), |s| (plain(&s.cause), plain(&s.origin)))
}

#[test]
fn a_watch_shows_what_became_of_the_value() {
    let place = Place::Module("game.exe".into(), 0x100);
    let stop = |write, old, writer| {
        let spec = Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(place.clone()) };
        let v = View { status: Status::Stopped(Reason::Breakpoint(3)), breakpoints: vec![Armed { id: 3, spec, address: Some(0x40_0100), hits: 1, error: String::new() }], ..Default::default() };
        let access = What::Access { write, size: 4, address: 0x40_0100, to: None, base: None, frame: None, old, new: 0x1C2, writer };
        hand(v, vec![Entry::of(0, Spot { module: 0, offset: 0x20 }, access), Entry::of(1, Spot::bare(1), What::Said("x".into()))])
    };
    let of = |s: Option<Story>| say(&s);
    let both = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(of(stop(true, Some(0x1F4), Writer::Known)), both("game.exe+100: 1F4 → 1C2", "by game.exe+20"));
    assert_eq!(of(stop(true, None, Writer::JustBefore)), both("game.exe+100 is now 1C2", "just before game.exe+20"));
    assert_eq!(of(stop(true, Some(1), Writer::Outside)), both("game.exe+100: 1 → 1C2", "by Windows"));
    assert_eq!(of(stop(false, Some(0x1C2), Writer::Known)), both("game.exe+100 was read, it is 1C2", "by game.exe+20"));
    let s = stop(true, Some(1), Writer::Known).unwrap();
    assert_eq!((s.ask, s.origin[1].link.clone()), (Some(Want::Memory(0x40_0100..0x40_0104)), Some(Link::Spot(Spot { module: 0, offset: 0x20 }, None))));
}

#[test]
fn a_pause_says_who_waits_and_who_is_held() {
    let of = |threads: Vec<Thread>| say(&hand(View { status: Status::Stopped(Reason::Pause), thread: 1, threads, ..Default::default() }, vec![]));
    let t = |id, name: &str, waits, held| Thread { id, name: name.into(), waits, held, ..Default::default() };
    assert_eq!(of(vec![t(1, "", None, false), t(2, "", None, false)]).1, "");
    assert_eq!(of(vec![t(1, "", None, false), t(2, "loader", Some(1), false)]).1, "loader waits for thread 1");
    assert_eq!(of(vec![t(1, "", Some(2), false), t(2, "", None, true)]).1, "thread 1 waits for thread 2, which is held");
    assert_eq!(of(vec![t(1, "", Some(2), false), t(2, "loader", Some(1), true)]).1, "thread 1 and loader wait for each other, loader is held");
}

#[test]
fn the_past_and_ordinary_stops_have_no_story() {
    assert_eq!(hand(View { status: Status::Stopped(Reason::Step), ..Default::default() }, vec![]), None);
    assert_eq!(hand(View { status: Status::Running, ..Default::default() }, vec![]), None);
}

/// The pointer was called, but what runs last may have jumped on from there, so no more is claimed.
#[test]
fn a_jump_to_nowhere_is_no_return() {
    everywhere(|t| {
        t.fails("jumps", "main", |s| s == "jumps jumps to address 0", false);
        t.fails("through", "through", |s| s.starts_with("Goes to address 0: ") && s.ends_with(" is 0"), true);
        // On x64 the stack below holds nothing but zeros and saved registers.
        let (blamed, says) = if t.bits == 64 { ("keeps_nothing", "leaves jumps to address 0") } else { ("leaves", "Goes to address 0: ") };
        t.fails("leaves", blamed, |s| s.starts_with(says), t.bits == 32);
    });
}

/// The processor does not even go to such an address on x64, and Windows does not tell which it was.
#[test]
fn a_pointer_overwritten_with_text() {
    everywhere(|t| {
        let at = &"4141414141414141"[..t.bits as usize / 4];
        let text = format!("which is the text \"{}\"", "A".repeat(at.len() / 2));
        let calls = if t.bits == 64 { "Calls" } else { "Goes to" };
        t.fails("odd", "calls", |s| s.starts_with(&format!("{calls} address {at}: ")) && s.ends_with(&text), true);
        let r = Run::new(&t.f, "smashed", vec![]);
        let s = t.story(&r, &r.first()).unwrap();
        assert_eq!(plain(&s.cause), format!("Returns to address {at}, {text}, so the stack was overwritten"));
        assert!(matches!(s.ask, Some(Want::Memory(_))));
        t.fails("minus", "minus_one", |s| s.starts_with(&format!("Reads address {}: ", "F".repeat(at.len()))), true);
    });
}

/// It reaches memory that is there, so Windows has nothing to say about where.
#[test]
fn a_store_that_is_not_aligned() {
    everywhere(|t| {
        t.fails("crooked", "crooked", |s| s.starts_with("Writes address ") && s.contains("010: ") && s.ends_with("10, which has to be a multiple of 32"), true);
    });
}

/// Windows looks a pointer up before it is called, and fails in there. The pointer is what matters.
#[test]
fn a_bad_pointer_under_control_flow_guard() {
    assert!(!GUARDED.is_empty());
    for t in &*GUARDED {
        let zero = |s: &str| s.starts_with("Goes to address 0: ") && s.ends_with(" is 0");
        for how in ["call", "calls", "through"] {
            let blamed = match how {
                "call" => "bad_call",
                // A 32-bit function checks first and jumps after that.
                "through" if t.bits == 32 => "jumps",
                how => how,
            };
            t.fails(how, blamed, zero, true);
        }
        if t.bits == 64 {
            t.fails("jumps", "main", |s| s == "jumps jumps to address 0: rax is 0", true);
        }
        // There is code, so Windows does have something to look the pointer up in.
        t.fails("middle", "calls", |s| s.starts_with("Goes to address ") && s.ends_with(", where Windows knows of no function that starts"), true);
        t.fails("odd", "calls", |s| s.starts_with("Goes to address 41414141") && s.contains("the text"), true);
        t.fails("null", "null_field", |s| s.starts_with("Reads address 4: "), true);
    }
}

#[test]
fn an_exception_that_was_asked_for() {
    everywhere(|t| {
        for (how, what) in [("raise-access", "access violation"), ("raise-divide", "integer division by zero"), ("raise-illegal", "illegal instruction")] {
            t.fails(how, "raises", |s| s == format!("Raises an exception: {what}"), false);
        }
        t.fails("trap", "trap", |s| s == "Stops itself with ud2", false);
    });
}

#[test]
fn an_access_over_the_end_of_a_page() {
    everywhere(|t| {
        // It begins where memory still is.
        t.fails("crosses", "crosses", |s| s.starts_with("Reads address ") && s.contains("000: ") && s.contains("FFE, right behind the memory from "), true);
        t.fails("copies", "copies", |s| s.starts_with("memcpy writes address ") && s.contains("000: ") && s.contains("right behind the memory from "), true);
    });
}

#[test]
fn two_functions_that_call_each_other() {
    everywhere(|t| {
        let r = Run::new(&t.f, "pingpong", vec![]);
        let s = t.story(&r, &r.first()).unwrap();
        assert_eq!(plain(&s.cause), "Runs out of stack: ping and pong call each other");
    });
}

#[test]
fn a_bad_free() {
    everywhere(|t| {
        // The names of exports do not tell where the functions between them are.
        let who = if t.bits == 64 { "RtlFreeHeap" } else { "HeapFree" };
        t.fails("badfree", "frees", |s| s.starts_with(&format!("{who} reads address 1234566F: ")), true);
        let r = Run::new(&t.f, "twice", vec![]);
        let v = r.first();
        assert_eq!(v.status, Status::Stopped(Reason::Trap));
        let s = t.story(&r, &v).unwrap();
        assert_eq!((plain(&s.cause).as_str(), plain(&s.origin).as_str()), ("Windows found a bad free: the block is damaged or not in use", "called by frees"));
    });
}

/// Nobody can change what is inside of the C runtime.
#[test]
fn the_inside_of_the_runtime_is_passed_over() {
    everywhere(|t| {
        t.fails("refuses", "refuses", |s| s == "Gave a library function an argument that it refuses", false);
        t.fails("noexcept", "no_throw", |s| s.starts_with("Ends itself, for an exception was thrown"), false);
        t.fails("prints", "prints", |s| s.starts_with("strnlen reads address 8: "), true);
    });
}

/// What "Stop at exceptions in" asks. The instruction is in Windows for all that code throws itself,
/// and nowhere for a call to nothing.
#[test]
fn whose_exception_it_is() {
    everywhere(|t| {
        let ours = |name: &str| Ask::parse(&format!("module(caller) == \"{name}\""), t.bits).unwrap();
        for how in ["null", "call", "throw", "raise-divide", "strlen", "badfree"] {
            let r = Run::new(&t.f, how, vec![]);
            let m = Moment::now(r.first(), r.session.memory());
            assert_eq!((ours(&t.f.name).holds(&m), ours("ntdll.dll").holds(&m)), (Ok(true), Ok(false)), "{how}");
        }
        // The engine says the same while the program is held.
        let raise = |name: &str| Breakpoint { condition: format!("module(caller) == \"{name}\""), ..Breakpoint::at(Place::Export("kernelbase.dll".into(), "RaiseException".into())) };
        let r = Run::new(&t.f, "raise-divide", vec![raise("ntdll.dll"), raise(&t.f.name)]);
        let v = r.first();
        let Status::Stopped(Reason::Breakpoint(id)) = v.status else { panic!("{:?}", v.status) };
        assert!(v.breakpoints.iter().any(|b| b.id == id && b.spec.condition.contains(&t.f.name)), "{:?}", v.breakpoints);
    });
}

/// Illegal can mean two things, of which only one says that the program went astray.
#[test]
fn an_instruction_that_is_not_there() {
    struct Code(&'static [u8]);
    impl hexed::dbg::Memory for Code {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let from = va.checked_sub(0x40_0100).map_or(&[][..], |at| self.0.get(at as usize..).unwrap_or_default());
            let n = from.len().min(out.len());
            out[..n].copy_from_slice(&from[..n]);
            n
        }
    }
    let of = |code: &'static [u8]| {
        let status = Status::Stopped(Reason::Exception { code: 0xC000_001D, name: "Illegal instruction".into(), detail: "at game.exe+100".into(), first_chance: true });
        let rip = Register { name: "rip", group: Group::General, value: 0x40_0100, size: 8, changed: false };
        let modules: Arc<[Module]> = [Module { name: "game.exe".into(), base: 0x40_0000, size: 0x1000, ..Default::default() }].into();
        let m = Moment::now(Arc::new(View { status, registers: vec![rip], modules, ..Default::default() }), Arc::new(Code(code)));
        let snap = Buffer::from_vec(vec![]).snapshot();
        say(&story::tell(&Evidence { know: &Knowledge::default(), image: None, snap: &snap, slide: 0, moment: Some(&m), modules: &m.view.modules, journal: &Journal::default(), recording: None, store: &Store::default() })).0
    };
    // vaddps zmm0, zmm0, zmm0, and what is no instruction in 64-bit code.
    assert_eq!(of(&[0x62, 0xF1, 0x7C, 0x48, 0x58, 0xC0]), "Uses vaddps, an instruction that this processor does not have");
    assert_eq!(of(&[0x06, 0x90, 0x90]), "Runs into bytes that are no instruction");
}

#[test]
fn the_blocks_of_thread_and_process_have_names() {
    everywhere(|t| {
        let r = Run::new(&t.f, "null", vec![]);
        let v = r.first();
        let m = Moment::now(v.clone(), r.session.memory());
        let bits = t.bits;
        let ask = |text: &str| Ask::parse(text, bits).unwrap().value(&m).unwrap();
        let Value::Number { v: image, .. } = ask(&format!("[peb+{:X}]", bits / 4)) else { panic!() };
        assert_eq!(image, v.modules[0].base as u128, "the block of the process knows where its program is");
        assert_eq!(ask(&format!("[teb+{:X}]", bits * 3 / 2)), ask("peb"));
        assert_eq!(v.main().map(|m| m.base), Some(v.modules[0].base));
    });
}
