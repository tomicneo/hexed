//! What is on screen while debugging, state by state, with small programs that really run, in windows
//! of three sizes. Pictures go to `shots/calm-*.png`.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use eframe::egui::{Event, Key, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::buffer::Buffer,
    dbg::{Breakpoint, Launch, Status, Then, View, moment::When},
    ui::{App, commands::Cmd, doc::{Action, Doc}, panes::{Do, Side, View as Shown}},
};
use std::{sync::Arc, time::{Duration, Instant}};

const SIZES: [[f32; 2]; 3] = [[1920.0, 1080.0], [1280.0, 800.0], [960.0, 600.0]];

struct Window {
    h: Harness<'static, App>,
    size: u32,
}

impl Window {
    fn new(f: &Fixture, size: [f32; 2]) -> Self {
        let mut h = Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
            .allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self { h, size: size[0] as u32 };
        w.settle();
        w
    }
    fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    fn view(&self) -> Arc<View> {
        self.h.state().debug.view().unwrap()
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
        for _ in 0..2 {
            self.h.run_steps(20);
            self.until("background work is done", |w| !w.h.state().busy());
        }
        self.h.run_steps(20);
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.h.run_steps(3);
    }
    fn run(&mut self, c: Cmd) {
        self.act(Action::Run(c));
        self.settle();
    }
    #[track_caller]
    fn next(&mut self, c: Cmd) {
        let stop = self.view().stop;
        self.act(Action::Run(c));
        self.until("the next stop", |w| w.view().stop > stop || !w.view().alive());
        self.settle();
    }
    fn start(&mut self, l: Launch) {
        let path = self.doc().buffer.path.clone().unwrap();
        self.h.state_mut().settings.launches.insert(path, l);
        self.run(Cmd::DebugRun);
    }
    fn go(&mut self, l: Launch) {
        self.start(l);
        self.h.key_press(Key::Enter);
        self.h.run_steps(3);
        assert!(self.h.state().debug.session.is_some(), "the dialog did not start it");
    }
    #[track_caller]
    fn stopped(&mut self) {
        self.until("a stop", |w| w.view().stopped());
        self.settle();
        // The grid shows the row, however small the window is.
        let v = &self.doc().view;
        let row = (v.cursor / v.cols) as f64;
        assert!(v.scroll <= row && row + 1.0 <= v.scroll + v.rows_visible, "row {row} of {} at {}", v.scroll, self.size);
    }
    /// A picture of the state, which has to be at rest.
    #[track_caller]
    fn still(&mut self, name: &str) {
        self.h.run_steps(130);
        let wait = self.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
        self.shot(name);
        assert_eq!(wait, Duration::MAX, "{name} at {} is still drawing", self.size);
    }
    /// Open a menu or a tip, look at it and close it again.
    #[track_caller]
    fn menu(&mut self, label: &str, secondary: bool, name: &str) {
        let node = self.h.query_by_label(label).unwrap_or_else(|| self.h.get_by_label_contains(label));
        if secondary { node.click_secondary() } else { node.click() }
        self.h.run_steps(30);
        self.shot(name);
        self.h.key_press(Key::Escape);
        self.h.run_steps(20);
    }
    /// What the palette finds for a word.
    fn palette(&mut self, text: &str, name: &str) {
        self.act(Action::Run(Cmd::Palette));
        self.h.event(Event::Text(text.into()));
        self.h.run_steps(30);
        self.shot(name);
        self.h.key_press(Key::Escape);
        self.h.run_steps(20);
    }
    fn shot(&mut self, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        self.h.render().expect("render").save(format!("shots/calm-{name}-{}.png", self.size)).unwrap();
    }
}

fn each(check: impl Fn([f32; 2]) + Sync) {
    std::thread::scope(|s| SIZES.map(|z| s.spawn({ let check = &check; move || check(z) })).into_iter().for_each(|t| t.join().unwrap()));
}

