//! Recording what a program does: every step against the same steps made by hand, the way a value came,
//! going back for real, and running until something holds.
#![cfg(windows)]
mod common;
use common::*;
use hexed::{
    core::{ask::Ask, buffer::Buffer},
    dbg::{Breakpoint, Command as Do, FirstStop, Launch, Learn, Memory, Place, Reason, RecordAsk, Status, Then, Trigger, View, What, moment::{Moment, When}, recording::{self, Ended, FLAGS, IP, MODE, Recording}},
    re::{flow::{self, How, Want}, image, phrase::plain},
    ui::{App, commands::Cmd, doc::{Action, Doc}, look::Look, moment::State},
};
use eframe::egui::{Key, vec2};
use egui_kittest::Harness;
use iced_x86::Register;
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

static PROGRAMS: LazyLock<Vec<Fixture>> = LazyLock::new(|| {
    let narrow = build("record", 32);
    if narrow.is_none() {
        eprintln!("NOT TESTED: 32-bit programs, because there is no x86 compiler");
    }
    [Some(build("record", 64).expect("the x64 compiler")), narrow].into_iter().flatten().collect()
});

/// The same as Visual Studio builds "Debug", and as a library.
static DEBUG: LazyLock<Vec<Fixture>> = LazyLock::new(|| {
    let build = |f: &Fixture| {
        let path = other(f, "debug", "exe", &["/Od", "/RTC1", "/MTd"], &["/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL"]);
        Fixture { name: path.file_name().unwrap().to_str().unwrap().into(), exports: exports(&path), path }
    };
    PROGRAMS.iter().map(build).collect()
});
static LIBRARIES: LazyLock<Vec<PathBuf>> = LazyLock::new(|| PROGRAMS.iter().map(|f| other(f, "library", "dll", &["/O2", "/MT", "/LD"], &[])).collect());

