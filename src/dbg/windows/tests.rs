//! What no command can ask for yet, in a real program: gates, taps and covered pages.
use super::{
    cpu::{Part, RESUME, TRAP},
    engine::{Engine, wait},
    run::{AfterWindow, Goal},
    *,
};
use common::*;
use iced_x86::OpKind;
use std::{sync::mpsc, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::{DBG_CONTINUE, DBG_EXCEPTION_NOT_HANDLED},
    System::Memory::{PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE},
};

#[path = "../../../tests/common/mod.rs"]
mod common;

/// Have the debug loop do something, and wait for its answer.
fn with<T: Send + 'static>(r: &Run, f: impl FnOnce(&mut Engine) -> T + Send + 'static) -> T {
    let (answer, there) = mpsc::channel();
    let _ = r.session.commands.send(Message::With(Box::new(move |e| {
        let _ = answer.send(f(e));
    })));
    there.recv_timeout(LIMIT).expect("the debug loop answers")
}

fn gates(r: &Run, at: Vec<u64>) {
    with(r, move |e| {
        e.gates.at = at;
        e.gates_sync();
    });
}

fn taps(r: &Run, at: Vec<u64>) {
    with(r, move |e| {
        e.taps.at = at.into_iter().map(|a| (a, false)).collect();
        e.dirty = true;
        e.sync();
    });
}

fn cover(r: &Run, pages: Vec<Range<u64>>) {
    with(r, move |e| {
        e.pages.covered = pages;
        e.pages_sync();
    });
}

/// How often gates and taps were reached.
fn reached(r: &Run) -> (u64, u64) {
    with(r, |e| (e.gates.reached, e.taps.reached))
}

fn page(at: u64) -> Range<u64> {
    at & !0xFFF..(at & !0xFFF) + 0x1000
}

const LOADED: FirstStop = FirstStop::Loader;

fn loaded(f: &Fixture, what: &str, points: Vec<Breakpoint>) -> (Run, Arc<View>) {
    let r = Run::start(Launch { first_stop: LOADED, ..launch(f, what) }, points);
    let v = r.first();
    (r, v)
}

/// A step that ends on a gate or a tap reaches it, and going on from there does not reach it again. What a
/// gate does comes only then: it can send the thread elsewhere, and the user is to see it here.
#[test]
fn a_step_reaches_gates_and_taps() {
    both(|f| {
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence")), Breakpoint::at(f.plus("sequence", 4))]);
        let base = r.first().ip().unwrap();
        gates(&r, vec![base + 2, base + 4, base + 0x11]);
        taps(&r, vec![base + 2, base + 4, base + 0x14]);
        assert_eq!(reached(&r), (0, 0));
        let v = r.next(Command::StepInto);
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(base + 2)));
        assert_eq!(reached(&r), (0, 1));
        // All three at one place have their say.
        let v = r.next(Command::StepInto);
        assert_eq!((hit(&v), v.ip()), (Some(2), Some(base + 4)));
        assert_eq!((reached(&r), v.breakpoints[1].hits), ((1, 2), 1));
        // The rest is reached by running into it.
        assert_eq!(r.next(Command::Continue).status, Status::Exited(5));
        // Nobody can be asked any more, so look at a run that stops behind them.
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence")), Breakpoint::at(f.plus("sequence", 9))]);
        let base = r.first().ip().unwrap();
        gates(&r, vec![base + 4, base + 0x11]);
        taps(&r, vec![base + 4, base + 0x14]);
        let v = r.next(Command::Continue);
        assert_eq!((hit(&v), reached(&r)), (Some(2), (2, 2)));
        assert_eq!(r.finish(), 5);
    });
}

/// The same where a debug register stops the thread first, or a step over a call ends.
#[test]
fn other_ways_to_a_gate() {
    both(|f| {
        let hardware = Breakpoint { trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.plus("sequence", 2)) };
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence")), hardware, Breakpoint::at(f.plus("sequence", 2))]);
        let base = r.first().ip().unwrap();
        gates(&r, vec![base + 2, base + 9]);
        let v = r.next(Command::Continue);
        assert_eq!((hit(&v), v.ip()), (Some(2), Some(base + 2)));
        assert_eq!(v.breakpoints.iter().map(|b| b.hits).collect::<Vec<_>>(), [1, 1, 1]);
        assert_eq!(reached(&r), (0, 0));
        r.next(Command::StepInto);
        let v = r.next(Command::StepOver);
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(base + 9)));
        assert_eq!(reached(&r), (1, 0));
        assert_eq!(r.finish(), 5);
    });
}

