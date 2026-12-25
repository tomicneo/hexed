//! What goes wrong only when several features of the engine are on at once. `torment.rs` finds such
//! things at random, and what it has found is kept here, one small program for each.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::dbg::{Breakpoint, Command as Do, Entry, FirstStop, Group, Launch, Learn, Place, Reason, RecordAsk, Status, Then, Trigger, View, What, recording::{self, Ended, Recording}};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

static PROGRAMS: LazyLock<Vec<Fixture>> = LazyLock::new(|| {
    let narrow = build("together", 32);
    if narrow.is_none() {
        eprintln!("NOT TESTED: 32-bit programs, because there is no x86 compiler");
    }
    [Some(build("together", 64).expect("the x64 compiler")), narrow].into_iter().flatten().collect()
});

fn each(check: impl Fn(&Fixture)) {
    PROGRAMS.iter().for_each(check);
}

fn wide(f: &Fixture) -> bool {
    f.name.contains("64")
}

/// Two libraries that always load at the same address and have other code there.
fn libraries(f: &Fixture) -> [PathBuf; 2] {
    let (target, base) = if wide(f) { ("x86_64-pc-windows-msvc", "0x1A0000000") } else { ("i686-pc-windows-msvc", "0x1A000000") };
    // Beside the program, so they are built anew when the source changes.
    let dir = f.path.parent().unwrap().join("libraries");
    let _turn = (!dir.exists()).then(turn);
    if !dir.exists() {
        let work = dir.with_extension(std::process::id().to_string());
        std::fs::create_dir_all(&work).unwrap();
        for which in [3, 5] {
            let mut cl = cc::windows_registry::find(target, "cl.exe").unwrap();
            cl.current_dir(&work).args(["/nologo", "/O2", "/MT", "/LD", &format!("/DWHICH={which}")]).arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/together.cpp"));
            let out = cl.args([&format!("/Fe:which{which}.dll"), "/link", "/DYNAMICBASE:NO", &format!("/BASE:{base}")]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        }
        into_place(&work, &dir);
    }
    [3, 5].map(|n| dir.join(format!("which{n}.dll")))
}

/// Only counted.
fn counted(b: Breakpoint) -> Breakpoint {
    Breakpoint { condition: "hits == 0".into(), ..b }
}

fn record(v: &View) -> Do {
    Do::Record(RecordAsk { steps: 100_000, bytes: 64 << 20, millis: 30_000, own: recording::own(&v.modules) })
}

/// Stopped at the first instruction of a function.
fn at(f: &Fixture, what: &str, function: &str) -> (Run, Arc<View>) {
    let r = Run::new(f, what, vec![Breakpoint { once: true, ..Breakpoint::at(f.at(function)) }]);
    let v = r.first();
    assert_eq!(hit(&v), Some(1), "{what}");
    (r, v)
}

#[track_caller]
fn recorded(r: &Run, v: &View, how: Ended) -> Arc<Recording> {
    let after = r.next(record(v));
    let made = r.session.recording().unwrap_or_else(|| panic!("no recording: {:?} {:#?}", after.status, r.log()));
    assert_eq!(made.ended(), &how, "{:#?}", r.log());
    made
}

/// What a recorded function has returned.
fn result(made: &Recording) -> u32 {
    made.state(made.len()).unwrap()[0] as u32
}

fn accesses(r: &Run) -> Vec<Entry> {
    r.journal().rows().filter(|e| matches!(e.what, What::Access { .. })).cloned().collect()
}

/// The exception that ended a recording is no longer about the place that the program was put back to.
#[test]
fn going_back_from_an_exception() {
    each(|f| {
        for then in [Then::Stop, Then::Pass, Then::Log] {
            let (r, v) = at(f, "faulty", "faulty");
            r.set(Do::AddBreakpoint(Breakpoint { trigger: Trigger::Throw(0xC000_0005), then, ..Breakpoint::at(Place::Anywhere) }));
            let made = recorded(&r, &v, Ended::Exception(0xC000_0005));
            let v = r.next(made.rewind(0, true));
            assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(made.ip(0))));
            let mut v = r.next(Do::Continue);
            if then == Then::Stop {
                assert!(matches!(v.status, Status::Stopped(Reason::Exception { .. })), "{:?}", v.status);
                v = r.next(Do::ContinueWithException);
            }
            assert_eq!(v.status, Status::Exited(42), "{} {then:?} {:#?}", f.name, r.log());
        }
    });
}

