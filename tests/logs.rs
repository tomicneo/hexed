//! Logging and learning without stopping, and going another way than the program would.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::dbg::{Batch, Breakpoint, Command as Do, Entry, FirstStop, Launch, Learn, Place, Reason, Status, Then, Trigger, What, Writer};
use std::{
    collections::BTreeSet,
    sync::LazyLock,
    time::{Duration, Instant},
};

static WIDE: LazyLock<Fixture> = LazyLock::new(|| build("logs", 64).expect("the x64 compiler"));
static NARROW: LazyLock<Option<Fixture>> = LazyLock::new(|| build("logs", 32));

/// Run a check on both kinds of the program of this file.
fn both(check: impl Fn(&Fixture)) {
    check(&WIDE);
    match &*NARROW {
        Some(f) => check(f),
        None => eprintln!("NOT TESTED: 32-bit programs, because there is no x86 compiler"),
    }
}

fn wide(f: &Fixture) -> bool {
    f.name == WIDE.name
}

fn log(place: Place, text: &str) -> Breakpoint {
    Breakpoint { then: Then::Log, log: text.into(), ..Breakpoint::at(place) }
}

/// One that is never left alone for the sake of speed, because it has a condition.
fn always(b: Breakpoint) -> Breakpoint {
    Breakpoint { condition: "hits > 0".into(), ..b }
}

fn row(trigger: Trigger, filter: &str, then: Then) -> Breakpoint {
    Breakpoint { trigger, filter: filter.into(), then, ..Breakpoint::at(Place::Anywhere) }
}

fn entries(r: &Run) -> Vec<Entry> {
    r.journal().rows().cloned().collect()
}

fn logged(r: &Run) -> Vec<String> {
    entries(r).into_iter().filter_map(|e| if let What::Logged { text, .. } = e.what { Some(text) } else { None }).collect()
}

fn remarks(r: &Run) -> Vec<String> {
    entries(r).into_iter().filter_map(|e| if let What::Remark(t) = e.what { Some(t) } else { None }).collect()
}

/// Arguments of calls to a place and what came back, in the order they were made.
fn calls(r: &Run, f: &Fixture, name: &str) -> Vec<([u64; 6], Option<u64>)> {
    let j = r.journal();
    let to = |e: &&Entry| matches!(&e.what, What::Call { to, .. } if to.offset == f.exports[name]);
    let returned = |e: &Entry| j.returned(e.seq).and_then(|r| if let What::Return { value, .. } = r.what { Some(value) } else { None });
    j.rows().filter(to).filter_map(|e| if let What::Call { args, .. } = &e.what { Some((*args, returned(e))) } else { None }).collect()
}

/// Stopped before anything of the program runs.
fn loaded(f: &Fixture, what: &str) -> Run {
    let r = Run::start(Launch { first_stop: FirstStop::Loader, ..launch(f, what) }, vec![]);
    assert!(r.first().stopped());
    r
}

/// Stopped at `marker`, from where on `points` are there.
fn from_marker(f: &Fixture, what: &str, points: Vec<Breakpoint>) -> Run {
    let r = Run::new(f, what, vec![Breakpoint { once: true, ..Breakpoint::at(f.at("marker")) }]);
    assert_eq!(hit(&r.first()), Some(1), "{:#?}", r.log());
    for b in points {
        r.set(Do::AddBreakpoint(b));
    }
    r
}

fn learn(calls: Vec<Place>) -> Do {
    Do::Learn(Learn { on: true, round: 1, calls, ..Default::default() })
}

fn here(r: &Run, f: &Fixture, name: &str) -> u64 {
    address(&r.session.view(), &f.at(name))
}

fn number(r: &Run, f: &Fixture, name: &str) -> u32 {
    u32::from_le_bytes(r.read(here(r, f, name)))
}

/// Where one function calls another by its address.
fn call_in(r: &Run, f: &Fixture, from: &str, name: &str) -> u64 {
    let (at, to) = (here(r, f, from), here(r, f, name));
    let code = r.read::<96>(at);
    let calls = |i: &usize| code[*i] == 0xE8 && (at + *i as u64 + 5).wrapping_add_signed(i32::from_le_bytes(code[i + 1..i + 5].try_into().unwrap()) as i64) == to;
    at + (0..90).find(calls).expect("a call") as u64
}

/// Everything about marks that a session tells.
#[derive(Default)]
struct Marks {
    all: Batch,
}

