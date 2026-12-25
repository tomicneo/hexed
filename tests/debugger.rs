//! Debugs small programs built from `fixtures/debuggee.cpp`, never anything else.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::{
    core::ask::{Ask, Named},
    dbg::{self, Breakpoint, Command as Do, FirstStop, Launch, Learn, Place, Reason, RecordAsk, RegionKind, Session, Status, Then, Trigger, View, What, recording::Ended},
    re::{
        image::{self, Arch},
        seen::Kinds,
    },
};
use std::{
    path::Path,
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

fn hits(v: &View) -> Vec<u64> {
    v.breakpoints.iter().map(|b| b.hits).collect()
}

fn accumulator(v: &View) -> u64 {
    v.register("rax").or(v.register("eax")).unwrap()
}

// ---- starting

#[test]
fn first_stops() {
    both(|f| {
        let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(f, "exit") }, vec![]);
        let v = r.first();
        assert_eq!(v.status, Status::Stopped(Reason::Ready));
        let m = &v.modules[0];
        assert_eq!((m.name.as_str(), &m.path), (f.name.as_str(), &f.path));
        let pe = u32::from_le_bytes(r.read(m.base + 0x3C)) as u64;
        assert_eq!(v.ip(), Some(m.base + u32::from_le_bytes(r.read(m.base + pe + 40)) as u64));
        assert_eq!(v.arch, if f.name.contains("64") { Arch::X64 } else { Arch::X86 });
        assert!(v.modules.iter().any(|m| m.name.eq_ignore_ascii_case("kernel32.dll")));
        assert_eq!(r.finish(), 7);

        let r = Run::start(Launch { first_stop: FirstStop::Loader, ..launch(f, "exit") }, vec![]);
        let v = r.first();
        assert_eq!(v.status, Status::Stopped(Reason::Ready));
        assert!(v.module_at(v.ip().unwrap()).unwrap().name.eq_ignore_ascii_case("ntdll.dll"), "{:X?}", v.ip());
        assert_eq!(r.finish(), 7);

        let r = Run::new(f, "exit", vec![]);
        assert_eq!(r.end(), 7);
        assert_eq!(r.session.view().stop, 0);
    });
}

#[test]
fn arguments_and_folder() {
    let r = Run::new(&WIDE, "arguments \"two words\" x", vec![]);
    assert_eq!(r.end(), 11);
    // Paths, because the separators may differ.
    let printed = |r: &Run, folder: &Path| r.log().iter().any(|l| Path::new(&l.to_lowercase()) == Path::new(&folder.to_str().unwrap().to_lowercase()));
    let r = Run::new(&WIDE, "folder", vec![]);
    r.end();
    assert!(printed(&r, WIDE.path.parent().unwrap()), "{:#?}", r.log());
    let other = std::env::temp_dir();
    let r = Run::start(Launch { folder: Some(other.clone()), ..launch(&WIDE, "folder") }, vec![]);
    r.end();
    assert!(printed(&r, &other), "{:#?}", r.log());
}

#[test]
fn failures_are_sentences() {
    let fails = |what: Launch| match Run::start(what, vec![Breakpoint::at(Place::Address(5))]).until("failure", |v| !v.alive()) {
        v if v.breakpoints.len() == 1 => match &v.status {
            Status::Failed(text) => text.clone(),
            s => panic!("{s:?}"),
        },
        v => panic!("{v:?}"),
    };
    assert_eq!(fails(Launch::default()), "No program was chosen");
    assert_eq!(fails(Launch { program: "C:/no/such.exe".into(), ..Default::default() }), "The program was not found");
    assert_eq!(fails(Launch { program: file!().into(), ..Default::default() }), "It is not a Windows program");
    assert_eq!(fails(Launch { folder: Some("C:/no/such/folder".into()), ..launch(&WIDE, "exit") }), "The folder to start in does not exist");
    let mut arm = std::fs::read(&WIDE.path).unwrap();
    let pe = u32::from_le_bytes(arm[60..64].try_into().unwrap()) as usize;
    arm[pe + 4..pe + 6].copy_from_slice(&0xAA64u16.to_le_bytes());
    let path = WIDE.path.with_file_name(format!("arm-{}.exe", std::process::id()));
    std::fs::write(&path, arm).unwrap();
    let text = fails(Launch { program: path.clone(), ..Default::default() });
    let _ = std::fs::remove_file(path);
    assert_eq!(text, "It is a 64-bit ARM program");

    let attach = |pid| match &Run::attach(pid, vec![]).until("failure", |v| !v.alive()).status {
        Status::Failed(text) => text.clone(),
        s => panic!("{s:?}"),
    };
    assert_eq!(attach(std::process::id()), "hexed cannot debug itself");
    let mut gone = Guard(Command::new(&WIDE.path).arg("exit").spawn().unwrap());
    gone.0.wait().unwrap();
    assert_eq!(attach(gone.0.id()), "This program is not running any more");
    // No program has such a number.
    assert_eq!(attach(u32::MAX - 3), "This program is not running any more");
    let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(&WIDE, "exit") }, vec![]);
    assert_eq!(attach(r.first().pid), "Another debugger is already attached");
}

// ---- breakpoints

#[test]
fn counts_hits() {
    both(|f| {
        let r = Run::new(f, "calls", vec![Breakpoint::at(f.at("counted"))]);
        let mut v = r.first();
        for i in 1..=10 {
            assert_eq!(hit(&v), Some(1));
            assert_eq!(v.breakpoints[0].hits, i);
            assert_eq!(v.ip(), v.breakpoints[0].address);
            assert_eq!(v.stop, i);
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(90));
    });
}

#[test]
fn conditions() {
    both(|f| {
        let argument = if f.name.contains("64") { "ecx" } else { "[esp+4]" };
        let with = |c: String| Breakpoint { condition: c, ..Breakpoint::at(f.at("counted")) };
        let r = Run::new(f, "calls", vec![with(format!("{argument} == 4 || {argument} == 7")), with("hits == 0n10".into())]);
        let v = r.first();
        assert_eq!((hit(&v), hits(&v)), (Some(1), vec![5, 5]));
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), hits(&v)), (Some(1), vec![8, 8]));
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), hits(&v)), (Some(2), vec![10, 10]));
        assert_eq!(r.finish(), 90);

        // One that makes no sense says so, and stops always.
        let r = Run::new(f, "calls", vec![with("ecx = 4".into())]);
        let v = r.first();
        assert_eq!(hit(&v), Some(1));
        assert!(v.breakpoints[0].error.contains("=="), "{:?}", v.breakpoints[0]);
        // So does one that cannot be answered.
        let v = r.set(Do::ChangeBreakpoint(1, with("[1] == 4".into())));
        assert_eq!(v.breakpoints[0].error, "");
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), v.breakpoints[0].hits), (Some(1), 2));
        assert!(v.breakpoints[0].error.contains("cannot be read"), "{:?}", v.breakpoints[0]);

        // What has been looked up already counts, not the text with its names.
        let named = |answer: &str| {
            let mut b = with("Player.health == 0".into());
            b.lowered.condition = Some(Ask::parse(answer, 32).unwrap());
            b
        };
        let r = Run::new(f, "calls", vec![named("0"), named("1")]);
        let v = r.first();
        assert_eq!((hit(&v), hits(&v)), (Some(2), vec![1, 1]));
        assert!(v.breakpoints.iter().all(|b| b.error.is_empty()), "{:#?}", v.breakpoints);
    });
}

/// The first of them is asked before the program has ever stopped.
#[test]
fn conditions_with_names() {
    both(|f| {
        let (bits, ip, argument) = if f.name.contains("64") { (64, "rip", "ecx") } else { (32, "eip", "dword [esp+4]") };
        let names = |n: &str| f.exports.get(n).map(|rva| Named::In { module: f.name.clone(), rva: *rva });
        let module = f.name.to_uppercase();
        for (text, rounds) in [
            ("error == 1005".into(), vec![5]),
            (format!("{ip} == counted && thread && error == 1004 && module({ip}) == \"{module}\""), vec![4]),
            (format!("arg(1) & ffffffff == 7 && {argument} == 7"), vec![7]),
            // Of the stop before, a condition knows the registers and the top of the stack.
            (format!("hits == 3 || changed({argument}) && error == 1006"), vec![2, 6]),
            ("module(0) == \"x\"".into(), vec![]),
        ] {
            let mut b = Breakpoint { condition: text.clone(), ..Breakpoint::at(f.at("counted")) };
            b.lowered.condition = Some(Ask::parse(&text, bits).unwrap().lower(&names).unwrap());
            let r = Run::new(f, "errors", vec![b]);
            let (mut v, mut stops) = (r.first(), vec![]);
            while v.alive() {
                assert_eq!((hit(&v), v.breakpoints[0].error.as_str()), (Some(1), ""), "{text}");
                stops.push(v.breakpoints[0].hits - 1);
                v = r.next(Do::Continue);
            }
            assert_eq!((stops, &v.status), (rounds, &Status::Exited(16)), "{bits} bits: {text}");
        }
    });
}

#[test]
fn many_false_conditions() {
    let r = Run::new(&WIDE, "many", vec![Breakpoint { condition: "rcx == ffffffff".into(), ..Breakpoint::at(WIDE.at("counted")) }]);
    let start = Instant::now();
    assert_eq!(r.end(), 3);
    assert_eq!(hits(&r.session.view()), [3000]);
    println!("a breakpoint that does not stop costs {:?}", start.elapsed() / 3000);
}

#[test]
fn once_disabled_and_changed() {
    both(|f| {
        let once = Breakpoint { once: true, ..Breakpoint::at(f.at("counted")) };
        let off = Breakpoint { enabled: false, ..Breakpoint::at(f.at("counted")) };
        let r = Run::new(f, "calls", vec![once, off.clone()]);
        let v = r.first();
        assert_eq!(hit(&v), Some(1));
        assert_eq!(v.breakpoints.iter().map(|b| b.id).collect::<Vec<_>>(), [2]);
        r.set(Do::ChangeBreakpoint(2, Breakpoint { enabled: true, ..off }));
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), v.breakpoints[0].hits), (Some(2), 1));
        let v = r.set(Do::AddBreakpoint(Breakpoint::at(f.at("counted"))));
        assert_eq!(v.breakpoints[1].id, 3);
        r.set(Do::RemoveBreakpoint(2));
        let v = r.next(Do::Continue);
        assert_eq!(hit(&v), Some(3));
        r.set(Do::RemoveBreakpoint(3));
        assert_eq!(r.finish(), 90);
    });
}

#[test]
fn hidden_from_readers() {
    both(|f| {
        let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(f, "steps") }, vec![Breakpoint::at(f.at("sequence")), Breakpoint::at(f.plus("sequence", 2))]);
        let v = r.first();
        let at = address(&v, &f.at("sequence"));
        assert_eq!(r.read::<5>(at), [0x31, 0xC0, 0xFF, 0xC0, 0xE8]);
        // Turn `inc eax` into `mov al, 9` around both breakpoints; they stay.
        r.set(Do::Write(at, vec![0x90, 0x90, 0xB0, 0x09]));
        assert_eq!(r.read::<5>(at), [0x90, 0x90, 0xB0, 0x09, 0xE8]);
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), v.ip()), (Some(1), Some(at)));
        r.set(Do::SetRegister(if f.name.contains("64") { "rax" } else { "EAX" }.into(), 0));
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), v.ip()), (Some(2), Some(at + 2)));
        r.set(Do::RemoveBreakpoint(1));
        r.set(Do::RemoveBreakpoint(2));
        assert_eq!(r.read::<5>(at), [0x90, 0x90, 0xB0, 0x09, 0xE8]);
        // 9 + 4 is not 5, so the program runs into its own `int3`.
        let v = r.next(Do::Continue);
        assert_eq!((&v.status, v.ip(), accumulator(&v)), (&Status::Stopped(Reason::Trap), Some(at + 0x11), 13));
        // Behind it comes the function that adds 4.
        assert_eq!(r.finish(), 17);
    });
}

#[test]
fn hardware_breakpoints() {
    both(|f| {
        let r = Run::new(f, "calls", vec![Breakpoint { trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.at("counted")) }]);
        let mut v = r.first();
        for i in 1..=10 {
            assert_eq!((hit(&v), v.ip(), v.breakpoints[0].hits), (Some(1), v.breakpoints[0].address, i));
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(90));
    });
}