/// A call that never comes back ends where it leads instead.
#[test]
fn a_jump_out_of_recorded_functions() {
    each(|f| {
        for what in ["leaping", "windows_leaps"] {
            let (r, v) = at(f, what, "leaping");
            let made = recorded(&r, &v, Ended::Returned);
            let after = r.session.view();
            assert_eq!(after.status, Status::Stopped(Reason::Recorded(Ended::Returned)));
            assert_eq!(result(&made), 41, "{} {what}", f.name);
            assert_eq!(r.finish(), 42, "{} {what}", f.name);
        }
    });
}

/// The same where the stack pointer comes back far above where the jump began.
#[test]
fn a_jump_out_of_a_deep_stack() {
    each(|f| {
        let (r, v) = at(f, "leaping_far", "leaping_far");
        let made = recorded(&r, &v, Ended::Returned);
        assert_eq!(result(&made), 41, "{}", f.name);
        assert_eq!(r.finish(), 42, "{}", f.name);
    });
}

/// Another fiber of the same thread is in the same function, where the call comes back to.
#[test]
fn fibers_in_one_function() {
    each(|f| {
        let (r, v) = at(f, "fibers", "switching");
        let made = recorded(&r, &v, Ended::Returned);
        assert_eq!(result(&made), 14, "{}", f.name);
        assert_eq!(r.finish(), 42, "{}", f.name);
        // The same step by step.
        let (r, mut v) = at(f, "fibers", "switching");
        let stack = v.sp().unwrap();
        for _ in 0..60 {
            v = r.next(Do::StepOver);
            assert!(v.sp().unwrap().abs_diff(stack) < 0x1000, "{}: a step ended on the stack of the other fiber", f.name);
        }
        assert_eq!(r.finish(), 42, "{}", f.name);
    });
}

/// The same with stacks so small that the other one begins right behind.
#[test]
fn fibers_with_small_stacks() {
    each(|f| {
        let (r, mut v) = at(f, "small_fibers", "switching");
        let stack = v.sp().unwrap();
        for step in 0..60 {
            v = r.next(Do::StepOver);
            assert!(v.sp().unwrap().abs_diff(stack) < 0x1000, "{}: step {step} ended on the stack of the other fiber", f.name);
        }
        assert_eq!(r.finish(), 42, "{}", f.name);
    });
}

/// Windows is done with a watched page while other threads pass breakpoints one after the other.
#[test]
fn a_slow_read_into_a_watched_page() {
    let f = &PROGRAMS[0];
    let watch = Breakpoint { trigger: Trigger::Touch { write: true, len: 16 }, ..Breakpoint::at(f.plus("table", 0x1000)) };
    let r = Run::new(f, "slow_read", vec![counted(watch), counted(Breakpoint::at(f.at("busy")))]);
    let v = r.until("the end", |v| !v.alive());
    assert_eq!(v.status, Status::Exited(42), "{:#?}", r.log());
    assert_eq!((v.breakpoints[0].hits, accesses(&r).len()), (40, 40));
}