#[test]
fn threads_do_not_slip_past_a_gate() {
    both(|f| {
        let (r, v) = loaded(f, "threads", vec![]);
        gates(&r, vec![address(&v, &f.at("storm"))]);
        taps(&r, vec![address(&v, &f.at("quiet_storm"))]);
        let last = f.at("storm");
        // Counted by the engine itself as well, to compare with.
        r.set(Command::AddBreakpoint(Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(last) }));
        let counts = Arc::new(Mutex::new((0, 0)));
        let theirs = counts.clone();
        // The engine is gone when the program is, so ask until then.
        r.session.send(Command::Continue);
        while r.session.view().alive() {
            let theirs = theirs.clone();
            let _ = r.session.commands.send(Message::With(Box::new(move |e| *theirs.lock().unwrap() = (e.gates.reached, e.taps.reached))));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(r.end(), 1);
        assert_eq!(r.session.view().breakpoints[0].hits, 2400);
        let (gate, tap) = *counts.lock().unwrap();
        assert!((1..=2400).contains(&gate) && (1..=2400).contains(&tap), "{gate} {tap}");
        println!("{}: at least {gate} of 2400 at the gate and {tap} at the tap", f.name);
    });
}

#[test]
fn detach_in_a_storm_with_gates_and_covers() {
    both(|f| {
        let mut slowest = Duration::ZERO;
        for round in 0..6 {
            let (r, v) = loaded(f, "storm", vec![Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(f.at("quiet_storm")) }]);
            gates(&r, vec![address(&v, &f.at("storm"))]);
            if round % 2 == 1 {
                cover(&r, vec![page(address(&v, &f.at("total")))]);
            }
            let handle = open(v.pid);
            r.session.send(Command::Continue);
            r.until("a few hits", |v| v.breakpoints[0].hits > 40 * round || !v.alive());
            let start = Instant::now();
            r.session.send(Command::Detach);
            assert_eq!(r.until("detached", |v| !v.alive()).status, Status::Detached);
            slowest = slowest.max(start.elapsed());
            drop(r);
            assert_eq!(exit_code(handle), 1, "round {round} of {}", f.name);
        }
        println!("{}: let go within {slowest:?}", f.name);
    });
}

/// Every access to a covered page goes through, one thread at a time.
#[test]
fn covered_pages_let_everybody_through() {
    both(|f| {
        let (r, v) = loaded(f, "watch", vec![Breakpoint::at(f.at("read_watched"))]);
        let at = address(&v, &f.at("watched"));
        let map = v.regions.clone();
        cover(&r, vec![page(at)]);
        let v = r.next(Command::Continue);
        assert_eq!(hit(&v), Some(1));
        assert!(with(&r, |e| e.pages.touched) >= 2);
        // It is closed again, and nobody who looks can tell.
        assert!(with(&r, move |e| e.shared.remote.covers(at)));
        assert_eq!(r.read::<4>(at), [2, 0, 0, 0]);
        let region = |all: &[Region]| all.iter().find(|r| r.range.contains(&at)).map(|r| (r.range.clone(), r.read, r.write));
        assert_eq!(region(&v.regions), region(&map));
        // Stepping over the access is a step like any other.
        let mut last = v;
        for _ in 0..3 {
            let v = r.next(Command::StepInto);
            assert_eq!(v.status, Status::Stopped(Reason::Step));
            assert_ne!(v.ip(), last.ip());
            assert!(with(&r, move |e| e.shared.remote.covers(at)));
            last = v;
        }
        r.set(Command::Write(at, vec![9]));
        assert_eq!(r.read::<1>(at), [9]);
        // The program has read it before.
        assert_eq!(r.finish(), 2 + 77);
    });
}

/// Where a thread stands when gates are put up says whether it is about to make that system call. The next
/// function begins right behind.
#[test]
fn who_is_at_a_new_gate() {
    both(|f| {
        let r = Run::new(f, "guard", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let p = u64::from_le_bytes(r.read(address(&v, &f.at("ready"))));
        let write = with(&r, |e| e.export("ntdll.dll", "NtWriteFile")).unwrap().unwrap();
        let (second, size) = if v.arch == crate::re::image::Arch::X64 { (3, 0x20) } else { (5, 0x10) };
        for (at, waits) in [(write, true), (write + second, true), (write + size, false)] {
            r.set(Command::GoOn(at));
            cover(&r, vec![page(p)]);
            let later: Vec<u64> = with(&r, |e| std::mem::take(&mut e.gates.later).into_iter().map(|l| l.2).collect());
            assert_eq!(later, if waits { vec![at] } else { vec![] }, "{} {:X}", f.name, at - write);
            cover(&r, vec![]);
        }
    });
}

#[test]
fn covered_pages_in_a_storm() {
    both(|f| {
        let (r, v) = loaded(f, "threads", vec![Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(f.at("storm")) }]);
        cover(&r, vec![page(address(&v, &f.at("total")))]);
        assert_eq!(r.finish(), 1);
        assert_eq!(r.session.view().breakpoints[0].hits, 2400);
    });
}

