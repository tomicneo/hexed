//! Packed and guarded programs, and new ways to start: small programs from `fixtures/`, never
//! anything else.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::{
    core::{buffer::{Buffer, Snapshot}, jobs::Token},
    dbg::{Breakpoint, Command as Do, Entry, FirstStop, Launch, Learn, Module, Patch, Place, Reason, Status, Trigger, View, What, Writer},
    re::{
        image::{self, Arch},
        version::{Differences, compare},
    },
    ui::{
        App,
        commands::Cmd,
        debug::{self, Debugger, StandIn},
        doc::Action,
        settings::Settings,
        theme,
        unpack::rebuilt,
    },
};
use eframe::egui::{Key, Vec2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
    time::{Duration, Instant},
};

type Built = LazyLock<[Option<Fixture>; 2]>;
fn widths(what: &str) -> [Option<Fixture>; 2] {
    let wide = build(what, 64).expect("the x64 compiler");
    let narrow = build(what, 32);
    if narrow.is_none() {
        eprintln!("NOT TESTED: {what} for 32 bits, because there is no x86 compiler");
    }
    [Some(wide), narrow]
}
static PACKED: Built = LazyLock::new(|| widths("packed"));
static GUARDED: Built = LazyLock::new(|| widths("guarded"));
static WATCHED: LazyLock<Fixture> = LazyLock::new(|| build("watched", 64).expect("the x64 compiler"));

fn at_entry(f: &Fixture, arguments: &str) -> Launch {
    Launch { first_stop: FirstStop::Entry, ..launch(f, arguments) }
}

fn on_disk(path: &Path) -> (Snapshot, image::Image) {
    let snap = Snapshot::from_vec(std::fs::read(path).unwrap());
    let image = image::parse(&snap.all()).unwrap();
    (snap, image)
}

/// Whether an entry is about an instruction of this function.
fn inside(e: &Entry, r: &Run, f: &Fixture, function: &str) -> bool {
    let start = f.exports[function];
    e.at.module(&r.journal().modules).is_some_and(|m| m.name == f.name) && (start..start + 0x300).contains(&e.at.offset) && f.exports.values().all(|x| *x <= start || *x > e.at.offset)
}

// ---- new code

const PLACES: [&str; 5] = ["memory", "writable", "near", "far", "empty"];

#[test]
fn stops_at_the_first_new_instruction() {
    for f in PACKED.iter().flatten() {
        for place in PLACES {
            let r = Run::start(at_entry(f, place), vec![]);
            r.first();
            let v = r.next(Do::RunToNew);
            assert_eq!(v.status, Status::Stopped(Reason::NewCode), "{} {place}: {:#?}", f.name, r.log());
            let ip = v.ip().unwrap();
            // mov eax,42
            assert_eq!(r.read::<6>(ip), [0xB8, 42, 0, 0, 0, 0xC3], "{} {place}", f.name);
            let want = match place {
                "near" => Some(f.at("secret")),
                "far" => Some(f.at("distant")),
                "empty" => Some(f.plus("empty", 0x800)),
                _ => None,
            };
            assert_eq!(want.map(|p| address(&v, &p)), v.module_at(ip).map(|_| ip), "{} {place}", f.name);
            assert_eq!(r.journal().rows().filter(|e| e.what == What::Stopped(Reason::NewCode)).count(), 1);
            assert_eq!(r.finish(), 42, "{} {place}", f.name);
        }
    }
}

/// What is there already does not count, however often it was written over with the same.
#[test]
fn old_code_is_let_through() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "nothing"), vec![]);
        r.first();
        r.session.send(Do::RunToNew);
        assert_eq!(r.end(), 42, "{}: {:#?}", f.name, r.log());

        let r = Run::start(at_entry(f, "swaps"), vec![]);
        r.first();
        let v = r.next(Do::RunToNew);
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::NewCode), Some(address(&v, &f.at("empty")))));
        r.session.send(Do::RunToNew);
        assert_eq!(r.end(), 42, "{}: {:#?}", f.name, r.log());
        assert!(r.log().iter().any(|l| l.contains("keeps changing its own page")), "{:#?}", r.log());
    }
}

/// Runs to new code until the end, and returns the addresses it has stopped at. Everything ends with 42.
fn all_new(r: &Run) -> Vec<u64> {
    let mut at = vec![];
    loop {
        let v = r.next(Do::RunToNew);
        match v.status {
            Status::Stopped(Reason::NewCode) => at.push(v.ip().unwrap()),
            ref s => {
                assert_eq!(*s, Status::Exited(42), "{at:X?} {:#?}", r.log());
                return at;
            }
        }
    }
}

/// The code of an instruction lies in two pages, both of which are new in another part.
#[test]
fn new_code_after_an_instruction_in_two_pages() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "straddle"), vec![]);
        let v = r.first();
        assert_eq!(all_new(&r), [address(&v, &f.plus("old", 0x100))], "{}", f.name);
    }
}

/// A page that takes too long does not cost another one that has hardly run.
#[test]
fn long_loops_beside_new_code() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "late"), vec![]);
        let v = r.first();
        assert_eq!(all_new(&r), [address(&v, &f.plus("old", 0x3001))], "{}: {:#?}", f.name, r.log());
        let given_up: Vec<_> = r.log().into_iter().filter(|l| l.contains("any more")).collect();
        assert!(matches!(&given_up[..], [one] if one.contains("ran for long in a page that is only new in part")), "{given_up:#?}");
    }
}

/// Code that the user was at is not new when the program comes back to it.
#[test]
fn each_layer_is_new_once() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "layers"), vec![]);
        r.first();
        assert_eq!(all_new(&r).len(), 2, "{}", f.name);
    }
}

#[test]
fn new_code_through_a_second_view() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "views"), vec![]);
        r.first();
        let at = all_new(&r);
        assert!(matches!(at[..], [a, b] if b == a + 0x1000), "{}: {at:X?} {:#?}", f.name, r.log());
        assert!(r.log().iter().any(|l| l.contains("can have a second view")), "{:#?}", r.log());
    }
}