/// A watch comes when Windows is about to fill its page already, or waits for something to put there.
#[test]
fn a_watch_where_a_read_is_under_way() {
    let f = &PROGRAMS[0];
    let watch = |at| counted(Breakpoint { trigger: Trigger::Touch { write: true, len: 64 }, ..Breakpoint::at(f.plus("table", at)) });
    // At its first instruction, and one further on.
    for steps in [0, 1] {
        let (r, _) = at(f, "reads", "marker");
        r.set(Do::AddBreakpoint(Breakpoint { once: true, ..Breakpoint::at(native("NtReadFile")) }));
        assert_eq!(hit(&r.next(Do::Continue)), Some(2));
        (0..steps).for_each(|_| drop(r.next(Do::StepInto)));
        r.set(Do::AddBreakpoint(watch(0x100)));
        assert_eq!(r.finish(), 42, "{steps} steps in, {:#?}", r.log());
        assert_eq!((r.session.view().breakpoints[0].hits, accesses(&r).len()), (1, 1), "{steps} steps in");
    }
    // In the middle of it: while the program runs, while it is paused, and with another watch there already.
    for (paused, before, step) in [(false, false, false), (true, false, false), (false, true, false), (true, true, false), (true, false, true)] {
        let what = format!("paused {paused}, another before {before}, stepped {step}");
        let (r, v) = at(f, "waits", "marker");
        if before {
            r.set(Do::AddBreakpoint(watch(0x1000)));
        }
        r.session.send(Do::Continue);
        std::thread::sleep(std::time::Duration::from_millis(100));
        if paused {
            assert_eq!(r.next(Do::Pause).status, Status::Stopped(Reason::Pause));
        }
        let id = r.set(Do::AddBreakpoint(watch(0x100))).breakpoints.last().unwrap().id;
        if step {
            r.set(Do::SelectThread(v.thread));
        }
        let stop = r.session.view().stop;
        if paused {
            r.session.send(if step { Do::StepInto } else { Do::Continue });
            r.until("it runs", |v| v.status == Status::Running);
        }
        r.session.send(Do::Write(address(&v, &f.at("go_on")), vec![1]));
        if step {
            assert_eq!(r.until("the step", |v| v.stop > stop || !v.alive()).status, Status::Stopped(Reason::Step), "{what}");
            r.session.send(Do::Continue);
        }
        let v = r.until("the end", |v| !v.alive());
        assert_eq!(v.status, Status::Exited(42), "{what} {:#?}", r.log());
        assert_eq!(v.breakpoints.iter().find(|b| b.id == id).unwrap().hits, 1, "{what}");
    }
}

/// The search for new code begins at the very call that makes some.
#[test]
fn new_code_from_the_call_that_makes_it() {
    each(|f| {
        for (what, function) in [("protects", "NtProtectVirtualMemory"), ("allocates", "NtAllocateVirtualMemory")] {
            for steps in [0, 1] {
                let (r, _) = at(f, what, "marker");
                r.set(Do::AddBreakpoint(Breakpoint::at(native(function))));
                assert_eq!(hit(&r.next(Do::Continue)), Some(2));
                (0..steps).for_each(|_| drop(r.next(Do::StepInto)));
                // It can be called for other reasons before and after.
                let mut v = r.next(Do::RunToNew);
                while hit(&v) == Some(2) {
                    v = r.next(Do::RunToNew);
                }
                assert_eq!(v.status, Status::Stopped(Reason::NewCode), "{} {what} {steps} steps in, {:#?}", f.name, r.log());
            }
        }
    });
}

/// Another library where one was before is compared with its own file.
#[test]
fn libraries_in_one_place_are_not_new() {
    each(|f| {
        let [a, b] = libraries(f);
        let what = format!("libraries \"{}\" \"{}\"", a.display(), b.display());
        let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(f, &what) }, vec![]);
        r.first();
        let v = r.next(Do::RunToNew);
        assert_eq!(v.status, Status::Exited(42), "{} at {:X?} {:#?}", f.name, v.ip(), r.log());
    });
}

fn native(name: &str) -> Place {
    Place::Export("ntdll.dll".into(), name.into())
}

/// Stopped at a system call that hexed answers in place of Windows.
fn at_a_check(f: &Fixture) -> (Run, Arc<View>) {
    let r = Run::start(Launch { hide: true, ..launch(f, "asks") }, vec![Breakpoint { once: true, ..Breakpoint::at(f.at("asks")) }]);
    assert_eq!(hit(&r.first()), Some(1));
    r.set(Do::AddBreakpoint(Breakpoint { once: true, ..Breakpoint::at(native("NtSetInformationThread")) }));
    let v = r.next(Do::Continue);
    assert_eq!(hit(&v), Some(2), "{}", f.name);
    (r, v)
}

/// A command that is refused there leaves the program alone.
#[test]
fn a_refused_run_answers_no_check() {
    each(|f| {
        let (r, v) = at_a_check(f);
        r.set(Do::RunTo(0x10));
        assert!(r.log().iter().any(|l| l.contains("Cannot run to")), "{:#?}", r.log());
        let now = r.set(Do::SelectThread(v.thread));
        assert_eq!((now.stop, now.ip()), (v.stop, v.ip()), "{}", f.name);
        assert_eq!(r.finish(), 42, "{}", f.name);
    });
}