/// What waits in a covered page of code has its say, although the program cannot even fetch the
/// instruction before the page is opened for it.
#[test]
fn covered_code_is_reached() {
    both(|f| {
        for trigger in [Trigger::Execute, Trigger::ExecuteHardware] {
            let never = Breakpoint { condition: "hits == 0".into(), trigger, ..Breakpoint::at(f.at("counted")) };
            // Nobody can be asked any more once the program has ended.
            let end = Breakpoint::at(Place::Export("ntdll.dll".into(), "RtlExitUserProcess".into()));
            let (r, v) = loaded(f, "calls", vec![never, end]);
            let at = address(&v, &f.at("counted"));
            gates(&r, vec![at]);
            taps(&r, vec![at]);
            cover(&r, vec![page(at)]);
            let v = r.next(Command::Continue);
            assert_eq!((hit(&v), v.breakpoints[0].hits, reached(&r)), (Some(2), 10, (10, 10)), "{} {trigger:?}", f.name);
            assert!(with(&r, |e| e.pages.touched) >= 10);
            r.set(Command::RemoveBreakpoint(2));
            assert_eq!(r.finish(), 90);
        }
    });
}

/// A 32-bit thread that is on its way into Windows seems to stand where it will come back to, but it
/// has yet to get there. A breakpoint there is hit once, also when the thread is stepped from there.
#[test]
fn a_step_on_the_way_into_windows_counts_once() {
    let Some(f) = &*NARROW else { return };
    let r = Run::new(f, "cycle", vec![]);
    r.wait_for_flag(f, "ready");
    let v = r.next(Command::Pause);
    let id = u32::from_le_bytes(r.read(address(&v, &f.at("go_on"))));
    let mut there = 0;
    for _ in 0..200 {
        let v = r.set(Command::SelectThread(id));
        if with(&r, move |e| e.cpu(id).is_some_and(|c| c.between())) {
            there += 1;
            r.set(Command::AddBreakpoint(Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(Place::Address(v.ip().unwrap())) }));
            // As if the pause had come after the breakpoint.
            with(&r, move |e| e.halt(Reason::Pause, id));
            let v = r.next(Command::StepInto);
            assert_eq!((&v.status, v.breakpoints[0].hits), (&Status::Stopped(Reason::Step), 1), "after {there} of them");
            r.set(Command::RemoveBreakpoint(v.breakpoints[0].id));
        }
        r.session.send(Command::Continue);
        r.next(Command::Pause);
    }
    println!("{there} of 200 were on their way");
}

/// A breakpoint that is hit in a window, while a pause is wanted already: the thread does not run into
/// it again before everybody is held.
#[test]
fn a_pause_in_a_window() {
    both(|f| {
        let r = Run::new(f, "calls", vec![Breakpoint { condition: "hits == 3".into(), ..Breakpoint::at(f.at("counted")) }]);
        let v = r.first();
        let (id, at) = (v.thread, v.ip().unwrap());
        with(&r, move |e| {
            // As if it had yet to hit it, and had met a covered page before.
            e.thread(id).unwrap().passed = None;
            e.halt(Reason::Pause, id);
            e.windowed(id, AfterWindow::Close(page(at)));
            e.go(Goal::Run, false);
            e.pausing = true;
            assert!(e.window.is_some());
        });
        let v = r.until("the pause", |w| w.stop > v.stop + 1 || !w.alive());
        assert_eq!((&v.status, v.ip(), v.breakpoints[0].hits), (&Status::Stopped(Reason::Pause), Some(at), 4), "{}", f.name);
        r.set(Command::RemoveBreakpoint(1));
        assert_eq!(r.finish(), 90);
    });
}

/// One instruction can touch several covered pages, and each fault adds one to the same window.
#[test]
fn an_instruction_with_two_covered_pages() {
    both(|f| {
        let r = Run::new(f, "guard", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let p = u64::from_le_bytes(r.read(address(&v, &f.at("ready"))));
        let code = address(&v, &f.at("sequence"));
        // movsb; nop
        r.set(Command::Write(code, vec![0xA4, 0x90]));
        r.set(Command::Write(p + 5, vec![0x77]));
        let r_ = if v.arch == crate::re::image::Arch::X64 { "r" } else { "e" };
        for (name, value) in [("ip", code), ("si", p + 5), ("di", p + 0x2007)] {
            r.set(Command::SetRegister(format!("{r_}{name}"), value as u128));
        }
        cover(&r, vec![page(p), page(p + 0x2000)]);
        let v = r.next(Command::StepInto);
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(code + 1)));
        assert_eq!(with(&r, |e| e.pages.touched), 2);
        assert!(with(&r, move |e| e.shared.remote.covers(p) && e.shared.remote.covers(p + 0x2000)));
        assert_eq!(r.read::<1>(p + 0x2007), [0x77]);
    });
}