/// While hexed looks for new code, the program finds its own protection.
#[test]
fn the_search_is_not_noticed() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "asks"), vec![]);
        r.first();
        assert!(all_new(&r).is_empty(), "{}", f.name);
    }
}

/// `WriteProcessMemory` works during a search, into code that has run and into code that cannot be written.
#[test]
fn windows_writes_code_during_the_search() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "windows"), vec![]);
        r.first();
        assert_eq!(r.next(Do::Continue).status, Status::Exited(42), "{} without a search", f.name);
        let r = Run::start(at_entry(f, "windows"), vec![]);
        let v = r.first();
        assert_eq!(all_new(&r), [("empty", 0), ("old", 0x3001)].map(|(n, by)| address(&v, &f.plus(n, by))), "{}", f.name);
    }
}

/// With a cost for each page that grew with the size, this took minutes.
#[test]
fn a_large_piece_of_memory_is_searched() {
    let f = PACKED[0].as_ref().unwrap();
    let r = Run::start(at_entry(f, "large"), vec![Breakpoint::at(f.at("marker"))]);
    r.first();
    r.next(Do::Continue);
    let v = r.next(Do::Continue);
    let start = Instant::now();
    assert_eq!((hit(&v), all_new(&r).len()), (Some(1), 1));
    println!("256 MB searched in {:?}", start.elapsed());
}

/// Any other stop ends the search, and the pages are as the program made them.
#[test]
fn another_stop_ends_the_search() {
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "near"), vec![Breakpoint::at(f.at("unpack"))]);
        r.first();
        assert_eq!(hit(&r.next(Do::RunToNew)), Some(1));
        assert_eq!(r.finish(), 42, "{}", f.name);
        let r = Run::start(at_entry(f, "memory"), vec![]);
        r.first();
        r.next(Do::RunToNew);
        // And once more, from inside of new memory.
        r.session.send(Do::RunToNew);
        assert_eq!(r.end(), 42, "{}", f.name);
    }
}