/// A step from there ends where the function returns, with the answer.
#[test]
fn an_answered_check_is_one_step() {
    each(|f| {
        for step in [Do::StepInto, Do::StepOver] {
            let (r, v) = at_a_check(f);
            let after = r.next(step);
            assert_eq!(after.status, Status::Stopped(Reason::Step), "{}", f.name);
            let (from, to) = (v.ip().unwrap(), after.ip().unwrap());
            assert!((from + 1..from + 0x20).contains(&to) && matches!(r.read::<1>(to), [0xC3 | 0xC2]), "{}: from {from:X} to {to:X}", f.name);
            assert_eq!(after.registers[0].value, 0, "{}", f.name);
            assert_eq!(r.finish(), 42, "{}", f.name);
        }
        // Leaving the function is still one step as well, and a recording begins there.
        let (r, v) = at_a_check(f);
        assert_eq!(r.next(Do::StepOut).ip(), Some(v.frames[0].ret), "{}", f.name);
        let (r, v) = at_a_check(f);
        let made = recorded(&r, &v, Ended::Returned);
        assert_eq!((made.len(), result(&made)), (1, 0), "{}", f.name);
        assert_eq!(r.finish(), 42, "{}", f.name);
    });
}

/// Whoever is put back to where such a call begins makes it anew, and is answered anew.
#[test]
fn back_to_an_answered_check() {
    each(|f| {
        for way in 0..3 {
            let r = Run::start(Launch { hide: true, ..launch(f, "asks") }, vec![Breakpoint { once: true, ..Breakpoint::at(f.at("asks")) }]);
            r.first();
            r.set(Do::AddBreakpoint(Breakpoint { once: true, ..Breakpoint::at(native("NtQueryInformationProcess")) }));
            let v = r.next(Do::Continue);
            assert_eq!(hit(&v), Some(2), "{}", f.name);
            let made = recorded(&r, &v, Ended::Returned);
            if way == 0 {
                r.next(made.rewind(0, false));
            } else {
                for g in v.registers.iter().filter(|g| g.group == Group::General && !g.name.ends_with("ip")) {
                    r.set(Do::SetRegister(g.name.into(), g.value));
                }
                let (at, ip) = (v.ip().unwrap(), if wide(f) { "rip" } else { "eip" });
                r.set(if way == 1 { Do::GoOn(at) } else { Do::SetRegister(ip.into(), at.into()) });
            }
            assert_eq!(r.session.view().ip(), v.ip(), "{}", f.name);
            assert_eq!(r.finish(), 42, "{} way {way}", f.name);
        }
    });
}

/// Where a program is stopped at a function that hexed also answers itself, it is seen at that function.
#[test]
fn a_breakpoint_where_checks_are_answered() {
    each(|f| {
        let names = ["NtSetInformationThread", "NtQueryInformationProcess", "NtClose"];
        for step in [Do::Continue, Do::StepInto] {
            let r = Run::start(Launch { hide: true, ..launch(f, "asks") }, vec![Breakpoint { once: true, ..Breakpoint::at(f.at("asks")) }]);
            assert_eq!(hit(&r.first()), Some(1));
            for n in names {
                r.set(Do::AddBreakpoint(Breakpoint::at(native(n))));
            }
            let mut met = vec![];
            let mut v = r.next(Do::Continue);
            while v.alive() {
                if let Some(id) = hit(&v) {
                    let at = v.breakpoints.iter().find(|b| b.id == id).unwrap();
                    assert_eq!(v.ip(), at.address, "{} {:?}", f.name, at.spec.place);
                    met.push(id);
                }
                v = r.next(if hit(&v).is_some() { step.clone() } else { Do::Continue });
            }
            assert_eq!(v.status, Status::Exited(42), "{} {:#?}", f.name, r.log());
            assert!([2, 3, 4].iter().all(|id| met.contains(id)), "{met:?}");
        }
    });
}