#[test]
fn covers_keep_what_they_hide() {
    both(|f| {
        let r = Run::new(f, "guard", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let p = u64::from_le_bytes(r.read(address(&v, &f.at("ready"))));
        let code = address(&v, &f.at("marker"));
        with(&r, move |e| {
            let m = &e.shared.remote;
            let protect = |at| m.query(at).unwrap().Protect;
            // Several at once, a part of a page, and pages that are not alike.
            assert_eq!(m.cover(p + 1..p + 0x1000, PAGE_NOACCESS), None);
            assert_eq!(m.cover(p..p + 0x2000, PAGE_NOACCESS), None);
            assert_eq!(m.cover(p + 0x1000..p + 0x2000, PAGE_NOACCESS), None, "a guard page has a meaning of its own");
            assert_eq!(m.cover(p..p + 0x1000, PAGE_NOACCESS), Some(PAGE_READWRITE));
            assert_eq!(m.cover(p..p + 0x1000, PAGE_READONLY), None, "it is covered already");
            assert_eq!(protect(p), PAGE_READWRITE);
            assert_eq!(m.query(p).unwrap().RegionSize, 0x1000);
            // Still, and while the program runs.
            let mut b = [0; 0x1800];
            assert_eq!(m.read(p, &mut b), b.len());
            assert_eq!(b, [0x41; 0x1800]);
            m.set_still(false);
            assert_eq!(m.read(p, &mut b), 0);
            assert_eq!(m.peek(p, &mut b), b.len());
            m.set_still(true);
            assert!(m.covers(p) && !m.outdated(p, 0));
            m.uncover(0..u64::MAX);
            assert!(!m.covers(p) && m.outdated(p, 0) && m.outdated(p, 1) && !m.outdated(p, 8) && !m.outdated(p + 0x2000, 0));
            // Code with a breakpoint in it, which can come and go in the meantime.
            let old = protect(code);
            assert_eq!(m.cover(page(code), PAGE_READONLY), Some(old));
            assert!(m.patched(code));
            let byte = m.array::<1>(code);
            m.unpatch(code);
            assert_eq!(m.array::<1>(code), byte);
            assert_eq!(m.patch(code), Ok(()));
            assert_eq!(protect(code), old);
            m.uncover(page(code));
            assert_eq!(protect(code), old);
        });
        // The guard is as it was, and the program gets to see it.
        r.set(Command::RemoveBreakpoint(1));
        assert!(matches!(r.next(Command::Continue).status, Status::Stopped(Reason::Exception { code: 0x8000_0001, .. })));
        assert_eq!(r.next(Command::ContinueWithException).status, Status::Exited(21));
    });
}

/// A window can be asked for as a step, and nothing opens once the program is let go.
#[test]
fn windows_on_demand() {
    both(|f| {
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
        let v = r.first();
        let (id, base) = (v.thread, v.ip().unwrap());
        assert!(with(&r, move |e| {
            e.windowed(id, AfterWindow::Step);
            matches!(e.goal, Goal::Into { thread, begun: false, from } if (thread, from) == (id, Some(base)))
        }));
        with(&r, move |e| {
            e.leaving = true;
            e.goal = Goal::Run;
            e.windowed(id, AfterWindow::Close(page(base)));
            assert!(e.window.is_none());
            e.leaving = false;
        });
        assert_eq!(r.finish(), 5);
    });
}

/// On a crowded computer a window is given up before its thread has run the instruction, again and again.
/// Every hit still counts once, also where that instruction touches a watched page.
#[test]
fn windows_given_up() {
    both(|f| {
        let counted = |b: Breakpoint| Breakpoint { condition: "hits == 0".into(), ..b };
        let mut points = vec![counted(Breakpoint::at(f.at("quiet_storm")))];
        if f.name.contains("64") {
            points.push(counted(Breakpoint { trigger: Trigger::Touch { write: true, len: 4 }, ..Breakpoint::at(f.at("watched")) }));
        }
        let r = Run::new(f, "threads", points);
        let mut hurried = 0;
        while r.session.view().alive() {
            let (answer, there) = mpsc::channel();
            let _ = r.session.commands.send(Message::With(Box::new(move |e| {
                let long = Instant::now().checked_sub(Duration::from_millis(150)).unwrap();
                let _ = answer.send(e.window.as_mut().map(|w| w.opened = long).is_some());
            })));
            hurried += there.recv_timeout(LIMIT).unwrap_or(false) as u32;
            // On a quiet computer the program would hardly ever get its turn otherwise.
            std::thread::sleep(Duration::from_micros(hurried as u64 * 7 % 300));
        }
        let v = r.session.view();
        assert_eq!(v.status, Status::Exited(1), "{}", f.name);
        assert_eq!(v.breakpoints[0].hits, 2400, "{}: {hurried} windows were hurried", f.name);
        assert!(hurried > 100, "{hurried}");
    });
}

/// Windows forgets why a thread trapped if the debug registers are set just then, and a trap can be
/// older than our trap flag.
#[test]
fn traps_that_tell_too_little() {
    both(|f| {
        let r = Run::new(f, "calls", vec![Breakpoint { condition: "hits == 1".into(), trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.at("counted")) }]);
        let id = r.first().thread;
        with(&r, move |e| {
            // One more trap of that thread, with something in dr6 and more flags: is it ours, and how
            // many hits does that make?
            let mut trap = |hazy, dr6, flags| {
                let t = e.thread(id).unwrap();
                (t.passed, t.hazy) = (None, hazy);
                e.edit(id, |c| {
                    let mut debug = c.debug();
                    debug[4] = dr6;
                    c.set_debug(debug);
                    Some(Part::Debug)
                });
                e.edit(id, |c| {
                    c.set_flags(c.flags() & !(TRAP | RESUME) | flags);
                    Some(Part::Control)
                });
                (e.single_step(id).is_some(), e.points[0].hits)
            };
            assert_eq!(trap(true, 0, 0), (true, 2));
            assert_eq!(trap(true, 0, RESUME), (true, 2), "it has had its say");
            assert_eq!(trap(true, 0xFFFF_4FF0, 0), (false, 2), "the program did that itself");
            assert_eq!(trap(false, 0, 0), (false, 2), "so it did here");
            assert_eq!(trap(false, 0xFFFF_0FF1, 0), (true, 3));
            e.thread(id).unwrap().trap = true;
            let trap = |e: &mut Engine| {
                e.edit(id, |c| {
                    c.set_flags(c.flags() | TRAP);
                    Some(Part::Control)
                });
                e.single_step(id);
                e.cpu(id).unwrap().flags() & TRAP
            };
            assert_eq!(trap(e), 0, "its trap would be nobody's");
        });
        assert_eq!(r.finish(), 90);
    });
}