impl Marks {
    fn take(&mut self, r: &Run) {
        let b = r.session.take();
        self.all.modules = b.modules;
        self.all.marked.extend(b.marked);
        self.all.ran.extend(b.ran);
        self.all.entries.extend(b.entries);
        self.all.complete = b.complete.or(self.all.complete);
    }
    fn until(&mut self, r: &Run, done: impl Fn(&Batch) -> bool) {
        let start = Instant::now();
        loop {
            self.take(r);
            if done(&self.all) {
                return;
            }
            assert!(start.elapsed() < LIMIT, "marks: {} put, {} ran, complete {:?}", self.all.marked.len(), self.all.ran.len(), self.all.complete);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn marked(&self, round: u32) -> BTreeSet<u64> {
        self.all.marked.iter().filter(|p| p.round == round).map(|p| p.at.offset).collect()
    }
    /// In the order they ran.
    fn ran(&self, round: u32) -> Vec<u64> {
        self.all.ran.iter().filter(|r| r.round == round).map(|r| r.at.offset).collect()
    }
}

// ---- what it costs

/// Printed, because it depends on the machine.
#[test]
fn what_it_costs() {
    both(|f| {
        const CALLS: u32 = 1200;
        let time = |points: Vec<Breakpoint>| {
            let r = Run::new(f, &format!("calls {CALLS}"), [vec![Breakpoint::at(f.at("marker"))], points].concat());
            assert_eq!(hit(&r.first()), Some(1));
            number(&r, f, "micros") as f64 / CALLS as f64
        };
        let plain = time(vec![]);
        let hit = time(vec![Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(f.at("add")) }]) - plain;
        let tap = time(vec![always(log(f.at("add"), ""))]) - plain;
        let text = time(vec![always(log(f.at("add"), "{ecx}"))]) - plain;
        let r = from_marker(f, "slide", vec![Breakpoint::at(f.at("marker"))]);
        let mut m = Marks::default();
        r.session.send(Do::Learn(Learn { on: true, round: 1, starts: (0..1000).map(|i| f.plus("slide", i)).collect(), ..Default::default() }));
        m.until(&r, |b| b.complete == Some(1));
        r.next(Do::Continue);
        m.until(&r, |b| b.ran.len() == 1000);
        let mark = number(&r, f, "micros") as f64 / 1000.0;
        let r = Run::new(f, "calls 200", vec![Breakpoint::at(f.at("add"))]);
        r.first();
        let step = |n: u32| {
            let start = Instant::now();
            for _ in 0..n {
                r.next(Do::StepInto);
            }
            start.elapsed().as_micros() as f64 / n as f64
        };
        step(20);
        let few = step(200);
        let mut m = Marks::default();
        let start = Instant::now();
        let starts = (0..50_000).map(|i| f.plus("unused", i)).collect();
        r.session.send(Do::Learn(Learn { on: true, round: 1, starts, ..Default::default() }));
        m.until(&r, |b| b.complete == Some(1));
        let put = start.elapsed();
        assert_eq!(m.all.marked.len(), 50_000);
        let many = step(200);
        println!("{}: hit {hit:.0} us, call with its result {tap:.0} us, text {text:.0} us, mark {mark:.0} us, putting 50,000 of them {put:.1?}, step {few:.0} us, with 50,000 marks {many:.0} us", f.name);
        assert!(many < few * 2.0 + 200.0, "marks slow steps down: {few} us to {many} us");
    });
}

/// A function that is called two million times is logged now and then, and the program hardly notices.
#[test]
fn a_hot_function_stays_fast() {
    both(|f| {
        let start = |points: Vec<Breakpoint>| Run::new(f, "hot", [vec![Breakpoint::at(f.at("marker"))], points].concat());
        let time = |r: &Run| {
            let v = r.first();
            assert_eq!(hit(&v), Some(1), "{:?} {:#?}", v.status, r.log().last_chunk::<4>());
            number(r, f, "micros") as f64 / 1e6
        };
        let mut speeds = vec![];
        for _ in 0..3 {
            // At the same time, so that whatever else the machine does slows both of them down.
            let (plain, r) = (start(vec![]), start(vec![log(f.at("factor"), "")]));
            let (plain, slow) = (time(&plain), time(&r));
            let seen = calls(&r, f, "factor");
            let gaps = entries(&r).iter().filter(|e| e.at_least).count();
            println!("{}: {plain:.2} s, logged {slow:.2} s, {} calls told, {gaps} gaps", f.name, seen.len());
            assert!(seen.len() > 100 && gaps > 0, "{} calls, {gaps} gaps", seen.len());
            // Calls are left out, but no result of one that was told.
            assert!(seen.iter().all(|c| c.1.is_some()), "{} results are missing", seen.iter().filter(|c| c.1.is_none()).count());
            assert_eq!(remarks(&r).iter().filter(|t| t.contains("too often to log")).count(), 1, "{:?}", remarks(&r));
            speeds.push(plain / slow);
            if plain / slow >= 0.8 {
                break;
            }
        }
        assert!(speeds.iter().any(|s| *s >= 0.8), "the program keeps {speeds:.2?} of its speed");
    });
}

/// Thousands of places at once are no worse than one: the first visits to all of them are bounded too.
#[test]
fn many_hot_calls_stay_fast() {
    both(|f| {
        for places in [300u64, 3000, 10_000] {
            let start = |learned: bool| {
                let r = from_marker(f, &format!("sites {places} {}", 9_000_000 / places), vec![Breakpoint::at(f.at("marker"))]);
                if learned {
                    let base = u64::from_le_bytes(r.read(here(&r, f, "ready")));
                    r.set(learn((0..places).map(|i| Place::Address(base + i * 5)).collect()));
                }
                r.session.send(Do::Continue);
                r
            };
            let time = |r: &Run| {
                r.until("the second stop", |v| v.stop == 2);
                number(r, f, "micros") as f64 / 1e6
            };
            let mut speeds = vec![];
            for _ in 0..3 {
                let (plain, r) = (start(false), start(true));
                let (plain, slow) = (time(&plain), time(&r));
                let told = entries(&r).iter().filter(|e| matches!(e.what, What::Call { .. })).map(|e| e.at.offset).collect::<Vec<_>>();
                let heard = told.iter().collect::<BTreeSet<_>>().len();
                println!("{}: {places} places, {plain:.2} s, learned {slow:.2} s, {} calls told of {heard} places", f.name, told.len());
                assert!(heard > 200, "only {heard} places were heard");
                speeds.push(plain / slow);
                if plain / slow >= 0.8 {
                    break;
                }
            }
            assert!(speeds.iter().any(|s| *s >= 0.8), "with {places} places the program keeps {speeds:.2?} of its speed");
        }
    });
}

/// Debug registers that only log are left alone now and then as well, so that a step over a line that goes
/// round a million times comes to its end.
#[test]
fn hot_debug_registers_stay_fast() {
    both(|f| {
        let line = Breakpoint { trigger: Trigger::ExecuteHardware, ..log(f.plus("rounds", 10), "{eax}") };
        let r = from_marker(f, "rounds", vec![Breakpoint { once: true, ..Breakpoint::at(f.plus("rounds", 2)) }, line]);
        r.next(Do::Continue);
        let at = here(&r, f, "rounds");
        let start = Instant::now();
        let v = r.next(Do::StepWithin { ranges: vec![at + 2..at + 15], into: None });
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(at + 15)));
        println!("{}: a step over a million hits took {:?}", f.name, start.elapsed());
        assert!(logged(&r).len() > 100);
        assert_eq!(remarks(&r).iter().filter(|t| t.contains("too often to log")).count(), 1, "{:?}", remarks(&r));
        assert_eq!(r.finish(), 1);

        // One that watches data, beside one of the same kind that counts every hit.
        const WRITES: u64 = 1_500_000_000;
        let watch = Breakpoint { trigger: Trigger::Write(4), ..log(f.at("watched"), "") };
        let r = from_marker(f, &format!("writes {WRITES}"), vec![watch]);
        let start = Instant::now();
        assert_eq!(r.finish(), 1);
        let all: Vec<_> = entries(&r).into_iter().filter_map(|e| if let What::Access { old, new, .. } = e.what { Some((old, new, e.at_least)) } else { None }).collect();
        println!("{}: {} of {WRITES} writes told in {:?}", f.name, all.len(), start.elapsed());
        assert!(all.len() > 100, "{}", all.len());
        // What was there before is known again after a gap.
        let wrong: Vec<_> = all.iter().filter(|(old, new, gap)| !gap && *old != Some(new - 1)).collect();
        assert!(wrong.is_empty() && all.iter().any(|a| a.2), "{:?}", &wrong[..wrong.len().min(5)]);
        assert!(remarks(&r).iter().any(|t| t.contains("too often to log")));
        let r = from_marker(f, "writes 3000", vec![always(Breakpoint { trigger: Trigger::Write(4), ..log(f.at("watched"), "") })]);
        assert_eq!(r.finish(), 1);
        assert_eq!(r.session.view().breakpoints.last().unwrap().hits, 3000);
    });
}