/// Calls of the same functions are told with what the program was made to believe came back.
#[test]
fn learned_calls_of_answered_checks() {
    each(|f| {
        let r = Run::start(Launch { hide: true, ..launch(f, "asks") }, vec![Breakpoint { once: true, ..Breakpoint::at(f.at("asks")) }]);
        assert_eq!(hit(&r.first()), Some(1));
        let calls = ["NtSetInformationThread", "NtQueryInformationProcess", "NtClose"].map(native).to_vec();
        r.set(Do::Learn(Learn { on: true, round: 1, calls, ..Default::default() }));
        r.set(Do::AddBreakpoint(counted(Breakpoint::at(native("NtClose")))));
        r.set(Do::AddBreakpoint(Breakpoint { then: Then::Log, log: "closed".into(), condition: "hits > 0".into(), ..Breakpoint::at(native("NtClose")) }));
        assert_eq!(r.finish(), 42, "{} {:#?}", f.name, r.log());
        let j = r.journal();
        let results: Vec<u32> = j.rows().filter_map(|e| if let What::Return { value, .. } = &e.what { Some(*value as u32) } else { None }).collect();
        for want in [0xC000_0008, 0xC000_0353, 0] {
            assert!(results.contains(&want), "{want:X} in {results:X?}");
        }
        let closed = j.rows().filter(|e| matches!(&e.what, What::Logged { text, .. } if text == "closed")).count() as u64;
        let hits = r.session.view().breakpoints.iter().map(|b| b.hits).collect::<Vec<_>>();
        assert!(closed > 0 && hits == [closed, closed], "{hits:?} {closed}");
    });
}

/// What the recording says about calls that were answered without Windows leads on.
#[test]
fn recording_answered_checks() {
    each(|f| {
        for own in [true, false] {
            let r = Run::start(Launch { hide: true, ..launch(f, "asks") }, vec![Breakpoint { once: true, ..Breakpoint::at(f.at("asks")) }]);
            let v = r.first();
            // Without modules of its own nothing is run over.
            let own = if own { recording::own(&v.modules) } else { vec![] };
            let after = r.next(Do::Record(RecordAsk { steps: 3000, bytes: 64 << 20, millis: 30_000, own }));
            assert!(matches!(after.status, Status::Stopped(Reason::Recorded(Ended::Returned | Ended::Steps))), "{:?}", after.status);
            assert_eq!(r.finish(), 42, "{} {:#?}", f.name, r.log());
        }
    });
}

/// Recordings of one thread while another is held and the rest go through marks, taps and a log, and while
/// Windows writes into a watched page.
#[test]
fn recordings_among_all_the_others() {
    each(|f| {
        let mut points = vec![counted(Breakpoint::at(f.at("busy")))];
        if wide(f) {
            points.push(counted(Breakpoint { trigger: Trigger::Touch { write: true, len: 16 }, ..Breakpoint::at(f.plus("table", 0x1000)) }));
        }
        let r = Run::start(Launch { hide: true, first_stop: FirstStop::Entry, ..launch(f, "slow_read") }, points);
        let busy = address(&r.first(), &f.at("busy"));
        for round in 0..20 {
            let v = r.next(Do::RunTo(busy));
            assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(busy)), "{}", f.name);
            let starts = vec![f.at("busy"), f.at("marker")];
            r.set(Do::Learn(Learn { on: round % 4 != 3, round, starts: starts.clone(), calls: starts, ..Default::default() }));
            let others: Vec<u32> = v.threads.iter().map(|t| t.id).filter(|t| *t != v.thread).collect();
            let other = others[round as usize % others.len()];
            r.set(Do::Hold(other, true));
            let made = recorded(&r, &v, Ended::Returned);
            assert_eq!((made.ip(0), result(&made)), (busy, 2), "{} round {round}", f.name);
            r.set(Do::Hold(other, false));
        }
        // On a crowded computer the thread that reads would hardly get to run between the hits of the others.
        r.set(Do::ChangeBreakpoint(1, counted(Breakpoint { enabled: false, ..Breakpoint::at(f.at("busy")) })));
        assert_eq!(r.finish(), 42, "{} {:#?}", f.name, r.log());
        if wide(f) {
            assert_eq!(r.session.view().breakpoints[1].hits, 40);
        }
    });
}