#[test]
fn refused_without_data_execution_prevention() {
    let Some(f) = &PACKED[1] else { return };
    let mut b = std::fs::read(&f.path).unwrap();
    let optional = u32::from_le_bytes(b[0x3C..0x40].try_into().unwrap()) as usize + 24;
    b[optional + 71] &= !1;
    let own = Fixture { path: f.path.with_file_name(format!("lax-{}.exe", std::process::id())), name: String::new(), exports: Default::default() };
    std::fs::write(&own.path, b).unwrap();
    let r = Run::start(at_entry(&own, "near"), vec![]);
    let stop = r.first().stop;
    let v = r.set(Do::RunToNew);
    assert_eq!(v.stop, stop);
    let log = r.log();
    assert_eq!(r.finish(), 42);
    drop(r);
    // Windows lets go of a program's file a little after its end.
    for _ in 0..200 {
        if std::fs::remove_file(&own.path).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(log.iter().any(|l| l.contains("Data Execution Prevention")), "{log:#?}");
}

/// Watching what runs changes nothing about it, also when it writes its own code.
#[test]
fn learning_leaves_a_packed_program_alone() {
    for f in PACKED.iter().flatten() {
        for place in PLACES {
            for new in [false, true] {
                let r = Run::start(at_entry(f, place), vec![]);
                r.first();
                let starts = ["marker", "unpack", "secret", "given", "again_and_again"].map(|n| f.at(n)).to_vec();
                r.session.send(Do::Learn(Learn { on: true, round: 1, calls: starts.clone(), starts, ..Default::default() }));
                if new {
                    assert_eq!(r.next(Do::RunToNew).status, Status::Stopped(Reason::NewCode), "{} {place}", f.name);
                }
                assert_eq!(r.finish(), 42, "{} {place}: {:#?}", f.name, r.log());
            }
        }
    }
}

// ---- a module against its file, and as one

fn difference(r: &Run, v: &View) -> Differences {
    module_difference(r, &v.modules[0])
}

fn module_difference(r: &Run, m: &Module) -> Differences {
    let (snap, image) = on_disk(&m.path);
    let memory = r.session.memory();
    compare(&snap, &image, &|va, out| memory.read(va, out), m.base, &[], &Token::default())
}

#[test]
fn a_module_differs_only_where_it_was_changed() {
    for f in PACKED.iter().chain(GUARDED.iter()).flatten() {
        let r = Run::start(at_entry(f, "near"), vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        assert_eq!(difference(&r, &v), Differences::default(), "{} at its entry point", f.name);
        let v = r.next(Do::Continue);
        assert_eq!(difference(&r, &v), Differences::default(), "{} once it runs", f.name);
    }
    for f in PACKED.iter().flatten() {
        let r = Run::start(at_entry(f, "near"), vec![]);
        r.first();
        let v = r.next(Do::RunToNew);
        let (d, at) = (difference(&r, &v), f.exports["secret"] as u32);
        assert!(d.code && d.yours.is_empty() && d.theirs.iter().all(|x| x.start >= at && x.end <= at + 6) && d.theirs_at(at + 5), "{}: {at:X} {d:X?}", f.name);
    }
}

/// What Windows itself fills in when it loads its libraries is no hook.
#[test]
fn libraries_of_windows_are_unchanged() {
    for f in PACKED.iter().flatten() {
        let r = Run::new(f, "nothing", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        assert!(v.modules.len() > 3, "{}", v.modules.len());
        for m in &v.modules[1..] {
            assert_eq!(module_difference(&r, m), Differences::default(), "{} in {}", m.path.display(), f.name);
        }
        // A hook is.
        let kernel = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case("kernelbase.dll")).unwrap();
        let at = exports(&kernel.path)["Beep"];
        r.set(Do::Write(kernel.base + at, vec![0xE9, 1, 2, 3, 4]));
        let d = module_difference(&r, kernel);
        assert!(d.code && d.theirs.len() == 1 && d.theirs_at(at as u32), "{d:X?}");
        r.session.send(Do::Stop);
    }
}

fn imports(b: &[u8]) -> Vec<(String, String, usize)> {
    let pe = goblin::pe::PE::parse(b).unwrap();
    let mut v: Vec<_> = pe.imports.iter().map(|i| (i.dll.to_ascii_lowercase(), i.name.to_string(), i.offset)).collect();
    v.sort();
    v
}

#[test]
fn unpacked_programs_open_as_files() {
    for (f, arch) in PACKED.iter().zip([Arch::X64, Arch::X86]).filter_map(|(f, a)| Some((f.as_ref()?, a))) {
        for place in ["near", "far", "empty"] {
            let r = Run::start(at_entry(f, place), vec![]);
            r.first();
            let v = r.next(Do::RunToNew);
            let m = &v.modules[0];
            let entry = (v.ip().unwrap() - m.base) as u32;
            let b = rebuilt(&r.session.memory(), &v.modules, m, arch, Some(entry), &Token::default()).unwrap();
            let pe = goblin::pe::PE::parse(&b).unwrap();
            assert_eq!((pe.entry, pe.image_base), (entry, m.base), "{} {place}", f.name);
            assert_eq!(b[entry as usize..][..6], [0xB8, 42, 0, 0, 0, 0xC3]);
            let file = std::fs::read(&f.path).unwrap();
            assert_eq!(imports(&b), imports(&file), "{} {place}", f.name);
            assert!(imports(&b).len() > 20);
            // Pointers to its own exports are no imports.
            let (table, size) = (f.exports["handlers"] as usize, 3 * arch.ptr_size() as usize);
            assert_eq!(b[table..table + size], r.read::<24>(m.base + table as u64)[..size]);
            // Everything that was seen still belongs to it.
            assert_eq!(image::parse(&b).unwrap().build, image::parse(&file).unwrap().build);

            // The same when nothing in the headers tells about the imports, as after most packers.
            struct Bare(hexed::dbg::SharedMemory, std::ops::Range<u64>);
            impl hexed::dbg::Memory for Bare {
                fn read(&self, va: u64, out: &mut [u8]) -> usize {
                    let n = self.0.read(va, out);
                    let there = self.1.start.max(va)..self.1.end.min(va + out.len() as u64);
                    there.for_each(|a| out[(a - va) as usize] = 0);
                    n
                }
            }
            let nt = u32::from_le_bytes(file[0x3C..0x40].try_into().unwrap()) as u64;
            let directory = m.base + nt + 24 + if arch == Arch::X64 { 112 } else { 96 } + 8;
            let bare: hexed::dbg::SharedMemory = std::sync::Arc::new(Bare(r.session.memory(), directory..directory + 8));
            let b = rebuilt(&bare, &v.modules, m, arch, Some(entry), &Token::default()).unwrap();
            assert_eq!(b[table..table + size], r.read::<24>(m.base + table as u64)[..size]);
            // Several names can mean one function, so what counts is that each pointer has one that leads there.
            let slots = |b: &[u8]| imports(b).into_iter().map(|i| i.2).collect::<Vec<_>>();
            let mut want = slots(&file);
            let mut got = slots(&b);
            want.sort();
            got.sort();
            assert_eq!(got, want, "{} {place}", f.name);
            let same = imports(&file).iter().filter(|i| imports(&b).iter().any(|x| (&x.1, x.2) == (&i.1, i.2))).count();
            assert!(same * 10 >= want.len() * 9, "{same} of {}", want.len());
            r.session.send(Do::Stop);
        }
    }
}

// ---- checks for a debugger

#[test]
fn checks_are_answered_and_found() {
    for f in GUARDED.iter().flatten() {
        let alone = Command::new(&f.path).status().unwrap();
        assert_eq!(alone.code(), Some(77), "{} without a debugger", f.name);
        let r = Run::new(f, "asks", vec![]);
        let v = r.first();
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { code: 0xC000_0008, .. })), "{:?}", v.status);
        r.session.send(Do::ContinueWithException);
        let seen = r.end();
        assert_eq!(seen, 256 + 0b100_1111, "{}: every check works", f.name);

        let r = Run::start(Launch { hide: true, ..launch(f, "") }, vec![counted(Breakpoint::at(f.at("marker")))]);
        let v = r.until("the end", |v| !v.alive());
        assert_eq!(v.status, Status::Exited(77), "{}: {:#?}", f.name, r.log());
        assert_eq!(v.breakpoints[0].hits, 2, "hexed sees the threads that hide");
        let answers: Vec<Entry> = r.journal().rows().filter(|e| matches!(e.what, What::Answered(_))).cloned().collect();
        for check in ["by_port", "by_object", "by_flags", "by_hiding", "by_kernel", "by_closing", "by_birth"] {
            assert!(answers.iter().any(|e| inside(e, &r, f, check)), "{} {check}: {answers:#X?}", f.name);
        }
    }
}

/// Windows asks the same question when nobody handles an exception, and must hear the truth.
#[test]
fn a_crash_is_still_seen_with_hiding() {
    for f in GUARDED.iter().flatten() {
        let r = Run::start(Launch { hide: true, ..launch(f, "fault") }, vec![]);
        let v = r.first();
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { code: 0xC000_0005, .. })), "{} {:?}", f.name, v.status);
        let v = r.next(Do::ContinueWithException);
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { first_chance: false, .. })), "{} {:?}", f.name, v.status);
    }
}

// ---- ranges

/// The table from its second page on.
fn range(write: bool, len: u32) -> Breakpoint {
    Breakpoint { trigger: Trigger::Touch { write, len }, ..Breakpoint::at(WATCHED.plus("table", 0x1000)) }
}

/// Only counted.
fn counted(b: Breakpoint) -> Breakpoint {
    Breakpoint { condition: "hits == 0".into(), ..b }
}