/// "Log all of these" with thousands of places takes a moment and not many seconds.
#[test]
fn many_log_points_at_once() {
    both(|f| {
        const PLACES: u64 = 3000;
        let r = from_marker(f, &format!("sites {PLACES} 1"), vec![]);
        let base = u64::from_le_bytes(r.read(here(&r, f, "ready")));
        let start = Instant::now();
        for i in 0..PLACES {
            r.session.send(Do::AddBreakpoint(always(log(Place::Address(base + i * 5), "x"))));
        }
        // What comes behind them finds them all in place.
        r.session.send(Do::RemoveBreakpoint(3));
        r.session.send(Do::AddBreakpoint(Breakpoint::at(f.at("marker"))));
        r.session.send(Do::Continue);
        let v = r.until("the next stop", |v| v.stop == 2);
        println!("{}: {PLACES} log points and a hit of each took {:?}", f.name, start.elapsed());
        assert_eq!(v.breakpoints.len() as u64, PLACES);
        assert!(v.breakpoints.iter().all(|b| b.hits == 1 && b.error.is_empty() && b.address.is_some()));
        assert_eq!(v.breakpoints.iter().map(|b| b.id as u64).collect::<Vec<_>>(), [2].into_iter().chain(4..PLACES + 3).collect::<Vec<_>>());
        assert!(start.elapsed() < Duration::from_secs(6), "{:?}", start.elapsed());
        assert_eq!(r.finish(), 1);
    });
}

// ---- calls and what comes back

#[test]
fn a_recursive_function() {
    both(|f| {
        for tap in [false, true] {
            let r = loaded(f, "recurse");
            r.set(if tap { learn(vec![f.at("recurse")]) } else { Do::AddBreakpoint(log(f.at("recurse"), "")) });
            assert_eq!(r.finish(), 16);
            let all = calls(&r, f, "recurse");
            let results: Vec<_> = all.iter().map(|c| (c.0[0] as u32, c.1.map(|v| v as u32))).collect();
            assert_eq!(results, [(5, Some(16)), (4, Some(11)), (3, Some(7)), (2, Some(4)), (1, Some(2)), (0, Some(1))], "{}: {:#?}", f.name, r.log());
        }
    });
}

/// `longjmp` and exceptions leave functions that never return. The next call is matched all the same.
#[test]
fn calls_that_never_return() {
    both(|f| {
        let r = Run::new(f, "leaves", vec![log(f.at("leaves"), ""), log(f.at("middle"), "")]);
        assert_eq!(r.end(), 1);
        for (name, back) in [("leaves", 5), ("middle", 6)] {
            let all = calls(&r, f, name);
            assert_eq!(all.len(), 20, "{}", f.name);
            for (i, (args, result)) in all.iter().enumerate() {
                let left = i % 2 == 1;
                assert_eq!((args[0] as u32, *result), (if left { 3 } else { 0 }, (!left).then_some(back)), "{name} {i} in {}", f.name);
            }
        }
    });
}

#[test]
fn every_call_of_every_thread_counts() {
    both(|f| {
        for threads in [1, 8] {
            let r = Run::new(f, &format!("threads {threads}"), vec![always(log(f.at("add"), "")), always(log(f.at("add"), "{hits}"))]);
            assert_eq!(r.end(), 1, "{threads} threads in {}", f.name);
            assert_eq!(r.session.view().breakpoints[0].hits, 2400);
            let all = calls(&r, f, "add");
            assert_eq!(all.len(), 2400);
            let wrong: Vec<_> = all.iter().filter(|(a, v)| *v != Some(a[0] + 1)).collect();
            assert!(wrong.is_empty(), "{} of {threads} threads in {}: {:?}", wrong.len(), f.name, &wrong[..wrong.len().min(5)]);
            let numbers: BTreeSet<_> = logged(&r).into_iter().collect();
            assert_eq!(numbers.len(), 2400);
        }
    });
}

/// Learned calls are told where they are made, whoever they lead to.
#[test]
fn learned_calls() {
    both(|f| {
        let r = loaded(f, "caller");
        let rva = call_in(&r, f, "caller", "takes_off") - address(&r.session.view(), &Place::Module(f.name.clone(), 0));
        r.set(learn(vec![Place::Module(f.name.clone(), rva)]));
        assert_eq!(r.finish(), 19);
        let all = calls(&r, f, "takes_off");
        assert_eq!(all.len(), 1, "{:#?}", r.log());
        assert_eq!((all[0].0[..3].to_vec(), all[0].1), (vec![1, 2, 3], Some(6)));
    });
}

/// Texts show what a function was given and what comes of it.
#[test]
fn log_texts() {
    both(|f| {
        let first = if wide(f) { "rcx" } else { "[esp+4]" };
        let r = Run::new(f, "text", vec![log(f.at("text_length"), &format!("length of {{text({first})}}"))]);
        assert_eq!(r.end(), 13 + 100);
        // In whatever order the compiler has them.
        assert_eq!(BTreeSet::from_iter(logged(&r)), ["length of opened a file".to_string(), "length of wide".into()].into());
    });
}