/// Somebody else has stopped the program just when a thread has run into a breakpoint, which leaves it
/// right behind that. It is still about to run what is there.
#[test]
fn behind_a_breakpoint_that_is_not_told_yet() {
    each(|f| {
        let stops = Breakpoint { condition: "hits % 50 == 0".into(), ..Breakpoint::at(f.at("busy")) };
        let mut child = undebugged(f, "crashing");
        let r = Run::attach(child.0.id(), vec![stops]);
        let first = r.first();
        let [busy, marker] = ["busy", "marker"].map(|n| address(&first, &f.at(n)));
        // The first instruction of each, whose length says where a step leads.
        let after = |at| at + iced_x86::Decoder::new(if wide(f) { 64 } else { 32 }, &r.read::<16>(at), 0).decode().len() as u64;
        let mut met = [0; 3];
        for _ in 0..600 {
            let v = r.next(Do::Continue);
            assert_eq!(hit(&v), Some(1), "{}", f.name);
            let Some(t) = v.threads.iter().find(|t| t.id != v.thread && t.ip == busy + 1).map(|t| t.id) else { continue };
            r.set(Do::SelectThread(t));
            let way = (0..3).min_by_key(|i| met[*i]).unwrap();
            met[way] += 1;
            match way {
                0 => assert_eq!(r.next(Do::StepInto).ip(), Some(after(busy)), "{}", f.name),
                1 => {
                    let made = recorded(&r, &r.session.view(), Ended::Returned);
                    assert_eq!((made.ip(0), result(&made)), (busy, 2), "{}", f.name);
                }
                _ => {
                    let ip = if wide(f) { "rip" } else { "eip" };
                    r.set(if met[way] % 2 == 0 { Do::GoOn(marker) } else { Do::SetRegister(ip.into(), marker as u128) });
                    assert_eq!(r.next(Do::StepInto).ip(), Some(after(marker)), "{}", f.name);
                }
            }
            if met == [5; 3] {
                break;
            }
        }
        assert!(!met.contains(&0), "{}: it was never like that: {met:?}", f.name);
        r.session.send(Do::Detach);
        r.until("it is let go", |v| !v.alive());
        assert!(child.0.try_wait().unwrap().is_none(), "{} has died", f.name);
    });
}

/// Pausing shows threads where they are, never behind a breakpoint that they have yet to tell of.
#[test]
fn pauses_among_breakpoints() {
    each(|f| {
        let child = undebugged(f, "crashing");
        let r = Run::attach(child.0.id(), vec![counted(Breakpoint::at(f.at("busy")))]);
        let busy = address(&r.first(), &f.at("busy"));
        for round in 0..300 {
            r.session.send(Do::Continue);
            std::thread::sleep(std::time::Duration::from_micros(round * 7 % 3000));
            let v = r.next(Do::Pause);
            assert_eq!(v.threads.iter().filter(|t| t.ip == busy + 1).count(), 0, "{} round {round}", f.name);
        }
    });
}

/// A thread that is right behind a breakpoint because it has run the one byte there: nothing is to come any
/// more, and it is where it seems to be.
#[test]
fn behind_a_breakpoint_that_was_run() {
    each(|f| {
        for skip in [false, true] {
            let r = Run::new(f, "spins", vec![counted(Breakpoint::at(f.at("spins"))), Breakpoint::at(f.at("marker"))]);
            let mut v = r.first();
            let next = address(&v, &f.plus("spins", 1));
            let t = loop {
                assert_eq!(hit(&v), Some(2));
                match v.threads.iter().find(|t| t.ip == next) {
                    Some(t) if v.breakpoints[0].hits == 1 => break t.id,
                    _ => v = r.next(Do::Continue),
                }
            };
            r.set(Do::SelectThread(t));
            let v = if skip { r.set(Do::Skip { value: None, pops: Some(0) }) } else { r.next(Do::StepOver) };
            assert_eq!(v.ip(), Some(next + 5), "{} skip {skip} {:#?}", f.name, r.log());
        }
    });
}