fn accesses(r: &Run) -> Vec<Entry> {
    r.journal().rows().filter(|e| matches!(e.what, What::Access { .. })).cloned().collect()
}

#[test]
fn a_range_is_watched() {
    let f = &*WATCHED;
    let r = Run::new(f, "once", vec![range(true, 64)]);
    let v = r.first();
    assert_eq!(hit(&v), Some(1), "{:?} {:#?}", v.status, r.log());
    let all = accesses(&r);
    let table = address(&v, &f.plus("table", 0x1000));
    assert!(matches!(all[..], [Entry { what: What::Access { write: true, address, new, writer: Writer::Known, .. }, .. }] if address == table && new as u32 == 5), "{all:?}");
    assert!(inside(&all[0], &r, f, "write_table"));
    // It stops after the instruction, as a debug register does.
    assert_eq!(r.read::<4>(table), 5u32.to_le_bytes());
    assert_eq!(r.finish(), 42);

    let r = Run::new(f, "once", vec![counted(range(false, 64))]);
    let v = r.until("the end", |v| !v.alive());
    assert_eq!((&v.status, v.breakpoints[0].hits), (&Status::Exited(42), 2), "{:#?}", r.log());
    // Reading does not count here.
    let r = Run::new(f, "once", vec![counted(range(true, 64))]);
    let v = r.until("the end", |v| !v.alive());
    assert_eq!((&v.status, v.breakpoints[0].hits), (&Status::Exited(42), 1), "{:#?}", r.log());
}

#[test]
fn no_access_is_lost_with_four_threads() {
    for _ in 0..3 {
        let r = Run::new(&WATCHED, "threads", vec![counted(range(true, 0x100))]);
        let v = r.until("the end", |v| !v.alive());
        assert_eq!((&v.status, v.breakpoints[0].hits), (&Status::Exited(42), 1200));
    }
}

#[test]
fn stepping_onto_a_watched_page() {
    let f = &*WATCHED;
    for over in [false, true] {
        let r = Run::new(f, "once", vec![range(true, 64), Breakpoint::at(f.at("write_table"))]);
        r.until("the function", |v| hit(v) == Some(2));
        let mut met = 0;
        for _ in 0..12 {
            let v = r.next(if over { Do::StepOver } else { Do::StepInto });
            assert!(matches!(v.status, Status::Stopped(Reason::Step | Reason::Breakpoint(1))), "{:?}", v.status);
            met += (hit(&v) == Some(1)) as u32;
            if v.breakpoints[0].hits == 1 {
                break;
            }
        }
        assert_eq!((met, accesses(&r).len()), (1, 1), "{:#?}", r.log());
        r.session.send(Do::RemoveBreakpoint(2));
        assert_eq!(r.finish(), 42);
    }
}

#[test]
fn long_instructions_and_new_protection() {
    let f = &*WATCHED;
    // Only the middle of what is copied.
    let point = Breakpoint { place: f.plus("table", 0x1800), ..range(true, 0x40) };
    let r = Run::new(f, "copy", vec![point]);
    let v = r.first();
    assert_eq!(hit(&v), Some(1), "{:?} {:#?}", v.status, r.log());
    assert!(inside(&accesses(&r)[0], &r, f, "copy_table"));
    r.session.send(Do::RemoveBreakpoint(1));
    assert_eq!(r.finish(), 42);
    for what in ["protect", "copy", "threads"] {
        let mut whole = counted(range(false, 0x3000));
        whole.place = f.at("table");
        let r = Run::new(f, what, vec![whole]);
        assert_eq!(r.end(), 42, "{what} {:#?}", r.log());
    }
}

#[test]
fn windows_reads_into_a_watched_range() {
    let f = &*WATCHED;
    for what in ["file", "overlapped", "socket"] {
        let r = Run::new(f, what, vec![range(true, 0x40)]);
        let v = r.first();
        assert_eq!(hit(&v), Some(1), "{what}: {:?} {:#?}", v.status, r.log());
        let all = accesses(&r);
        assert!(matches!(all[..], [Entry { what: What::Access { write: true, writer: Writer::Outside, new, .. }, .. }] if matches!(new as u32, 7 | 9)), "{what}: {all:?}");
        assert_eq!(all[0].at.module(&v.modules).map(|m| &m.name), Some(&f.name), "{what}: the program's own call, not one inside of Windows");
        assert_eq!(r.finish(), 42, "{what} {:#?}", r.log());
    }
}

#[test]
fn what_cannot_be_watched_says_so() {
    let f = &*WATCHED;
    let trouble = |v: &View| v.breakpoints.last().unwrap().error.clone();
    // Next to data in constant use.
    let point = Breakpoint { place: f.plus("table", 0x100), ..range(true, 0x40) };
    let r = Run::new(f, "busy", vec![Breakpoint::at(f.at("marker")), point]);
    r.first();
    let v = r.next(Do::Continue);
    assert!(trouble(&v).contains("too busy"), "{:?} {:#?}", v.breakpoints, r.log());
    assert!(r.log().iter().any(|l| l.contains("Nothing watches")), "{:#?}", r.log());
    assert_eq!(r.finish(), 42);

    let r = Run::new(f, "stack", vec![Breakpoint::at(f.at("marker"))]);
    r.first();
    r.next(Do::Continue);
    let sp = r.session.view().register("rsp").unwrap();
    let v = r.set(Do::AddBreakpoint(Breakpoint { place: Place::Address(sp), ..range(true, 0x40) }));
    let v = if v.breakpoints.len() == 2 && !trouble(&v).is_empty() { v } else { r.until("the refusal", |v| v.breakpoints.len() == 2 && !trouble(v).is_empty()) };
    assert!(trouble(&v).contains("stack"), "{}", trouble(&v));
    assert_eq!(r.finish(), 42);

    if let Some(f) = &PACKED[1] {
        let r = Run::new(f, "nothing", vec![Breakpoint::at(f.at("marker")), Breakpoint { place: f.at("early"), ..range(true, 0x40) }]);
        let v = r.first();
        assert!(trouble(&v).contains("64-bit"), "{}", trouble(&v));
        assert_eq!(r.finish(), 42);
    }
}