/// Nobody has asked for anything where a call comes back to, so other code there stays as it is. A learned
/// call that is no call any more is not put back either, by a stop or after a rest.
#[test]
fn replaced_code_stays_as_it_is() {
    both(|f| {
        for (what, learned) in [("replaced 1", false), ("replaced 1", true), ("replaced 4000", true)] {
            let r = from_marker(f, what, if learned { vec![] } else { vec![log(f.at("add"), "")] });
            if learned {
                let base = u64::from_le_bytes(r.read(here(&r, f, "ready")));
                r.set(learn(vec![Place::Address(base + if wide(f) { 0x18 } else { 9 })]));
            }
            // Without a stop where the call has to rest, because that brings it back by itself.
            if what == "replaced 1" {
                r.set(Do::AddBreakpoint(Breakpoint::at(f.at("marker"))));
                assert!(hit(&r.next(Do::Continue)).is_some());
                if learned {
                    // Everything is looked through once more.
                    r.set(Do::AddBreakpoint(Breakpoint::at(f.at("caller"))));
                }
            }
            assert_eq!(r.finish(), 1, "{what} in {}, learned: {learned}", f.name);
            let all = calls(&r, f, "add");
            assert!(all.first().is_some_and(|c| c.1 == Some(11)), "{what} in {}: {all:?}", f.name);
        }
    });
}

/// The same where a whole library is gone that a call was to come back to.
#[test]
fn unloaded_code_is_forgotten() {
    both(|f| {
        // With other names it is another module.
        let guest = f.path.with_file_name("guest.dll");
        if !guest.exists() {
            let part = guest.with_extension(std::process::id().to_string());
            std::fs::copy(&f.path, &part).unwrap();
            std::fs::rename(&part, &guest).unwrap();
        }
        // `leaves` comes by the marker too, before it leaves.
        let r = Run::new(f, "gone", vec![log(f.at("leaves"), ""), Breakpoint::at(f.at("marker"))]);
        assert_eq!(hit(&r.first()), Some(2), "{:#?}", r.log());
        assert_eq!(hit(&r.next(Do::Continue)), Some(2), "{:#?}", r.log());
        // Everything is looked through once more.
        r.set(Do::AddBreakpoint(Breakpoint::at(f.at("caller"))));
        assert_eq!(r.finish(), 1, "{}: {:#?}", f.name, r.log());
        assert_eq!(calls(&r, f, "leaves").len(), 1);
    });
}

/// A step over an instruction that throws itself goes on with the exception that a row passes on.
#[test]
fn steps_over_what_throws() {
    both(|f| {
        let pass = Breakpoint { trigger: Trigger::Throw(0), then: Then::Pass, ..Breakpoint::at(Place::Anywhere) };
        for (at, throws) in [(0, 2), (8, 15)] {
            for line in [false, true] {
                let r = from_marker(f, &format!("faults {at}"), vec![Breakpoint::at(f.plus("faulty", throws)), pass.clone()]);
                let ip = r.next(Do::Continue).ip().unwrap();
                let v = r.next(if line { Do::StepWithin { ranges: vec![ip..ip + 2], into: None } } else { Do::StepOver });
                let there = v.ip().and_then(|ip| v.module_at(ip)).map(|m| m.name.clone());
                assert_eq!((&v.status, there.as_deref()), (&Status::Stopped(Reason::Step), Some("ntdll.dll")), "{at} in {}, by line: {line}", f.name);
                assert_eq!(r.finish(), 1);
            }
        }
    });
}

/// Where a function takes its return address off the stack there may be a text behind the call, which
/// has to stay as it is.
#[test]
fn texts_behind_a_call() {
    both(|f| {
        for what in ["inline 0", "inline 1"] {
            for at in [18, 0] {
                let r = from_marker(f, what, vec![]);
                let base = u64::from_le_bytes(r.read(here(&r, f, "ready"))) + 16;
                r.set(Do::AddBreakpoint(log(Place::Address(base + at), "")));
                assert_eq!(r.finish(), 1, "{what} in {}, logged at +{at}", f.name);
                let all: Vec<_> = entries(&r).into_iter().filter(|e| matches!(e.what, What::Call { .. } | What::Return { .. })).collect();
                assert!(all.len() == 1 && matches!(all[0].what, What::Call { .. }), "{all:?}");
            }
            // A step over it goes on where the program does.
            let r = from_marker(f, what, vec![]);
            let base = u64::from_le_bytes(r.read(here(&r, f, "ready"))) + 16;
            r.set(Do::AddBreakpoint(Breakpoint { once: true, ..Breakpoint::at(Place::Address(base)) }));
            r.next(Do::Continue);
            let v = r.next(Do::StepOver);
            assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Step), Some(base + 18)), "{what} in {}", f.name);
            assert_eq!(r.finish(), 1);
        }
    });
}

// ---- instructions that hexed carries out itself

/// The program compares what it gets with what the processor made of the same instructions.
#[test]
fn instructions_carried_out() {
    both(|f| {
        let firsts: Vec<&String> = f.exports.keys().filter(|n| n.starts_with("first_")).collect();
        let r = from_marker(f, "firsts", firsts.iter().map(|n| always(log(f.at(n), "here"))).collect());
        assert_eq!(r.finish(), 1, "{}", f.name);
        let v = r.session.view();
        for b in &v.breakpoints {
            assert_eq!(b.hits, 13, "{:?}", b.spec.place);
        }
        assert_eq!((firsts.len(), logged(&r).len()), (18, 18 * 13));
    });
}

/// A `push` where nothing is mapped yet makes the stack grow, and one that is watched is told.
#[test]
fn pushes_that_need_the_processor() {
    both(|f| {
        let r = Run::new(f, "deeper", vec![always(log(f.at("deeper"), "here"))]);
        assert_eq!(r.end(), 11, "{}", f.name);
        assert_eq!(logged(&r).len(), 6000);

        let r = Run::new(f, "deeper", vec![Breakpoint { once: true, ..Breakpoint::at(f.at("deeper")) }]);
        let v = r.first();
        let size = v.arch.ptr_size() as u64;
        // Where the second of these goes: two pushes and a return address further down.
        let slot = v.sp().unwrap() - 4 * size;
        r.set(Do::AddBreakpoint(always(log(f.at("deeper"), "here"))));
        let watch = r.set(Do::AddBreakpoint(Breakpoint { trigger: Trigger::Write(size as u8), ..Breakpoint::at(Place::Address(slot)) })).breakpoints.last().unwrap().id;
        let v = r.next(Do::Continue);
        assert_eq!((hit(&v), v.ip(), v.sp()), (Some(watch), Some(here(&r, f, "deeper") + 1), Some(slot)), "{:#?}", r.log());
        r.set(Do::RemoveBreakpoint(watch));
        assert_eq!(r.finish(), 11);
    });
}