#[test]
fn watchpoints() {
    both(|f| {
        let on = |trigger| Breakpoint { trigger, ..Breakpoint::at(f.at("watched")) };
        let r = Run::new(f, "watch", vec![on(Trigger::Write(4))]);
        let writer = |v: &View| {
            let at = address(v, &f.at("write_watched"));
            assert!((at..at + 32).contains(&v.ip().unwrap()), "{:X?} is not in {at:X}", v.ip());
        };
        let mut v = r.first();
        let main = v.thread;
        for value in [1, 2, 3, 77] {
            assert_eq!(hit(&v), Some(1), "{:?}", v.status);
            writer(&v);
            assert_eq!(r.read::<4>(v.breakpoints[0].address.unwrap()), [value, 0, 0, 0]);
            // The last one comes from a thread that did not exist when the breakpoint was made.
            assert_eq!(v.thread == main, value != 77);
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(79));

        // Reads count too, here the one between the writes and the one at the end.
        let r = Run::new(f, "watch", vec![on(Trigger::ReadWrite(4))]);
        assert_eq!(hit(&r.first()), Some(1));
        let mut n = 1;
        while hit(&r.next(Do::Continue)).is_some() {
            n += 1;
        }
        assert_eq!(n, 6);

        // Eight bytes at once, which a 32-bit program writes in two goes.
        let r = Run::new(f, "wide", vec![Breakpoint { trigger: Trigger::Write(8), ..Breakpoint::at(f.at("ready")) }, Breakpoint::at(f.at("marker"))]);
        let mut v = r.first();
        while hit(&v) == Some(1) {
            v = r.next(Do::Continue);
        }
        assert_eq!((hit(&v), v.breakpoints[0].hits), (Some(2), if f.name.contains("64") { 2 } else { 4 }));

        // Five do not fit, and a crooked address does not work.
        let mut many = vec![on(Trigger::Write(4)); 5];
        many[1].place = f.plus("watched", 1);
        many.push(on(Trigger::Write(3)));
        let r = Run::new(f, "watch", many);
        let v = r.first();
        let errors: Vec<_> = v.breakpoints.iter().map(|b| b.error.split(' ').next().unwrap()).collect();
        assert_eq!(errors, ["", "The", "", "", "", "A"], "{:#?}", v.breakpoints);
        assert_eq!(hits(&v), [1, 0, 1, 1, 1, 0]);
    });
}

#[test]
fn threads_do_not_slip_past() {
    both(|f| {
        let never = |name: &str| Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(f.at(name)) };
        let r = Run::new(f, "threads", vec![never("storm"), Breakpoint { trigger: Trigger::ExecuteHardware, ..never("quiet_storm") }]);
        assert_eq!(r.end(), 1);
        assert_eq!(hits(&r.session.view()), [2400, 2400]);
    });
}

#[test]
fn stops_in_a_storm() {
    both(|f| {
        let r = Run::new(f, "threads", vec![Breakpoint::at(f.at("storm"))]);
        let mut v = r.first();
        for i in 1..=200 {
            assert_eq!((hit(&v), v.breakpoints[0].hits), (Some(1), i));
            // Mix in steps, which must stay on their thread.
            if i % 3 == 0 {
                let id = v.thread;
                let w = r.next(Do::StepInto);
                assert_eq!((&w.status, w.thread), (&Status::Stopped(Reason::Step), id));
                assert_ne!(w.ip(), v.ip());
            }
            v = r.next(Do::Continue);
        }
        r.set(Do::RemoveBreakpoint(1));
        assert_eq!(r.finish(), 1);
    });
}

#[test]
fn pauses_in_a_storm() {
    both(|f| {
        let never = |name: &str, trigger| Breakpoint { condition: "hits == 0".into(), trigger, ..Breakpoint::at(f.at(name)) };
        let r = Run::new(f, "threads", vec![never("storm", Trigger::Execute), never("quiet_storm", Trigger::ExecuteHardware)]);
        let mut pauses = 0;
        // Each time only a few hits happen in between.
        while pauses < 150 && r.session.view().alive() {
            let v = r.next(Do::Pause);
            if !v.stopped() {
                break;
            }
            pauses += 1;
            assert_eq!(v.status, Status::Stopped(Reason::Pause));
            let w = r.next(Do::StepInto);
            assert!(!w.alive() || matches!(w.status, Status::Stopped(Reason::Step)), "{:?}", w.status);
            r.session.send(Do::Continue);
        }
        assert_eq!(r.end(), 1);
        assert_eq!(hits(&r.session.view()), [2400, 2400]);
        println!("{}: paused {pauses} times", f.name);
    });
}

/// The step ends when the call does, which needs the other threads.
#[test]
fn step_from_inside_a_system_call() {
    both(|f| {
        // The main thread waits for the one that stops here.
        let r = Run::new(f, "relay", vec![Breakpoint::at(f.at("storm"))]);
        let v = r.first();
        let main = v.threads[0].id;
        assert_ne!(v.thread, main);
        let v = r.set(Do::SelectThread(main));
        let ip = v.ip();
        let start = Instant::now();
        r.session.send(Do::StepInto);
        let v = r.until("the wait to be over", |w| w.stop > v.stop || !w.alive());
        assert_eq!((&v.status, v.thread), (&Status::Stopped(Reason::Step), main));
        assert_ne!(v.ip(), ip);
        println!("{}: a step out of a wait took {:?}", f.name, start.elapsed());
        assert_eq!(r.finish(), 6);
    });
}

/// Every thread that sleeps does so inside the system call that the breakpoint is on.
#[test]
fn breakpoint_on_a_system_call() {
    // On a single processor whoever holds the others until its own call is over holds them for good.
    for what in ["wait", "one"] {
        many_system_calls(what);
    }
}

fn many_system_calls(what: &str) {
    let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(&WIDE, what) }, vec![]);
    let v = r.first();
    let ntdll = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case("ntdll.dll")).unwrap();
    let start = ntdll.base + exports(&ntdll.path)["NtDelayExecution"];
    let code: [u8; 32] = r.read(start);
    let at = start + code.windows(2).position(|c| c == [0x0F, 0x05]).unwrap() as u64;
    r.set(Do::AddBreakpoint(Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(Place::Address(at)) }));
    r.set(Do::Continue);
    let v = r.until("many calls", |v| v.breakpoints[0].hits > 60);
    r.session.send(Do::Write(address(&v, &WIDE.at("go_on")), vec![1]));
    assert_eq!(r.end(), 33);
}

#[test]
fn breakpoint_on_a_fault() {
    both(|f| {
        // Find the instruction first, then stop on it.
        let r = Run::new(f, "fault", vec![]);
        let v = r.first();
        let at = v.place(v.ip().unwrap());
        drop(r);
        let r = Run::new(f, "fault", vec![Breakpoint::at(at)]);
        let v = r.first();
        assert_eq!(hit(&v), Some(1));
        let v = r.next(Do::Continue);
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { .. })), "{:?}", v.status);
        r.session.send(Do::ContinueWithException);
        assert_eq!(r.end(), 44);
        assert_eq!(hits(&r.session.view()), [1]);
    });
}

#[test]
fn breakpoints_come_and_go_while_running() {
    both(|f| {
        let r = Run::new(f, "wait", vec![]);
        r.until("running", |v| v.status == Status::Running || v.threads.len() > 1);
        for round in 0..15 {
            let place = if round % 2 == 0 { Trigger::Execute } else { Trigger::ExecuteHardware };
            let v = r.next(Do::AddBreakpoint(Breakpoint { trigger: place, ..Breakpoint::at(f.at("counted")) }));
            let id = v.breakpoints.first().map(|b| b.id);
            assert!(id.is_some() && hit(&v) == id, "round {round}: {id:?}, {:?}\n{:#?}", v.status, r.log());
            let id = id.unwrap();
            r.session.send(Do::Continue);
            r.session.send(Do::RemoveBreakpoint(id));
            r.until("it is gone", |v| v.breakpoints.is_empty());
            if r.session.view().stopped() {
                r.set(Do::Continue);
            }
        }
        r.until("it runs", |v| v.status == Status::Running);
        let at = address(&r.session.view(), &f.at("go_on"));
        r.session.send(Do::Write(at, vec![1]));
        assert_eq!(r.end(), 33);
    });
}

/// To work out the place the engine has to ask a thread that is running.
#[test]
fn a_path_set_while_running() {
    both(|f| {
        let r = Run::new(f, "wait", vec![Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(f.at("counted")) }]);
        r.wait_for_flag(f, "ready");
        let v = r.session.view();
        let (go_on, far) = (address(&v, &f.at("go_on")), address(&v, &f.at("chain_a")));
        for _ in 0..60 {
            r.session.send(Do::AddBreakpoint(Breakpoint::at(Place::Path(format!("{far:X}")))));
            let v = r.until("it is there", |v| v.breakpoints.len() > 1 || !v.alive());
            // Long enough for the thread to run into the other one.
            std::thread::sleep(Duration::from_millis(3));
            let new = v.breakpoints.last().unwrap();
            assert_eq!(new.address, Some(far), "{new:?}\n{:#?}", r.log());
            r.session.send(Do::RemoveBreakpoint(new.id));
            r.until("it is gone", |v| v.breakpoints.len() == 1);
        }
        r.session.send(Do::Write(go_on, vec![1]));
        let v = r.until("the end", |v| !v.alive() || v.stopped());
        assert_eq!(v.status, Status::Exited(33), "{:#?}", r.log());
    });
}

#[test]
fn modules_that_come_and_go() {
    both(|f| {
        let system = if f.name.contains("64") { "System32" } else { "SysWOW64" };
        let rva = exports(Path::new(&format!(r"C:\Windows\{system}\version.dll")))["GetFileVersionInfoSizeW"];
        let r = Run::new(f, "reload", vec![Breakpoint::at(Place::Module("VERSION.dll".into(), rva))]);
        let mut v = r.first();
        for i in 1..=3 {
            assert_eq!((hit(&v), v.breakpoints[0].hits), (Some(1), i));
            assert_eq!(v.module_at(v.ip().unwrap()).unwrap().name.to_lowercase(), "version.dll");
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(5));
        assert_eq!(r.log().iter().filter(|l| l.to_lowercase().contains("unloaded version.dll")).count(), 3);
    });
}

/// Known by name, and there before anything in the module runs.
#[test]
fn exports_before_their_module_loads() {
    both(|f| {
        let named = |module: &str, name: &str| Breakpoint::at(Place::Export(module.into(), name.into()));
        // The second is really in KernelBase.dll, and Windows alone knows that the third is too.
        let r = Run::new(f, "reload", vec![named("VERSION.dll", "GetFileVersionInfoSizeW"), named("kernel32.dll", "HeapAlloc"), named("kernel32.dll", "AddDllDirectory"), named("ntdll.dll", "NoSuchThing"), named("never.dll", "x")]);
        r.session.send(Do::ChangeBreakpoint(2, Breakpoint { enabled: false, ..named("kernel32.dll", "HeapAlloc") }));
        let mut v = r.first();
        let at = |module: &str, name: &str| {
            let m = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case(module)).unwrap();
            Some(m.base + exports(&m.path)[name])
        };
        assert_eq!(v.breakpoints[1].address, at("ntdll.dll", "RtlAllocateHeap"));
        assert_eq!(v.breakpoints[2].address, at("KernelBase.dll", "AddDllDirectory"));
        assert!(v.breakpoints[3].address.is_none() && v.breakpoints[3].error.contains("no export"), "{:?}", v.breakpoints[3]);
        assert_eq!((v.breakpoints[4].address, v.breakpoints[4].error.as_str()), (None, ""));
        for i in 1..=3 {
            assert_eq!((hit(&v), v.breakpoints[0].hits), (Some(1), i));
            assert_eq!(v.module_at(v.ip().unwrap()).unwrap().name.to_lowercase(), "version.dll");
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(5));
    });
}

/// A place that has to be worked out is looked at again when a module loads and at every stop.
#[test]
fn places_that_are_worked_out() {
    both(|f| {
        let path = |at: u64| Breakpoint::at(Place::Path(format!("{at:X}")));
        let system = if f.name.contains("64") { "System32" } else { "SysWOW64" };
        let rva = exports(Path::new(&format!(r"C:\Windows\{system}\version.dll")))["GetFileVersionInfoSizeW"];
        let r = Run::new(f, "reload", vec![Breakpoint::at(Place::Module("version.dll".into(), rva))]);
        let at = r.first().ip().unwrap();
        drop(r);
        // Windows keeps a library where it once was.
        let r = Run::new(f, "reload", vec![path(at)]);
        let mut v = r.first();
        for i in 1..=3 {
            assert_eq!((hit(&v), v.ip(), v.breakpoints[0].hits), (Some(1), Some(at), i));
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(5));

        let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(f, "steps") }, vec![]);
        let at = address(&r.first(), &f.at("sequence"));
        let v = r.set(Do::AddBreakpoint(path(at)));
        assert_eq!(v.breakpoints[0].address, Some(at));
        let v = r.set(Do::AddBreakpoint(Breakpoint::at(Place::Path("nonsense !".into()))));
        assert!(v.breakpoints[1].address.is_none() && !v.breakpoints[1].error.is_empty());
        assert_eq!(hit(&r.next(Do::Continue)), Some(1));
        assert_eq!(r.finish(), 5);
    });
}