/// A program that is let go has its pages back.
#[test]
fn letting_go_of_a_watched_program() {
    let f = &*WATCHED;
    let r = Run::new(f, "threads", vec![counted(range(false, 0x100)), Breakpoint::at(f.at("marker"))]);
    let v = r.first();
    let h = open(v.pid);
    r.session.send(Do::Detach);
    assert_eq!(exit_code(h), 42);
}

// ---- starting

#[test]
fn stops_at_a_tls_callback() {
    for (f, size) in PACKED.iter().zip([8, 4]).filter_map(|(f, s)| Some((f.as_ref()?, s))) {
        let r = Run::start(Launch { first_stop: FirstStop::Code, ..launch(f, "nothing") }, vec![]);
        let v = r.first();
        assert_eq!(v.status, Status::Stopped(Reason::Ready));
        let mut b = r.read::<8>(address(&v, &f.at("callback")));
        b[size..].fill(0);
        assert_eq!(v.ip(), Some(u64::from_le_bytes(b)), "{}", f.name);
        assert_eq!(r.read::<4>(address(&v, &f.at("early"))), [0; 4]);
        assert_eq!(r.finish(), 42, "it stops once: {:#?}", r.log());
    }
    // Without one the entry point is the first code.
    let r = Run::start(Launch { first_stop: FirstStop::Code, ..launch(&WATCHED, "once") }, vec![]);
    let v = r.first();
    let entry = on_disk(&WATCHED.path).1;
    assert_eq!(v.ip(), Some(v.modules[0].base + entry.entry.unwrap() - entry.base));
    assert_eq!(r.finish(), 42);
}

/// The library, and a program in the place of `rundll32`.
fn plugin(bits: u32) -> Option<(PathBuf, PathBuf)> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin.cpp");
    let hash = crc32fast::hash(&std::fs::read(&source).unwrap());
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("plugin-{hash:08x}-{bits}"));
    let _turn = (!dir.exists()).then(common::turn);
    if !dir.exists() {
        let work = dir.with_extension(std::process::id().to_string());
        std::fs::create_dir_all(&work).unwrap();
        for arguments in [&["/LD", "/Fe:plugin.dll"][..], &["/DHOST", "/Fe:rundll32.exe"]] {
            let mut cl = cc::windows_registry::find(if bits == 64 { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" }, "cl.exe")?;
            use std::os::windows::process::CommandExt;
            let out = cl.current_dir(&work).args(["/nologo", "/O2", "/GS-", "/MT"]).args(arguments).arg(&source).creation_flags(0x0800_0000).output().ok()?;
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        }
        common::into_place(&work, &dir);
    }
    Some((dir.join("rundll32.exe"), dir.join("plugin.dll")))
}

#[test]
fn a_library_starts_at_its_export() {
    for (bits, size) in [(64, 8), (32, 4)] {
        let Some((program, dll)) = plugin(bits) else { continue };
        let names = exports(&dll);
        let bytes = std::fs::read(&dll).unwrap();
        let pe = goblin::pe::PE::parse(&bytes).unwrap();
        let table = pe.export_data.as_ref().unwrap();
        let i = table.export_name_pointer_table.iter().position(|n| bytes[pe_offset(&pe, *n)..].starts_with(b"Start\0")).unwrap();
        let number = table.export_ordinal_table[i] as u32 + table.export_directory_table.ordinal_base;
        for export in ["Start".to_string(), format!("#{number}")] {
            let l = |first_stop| Launch { program: program.clone(), arguments: format!("\"{}\",{export} 40", dll.display()), first_stop, windowless: true, ..Default::default() };
            let r = Run::start(l(FirstStop::Entry), vec![]);
            let v = r.first();
            let m = v.modules.iter().find(|m| m.name == "plugin.dll").expect("it is loaded");
            assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Ready), Some(m.base + names["Start"])), "{bits} {export}: {:#?}", r.log());
            assert_eq!(r.read::<4>(m.base + names["early"]), [2, 0, 0, 0]);
            assert_eq!(r.finish(), 42);

            let r = Run::start(l(FirstStop::Code), vec![]);
            let v = r.first();
            let m = v.modules.iter().find(|m| m.name == "plugin.dll").expect("it is loaded");
            let mut b = r.read::<8>(m.base + names["callback"]);
            b[size..].fill(0);
            assert_eq!(v.ip(), Some(u64::from_le_bytes(b)), "{bits}");
            assert_eq!(r.read::<4>(m.base + names["early"]), [0; 4]);
            assert_eq!(r.finish(), 42, "it stops once");

            assert_eq!(Run::start(l(FirstStop::Never), vec![]).end(), 42);
        }
    }
}

fn pe_offset(pe: &goblin::pe::PE, rva: u32) -> usize {
    let s = pe.sections.iter().find(|s| rva.wrapping_sub(s.virtual_address) < s.virtual_size).unwrap();
    (rva - s.virtual_address + s.pointer_to_raw_data) as usize
}