// ---- another way

/// Every condition goes the other way, and the next branch on the same flags goes as it should.
#[test]
fn branches_are_flipped() {
    both(|f| {
        let r = from_marker(f, "branches", vec![]);
        let base = u64::from_le_bytes(r.read(here(&r, f, "ready")));
        for i in 0..16 {
            r.set(Do::AddBreakpoint(Breakpoint::at(Place::Address(base + i * 32 + 7))));
        }
        for i in 0..16 * 5 {
            let v = r.next(Do::Continue);
            let ip = v.ip().unwrap();
            assert!(hit(&v).is_some() && ip == base + i / 5 * 32 + 7, "{i} in {}: {:?}", f.name, v.status);
            let flags = v.register("eflags").or(v.register("rflags"));
            let v = r.set(Do::FlipBranch);
            assert_eq!(v.register("eflags").or(v.register("rflags")), flags);
            let Some(Entry { what: What::Branch { taken }, forced: true, .. }) = entries(&r).pop() else { panic!("{:#?}", r.log()) };
            assert_eq!(v.ip(), Some(ip + 2 + 3 * taken as u64));
        }
        // One of the two went the other way each time, and never both.
        assert_eq!(r.finish(), 80, "{}", f.name);

        let r = from_marker(f, "counters", vec![]);
        let base = u64::from_le_bytes(r.read(here(&r, f, "ready")));
        for i in 16..20 {
            r.set(Do::AddBreakpoint(Breakpoint::at(Place::Address(base + i * 32 + 2))));
        }
        for _ in 0..4 {
            assert!(hit(&r.next(Do::Continue)).is_some());
            r.set(Do::FlipBranch);
        }
        assert_eq!(r.finish(), 4556 % 251, "{}", f.name);

        // Where there is no branch, it says so.
        let r = from_marker(f, "calls 1", vec![]);
        let ip = r.session.view().ip();
        assert_eq!(r.set(Do::FlipBranch).ip(), ip);
        assert!(remarks(&r).last().unwrap().contains("no branch"));
    });
}

/// The stack is right behind a call that never happened, whoever cleans it up.
#[test]
fn calls_are_skipped() {
    both(|f| {
        // 32-bit code: `takes_off` is stdcall and `add` is cdecl.
        for pops in [None, (!wide(f)).then_some(12)] {
            let r = Run::new(f, "caller", vec![Breakpoint::at(f.at("caller"))]);
            r.first();
            let at = call_in(&r, f, "caller", "takes_off");
            assert_eq!(r.next(Do::RunTo(at)).ip(), Some(at));
            let v = r.set(Do::Skip { value: Some(100), pops });
            assert_eq!(v.ip(), Some(at + 5));
            let at = call_in(&r, f, "caller", "add");
            assert_eq!(r.next(Do::RunTo(at)).ip(), Some(at));
            let v = r.set(Do::Skip { value: Some(5), pops: None });
            assert_eq!(v.ip(), Some(at + 5));
            let told: Vec<_> = entries(&r).into_iter().filter(|e| e.forced).map(|e| matches!(e.what, What::Call { .. })).collect();
            assert_eq!(told, [true, false, true, false], "{:#?}", r.log());
            let all = calls(&r, f, "takes_off");
            assert_eq!((all.len(), &all[0].0[..3], all[0].1), (1, &[1, 2, 3][..], Some(100)));
            assert_eq!(r.finish(), 205, "{}", f.name);
        }
        // Anything else is only passed over.
        let r = Run::new(f, "caller", vec![Breakpoint::at(f.at("marker"))]);
        let v = r.first();
        let ip = v.ip().unwrap();
        let v = r.set(Do::Skip { value: None, pops: None });
        assert!(v.ip().unwrap() > ip && v.sp() == r.session.view().sp());
        r.set(Do::GoOn(ip));
        assert_eq!(r.finish(), 19);
    });
}

#[test]
fn it_goes_on_from_another_place() {
    both(|f| {
        let r = from_marker(f, "calls 3", vec![]);
        let v = r.session.view();
        let v2 = r.set(Do::GoOn(here(&r, f, "add")));
        assert_eq!((v2.ip(), v2.sp()), (Some(here(&r, f, "add")), v.sp()));
        // There is no code in data.
        let v3 = r.set(Do::GoOn(here(&r, f, "total")));
        assert_eq!(v3.ip(), v2.ip());
        assert!(remarks(&r).last().unwrap().contains("no code"), "{:?}", remarks(&r));
        r.set(Do::GoOn(v.ip().unwrap()));
        assert_eq!(r.finish(), 1);
    });
}

/// Out of Windows and back to the code that called it.
#[test]
fn it_runs_out_of_windows() {
    both(|f| {
        let r = Run::new(f, "callback", vec![Breakpoint::at(Place::Export("user32.dll".into(), "DispatchMessageA".into()))]);
        assert_eq!(hit(&r.first()), Some(1));
        for _ in 0..5 {
            r.next(Do::StepInto);
        }
        let v = r.next(Do::RunOut);
        assert_eq!((&v.status, v.module_at(v.ip().unwrap()).map(|m| m.name.clone())), (&Status::Stopped(Reason::Step), Some(f.name.clone())), "{:#?}", r.log());
        let v = r.set(Do::RunOut);
        assert!(v.stopped() && remarks(&r).last().unwrap().contains("your own code"));
        r.set(Do::RemoveBreakpoint(1));
        assert_eq!(r.finish(), 8);
    });
}

// ---- threads