/// What the engine knows when such a place or a condition with its names looked up is asked.
#[test]
fn questions_are_answered() {
    if Ask::parse("[1]", 64).is_err() {
        return println!("NOT TESTED: what the engine answers, because `Ask` only reads numbers so far");
    }
    both(|f| {
        let (bits, ax, sp) = if f.name.contains("64") { (64, "rax", "rsp") } else { (32, "eax", "esp") };
        let place = |text: String| Breakpoint::at(Place::Path(text));
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence")), place(format!("{}+{:X}", f.name, f.exports["sequence"] + 9))]);
        let behind = address(&r.first(), &f.plus("sequence", 9));
        assert_eq!(r.session.view().breakpoints[1].address, Some(behind));
        // The return address, which is another one inside the call.
        let v = r.set(Do::AddBreakpoint(place(format!("[{sp}]"))));
        assert_eq!(v.breakpoints[2].address, Some(v.frames[0].ret));
        for _ in 0..3 {
            r.next(Do::StepInto);
        }
        assert_eq!(r.session.view().breakpoints[2].address, Some(behind));

        for (text, stops) in [(format!("changed({ax})"), true), ("thread == 0".into(), false), ("error == 0".into(), true), (format!("module({ax}) == \"x\""), false), ("hits == 1".into(), true)] {
            let r = Run::new(f, "steps", vec![Breakpoint::at(f.plus("sequence", 2))]);
            r.first();
            let mut b = Breakpoint::at(f.plus("sequence", 9));
            b.lowered.condition = Some(Ask::parse(&text, bits).unwrap());
            r.set(Do::AddBreakpoint(b));
            let v = r.next(Do::Continue);
            assert_eq!(hit(&v), stops.then_some(2), "{text}: {:?}", v.breakpoints);
        }
    });
}

/// What was seen is kept by build, so memory has to say the same as the file.
#[test]
fn builds_agree_with_the_files() {
    both(|f| {
        let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(f, "exit") }, vec![]);
        let v = r.first();
        let builds: Vec<_> = v.modules.iter().map(|m| (m, image::parse(&std::fs::read(&m.path).unwrap()).unwrap().build)).collect();
        assert!(builds.len() >= 3);
        for (m, build) in &builds {
            assert!(build.is_some() && m.build == *build, "{}: {:X?} in memory, {build:X?} in the file", m.name, m.build);
        }
        assert!(builds[0].1.as_ref().unwrap().debug.is_some(), "the fixture has a PDB");
    });
}

/// The fields that the loader slides are found in memory as in the file, and explain what differs.
#[test]
fn relocated_fields_are_known() {
    both(|f| {
        let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(f, "exit") }, vec![]);
        let v = r.first();
        let m = &v.modules[0];
        let raw = std::fs::read(&m.path).unwrap();
        let img = image::parse(&raw).unwrap();
        let file = |rva: u64, out: &mut [u8]| {
            let at = if rva < 0x400 { Some(rva) } else { img.va_to_offset(img.base + rva) };
            let Some(from) = at.and_then(|at| raw.get(at as usize..)) else { return 0 };
            let n = from.len().min(out.len());
            out[..n].copy_from_slice(&from[..n]);
            n
        };
        let memory = r.session.memory();
        let live = |rva: u64, out: &mut [u8]| memory.read(m.base + rva, out);
        let fields = image::relocations(&live);
        assert_eq!(fields, image::relocations(&file));
        assert!(fields.len() > 100);
        let read = |from: &dyn Fn(u64, &mut [u8]) -> usize, (rva, size): (u32, u8)| {
            let mut b = [0; 8];
            assert_eq!(from(rva as u64, &mut b[..size as usize]), size as usize);
            u64::from_le_bytes(b)
        };
        let slide = m.base.wrapping_sub(img.base);
        for s in img.sections.iter().filter(|s| !s.write) {
            for &x in fields.iter().filter(|x| s.range().contains(&img.va_to_offset(img.base + x.0 as u64).unwrap_or(u64::MAX))) {
                let mask = u64::MAX >> (64 - 8 * x.1 as u32);
                let (there, here) = (read(&file, x), read(&live, x));
                // Windows itself fills in the guard's functions.
                assert!(here == there.wrapping_add(slide) & mask || (img.base + 0..).contains(&there) && m.base + m.size < here, "{x:X?}: {there:X} {here:X}");
            }
        }
    });
}

/// Facts are taken once, in order, each with its place.
#[test]
fn the_stream() {
    both(|f| {
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
        let v = r.first();
        let b = r.session.take();
        assert!(b.entries.windows(2).all(|w| w[0].seq < w[1].seq && w[0].micros <= w[1].micros), "{:#?}", b.entries);
        assert_eq!((b.dropped, b.lost_stops, b.stops.len()), (0, 0, 1));
        for m in v.modules.iter() {
            let loaded = |e: &&dbg::Entry| e.what == What::Module { loaded: true } && e.at.address(&b.modules) == m.base;
            assert_eq!(b.entries.iter().filter(loaded).count(), 1, "{}", m.name);
        }
        assert!(b.modules.iter().any(|m| m.name == f.name));
        r.finish();
    });
}

/// A step says what it did, and a step over a call what it was given and gave back.
#[test]
fn steps_give_facts() {
    both(|f| {
        let wide = f.name.contains("64");
        // What is told until the next stop, without the arrival itself.
        let told = |r: &Run, c: Do| {
            r.session.take();
            let v = r.next(c);
            assert!(v.stopped());
            (r.session.take().entries, v)
        };
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.plus("sequence", 9))]);
        r.first();
        assert!(told(&r, Do::StepInto).0.is_empty(), "a comparison says nothing");
        let (e, v) = told(&r, Do::StepInto);
        assert_eq!(e.iter().map(|e| &e.what).collect::<Vec<_>>(), [&What::Branch { taken: false }]);
        assert_eq!((e[0].at.address(&v.modules), e[0].stop, e[0].thread), (address(&v, &f.plus("sequence", 0xC)), v.stop, v.thread));
        // Once more, the other way.
        let ip = if wide { "rip" } else { "eip" };
        r.set(Do::SetRegister(ip.into(), address(&v, &f.plus("sequence", 0xC)) as u128));
        r.set(Do::SetRegister("zf".into(), 0));
        let (e, v) = told(&r, Do::StepInto);
        assert_eq!((e.len(), &e[0].what, e[0].changed), (1, &What::Branch { taken: true }, true));
        assert_eq!(v.ip().unwrap(), address(&v, &f.plus("sequence", 0x10)));

        let r = Run::new(f, "watch", vec![Breakpoint::at(f.at("write_watched"))]);
        r.first();
        r.next(Do::Continue);
        let mut seen = vec![];
        for _ in 0..if wide { 1 } else { 2 } {
            seen.extend(told(&r, Do::StepInto).0);
        }
        let access = seen.iter().map(|e| &e.what).find(|w| matches!(w, What::Access { write: true, .. })).expect("it writes");
        let What::Access { size, address: to, to: spot, base, frame, old, new, writer, .. } = access else { unreachable!() };
        let v = r.session.view();
        assert_eq!((*size, *to, *base, *frame, *old, *new, *writer), (4, address(&v, &f.at("watched")), None, None, Some(1), 2, dbg::Writer::Known));
        assert_eq!(spot.unwrap().address(&v.modules), *to);
        if !wide {
            // The argument, which is read first.
            let What::Access { write: false, base: Some((4, 4)), frame: Some(4), new: 2, .. } = seen[0].what else { panic!("{:#?}", seen[0]) };
        }

        // The call that leads to `chain_b`.
        let r = Run::new(f, "chain", vec![Breakpoint::at(f.at("chain_b"))]);
        let v = r.first();
        let call = v.place(v.frames[0].ret - 5);
        drop(r);
        let r = Run::new(f, "chain", vec![Breakpoint::at(call.clone())]);
        let v = r.first();
        assert_eq!(v.ip(), Some(address(&v, &call)));
        let (e, v) = told(&r, Do::StepOver);
        assert_eq!(v.status, Status::Stopped(Reason::Step));
        let [made, back] = &e[..] else { panic!("{e:#?}") };
        let What::Call { to, name, args, kinds, .. } = &made.what else { panic!("{made:#?}") };
        assert_eq!((to.address(&v.modules), name.as_deref(), args[0] as u32), (address(&v, &f.at("chain_b")), Some("chain_b"), 2));
        assert!(kinds[0].has(Kinds::SMALL));
        let What::Return { call, value, kind, .. } = back.what else { panic!("{back:#?}") };
        assert_eq!((call, value as u32, back.at), (made.seq, 3, made.at));
        assert!(kind.has(Kinds::SMALL) && made.stop == v.stop && back.stop == v.stop);
        r.finish();
    });
}

/// What led to a stop carries its number, and what follows that of the stop it follows.
#[test]
fn entries_know_their_stop() {
    both(|f| {
        let r = Run::new(f, "swallow", vec![]);
        assert_eq!(r.first().stop, 1);
        assert_eq!(r.next(Do::Continue).status, Status::Exited(9));
        let b = r.session.take();
        let threw = b.entries.iter().find(|e| matches!(e.what, What::Threw { code: 0xE0001234, .. })).unwrap();
        assert_eq!((threw.stop, b.stops[0].stop), (1, 1));
        let said = |s: &str| b.entries.iter().find(|e| matches!(&e.what, What::Said(t) if t == s)).unwrap();
        assert!(said("after").changed, "the user took an exception away from the program");
        assert!(said("later").changed == said("after").changed || !said("later").changed);
    });
}

/// Nobody looks for a long time: what waits stays small, the oldest go, and that is counted.
#[test]
fn long_texts_do_not_pile_up() {
    both(|f| {
        let r = Run::new(f, "long", vec![]);
        assert_eq!(r.end(), 9);
        let b = r.session.take();
        let text: usize = b.entries.iter().map(|e| e.text()).sum();
        assert!((8 << 20..=16 << 20).contains(&text) && b.text == text, "{text}");
        assert!(b.dropped > 1000);
        assert_eq!(b.dropped + b.entries.len() as u64, b.entries.last().unwrap().seq + 1);
        assert!(b.entries.iter().any(|e| matches!(&e.what, What::Said(t) if t == "the last")));
    });
}

/// The map of the memory is by far the largest part of a stop, and hardly ever changes.
#[test]
fn stops_share_their_map() {
    both(|f| {
        let r = Run::new(f, "calls", vec![Breakpoint::at(f.at("counted"))]);
        r.first();
        for _ in 0..5 {
            r.next(Do::Continue);
        }
        let stops = r.session.take().stops;
        assert_eq!(stops.len(), 6);
        // The first steps of a program still map something now and then.
        let shared = stops.iter().zip(stops.iter().skip(1)).filter(|(a, b)| Arc::ptr_eq(&a.regions, &b.regions)).count();
        let equal = stops.iter().zip(stops.iter().skip(1)).filter(|(a, b)| a.regions == b.regions).count();
        assert!(shared == equal && shared >= 3, "{shared} shared of {equal}");
    });
}

// ---- recording

fn record(steps: u32) -> Do {
    Do::Record(RecordAsk { steps, bytes: 1 << 20, millis: 10_000, own: vec![] })
}

/// Some steps end at an address instead of a trap: behind a system call, and wherever the processor
/// loses the trap flag. They are steps like any other.
#[test]
fn a_recording_goes_through_system_calls() {
    both(|f| {
        let r = Run::new(f, "event", vec![Breakpoint::at(f.at("sets_event"))]);
        let base = r.first().ip().unwrap();
        let v = r.next(record(3000));
        assert_eq!(v.status, Status::Stopped(Reason::Recorded(Ended::Steps)));
        let made = r.session.recording().unwrap();
        assert_eq!((made.len(), made.ip(0), made.ended()), (3000, base, &Ended::Steps));
        if f.name.contains("64") {
            let calls: Vec<_> = (0..made.len() - 1).filter(|i| r.read::<2>(made.ip(*i)) == [0x0F, 0x05]).collect();
            assert!(calls.len() >= 2 && calls.iter().all(|i| made.ip(i + 1) == made.ip(*i) + 2), "{calls:?}");
        }
        assert_eq!(r.finish(), 9);
    });
}

/// Whatever takes the thread away or stops it ends the recording, and none is ever left behind.
#[test]
fn what_ends_a_recording() {
    both(|f| {
        let ended = |r: &Run| r.session.recording().expect("a recording").ended().clone();
        // A breakpoint, which is counted once.
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence")), Breakpoint::at(f.plus("sequence", 9))]);
        let v = r.first();
        let base = v.ip().unwrap();
        let v = r.next(record(1000));
        assert_eq!((hit(&v), hits(&v)), (Some(2), vec![1, 1]));
        let made = r.session.recording().unwrap();
        assert_eq!((0..made.len()).map(|i| made.ip(i) - base).collect::<Vec<_>>(), [0, 2, 4, 0x11, 0x14]);
        assert_eq!(made.ended(), &Ended::Breakpoint(2, v.thread));
        assert_eq!(r.finish(), 5);

        let r = Run::new(f, "fault", vec![Breakpoint::at(f.at("bad_read"))]);
        r.first();
        assert!(matches!(r.next(record(1000)).status, Status::Stopped(Reason::Exception { .. })));
        assert_eq!(ended(&r), Ended::Exception(0xC0000005));

        let r = Run::new(f, "wait", vec![Breakpoint::at(f.at("counted"))]);
        r.first();
        r.set(Do::RemoveBreakpoint(1));
        r.session.send(record(u32::MAX));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(r.next(Do::Pause).status, Status::Stopped(Reason::Pause));
        assert_eq!(ended(&r), Ended::Asked);

        // The program goes on when the thread that was recorded is over.
        let r = Run::new(f, "end_thread", vec![Breakpoint::at(f.at("marker"))]);
        r.first();
        assert_eq!(r.next(record(u32::MAX)).status, Status::Exited(8));
        assert_eq!(ended(&r), Ended::Lost("The thread has ended".into()));

        let r = Run::new(f, "wait", vec![Breakpoint::at(f.at("counted"))]);
        r.first();
        r.set(Do::RemoveBreakpoint(1));
        r.session.send(record(u32::MAX));
        std::thread::sleep(Duration::from_millis(100));
        r.session.send(Do::Stop);
        r.end();
        assert!(matches!(ended(&r), Ended::Lost(_)), "{:?}", ended(&r));
    });
}

