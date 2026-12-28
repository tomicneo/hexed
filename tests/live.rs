//! hexed's window with a real program under its real debugger: the small programs built
//! from `fixtures/`, never anything else.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use eframe::egui::{Event, Key, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::buffer::Buffer,
    dbg::{Command, FirstStop, Launch, Patch, Place, Reason, Status, View, moment::When},
    ui::{App, change, commands::Cmd, doc::{Action, Doc}, panes::{Do, Side, View as Shown}},
};
use std::{sync::Arc, time::{Duration, Instant}};

struct Window {
    h: Harness<'static, App>,
    base: u64,
}

impl Window {
    /// The program is open as a file, and nothing runs yet.
    fn new(f: &Fixture) -> Self {
        let mut h = Harness::builder().with_size(vec2(1500.0, 940.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
            .allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self { h, base: 0 };
        w.settle();
        w.base = w.doc().image.as_ref().unwrap().base;
        w
    }

    fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    fn view(&self) -> Arc<View> {
        self.h.state().debug.view().unwrap()
    }
    fn at(&self) -> Option<u64> {
        self.doc().va(self.doc().view.cursor)
    }

    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < LIMIT, "never happened: {what}\n{:?}\n{:#?}", self.h.state().debug.view().map(|v| v.status.clone()), self.h.state().messages());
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
    fn run(&mut self, c: Cmd) {
        self.act(Action::Run(c));
    }
    /// Run a command and wait for the program to stand still again, or to end.
    #[track_caller]
    fn next(&mut self, c: Cmd) -> Arc<View> {
        let stop = self.view().stop;
        self.run(c);
        self.until("the next stop", |w| w.view().stop > stop || !w.view().alive());
        self.settle();
        self.view()
    }
    /// F5 and Enter, with the arguments given last time.
    fn launch(&mut self, f: &Fixture, arguments: &str) {
        self.launch_to(FirstStop::Never, f, arguments);
    }
    fn launch_to(&mut self, first_stop: FirstStop, f: &Fixture, arguments: &str) {
        let l = Launch { first_stop, ..launch(f, arguments) };
        let path = self.doc().buffer.path.clone().unwrap();
        self.h.state_mut().settings.launches.insert(path, l);
        self.h.key_press(Key::F5);
        // The dialog looks at the program first, which takes a while on a busy machine.
        self.settle();
        self.h.key_press(Key::Enter);
        self.h.run_steps(3);
        assert!(self.h.state().debug.session.is_some(), "the dialog did not start it");
    }
    /// F9 on a function of the file, before anything runs.
    fn stop_at(&mut self, f: &Fixture, name: &str) {
        let at = self.doc().image.as_ref().unwrap().va_to_offset(self.base + f.exports[name]).unwrap();
        let len = self.doc().len();
        let i = self.h.state().active;
        self.h.state_mut().docs[i].view.move_to(at, false, len);
        self.h.run_steps(2);
        self.h.key_press(Key::F9);
        self.h.run_steps(3);
    }
    fn live(&self, f: &Fixture, name: &str) -> u64 {
        self.view().address(&f.at(name)).unwrap()
    }
    fn shot(&mut self, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        self.h.render().expect("render").save(format!("shots/{name}.png")).unwrap();
    }
}

/// Views are moved and one is pinned while a real program steps, runs and ends.
#[test]
fn panes_are_moved_while_a_program_runs() {
    both(|f| {
        let mut w = Window::new(f);
        let everyday = w.h.state().panes.layout().main.clone();
        w.stop_at(f, "counted");
        w.launch(f, "calls");
        w.until("the breakpoint", |w| w.view().stopped() || !w.view().alive());
        w.settle();
        let at = w.at();
        w.act(Action::Reveal(Shown::Disassembly));
        w.act(Action::Panes(Do::Pin));
        let id = w.h.state().panes.focused().unwrap().id;
        w.act(Action::Panes(Do::Move(Side::Left)));
        w.act(Action::Reveal(Shown::Disassembly));
        let pinned = |w: &Window| {
            let app = w.h.state();
            app.docs.iter().find(|d| Some(d.id) == app.debug.memory_doc).unwrap().va(app.view_of(id).unwrap().cursor)
        };
        w.settle();
        assert_eq!(pinned(&w), at);

        // It stays on its function, and the one that follows goes along.
        let v = w.next(Cmd::StepInto);
        assert_ne!(v.ip(), at);
        assert_eq!((w.at(), pinned(&w)), (v.ip(), at));
        w.act(Action::Reveal(Shown::Registers));
        w.act(Action::Panes(Do::Move(Side::Top)));
        let v = w.next(Cmd::StepOver);
        assert_eq!((w.at(), pinned(&w)), (v.ip(), at));
        w.shot(if f.name.contains("64") { "views-live-x64" } else { "views-live-x86" });
        assert!(w.h.state().panes.rect(id).is_some());

        w.run(Cmd::DebugStop);
        w.act(Action::Panes(Do::Move(Side::Right)));
        w.until("the end", |w| !w.view().alive());
        w.settle();
        w.run(Cmd::DebugStop);
        w.settle();
        let app = w.h.state();
        assert!(app.debug.view().is_none() && app.panes.rect(Shown::Registers.id()).is_none());
        // What was pinned in its memory shows the same function in the file, and nothing else changed.
        assert!(app.docs.iter().all(|d| d.live.is_none()));
        let image = app.docs[0].image.as_ref().unwrap();
        assert_eq!(app.docs[0].va(app.view_of(id).unwrap().cursor), Some(image.base + f.exports["counted"]));
        w.h.state_mut().panes.go_to(id);
        w.act(Action::Panes(Do::Close));
        assert_eq!(w.h.state().panes.layout().find(Shown::Disassembly.id()).unwrap().1.front(|_| true).unwrap().view, Shown::Disassembly);
        // Which of the closed ones was open last does not matter.
        w.act(Action::Reveal(Shown::Disassembly));
        w.settle();
        let app = w.h.state();
        assert!(app.panes.layout().pane(id).is_none());
        assert_eq!(app.panes.layout().main, everyday);
        assert!(w.h.try_run().is_ok(), "still drawing");
    });
}

/// Set a breakpoint in the file, run, look at the memory, step in and out, run to the end, again.
#[test]
fn from_the_file_to_the_end() {
    both(|f| {
        let mut w = Window::new(f);
        w.stop_at(f, "counted");
        assert_eq!(w.h.state().debug.breakpoints.len(), 1);
        w.launch(f, "calls");
        w.until("the breakpoint", |w| w.view().stopped() || !w.view().alive());
        w.settle();
        let (v, at) = (w.view(), w.live(f, "counted"));
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Breakpoint(1)), Some(at)));
        // The program's memory is open at the next instruction, with the names of the file.
        assert_eq!(Some(w.doc().id), w.h.state().debug.memory_doc);
        assert_eq!(w.at(), Some(at));
        assert_eq!(w.doc().next, Some(w.doc().view.cursor));
        let name = w.doc().image.as_ref().unwrap().name_at(at).map(str::to_string);
        assert!(name.as_deref().is_some_and(|n| n.contains("counted")), "{name:?}");
        assert!(!w.doc().insights.iter().any(|i| i.title.starts_with("sub_")), "{:?}", w.doc().insights);
        assert!(w.h.query_by_label("Stopped at breakpoint").is_some());
        w.shot(if f.name.contains("64") { "live-x64" } else { "live-x86" });
        // Nothing moves while it stands still.
        assert!(w.h.try_run().is_ok(), "still drawing");