#[test]
fn starts_with_changes_that_are_not_saved() {
    for f in PACKED.iter().flatten() {
        let (snap, image) = on_disk(&f.path);
        let file = |name: &str, len: usize| {
            let at = image.va_to_offset(image.base + f.exports[name]).unwrap();
            snap.slice(at..at + len as u64).to_vec()
        };
        // A number behind an address, which the loader has changed in 32-bit programs.
        let old = file("given", 12);
        let mut new = old.clone();
        *new.iter_mut().find(|b| **b == 93).expect("the number") = 41;
        let run = |what: &str, patches: Vec<Patch>| {
            let r = Run::start(Launch { patches, ..launch(f, what) }, vec![]);
            (r.end(), r.log())
        };
        let patch = |name: &str, old: &[u8], new: &[u8]| Patch { place: f.at(name), old: old.into(), new: new.into() };
        let (code, log) = run("given", vec![patch("given", &old, &new)]);
        assert_eq!(code, 42, "{}: {log:#?}", f.name);

        // A pointer, written the way the file has it.
        let size = image.arch.ptr_size() as usize;
        let to = (image.base + f.exports["given"]).to_le_bytes();
        let (code, log) = run("chosen", vec![patch("chosen", &file("chosen", size), &to[..size])]);
        assert_eq!(code, 94, "{}: {log:#?}", f.name);

        // Not where something else is.
        let (code, log) = run("given", vec![patch("given", &new, &old)]);
        assert_eq!(code, 94, "{}", f.name);
        assert!(log.iter().any(|l| l.contains("was left out")), "{log:#?}");

        // What was changed at the start is not the program's own doing.
        let r = Run::start(Launch { patches: vec![patch("given", &old, &new)], ..at_entry(f, "given") }, vec![]);
        r.first();
        r.session.send(Do::RunToNew);
        assert_eq!(r.end(), 42, "{}: {:#?}", f.name, r.log());
    }
}

// ---- in the app

fn shot<T>(h: &mut Harness<'_, T>, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/unpack-{name}.png")).unwrap();
}

/// The app, looking at a program that has just got to its new code.
struct Shown {
    h: Harness<'static, App>,
    run: Run,
    view: std::sync::Arc<View>,
}

impl Shown {
    fn new(f: &Fixture, place: &str) -> Self {
        Self::of(f, at_entry(f, place))
    }