/// A thread runs from a debug register into an `int3` at the same place that is gone when we hear of
/// it. That is no second hit, and it has to run the whole instruction, also the thread that Windows
/// starts for attaching.
#[test]
fn an_int3_that_is_gone() {
    both(|f| {
        for helper in [false, true] {
            let r = Run::new(f, "steps", vec![Breakpoint { condition: "hits == 1".into(), trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.plus("sequence", 9)) }]);
            let v = r.first();
            let (id, at) = (v.thread, v.ip().unwrap());
            with(&r, move |e| {
                e.edit(id, |c| {
                    c.set_flags(c.flags() | RESUME);
                    Some(Part::Control)
                });
                let t = e.thread(id).unwrap();
                (t.passed, t.helper) = (None, helper);
                // Behind the back of `go`, which would let it past.
                e.still = false;
                e.shared.remote.set_still(false);
                e.shared.remote.patch(at).unwrap();
                e.placed.insert(at);
                e.goal = Goal::Run;
                e.view.status = Status::Running;
                e.answer(DBG_CONTINUE);
                std::thread::sleep(Duration::from_millis(50));
                e.shared.remote.unpatch(at);
            });
            let v = r.until("the end", |w| w.stop > v.stop || !w.alive());
            assert_eq!((&v.status, v.breakpoints[0].hits), (&Status::Exited(5), 1), "{}, helper {helper}", f.name);
        }
    });
}

/// A debug register has had its say, and before the thread gets to run a mark is put at the same place.
/// That does not make it a second hit.
#[test]
fn a_mark_that_comes_after_the_hit() {
    both(|f| {
        let r = Run::new(f, "steps", vec![Breakpoint { condition: "hits == 1".into(), trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.plus("sequence", 9)) }]);
        let v = r.first();
        let (id, at) = (v.thread, v.ip().unwrap());
        with(&r, move |e| {
            e.edit(id, |c| {
                c.set_flags(c.flags() | RESUME);
                Some(Part::Control)
            });
            e.thread(id).unwrap().passed = None;
            // Behind the back of `go`, as if the thread had been let go already.
            e.still = false;
            e.shared.remote.set_still(false);
            e.goal = Goal::Run;
            e.view.status = Status::Running;
            e.learn(&Learn { on: true, round: 1, starts: vec![Place::Address(at)], ..Default::default() });
            e.go_on_marking();
            assert!(e.shared.remote.marked(at));
            e.answer(DBG_CONTINUE);
        });
        let v = r.until("the end", |w| w.stop > v.stop || !w.alive());
        assert_eq!((&v.status, v.breakpoints[0].hits), (&Status::Exited(5), 1), "{}", f.name);
    });
}

/// A step that was given up can meet a fault that nobody has heard of yet when the debugger goes.
#[test]
fn detach_before_a_fault_is_told() {
    both(|f| {
        let r = Run::new(f, "fault", vec![Breakpoint::at(f.at("bad_read"))]);
        let v = r.first();
        let (id, handle) = (v.thread, open(v.pid));
        let reads_nothing = move |e: &mut Engine| {
            let ip = e.cpu(id).unwrap().ip();
            let i = e.instruction(ip).unwrap();
            i.op1_kind() == OpKind::Memory && !i.is_ip_rel_memory_operand() && !i.is_stack_instruction()
        };
        while !with(&r, reads_nothing) {
            r.next(Command::StepInto);
        }
        with(&r, move |e| {
            e.go(Goal::Into { thread: id, begun: false, from: None }, false);
            std::thread::sleep(Duration::from_millis(250));
            e.check_window(true);
            assert!(e.window.is_none(), "the step is given up");
            e.detach();
            e.finish(Status::Detached);
        });
        r.until("detached", |v| !v.alive());
        drop(r);
        assert_eq!(exit_code(handle), 44, "{}", f.name);
    });
}