/// A step onto an instruction that throws ends where Windows brings the exception to its handlers, also
/// when a row says not to stop for it.
#[test]
fn steps_into_handlers() {
    both(|f| {
        let row = |code, then| Breakpoint { trigger: Trigger::Throw(code), then, ..Breakpoint::at(Place::Anywhere) };
        let thrown = |r: &Run, v: &View| {
            let handler = address(v, &Place::Module("ntdll.dll".into(), exports(&v.modules.iter().find(|m| m.name == "ntdll.dll").unwrap().path)["KiUserExceptionDispatcher"]));
            assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(handler)), "{} {:#?}", f.name, r.log());
            // It goes on from there like anywhere else.
            assert_eq!(r.next(Do::StepInto).status, Status::Stopped(Reason::Step));
        };
        for (code, then) in [(0, Then::Pass), (0, Then::Log), (0xC000_0005, Then::Pass)] {
            let r = Run::new(f, "fault", vec![Breakpoint::at(f.at("bad_read")), row(code, then)]);
            let mut v = r.first();
            for _ in 0..3 {
                v = r.next(Do::StepInto);
                if v.module_at(v.ip().unwrap()).unwrap().name != f.name {
                    break;
                }
            }
            thrown(&r, &v);
            assert_eq!(r.finish(), 44);
        }
        for then in [Then::Pass, Then::Log] {
            let r = Run::new(f, "int3", vec![Breakpoint::at(f.at("own_int3")), row(0x8000_0003, then)]);
            let mut v = r.first();
            for _ in 0..30 {
                v = r.next(Do::StepInto);
                if !v.alive() || v.module_at(v.ip().unwrap()).unwrap().name != f.name {
                    break;
                }
            }
            thrown(&r, &v);
            assert_eq!(r.finish(), 10);
        }
        // What a function throws and handles that a step runs over is no matter of the step.
        let r = Run::new(f, "fault", vec![Breakpoint::at(f.at("handled_fault")), row(0, Then::Pass)]);
        let back = r.first().sp().unwrap();
        let back = if f.name.contains("64") { u64::from_le_bytes(r.read(back)) } else { u32::from_le_bytes(r.read(back)) as u64 };
        let v = r.next(Do::StepOut);
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(back)));
        assert_eq!(r.finish(), 44);
        // By line it is no different.
        let r = Run::new(f, "fault", vec![Breakpoint::at(f.at("bad_read")), row(0, Then::Pass)]);
        let at = r.first().ip().unwrap();
        thrown(&r, &r.next(Do::StepWithin { ranges: vec![at..at + 16], into: None }));
        assert_eq!(r.finish(), 44);
    });
}

#[test]
fn unpacked_code() {
    both(|f| {
        let r = Run::new(f, "unpack", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let code = u64::from_le_bytes(r.read(address(&v, &f.at("ready"))));
        r.set(Do::AddBreakpoint(Breakpoint::at(Place::Address(code))));
        let v = r.next(Do::Continue);
        assert_eq!(hit(&v), Some(1));
        // The program has written over it, which readers see, and it is in place again.
        assert_eq!(r.read::<6>(code), [0xB8, 0x2A, 0, 0, 0, 0xC3]);
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), v.ip()), (Some(2), Some(code)));
        assert_eq!(r.finish(), 42);
    });
}

#[test]
fn places_without_code() {
    let r = Run::start(Launch { first_stop: FirstStop::Entry, ..launch(&WIDE, "exit") }, vec![Breakpoint::at(Place::Address(0x10)), Breakpoint::at(WIDE.at("watched")), Breakpoint::at(Place::Module("later.dll".into(), 0))]);
    let v = r.first();
    assert_eq!(v.breakpoints[0].error, "Nothing is mapped at this address");
    assert_eq!(v.breakpoints[1].error, "This address does not hold code");
    assert_eq!((v.breakpoints[2].address, v.breakpoints[2].error.as_str()), (None, ""));
    assert_eq!(r.finish(), 7);
}

// ---- stepping

#[test]
fn steps() {
    both(|f| {
        for with_breakpoints in [false, true] {
            let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
            let v = r.first();
            let base = v.ip().unwrap();
            if with_breakpoints {
                // One on every instruction must not change where steps go.
                for at in [2, 4, 9, 0xC, 0xE, 0xF, 0x11, 0x14] {
                    r.session.send(Do::AddBreakpoint(Breakpoint::at(f.plus("sequence", at))));
                }
                r.until("they are in", |v| v.breakpoints.len() == 9);
            }
            for at in [2, 4, 0x11, 0x14, 9, 0xC, 0xE, 0xF] {
                let v = r.next(Do::StepInto);
                assert_eq!(v.ip(), Some(base + at));
                assert_eq!(hit(&v).is_some(), with_breakpoints, "{:?}", v.status);
            }
            if with_breakpoints {
                assert_eq!(hits(&r.session.view()), [1; 9]);
            }
            let v = r.next(Do::StepInto);
            assert!(!(base..base + 0x20).contains(&v.ip().unwrap()));
            assert_eq!(r.finish(), 5);
        }

        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
        let base = r.first().ip().unwrap();
        for at in [2, 4, 9, 0xC, 0xE, 0xF] {
            let v = r.next(Do::StepOver);
            assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(base + at)));
        }
        assert_eq!(r.finish(), 5);

        // A breakpoint on the call itself, and one inside what is stepped over.
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.plus("sequence", 4))]);
        r.first();
        let v = r.next(Do::StepOver);
        assert_eq!(v.status, Status::Stopped(Reason::Step));
        assert_eq!(v.ip().unwrap(), address(&v, &f.plus("sequence", 9)));
        assert_eq!(r.finish(), 5);
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.plus("sequence", 4)), Breakpoint::at(f.plus("sequence", 0x14))]);
        r.first();
        let v = r.next(Do::StepOver);
        assert_eq!(hit(&v), Some(2));
        let v = r.next(Do::StepOut);
        assert_eq!((&v.status, v.ip().unwrap()), (&Status::Stopped(Reason::Step), address(&v, &f.plus("sequence", 9))));
        assert_eq!(r.finish(), 5);
    });
}

/// `call` to the next instruction and `pop` is how code finds out where it is.
#[test]
fn step_over_a_call_to_the_next() {
    both(|f| {
        let r = Run::new(f, "where", vec![Breakpoint::at(f.at("where_am_i"))]);
        let base = r.first().ip().unwrap();
        for at in [5, 6, 8] {
            let v = r.next(Do::StepOver);
            assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(base + at)));
        }
        assert_eq!(r.finish(), 13);
    });
}

#[test]
fn queued_steps() {
    both(|f| {
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
        let v = r.first();
        for _ in 0..5 {
            r.session.send(Do::StepInto);
        }
        let v = r.until("five steps", |w| w.stop == v.stop + 5);
        assert_eq!(v.ip().unwrap(), address(&v, &f.plus("sequence", 9)));
        // Keys pressed before a breakpoint do not carry on behind it.
        r.set(Do::AddBreakpoint(Breakpoint::at(f.plus("sequence", 0xC))));
        for _ in 0..3 {
            r.session.send(Do::StepInto);
        }
        std::thread::sleep(Duration::from_millis(300));
        let v = r.session.view();
        assert_eq!((hit(&v), v.ip().unwrap()), (Some(2), address(&v, &f.plus("sequence", 0xC))));
        // Nobody looked in between, and still every stop is there.
        let stops = r.session.take().stops;
        assert_eq!(stops.iter().map(|p| p.stop).collect::<Vec<_>>(), (1..=v.stop).collect::<Vec<_>>());
        assert_eq!(stops[1].reason, Reason::Step);
        let ip = if v.arch == Arch::X64 { "rip" } else { "eip" };
        assert_eq!(stops.back().unwrap().registers.iter().find(|x| x.name == ip).map(|x| x.value as u64), v.ip());
        assert!(stops.iter().all(|p| p.stack.1.len() >= 16 && !p.frames.is_empty()));
        assert!(r.session.take().is_empty());
    });
}

/// Keys pressed faster than the program steps are neither lost nor joined.
#[test]
fn fifty_queued_steps() {
    both(|f| {
        let r = Run::new(f, "chain", vec![Breakpoint { once: true, ..Breakpoint::at(f.at("chain_a")) }]);
        let v = r.first();
        r.session.take();
        for _ in 0..50 {
            r.session.send(Do::StepInto);
        }
        let w = r.until("fifty steps", |w| w.stop >= v.stop + 50 || !w.alive());
        assert_eq!((&w.status, w.stop), (&Status::Stopped(Reason::Step), v.stop + 50));
        let b = r.session.take();
        assert_eq!(b.lost_stops, 0);
        assert_eq!(b.stops.iter().map(|p| p.stop).collect::<Vec<_>>(), (v.stop + 1..=v.stop + 50).collect::<Vec<_>>());
        assert!(b.stops.iter().all(|p| p.reason == Reason::Step && p.thread == v.thread));
        r.finish();
    });
}

#[test]
fn string_instructions() {
    both(|f| {
        let (rep, after) = if f.name.contains("64") { (0xB, 0xD) } else { (0xC, 0xE) };
        let r = Run::new(f, "fill", vec![Breakpoint::at(f.plus("fill", rep))]);
        let v = r.first();
        let at = v.ip().unwrap();
        let count = |v: &View| v.register("rcx").or(v.register("ecx")).unwrap();
        assert_eq!(count(&v), 0x20);
        // Into goes round by round, which is all one hit.
        let v = r.next(Do::StepInto);
        assert_eq!((v.ip(), count(&v), v.breakpoints[0].hits), (Some(at), 0x1F, 1));
        let v = r.next(Do::StepOver);
        assert_eq!((v.ip(), count(&v), v.breakpoints[0].hits), (Some(at + after - rep), 0, 1));
        assert_eq!(r.finish(), 0);
        // Getting past the breakpoint is one hit as well.
        let r = Run::new(f, "fill", vec![Breakpoint::at(f.plus("fill", rep)), Breakpoint::at(f.plus("fill", after))]);
        r.first();
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), hits(&v)), (Some(2), vec![1, 1]));
    });
}

#[test]
fn recursion() {
    both(|f| {
        let r = Run::new(f, "recurse", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let (start, sp) = (address(&v, &f.at("recurse")), v.sp().unwrap());
        assert!(sp > 0);
        // Out of `marker`, then out of each of the six levels in turn.
        let mut v = r.next(Do::StepOut);
        let inside = |v: &View| (start..start + 0x60).contains(&v.ip().unwrap());
        assert!(inside(&v));
        for level in 0..5 {
            let sp = v.sp().unwrap();
            v = r.next(Do::StepOut);
            assert_eq!(v.status, Status::Stopped(Reason::Step));
            assert!(inside(&v) && v.sp().unwrap() > sp, "level {level}");
            // The value so far: 1 + 1 + 2 + ...
            assert_eq!(accumulator(&v), 1 + (0..=level).sum::<u64>());
        }
        v = r.next(Do::StepOut);
        assert!(!inside(&v));
        assert_eq!(accumulator(&v), 16);
        assert_eq!(r.finish(), 16);

        // Over a recursive call: deeper levels come back to the same address first.
        let r = Run::new(f, "recurse", vec![Breakpoint { once: true, ..Breakpoint::at(f.at("recurse")) }]);
        let mut v = r.first();
        let sp = v.sp().unwrap();
        for _ in 0..40 {
            let before = v.ip().unwrap();
            v = r.next(Do::StepOver);
            if accumulator(&v) == 11 && inside(&v) && v.ip().unwrap() == before + 5 {
                break;
            }
        }
        assert_eq!(accumulator(&v), 11);
        assert!(v.sp().unwrap() <= sp);
        assert_eq!(r.finish(), 16);
    });
}

#[test]
fn run_to() {
    both(|f| {
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.at("sequence"))]);
        let base = r.first().ip().unwrap();
        let v = r.next(Do::RunTo(base + 0x14));
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(base + 0x14)));
        let v = r.set(Do::RunTo(5));
        assert!(v.stopped() && r.log().last().unwrap().contains("Nothing is mapped"));
        assert_eq!(r.finish(), 5);
    });
}