    fn of(f: &Fixture, l: Launch) -> Self {
        let run = Run::start(l, vec![]);
        run.first();
        let view = run.next(Do::RunToNew);
        assert_eq!(view.status, Status::Stopped(Reason::NewCode));
        let mut h = Harness::builder().with_size(vec2(1500.0, 900.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        h.state_mut().debug.state.stand_in = Some(StandIn { batch: run.session.take(), ..StandIn::new(view.clone(), Some(run.session.memory())) });
        let mut s = Self { h, run, view };
        s.settle();
        s
    }

    fn settle(&mut self) {
        // What was opened by the first is looked into by the second.
        for _ in 0..2 {
            self.h.run_steps(20);
            let start = Instant::now();
            while self.h.state().busy() || self.h.state().debug.unpack.opening.is_some() {
                assert!(start.elapsed() < LIMIT, "background work never finished");
                std::thread::sleep(Duration::from_millis(2));
                self.h.step();
            }
        }
        self.h.run_steps(20);
    }

    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.settle();
    }

    /// One step later.
    fn step(&mut self) {
        let next = self.run.next(Do::StepInto);
        self.h.state_mut().debug.state.stand_in = Some(StandIn::new(next, Some(self.run.session.memory())));
        self.settle();
    }

    /// Compare in both tabs, and return how many differences are the program's.
    fn compared(&mut self) -> [usize; 2] {
        [1, 0].map(|tab| {
            self.act(Action::Activate(tab));
            self.act(Action::Run(Cmd::CompareModule));
            self.h.state().doc().unwrap().differs.len()
        })
    }

    fn says(&self, text: &str) -> bool {
        self.h.state().messages().iter().any(|m| m.contains(text))
    }
}

#[test]
fn an_unpacked_module_becomes_a_tab_with_all_that_was_said_about_it() {
    for f in PACKED.iter().flatten() {
        let mut s = Shown::new(f, "far");
        let (ip, base) = (s.view.ip().unwrap(), s.view.modules[0].base);
        assert!(s.h.state().doc().unwrap().live.is_some(), "it shows memory");
        s.act(Action::Rename(ip, "the_real_start".into()));
        let at = s.h.state().doc().unwrap().view.cursor;
        s.act(Action::Note(at, "unpacked by a loop".into()));
        s.act(Action::SetSlot { function: ip, at: -8, name: "key".into(), ty: "int".into() });
        s.act(Action::Run(Cmd::ModuleAsFile));
        let d = s.h.state().doc().unwrap();
        assert_eq!((d.name.as_str(), d.live.is_none(), d.buffer.path.is_none()), (&*format!("{} from memory", f.name), true, true), "{:?}", s.h.state().messages());
        let image = d.image.as_ref().expect("a program");
        assert_eq!((image.base, image.entry), (base, Some(ip)));
        assert_eq!(image.name_at(ip), Some("the_real_start"));
        assert_eq!(d.know.notes.get(&(ip - base)).map(String::as_str), Some("unpacked by a loop"));
        assert!(d.project.slots.contains_key(&(ip, -8)));
        assert_eq!(d.buffer.view().slice(ip - base..ip - base + 6).to_vec(), [0xB8, 42, 0, 0, 0, 0xC3]);
        assert!(image.name_at(base + f.exports["marker"]) == Some("marker") && image.symbols.iter().any(|s| s.name == "own_section"), "names of the PDB");
        let named = image.symbols.iter().filter(|s| s.kind == image::SymbolKind::Import).count();
        assert!(named > 20, "{named} imports");
        let ctx = s.h.ctx.clone();
        s.h.state_mut().act(&ctx, Action::Goto(ip - base));
        s.settle();
        shot(&mut s.h, &format!("as-file-{}", image::parse(&std::fs::read(&f.path).unwrap()).unwrap().arch.ptr_size() * 8));
        s.run.session.send(Do::Stop);
    }
}

#[test]
fn memory_without_a_file_opens_as_it_is() {
    let f = PACKED[0].as_ref().unwrap();
    let mut s = Shown::new(f, "memory");
    let ip = s.view.ip().unwrap();
    let at = s.h.state().doc().unwrap().view.cursor;
    s.act(Action::Note(at, "made at run time".into()));
    s.act(Action::Run(Cmd::CompareModule));
    assert!(s.says("There is no file behind this memory"), "{:?}", s.h.state().messages());
    s.act(Action::Run(Cmd::ModuleAsFile));
    let region = s.view.regions.iter().find(|r| r.range.contains(&ip)).unwrap().range.clone();
    let d = s.h.state().doc().unwrap();
    assert_eq!((d.name.clone(), d.len()), (format!("memory {:X}", region.start), region.end - region.start));
    assert_eq!(d.buffer.view().slice(ip - region.start..ip - region.start + 6).to_vec(), [0xB8, 42, 0, 0, 0, 0xC3]);
    assert_eq!(d.know.notes.get(&(ip - region.start)).map(String::as_str), Some("made at run time"));
}

/// Names have no address to stand at there.
#[test]
fn names_in_memory_without_a_file_become_notes() {
    let mut s = Shown::new(PACKED[0].as_ref().unwrap(), "memory");
    let ip = s.view.ip().unwrap();
    let at = s.h.state().doc().unwrap().view.cursor;
    s.act(Action::Rename(ip, "the_real_start".into()));
    s.act(Action::Note(at, "made at run time".into()));
    // Not through the action, because what reads prototypes is a stand-in so far.
    s.h.state_mut().docs.iter_mut().find(|d| d.live.is_some()).unwrap().project.protos.insert(ip + 5, "int behind(int a)".into());
    s.act(Action::Run(Cmd::ModuleAsFile));
    let d = s.h.state().doc().unwrap();
    assert!(d.live.is_none() && d.project.names.is_empty() && d.project.protos.is_empty());
    let notes: Vec<_> = d.know.notes.iter().map(|(at, t)| (*at, t.as_str())).collect();
    assert_eq!(notes, [(0x10, "the_real_start: made at run time"), (0x15, "int behind(int a)")]);
    s.h.state_mut().doc_mut().unwrap().view.cursor = 0x10;
    s.settle();
    shot(&mut s.h, "raw-notes");
}

/// The user's changes stay the user's at later stops, in both tabs, until the program writes there.
#[test]
fn my_changes_are_told_from_those_of_the_program() {
    for f in PACKED.iter().flatten() {
        let mut s = Shown::new(f, "near");
        assert_eq!(s.compared(), [1, 1]);
        // Through the memory tab, and as the stack does it.
        let (typed, sent) = (address(&s.view, &f.at("marker")), address(&s.view, &f.at("plain")));
        let theirs = s.view.ip().unwrap() + 1;
        let put = |s: &mut Shown, va: u64, b: u8, tab: bool| {
            if tab {
                let d = s.h.state_mut().docs.iter_mut().find(|d| d.live.is_some()).unwrap();
                let at = d.live.as_ref().unwrap().layout.offset(va).unwrap();
                d.write(at, &[b], false, 0.0);
                s.settle();
            } else {
                s.act(Action::Debug(Do::Write(va, vec![b])));
            }
            // The app has no session here to hand it to.
            s.run.set(Do::Write(va, vec![b]));
        };
        put(&mut s, typed, 0x90, true);
        put(&mut s, sent, 0x90, false);
        for _ in 0..2 {
            assert_eq!(s.compared(), [1, 1], "{}", f.name);
            s.step();
        }
        // What is taken back is the program's again.
        let old = s.run.read::<1>(theirs)[0];
        put(&mut s, theirs, 7, false);
        put(&mut s, theirs, old, false);
        assert_eq!(s.compared(), [1, 1], "{}", f.name);
        // And what it has written over.
        s.run.set(Do::Write(typed, vec![0xCC]));
        s.step();
        assert_eq!(s.compared(), [2, 2], "{}", f.name);
        s.run.session.send(Do::Stop);
    }
}

#[test]
fn changes_at_the_start_are_mine() {
    for f in PACKED.iter().flatten() {
        let (snap, image) = on_disk(&f.path);
        let at = image.va_to_offset(image.base + f.exports["given"]).unwrap();
        let old = snap.slice(at..at + 12).to_vec();
        let mut new = old.clone();
        *new.iter_mut().find(|b| **b == 93).expect("the number") = 41;
        let patches = vec![Patch { place: f.at("given"), old, new }];
        let mut s = Shown::of(f, Launch { patches: patches.clone(), ..at_entry(f, "near") });
        assert_eq!(s.compared(), [2, 2], "nobody has told the app");
        s.h.state_mut().debug.unpack.started(patches);
        assert_eq!(s.compared(), [1, 1], "{}", f.name);
        s.run.session.send(Do::Stop);
    }
}

#[test]
fn memory_is_compared_with_the_file_behind_it() {
    let f = PACKED[0].as_ref().unwrap();
    let mut s = Shown::new(f, "near");
    let ip = s.view.ip().unwrap();
    // In memory, and then in the file: both show where the code was written over.
    for (tab, live) in [(1, true), (0, false)] {
        s.act(Action::Activate(tab));
        assert_eq!(s.h.state().doc().unwrap().live.is_some(), live);
        s.act(Action::Goto(0));
        if live {
            s.act(Action::GotoAddress(ip + 0x20));
        }
        s.act(Action::Run(Cmd::CompareModule));
        assert!(s.says("1 difference. Press F8"), "{:?}", s.h.state().messages());
        s.act(Action::Run(Cmd::NextDiff));
        let d = s.h.state().doc().unwrap();
        let there = d.va(d.view.cursor).unwrap() - if live { s.view.modules[0].base } else { d.image.as_ref().unwrap().base };
        assert!((f.exports["secret"]..f.exports["secret"] + 6).contains(&there), "{there:X}");
        shot(&mut s.h, if live { "compared-memory" } else { "compared-file" });
    }
    // Nothing is marked that was true a stop ago.
    let next = s.run.next(Do::StepInto);
    let memory = s.run.session.memory();
    s.h.state_mut().debug.state.stand_in = Some(StandIn::new(next, Some(memory)));
    s.settle();
    assert!(s.h.state().docs.iter().filter(|d| d.live.is_some()).all(|d| d.differs.is_empty()));
}

// ---- the start dialog, which starts nothing here

#[derive(Default)]
struct Dialog {
    dbg: Debugger,
    settings: Settings,
    actions: Vec<Action>,
    ready: bool,
}

fn dialog(program: &Path, before: Option<Launch>, unsaved: bool) -> Harness<'static, Dialog> {
    dialog_in(vec2(900.0, 640.0), program, before, unsaved)
}