        let v = w.next(Cmd::StepInto);
        assert_eq!(v.status, Status::Stopped(Reason::Step));
        assert_ne!(v.ip(), Some(at));
        assert_eq!(w.at(), v.ip());
        let back = v.frames[1].ip;
        let v = w.next(Cmd::StepOut);
        assert_eq!((v.ip(), w.at()), (Some(back), Some(back)));

        for hits in 2..=10 {
            assert_eq!(w.next(Cmd::DebugRun).breakpoints[0].hits, hits);
        }
        assert_eq!(w.next(Cmd::DebugRun).status, Status::Exited(90));
        // The whole run is in the journal, and every stop can be looked at again.
        let d = &w.h.state().debug;
        let log: Vec<_> = d.told.journal.rows().map(|e| d.told.journal.line(e)).collect();
        assert!(log[0].starts_with(&format!("Loaded {}", f.name)), "{log:#?}");
        assert_eq!((d.past.stops.len() as u64, d.told.journal.dropped), (d.view().unwrap().stop, 0));
        // The memory is gone with the program, and the file is back.
        assert_eq!(w.h.state().docs.len(), 1);
        assert_eq!(w.doc().buffer.path.as_deref(), Some(&*f.path));

        w.run(Cmd::DebugRestart);
        w.until("the breakpoint again", |w| w.view().stopped());
        w.settle();
        assert_eq!((w.view().breakpoints[0].hits, w.at()), (1, Some(w.live(f, "counted"))));
        w.run(Cmd::DebugStop);
        w.until("the end", |w| !w.view().alive());
    });
}