/// A pause can come right after a thread was given its exception back. It seems to stand at the fault,
/// but goes on in a handler, which is where a step ends, and which must not see that it was one.
#[test]
fn a_step_after_the_exception_is_passed() {
    both(|f| {
        for then in [Command::StepInto, Command::StepOver, Command::Continue, Command::GoOn(0)] {
            let r = Run::new(f, "fault", vec![]);
            let v = r.first();
            assert!(matches!(v.status, Status::Stopped(Reason::Exception { .. })), "{:?}", v.status);
            let (id, at) = (v.thread, v.ip().unwrap());
            // One that has let the thread past already.
            r.set(Command::AddBreakpoint(Breakpoint::at(Place::Address(at))));
            with(&r, move |e| {
                e.still = false;
                e.shared.remote.set_still(false);
                e.goal = Goal::Run;
                e.freeze_all();
                e.answer(DBG_EXCEPTION_NOT_HANDLED);
                e.halt(Reason::Pause, id);
                e.thread(id).unwrap().passed = Some(at);
            });
            assert_eq!(r.session.view().ip(), Some(at), "{}: it is still on its way", f.name);
            match then {
                Command::Continue => {}
                Command::GoOn(_) => {
                    r.set(Command::GoOn(address(&v, &f.at("handled_fault"))));
                    assert_eq!(r.session.view().ip(), Some(at), "{}: that would only confuse the handler", f.name);
                }
                ref step => {
                    let v = r.next(step.clone());
                    assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), with(&r, |e| e.dispatcher)), "{}", f.name);
                }
            }
            assert_eq!(r.finish(), 44, "{} {then:?}", f.name);
            assert_eq!(r.session.view().breakpoints[0].hits, 0, "{} {then:?}", f.name);
        }
        // Its handler has been there and has set things right, so it runs the instruction after all.
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
        let v = r.first();
        let (id, at) = (v.thread, v.ip().unwrap());
        let next = with(&r, move |e| {
            e.thread(id).unwrap().threw = Some(at);
            e.instruction(at).unwrap().next_ip()
        });
        r.set(Command::RemoveBreakpoint(1));
        let v = r.next(Command::StepInto);
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(next)), "{}", f.name);
        assert_eq!(r.finish(), 5);
    });
}