/// A held thread stays where it is while the others run and step, until it is let go.
#[test]
fn a_thread_is_held() {
    both(|f| {
        let r = from_marker(f, "hold", vec![Breakpoint::at(f.at("marker"))]);
        let ticks = || {
            let b = r.read::<8>(here(&r, f, "ticks"));
            [0, 4].map(|i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()))
        };
        // Both may have to begin first.
        while ticks().contains(&0) {
            r.next(Do::Continue);
        }
        let held = number(&r, f, "owner");
        let v = r.set(Do::Hold(held, true));
        assert_eq!(v.threads.iter().filter(|t| t.held).map(|t| t.id).collect::<Vec<_>>(), [held]);
        let still = |r: &Run, step: Do| {
            let [a, b] = ticks();
            while ticks()[1] < b + 5 {
                assert!(r.next(step.clone()).stopped());
            }
            assert_eq!(ticks()[0], a, "{step:?} in {}", f.name);
        };
        still(&r, Do::Continue);
        still(&r, Do::StepOver);
        // Its own steps are refused rather than waited for.
        r.set(Do::SelectThread(held));
        let stop = r.session.view().stop;
        assert_eq!(r.set(Do::StepInto).stop, stop);
        assert!(remarks(&r).last().unwrap().contains("held"));
        r.set(Do::Hold(held, false));
        let [a, _] = ticks();
        while ticks()[0] == a {
            r.next(Do::Continue);
        }
        // The same while the program runs.
        r.set(Do::RemoveBreakpoint(2));
        r.session.send(Do::Continue);
        r.until("it runs", |v| v.status == Status::Running);
        r.session.send(Do::Hold(held, true));
        r.until("it is held", |v| v.threads.iter().any(|t| t.held));
        let [a, b] = ticks();
        std::thread::sleep(Duration::from_millis(60));
        let [a2, b2] = ticks();
        assert!(a2 == a && b2 > b, "{a} to {a2} and {b} to {b2}");
        r.session.send(Do::Hold(held, false));
        r.until("it is let go", |v| v.threads.iter().all(|t| !t.held));
        r.session.send(Do::Write(here(&r, f, "go_on"), vec![1]));
        assert_eq!(r.end(), 4);
    });
}

#[test]
fn a_pause_tells_who_waits_for_whom() {
    both(|f| {
        let r = Run::new(f, "waits", vec![]);
        r.wait_for_flag(f, "ready");
        let v = r.next(Do::Pause);
        let [owner, waiter, locked] = ["owner", "waiter", "locked"].map(|n| number(&r, f, n));
        let waits = |id| v.threads.iter().find(|t| t.id == id).unwrap().waits;
        // The first has a mutex and a lock, and the main thread waits for the second to end.
        assert_eq!([waiter, locked, owner, v.threads[0].id].map(waits), [Some(owner), Some(owner), None, Some(waiter)], "{:?}", v.threads);
        r.set(Do::Write(here(&r, f, "go_on"), vec![1]));
        assert_eq!(r.finish(), 6);
    });
}

// ---- events

#[test]
fn events_have_rows() {
    both(|f| {
        const OWN: u32 = 0xE000_1234;
        const CPP: u32 = 0xE06D_7363;
        const INT3: u32 = 0x8000_0003;
        // What programs hardly ever throw stops without them.
        let r = Run::new(f, "throws", vec![]);
        assert!(matches!(&r.first().status, Status::Stopped(Reason::Exception { code: OWN, .. })));
        assert_eq!(r.next(Do::ContinueWithException).status, Status::Stopped(Reason::Trap));
        assert_eq!(r.next(Do::ContinueWithException).status, Status::Exited(16));

        let stop = |t, filter| row(t, filter, Then::Stop);
        let points = vec![
            row(Trigger::Throw(0), "", Then::Pass),
            stop(Trigger::Throw(OWN), ""),
            row(Trigger::Throw(INT3), "", Then::Log),
            Breakpoint { log: "it said {said}".into(), ..row(Trigger::Say, "another", Then::Log) },
            stop(Trigger::Load, "version.dll"),
            // Windows begins some of its own.
            stop(Trigger::Thread, &f.name),
        ];
        let r = Run::new(f, "throws", points);
        let v = r.first();
        assert!(matches!(&v.status, Status::Stopped(Reason::Exception { code: OWN, first_chance: true, .. })), "{:?}", v.status);
        // The one that only a row stopped for goes to the program all the same.
        let v = r.next(Do::ContinueWithException);
        assert_eq!(hit(&v), Some(5), "{:?} {:#?}", v.status, r.log());
        let v = r.next(Do::Continue);
        assert_eq!(hit(&v), Some(6), "{:?}", v.status);
        assert_eq!(r.finish(), 16);
        let v = r.session.view();
        assert_eq!(v.breakpoints.iter().map(|b| b.hits).collect::<Vec<_>>(), [4, 1, 1, 1, 1, 1]);
        let all = entries(&r);
        assert!(!all.iter().any(|e| matches!(e.what, What::Threw { code: CPP, .. })), "{:#?}", r.log());
        assert_eq!(logged(&r), ["it said another text"]);
        let said = |t: &str| all.iter().any(|e| e.what == What::Said(t.into()));
        assert!(said("the first text") && said("another text"));
        assert!(all.iter().any(|e| matches!(e.what, What::Thread { began: true, .. })) && all.iter().any(|e| matches!(e.what, What::Thread { began: false, .. })));

        // C++ exceptions stop when asked for, and the program still gets them when it goes on.
        let r = Run::new(f, "throws", vec![stop(Trigger::Throw(CPP), "")]);
        assert!(matches!(&r.first().status, Status::Stopped(Reason::Exception { code: CPP, .. })));
        for _ in 0..3 {
            let v = r.next(Do::Continue);
            assert!(matches!(&v.status, Status::Stopped(Reason::Exception { code: CPP, .. })), "{:?}", v.status);
        }
        assert!(matches!(&r.next(Do::Continue).status, Status::Stopped(Reason::Exception { code: OWN, .. })));
        assert_eq!(r.next(Do::ContinueWithException).status, Status::Stopped(Reason::Trap));
        assert_eq!(r.next(Do::ContinueWithException).status, Status::Exited(16));

        // One that is loaded before the program begins is found by its name.
        let r = Run::new(f, "calls 1", vec![stop(Trigger::Load, "kernelbase")]);
        let v = r.first();
        assert!(hit(&v) == Some(1) && v.modules.iter().any(|m| m.name.eq_ignore_ascii_case("kernelbase.dll")));
        assert_eq!(r.finish(), 1);
        // Without one it waits until everything is there that the program begins with.
        let r = Run::new(f, "throws", vec![stop(Trigger::Load, "")]);
        let v = r.first();
        assert!(v.modules.iter().any(|m| m.name.eq_ignore_ascii_case("advapi32.dll")), "{:?} {:#?}", v.status, r.log());
    });
}