/// Alt+F10 shows the registers and the stack a real program had, and F10 there does not move it.
#[test]
fn looking_back() {
    both(|f| {
        let mut w = Window::new(f);
        w.stop_at(f, "counted");
        w.launch(f, "calls");
        w.until("the breakpoint", |w| w.view().stopped() || !w.view().alive());
        w.settle();
        let word = |w: &Window, sp: u64| {
            let mut b = [0; 4];
            let m = w.h.state().debug.told.moment.clone().unwrap();
            assert_eq!(hexed::dbg::Memory::read(&m, sp, &mut b), 4);
            b
        };
        let mut seen = vec![];
        for _ in 0..6 {
            let v = w.view();
            seen.push((v.registers.clone(), v.ip(), v.sp().unwrap(), word(&w, v.sp().unwrap())));
            w.next(Cmd::StepInto);
        }
        let now = w.view();
        for (i, (registers, ip, sp, top)) in seen.iter().enumerate().rev() {
            w.h.event(Event::Key { key: Key::F10, physical_key: None, pressed: true, repeat: false, modifiers: eframe::egui::Modifiers::ALT });
            w.h.run_steps(20);
            let m = w.h.state().debug.told.moment.clone().unwrap();
            let values = |r: &[hexed::dbg::Register]| r.iter().map(|r| (r.name, r.value)).collect::<Vec<_>>();
            assert_eq!((m.back, m.view.ip(), values(&m.view.registers)), (6 - i as u32, *ip, values(registers)));
            assert_eq!((word(&w, *sp), w.at()), (*top, *ip));
        }
        assert_eq!(w.view().stop, now.stop, "nothing has moved");
        w.run(Cmd::StepOver);
        w.settle();
        assert_eq!((w.view().stop, w.view().ip(), w.at()), (now.stop, now.ip(), now.ip()));
        assert_eq!(w.h.state().debug.past.when, When::Now);
        assert!(w.next(Cmd::StepOver).stop > now.stop, "from now on it does again");
        w.run(Cmd::DebugStop);
        w.until("the end", |w| !w.view().alive());
    });
}

/// Attach, pause, type a byte into the memory: the program sees it.
#[test]
fn typing_into_a_running_program() {
    both(|f| {
        let mut child = undebugged(f, "wait");
        let mut w = Window::new(f);
        w.act(Action::Attach(child.0.id()));
        w.until("attached", |w| w.view().stopped());
        w.settle();
        let at = w.live(f, "go_on");
        w.act(Action::GotoAddress(at));
        w.settle();
        assert_eq!(w.at(), Some(at));
        for c in ["0", "1"] {
            w.h.event(Event::Text(c.into()));
            w.h.run_steps(2);
        }
        w.until("the byte arrives", |w| {
            let mut b = [0];
            w.h.state().debug.memory().unwrap().read(at, &mut b);
            b == [1]
        });
        // It waits for just that, and leaves with a number of its own.
        assert_eq!(w.next(Cmd::DebugRun).status, Status::Exited(33));
        assert_eq!(child.0.wait().unwrap().code(), Some(33));
    });
}

/// Closing the window ends what hexed started, and leaves alone what it only joined.
#[test]
fn closing_the_window() {
    let mut w = Window::new(&WIDE);
    w.launch(&WIDE, "wait");
    w.until("running", |w| w.view().status == Status::Running && !w.view().modules.is_empty());
    let pid = w.view().pid;
    assert!(runs(pid));
    drop(w);
    let start = Instant::now();
    while runs(pid) {
        assert!(start.elapsed() < LIMIT, "the program outlived hexed");
        std::thread::sleep(Duration::from_millis(5));
    }

    let mut child = undebugged(&WIDE, "wait");
    let mut w = Window::new(&WIDE);
    w.stop_at(&WIDE, "counted");
    w.act(Action::Attach(child.0.id()));
    w.until("attached", |w| w.view().stopped());
    w.run(Cmd::DebugRun);
    w.until("the breakpoint", |w| w.view().stopped() && w.view().breakpoints[0].hits > 0 || !w.view().alive());
    drop(w);
    // It keeps calling that function, so a breakpoint left behind would kill it.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(child.0.try_wait().unwrap(), None);
}

fn runs(pid: u32) -> bool {
    hexed::dbg::processes().iter().any(|p| p.pid == pid)
}

