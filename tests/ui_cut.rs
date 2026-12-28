//! What has no room is cut, and the pointer brings out the rest: a menu or a list moves it past, and the listing and
//! the pseudocode break it into lines.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod window;
use common::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2, vec2};
use egui_kittest::kittest::Queryable;
use hexed::{
    core::buffer::Buffer,
    re::decompile::{Decompiler, serve},
    ui::{commands::Cmd, doc::{Action, Doc}, panes::View as Pane},
};
use std::{process::Command, sync::{Arc, LazyLock}, time::{Duration, Instant}};
use window::{H, blank};

#[test]
fn helper() {
    if std::env::var_os("HEXED_HELPER").is_some() {
        serve();
    }
}
fn decompiler() -> Arc<Decompiler> {
    Arc::new(Decompiler::with(|| {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["--exact", "helper", "--nocapture"]).env("HEXED_HELPER", "1");
        Ok(command)
    }))
}

static FIXTURE: LazyLock<Fixture> = LazyLock::new(|| build("cut_off", 64).expect("the x64 compiler"));
const NAME: &str = "a_function_with_a_name_so_long_that_neither_a_menu_nor_a_list_shows_all_of_it_at_once";
const FIRST: &str = "The first words";
const LAST: &str = "the last words";
const SIZE: [f32; 2] = [1500.0, 900.0];

struct W {
    h: H,
}

/// The letters of every text that can be seen, line by line, and where each line begins.
fn seen(h: &H) -> Vec<(Pos2, String)> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<(Pos2, String)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) if t.opacity_factor > 0.05 => {
                for r in &t.galley.rows {
                    let at = |x: f32| t.pos + r.pos.to_vec2() + vec2(x, r.size.y / 2.0);
                    let all: Vec<_> = r.glyphs.iter().filter(|g| clip.contains(at(g.pos.x + g.advance_width / 2.0))).collect();
                    if let Some(g) = all.first() {
                        out.push((at(g.pos.x), all.iter().map(|g| g.chr).collect()));
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    let screen = Rect::from_min_size(Pos2::ZERO, SIZE.into());
    h.output().shapes.iter().for_each(|s| walk(&s.shape, s.clip_rect.intersect(screen), &mut out));
    out
}

impl W {
    fn new() -> Self {
        let mut h = blank(SIZE);
        h.state_mut().source.pseudo.decompiler = decompiler();
        h.state_mut().add(Buffer::open(&FIXTURE.path).unwrap());
        let mut w = Self { h };
        w.settle();
        w.goto("tell");
        w
    }
    fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < LIMIT, "never: {what}, but {:?}", self.h.state().messages());
            std::thread::sleep(Duration::from_millis(2));
            self.h.step();
        }
    }
    #[track_caller]
    fn settle(&mut self) {
        for _ in 0..2 {
            self.h.run_steps(10);
            self.until("background work is done", |w| !w.h.state().busy());
        }
        self.h.run_steps(20);
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.settle();
    }
    fn goto(&mut self, name: &str) {
        let i = self.doc().image.as_ref().unwrap();
        let at = i.va_to_offset(i.base + FIXTURE.exports[name]).unwrap();
        self.act(Action::Goto(at));
    }
    fn mouse(&mut self, p: Pos2, button: PointerButton) {
        self.h.hover_at(p);
        self.h.run_steps(2);
        for pressed in [true, false] {
            self.h.event(Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE });
            self.h.step();
        }
        self.settle();
    }
    /// Where a line begins that can be seen and has this in it, within a pane.
    #[track_caller]
    fn find(&self, pane: Pane, what: &str) -> Pos2 {
        let r = self.h.state().panes.rect(pane.id()).unwrap_or_else(|| panic!("{pane:?} is not open")).1;
        let all = seen(&self.h);
        all.iter().find(|l| r.contains(l.0) && l.1.contains(what)).unwrap_or_else(|| panic!("no {what} in {pane:?} {r:?}\n{all:#?}")).0
    }
    fn shows(&self, what: &str) -> bool {
        seen(&self.h).iter().any(|l| l.1.contains(what))
    }
    /// Whether it can be seen at some time while the pointer rests, for so many seconds.
    fn comes(&mut self, what: &str, seconds: usize) -> bool {
        (0..seconds * 60).any(|_| {
            self.h.step();
            self.shows(what)
        })
    }
    fn rest(&mut self, p: Pos2) {
        self.h.hover_at(p);
        self.h.run_steps(3);
    }
    fn shot(&mut self, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        let mut image = self.h.render().expect("render");
        image.pixels_mut().for_each(|p| p.0[3] = 255);
        image.save(format!("shots/cut-{name}.png")).unwrap();
    }
    /// The menu of the call, with the pointer on the row that begins with these words.
    fn menu(&mut self, words: &str) -> String {
        self.menu_row(words).0
    }
    fn menu_row(&mut self, words: &str) -> (String, Rect) {
        let p = self.find(Pane::Disassembly, "call");
        self.mouse(p, PointerButton::Secondary);
        let n = self.h.get_all_by_label_contains(words).next().unwrap();
        let (r, label) = (n.rect(), n.accesskit_node().label().unwrap());
        self.rest(r.center());
        (label, r)
    }
}