/// Let the program run until somebody has run into a debug register, and hold all of them before that is
/// told. Returns who is on the way.
fn caught(e: &mut Engine) -> Vec<u32> {
    let id = e.view.thread;
    for _ in 0..1000 {
        (e.still, e.goal) = (false, Goal::Run);
        e.shared.remote.set_still(false);
        e.thaw_all();
        e.answer(DBG_CONTINUE);
        for _ in 0..5 {
            if let Some(told) = wait(1) {
                e.event(&told);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
        e.freeze_all();
        e.halt(Reason::Pause, id);
        let all: Vec<u32> = e.threads.iter().map(|t| t.id).collect();
        let there: Vec<u32> = all.into_iter().filter(|id| e.cpu(*id).is_some_and(|c| c.debug()[4] & 0xF != 0)).collect();
        if !there.is_empty() {
            return there;
        }
    }
    vec![]
}

/// Threads that have run into a watched variable but have yet to tell stand there like all others. What
/// is done to their registers meanwhile neither loses the hit nor hands the trap to the program, also
/// if the breakpoint gets another debug register.
#[test]
fn registers_are_changed_before_a_trap_is_told() {
    both(|f| {
        let first = |enabled| Breakpoint { trigger: Trigger::ExecuteHardware, enabled, ..Breakpoint::at(f.at("fast_outer")) };
        let watch = Breakpoint { trigger: Trigger::Write(4), condition: "hits == 0".into(), ..Breakpoint::at(f.at("total")) };
        let r = Run::new(f, "threads", vec![first(true), watch, Breakpoint { condition: "hits == 1".into(), ..Breakpoint::at(f.at("storm")) }]);
        r.first();
        r.set(Command::RemoveBreakpoint(3));
        for round in 0..20 {
            let changed = with(&r, |e| {
                let there = caught(e);
                for id in &there {
                    e.view.thread = *id;
                    let ip = e.cpu(*id).unwrap().ip();
                    e.go_on(ip);
                }
                there.len()
            });
            assert!(changed > 0, "{}: nobody was on the way", f.name);
            r.set(Command::ChangeBreakpoint(1, first(round % 2 == 1)));
        }
        assert_eq!(r.finish(), 1, "{}", f.name);
        assert_eq!(r.session.view().breakpoints[1].hits, 2400, "{}", f.name);
    });
}

/// The same when the breakpoint is taken away first and the program let go right after.
#[test]
fn detach_before_a_trap_is_told() {
    both(|f| {
        for _ in 0..5 {
            let mut child = undebugged(f, "restless");
            let pass = Breakpoint { trigger: Trigger::Throw(0), then: Then::Pass, ..Breakpoint::at(Place::Anywhere) };
            let r = Run::attach(child.0.id(), vec![Breakpoint { trigger: Trigger::Write(4), condition: "hits == 0".into(), ..Breakpoint::at(f.at("total")) }, pass]);
            let go_on = address(&r.first(), &f.at("go_on"));
            assert!(!with(&r, caught).is_empty(), "{}: nobody was on the way", f.name);
            r.session.send(Command::Write(go_on, vec![1]));
            r.session.send(Command::RemoveBreakpoint(1));
            r.session.send(Command::Detach);
            r.until("detached", |v| !v.alive());
            assert_eq!(child.0.wait().unwrap().code(), Some(1), "{}", f.name);
        }
    });
}

/// Whoever wrote something can tell that it is not there yet from that it did not work.
#[test]
fn a_write_is_on_its_way_until_it_is_carried_out() {
    both(|f| {
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
        let at = address(&r.first(), &f.at("total"));
        assert!(!r.session.writing());
        let (go_on, wait) = mpsc::channel::<()>();
        let _ = r.session.commands.send(Message::With(Box::new(move |_| { let _ = wait.recv_timeout(Duration::from_secs(20)); })));
        r.session.send(Command::Write(at, vec![9]));
        r.session.send(Command::Write(0, vec![9]));
        assert!(r.session.writing(), "{}: it cannot be done yet", f.name);
        go_on.send(()).unwrap();
        let began = Instant::now();
        while r.session.writing() {
            assert!(began.elapsed() < Duration::from_secs(20), "{}: nobody says that it is done", f.name);
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut b = [0];
        assert_eq!((r.session.memory().read(at, &mut b), b), (1, [9]), "{}", f.name);
    });
}

/// A thread that Windows is still preparing seems to stand where threads begin, and that a breakpoint
/// is there for another one is nothing it has met. A trap flag would find its way into the registers
/// that it begins with.
#[test]
fn a_thread_is_not_stepped_before_it_begins() {
    both(|f| {
        let r = Run::new(f, "births", vec![Breakpoint { trigger: Trigger::Thread, ..Breakpoint::at(Place::Anywhere) }, Breakpoint { trigger: Trigger::ExecuteHardware, condition: "hits == 0".into(), ..Breakpoint::at(f.at("write_watched")) }, Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(Place::Export("ntdll.dll".into(), "RtlUserThreadStart".into())) }]);
        let mut born = 0;
        loop {
            let v = r.session.view();
            let new = with(&r, |e| {
                let (Some(id), Some(at)) = (e.pending, e.thread_start) else { return false };
                e.view.thread = id;
                e.cpu(id).is_some_and(|c| c.ip() == at)
            });
            born += new as u32;
            r.session.send(Command::Continue);
            let v = r.until("the next one", |w| w.stop > v.stop && w.stopped() || !w.alive());
            if !v.alive() {
                break;
            }
        }
        assert!(born > 30, "{}: {born}", f.name);
        let v = r.session.view();
        let hits = |i: usize| v.breakpoints[i].hits;
        assert_eq!((&v.status, hits(1)), (&Status::Exited(77), 60), "{}", f.name);
        // The first thread as well, and those of the loader if they begin late enough.
        assert!((61..=hits(0) + 1).contains(&hits(2)), "{}: {} of {}", f.name, hits(2), hits(0));
    });
}

/// The same when hexed was not there yet as the exception came. Only the resume flag tells of it.
#[test]
fn attach_after_the_exception_is_passed() {
    both(|f| {
        let r = Run::new(f, "fault", vec![]);
        let v = r.first();
        let (id, at) = (v.thread, v.ip().unwrap());
        with(&r, move |e| {
            e.still = false;
            e.shared.remote.set_still(false);
            e.goal = Goal::Run;
            e.freeze_all();
            e.answer(DBG_EXCEPTION_NOT_HANDLED);
            // As if hexed came only now.
            e.thread(id).unwrap().threw = None;
            e.view.stop = 0;
            let launched = e.launched.take();
            e.halt(Reason::Pause, id);
            e.launched = launched;
        });
        assert!(with(&r, move |e| e.throws_at(id, at)), "{}", f.name);
        r.session.send(Command::StepInto);
        let v = r.until("the step", |v| v.status == Status::Stopped(Reason::Step));
        assert_eq!(v.ip(), with(&r, |e| e.dispatcher), "{}", f.name);
        assert_eq!(r.finish(), 44, "{}", f.name);
    });
}

/// A 32-bit thread is stopped in the 64-bit code that prepares its exception for it, and nobody has told
/// hexed of that exception.
#[test]
fn stop_while_an_exception_is_prepared() {
    let Some(f) = &*NARROW else { return };
    for _ in 0..40 {
        let r = Run::new(f, "fault", vec![]);
        let v = r.first();
        let (id, at) = (v.thread, v.ip().unwrap());
        let there = with(&r, move |e| {
            e.still = false;
            e.shared.remote.set_still(false);
            e.goal = Goal::Run;
            e.answer(DBG_EXCEPTION_NOT_HANDLED);
            e.thread(id).unwrap().threw = None;
            let there = loop {
                e.freeze_all();
                let cpu = e.cpu(id).unwrap();
                if cpu.ip() != at || cpu.native_ip() > u32::MAX as u64 {
                    break cpu.ip() == at;
                }
                e.thaw_all();
            };
            e.halt(Reason::Pause, id);
            there
        });
        if there {
            r.session.send(Command::StepInto);
            let v = r.until("the step", |v| v.status == Status::Stopped(Reason::Step));
            assert_eq!(v.ip(), with(&r, |e| e.dispatcher));
        }
        // 45 says that the handler has seen a trap flag.
        assert_eq!(r.finish(), 44);
        if there {
            return;
        }
    }
    panic!("never stopped there");
}

/// Only registers that are surely ours are taken out of a stack. What else is there is the program's,
/// however much it looks like a `CONTEXT`.
#[test]
fn a_stack_is_cleaned_of_ours_alone() {
    both(|f| {
        let r = Run::new(f, "calls", vec![Breakpoint { condition: "hits == 1".into(), trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.at("counted")) }]);
        let v = r.first();
        let (id, ours) = (v.thread, v.ip().unwrap());
        let cleaned = with(&r, move |e| {
            let sp = e.cpu(id).unwrap().sp();
            // Down to where nobody has anything yet.
            let (free, size) = ((sp & !0xF) - 0x1000, e.pointer());
            let move_to = |e: &mut Engine, sp: u64| e.edit(id, |c| c.set(if size == 8 { "rsp" } else { "esp" }, sp as u128));
            move_to(e, free);
            let (flags, debug) = if size == 8 { (0x30, 0x48) } else { (0, 4) };
            let kind: u32 = if size == 8 { 0x10_001F } else { 0x1_001F };
            let cleaned = [[0, 0, 0, 0, 7, 1], [ours, 0, 0, 0, 7, 4], [ours, 5, 0, 0, 7, 5], [ours, 0, 0, 0, 7, 0x401]].map(|registers: [u64; 6]| {
                let mut b = vec![0; 0x100];
                b[flags..flags + 4].copy_from_slice(&kind.to_le_bytes());
                for (i, d) in registers.iter().enumerate() {
                    b[debug + i * size..debug + (i + 1) * size].copy_from_slice(&d.to_le_bytes()[..size]);
                }
                e.shared.remote.write(free, &b);
                e.clean_stack(id);
                let mut after = vec![0; b.len()];
                e.shared.remote.read(free, &mut after);
                after != b
            });
            move_to(e, sp);
            cleaned
        });
        assert_eq!(cleaned, [false, false, false, true], "{}", f.name);
        assert_eq!(r.finish(), 90);
    });
}

/// A mistake in the debug loop costs the session but not the program.
#[test]
fn a_panic_lets_the_program_live() {
    both(|f| {
        for round in 0..4 {
            let child = undebugged(f, "restless");
            let never = |b| Breakpoint { condition: "hits == 0".into(), ..b };
            let logged = Breakpoint { then: Then::Log, ..Breakpoint::at(f.at("storm")) };
            // It reads where nothing is, again and again, and deals with that itself.
            let pass = Breakpoint { trigger: Trigger::Throw(0), then: Then::Pass, ..Breakpoint::at(Place::Anywhere) };
            let r = Run::attach(child.0.id(), vec![logged, pass.clone(), never(Breakpoint { trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.at("quiet_storm")) })]);
            r.first();
            let starts = f.exports.keys().map(|n| f.at(n)).collect();
            r.session.send(Command::Learn(Learn { on: true, round: 1, starts, ..Default::default() }));
            if round > 0 {
                r.session.send(Command::Continue);
                r.until("some hits", |v| v.breakpoints[0].hits > 20 * round);
            }
            if round > 1 {
                let id = r.session.view().threads[0].id;
                r.session.send(Command::Hold(id, true));
            }
            if round > 2 {
                r.next(Command::Pause);
            }
            let _ = r.session.commands.send(Message::With(Box::new(|_| panic!("this one is on purpose"))));
            // It lets go first and says why right after.
            r.until("it fails", |v| matches!(v.status, Status::Failed(_)));
            drop(r);
            let r = Run::attach(child.0.id(), vec![pass]);
            let v = r.first();
            r.session.send(Command::Write(address(&v, &f.at("go_on")), vec![1]));
            assert_eq!(r.finish(), 1, "round {round} in {}", f.name);
        }
    });
}