/// Edit in memory, keep it in the file, run again with the file unsaved: the program does what was typed.
#[test]
fn edits_live_on_in_the_file_and_in_the_next_run() {
    both(|f| {
        let mut w = Window::new(f);
        w.stop_at(f, "sequence");
        w.launch(f, "steps");
        w.until("the breakpoint", |w| w.view().stopped() || !w.view().alive());
        w.settle();
        let write = |w: &mut Window, va: u64, b: u8| {
            w.act(Action::GotoAddress(va));
            w.settle();
            assert_eq!(w.at(), Some(va));
            for c in format!("{b:02x}").chars() {
                w.h.event(Event::Text(c.into()));
                w.h.run_steps(2);
            }
            w.settle();
        };
        // `add eax, 4` and `cmp eax, 5` become 6 and 7, and then a number that Windows has moved.
        let start = w.live(f, "sequence");
        write(&mut w, start + 0x13, 6);
        write(&mut w, start + 0xB, 7);
        let file = |w: &Window| w.h.state().docs.iter().find(|d| d.live.is_none()).unwrap().buffer.view().all().into_owned();
        let was = file(&w);
        let image = w.h.state().docs.iter().find(|d| d.live.is_none()).unwrap().image.clone().unwrap();
        let read = |rva: u64, out: &mut [u8]| {
            let Some(at) = image.va_to_offset(image.base + rva) else { return 0 };
            let n = out.len().min(was.len() - at as usize);
            out[..n].copy_from_slice(&was[at as usize..][..n]);
            n
        };
        let (moved, size) = hexed::re::image::relocations(&read)[0];
        let base = w.view().modules.iter().find(|m| m.name.eq_ignore_ascii_case(&f.name)).unwrap().base;
        // Now and then Windows picks the very place that the file asks for. The rest holds there as well.
        if base == image.base {
            eprintln!("{} was not moved, so this proves less", f.name);
        }
        let number = |b: &[u8]| b[..size as usize].iter().rev().fold(0u64, |n, b| n << 8 | *b as u64);
        let mut is = [0; 8];
        w.h.state().debug.memory().unwrap().read(base + moved as u64, &mut is[..size as usize]);
        let at = image.va_to_offset(image.base + moved as u64).unwrap() as usize;
        let mask = u64::MAX >> (64 - 8 * size as u32);
        assert_eq!(number(&is).wrapping_sub(base).wrapping_add(image.base) & mask, number(&was[at..]));
        write(&mut w, base + moved as u64 + 2, is[2] ^ 1);
        is[2] ^= 1;

        w.h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, Key::S);
        w.settle();
        let kept = file(&w);
        let code = image.va_to_offset(image.base + f.exports["sequence"]).unwrap() as usize;
        assert_eq!((kept[code + 0x13], kept[code + 0xB]), (6, 7));
        assert_eq!(number(&kept[at..]), number(&is).wrapping_sub(base).wrapping_add(image.base) & mask, "as the file has it");
        assert!(w.h.state().messages().iter().any(|m| m.starts_with("Kept ")), "{:?}", w.h.state().messages());
        w.shot(if f.name.contains("64") { "live-kept-x64" } else { "live-kept-x86" });
        assert_eq!(w.next(Cmd::DebugRun).status, Status::Exited(7), "the program had it at once");
        w.run(Cmd::DebugStop);
        w.settle();
        assert_eq!(w.h.state().docs.len(), 1);
        w.run(Cmd::Undo);
        assert!(!w.doc().buffer.dirty() && file(&w) == was, "one step");
        w.run(Cmd::Redo);
        assert!(file(&w) == kept);

        // The number would send it anywhere. The other changes stay, unsaved.
        w.act(Action::Write(at as u64, was[at..at + size as usize].to_vec(), ""));
        let (patches, left_out) = change::for_launch(w.doc());
        let patch = |by, old, new| Patch { place: Place::Module(f.name.to_lowercase(), f.exports["sequence"] + by), old: vec![old], new: vec![new] };
        assert_eq!((&patches[..], left_out), (&[patch(0xB, 5, 7), patch(0x13, 4, 6)][..], None));
        assert!(std::fs::read(&f.path).unwrap() == was, "nothing was written to the disk");
        // What is put in behind them cannot come along, and that is said.
        let end = w.doc().len();
        w.h.state_mut().docs[0].buffer.insert(end, &[1], false);
        assert_eq!(change::for_launch(w.doc()).0, patches);
        // hexed's debugger puts them in when a module has loaded. Until it does, this test does.
        w.launch_to(FirstStop::Loader, f, "steps");
        w.until("loaded", |w| w.view().stopped());
        w.settle();
        let left_out = format!("Not all unsaved changes in {} are part of this run, because bytes were put in or taken out", f.name);
        assert!(w.h.state().messages().iter().any(|m| **m == left_out), "{:?}", w.h.state().messages());
        let memory = w.h.state().debug.memory().unwrap();
        for p in patches {
            let Place::Module(name, rva) = p.place else { panic!() };
            let to = w.view().modules.iter().find(|m| m.name.eq_ignore_ascii_case(&name)).unwrap().base + rva;
            let mut b = [0];
            memory.read(to, &mut b);
            assert!(b[..] == p.old || b[..] == p.new, "{b:?}");
            w.act(Action::Debug(Command::Write(to, p.new)));
        }
        let v = w.next(Cmd::DebugRun);
        assert_eq!(v.ip(), Some(w.live(f, "sequence")));
        assert_eq!(w.next(Cmd::DebugRun).status, Status::Exited(7));
    });
}