/// A watchpoint that logs says who wrote what.
#[test]
fn a_watch_names_the_writer() {
    both(|f| {
        let watch = Breakpoint { then: Then::Log, trigger: Trigger::Write(4), ..Breakpoint::at(f.at("watched")) };
        let r = Run::new(f, "watch", vec![watch]);
        assert_eq!(r.end(), 0x55);
        let from = f.exports["write_watched"];
        let told: Vec<_> = entries(&r).into_iter().filter_map(|e| if let What::Access { write: true, old, new, writer, .. } = e.what { Some((e.at.offset, old, new, writer)) } else { None }).collect();
        assert_eq!(told.len(), 5, "{:#?}", r.log());
        for (i, (at, old, new, writer)) in told.into_iter().enumerate() {
            assert!((from..from + 16).contains(&at), "{at:X}");
            assert_eq!((old, new), (Some(i as u64 * 0x11), (i as u64 + 1) * 0x11));
            assert!(writer == Writer::Known || !wide(f) && writer == Writer::JustBefore, "{writer:?}");
        }
    });
}

#[test]
fn handles_have_names() {
    both(|f| {
        let r = from_marker(f, "handles", vec![]);
        let v = r.session.view();
        let size = v.arch.ptr_size();
        let table = u64::from_le_bytes(r.read(here(&r, f, "ready")));
        let mut b = vec![0; 9 * size];
        assert_eq!(r.session.memory().read(table, &mut b), b.len());
        let name = |i: usize| {
            let mut v = [0; 8];
            v[..size].copy_from_slice(&b[i * size..][..size]);
            // On a busy machine the answer may be there only when somebody asks again.
            for _ in 0..200 {
                let start = Instant::now();
                if let Some(name) = r.session.handle(u64::from_le_bytes(v)) {
                    return name;
                }
                assert!(start.elapsed() < Duration::from_secs(1), "it took {:?}", start.elapsed());
                std::thread::sleep(Duration::from_millis(5));
            }
            String::new()
        };
        assert!(name(0).ends_with(&f.name), "{}", name(0));
        assert_eq!(name(1), "event hexed-test-event");
        assert_eq!(name(2), "event");
        assert!(name(3).to_lowercase().starts_with(r"hklm\software"), "{}", name(3));
        assert_eq!([name(4), name(5)], ["pipe", "pipe"]);
        assert_eq!(name(6), format!("process {}", v.pid));
        assert_eq!(name(7), format!("thread {}", v.thread));
        assert_eq!(name(8), "mutex hexed-test-mutex");
        assert_eq!([0, 0x7FF0, u32::MAX as u64, u64::MAX].map(|h| r.session.handle(h)), [None, None, None, None]);
        assert_eq!(r.finish(), 5);
        assert_eq!(r.session.handle(4), None);
    });
}

// ---- learning what runs

#[test]
fn it_learns_what_runs() {
    both(|f| {
        let r = Run::new(f, "calls 3", vec![Breakpoint { once: true, ..Breakpoint::at(f.at("add")) }]);
        r.first();
        let names = ["add", "marker", "text_length", "recurse"];
        let [add, marker, text, recurse] = names.map(|n| f.exports[n]);
        let ask = |round, blocks| Do::Learn(Learn { on: true, round, starts: names.map(|n| f.at(n)).to_vec(), blocks, calls: vec![] });
        let mut m = Marks::default();
        r.set(ask(1, vec![]));
        m.until(&r, |b| b.complete == Some(1));
        // The thread stands at the start of `add`, which counts as running it.
        assert_eq!((m.marked(1), m.ran(1)), ([add, marker, text, recurse].into(), vec![add]), "{}", f.name);
        // Nothing of it is to be seen.
        assert_ne!(r.read::<1>(here(&r, f, "recurse")), [0xCC]);
        r.set(Do::AddBreakpoint(Breakpoint::at(f.at("marker"))));
        assert_eq!(hit(&r.next(Do::Continue)), Some(2));
        m.take(&r);
        assert_eq!(m.ran(1), [add, marker]);
        // A new round begins with what is running.
        r.set(ask(2, vec![]));
        m.until(&r, |b| b.complete == Some(2));
        assert_eq!(m.ran(2), [marker]);
        assert_eq!(m.marked(2), [add, marker, text, recurse].into());
        assert_eq!(r.finish(), 1);

        // Blocks are looked at once their function has run, and only then.
        let r = Run::new(f, "branches", vec![Breakpoint::at(f.at("marker"))]);
        r.first();
        let base = u64::from_le_bytes(r.read(here(&r, f, "ready")));
        let starts: Vec<Place> = [0, 1].map(|i| Place::Address(base + i * 32)).to_vec();
        // `jo` and `jno`, and behind each a block that runs only if it is not taken.
        let blocks = starts.iter().map(|p| (p.clone(), vec![7, 9, 12, 14, 17])).collect();
        let mut m = Marks::default();
        r.set(Do::Learn(Learn { on: true, round: 1, starts, blocks, calls: vec![] }));
        m.until(&r, |b| b.complete == Some(1));
        assert_eq!(m.marked(1), [base, base + 32].into());
        assert_eq!(r.finish(), 0);
        m.take(&r);
        let ran: BTreeSet<u64> = m.ran(1).into_iter().collect();
        assert_eq!(ran, [0, 7, 9, 12, 14, 17].into_iter().flat_map(|o| [base + o, base + 32 + o]).collect());
        assert_eq!(m.ran(1).len(), 12);
        let order: Vec<u32> = m.all.ran.iter().map(|r| r.order).collect();
        assert!(order.is_sorted_by(|a, b| a < b), "{order:?}");
    });
}

