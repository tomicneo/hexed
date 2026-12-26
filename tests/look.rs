//! Looking at real programs without debugging them.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod window;
use common::*;
use hexed::{
    core::buffer::Buffer,
    dbg::{Breakpoint, Command as Do, RegionKind, Session, Status, View, What},
    re::image::Arch,
    ui::{App, classes::Act, commands::Cmd, doc::Action},
};
use window::H;
use std::{cell::RefCell, sync::{Arc, LazyLock}, time::{Duration, Instant}};

static PROGRAMS: LazyLock<[Option<Fixture>; 2]> = LazyLock::new(|| [64, 32].map(|bits| build("look", bits)));

/// Run a check on both kinds of program.
fn each(check: impl Fn(&Fixture, usize)) {
    for (f, ptr) in PROGRAMS.iter().zip([8, 4]) {
        match f {
            Some(f) => check(f, ptr),
            None => eprintln!("NOT TESTED: programs with pointers of {ptr} bytes, because there is no compiler for them"),
        }
    }
}

struct Look(Session);

impl Look {
    fn at(pid: u32) -> Self {
        Self(Session::look(pid, || {}))
    }
    #[track_caller]
    fn until(&self, what: &str, done: impl Fn(&View) -> bool) -> Arc<View> {
        let start = Instant::now();
        loop {
            let v = self.0.view();
            if done(&v) {
                return v;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "never happened: {what}\n{:?}, {} modules, {} threads, {} regions", v.status, v.modules.len(), v.threads.len(), v.regions.len());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[track_caller]
    fn running(&self) -> Arc<View> {
        self.until("it is looked at", |v| v.status != Status::Starting && !(v.status == Status::Running && v.modules.is_empty()))
    }
    #[track_caller]
    fn number(&self, va: u64) -> i32 {
        let mut b = [0; 4];
        assert_eq!(self.0.memory().read(va, &mut b), 4, "reading {va:X}");
        i32::from_le_bytes(b)
    }
    fn write(&self, va: u64, n: i32) {
        self.0.send(Do::Write(va, n.to_le_bytes().to_vec()));
    }
    /// Everything hexed has said since the last call.
    fn remarks(&self) -> Vec<String> {
        self.0.take().entries.into_iter().filter_map(|e| if let What::Remark(t) = e.what { Some(t) } else { None }).collect()
    }
}

#[test]
fn a_program_is_looked_at_while_it_runs() {
    each(|f, ptr| {
        let mut child = undebugged(f, "");
        let l = Look::at(child.0.id());
        let v = l.running();
        assert_eq!((&v.status, v.looks, v.readonly, v.pid, v.stop), (&Status::Running, true, false, child.0.id(), 0));
        assert_eq!((&v.program, v.arch), (&f.path, if ptr == 8 { Arch::X64 } else { Arch::X86 }));
        assert!(v.alive() && !v.stopped() && v.registers.is_empty() && v.frames.is_empty() && v.breakpoints.is_empty());

        // Modules, with the paths of their own kind.
        let main = v.main().unwrap();
        assert_eq!((&main.name, &main.path, main.base, main.build.is_some()), (&f.name, &f.path, v.modules[0].base, true));
        let folder = if ptr == 8 { "System32" } else { "SysWOW64" };
        let kernel = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case("kernel32.dll")).expect("kernel32");
        assert!(kernel.path.to_string_lossy().to_lowercase().contains(&folder.to_lowercase()), "{:?}", kernel.path);
        assert_eq!(v.modules.iter().any(|m| m.name.ends_with(" (64-bit)")), ptr == 4);
        assert!(v.modules.iter().all(|m| m.size >= 0x1000 && m.path.is_file()), "{:#?}", v.modules);
        let mut bases: Vec<u64> = v.modules.iter().map(|m| m.base).collect();
        bases.sort_unstable();
        assert!(bases.windows(2).all(|w| w[0] < w[1]), "one of them is there twice");

        // Threads and regions.
        let asleep = v.threads.iter().find(|t| t.name == "asleep").expect("a thread with a name");
        assert!(asleep.suspended && asleep.teb != 0 && v.module_at(asleep.ip).is_some_and(|m| m.base == main.base), "{asleep:X?}");
        assert!(v.threads.iter().any(|t| t.id == v.thread && !t.suspended));
        assert!(v.regions.windows(2).all(|w| w[0].range.end <= w[1].range.start));
        for kind in [RegionKind::Image, RegionKind::Stack, RegionKind::Heap, RegionKind::Private] {
            assert!(v.regions.iter().any(|r| r.kind == kind), "no {kind:?}");
        }

        // Values move, and one is written.
        let at = |name: &str| address(&v, &f.at(name));
        let beats = l.number(at("beats"));
        l.until("it goes on", |_| l.number(at("beats")) > beats + 20);
        let before = l.0.view().revision;
        l.write(at("question"), 21);
        l.until("it got the number", |v| l.number(at("answer")) == 42 && v.revision > before);
        assert_eq!(l.remarks(), Vec::<String>::new());

        // Where the program cannot write, hexed does not either, and half of it is not written.
        let mut block = [0; 8];
        assert_eq!(l.0.memory().read(at("block"), &mut block[..ptr]), ptr);
        let edge = u64::from_le_bytes(block) + 0x1000;
        l.write(at("fixed"), 5);
        l.write(edge - 2, 5);
        l.0.send(Do::Write(u64::MAX - 1, vec![0; 8]));
        let said = RefCell::new(vec![]);
        l.until("all three are refused", |_| {
            said.borrow_mut().append(&mut l.remarks());
            said.borrow().len() >= 3
        });
        assert_eq!(said.into_inner(), [at("fixed"), edge, u64::MAX - 1].map(|a| format!("The memory at {a:X} cannot be written")));
        assert_eq!((l.number(at("fixed")), l.number(edge - 2)), (11, 0x4141_4141));

        // A library comes and goes.
        let version = |v: &View| v.modules.iter().any(|m| m.name.eq_ignore_ascii_case("version.dll"));
        assert!(!version(&v));
        l.write(at("load"), 1);
        l.until("the library", version);
        l.write(at("load"), 0);
        l.until("it is gone", |v| !version(v));

        // Whatever needs a debugger does nothing.
        let marker = at("marker");
        let mut code = [[0u8; 16]; 2];
        l.0.memory().read(marker, &mut code[0]);
        for c in [Do::AddBreakpoint(Breakpoint::at(f.at("marker"))), Do::Pause, Do::StepInto, Do::Hold(v.thread, true), Do::Stop, Do::Continue] {
            l.0.send(c);
        }
        let beats = l.number(at("beats"));
        l.until("it still goes on", |_| l.number(at("beats")) > beats + 150);
        l.0.memory().read(marker, &mut code[1]);
        let now = l.0.view();
        assert_eq!((&now.status, now.breakpoints.len(), now.stop, code[0]), (&Status::Running, 0, 0, code[1]));

        // Let go of it: it runs on, and nothing is read any more.
        assert_eq!((l.number(at("noticed")), l.0.recording().is_none()), (0, true));
        let memory = l.0.memory();
        l.0.send(Do::Detach);
        let v = l.until("it is let go", |v| !v.alive());
        assert_eq!((&v.status, v.modules.len(), v.threads.len(), v.regions.len()), (&Status::Detached, 0, 0, 0));
        assert_eq!(memory.read(marker, &mut [0; 4]), 0);
        drop(l);

        // Closing hexed is the same.
        let l = Look::at(child.0.id());
        let v = l.running();
        assert_eq!(l.0.end().status, Status::Detached);
        assert!(child.0.try_wait().unwrap().is_none());

        // Its end is seen, with what it says.
        let l = Look::at(child.0.id());
        l.running();
        l.write(address(&v, &f.at("go_on")), 1);
        let v = l.until("its end", |v| !v.alive());
        assert_eq!((&v.status, v.modules.len()), (&Status::Exited(8), 0));
        assert_eq!(child.0.wait().unwrap().code(), Some(8));
        assert_eq!(l.0.memory().read(marker, &mut [0; 4]), 0);
    });
}

/// It has the threads it had, no debugger, and hexed says nothing as long as nothing changes.
#[test]
fn nobody_notices_and_nothing_is_told_twice() {
    each(|f, _| {
        let child = undebugged(f, "");
        let l = Look::at(child.0.id());
        let v = l.running();
        let at = |name: &str| address(&v, &f.at(name));
        // From before hexed opened it, which is when something could have been put into it.
        let begun = l.number(at("begun_alone"));
        assert!(begun >= 0);
        // Windows has threads of its own in every program, which it may end at any time.
        let quiet = (0..6).any(|_| {
            let before = l.0.view();
            std::thread::sleep(Duration::from_millis(2500));
            let now = l.0.view();
            assert!(now.modules.len() == before.modules.len() && now.status == Status::Running);
            now.revision == before.revision
        });
        assert!(quiet, "there was something new all the time");
        assert_eq!((l.number(at("begun")), l.number(at("noticed"))), (begun, 0));
        assert!(l.0.take().is_empty());
    });
}

/// Programs that are packed wipe their own header, and looking always comes after that.
#[test]
fn a_program_without_a_header_keeps_its_places() {
    each(|f, _| {
        let size = goblin::pe::PE::parse(&std::fs::read(&f.path).unwrap()).unwrap().header.optional_header.unwrap().windows_fields.size_of_image as u64;
        let child = undebugged(f, "headless");
        let l = Look::at(child.0.id());
        let v = l.running();
        let main = v.main().unwrap();
        assert_eq!((&main.name, &main.path, main.size), (&f.name, &f.path, size));
        assert_eq!(l.number(main.base), 0, "the header is still there");
        for name in ["marker", "beats"] {
            let va = main.base + f.exports[name];
            assert_eq!((v.module_at(va).map(|m| m.base), v.place(va)), (Some(main.base), f.at(name)));
        }
    });
}

/// Windows decides, and hexed says what it has decided.
#[test]
fn what_windows_refuses_is_said() {
    let refused = |pid: u32| match &Look::at(pid).until("an answer", |v| !v.alive()).status {
        Status::Failed(text) => text.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(std::process::id()), "hexed cannot look at itself");
    // No program has such a number.
    assert_eq!(refused(u32::MAX - 3), "This program is not running any more");
    each(|f, _| {
        let child = undebugged(f, "unwritable");
        let l = Look::at(child.0.id());
        let v = l.running();
        assert_eq!((&v.status, v.looks, v.readonly), (&Status::Running, true, true));
        let question = address(&v, &f.at("question"));
        l.write(question, 21);
        let said = RefCell::new(vec![]);
        l.until("it is refused", |_| {
            said.borrow_mut().append(&mut l.remarks());
            !said.borrow().is_empty()
        });
        assert_eq!((said.into_inner(), l.number(question)), (vec!["Windows does not let hexed write to this program".to_string()], 0));

        let mut child = undebugged(f, "unreadable");
        assert_eq!(refused(child.0.id()), "Windows does not let hexed read this program. It may need administrator rights");
        assert!(child.0.try_wait().unwrap().is_none());

        let mut child = undebugged(f, "");
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        // It is over, although our handle keeps its number.
        assert_eq!(refused(child.0.id()), "This program is not running any more");
    });
}

/// The whole window: a program is looked at, debugged from there, let go and looked at again. Whatever is open
/// stays, and so do the breakpoints of the project.
#[test]
fn from_looking_to_debugging_nothing_is_lost() {
    each(|f, ptr| {
        let mut child = undebugged(f, "");
        let pid = child.0.id();
        let mut h = window::blank([1100.0, 860.0]);
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        window::settle(&mut h, 10);
        let point = Breakpoint { condition: "1 == 1".into(), ..Breakpoint::at(f.at("marker")) };
        h.state_mut().debug.breakpoints = vec![point.clone()];
        let ctx = h.ctx.clone();
        let act = |h: &mut H, a: Action| h.state_mut().act(&ctx, a);
        #[track_caller]
        fn until(h: &mut H, what: &str, done: impl Fn(&App) -> bool) {
            let start = Instant::now();
            while !done(h.state()) || h.state().busy() {
                assert!(start.elapsed() < Duration::from_secs(20), "never happened: {what}\n{:?} {:?}", h.state().debug.view().map(|v| v.status.clone()), h.state().messages());
                std::thread::sleep(Duration::from_millis(5));
                h.step();
            }
        }
        let alone = |app: &App| app.debug.looks() && app.debug.memory_doc.is_some();
        act(&mut h, Action::LookAt(pid));
        until(&mut h, "it is looked at", alone);
        let v = h.state().debug.view().unwrap();
        let at = |name: &str| address(&v, &f.at(name));
        let number = |h: &H, name: &str| {
            let mut b = [0; 4];
            assert_eq!(h.state().debug.memory().unwrap().read(at(name), &mut b), 4);
            i32::from_le_bytes(b)
        };
        let marker = |h: &H| {
            let mut b = [0; 16];
            h.state().debug.memory().unwrap().read(at("marker"), &mut b);
            b
        };
        let untouched = marker(&h);

        // A class, an object of it, and a place in its memory. All three are the user's.
        act(&mut h, Action::Class(Act::Append { doc: None, text: "struct Counts {\n    long beats;\n    long question;\n};".into() }));
        act(&mut h, Action::Class(Act::Open { at: format!("{:X}", at("beats")), ty: "Counts".into() }));
        act(&mut h, Action::GotoAddress(at("beats")));
        until(&mut h, "the types are known", |_| true);
        let open = |h: &H| {
            let a = h.state();
            let d = a.docs.iter().find(|d| Some(d.id) == a.debug.memory_doc).expect("its memory");
            let file = &a.docs[0].project;
            (d.id, d.va(d.view.cursor), a.active, file.source.clone(), file.objects.clone(), d.know.types.get("Counts").is_some())
        };
        let before = open(&h);
        assert!(before.1 == Some(at("beats")) && before.3.contains("Counts") && !before.4.is_empty() && before.5, "{before:?}");
        // What is typed goes into it, and it answers.
        let i = h.state().active;
        let d = &mut h.state_mut().docs[i];
        let to = d.live.as_ref().unwrap().layout.offset(at("question")).unwrap();
        d.buffer.replace(to, 1, &[21], false);
        let start = Instant::now();
        while number(&h, "answer") != 42 {
            assert!(start.elapsed() < Duration::from_secs(20), "it never got the number: {:?}", h.state().messages());
            std::thread::sleep(Duration::from_millis(5));
            h.step();
        }
        act(&mut h, Action::Debug(Do::AddBreakpoint(Breakpoint::at(f.at("marker")))));
        h.step();
        assert_eq!((marker(&h), number(&h, "noticed"), &h.state().debug.breakpoints[..]), (untouched, 0, &[point.clone()][..]));

        // Now it is debugged. It comes to a stop, and has the breakpoints that waited.
        act(&mut h, Action::Attach(pid));
        assert!(h.state().debug.looks(), "it is looked at until the debugger is there");
        until(&mut h, "it is debugged", |a| a.debug.view().is_some_and(|v| v.stopped() && !v.looks));
        for _ in 0..10 {
            h.step();
        }
        assert_eq!(open(&h), before, "with pointers of {ptr} bytes");
        let v = h.state().debug.view().unwrap();
        let there: Vec<_> = v.breakpoints.iter().filter(|b| !b.spec.quiet).map(|b| (b.spec.place.clone(), b.spec.condition.clone(), b.address)).collect();
        assert_eq!(there, [(f.at("marker"), "1 == 1".to_string(), Some(at("marker")))]);
        assert!(number(&h, "beats") > 0, "its memory is read through the debugger");
        h.state_mut().run(&ctx, Cmd::DebugDetach);
        until(&mut h, "it is let go", |a| a.debug.view().is_none_or(|v| !v.alive()));
        assert!(child.0.try_wait().unwrap().is_none());

        // Looked at again, and hexed is closed: it runs on, with the code it had.
        act(&mut h, Action::LookAt(pid));
        until(&mut h, "it is looked at again", alone);
        assert_eq!(marker(&h), untouched);
        let same: Vec<_> = h.state().debug.breakpoints.iter().map(|b| (&b.place, &b.condition)).collect();
        assert_eq!(same, [(&point.place, &point.condition)]);
        drop(h);
        std::thread::sleep(Duration::from_millis(50));
        assert!(child.0.try_wait().unwrap().is_none(), "it ended with hexed");
        let l = Look::at(pid);
        let v = l.running();
        let beats = l.number(address(&v, &f.at("beats")));
        l.until("it goes on", |_| l.number(address(&v, &f.at("beats"))) > beats + 5);
        l.write(address(&v, &f.at("go_on")), 1);
        assert_eq!(child.0.wait().unwrap().code(), Some(8));
    });
}

/// Between the wish to debug a program that is looked at and the debugger being there the user goes on, and so do
/// the breakpoints.
#[test]
fn breakpoints_changed_while_the_debugger_comes_are_kept() {
    each(|f, _| {
        let mut child = undebugged(f, "");
        let pid = child.0.id();
        let mut h = window::blank([1100.0, 860.0]);
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        window::settle(&mut h, 10);
        let point = |by, condition: &str| Breakpoint { condition: condition.into(), ..Breakpoint::at(f.plus("marker", by)) };
        h.state_mut().debug.breakpoints = vec![point(0, "1 == 1"), point(1, "")];
        let ctx = h.ctx.clone();
        fn until(h: &mut H, what: &str, done: impl Fn(&App) -> bool) {
            let start = Instant::now();
            while !done(h.state()) || h.state().busy() {
                assert!(start.elapsed() < Duration::from_secs(20), "never happened: {what}\n{:?} {:?}", h.state().debug.view().map(|v| v.status.clone()), h.state().messages());
                std::thread::sleep(Duration::from_millis(5));
                h.step();
            }
        }
        h.state_mut().act(&ctx, Action::LookAt(pid));
        until(&mut h, "it is looked at", |a| a.debug.looks() && a.debug.memory_doc.is_some());
        h.state_mut().act(&ctx, Action::Attach(pid));
        assert!(h.state().debug.looks(), "the debugger is not there yet");
        h.state_mut().debug.breakpoints = vec![point(0, "2 == 2"), point(2, "3 == 3")];
        until(&mut h, "it is debugged", |a| a.debug.view().is_some_and(|v| v.stopped() && !v.looks));
        let wanted = [(f.plus("marker", 0), "2 == 2".to_string()), (f.plus("marker", 2), "3 == 3".to_string())];
        let of = |b: &Breakpoint| (b.place.clone(), b.condition.clone());
        until(&mut h, "it has those of now", |a| a.debug.view().unwrap().breakpoints.iter().filter(|b| !b.spec.quiet).map(|b| of(&b.spec)).eq(wanted.iter().cloned()));
        (0..10).for_each(|_| h.step());
        assert_eq!(h.state().debug.breakpoints.iter().map(of).collect::<Vec<_>>(), wanted);
        h.state_mut().run(&ctx, Cmd::DebugDetach);
        until(&mut h, "it is let go", |a| a.debug.view().is_none_or(|v| !v.alive()));
        assert_eq!(h.state().debug.breakpoints.iter().map(of).collect::<Vec<_>>(), wanted);
        assert!(child.0.try_wait().unwrap().is_none());
    });
}

/// Nothing stops in a program that is only looked at, and the text says so as the bytes do.
#[test]
fn a_breakpoint_in_the_source_waits_as_well() {
    use egui_kittest::kittest::{NodeT, Queryable};
    each(|f, ptr| {
        let mut child = undebugged(f, "");
        let mut h = window::blank([1100.0, 860.0]);
        let ctx = h.ctx.clone();
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        h.state_mut().debug.breakpoints = vec![Breakpoint::at(f.at("marker"))];
        #[track_caller]
        fn until(h: &mut H, what: &str, done: impl Fn(&H) -> bool) {
            let start = Instant::now();
            loop {
                h.step();
                if done(h) && !h.state().busy() {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(20), "never happened: {what}: {:?} {:?}", h.state().messages(), said(h));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        /// The line with the breakpoint, in words.
        fn said(h: &H) -> Option<String> {
            h.query_all_by(|n| n.value().is_some_and(|t| t.starts_with("Line ") && t.contains("; 1 breakpoint"))).next().and_then(|n| n.accesskit_node().value())
        }
        until(&mut h, "its line is known", |h| h.state().debug.breakpoints[0].line.is_some());
        let line = h.state().debug.breakpoints[0].line.as_ref().unwrap().line;
        h.state_mut().panes.reveal(hexed::ui::panes::View::Source);
        let at = h.state().doc().unwrap().image.as_ref().unwrap().symbols.iter().find(|s| *s.name == *"marker").unwrap().va;
        h.state_mut().act(&ctx, Action::GotoAddress(at));
        until(&mut h, "the line in the file", |h| said(h).is_some());
        assert!(said(&h).unwrap().starts_with(&format!("Line {line}: ")) && !said(&h).unwrap().contains("It waits"), "{:?}", said(&h));

        h.state_mut().act(&ctx, Action::LookAt(child.0.id()));
        until(&mut h, "it is looked at", |h| h.state().debug.looks() && h.state().debug.memory_doc.is_some());
        let at = address(&h.state().debug.view().unwrap(), &f.at("marker"));
        h.state_mut().act(&ctx, Action::GotoAddress(at));
        until(&mut h, "the line in the program", |h| said(h).is_some_and(|t| t.contains("It waits for the debugger")));
        assert!(said(&h).unwrap().starts_with(&format!("Line {line}: ")), "{:?}", said(&h));
        assert_eq!(h.state().doc().unwrap().points.iter().map(|p| p.on).collect::<Vec<_>>(), [false]);
        window::settle(&mut h, 40);
        window::shot(&mut h, &format!("look-source-{ptr}"));
        drop(h);
        child.0.kill().unwrap();
    });
}

/// The class editor over a real program that knows nothing of it, with the keys of a user.
#[test]
fn classes_are_laid_over_a_program_that_runs() {
    use egui_kittest::kittest::{NodeT, Queryable};
    use window::{Event, Key, Modifiers};
    each(|f, ptr| {
        let mut child = undebugged(f, "");
        let mut h = window::blank([1100.0, 860.0]);
        let ctx = h.ctx.clone();
        #[track_caller]
        fn until(h: &mut H, what: &str, done: impl Fn(&H) -> bool) {
            let start = Instant::now();
            loop {
                h.step();
                if done(h) {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(20), "never happened: {what}: {:?}\n{:#?}", h.state().messages(), labels(h));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn labels(h: &H) -> Vec<String> {
            h.query_all_by(|n| n.label().is_some() || n.value().is_some()).filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value())).collect()
        }
        // A number that a field shows.
        fn value(h: &H, name: &str) -> Option<i64> {
            labels(h).iter().find_map(|l| l.strip_prefix(name)?.trim().split(' ').next()?.parse().ok())
        }
        let look = |h: &mut H, pid: u32| {
            h.state_mut().act(&ctx, Action::LookAt(pid));
            until(h, "it is looked at", |h| h.state().debug.looks() && h.state().debug.memory_doc.is_some() && !h.state().busy());
        };
        let open = |h: &mut H, at: &str| {
            h.state_mut().act(&ctx, Action::Class(Act::Open { at: at.into(), ty: String::new() }));
            h.state_mut().run(&ctx, Cmd::Classes);
            until(h, "its first row", |h| h.state().classes.pane.focus.is_some() && !h.state().busy());
        };
        fn write(h: &mut H, text: &str) {
            for c in text.chars() {
                h.event(Event::Text(c.into()));
                (0..4).for_each(|_| h.step());
            }
        }
        fn key(h: &mut H, k: Key) {
            h.key_press(k);
            (0..8).for_each(|_| h.step());
        }
        let field = |h: &mut H, name: &str| {
            write(h, "n");
            write(h, name);
            key(h, Key::Enter);
            write(h, "i");
        };
        look(&mut h, child.0.id());
        let v = h.state().debug.view().unwrap();
        let at = |name: &str| address(&v, &f.at(name));
        let number = |h: &H, va: u64| {
            let mut b = [0; 4];
            assert_eq!(h.state().debug.memory().unwrap().read(va, &mut b), 4);
            i32::from_le_bytes(b)
        };
        let place = |name: &str| format!("\"{}\"+0x{:X}", f.name, f.exports[name]);

        // A number that moves is seen moving.
        open(&mut h, &place("beats"));
        field(&mut h, "beats");
        until(&mut h, "its value", |h| value(h, "beats").is_some());
        let first = value(&h, "beats").unwrap();
        until(&mut h, "it goes on", |h| value(h, "beats").unwrap_or(0) > first + 20);
        window::shot(&mut h, &format!("look-class-{}", ptr * 8));
        // Who writes it is not known like this, and nothing of the program is touched to find out.
        write(&mut h, "w");
        until(&mut h, "it says what is needed", |h| h.state().messages() == ["This needs the debugger. Debug it first"]);
        assert!(h.query_all_by_label("Debug it").count() == 2 && h.state().classes.pane.who.is_none());

        // The program gets a number and answers.
        open(&mut h, &place("question"));
        field(&mut h, "question");
        until(&mut h, "its value", |h| value(h, "question") == Some(0));
        write(&mut h, "=");
        write(&mut h, "21");
        key(&mut h, Key::Enter);
        until(&mut h, "it answers", |h| number(h, at("answer")) == 42);
        until(&mut h, "it is seen", |h| value(h, "question") == Some(21));
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        until(&mut h, "it is taken back", |h| number(h, at("answer")) == 0);

        // By way of a pointer into two pages, of which the program itself can write to the first.
        open(&mut h, &format!("[{}]+0xFFC", place("block")));
        let rows = |h: &H| (h.state().classes.pane.rows.plan.len(), h.state().classes.pane.focus.clone());
        assert!(rows(&h).0 > 8, "{:?}", rows(&h));
        field(&mut h, "last");
        until(&mut h, "its value", |h| value(h, "last") == Some(0x4141_4141));
        key(&mut h, Key::ArrowDown);
        field(&mut h, "closed");
        until(&mut h, "its value", |h| value(h, "closed") == Some(0x4141_4141));
        let mut block = [0; 8];
        assert_eq!(h.state().debug.memory().unwrap().read(at("block"), &mut block[..ptr]), ptr);
        let edge = u64::from_le_bytes(block) + 0x1000;
        write(&mut h, "=");
        write(&mut h, "5");
        key(&mut h, Key::Enter);
        let no = format!("The memory at {edge:X} cannot be written");
        until(&mut h, "it is refused", |h| h.state().messages().last() == Some(&&*no));
        key(&mut h, Key::ArrowUp);
        write(&mut h, "=");
        write(&mut h, "5");
        key(&mut h, Key::Enter);
        until(&mut h, "it is written", |h| number(h, edge - 4) == 5 && value(h, "last") == Some(5));
        assert_eq!(number(&h, edge), 0x4141_4141);
        assert_eq!((number(&h, at("noticed")), number(&h, at("begun"))), (0, number(&h, at("begun_alone"))));

        // What was open stays when it is debugged from here, and then it is known who writes.
        open(&mut h, &place("beats"));
        until(&mut h, "its value", |h| value(h, "beats").is_some());
        h.state_mut().act(&ctx, Action::Attach(child.0.id()));
        until(&mut h, "it is debugged", |h| h.state().debug.view().is_some_and(|v| v.stopped() && !v.looks) && !h.state().busy());
        assert!(!h.state().messages().contains(&"This needs the debugger. Debug it first"), "that is done");
        h.state_mut().run(&ctx, Cmd::DebugRun);
        until(&mut h, "it runs", |h| h.state().debug.view().unwrap().status == Status::Running);
        h.state_mut().run(&ctx, Cmd::WhoWrites);
        until(&mut h, "who writes it", |h| labels(h).iter().any(|l| l.starts_with("main+") && l.ends_with("times")));
        window::shot(&mut h, &format!("look-class-who-{}", ptr * 8));
        h.state_mut().run(&ctx, Cmd::DebugDetach);
        until(&mut h, "it is let go", |h| h.state().debug.view().is_none_or(|v| !v.alive()));
        assert!(child.0.try_wait().unwrap().is_none());
        drop(h);
        child.0.kill().unwrap();
        child.0.wait().unwrap();

        // Windows does not let everybody write.
        let child = undebugged(f, "unwritable");
        let mut h = window::blank([1100.0, 860.0]);
        look(&mut h, child.0.id());
        open(&mut h, &place("question"));
        field(&mut h, "question");
        until(&mut h, "its value", |h| value(h, "question") == Some(0));
        write(&mut h, "=");
        write(&mut h, "21");
        key(&mut h, Key::Enter);
        until(&mut h, "it is refused", |h| h.state().messages().last() == Some(&"Windows does not let hexed write there"));
        assert_eq!(number(&h, address(&h.state().debug.view().unwrap(), &f.at("question"))), 0);

        // Let go, it runs on, and neither a bare address nor a way through a pointer is called a mistake.
        let mut block = [0; 8];
        let at = address(&h.state().debug.view().unwrap(), &f.at("block"));
        assert_eq!(h.state().debug.memory().unwrap().read(at, &mut block[..ptr]), ptr);
        let (bare, way) = (format!("{:X}", u64::from_le_bytes(block)), format!("[{}]", place("block")));
        h.state_mut().open(&ctx, f.path.clone());
        until(&mut h, "its file is open", |h| !h.state().busy());
        open(&mut h, &bare);
        open(&mut h, &way);
        h.state_mut().run(&ctx, Cmd::DebugDetach);
        until(&mut h, "it is let go", |h| h.state().debug.view().is_none_or(|v| !v.alive()) && !h.state().busy());
        for (at, name) in [(way, "way"), (bare, "bare")] {
            h.state_mut().act(&ctx, Action::Class(Act::Open { at, ty: String::new() }));
            // Once in the bar and once above the rows.
            until(&mut h, "both say so", |h| labels(h).iter().filter(|l| *l == "No longer looking. The program runs on by itself").count() == 2);
            assert!(!labels(&h).iter().any(|l| l.contains("cannot be read") || l == "The program has ended"), "{:#?}", labels(&h));
            (0..60).for_each(|_| h.step());
            window::shot(&mut h, &format!("look-class-gone-{name}-{}", ptr * 8));
        }
    });
}