fn other(f: &Fixture, kind: &str, end: &str, how: &[&str], link: &[&str]) -> PathBuf {
    let bits = if f.name.contains("64") { 64 } else { 32 };
    let target = if bits == 64 { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" };
    let name = format!("{kind}{bits}.{end}");
    // Beside the program, so it is built anew when the source changes.
    let dir = f.path.parent().unwrap().join(kind);
    let _turn = (!dir.exists()).then(common::turn);
    if !dir.exists() {
        let work = dir.with_extension(std::process::id().to_string());
        std::fs::create_dir_all(&work).unwrap();
        let mut cl = cc::windows_registry::find(target, "cl.exe").unwrap();
        cl.current_dir(&work).args(["/nologo", "/EHsc", "/std:c++17", "/Zi"]).args(how).arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/record.cpp"));
        let out = cl.arg(format!("/Fe:{name}")).arg("/link").args(link).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        common::into_place(&work, &dir);
    }
    dir.join(name)
}

fn each(check: impl Fn(&Fixture)) {
    PROGRAMS.iter().for_each(check);
}

/// As `R` does it.
fn record(v: &View) -> Do {
    Do::Record(RecordAsk { steps: 100_000, bytes: 64 << 20, millis: 30_000, own: recording::own(&v.modules) })
}

/// Stopped at the first instruction of a function.
fn at(f: &Fixture, what: &str, function: &str) -> (Run, Arc<View>) {
    let r = Run::new(f, what, vec![Breakpoint::at(f.at(function))]);
    let v = r.first();
    assert_eq!(hit(&v), Some(1), "{what}");
    (r, v)
}

#[track_caller]
fn recorded(r: &Run, v: &View, how: Ended) -> (Arc<Recording>, Arc<View>) {
    let after = r.next(record(v));
    let made = r.session.recording().expect("a recording");
    assert_eq!(made.ended(), &how);
    assert_eq!(after.status, Status::Stopped(Reason::Recorded(how)));
    (made, after)
}

/// Registers as a recording has them.
fn registers(v: &View, wide: bool) -> [u64; 18] {
    let mut all: [u64; 18] = std::array::from_fn(|i| v.registers.iter().find(|r| r.name == recording::name(i, wide)).map_or(0, |r| r.value as u64));
    all[FLAGS] &= !0x10100;
    all
}

/// Where a value came from, as the References panel lists it, newest first.
fn chain(f: &Fixture, r: &Run, v: &Arc<View>, made: &Recording, want: &Want) -> (Vec<(How, String)>, bool, Option<String>) {
    let mut doc = Doc::new(1, Buffer::open(&f.path).unwrap(), 0.0);
    doc.image = image::parse(&std::fs::read(&f.path).unwrap()).map(Arc::new);
    let moment = Moment::now(v.clone(), r.session.memory());
    let journal = r.journal();
    let look = Look { moment: Some(&moment), now: Some(v), recording: Some(made), journal: &journal, ..Look::empty() };
    let (all, exact) = flow::origin(&look.on(&doc), want);
    (all.iter().map(|c| (c.kind, plain(&c.text))).collect(), exact, flow::path(&all))
}

/// The way of what a function returns, where it was recorded, and the program after that.
fn way(f: &Fixture, what: &str, function: &str) -> (Vec<(How, String)>, bool, Option<String>, Arc<Recording>, Run) {
    let (r, v) = at(f, what, function);
    let (made, after) = recorded(&r, &v, Ended::Returned);
    let (all, exact, path) = chain(f, &r, &after, &made, &Want::Register(0));
    eprintln!("{} {what}: exact {exact} {all:#?}", f.name);
    (all, exact, path, made, r)
}

/// Every step of a recording is what stepping by hand shows, in the same program after going back and in
/// another one, where only addresses differ.
#[test]
fn every_step_is_what_it_was() {
    each(|f| {
        let wide = f.name.contains("64");
        let (r, v) = at(f, "mixed", "mixed");
        let start = registers(&v, wide);
        let room = address(&v, &f.at("room"));
        let (made, after) = recorded(&r, &v, Ended::Returned);
        assert_eq!(made.unseen(0..made.len()), None, "nothing of it is Windows");
        assert_eq!(made.registers(0), start);
        assert_eq!(made.state(made.len()), Some(registers(&after, wide)));
        eprintln!("{}: {} steps of mixed", f.name, made.len());
        let memory = r.session.memory();

        // Before anything goes back, so that all the later writes have to be undone by the recording.
        let sp = start[4];
        let looked = |step: usize| {
            let t = made.then(step, true);
            let (mut a, mut b) = ([0; 256], [0; 192]);
            assert_eq!((t.read(room, &mut a, &*memory), t.read(sp - 128, &mut b, &*memory)), (256, 192));
            (a, b)
        };
        let all: Vec<_> = (0..=made.len() - 1).map(looked).collect();
        made.goes_back(0, true).unwrap();
        let mut v = r.next(made.rewind(0, true));
        assert_eq!(registers(&v, wide), start, "{:?}", r.log());

        let (other, mut w) = at(f, "mixed", "mixed");
        let (theirs, base) = (registers(&w, wide), v.module_at(room).unwrap().base);
        let moved = |x: u64| {
            // Addresses of the stack and of the program lie elsewhere in the other one.
            let stack = x.wrapping_sub(theirs[4]).wrapping_add(sp);
            if x.abs_diff(theirs[4]) < 0x10000 { stack } else { x }
        };
        let theirs_base = w.module_at(address(&w, &f.at("room"))).unwrap().base;
        for step in 0..made.len() {
            let (known, now) = (made.registers(step), registers(&v, wide));
            assert_eq!(known, now, "step {step} at {:X}", now[IP]);
            assert_eq!(all[step].0, r.read::<256>(room), "step {step} at {:X}", now[IP]);
            let hand = r.read::<192>(sp - 128);
            // Below the stack pointer whoever steps may leave traces.
            let from = (now[4].saturating_sub(sp - 128) as usize).min(192);
            assert_eq!(all[step].1[from..], hand[from..], "step {step} at {:X}", now[IP]);
            for x in v.registers.iter().filter_map(|x| Some((x.name.strip_prefix("xmm")?.parse::<u32>().ok()?, x.value))) {
                if let Some(known) = made.wide(step, Register::XMM0 + x.0) {
                    assert_eq!(known, x.1, "xmm{} at step {step}", x.0);
                }
            }
            if step % 8 == 0 || step < 60 {
                let one = registers(&w, wide);
                for i in (0..IP).filter(|i| start[*i] == theirs[*i] || known[*i] != start[*i]) {
                    let x = moved(one[i]);
                    let same = x == known[i] || x.wrapping_sub(theirs_base) == known[i].wrapping_sub(base);
                    assert!(same, "{} at step {step}: {:X} and {:X}", recording::name(i, wide), one[i], known[i]);
                }
                assert_eq!(one[IP] - theirs_base, now[IP] - base);
            }
            v = r.next(Do::StepInto);
            w = other.next(Do::StepInto);
        }
        assert_eq!(made.state(made.len()), Some(registers(&v, wide)));
        // The same end as without anybody watching.
        let code = Run::new(f, "mixed", vec![]).end();
        assert_eq!((r.finish(), other.finish()), (code, code));
    });
}

/// The whole way of a value, whatever it went through.
#[test]
fn a_value_is_followed_back() {
    each(|f| {
        let wide = f.name.contains("64");
        let r = Run::new(f, "ways", ["by_global", "by_copy", "by_xmm", "by_float", "by_call", "by_windows", "by_callback"].map(|n| Breakpoint::at(f.at(n))).into());
        let mut v = r.first();
        let mut way = |n: u32| {
            assert_eq!(hit(&v), Some(n));
            let (made, after) = recorded(&r, &v, Ended::Returned);
            let found = chain(f, &r, &after, &made, &Want::Register(0));
            eprintln!("{} {n}: {found:#?}", f.name);
            v = r.next(Do::Continue);
            found
        };
        let kinds = |c: &(Vec<(How, String)>, bool, Option<String>)| c.0.iter().map(|c| c.0).collect::<Vec<_>>();
        use How::*;
        let size = if wide { "8" } else { "4" };

        let c = way(1);
        assert_eq!((kinds(&c), c.1), (vec![Copied, Global], true));
        let root = format!("[[{}+{:X}]", f.name, f.exports["root"]);
        let path = c.2.unwrap();
        assert!(path.contains(&root) && path.ends_with(&format!("+{}]", if wide { "C" } else { "8" })), "{path} has {root}, {size}");

        // `rep movsb` in 32 rounds is one copy.
        let c = way(2);
        assert_eq!((kinds(&c), c.1), (vec![Copied, Written, Global], true));
        assert!(c.2.unwrap().contains(&format!("{:X}", f.exports["from"] + 4)));

        let c = way(3);
        assert_eq!((kinds(&c), c.1), (vec![Copied, Written, Copied, Global], true));
        assert!(c.2.unwrap().contains(&format!("{:X}", f.exports["from"] + 4)));

        // Out of a number with a fraction, back into the one without.
        let c = way(4);
        assert_eq!((c.0.last().unwrap().0, c.1), (Global, true));
        assert_eq!(kinds(&c).iter().filter(|k| **k == Computed).count(), 2);
        assert!(c.2.unwrap().contains(&format!("{:X}", f.exports["plain"] + 4)));

        let c = way(5);
        assert_eq!((c.0.last().unwrap().0, c.1), (Global, true));
        assert!(c.2.unwrap().contains(&format!("{:X}", f.exports["plain"] + 8)));

        let c = way(6);
        assert_eq!((c.0.last().unwrap(), c.1), (&(Result, "result of GetCurrentProcessId".into()), true));

        let c = way(7);
        assert_eq!((c.0.last().unwrap().0, c.1), (Global, true));
        assert!(c.2.unwrap().contains(&format!("{:X}", f.exports["plain"] + 12)));
        assert_eq!(v.status, Status::Exited(7));
    });
}

/// Calls that run over change more than they seem to, and less than one would think.
#[test]
fn what_calls_do_is_seen() {
    each(|f| {
        let ends = |what: &str, says: &str, exact: bool| {
            let (all, is, path, _, r) = way(f, what, what.split(' ').next().unwrap());
            assert_eq!((all.last().unwrap().1.as_str(), is), (says, exact), "{what}");
            r.finish();
            path
        };
        // Beside the pointer that it was called through.
        ends("by_table", "written while Sleep ran", true);
        // Behind a page that is gone.
        ends("by_gone", "written while GetSystemTimeAsFileTime ran", true);
        let (all, exact, ..) = way(f, "by_high", "by_high");
        assert!(!exact && all.iter().any(|a| a.1.ends_with(", or by QueryPerformanceFrequency, which left it as it was")), "{all:?}");
        let (_, exact, path, ..) = way(f, "by_memcpy", "by_memcpy");
        assert!(exact && path.unwrap().contains(&format!("{:X}", f.exports["from"] + 4)));
    });
}

/// What a call leaves below the stack pointer is found there by whoever reads what he has not set.
#[test]
fn what_lies_on_the_stack_is_not_from_before() {
    each(|f| {
        let mut left = 0;
        for i in [150, 180, 200, 220, 235, 240, 248, 250] {
            let (r, v) = at(f, &format!("by_leftover {i}"), "by_leftover");
            let sp = registers(&v, f.name.contains("64"))[4];
            let before = r.read::<8192>(sp - 8192);
            let (made, after) = recorded(&r, &v, Ended::Returned);
            let (at, value, _) = (0..made.len()).rev().filter(|n| made.instruction(*n).unwrap().op_count() == 2).find_map(|n| made.reads(n).first().copied()).unwrap();
            let k = (at + 8192 - sp) as usize;
            let was = u32::from_le_bytes(before[k..k + 4].try_into().unwrap()) as u64;
            let (all, exact, _) = chain(f, &r, &after, &made, &Want::Register(0));
            // Whatever it says, it does not say that nothing has happened there.
            let sure = exact && all.last().unwrap().1.contains("already when the recording began");
            assert!(was == value || !sure, "{} a[{i}] at {at:X} was {was:X} and is {value:X}: {all:?}", f.name);
            left += (was != value && all.last().unwrap().1.contains("GetEnvironmentVariableA")) as u32;
        }
        assert!(left > 0, "it was never named");
    });
}

/// What comes out of an instruction need not come from all that it names.
#[test]
fn what_an_instruction_makes_of_it() {
    each(|f| {
        let wide = f.name.contains("64");
        // Of the two numbers in one register it is the right one.
        let (_, exact, path, ..) = way(f, "by_half", "by_half");
        assert!(exact && path.unwrap().contains(&format!("{:X}", f.exports["plain"] + 4)));
        // Made of the argument, and not of what was in the register.
        let (all, _, path, ..) = way(f, "by_minus", "by_minus");
        assert!(path.is_none() && all.iter().any(|a| a.1.starts_with("decided by neg")), "{all:?}");
        let (all, exact, ..) = way(f, "by_all", "by_all");
        assert_eq!((all.last().unwrap().1.as_str(), exact), (if wide { "always 0xFFFFFFFFFFFFFFFF" } else { "always 0xFFFFFFFF" }, true));
        // Nobody has written this in between, and still it is not what it was.
        let (all, ..) = way(f, "by_clock", "by_clock");
        assert!(all.last().unwrap().1.starts_with("changed outside the recording's sight after"), "{all:?}");
    });
}

/// The value beside the pointer as it was before the call that let somebody else write it.
#[test]
fn before_a_call_there_is_what_was_there() {
    each(|f| {
        let (r, v) = at(f, "by_table", "by_table");
        let value = address(&v, &f.at("table")) + if f.name.contains("64") { 8 } else { 4 };
        assert_eq!(r.read::<4>(value), [0; 4]);
        let (made, after) = recorded(&r, &v, Ended::Returned);
        let m = State::default().moment(When::Step(1), &after, &r.session.memory(), Some(&made)).unwrap();
        let mut b = [0; 4];
        assert_eq!((Memory::read(&m, value, &mut b), b, m.sure(value..value + 4)), (4, [0; 4], true));
        assert_eq!(r.read::<4>(value), [5, 0, 0, 0]);
    });
}

/// The text goes into Windows by its address, and what comes out was made from it.
#[test]
fn an_input_goes_through_windows() {
    each(|f| {
        let (r, v) = at(f, "asked", "asked");
        let (made, _) = recorded(&r, &v, Ended::Returned);
        let text = address(&v, &f.at("to"));
        let reached: Vec<u32> = flow::reached(&made, &[text..text + 11]).into_iter().flatten().collect();
        let call = (0..made.len()).find(|n| made.blind(*n).is_some()).unwrap() as u32;
        let kept = address(&v, &f.at("kept"));
        let store = made.writes(0..made.len()).iter().find(|w| w.at == kept).unwrap().step;
        assert!(reached.contains(&call) && reached.contains(&store), "{reached:?} has {call} and {store}");
        assert_eq!(r.finish(), 11);
    });
}

/// Every register of every step is that of the same step made by hand, also those that instructions change
/// without naming them.
#[test]
fn registers_for_fractions_and_vectors() {
    each(|f| {
        let vectors = std::arch::is_x86_feature_detected!("avx2");
        for what in ["x87", "holds", "rounding", "wide_ones"].into_iter().filter(|w| vectors || *w != "wide_ones") {
            let (r, v) = at(f, what, what);
            let (made, _) = recorded(&r, &v, Ended::Returned);
            // A value that is returned on the x87 stack cannot be taken back.
            let mut v = r.next(made.rewind(0, true));
            for step in 0..made.len() {
                let mut seen = 0;
                for x in &v.registers {
                    let numbered = |prefix: &str, end: &str| x.name.strip_prefix(prefix)?.strip_suffix(end)?.parse::<u32>().ok();
                    let register = numbered("xmm", "").map(|n| Register::XMM0 + n).or(numbered("ymm", "h").map(|n| Register::YMM0 + n)).or(numbered("st", "").map(|n| Register::ST0 + n));
                    let mode = MODE.iter().position(|m| *m == x.name).map(|m| made.mode_at(step).unwrap()[m].into());
                    let Some(known) = register.map(|g| made.wide(step, g)).or(mode.map(Some)) else { continue };
                    assert_eq!(known, Some(x.value), "{} {what}: {} before step {step}, {}", f.name, x.name, made.instruction(step).unwrap());
                    seen += 1;
                }
                assert!(seen >= 20, "{seen}");
                v = r.next(Do::StepInto);
            }
        }
    });
}

/// The program goes on with the way of calculating that it had then.
#[test]
fn going_back_takes_the_rounding_along() {
    each(|f| {
        let code = Run::new(f, "rounding", vec![]).end();
        assert_ne!(code >> 8, code & 0xFF, "it makes a difference");
        let (r, v) = at(f, "rounding", "rounding");
        let (made, _) = recorded(&r, &v, Ended::Returned);
        drop(r);
        for step in 0..made.len() {
            let (r, v) = at(f, "rounding", "rounding");
            let (made, _) = recorded(&r, &v, Ended::Returned);
            made.goes_back(step, true).unwrap();
            r.next(made.rewind(step, true));
            assert_eq!(r.finish(), code, "{} from step {step}, {}", f.name, made.instruction(step).unwrap());
        }
    });
}

/// There functions are handed out by the address of a jump.
#[test]
fn callbacks_of_a_debug_build() {
    for f in &*DEBUG {
        let (all, exact, path, made, r) = way(f, "by_callback", "by_callback");
        assert!(!made.at(address(&r.session.view(), &f.at("called_back"))).is_empty());
        assert!(exact && path.is_some_and(|p| p.contains(&format!("{:X}", f.exports["plain"] + 12))), "{all:?}");
    }
}

/// Wherever it begins, it ends where the function returns to, also if that has moved its stack.
#[test]
fn it_ends_at_home() {
    if !std::arch::is_x86_feature_detected!("avx2") {
        return eprintln!("NOT TESTED: functions with an aligned stack, because this processor has no AVX2");
    }
    for f in PROGRAMS.iter().chain(&*DEBUG) {
        let wide = f.name.contains("64");
        for steps in [0, 1, 2, 4, 6, 9] {
            let (r, v) = at(f, "wide_ones", "wide_ones");
            let sp = registers(&v, wide)[4];
            let home = if wide { u64::from_le_bytes(r.read(sp)) } else { u32::from_le_bytes(r.read(sp)).into() };
            let v = (0..steps).fold(v, |_, _| r.next(Do::StepOver));
            let (_, after) = recorded(&r, &v, Ended::Returned);
            assert_eq!(registers(&after, wide)[IP], home, "{} after {steps} steps", f.name);
        }
    }
}

/// A library that throws and catches by itself is a call like others. What gets out of it ends the recording.
#[test]
fn a_library_that_throws() {
    for (f, library) in PROGRAMS.iter().zip(&*LIBRARIES) {
        for (function, code) in [("careful", 11), ("throws", 16)] {
            let what = format!("library \"{}\" {function}", library.display());
            let (r, v) = at(f, &what, "by_library");
            let ask = RecordAsk { steps: 100_000, bytes: 64 << 20, millis: 30_000, own: vec![f.name.clone()] };
            let after = r.next(Do::Record(ask));
            let made = r.session.recording().unwrap();
            let how = if function == "careful" { Ended::Returned } else { Ended::Exception(0xE06D7363) };
            assert_eq!((made.ended(), &after.status), (&how, &Status::Stopped(Reason::Recorded(how.clone()))), "{}", f.name);
            assert!((0..made.len()).any(|n| made.blind(n) == Some(function)));
            assert_eq!(after.thread, v.thread);
            assert_eq!(r.finish(), code, "{} {function}", f.name);
        }
    }
}

/// What another thread did in between is not made up.
#[test]
fn what_nobody_saw_is_said() {
    each(|f| {
        let (r, v) = at(f, "another", "both");
        let (made, after) = recorded(&r, &v, Ended::Returned);
        let of = |name: &str| {
            let va = address(&after, &f.at(name)) + if name == "distant" { 6000 } else { 0 };
            chain(f, &r, &after, &made, &Want::Memory(va..va + 4))
        };
        // The recording has written there itself, so it was watched while Windows ran the other one.
        let c = of("shared");
        assert_eq!((c.0, c.1), (vec![(How::Result, "written while Sleep ran".into())], true));
        // This was first read when it had been written already.
        let c = of("distant");
        assert_eq!((c.0, c.1), (vec![(How::Unknown, "there already when first read, perhaps from Sleep".into())], false));
        assert_eq!(r.finish(), 708);
    });
}

#[test]
fn a_breakpoint_ends_it_and_counts_once() {
    each(|f| {
        let r = Run::new(f, "mixed", vec![Breakpoint::at(f.at("mixed")), Breakpoint::at(f.at("inner"))]);
        let v = r.first();
        let after = r.next(record(&v));
        assert_eq!(hit(&after), Some(2));
        assert_eq!(after.breakpoints.iter().map(|b| b.hits).collect::<Vec<_>>(), [1, 1]);
        let made = r.session.recording().unwrap();
        assert_eq!(made.ended(), &Ended::Breakpoint(2, v.thread));
        assert_eq!(made.state(made.len()).unwrap()[IP], address(&after, &f.at("inner")));
        // From there on another, which begins with the breakpoint it stands on and meets it no more.
        let (made, after) = recorded(&r, &after, Ended::Returned);
        assert_eq!(made.ip(0), address(&after, &f.at("inner")));
        assert_eq!(after.breakpoints[1].hits, 1);
    });
}

/// An exception ends it, also one that the program itself takes.
#[test]
fn an_exception_ends_it() {
    each(|f| {
        let (r, v) = at(f, "thrown", "thrown");
        let after = r.next(record(&v));
        assert!(matches!(after.status, Status::Stopped(Reason::Exception { code: 0xE06D7363, .. })), "{:?}", after.status);
        assert_eq!(r.session.recording().unwrap().ended(), &Ended::Exception(0xE06D7363));
        assert_eq!(r.next(Do::ContinueWithException).status, Status::Exited(41));
    });
}

/// What is only written down on the way changes nothing: neither the steps nor how it ends.
#[test]
fn logs_and_marks_do_not_disturb_it() {
    each(|f| {
        let plain = {
            let (r, v) = at(f, "mixed", "mixed");
            recorded(&r, &v, Ended::Returned).0
        };
        let log = |place: Place, text: &str| Breakpoint { then: Then::Log, log: text.into(), ..Breakpoint::at(place) };
        let r = Run::new(f, "mixed", vec![Breakpoint::at(f.at("mixed")), log(f.at("inner"), "here"), log(f.at("inner"), "")]);
        let v = r.first();
        let starts: Vec<Place> = ["inner", "mixed"].map(|n| f.at(n)).into();
        r.set(Do::Learn(Learn { on: true, round: 1, starts: starts.clone(), blocks: vec![], calls: starts }));
        let (made, after) = recorded(&r, &v, Ended::Returned);
        assert_eq!(made.len(), plain.len());
        let from = |made: &Recording, n| made.ip(n).wrapping_sub(made.ip(0));
        assert!((0..made.len()).all(|n| from(&made, n) == from(&plain, n)));
        let inner = address(&after, &f.at("inner"));
        let calls = (0..made.len()).filter(|n| made.ip(*n) == inner).count() as u64;
        assert!(calls > 1);
        assert_eq!(after.breakpoints.iter().map(|b| b.hits).collect::<Vec<_>>(), [1, calls, calls]);
        let journal = r.journal();
        let all: Vec<_> = journal.rows().map(|e| &e.what).collect();
        assert!(all.iter().any(|w| matches!(w, What::Logged { text, .. } if text == "here")), "{all:?}");
        assert!(all.iter().any(|w| matches!(w, What::Call { .. })), "{all:?}");
        r.finish();
    });
}

/// A row that says to let exceptions pass is about running programs. The recording still ends at the throw,
/// because no step leads on, and going on hands it to the program.
#[test]
fn an_exception_that_is_let_pass_ends_it_too() {
    each(|f| {
        for then in [Then::Pass, Then::Log] {
            let row = Breakpoint { trigger: Trigger::Throw(0), then, ..Breakpoint::at(Place::Anywhere) };
            let r = Run::new(f, "thrown", vec![Breakpoint::at(f.at("thrown")), row.clone()]);
            let v = r.first();
            let after = r.next(record(&v));
            assert!(matches!(after.status, Status::Stopped(Reason::Exception { code: 0xE06D7363, .. })), "{:?}", after.status);
            assert_eq!(r.session.recording().unwrap().ended(), &Ended::Exception(0xE06D7363));
            assert_eq!(r.next(Do::Continue).status, Status::Exited(41));
            // Without a recording nothing stops.
            let r = Run::new(f, "thrown", vec![row]);
            r.first();
            assert_eq!(r.next(Do::Continue).status, Status::Exited(41));
        }
    });
}

/// Seven others run through the same code, and through the same places where calls come back to.
#[test]
fn eight_threads() {
    each(|f| {
        let (r, v) = at(f, "crowd", "crowded");
        r.set(Do::RemoveBreakpoint(1));
        let (made, after) = recorded(&r, &v, Ended::Returned);
        assert_eq!((made.thread(), after.thread), (v.thread, v.thread));
        let calls: Vec<_> = (0..made.len()).filter_map(|n| made.blind(n)).collect();
        assert_eq!(calls, ["GetCurrentThreadId"; 40]);
        // Each step follows from the one before: it is the next instruction, or where that one leads.
        for n in 1..made.len() {
            let i = made.instruction(n - 1).unwrap();
            let next = made.ip(n);
            assert!(next == i.next_ip() || i.flow_control() != iced_x86::FlowControl::Next, "step {n} at {next:X}");
        }
        assert_eq!(r.finish(), 8);
    });
}

/// Back to a step in the middle and on from there: the program ends as it would have.
#[test]
fn going_back_for_real() {
    each(|f| {
        let code = Run::new(f, "mixed", vec![]).end();
        let (r, v) = at(f, "mixed", "mixed");
        let (made, _) = recorded(&r, &v, Ended::Returned);
        let middle = made.len() / 2;
        let v = r.next(made.rewind(middle, true));
        assert_eq!(v.status, Status::Stopped(Reason::Step));
        assert_eq!(registers(&v, f.name.contains("64")), made.registers(middle));
        assert_eq!(r.finish(), code);
    });
}

/// Across a call into Windows only registers go back, and it says which call that was.
#[test]
fn going_back_is_refused_by_name() {
    each(|f| {
        let code = Run::new(f, "windows", vec![]).end();
        let (r, v) = at(f, "windows", "with_windows");
        let (made, after) = recorded(&r, &v, Ended::Returned);
        let why = made.goes_back(0, true).unwrap_err();
        assert!(why.starts_with("GetCurrentProcessId ran in between"), "{why}");
        // The engine does not take the word of whoever asks.
        let whole = made.rewind(0, true);
        let v = r.set(whole);
        assert_eq!((v.stop, v.registers == after.registers), (after.stop, true));
        assert!(r.log().iter().any(|l| l.contains("It cannot go on from there: GetCurrentProcessId ran in between")), "{:#?}", r.log());
        // Behind the call nothing is in the way.
        let after_it = (0..made.len()).rfind(|n| made.blind(*n).is_some()).unwrap() + 1;
        made.goes_back(after_it, true).unwrap();
        // The function works out the same from its registers alone.
        made.goes_back(0, false).unwrap();
        let v = r.next(made.rewind(0, false));
        assert_eq!(registers(&v, f.name.contains("64")), made.registers(0));
        assert_eq!(r.finish(), code);
        // Once the program has gone on there is nothing to go back to.
        let (r, v) = at(f, "mixed", "mixed");
        let (made, _) = recorded(&r, &v, Ended::Returned);
        let v = r.next(Do::StepInto);
        assert_eq!(r.set(made.rewind(3, true)).stop, v.stop);
        assert!(r.log().iter().any(|l| l.contains("the program has gone on since")), "{:#?}", r.log());
    });
}

/// The window's view of a step has what the program had, and says what it does not know.
#[test]
fn a_step_can_be_looked_at() {
    each(|f| {
        let (r, v) = at(f, "windows", "with_windows");
        let (made, after) = recorded(&r, &v, Ended::Returned);
        let memory = r.session.memory();
        let state = State::default();
        let kept = address(&after, &f.at("kept"));
        let last = |step: usize| {
            let m = state.moment(When::Step(step as u32), &after, &memory, Some(&made)).unwrap();
            assert_eq!(m.view.ip(), Some(made.ip(step)));
            assert_eq!(registers(&m.view, f.name.contains("64")), made.registers(step));
            let mut b = [0; 4];
            assert_eq!(Memory::read(&m, kept, &mut b), 4, "step {step}");
            i32::from_le_bytes(b)
        };
        // `inner(2, 1)` is 7, and 5 more are 12.
        let all: Vec<i32> = (0..made.len()).map(last).collect();
        let mut different = all.clone();
        different.dedup();
        assert_eq!(different, [0, 7, 12]);
        // Calls are those of the moment.
        let m = |n: usize| state.moment(When::Step(n as u32), &after, &memory, Some(&made)).unwrap();
        let inner = made.at(address(&after, &f.at("inner")));
        assert_eq!(inner.len(), 2);
        assert_eq!(m(inner[0] as usize).view.frames.len(), m(0).view.frames.len() + 1);
        assert_eq!(m(0).view.frames.iter().map(|f| f.ret).collect::<Vec<_>>(), v.frames.iter().map(|f| f.ret).collect::<Vec<_>>());
        assert!(state.moment(When::Step(made.len() as u32), &after, &memory, Some(&made)).is_none());
    });
}

#[test]
fn until_it_holds() {
    each(|f| {
        let bits = if f.name.contains("64") { 64 } else { 32 };
        let (r, v) = at(f, "mixed", "mixed");
        let room = address(&v, &f.at("room"));
        let ask = |t: String| Do::RunUntil(Ask::parse(&t, bits).unwrap());
        let v = r.next(ask(format!("byte [{room:X}+13] != 0")));
        assert_eq!(v.status, Status::Stopped(Reason::Until), "{:?}", r.log());
        assert_ne!(r.read::<1>(room + 0x13), [0]);
        assert!(r.session.recording().is_none(), "it keeps nothing");
        assert!(r.log().iter().any(|l| l.contains("It was true after")), "{:#?}", r.log());

        // One that never does ends by F6.
        let (r, _) = at(f, "spin", "spin");
        r.session.send(ask("1 == 2".into()));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(r.next(Do::Pause).status, Status::Stopped(Reason::Pause));
        assert!(r.log().iter().any(|l| l.contains("It was not true in")), "{:#?}", r.log());
        r.session.send(Do::Stop);
        r.end();
    });
}

/// The limits that `R` sets hold, and how fast it is gets printed.
#[test]
fn how_fast_it_is() {
    each(|f| {
        let (r, v) = at(f, "spin", "spin");
        let own = recording::own(&v.modules);
        let start = Instant::now();
        assert_eq!(r.next(Do::Record(RecordAsk { steps: 20_000, bytes: 64 << 20, millis: 30_000, own: own.clone() })).status, Status::Stopped(Reason::Recorded(Ended::Steps)));
        let took = start.elapsed().as_secs_f64();
        let made = r.session.recording().unwrap();
        assert_eq!(made.len(), 20_000);
        println!("{}: {:.0} steps a second, {} bytes each", f.name, 20_000.0 / took, made.size() / made.len());
        assert_eq!(r.next(Do::Record(RecordAsk { steps: u32::MAX, bytes: 1 << 16, millis: 30_000, own: own.clone() })).status, Status::Stopped(Reason::Recorded(Ended::Bytes)));
        assert_eq!(r.next(Do::Record(RecordAsk { steps: u32::MAX, bytes: u32::MAX, millis: 200, own })).status, Status::Stopped(Reason::Recorded(Ended::Time)));
        for why in [Ended::Steps, Ended::Bytes, Ended::Time] {
            assert!(r.log().contains(&why.text()), "{:#?}", r.log());
        }
        r.session.send(Do::Stop);
        r.end();
    });
}

/// The window with a real program under its debugger.
struct Window {
    h: Harness<'static, App>,
}

impl Window {
    /// Stopped at the first instruction of a function, with the program's memory in front.
    fn at(f: &Fixture, what: &str, function: &str) -> Self {
        let mut h = Harness::builder().with_size(vec2(1500.0, 940.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
            .allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self { h };
        w.settle();
        let path = w.doc().buffer.path.clone().unwrap();
        w.cursor(w.doc().image.as_ref().unwrap().base + f.exports[function]);
        w.h.key_press(Key::F9);
        w.h.run_steps(3);
        let l = Launch { program: f.path.clone(), arguments: what.into(), first_stop: FirstStop::Never, windowless: true, ..Default::default() };
        w.h.state_mut().settings.launches.insert(path, l);
        w.h.key_press(Key::F5);
        w.settle();
        w.h.key_press(Key::Enter);
        w.until("the breakpoint", |w| w.h.state().debug.view().is_some_and(|v| v.stopped() || !v.alive()));
        w.settle();
        w
    }
    fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    fn view(&self) -> Arc<View> {
        self.h.state().debug.view().unwrap()
    }
    fn when(&self) -> When {
        self.h.state().debug.past.when
    }
    fn cursor(&mut self, va: u64) {
        let (i, len) = (self.h.state().active, self.doc().len());
        let at = self.doc().image.as_ref().unwrap().va_to_offset(va).unwrap();
        self.h.state_mut().docs[i].view.move_to(at, false, len);
        self.h.run_steps(3);
    }
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < LIMIT, "never happened: {what}\n{:?}", self.h.state().messages());
            std::thread::sleep(Duration::from_millis(2));
            self.h.step();
        }
    }
    #[track_caller]
    fn settle(&mut self) {
        self.h.run_steps(20);
        self.until("background work is done", |w| !w.h.state().busy());
        self.h.run_steps(20);
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.h.run_steps(3);
    }
    #[track_caller]
    fn next(&mut self, c: Cmd) -> Arc<View> {
        let stop = self.view().stop;
        self.act(Action::Run(c));
        self.until("the next stop", |w| w.view().stop > stop || !w.view().alive());
        self.settle();
        self.view()
    }
    fn run(&mut self, c: Cmd) -> When {
        self.act(Action::Run(c));
        self.settle();
        self.when()
    }
    fn says(&self, what: &str) -> bool {
        self.h.state().messages().iter().any(|m| m.contains(what))
    }
    fn shot(&mut self, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        self.h.render().expect("render").save(format!("shots/record-{name}.png")).unwrap();
    }
}