/// Marks come while the program runs, in code that comes later, and never where it has changed.
#[test]
fn marks_come_later() {
    both(|f| {
        let r = Run::new(f, "stay", vec![]);
        r.until("it runs", |v| v.status == Status::Running && !v.modules.is_empty());
        let patched = here(&r, f, "text_length");
        r.session.send(Do::Write(patched, vec![0x90]));
        let mut m = Marks::default();
        let all = ["add", "recurse", "marker", "text_length", "caller"];
        r.session.send(Do::Learn(Learn { on: true, round: 7, starts: all.map(|n| f.at(n)).to_vec(), ..Default::default() }));
        m.until(&r, |b| b.complete == Some(7) && b.ran.len() >= 3);
        assert_eq!(m.marked(7), ["add", "recurse", "marker", "caller"].map(|n| f.exports[n]).into());
        assert_eq!(m.ran(7).into_iter().collect::<BTreeSet<_>>(), ["add", "recurse", "marker"].map(|n| f.exports[n]).into());
        // Everything goes when learning ends.
        r.session.send(Do::Learn(Learn::default()));
        r.session.send(Do::Write(here(&r, f, "go_on"), vec![1]));
        assert_eq!(r.end(), 1);

        let name = "GetFileVersionInfoSizeW".to_string();
        let r = Run::new(f, "throws", vec![row(Trigger::Throw(0), "", Then::Pass), row(Trigger::Throw(0x8000_0003), "", Then::Log), row(Trigger::Load, "version.dll", Then::Stop)]);
        let v = r.first();
        assert_eq!(hit(&v), Some(3), "{:?}", v.status);
        let mut m = Marks::default();
        r.set(Do::Learn(Learn { on: true, round: 1, starts: vec![Place::Export("version.dll".into(), name)], ..Default::default() }));
        m.until(&r, |b| b.complete == Some(1));
        assert_eq!(m.marked(1).len(), 1);
        assert_eq!(r.finish(), 16);
        m.take(&r);
        assert!(m.ran(1).is_empty());
    });
}

// ---- a processor that checks where calls return to

/// The same program built for shadow stacks, where a call that hexed only pretends would be its end.
#[test]
fn shadow_stacks() {
    let f = &*WIDE;
    let dir = f.path.parent().unwrap().join("guarded");
    let path = dir.join(&f.name);
    if !path.exists() {
        std::fs::create_dir_all(&dir).unwrap();
        let mut cl = cc::windows_registry::find("x86_64-pc-windows-msvc", "cl.exe").expect("the x64 compiler");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/logs.cpp");
        cl.current_dir(&dir).args(["/nologo", "/O2", "/Ob1", "/GS-", "/EHsc", "/MT", "/std:c++17"]).arg(source);
        let out = cl.arg(format!("/Fe:{}", f.name)).args(["/link", "/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL:NO", "/OPT:NOICF", "/CETCOMPAT"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    }
    let f = &Fixture { name: f.name.clone(), exports: exports(&path), path };
    let r = Run::new(f, "caller", vec![Breakpoint::at(f.at("caller"))]);
    let v = r.first();
    let on = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{GetProcessMitigationPolicy, ProcessUserShadowStackPolicy};
        let (h, mut policy) = (open_to_ask(v.pid), 0u32);
        assert!(unsafe { GetProcessMitigationPolicy(h.as_raw_handle(), ProcessUserShadowStackPolicy, &raw mut policy as _, 4) } != 0);
        policy & 1 != 0
    };
    println!("shadow stacks are {}", if on { "on" } else { "NOT on here, so this tests nothing new" });
    // Into another function it does not go, but on within the same.
    let ip = v.ip();
    let moved = r.set(Do::GoOn(here(&r, f, "add"))).ip() != ip;
    assert_eq!(moved, !on, "{:?}", remarks(&r));
    r.set(Do::GoOn(ip.unwrap()));
    let at = call_in(&r, f, "caller", "takes_off");
    r.next(Do::RunTo(at));
    r.set(Do::Skip { value: Some(100), pops: None });
    r.set(Do::GoOn(at));
    assert_eq!(r.finish(), 19);
    // Logged where they are made, which is where hexed could pretend them.
    let r = loaded(f, "caller");
    let call = at - address(&v, &Place::Module(f.name.clone(), 0));
    r.set(Do::AddBreakpoint(log(Place::Module(f.name.clone(), call), "")));
    assert_eq!(r.finish(), 19);
    assert_eq!(calls(&r, f, "takes_off").first().map(|c| c.1), Some(Some(6)), "{:#?}", r.log());
    for (what, code) in [("leaves", 1), ("threads 8", 1), ("recurse", 16), ("firsts", 1)] {
        let points = ["leaves", "middle", "add", "recurse", "first_call"].map(|n| always(log(f.at(n), ""))).to_vec();
        let r = Run::new(f, what, points);
        r.until("the end", |v| !v.alive() || v.stopped());
        assert_eq!(r.session.view().status, Status::Exited(code), "{what}");
    }
}

/// With the right to ask for policies, which `open` leaves out.
fn open_to_ask(pid: u32) -> std::os::windows::io::OwnedHandle {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid);
        assert!(!h.is_null());
        std::os::windows::io::OwnedHandle::from_raw_handle(h)
    }
}

// ---- letting go

/// Whatever of this is under way, the program is let go as it was.
#[test]
fn let_go_in_the_middle() {
    both(|f| {
        for round in 0..6 {
            let child = undebugged(f, "stay");
            let r = Run::attach(child.0.id(), vec![always(log(f.at("add"), "{hits}")), log(f.at("recurse"), "")]);
            r.first();
            let starts = (0..2000).map(|i| f.plus("unused", i)).chain(["add", "recurse", "marker"].map(|n| f.at(n))).collect();
            r.session.send(Do::Learn(Learn { on: true, round: 1, starts, calls: vec![f.at("marker")], ..Default::default() }));
            r.session.send(Do::Continue);
            r.until("some calls", |v| v.breakpoints[0].hits > 20 * (round + 1));
            if round % 2 == 1 {
                let id = r.session.view().threads[0].id;
                r.session.send(Do::Hold(id, true));
                r.until("held", |v| v.threads.iter().any(|t| t.held));
            }
            if round % 3 == 2 {
                r.next(Do::Pause);
            }
            let at = [("add", 1), ("recurse", 1), ("marker", 1), ("go_on", 1)].map(|(n, _)| here(&r, f, n));
            r.session.send(Do::Detach);
            assert_eq!(r.until("detached", |v| !v.alive()).status, Status::Detached);
            drop(r);
            // Another debugger finds nothing of it.
            let r = Run::attach(child.0.id(), vec![]);
            r.first();
            for at in &at[..3] {
                assert_ne!(r.read::<1>(*at), [0xCC], "{at:X} in {}", f.name);
            }
            r.set(Do::Write(at[3], vec![1]));
            assert_eq!(r.finish(), 1, "round {round} in {}", f.name);
        }
    });
}