#[test]
fn a_program_with_its_source() {
    let f = &build("source_ui", 64).unwrap();
    each(|size| {
        let mut w = Window::new(f, size);
        w.still("file");
        w.start(launch(f, ""));
        w.shot("start");
        w.h.key_press(Key::Escape);
        w.settle();
        w.h.state_mut().debug.breakpoints.push(Breakpoint::at(f.at("hit")));
        w.go(launch(f, ""));
        w.stopped();
        w.still("stopped");
        for _ in 0..3 {
            w.next(Cmd::StepOver);
        }
        w.still("stepped");
        w.menu("More", false, "menu-bar");
        w.menu("rcx 7", true, "menu-register");
        w.palette("break", "palette-break");
        w.palette("set next statement", "palette-meant");
        w.act(Action::Reveal(Shown::Source));
        w.settle();
        w.still("source-tab");
        w.act(Action::Panes(Do::Move(Side::Left)));
        w.settle();
        w.still("source");
        w.act(Action::Reveal(Shown::Source));
        w.act(Action::Panes(Do::Out));
        w.settle();
        w.still("source-out");
        w.act(Action::Panes(Do::Back));
        w.settle();
        w.run(Cmd::LookBack);
        w.run(Cmd::LookBack);
        w.still("past");
        w.act(Action::Look(When::Now));
        w.next(Cmd::DebugRun);
        w.act(Action::Run(Cmd::Record));
        w.until("a recording", |w| w.h.state().debug.look().recording.is_some());
        w.settle();
        w.still("recorded");
        w.run(Cmd::LookBack);
        w.run(Cmd::LookBack);
        w.still("recording");
        w.run(Cmd::DebugRun);
        w.act(Action::Look(When::Now));
        w.run(Cmd::ToggleBreakpoint);
        for t in [Shown::Log, Shown::Breakpoints, Shown::Threads, Shown::Modules, Shown::Memory, Shown::Calls] {
            w.act(Action::Reveal(t));
            w.settle();
            w.still(&format!("tab-{t:?}").to_lowercase());
        }
        while w.view().alive() {
            w.next(Cmd::DebugRun);
        }
        w.still("ended");
        w.run(Cmd::DebugStop);
        w.still("after");
    });
}

#[test]
fn a_crash_and_a_wait() {
    let f = &build("story", 64).unwrap();
    each(|size| {
        let mut w = Window::new(f, size);
        w.go(launch(f, "null"));
        w.stopped();
        let d = w.doc();
        // In the smallest window the listing is folded away.
        assert!(d.disasm.insns.first().is_none_or(|i| i.offset < d.next.unwrap()), "the code before the crash can be seen");
        w.still("crash");
        w.run(Cmd::DebugStop);
        w.until("the end", |w| !w.view().alive());
        w.run(Cmd::DebugStop);
        w.go(launch(f, "sleep"));
        w.until("it runs", |w| w.view().status == Status::Running);
        w.settle();
        w.h.run_steps(60);
        w.shot("running");
        w.next(Cmd::DebugPause);
        w.still("paused");
        w.run(Cmd::DebugStop);
        w.until("the end", |w| !w.view().alive());
        w.settle();
        w.still("stopped-by-hand");
    });
}

#[test]
fn a_long_log() {
    let f = &build("logs", 64).unwrap();
    each(|size| {
        let mut w = Window::new(f, size);
        let log = Breakpoint { then: Then::Log, log: "add {ecx} to {total}".into(), ..Breakpoint::at(f.at("add")) };
        w.h.state_mut().debug.breakpoints.extend([log, Breakpoint::at(f.at("marker"))]);
        w.go(launch(f, "calls 5000"));
        w.act(Action::Reveal(Shown::Log));
        w.stopped();
        w.still("log-long");
        assert!(w.h.query_by_label("add is reached too often to log every time").is_some(), "the place has its name");
        w.act(Action::Reveal(Shown::Breakpoints));
        w.settle();
        w.still("log-breakpoints");
    });
}