/// The same when such a thread is sent to where it is. The next time it hits the breakpoint is a hit.
#[test]
fn sent_to_where_it_stands() {
    each(|f| {
        let r = Run::new(f, "pushes", vec![counted(Breakpoint::at(f.plus("pushes", 0x20))), Breakpoint::at(f.at("marker"))]);
        let mut v = r.first();
        let next = address(&v, &f.plus("pushes", 0x21));
        let mut met = 0;
        for _ in 0..600 {
            assert_eq!(hit(&v), Some(2), "{} after {met} times, {:?}", f.name, v.status);
            if let Some(t) = v.threads.iter().find(|t| t.ip == next).map(|t| t.id) {
                let sp = r.set(Do::SelectThread(t)).sp().unwrap();
                // What it has pushed is there.
                if r.read::<4>(sp) == 0x12345678u32.to_le_bytes() {
                    met += 1;
                    r.set(Do::GoOn(next));
                }
            }
            if met == 20 {
                break;
            }
            v = r.next(Do::Continue);
        }
        assert!(met > 0, "{}: it was never like that", f.name);
    });
}

/// Pausing does not have a thread run the byte under a breakpoint twice, whoever else waits there.
#[test]
fn pauses_behind_a_push() {
    each(|f| {
        let here = f.plus("pushes", 0x20);
        let hardware = counted(Breakpoint { trigger: Trigger::ExecuteHardware, ..Breakpoint::at(here.clone()) });
        let software = counted(Breakpoint::at(here.clone()));
        for (points, tap) in [(vec![software.clone()], false), (vec![hardware.clone(), software], false), (vec![hardware], true)] {
            let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(f, "pushes") }, points);
            let start = address(&r.first(), &f.at("pushes"));
            if tap {
                r.set(Do::Learn(Learn { on: true, round: 1, calls: vec![here.clone()], ..Default::default() }));
            }
            for round in 0..100 {
                r.session.send(Do::Continue);
                std::thread::sleep(std::time::Duration::from_micros(round * 13 % 1500));
                let v = r.next(Do::Pause);
                assert_eq!(v.status, Status::Stopped(Reason::Pause), "{} round {round}, tap {tap}", f.name);
                if let Some(t) = v.threads.iter().find(|t| matches!(t.ip.wrapping_sub(start), 0x09..0x19 | 0x20..0x29)).map(|t| t.id) {
                    let v = r.set(Do::SelectThread(t));
                    let calls = v.registers.iter().find(|x| ["rdi", "edi"].contains(&&*x.name)).unwrap().value as u64;
                    assert!(v.breakpoints[0].hits <= calls, "{} round {round}, tap {tap}: {} hits in {calls} calls", f.name, v.breakpoints[0].hits);
                }
            }
        }
    });
}

/// It crashes just when hexed lets go of it, and that is all that happens to it.
#[test]
fn a_crash_while_letting_go() {
    each(|f| {
        for round in 0..20u64 {
            let mut child = undebugged(f, "crashing");
            let points = vec![counted(Breakpoint::at(f.at("busy"))), counted(Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(f.at("times")) }), counted(Breakpoint { trigger: Trigger::Touch { write: false, len: 64 }, ..Breakpoint::at(f.at("table")) })];
            let r = Run::attach(child.0.id(), points);
            let v = r.first();
            r.session.send(Do::Learn(Learn { on: true, round: 1, calls: vec![f.at("busy"), f.at("crash")], starts: vec![f.at("crash"), f.at("marker")], ..Default::default() }));
            r.session.send(match round % 3 {
                0 => Do::RunToNew,
                1 => Do::Record(RecordAsk { steps: 1_000_000, bytes: 64 << 20, millis: 30_000, own: vec![] }),
                _ => Do::Continue,
            });
            std::thread::sleep(std::time::Duration::from_millis(round % 7));
            r.session.send(Do::Write(address(&v, &f.at("go_on")), vec![1]));
            std::thread::sleep(std::time::Duration::from_micros(round * 150));
            drop(r);
            let start = std::time::Instant::now();
            let code = loop {
                if let Some(s) = child.0.try_wait().unwrap() {
                    break s.code().unwrap() as u32;
                }
                assert!(start.elapsed() < LIMIT, "{} round {round} does not end", f.name);
                std::thread::sleep(std::time::Duration::from_millis(1));
            };
            assert_eq!(code, 0xC000_0005, "{} round {round}: {code:X}", f.name);
        }
    });
}