#[test]
fn trap_flag_does_not_leak() {
    both(|f| {
        for (what, steps) in [("flags", vec![1, 2]), ("flags_ss", vec![2, 5, 6])] {
            let r = Run::new(f, what, vec![Breakpoint::at(f.at(if what == "flags" { "flags_of" } else { "flags_after_ss" }))]);
            let base = r.first().ip().unwrap();
            for at in steps {
                let v = r.next(Do::StepInto);
                // Whether the processor traps after `mov ss` depends on the processor.
                assert!(v.ip() == Some(base + at) || what == "flags_ss", "{:X?}", v.ip());
            }
            assert_eq!(r.finish(), 1, "{what}");
        }
        // The program's own handler looks at the flags of the fault that was stepped into.
        let r = Run::new(f, "fault", vec![Breakpoint::at(f.at("bad_read"))]);
        r.first();
        let mut v = r.next(Do::StepInto);
        while v.status == Status::Stopped(Reason::Step) {
            v = r.next(Do::StepInto);
        }
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { code: 0xC0000005, .. })), "{:?}", v.status);
        assert_eq!(v.register("tf"), Some(0));
        r.session.send(Do::ContinueWithException);
        assert_eq!(r.end(), 44);
    });
}

/// Step into everything for a long way, through system calls, 32-bit transitions and all.
#[test]
fn long_walk() {
    both(|f| {
        let r = Run::new(f, "relay", vec![Breakpoint::at(f.at("marker"))]);
        let mut v = r.first();
        let id = v.thread;
        let mut through_kernel = 0;
        for _ in 0..1500 {
            let before = v.clone();
            v = r.next(Do::StepInto);
            if !v.stopped() {
                break;
            }
            assert_eq!((&v.status, v.thread), (&Status::Stopped(Reason::Step), id));
            let code: [u8; 7] = r.read(before.ip().unwrap());
            if code[..2] == [0x0F, 0x05] {
                through_kernel += 1;
                assert_eq!(v.ip(), before.ip().map(|i| i + 2));
                assert_eq!(v.register("r11").unwrap() & 0x100, 0);
            } else if code[0] == 0xEA && code[5] == 0x33 {
                through_kernel += 1;
            }
        }
        assert!(through_kernel > 0, "never entered the kernel, now at {:X?}", v.ip());
        if v.stopped() {
            assert_eq!(r.finish(), 6);
        }
    });
}

/// The program can only go on if other threads do while a system call is stepped.
#[test]
fn step_over_a_wait() {
    both(|f| {
        let r = Run::new(f, "relay", vec![Breakpoint::at(f.at("marker"))]);
        r.first();
        let mut v = r.next(Do::StepOut);
        for _ in 0..30 {
            v = r.next(Do::StepOver);
            if !v.stopped() || accumulator(&v) == 6 {
                break;
            }
        }
        assert_eq!(accumulator(&v), 6, "{:?}", v.status);
        assert_eq!(r.finish(), 6);
    });
}

#[test]
fn step_out_of_a_thread() {
    both(|f| {
        let r = Run::new(f, "end_thread", vec![Breakpoint::at(f.at("marker"))]);
        let id = r.first().thread;
        let mut v = r.next(Do::StepOut);
        for _ in 0..200 {
            if !v.alive() || v.thread != id {
                break;
            }
            let stop = v.stop;
            r.session.send(Do::StepOver);
            v = r.until("a stop, or running", |v| v.stop > stop || !v.alive() || v.status == Status::Running);
            if v.status == Status::Running {
                break;
            }
        }
        // The thread is gone. The program goes on, here to its end.
        assert_eq!(r.end(), 8);
    });
}

#[test]
fn stepping_a_suspended_thread() {
    both(|f| {
        let r = Run::new(f, "suspended", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let other = v.threads.iter().find(|t| t.suspended).unwrap_or_else(|| panic!("no suspended thread among {:#?} {:#?}", v.threads, r.log())).id;
        assert!(!v.threads.iter().find(|t| t.id == v.thread).unwrap().suspended, "{:#?}", v.threads);
        let v = r.set(Do::SelectThread(other));
        assert_eq!(v.thread, other);
        // It cannot move until the main thread, which must get to run, resumes it.
        let v = r.next(Do::StepInto);
        assert!(v.status == Status::Stopped(Reason::Step) || v.status == Status::Exited(77), "{:?}", v.status);
        if v.stopped() {
            assert_eq!(r.finish(), 77);
        }
    });
}

/// Windows prepares a new thread first and loads the registers it is to start with afterwards, with
/// the trap flag that a step has put there in the meantime.
#[test]
fn stepping_a_thread_before_it_starts() {
    both(|f| {
        let r = Run::new(f, "births", vec![Breakpoint::at(f.at("marker"))]);
        let mut v = r.first();
        let ntdll = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case("ntdll.dll")).unwrap();
        let start = ntdll.base + exports(&ntdll.path)["RtlUserThreadStart"];
        let mut caught = 0;
        while v.stopped() {
            assert_eq!(hit(&v), Some(1), "{:?} after {caught} were caught", v.status);
            // Which of them are that early is up to Windows.
            if let Some(t) = v.threads.iter().find(|t| t.ip == start) {
                r.set(Do::SelectThread(t.id));
                let w = r.next(Do::StepInto);
                caught += 1;
                assert_eq!(w.status, Status::Stopped(Reason::Step));
            }
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(77));
        println!("{}: {caught} threads stepped before they began", f.name);
    });
}

/// Our own breakpoint at the start, which gives a thread its debug registers, is met when the thread
/// gets there and not when it is stepped before that.
#[test]
fn a_step_before_the_start_keeps_debug_registers() {
    both(|f| {
        let mut early = 0;
        // How far the program has got at the first pause is up to Windows.
        for round in 0..24 {
            let r = Run::new(f, "steps", vec![Breakpoint { trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.at("sequence")) }]);
            let mut v = r.next(Do::Pause);
            for _ in 0..round % 3 {
                if v.status == Status::Stopped(Reason::Pause) {
                    r.session.send(Do::Continue);
                    v = r.next(Do::Pause);
                }
            }
            if v.status == Status::Stopped(Reason::Pause) {
                let start = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case("ntdll.dll")).map(|m| m.base + exports(&m.path)["RtlUserThreadStart"]);
                early += (v.ip() == start) as u32;
                r.session.send(Do::StepInto);
                v = r.next(Do::Pause);
            }
            while v.alive() && hit(&v).is_none() {
                v = r.next(Do::Continue);
            }
            assert_eq!((&v.status, hits(&v)), (&Status::Stopped(Reason::Breakpoint(1)), vec![1]), "round {round} of {}, {early} early ones", f.name);
        }
        println!("{}: {early} of 24 stepped before the start", f.name);
    });
}

// ---- pausing

#[test]
fn pause_shows_the_busy_thread() {
    both(|f| {
        let r = Run::new(f, "busy", vec![]);
        let at = |v: &View, n: &str| address(v, &f.at(n));
        r.wait_for_flag(f, "ready");
        // The main thread is just as busy until it sleeps, which takes a while on a crowded computer:
        // until it stands right behind the call into the kernel.
        loop {
            let v = r.next(Do::Pause);
            let ntdll = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case("ntdll.dll")).unwrap();
            let start = ntdll.base + exports(&ntdll.path)["NtDelayExecution"];
            let call: [u8; 2] = if f.name.contains("64") { [0x0F, 0x05] } else { [0xFF, 0xD2] };
            let behind = r.read::<32>(start).windows(2).position(|c| c == call).unwrap() as u64 + 2;
            let asleep = v.threads[0].ip == start + behind;
            r.set(Do::Continue);
            if asleep {
                break;
            }
        }
        for _ in 0..10 {
            let v = r.next(Do::Pause);
            assert_eq!(v.status, Status::Stopped(Reason::Pause));
            assert_eq!(v.thread, u32::from_le_bytes(r.read(at(&v, "go_on"))));
            assert_eq!(v.module_at(v.ip().unwrap()).unwrap().name, f.name);
            // Stepping works from here like from anywhere.
            let ip = v.ip();
            let v = r.next(Do::StepInto);
            assert_eq!(v.status, Status::Stopped(Reason::Step));
            assert_ne!(v.ip(), ip);
            r.set(Do::Continue);
        }
    });
}

/// On its way into Windows a 32-bit thread has registers that Windows does not know of yet.
#[test]
fn registers_on_the_way_into_windows() {
    let Some(f) = &*NARROW else { return };
    let r = Run::new(f, "cycle", vec![]);
    r.wait_for_flag(f, "ready");
    let mut inside = 0;
    for _ in 0..400 {
        let v = r.next(Do::Pause);
        let id = u32::from_le_bytes(r.read(address(&v, &f.at("go_on"))));
        let v = if v.thread == id { v } else { r.set(Do::SelectThread(id)) };
        // Between the two places where it counts they differ, and there the address is right anyway.
        if v.module_at(v.ip().unwrap()).is_some_and(|m| m.name != f.name) {
            inside += 1;
            assert_eq!(v.register("ebx").unwrap() as u32, u32::from_le_bytes(r.read(address(&v, &f.at("total")))), "{:X?}", v.ip());
        }
        r.set(Do::Continue);
    }
    println!("{}: {inside} of 400 pauses were inside Windows", f.name);
    assert!(inside > 0);
}

/// A step that takes too long is given up for a pause. A thread that has stopped at a breakpoint does
/// not run into it again while everybody is let go of it.
#[test]
fn a_pause_does_not_repeat_a_hit() {
    both(|f| {
        for trigger in [Trigger::Execute, Trigger::ExecuteHardware] {
            let r = Run::new(f, "wait", vec![Breakpoint { trigger, ..Breakpoint::at(f.at("counted")) }]);
            let v = r.first();
            assert_eq!((hit(&v), hits(&v)), (Some(1), vec![1]));
            let sleeper = v.threads.iter().find(|t| t.id != v.thread).unwrap().id;
            r.set(Do::SelectThread(sleeper));
            r.session.send(Do::StepInto);
            std::thread::sleep(Duration::from_millis(5));
            let v = r.next(Do::Pause);
            assert_eq!((&v.status, hits(&v)), (&Status::Stopped(Reason::Pause), vec![1]), "{} {trigger:?}", f.name);
        }
    });
}

#[test]
fn pause_despite_the_loader_lock() {
    both(|f| {
        let r = Run::new(f, "locked", vec![]);
        r.wait_for_flag(f, "go_on");
        std::thread::sleep(Duration::from_millis(100));
        let v = r.next(Do::Pause);
        assert_eq!(v.status, Status::Stopped(Reason::Pause));
        assert_eq!(v.thread, v.threads[0].id, "the main thread, as nobody is busy");
        assert!(v.frames.len() > 3, "{:X?}", v.frames);
        r.session.send(Do::Stop);
        r.end();
    });
}

// ---- registers and memory

#[test]
fn registers() {
    both(|f| {
        let wide = f.name.contains("64");
        let r = Run::new(f, "steps", vec![Breakpoint::at(f.plus("sequence", 2))]);
        let v = r.first();
        let get = |v: &View, n: &str| v.registers.iter().find(|r| r.name == n).cloned().unwrap_or_else(|| panic!("no {n}"));
        assert_eq!(v.registers.iter().filter(|r| r.changed).count(), 0, "nothing to compare with");
        assert_eq!((get(&v, "zf").value, get(&v, "zf").size), (1, 0));
        let v = r.next(Do::StepInto);
        let changed: Vec<_> = v.registers.iter().filter(|r| r.changed).map(|r| r.name).collect();
        let want = if wide { ["rax", "rip", "rflags", "pf", "zf"] } else { ["eax", "eip", "eflags", "pf", "zf"] };
        assert_eq!(changed, want);
        // Every kind can be written and is what comes back.
        for (name, value) in [
            (if wide { "r12" } else { "edi" }, 0x1234_5678),
            ("xmm3", 0x0123_4567_89AB_CDEF_0011_2233_4455_6677),
            ("st2", 0x3FFF_8000_0000_0000_0000),
            ("cf", 1),
            ("mxcsr", 0x1FA0),
            ("ymm5h", 0xFEDC_BA98_7654_3210_0011_2233_4455_6677),
        ] {
            if name.starts_with("ymm") && !v.registers.iter().any(|r| r.name == name) {
                println!("no AVX here");
                continue;
            }
            let w = r.set(Do::SetRegister(name.to_uppercase(), value));
            assert_eq!(get(&w, name).value, value, "{name}");
        }
        r.set(Do::SetRegister("ax".into(), 0));
        r.set(Do::SetRegister("al".into(), 0x30));
        // The program sees them: 30 + 4 is not 5.
        let v = r.next(Do::StepOver);
        assert_eq!((accumulator(&v), get(&v, "xmm3").value), (0x34, 0x0123_4567_89AB_CDEF_0011_2233_4455_6677));
        if wide {
            assert_eq!(get(&v, "r12").value, 0x1234_5678);
        }
        let v = r.set(Do::SetRegister("nonsense".into(), 1));
        assert!(r.log().last().unwrap().contains("nonsense"));
        // Jump over the comparison to `ret`.
        let ip = v.ip().unwrap() + 6;
        r.set(Do::SetRegister(if wide { "rip" } else { "eip" }.into(), ip as u128));
        assert_eq!(r.finish(), 0x34);
    });
}