use egui_kittest::kittest::NodeT;

/// All of a row in a menu comes past while the pointer is on it, also of a long name, and then it begins again.
#[test]
fn a_menu_moves_what_it_cuts() {
    let mut w = W::new();
    let label = w.menu("Find references to a_func");
    assert!(label.contains(NAME), "the menu itself has cut the name: {label}");
    assert!(w.shows("Find references to a_func") && !w.shows("at_once"));
    assert!(w.comes("shows_all_of_it_at_once", 12), "the end never came: {:#?}", seen(&w.h));
    w.shot("menu");
    assert!(w.comes("Find references to a_func", 12), "it did not begin again");
    // Nobody is there any more.
    w.rest(pos2(4.0, SIZE[1] - 4.0));
    assert!(!w.comes("at_once", 4));
}

/// It does not go on for ever, or the window would never be at rest. Whoever still wants to read it moves the pointer.
#[test]
fn it_comes_to_rest() {
    let mut w = W::new();
    let row = w.menu_row("Find references to a_func").1;
    assert!(w.comes("shows_all_of_it_at_once", 12));
    w.h.run_steps(60 * 60);
    assert!(!w.comes("at_once", 15), "it still moves");
    let wanted = w.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert_eq!(wanted, Duration::MAX, "it still draws");
    w.rest(row.center() + vec2(5.0, 0.0));
    assert!(w.comes("shows_all_of_it_at_once", 12), "it does not begin again");
}

/// What comes to be under a pointer that rests does not begin to move by itself.
#[test]
fn nothing_moves_by_itself() {
    let mut w = W::new();
    let p = {
        w.act(Action::Reveal(Pane::Symbols));
        w.find(Pane::Symbols, "a_function_with")
    };
    w.act(Action::Reveal(Pane::Structure));
    w.rest(p + vec2(30.0, 0.0));
    w.h.run_steps(120);
    w.act(Action::Reveal(Pane::Symbols));
    let row = |w: &W| seen(&w.h).into_iter().any(|l| (l.0.y - p.y).abs() < 2.0 && l.1.contains("at_once"));
    assert!(!(0..12 * 60).any(|_| {
        w.h.step();
        row(&w)
    }));
    w.rest(p + vec2(34.0, 0.0));
    assert!((0..12 * 60).any(|_| {
        w.h.step();
        row(&w)
    }));
}

/// The same without motion: it goes on part by part.
#[test]
fn without_motion_it_goes_on_in_parts() {
    let mut w = W::new();
    w.h.state_mut().settings.reduce_motion = true;
    w.settle();
    let row = w.menu_row("Find references to a_func").1;
    let mut all: Vec<String> = vec![];
    for _ in 0..12 * 60 {
        w.h.step();
        let now = seen(&w.h).into_iter().find(|l| row.contains(l.0) && l.1.len() > 14);
        if let Some(l) = now.filter(|l| all.last() != Some(&l.1)) {
            all.push(l.1);
        }
    }
    assert!(all.iter().any(|l| l.ends_with("at_once")), "{all:#?}");
    assert!(all.len() < 14, "it moved: {all:#?}");
}

/// A row that has room for all of its words keeps still, and asks for no frames.
#[test]
fn what_is_whole_keeps_still() {
    let mut w = W::new();
    w.menu("Copy");
    w.h.run_steps(90);
    let before = seen(&w.h);
    w.h.run_steps(60);
    assert_eq!(before, seen(&w.h));
    let wanted = w.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(wanted > Duration::from_millis(100), "another frame is asked for after {wanted:?}");
}

/// A list does it as well as a menu does, wherever on the row the pointer is.
#[test]
fn a_list_moves_what_it_cuts() {
    let mut w = W::new();
    w.act(Action::Reveal(Pane::Symbols));
    let r = w.h.state().panes.rect(Pane::Symbols.id()).unwrap().1;
    let p = w.find(Pane::Symbols, "a_function_with");
    assert!(!seen(&w.h).iter().any(|l| r.contains(l.0) && l.1.contains("at_once")));
    w.rest(pos2(r.right() - 40.0, p.y));
    // The card below the row has all of it, too.
    let end = (0..12 * 60).any(|_| {
        w.h.step();
        seen(&w.h).iter().any(|l| (l.0.y - p.y).abs() < 2.0 && l.1.contains("at_once"))
    });
    w.shot("list");
    assert!(end);
}