fn dialog_in(size: Vec2, program: &Path, before: Option<Launch>, unsaved: bool) -> Harness<'static, Dialog> {
    let mut state = Dialog::default();
    state.settings.launches.extend(before.map(|l| (program.to_path_buf(), l)));
    state.dbg.ask_launch(&state.settings, program.into(), unsaved);
    let mut h = Harness::builder().with_size(size).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_ui_state(
        |ui, s: &mut Dialog| {
            if !std::mem::replace(&mut s.ready, true) {
                theme::install(ui.ctx());
                return;
            }
            ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, theme::BG());
            debug::start(&ui.ctx().clone(), &mut s.dbg, &mut s.settings, &mut s.actions);
        },
        state,
    );
    h.run_steps(4);
    let start = Instant::now();
    while h.state().dbg.busy() {
        assert!(start.elapsed() < LIMIT);
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
    h.run_steps(30);
    h
}

fn typed(h: &mut Harness<'_, Dialog>, text: &str) {
    h.event(eframe::egui::Event::Text(text.into()));
    h.run_steps(4);
}
fn press(h: &mut Harness<'_, Dialog>, key: Key) {
    h.key_press(key);
    h.run_steps(8);
}
fn launched(h: &Harness<'_, Dialog>) -> Launch {
    match &h.state().actions[..] {
        [Action::Launch(l)] => l.clone(),
        a => panic!("{a:?}"),
    }
}

#[test]
fn a_library_is_started_by_keyboard() {
    // Read as data. The dialog starts nothing.
    let dll = Path::new("C:/Windows/System32/version.dll");
    let mut h = dialog(dll, None, false);
    shot(&mut h, "start-library");
    assert!(h.query_by_label("GetFileVersionInfoA").is_some());
    typed(&mut h, "queryvalue");
    assert!(h.query_by_label("VerQueryValueA").is_some() && h.query_by_label("GetFileVersionInfoA").is_none());
    press(&mut h, Key::ArrowDown);
    shot(&mut h, "start-library-found");
    press(&mut h, Key::Enter);
    let l = launched(&h);
    assert_eq!((l.program.as_path(), l.arguments.as_str()), (dll, "VerQueryValueW"));

    // Next time that function is picked, with what it was given.
    let mut h = dialog(dll, Some(Launch { arguments: "VerQueryValueW 1 2".into(), first_stop: FirstStop::Code, ..l }), false);
    shot(&mut h, "start-library-again");
    press(&mut h, Key::Enter);
    assert_eq!((launched(&h).arguments.as_str(), launched(&h).first_stop), ("VerQueryValueW 1 2", FirstStop::Code));

    // Nothing of that name: nothing starts.
    let mut h = dialog(dll, None, false);
    typed(&mut h, "no such thing");
    press(&mut h, Key::Enter);
    assert!(h.state().actions.is_empty() && h.state().dbg.start.is_some());
    shot(&mut h, "start-library-nothing");
}

/// The least size that the window can have, and smaller ones that a zoom makes of it.
#[test]
fn the_dialog_fits_a_small_window() {
    let f = PACKED[0].as_ref().unwrap();
    for (what, program) in [("library", Path::new("C:/Windows/System32/version.dll")), ("program", &*f.path)] {
        for size in [vec2(760.0, 480.0), vec2(500.0, 320.0)] {
            let mut h = dialog_in(size, program, None, true);
            let name = format!("Run {}", program.file_name().unwrap().display());
            shot(&mut h, &format!("start-small-{what}-{}", size.y));
            let cancel = h.get_by_label("Cancel").rect();
            assert!(cancel.top() > size.y * 0.5 && cancel.bottom() < size.y - 8.0, "{what} {size}: {cancel:?} {name}");
            // The keyboard gets to the last switch, which comes into view with it.
            let mut seen = false;
            for _ in 0..20 {
                press(&mut h, Key::Tab);
                h.run_steps(20);
                let last = h.get_by_label("Run with my unsaved changes");
                if last.is_focused() {
                    seen = last.rect().bottom() <= cancel.top();
                    break;
                }
            }
            shot(&mut h, &format!("start-small-{what}-{}-end", size.y));
            assert!(seen, "{what} {size}: {:?}", h.get_by_label("Run with my unsaved changes").rect());
            press(&mut h, Key::Space);
            assert!(!h.state().dbg.takes_changes());
        }
    }
}

#[test]
fn unsaved_changes_come_along_unless_told_not_to() {
    let f = PACKED[0].as_ref().unwrap();
    let h = dialog(&f.path, None, false);
    assert!(h.query_by_label("Run with my unsaved changes").is_none(), "there are none");
    let mut h = dialog(&f.path, None, true);
    shot(&mut h, "start-unsaved");
    assert!(h.state().dbg.takes_changes());
    h.get_by_label("Run with my unsaved changes").click();
    h.run_steps(20);
    assert!(!h.state().dbg.takes_changes());
    h.get_by_label("At its first code").click();
    h.run_steps(20);
    // What hiding cannot do is said where it is turned on.
    h.get_by_label("Hide the debugger from the program").hover();
    h.run_steps(60);
    shot(&mut h, "start-hiding");
    assert!(h.query_by_label_contains("Not answered: how long something takes").is_some());
    press(&mut h, Key::Enter);
    assert_eq!(launched(&h).first_stop, FirstStop::Code);
}