#[test]
fn memory() {
    both(|f| {
        let r = Run::new(f, "guard", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let page = u64::from_le_bytes(r.read(address(&v, &f.at("ready"))));
        let regions: Vec<_> = v.regions.iter().filter(|g| (page..page + 0x3000).contains(&g.range.start)).map(|g| (g.range.start - page, g.guard, g.write, g.read)).collect();
        assert_eq!(regions, [(0, false, true, true), (0x1000, true, true, true), (0x2000, false, true, true)]);
        // Read across the guard page and past the end: what there is comes back, from every thread.
        let m = r.session.memory();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..50 {
                        let mut b = vec![0; 0x4000];
                        let n = m.read(page, &mut b);
                        assert!(n >= 0x3000 && b[..0x3000].iter().all(|c| *c == 0x41), "{n:X}");
                        assert_eq!(m.read(page + 0x1800, &mut b[..16]), 16);
                    }
                });
            }
        });
        assert_eq!(m.read(8, &mut [0; 4]), 0);
        assert_eq!(m.read(u64::MAX - 2, &mut [0; 8]), 0);
        // The program still trips over its guard.
        let v = r.next(Do::Continue);
        assert!(matches!(&v.status, Status::Stopped(Reason::Exception { name, .. }) if name == "Guard page touched"), "{:?}", v.status);
        r.session.send(Do::ContinueWithException);
        assert_eq!(r.end(), 21);
        assert_eq!(m.read(page, &mut [0; 4]), 0, "the program is gone");
        drop(r);
        assert_eq!(m.read(page, &mut [0; 4]), 0);
    });
}

#[test]
fn writing_changes_the_program() {
    both(|f| {
        let r = Run::new(f, "watch", vec![Breakpoint::at(f.at("read_watched"))]);
        let v = r.first();
        r.set(Do::Write(address(&v, &f.at("watched")), vec![20, 0, 0, 0]));
        // 20 now, and 77 at the end.
        assert_eq!(r.finish(), 97);
    });
}

#[test]
fn regions_and_threads() {
    both(|f| {
        let r = Run::new(f, "names", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let mut names: Vec<_> = v.threads.iter().map(|t| t.name.as_str()).filter(|n| !n.is_empty()).collect();
        names.sort();
        assert_eq!(names, ["the main one", "the old way"]);
        assert!(v.regions.windows(2).all(|w| w[0].range.end <= w[1].range.start), "sorted");
        let kind = |va: u64| v.regions.iter().find(|g| g.range.contains(&va)).map(|g| (g.kind, g.read, g.write, g.exec));
        assert_eq!(kind(v.sp().unwrap()), Some((RegionKind::Stack, true, true, false)));
        assert_eq!(kind(v.ip().unwrap()), Some((RegionKind::Image, true, false, true)));
        assert!(v.regions.iter().any(|g| g.kind == RegionKind::Heap));
        // The block of the thread points at itself.
        let t = v.threads.iter().find(|t| t.id == v.thread).unwrap();
        if v.arch == Arch::X64 {
            assert_eq!(u64::from_le_bytes(r.read(t.teb + 0x30)), t.teb);
        } else {
            assert_eq!(u32::from_le_bytes(r.read(t.teb + 0x18)) as u64, t.teb);
        }
        // Another thread has its own registers and frames.
        let other = v.threads.iter().find(|t| t.name == "the old way").unwrap();
        let w = r.set(Do::SelectThread(other.id));
        assert_eq!((w.thread, w.ip(), w.stop), (other.id, Some(other.ip), v.stop));
        assert_ne!(w.sp(), v.sp());
    });
}

// ---- call stacks

/// Names of the exported functions on the stack, innermost first.
fn names(f: &Fixture, v: &View) -> Vec<String> {
    let base = v.modules[0].base;
    let mut sorted: Vec<_> = f.exports.iter().map(|(n, a)| (base + a, n)).collect();
    sorted.sort();
    let name = |ip: u64| sorted.iter().rev().find(|(a, _)| *a <= ip && ip - a < 0x90).map(|(_, n)| n.to_string());
    v.frames.iter().filter_map(|f| name(f.ip)).collect()
}

#[test]
fn call_stacks() {
    both(|f| {
        for (what, want) in [("chain", vec!["marker", "chain_c", "chain_b", "chain_a"]), ("stdcall", vec!["marker", "std_inner", "fast_outer"]), ("recurse", vec!["marker", "recurse", "recurse", "recurse", "recurse", "recurse", "recurse"])] {
            let r = Run::new(f, what, vec![Breakpoint::at(f.at("marker"))]);
            let v = r.first();
            assert_eq!(names(f, &v), want, "{:X?}", v.frames);
            // All the way down to where threads begin.
            assert_eq!(v.module_at(v.frames.last().unwrap().ip).unwrap().name.to_lowercase(), "ntdll.dll", "{:X?}", v.frames);
            assert_eq!(v.frames.last().unwrap().ret, 0);
            assert!(v.frames.windows(2).all(|w| w[0].ret == w[1].ip && w[0].sp < w[1].sp));
        }
        // At every single instruction on the way through, prologues and epilogues included.
        let r = Run::new(f, "chain", vec![Breakpoint { once: true, ..Breakpoint::at(f.at("chain_b")) }]);
        let mut v = r.first();
        let depth = v.frames.len();
        let sp = v.sp().unwrap();
        let below = v.frames[1].ip;
        let mut n = 0;
        while v.sp().unwrap() <= sp && n < 3000 {
            let found = v.frames.iter().any(|x| x.ip == below);
            assert!(found, "after {n} steps at {:X?} ({:?}), {} frames instead of {depth} and more: {:X?}", v.ip(), v.module_at(v.ip().unwrap()).map(|m| &m.name), v.frames.len(), v.frames);
            v = r.next(Do::StepInto);
            n += 1;
        }
        println!("{}: {n} instructions, all with a good call stack", f.name);
    });
}

#[test]
fn call_stack_after_a_bad_call() {
    both(|f| {
        let r = Run::new(f, "null_call", vec![]);
        let v = r.first();
        assert!(matches!(&v.status, Status::Stopped(Reason::Exception { detail, .. }) if detail == "executing address 0"), "{:?}", v.status);
        assert_eq!(v.ip(), Some(0));
        assert!(v.frames.len() > 3 && v.module_at(v.frames[1].ip).unwrap().name == f.name, "{:X?}", v.frames);
    });
}

#[test]
fn ruined_stack() {
    both(|f| {
        let r = Run::new(f, "chain", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let (sp, ip) = (v.sp().unwrap(), v.ip().unwrap());
        for fill in [vec![0u8; 0x400], vec![0xFF; 0x400], vec![0x41; 0x400], (0..0x400 / 8).flat_map(|_| sp.to_le_bytes()).collect(), (0..0x400 / 8).flat_map(|_| (ip + 5).to_le_bytes()).collect()] {
            let v = r.set(Do::Write(sp, fill));
            assert!(!v.frames.is_empty() && v.frames.len() <= 512);
        }
        let v = r.set(Do::SetRegister(if v.arch == Arch::X64 { "rsp" } else { "esp" }.into(), 0x1230));
        assert_eq!(v.frames.len(), 1);
        // Nowhere to go, and it says so.
        let v = r.set(Do::StepOut);
        assert!(v.stopped() && r.log().last().unwrap().contains("no caller"), "{:?}", r.log().last());
    });
}

// ---- exceptions and output

#[test]
fn exceptions() {
    both(|f| {
        let stopped = |v: &View| match &v.status {
            Status::Stopped(Reason::Exception { code, name, detail, first_chance }) => (*code, name.clone(), detail.clone(), *first_chance),
            s => panic!("{s:?}"),
        };
        let r = Run::new(f, "fault", vec![]);
        assert_eq!(stopped(&r.first()), (0xC0000005, "Access violation".into(), "reading address 0".into(), true));
        // Swallowed, it happens again.
        assert_eq!(stopped(&r.next(Do::Continue)).3, true);
        r.session.send(Do::ContinueWithException);
        assert_eq!(r.end(), 44);

        let r = Run::new(f, "crash", vec![]);
        assert_eq!(stopped(&r.first()), (0xC0000005, "Access violation".into(), "writing address 10".into(), true));
        assert_eq!(stopped(&r.next(Do::ContinueWithException)), (0xC0000005, "Access violation".into(), "writing address 10".into(), false));
        assert_eq!(r.next(Do::ContinueWithException).status, Status::Exited(0xC0000005));

        // That is over at once, unless the program has asked error reporting for something.
        let reported = |r: &Run| r.log().iter().any(|l| l.contains("error report"));
        assert!(!reported(&r));
        for (what, code) in [("uncaught", 0xE06D7363), ("overflow", 0xC00000FD), ("report", 0xC0000005)] {
            let r = Run::new(f, what, vec![]);
            let mut v = r.first();
            let start = Instant::now();
            while v.stopped() {
                v = r.next(Do::ContinueWithException);
            }
            assert_eq!((&v.status, reported(&r)), (&Status::Exited(code), what == "report"), "{what}");
            println!("{}: {what} was over after {:?}", f.name, start.elapsed());
        }

        // C++ exceptions are part of normal life, unless nobody catches them.
        let r = Run::new(f, "throw", vec![]);
        assert_eq!(r.end(), 4);
        assert!(r.log().iter().any(|l| l.contains("C++ exception: std::runtime_error: boom")), "{:#?}", r.log());

        let r = Run::new(f, "overflow", vec![]);
        assert_eq!(stopped(&r.first()).1, "Stack overflow");
        assert!(r.session.view().frames.len() > 200);
    });
}

#[test]
fn own_breakpoint() {
    both(|f| {
        let r = Run::new(f, "int3", vec![]);
        let v = r.first();
        assert_eq!(v.status, Status::Stopped(Reason::Trap));
        assert_eq!(r.finish(), 9);
        let r = Run::new(f, "int3", vec![]);
        r.first();
        r.session.send(Do::ContinueWithException);
        assert_eq!(r.end(), 10);
    });
}

/// A program may trap itself, with a handler that waits for it. That stays its own business, also
/// where a breakpoint has just been.
#[test]
fn own_traps() {
    both(|f| {
        let nop = if f.name.contains("64") { 0xA } else { 9 };
        // It is an exception like any other: the user sees it and hands it on.
        let handed_on = |r: &Run, v: Arc<View>, what: &str| {
            assert!(matches!(v.status, Status::Stopped(Reason::Exception { code: 0x8000_0004 | 0x4000_001E, .. })), "{what}: {:?}", v.status);
            r.session.send(Do::ContinueWithException);
            assert_eq!(r.end(), 1, "{what}");
        };
        for (what, place) in [("int1", f.plus("own_int1", 1)), ("trap", f.plus("own_trap", nop)), ("trap", f.plus("own_trap", nop + 1))] {
            let r = Run::new(f, what, vec![]);
            handed_on(&r, r.first(), what);
            for trigger in [Trigger::Execute, Trigger::ExecuteHardware] {
                let r = Run::new(f, what, vec![Breakpoint::at(f.at("marker")), Breakpoint { trigger, ..Breakpoint::at(place.clone()) }]);
                r.first();
                r.set(Do::RemoveBreakpoint(2));
                handed_on(&r, r.next(Do::Continue), &format!("{what} after {trigger:?}"));
            }
        }
    });
}

#[test]
fn output() {
    both(|f| {
        let r = Run::new(f, "output", vec![]);
        r.end();
        let log = r.log();
        assert_eq!(log.iter().filter(|l| *l == "plain text").count(), 1, "{log:#?}");
        assert_eq!(log.iter().filter(|l| *l == "wide \u{4F60}\u{597D}").count(), 1, "{log:#?}");
        assert!(log[0].starts_with(&format!("Loaded {} at ", f.name)));
    });
}

#[test]
fn hide() {
    both(|f| {
        for first_stop in [FirstStop::Entry, FirstStop::Loader, FirstStop::Never] {
            let r = Run::start(Launch { first_stop, hide: true, ..launch(f, "hidden") }, vec![]);
            if first_stop != FirstStop::Never {
                assert_eq!(r.first().status, Status::Stopped(Reason::Ready));
                r.session.send(Do::Continue);
            }
            assert_eq!(r.end(), 0, "{first_stop:?} {}", f.name);
        }
        assert_eq!(Run::new(f, "hidden", vec![]).end() & 1, 1, "without it, it shows");
    });
}

// ---- attaching, letting go

#[test]
fn attach_and_detach() {
    both(|f| {
        let mut child = undebugged(f, "wait");
        let r = Run::attach(child.0.id(), vec![]);
        let v = r.first();
        assert_eq!((&v.status, v.stop), (&Status::Stopped(Reason::Ready), 1));
        assert_eq!((v.threads.len(), v.thread, &v.program), (2, v.threads[0].id, &f.path));
        assert!(v.modules.len() >= 3 && v.modules[0].name == f.name);
        assert!(v.frames.len() > 3);
        // Leave with breakpoints in place, in the middle of everything.
        r.session.send(Do::AddBreakpoint(Breakpoint::at(f.at("counted"))));
        r.session.send(Do::AddBreakpoint(Breakpoint { trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.at("counted")) }));
        let v = r.next(Do::Continue);
        assert!(hit(&v).is_some());
        let at = address(&v, &f.at("go_on"));
        r.set(Do::Continue);
        r.session.send(Do::Detach);
        let v = r.until("detached", |v| !v.alive());
        assert_eq!(v.status, Status::Detached);
        drop(r);
        std::thread::sleep(Duration::from_millis(100));
        assert!(child.0.try_wait().unwrap().is_none(), "it lives");
        // Again, and this time by dropping while it stands at a breakpoint.
        let r = Run::attach(child.0.id(), vec![Breakpoint::at(f.at("counted"))]);
        let mut v = r.first();
        while hit(&v).is_none() {
            v = r.next(Do::Continue);
        }
        r.set(Do::Write(at, vec![1]));
        drop(r);
        assert_eq!(wait_for(&mut child.0), 33);
    });
}

fn wait_for(child: &mut Child) -> i32 {
    let start = Instant::now();
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            return s.code().unwrap();
        }
        assert!(start.elapsed() < LIMIT, "the program is stuck");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn detach_in_a_storm() {
    both(|f| {
        let mut slowest = Duration::ZERO;
        for round in 0..6 {
            // Keep a handle of our own to learn how it ends.
            let never = |name| Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(f.at(name)) };
            let logged = |name, text: &str| Breakpoint { then: Then::Log, log: text.into(), ..Breakpoint::at(f.at(name)) };
            // With a call whose result is waited for, a text, marks to learn from, and a thread that is held.
            let r = Run::new(f, "storm", vec![never("storm"), Breakpoint { trigger: Trigger::ExecuteHardware, ..never("quiet_storm") }, logged("storm", ""), logged("quiet_storm", "{hits}")]);
            r.session.send(Do::Learn(Learn { on: true, round: 1, starts: ["storm", "quiet_storm", "sequence", "marker"].map(|n| f.at(n)).into(), ..Default::default() }));
            let v = r.until("a few hits", |v| v.breakpoints[0].hits > 50 * round || !v.alive());
            if let Some(t) = v.threads.last().filter(|_| round % 2 == 1) {
                r.session.send(Do::Hold(t.id, true));
            }
            let handle = open(v.pid);
            let start = Instant::now();
            r.session.send(Do::Detach);
            let v = r.until("detached", |v| !v.alive());
            drop(r);
            assert_eq!(v.status, Status::Detached);
            slowest = slowest.max(start.elapsed());
            assert_eq!(exit_code(handle), 1, "round {round} of {} pid {}", f.name, v.pid);
        }
        println!("{}: let go within {slowest:?}", f.name);
    });
}