/// As a person does it: record, walk, ask where a value came from, and go on from the middle.
#[test]
fn in_the_window() {
    each(|f| {
        let wide = f.name.contains("64");
        let code = Run::new(f, "mixed", vec![]).end();
        let mut w = Window::at(f, "mixed", "mixed");
        // The bytes it works on are an input. That can be said before anything is recorded.
        let room = address(&w.view(), &f.at("room"));
        w.act(Action::Input(room..room + 256));
        assert!(w.says("Record a function to see what this reaches"));
        let v = w.next(Cmd::Record);
        assert_eq!(v.status, Status::Stopped(Reason::Recorded(Ended::Returned)), "{:?}", w.h.state().messages());
        let made = w.h.state().debug.told.recording.clone().unwrap();
        let last = made.len() as u32 - 1;
        assert_eq!(w.run(Cmd::LookBack), When::Step(last));
        assert_eq!(w.run(Cmd::LookBack), When::Step(last - 1));
        assert_eq!(w.run(Cmd::StepInto), When::Step(last));
        assert_eq!(w.run(Cmd::StepInto), When::Now, "after the last step comes the present");
        let stop = w.view().stop;

        // From the first step to the call, over it, and to where the row runs again.
        w.act(Action::Look(When::Step(0)));
        w.settle();
        let inner = address(&v, &f.at("inner"));
        let calls = made.at(inner).to_vec();
        assert_eq!(calls.len(), 6);
        w.act(Action::Look(When::Step(calls[0] - 1)));
        w.settle();
        assert_eq!(w.doc().va(w.doc().view.cursor), Some(made.ip(calls[0] as usize - 1)), "the listing goes along");
        let When::Step(over) = w.run(Cmd::StepOver) else { panic!() };
        assert_eq!(made.ip(over as usize), made.instruction(calls[0] as usize - 1).unwrap().next_ip());
        w.cursor(inner);
        assert_eq!(w.run(Cmd::RunToCursor), When::Step(calls[1]));
        let m = w.h.state().debug.told.moment.clone().unwrap();
        assert_eq!((registers(&m.view, wide), m.view.frames.len()), (made.registers(calls[1] as usize), v.frames.len() + 2));
        // `inner` returns what it was made from.
        let When::Step(out) = w.run(Cmd::StepOut) else { panic!() };
        w.act(Action::WhereFrom(Want::Register(0)));
        w.settle();
        let (chain, exact) = w.h.state().debug.past.chain.clone();
        assert!(exact && chain[0].kind == How::Computed && chain[0].step.is_some_and(|s| s < out), "{chain:#?}");
        w.shot(if wide { "x64" } else { "x86" });

        // With the cursor on an instruction it is about what that takes: here the first argument.
        w.act(Action::Look(When::Step(calls[1])));
        w.settle();
        w.act(Action::Run(Cmd::WhereFrom));
        let (chain, exact) = w.h.state().debug.past.chain.clone();
        assert!(exact && chain.len() > 1 && chain[0].step.is_some_and(|s| s < calls[1]), "{chain:#?}");

        // The rows that worked with the input are known, and others are not among them.
        let reached: usize = w.h.state().debug.past.reached.iter().map(|r| r.len()).sum();
        assert!(reached > 100 && reached < made.len(), "{reached} of {}", made.len());
        w.act(Action::Look(When::Step(out)));
        w.settle();

        // Nothing of all that has moved the program. Going on from here does.
        assert_eq!(w.view().stop, stop);
        let v = w.next(Cmd::GoOnHere);
        assert_eq!((w.when(), registers(&v, wide)), (When::Now, made.registers(out as usize)), "{:?}", w.h.state().messages());
        assert_eq!(w.next(Cmd::DebugRun).status, Status::Exited(code));
    });
}

/// What cannot be done is said before anything is changed, and what is left has to be asked for twice.
#[test]
fn in_the_window_across_a_call() {
    each(|f| {
        let wide = f.name.contains("64");
        let code = Run::new(f, "windows", vec![]).end();
        let mut w = Window::at(f, "windows", "with_windows");
        let v = w.next(Cmd::Record);
        let made = w.h.state().debug.told.recording.clone().unwrap();
        // Into another function it asks first.
        let ready = address(&v, &f.at("ready"));
        w.cursor(ready);
        w.act(Action::Run(Cmd::GoOnHere));
        assert!(w.says("That is in another function"), "{:?}", w.h.state().messages());
        w.act(Action::Look(When::Step(0)));
        w.settle();
        w.act(Action::Run(Cmd::GoOnHere));
        assert!(w.says("GetCurrentProcessId ran in between"), "{:?}", w.h.state().messages());
        assert_eq!((w.view().stop, w.when()), (v.stop, When::Step(0)));
        let v = w.next(Cmd::GoOnHere);
        assert_eq!(registers(&v, wide), made.registers(0));
        assert_eq!(w.next(Cmd::DebugRun).status, Status::Exited(code));
    });
}