/// The words of all lines that begin below each other at the same place as the one with `first` in it.
fn block(h: &H, first: &str) -> String {
    let all = seen(h);
    let Some(from) = all.iter().rposition(|l| l.1.contains(first)) else { return String::new() };
    all[from..].iter().take_while(|l| l.0.x < SIZE[0]).map(|l| l.1.as_str()).collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text() -> String {
    let source = include_str!("fixtures/cut_off.cpp");
    source.lines().skip_while(|l| !l.contains(FIRST)).take(4).map(|l| l.trim().trim_end_matches(';').trim_matches('"')).collect()
}

/// A remark in the listing that has no room is there as a whole, in lines, while the pointer is on it.
#[test]
fn a_remark_in_the_listing_is_broken_into_lines() {
    let mut w = W::new();
    let p = w.find(Pane::Disassembly, FIRST);
    let right = w.h.state().panes.rect(Pane::Disassembly.id()).unwrap().1.right();
    assert!(!w.shows(LAST));
    w.rest(pos2(right - 40.0, p.y));
    w.h.run_steps(20);
    w.shot("listing");
    assert!(block(&w.h, FIRST).contains(&text()), "{:#?}", seen(&w.h));
    // It is within the listing, and what stands above it stays where it is.
    let r = w.h.state().panes.rect(Pane::Disassembly.id()).unwrap().1;
    assert!(r.contains(w.find(Pane::Disassembly, LAST)));
    w.rest(p - vec2(200.0, 0.0));
    w.h.run_steps(20);
    assert!(!block(&w.h, FIRST).contains(LAST), "it stays open");
}

/// With more room it begins where the remark does, beside its instruction.
#[test]
fn a_remark_beside_its_instruction_goes_on_below() {
    let mut w = W::new();
    let r = w.h.state().panes.rect(Pane::Disassembly.id()).unwrap().1;
    let (from, to) = (pos2(r.left(), r.center().y), pos2(700.0, r.center().y));
    w.h.hover_at(from);
    w.h.run_steps(2);
    w.h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    w.h.step();
    w.h.hover_at(to);
    w.h.run_steps(2);
    w.h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    w.settle();
    let at = w.doc().disasm.insns[2].offset;
    let note = "One word after the other ".repeat(20) + "and the end";
    w.act(Action::Note(at, note.clone()));
    let p = w.find(Pane::Disassembly, "One word");
    w.shot("wide-before");
    w.rest(p + vec2(30.0, 0.0));
    w.h.run_steps(20);
    w.shot("wide");
    let end = w.find(Pane::Disassembly, "and the end");
    assert!((end.x - p.x).abs() < 2.0 && end.y > p.y, "{end:?} for {p:?}");
}

/// So is a note, on the last row that can be seen as well, where it opens upwards.
#[test]
fn a_remark_at_the_bottom_opens_upwards() {
    let mut w = W::new();
    let r = w.h.state().panes.rect(Pane::Disassembly.id()).unwrap().1;
    let note = "One word after the other ".repeat(20) + "and the end";
    // The last instruction of which a row is seen.
    let last = w.doc().disasm.insns.iter().take(((r.height() - 60.0) / 20.0) as usize).map(|i| i.offset).collect::<Vec<_>>();
    for at in last {
        w.act(Action::Note(at, note.clone()));
    }
    let rows: Vec<Pos2> = seen(&w.h).into_iter().filter(|l| r.contains(l.0) && l.1.contains("One word")).map(|l| l.0).collect();
    let p = *rows.iter().max_by(|a, b| a.y.total_cmp(&b.y)).expect("the notes are seen");
    w.rest(p + vec2(30.0, 0.0));
    w.h.run_steps(20);
    w.shot("bottom");
    let end = w.find(Pane::Disassembly, "and the end");
    assert!(r.contains(end), "{end:?} in {r:?}");
}

/// The value of a variable behind a line of pseudocode is there as a whole as well.
#[test]
fn a_value_in_the_pseudocode_is_broken_into_lines() {
    let mut w = W::new();
    w.act(Action::Run(Cmd::Pseudocode));
    w.shot("pseudo");
    // The second use of the text: by then the variable has it.
    let p = w.find(Pane::Pseudo, "a_function_with");
    w.mouse(p + vec2(30.0, 0.0), PointerButton::Primary);
    w.act(Action::Run(Cmd::ToggleBreakpoint));
    w.h.state_mut().settings.launches.insert(FIXTURE.path.clone(), launch(&FIXTURE, ""));
    w.act(Action::Run(Cmd::DebugRun));
    w.h.key_press(Key::Enter);
    w.until("the breakpoint", |w| w.h.state().debug.view().is_some_and(|v| v.stopped() || !v.alive()));
    w.settle();
    w.act(Action::Run(Cmd::Pseudocode));
    w.act(Action::Reveal(Pane::Pseudo));
    w.shot("value-before");
    let p = w.find(Pane::Pseudo, "= \"The first");
    assert!(!seen(&w.h).iter().any(|l| l.1.contains(LAST)));
    w.rest(p + vec2(20.0, 0.0));
    w.h.run_steps(20);
    w.shot("value");
    assert!(block(&w.h, "= \"The first").contains(&text()), "{:#?}", seen(&w.h));
}