/// Windows writes down the registers of a thread for its exception handler, with our debug registers
/// and our trap flag in them, and loads them again when the handler lets the instruction go on.
/// Nobody would deal with what comes of them once the debugger is gone.
#[test]
fn detach_from_an_exception() {
    both(|f| {
        let on = |name, trigger| Breakpoint { condition: "hits == 0".into(), trigger, ..Breakpoint::at(f.at(name)) };
        let leave = |r: Run, what: &str| {
            let handle = open(r.session.view().pid);
            // It may be faster and end before that.
            r.session.send(Do::Detach);
            r.until("detached", |v| !v.alive());
            drop(r);
            (f.name.clone(), what.to_string(), exit_code(handle))
        };
        let faulted = |v: &View| assert!(matches!(v.status, Status::Stopped(Reason::Exception { .. })), "{:?}", v.status);
        let mut ends = vec![];
        for trigger in [Trigger::Execute, Trigger::ExecuteHardware] {
            // In the handler, also with a breakpoint that is gone by then.
            for gone in [false, true] {
                let r = Run::new(f, "demand_wait", vec![on("quiet_storm", trigger)]);
                faulted(&r.first());
                r.session.send(Do::ContinueWithException);
                r.wait_for_flag(f, "ready");
                if gone {
                    r.set(Do::RemoveBreakpoint(1));
                }
                ends.push(leave(r, &format!("handler, {trigger:?}, gone {gone}")));
            }
            // Before it, and on the way to it.
            for what in ["demand", "demand_wait"] {
                let r = Run::new(f, what, vec![on("quiet_storm", trigger)]);
                faulted(&r.first());
                ends.push(leave(r, &format!("{what}, {trigger:?}")));
            }
            let r = Run::new(f, "demand", vec![on("quiet_storm", trigger)]);
            faulted(&r.first());
            r.session.send(Do::ContinueWithException);
            ends.push(leave(r, &format!("on the way, {trigger:?}")));
        }
        // Stepped to the fault.
        for (what, handed_on) in [("demand", false), ("demand_wait", false), ("demand", true), ("demand_wait", true), ("fault", false), ("fault", true)] {
            let r = Run::new(f, what, vec![Breakpoint::at(f.at("touch_late")), Breakpoint::at(f.at("bad_read"))]);
            let mut v = r.first();
            while !matches!(v.status, Status::Stopped(Reason::Exception { .. })) {
                v = r.next(Do::StepInto);
                assert!(v.alive());
            }
            if handed_on {
                r.session.send(Do::ContinueWithException);
            }
            let (f, w, code) = leave(r, &format!("{what} after a step, handed on {handed_on}"));
            // `fault` says whether it saw the flag, just as the others do.
            ends.push((f, w, if (what, code) == ("fault", 44) { 19 } else { code }));
        }
        let bad: Vec<_> = ends.iter().filter(|e| e.2 != 19).collect();
        assert!(bad.is_empty(), "{bad:X?} of {}", ends.len());
    });
}

/// Windows is still preparing the program when it is stepped and let go.
#[test]
fn detach_before_the_start() {
    both(|f| {
        for round in 0..36 {
            let r = Run::new(f, "steps", vec![]);
            let mut v = r.next(Do::Pause);
            for _ in 0..round % 6 {
                if v.alive() {
                    v = r.next(if round % 2 == 0 { Do::StepInto } else { Do::StepOver });
                }
            }
            if v.stopped() {
                let handle = open(v.pid);
                r.session.send(Do::StepInto);
                r.session.send(Do::Detach);
                r.until("detached", |v| !v.alive());
                drop(r);
                assert_eq!(exit_code(handle), 5, "round {round} of {} from {:X?}", f.name, v.ip());
            }
        }
    });
}

/// A thread that had not begun when hexed was attached is stepped, and stops on its way to the start.
#[test]
fn a_step_of_a_thread_that_was_there_before() {
    both(|f| {
        let mut child = undebugged(f, "held_birth");
        let r = Run::attach(child.0.id(), vec![]);
        let v = r.first();
        let id = u32::from_le_bytes(r.read(address(&v, &f.at("total"))));
        r.set(Do::AddBreakpoint(Breakpoint::at(Place::Export("ntdll.dll".into(), "LdrInitializeThunk".into()))));
        // It may be the one that is shown anyway.
        r.session.send(Do::SelectThread(id));
        r.session.send(Do::Write(address(&v, &f.at("go_on")), vec![1]));
        let v = r.next(Do::StepInto);
        assert_eq!((hit(&v), v.thread), (Some(1), id), "{:?}", v.status);
        let mut v = r.next(Do::Continue);
        // Threads that Windows starts come by there as well.
        while matches!(v.status, Status::Stopped(Reason::Step | Reason::Breakpoint(1))) {
            v = r.next(Do::Continue);
        }
        assert_eq!(v.status, Status::Exited(8), "{}", f.name);
        assert_eq!(child.0.wait().unwrap().code(), Some(8));
    });
}

/// The same while the debugger stays: a breakpoint that was removed in the handler comes back with
/// the registers, and is nothing that the program or the user has to know of.
#[test]
fn a_removed_breakpoint_comes_back() {
    both(|f| {
        let r = Run::new(f, "demand_wait", vec![Breakpoint { condition: "hits == 0".into(), trigger: Trigger::ExecuteHardware, ..Breakpoint::at(f.at("quiet_storm")) }]);
        let v = r.first();
        assert!(matches!(v.status, Status::Stopped(Reason::Exception { .. })), "{:?}", v.status);
        r.session.send(Do::ContinueWithException);
        r.wait_for_flag(f, "ready");
        r.session.send(Do::RemoveBreakpoint(1));
        // Long after any trap that was on its way.
        std::thread::sleep(Duration::from_millis(200));
        r.session.send(Do::Write(address(&v, &f.at("go_on")), vec![1]));
        assert_eq!(r.until("the end", |w| w.stop > v.stop || !w.alive()).status, Status::Exited(19), "{}", f.name);
    });
}

/// Letting go does not wait for a quiet moment in a program that never has one.
#[test]
fn detach_from_a_restless_program() {
    both(|f| {
        let mut took = vec![];
        let mut child = undebugged(f, "restless");
        let mut at = None;
        for round in 0..8 {
            let never = |name: &str, trigger| Breakpoint { condition: "hits == 0".into(), trigger, ..Breakpoint::at(f.at(name)) };
            let r = Run::attach(child.0.id(), vec![never("storm", Trigger::Execute), never("quiet_storm", Trigger::ExecuteHardware), never("watched", Trigger::Write(4))]);
            let mut v = r.first();
            at = Some(["go_on", "total", "mishaps"].map(|n| address(&v, &f.at(n))));
            // It throws all the time, so stop a few times.
            for _ in 0..round {
                v = r.next(if round % 2 == 0 { Do::ContinueWithException } else { Do::StepInto });
                assert!(v.stopped(), "round {round} of {}: {:?}", f.name, v.status);
            }
            if round % 4 > 1 {
                r.session.send(Do::ContinueWithException);
            }
            let start = Instant::now();
            r.session.send(Do::Detach);
            assert_eq!(r.until("detached", |v| !v.alive()).status, Status::Detached);
            took.push(start.elapsed());
            drop(r);
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(child.0.try_wait().unwrap(), None, "round {round} of {}", f.name);
        }
        // Let it end, and it says how it was treated.
        let r = Run::attach(child.0.id(), vec![]);
        r.first();
        let [go_on, ..] = at.unwrap();
        r.session.send(Do::Write(go_on, vec![1]));
        drop(r);
        assert_eq!(wait_for(&mut child.0), 1, "{}", f.name);
        took.sort();
        println!("{}: let go within {took:?}", f.name);
        // Once in a while a busy computer keeps it waiting.
        assert!(took[took.len() / 2] < Duration::from_millis(1000), "it waits for its limit of 2 s");
    });
}

#[test]
fn dropping_ends_what_was_launched() {
    both(|f| {
        for how in 0..4 {
            let r = Run::new(f, if how == 3 { "locked" } else { "wait" }, vec![Breakpoint { enabled: how == 1, ..Breakpoint::at(f.at("counted")) }]);
            let v = r.until("it runs", |v| v.threads.len() > 1 || v.stopped());
            let handle = open(v.pid);
            match how {
                1 => drop(r.first()),
                2 => drop(r.next(Do::Pause)),
                _ => {}
            }
            let start = Instant::now();
            drop(r);
            assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
            assert_eq!(exit_code(handle), 1);
        }
        let r = Run::new(f, "wait", vec![]);
        r.until("it runs", |v| v.threads.len() > 1);
        r.session.send(Do::Stop);
        assert_eq!(r.end(), 1);
    });
}

#[test]
fn killed_from_outside() {
    both(|f| {
        for stopped in [false, true] {
            let child = Run::new(f, "wait", vec![]);
            let v = child.until("it runs", |v| v.threads.len() > 1);
            if stopped {
                child.next(Do::Pause);
            }
            use std::os::windows::io::AsRawHandle;
            unsafe { windows_sys::Win32::System::Threading::TerminateProcess(open(v.pid).as_raw_handle(), 55) };
            assert_eq!(child.end(), 55, "{stopped}");
        }
    });
}

#[test]
fn process_list() {
    both(|f| {
        let child = undebugged(f, "wait");
        let list = dbg::processes();
        let p = list.iter().find(|p| p.pid == child.0.id()).expect("the child is listed");
        assert_eq!((&p.name, &p.path, p.arch == Arch::X64), (&f.name, &f.path, f.name.contains("64")));
        assert!(list.iter().all(|p| p.pid != std::process::id()));
        assert!(list.windows(2).all(|w| w[0].name.to_lowercase() <= w[1].name.to_lowercase()));
    });
}

/// What happens to the programs if hexed itself is killed.
#[test]
fn the_debugger_dies() {
    if let Some(pid) = std::env::var_os("HEXED_ATTACH") {
        let r = Run::attach(pid.to_str().unwrap().parse().unwrap(), vec![]);
        r.first();
        let l = Run::new(&WIDE, "wait", vec![]);
        let v = l.until("it runs", |v| v.threads.len() > 1);
        println!("launched {}", v.pid);
        std::thread::sleep(LIMIT);
        return;
    }
    use std::{io::BufRead, process::Stdio};
    let mut child = undebugged(&WIDE, "wait");
    let debugger = Command::new(std::env::current_exe().unwrap()).args(["the_debugger_dies", "--exact", "--nocapture"]).env("HEXED_ATTACH", child.0.id().to_string()).stdout(Stdio::piped()).spawn();
    let mut debugger = Guard(debugger.unwrap());
    let lines = std::io::BufReader::new(debugger.0.stdout.take().unwrap()).lines();
    let pid = lines.map_while(Result::ok).find_map(|l| l.split("launched ").nth(1)?.parse().ok()).expect("a launched program");
    let launched = open(pid);
    drop(debugger);
    assert_ne!(exit_code(launched), 99, "what was launched ends");
    // What was attached to, stopped at that moment, lives on and is not frozen.
    assert!(child.0.try_wait().unwrap().is_none());
    let r = Run::attach(child.0.id(), vec![Breakpoint::at(WIDE.at("counted"))]);
    r.first();
    let v = r.next(Do::Continue);
    assert!(hit(&v).is_some());
}

#[test]
fn many_threads() {
    both(|f| {
        let r = Run::new(f, "crowd", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        assert_eq!(v.threads.len(), 201);
        let mut steps: Vec<_> = (0..20)
            .map(|_| {
                let start = Instant::now();
                r.next(Do::StepInto);
                start.elapsed()
            })
            .collect();
        println!("{}: 201 threads, first step {:?}", f.name, steps[0]);
        steps.sort();
        println!("{}: 201 threads, step {:?}", f.name, steps[10]);
        assert_eq!(r.finish(), 15);
    });
}

// ---- speed

#[test]
fn speed() {
    both(|f| {
        let r = Run::new(f, "regions", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        assert!(v.regions.len() > 5000, "{}", v.regions.len());
        let timed = |n: u32, c: &dyn Fn() -> Do| {
            let mut all: Vec<_> = (0..n)
                .map(|_| {
                    let start = Instant::now();
                    r.next(c());
                    start.elapsed()
                })
                .collect();
            all.sort();
            (all[all.len() / 2], all[all.len() * 95 / 100])
        };
        // A full look at the program: every thread, every region.
        r.set(Do::AddBreakpoint(Breakpoint::at(f.at("sequence"))));
        let start = Instant::now();
        let v = r.next(Do::Continue);
        let full = start.elapsed();
        assert_eq!(hit(&v), Some(2));
        let (into, into95) = timed(200, &|| Do::StepInto);
        let m = r.session.memory();
        let big = v.regions.iter().filter(|g| g.kind == RegionKind::Image && g.read).max_by_key(|g| g.range.end - g.range.start).unwrap().range.clone();
        let mut b = vec![0; (big.end - big.start) as usize];
        let start = Instant::now();
        assert_eq!(m.read(big.start, &mut b), b.len());
        println!(
            "{}: {} regions, step {into:?} (95%: {into95:?}), continue to breakpoint and look at everything {full:?}, {} KB read in {:?}",
            f.name, v.regions.len(), b.len() >> 10, start.elapsed()
        );
        assert_eq!(r.finish(), 5);
        assert!(into < Duration::from_millis(10), "{into:?} for one step");
    });
}

#[test]
fn nothing_leaks() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    // Other tests open handles at the same time, so this one runs in a process of its own.
    if std::env::var_os("HEXED_COUNT_HANDLES").is_none() {
        let mut child = Guard(Command::new(std::env::current_exe().unwrap()).args(["nothing_leaks", "--exact", "--nocapture"]).env("HEXED_COUNT_HANDLES", "1").spawn().unwrap());
        assert_eq!(wait_for(&mut child.0), 0);
        return;
    }
    let count = || {
        let mut n = 0;
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
        n
    };
    let once = || {
        both(|f| {
            let r = Run::new(f, "reload", vec![Breakpoint::at(f.at("marker"))]);
            r.end();
            let logged = Breakpoint { then: Then::Log, ..Breakpoint::at(f.at("counted")) };
            let r = Run::new(f, "calls", vec![Breakpoint::at(f.at("counted")), logged]);
            r.session.send(Do::Learn(Learn { on: true, round: 1, starts: vec![f.at("counted"), f.at("marker")], ..Default::default() }));
            r.first();
            // Asks another thread, and that one duplicates it.
            for value in (4..0x100).step_by(4) {
                r.session.handle(value);
            }
            drop(r);
            let child = undebugged(f, "wait");
            // Pausing it asks who waits for whom.
            Run::attach(child.0.id(), vec![]).first();
        });
    };
    once();
    {
        let s = Run::new(&WIDE, "wait", vec![]);
        s.until("it runs", |v| v.threads.len() > 1);
        let used = || {
            use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetProcessTimes};
            let mut t = [FILETIME::default(); 4];
            let [a, b, kernel, user] = &mut t;
            unsafe { GetProcessTimes(GetCurrentProcess(), a, b, kernel, user) };
            Duration::from_nanos(100 * (kernel.dwLowDateTime as u64 + user.dwLowDateTime as u64))
        };
        let before = used();
        std::thread::sleep(Duration::from_secs(3));
        println!("handles: and {:?} of processor time in 3 s while the program runs", used() - before);
    }
    let before = count();
    for _ in 0..5 {
        once();
    }
    let after = count();
    println!("handles: {before} before, {after} after 30 sessions");
    assert!(after <= before + 5, "{before} to {after}");
}

/// Looking at a program must not make anything run in it: a thread that Windows hides from debuggers
/// would die of the breakpoint, and the program with it.
#[test]
fn pauses_start_no_thread() {
    both(|f| {
        let begin = Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(Place::Export("ntdll.dll".into(), "RtlUserThreadStart".into())) };
        let pass = Breakpoint { trigger: Trigger::Throw(0), then: Then::Pass, ..Breakpoint::at(Place::Anywhere) };
        let r = Run::new(f, "restless", vec![begin, pass]);
        r.wait_for_flag(f, "ready");
        let go_on = address(&r.session.view(), &f.at("go_on"));
        for _ in 0..40 {
            assert!(r.next(Do::Pause).stopped(), "{}: {:?}", f.name, r.session.view().status);
            std::thread::sleep(Duration::from_millis(50));
            r.session.send(Do::Continue);
        }
        r.next(Do::Pause);
        r.session.send(Do::Write(go_on, vec![1]));
        assert_eq!(r.finish(), 1, "{}", f.name);
    });
}

#[test]
fn wakes_after_every_view() {
    let calls = Arc::new(AtomicUsize::new(0));
    let theirs = calls.clone();
    let s = Session::launch(launch(&WIDE, "exit"), vec![], move || {
        theirs.fetch_add(1, Ordering::SeqCst);
    });
    let start = Instant::now();
    while s.view().alive() {
        assert!(start.elapsed() < LIMIT);
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(calls.load(Ordering::SeqCst) as u64, s.view().revision);
}

/// A step within ranges of code ends where they do, or in the caller. Loops run freely, and a deeper
/// call of the same function is not the end.
#[test]
fn steps_within() {
    both(|f| {
        let bits = if f.name.contains("64") { 64 } else { 32 };
        for (what, name) in [("around", "around"), ("recurse", "recurse")] {
            let r = Run::new(f, what, vec![Breakpoint { ..Breakpoint::at(f.at(name)) }]);
            let v = r.first();
            let (at, sp) = (v.ip().unwrap(), v.sp().unwrap());
            let mut code = [0; 0x200];
            assert_eq!(r.session.memory().read(at, &mut code), code.len());
            let mut end = at;
            for i in iced_x86::Decoder::with_ip(bits, &code, at, 0).iter() {
                end = i.next_ip();
                // The last of them, with nothing but padding behind it.
                if i.flow_control() == iced_x86::FlowControl::Return && code.get((end - at) as usize) == Some(&0xCC) {
                    break;
                }
            }
            r.set(Do::RemoveBreakpoint(1));
            let start = Instant::now();
            let v = r.next(Do::StepWithin { ranges: vec![at..end], into: None });
            println!("{bits} {what}: {:?}, {:X?}", start.elapsed(), (at, end, v.ip()));
            assert_eq!(v.status, Status::Stopped(Reason::Step), "{bits} {what}");
            assert!(!(at..end).contains(&v.ip().unwrap()) || what == "recurse", "{bits} {what}");
            assert_eq!(v.sp(), Some(sp + bits as u64 / 8), "back in the caller, {bits} {what}");
            assert_eq!(v.register(if bits == 64 { "rax" } else { "eax" }), Some(if what == "around" { 7 } else { 16 }), "{bits} {what}");
            r.session.send(Do::Stop);
        }
        // Ranges that end behind the first instruction.
        let r = Run::new(f, "calls", vec![Breakpoint::at(f.at("counted"))]);
        let v = r.first();
        let at = v.ip().unwrap();
        let v = r.next(Do::StepWithin { ranges: vec![at..at + 1], into: None });
        assert_eq!(v.status, Status::Stopped(Reason::Step));
        assert_ne!(v.ip(), Some(at));
    });
}

/// A step from before the start leaves nothing behind that ends the program later, even if its threads hardly
/// ever get their turn, as on a computer with too much to do.
#[test]
fn let_go_without_a_processor() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::System::Threading::*;
    // One of the last processors that this test may use itself.
    let (mut own, mut all) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut own, &mut all) };
    let one = 1usize << (usize::BITS - 1 - own.leading_zeros() - (std::process::id() / 4 % 8));
    let over = std::sync::Arc::new(AtomicBool::new(false));
    let rest = std::sync::Arc::new(AtomicBool::new(false));
    let hog = std::thread::spawn({
        let (over, rest) = (over.clone(), rest.clone());
        move || {
            unsafe {
                SetThreadAffinityMask(GetCurrentThread(), one);
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            }
            while !over.load(Ordering::Relaxed) {
                let begun = Instant::now();
                while begun.elapsed() < Duration::from_millis(12) {
                    std::hint::spin_loop();
                }
                std::thread::sleep(Duration::from_micros(200));
                while rest.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    });
    let dead = std::cell::RefCell::new(vec![]);
    both(|f| {
        for round in 0..12 {
            let r = Run::new(f, "steps", vec![]);
            let mut v = r.next(Do::Pause);
            for _ in 0..round % 6 {
                if v.alive() {
                    v = r.next(if round % 2 == 0 { Do::StepInto } else { Do::StepOver });
                }
            }
            if v.stopped() {
                unsafe {
                    let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION, 0, v.pid);
                    assert_ne!(SetProcessAffinityMask(h, one), 0);
                    windows_sys::Win32::Foundation::CloseHandle(h);
                }
                let handle = open(v.pid);
                let begun = Instant::now();
                r.session.send(Do::StepInto);
                r.session.send(Do::Detach);
                r.until("detached", |v| !v.alive());
                drop(r);
                let took = begun.elapsed().as_millis();
                // What became of it, it may tell faster.
                rest.store(true, Ordering::Relaxed);
                let code = exit_code(handle);
                rest.store(false, Ordering::Relaxed);
                if code != 5 {
                    dead.borrow_mut().push(format!("round {round} of {}: {code:X}, let go in {took} ms", f.name));
                }
            }
        }
    });
    over.store(true, Ordering::Relaxed);
    hog.join().unwrap();
    assert!(dead.borrow().is_empty(), "{:#?}", dead.borrow());
}

/// An ordinary breakpoint comes to where a thread has just been counted by a debug register, and before that
/// thread has told that it ran into it as well, the program is paused. It still counts once.
#[test]
fn a_breakpoint_joins_a_debug_register() {
    both(|f| {
        let counted = |trigger| Breakpoint { condition: "hits == 0".into(), trigger, ..Breakpoint::at(f.at("quiet_storm")) };
        let r = Run::new(f, "threads", vec![counted(Trigger::ExecuteHardware)]);
        let mut pauses = 0;
        while pauses < 300 && r.session.view().alive() {
            r.session.send(Do::AddBreakpoint(counted(Trigger::Execute)));
            let v = r.next(Do::Pause);
            pauses += 1;
            for b in v.breakpoints.iter().skip(1) {
                r.session.send(Do::RemoveBreakpoint(b.id));
            }
            // Also when it goes on with a step.
            if pauses % 2 == 0 {
                r.next(Do::StepInto);
            }
            r.session.send(Do::Continue);
        }
        assert_eq!(r.end(), 1);
        assert_eq!(r.session.view().breakpoints[0].hits, 2400, "{} after {pauses} pauses", f.name);
    });
}
