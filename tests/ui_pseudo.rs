//! Pseudocode in hexed's window: beside the listing, with and without a PDB, for a program that is
//! stopped, and for code that a program has written for itself.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod window;

use common::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use hexed::{
    core::buffer::Buffer,
    dbg::{Reason, Status, View},
    re::{decompile::{Decompiler, serve}, sym::DebugState},
    ui::{
        commands::Cmd,
        doc::{Action, Doc},
        panes::View as Shown,
        settings::Settings,
        source,
    },
};
use std::{
    path::PathBuf,
    process::Command,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use window::{H, blank};

/// This program as the helper, since hexed itself does not run in tests.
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

static FIXTURE: LazyLock<Fixture> = LazyLock::new(|| build("pseudo_ui", 64).expect("the x64 compiler"));

static BARE: LazyLock<Fixture> = LazyLock::new(|| without_pdb(&FIXTURE));

/// The same program without a word about its PDB.
fn without_pdb(f: &Fixture) -> Fixture {
    let mut bytes = std::fs::read(&f.path).unwrap();
    while let Some(at) = bytes.windows(4).position(|w| w == b"RSDS") {
        bytes[at..at + 4].fill(0);
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pseudo-bare-{}-{}", f.name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bare.exe");
    // Another test may be reading it.
    if !path.exists() {
        std::fs::write(&path, bytes).unwrap();
    }
    Fixture { name: "bare.exe".into(), exports: exports(&path), path }
}

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::COMMAND;

struct Window {
    h: H,
}

impl Window {
    fn new(f: &Fixture) -> Self {
        let mut h = blank([1700.0, 940.0]);
        h.state_mut().source.pseudo.decompiler = decompiler();
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self { h };
        w.settle();
        w
    }
    /// At a function that the program exports, in the listing and in the pseudocode.
    fn at(f: &Fixture, name: &str) -> Self {
        let mut w = Self::new(f);
        w.go(f, name);
        w.act(Action::Run(Cmd::Pseudocode));
        w.settle();
        w
    }
    fn go(&mut self, f: &Fixture, name: &str) {
        let va = self.doc().image.as_ref().unwrap().base + f.exports[name];
        let at = self.doc().image.as_ref().unwrap().va_to_offset(va).unwrap();
        self.act(Action::Goto(at));
        self.settle();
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
            self.h.run_steps(8);
            self.until("background work is done", |w| !w.h.state().busy());
        }
        self.h.run_steps(20);
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.h.run_steps(3);
    }
    fn key(&mut self, m: Modifiers, k: Key) {
        self.h.key_press_modifiers(m, k);
        self.settle();
    }
    fn write(&mut self, text: &str) {
        self.h.key_press_modifiers(CTRL, Key::A);
        self.h.step();
        self.h.event(Event::Text(text.into()));
        self.h.run_steps(2);
        self.h.key_press(Key::Enter);
        self.settle();
    }
    #[track_caller]
    fn next(&mut self, m: Modifiers, k: Key) -> Arc<View> {
        let stop = self.view().stop;
        self.h.key_press_modifiers(m, k);
        self.until("the next stop", |w| w.view().stop > stop || !w.view().alive());
        self.settle();
        self.view()
    }
    fn launch(&mut self, f: &Fixture) {
        let path = self.doc().buffer.path.clone().unwrap();
        self.h.state_mut().settings.launches.insert(path, launch(f, ""));
        self.act(Action::Run(Cmd::DebugRun));
        self.settle();
        self.h.key_press(Key::Enter);
        self.h.run_steps(3);
        assert!(self.h.state().debug.session.is_some(), "the dialog did not start it");
        self.until("the breakpoint", |w| w.view().stopped() || !w.view().alive());
        self.settle();
    }
    fn title(&self) -> String {
        let p = self.h.state().panes.layout().pane(Shown::Pseudo.id()).cloned().unwrap();
        source::title(self.h.state(), &p)
    }
    /// The lines on screen with their numbers, places, and all that stands beside them.
    fn lines(&self) -> Vec<(u32, Rect, String)> {
        let of = |n: egui_kittest::Node<'_>| {
            let said = n.accesskit_node().value()?;
            let (number, text) = said.strip_prefix("Line ")?.split_once(": ")?;
            Some((number.parse().ok()?, n.rect(), text.to_string()))
        };
        self.h.query_all_by_label_contains("Line ").filter_map(of).collect()
    }
    fn text(&self) -> String {
        self.lines().into_iter().map(|l| l.2).collect::<Vec<_>>().join("\n")
    }
    /// The first line with this in it.
    #[track_caller]
    fn line(&self, what: &str) -> (u32, Rect, String) {
        self.lines().into_iter().find(|l| l.2.contains(what)).unwrap_or_else(|| panic!("no {what} in\n{}", self.text()))
    }
    #[track_caller]
    fn arrow(&self) -> (u32, String) {
        let l = self.lines().into_iter().find(|l| l.2.contains("; next")).unwrap_or_else(|| panic!("no arrow in\n{}", self.text()));
        (l.0, l.2)
    }
    /// The middle of a word in a line.
    #[track_caller]
    fn word(&self, line: &str, word: &str) -> Pos2 {
        let (n, r, _) = self.line(line);
        let raw = self.raw(n);
        let col = raw.find(word).unwrap_or_else(|| panic!("no {word} in {raw}"));
        pos2(r.left() + 26.0 + 3.0 * 6.6 + 14.0 + (col as f32 + word.len() as f32 / 2.0) * 7.2, r.center().y)
    }
    /// A line as it is painted, with what it is indented by.
    fn raw(&self, n: u32) -> String {
        source::pseudocode(self.h.state(), Shown::Pseudo.id()).unwrap().lines().nth(n as usize - 1).unwrap().into()
    }
    fn click(&mut self, p: Pos2, modifiers: Modifiers) {
        self.h.hover_at(p);
        self.h.event_modifiers(Event::PointerMoved(p), modifiers);
        self.h.step();
        for pressed in [true, false] {
            self.h.event_modifiers(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers }, modifiers);
            self.h.step();
        }
        self.settle();
    }
    fn hover(&mut self, p: Pos2) {
        self.h.hover_at(p);
        self.h.run_steps(60);
    }
    fn shot(&mut self, name: &str) {
        self.h.run_steps(30);
        std::fs::create_dir_all("shots").unwrap();
        let mut image = self.h.render().expect("render");
        image.pixels_mut().for_each(|p| p.0[3] = 255);
        image.save(format!("shots/pseudo-{name}.png")).unwrap();
    }
    fn painted(&self) -> String {
        fn of(s: &eframe::egui::Shape, out: &mut Vec<String>) {
            match s {
                eframe::egui::Shape::Text(t) => out.push(t.galley.text().into()),
                eframe::egui::Shape::Vec(v) => v.iter().for_each(|s| of(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        self.h.output().shapes.iter().for_each(|s| of(&s.shape, &mut out));
        out.join("\n")
    }
}

/// Code that walks the export directory by hand, readable.
#[test]
fn the_export_directory_by_hand() {
    let mut w = Window::at(&FIXTURE, "find_export");
    w.shot("with-pdb");
    let text = w.text();
    assert!(text.contains("ordsPtr = ") && text.contains("imgExportDir->AddressOfNameOrdinals"), "{text}");
    assert!(w.title().starts_with("find_export") && w.title().ends_with("written by hexed from the code"), "{}", w.title());

    let mut w = Window::at(&BARE, "find_export");
    assert!(!matches!(w.doc().know.debug, DebugState::Loaded { .. }));
    w.shot("without-pdb");
    // Wherever the lines end.
    let text: String = w.text().split_whitespace().collect();
    assert!(text.contains("nameOrdinals=(WORD*)(module+exportDirectory->AddressOfNameOrdinals);"), "{text}");
    // The listing reads with the same fields.
    let painted = w.painted();
    assert!(painted.contains("[rax+IMAGE_EXPORT_DIRECTORY.AddressOfFunctions]") && painted.contains("rsp+module"), "{painted}");
}

/// Names and types that the user gives make the text anew, where it stands.
#[test]
fn names_and_types_are_given_in_the_text() {
    let mut w = Window::at(&BARE, "find_export");
    let p = w.word("nameOrdinals = ", "nameOrdinals");
    w.click(p, NONE);
    let before = w.line("nameOrdinals = ").1;
    w.h.key_press(Key::F2);
    w.h.run_steps(3);
    w.shot("renaming");
    w.write("ordsPtr");
    let after = w.line("ordsPtr = ");
    assert_eq!(after.1.top(), before.top(), "it stays where it is");
    assert!(w.text().contains("[ordsPtr["), "{}", w.text());
    // The listing has the name of the slot too.
    assert!(w.painted().contains("ordsPtr"), "{}", w.painted());

    // A parameter belongs to the function.
    let p = w.word("dosHeader = ", "module");
    w.click(p, NONE);
    w.h.key_press_modifiers(CTRL, Key::K);
    w.h.run_steps(3);
    w.shot("typing");
    w.write("HMODULE modHandle");
    let text = w.text();
    assert!(text.contains("(HMODULE modHandle"), "{text}");
    assert!(w.doc().know.sigs.values().any(|s| s.params.first().is_some_and(|p| p.name == "modHandle")));
    w.shot("named");

    // And taken back by one key, where they are.
    let undo = |w: &mut Window, line: &str, word: &str| {
        let p = w.word(line, word);
        w.click(p, NONE);
        w.h.event(Event::Text("u".into()));
        w.h.run_steps(3);
        w.settle();
    };
    undo(&mut w, "dosHeader = ", "modHandle");
    assert!(!w.text().contains("HMODULE") && w.doc().project.protos.is_empty(), "{}", w.text());
    let p = w.word("ordsPtr = ", "ordsPtr");
    w.click(p, NONE);
    w.h.key_press_modifiers(CTRL, Key::K);
    w.h.run_steps(3);
    w.write("char *ordsPtr");
    let types = |w: &Window| w.doc().project.slots.values().cloned().chain(w.doc().project.vars.values().flatten().map(|v| (v.1.clone(), v.2.clone()))).collect::<Vec<_>>();
    assert_eq!(types(&w), [("ordsPtr".to_string(), "char *".to_string())]);
    undo(&mut w, "ordsPtr = ", "ordsPtr");
    assert_eq!(types(&w), [("ordsPtr".to_string(), String::new())], "the name stays");
    undo(&mut w, "ordsPtr = ", "ordsPtr");
    assert_eq!(w.h.state().messages().last().map(|m| m.to_string()).as_deref(), Some("You have set no type here"));
}

/// The listing and the text point at each other, Tab goes from one to the other, and a click follows.
#[test]
fn both_ways() {
    let mut w = Window::at(&FIXTURE, "find_export");
    let base = w.doc().image.as_ref().unwrap().base;
    let (n, r, _) = w.line("ordsPtr = ");
    let p = w.word("ordsPtr = ", "ordsPtr");
    w.click(p, NONE);
    let here = w.doc().va(w.doc().code()).unwrap();
    assert!(here > base + FIXTURE.exports["find_export"], "{here:X}");
    w.shot("pointed");
    // One instruction on in the listing is the same statement or the next one.
    w.key(NONE, Key::Tab);
    w.key(NONE, Key::ArrowDown);
    assert!(w.doc().va(w.doc().code()).unwrap() > here);
    w.key(NONE, Key::Tab);
    assert!(r.top() == w.line("ordsPtr = ").1.top() && n > 1, "nothing moves for it");

    // To a function that is called, and back.
    w.go(&FIXTURE, "find_export");
    let main = w.doc().image.as_ref().unwrap().symbols.iter().find(|s| s.name == "main").unwrap().va;
    let at = w.doc().image.as_ref().unwrap().va_to_offset(main).unwrap();
    w.act(Action::Goto(at));
    w.settle();
    w.shot("main");
    let p = w.word("total_of(", "total_of");
    w.click(p, CTRL);
    assert!(w.title().starts_with("total_of"), "{}", w.title());
    w.key(Modifiers::ALT, Key::ArrowLeft);
    assert!(w.title().starts_with("main"), "{}", w.title());
}

/// A real program: breakpoints on statements, the arrow, steps, and what variables hold.
#[test]
fn a_program_stops_at_statements() {
    let mut w = Window::at(&FIXTURE, "find_export");
    let p = w.line("ordsPtr = ").1;
    w.click(pos2(p.left() + 9.0, p.center().y), NONE);
    assert!(w.line("ordsPtr = ").2.contains("1 breakpoint"), "{}", w.line("ordsPtr = ").2);
    w.launch(&FIXTURE);
    assert!(matches!(w.view().status, Status::Stopped(Reason::Breakpoint(_))), "{:?}", w.view().status);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    let (n, said) = w.arrow();
    assert!(said.contains("ordsPtr = "), "{said}");
    w.shot("stopped");
    let text = w.text();
    assert!(text.contains("; dosHeader = ") || text.contains("; imgExportDir = "), "{text}");

    // One statement on.
    let v = w.next(NONE, Key::F10);
    assert!(matches!(v.status, Status::Stopped(Reason::Step)), "{:?}", v.status);
    let (then, said) = w.arrow();
    assert!(then > n, "{said}");
    assert!(w.text().contains("ordsPtr = "), "{}", w.text());
    w.shot("stepped");

    // What a field holds at this stop.
    let p = w.word("->AddressOfNameOrdinals", "AddressOfNameOrdinals");
    w.hover(p);
    w.shot("card");
    assert!(w.painted().contains("imgExportDir->AddressOfNameOrdinals"), "{}", w.painted());
}

/// Steps go into functions, whose text comes by itself, and registers count only where they are certain.
#[test]
fn variables_in_registers_are_shown_only_where_they_are_certain() {
    let mut w = Window::at(&FIXTURE, "mix");
    let text = w.text();
    let (_, r, _) = w.line("sink = ");
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    w.shot("registers");
    let said = w.arrow().1;
    assert!(said.contains("sink = "), "{said}\n{text}");
    let p = w.word("uVar1 = seed", "iVar2");
    w.hover(p);
    w.shot("register-card");
    let painted = w.painted();
    assert!(painted.contains("in r9d\nname and type are a guess"), "{painted}");
    // The breakpoint is in the loop.
    let (_, r, _) = w.line("sink = ");
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    // Behind the loop's last use of it the register is somebody else's.
    let p = w.word("return seed", "seed");
    w.click(p, NONE);
    w.next(CTRL, Key::F10);
    w.shot("after-loop");
    assert!(w.arrow().1.contains("return seed"), "{}", w.text());
}

/// Code that the program has written into memory, which no file has.
#[test]
fn code_that_a_program_has_written() {
    let mut w = Window::at(&FIXTURE, "run_written");
    w.shot("caller");
    let (_, r, _) = w.line("VirtualAlloc(");
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    for _ in 0..40 {
        let v = w.next(NONE, Key::F11);
        assert!(v.stopped(), "{:?}", v.status);
        if v.module_at(v.ip().unwrap()).is_none() {
            break;
        }
    }
    let ip = w.view().ip().unwrap();
    assert!(w.view().module_at(ip).is_none(), "it never got there: {ip:X}");
    w.settle();
    w.shot("written");
    let text = w.text();
    assert!(text.contains("* 3") && text.contains("return"), "{text}");
}

/// A module that is taken out of memory, as one does with what has unpacked itself.
#[test]
fn a_module_out_of_memory() {
    let mut w = Window::at(&FIXTURE, "find_export");
    let p = w.line("ordsPtr = ").1;
    w.click(pos2(p.left() + 9.0, p.center().y), NONE);
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::ModuleAsFile));
    w.settle();
    assert!(w.doc().live.is_none() && w.doc().name.ends_with("from memory"), "{:?}", w.h.state().messages());
    w.go(&FIXTURE, "find_export");
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    w.shot("from-memory");
    // Names of functions come along, and those of its variables are guessed.
    assert!(w.title().starts_with("find_export") && w.text().contains("exportDirectory->AddressOfNameOrdinals"), "{}", w.text());
}

/// Looking for words, and any size that a pane can have. Nothing is drawn while nothing happens.
#[test]
fn narrow_and_at_rest() {
    let mut w = Window::at(&FIXTURE, "find_export");
    let p = w.word("ordsPtr = ", "ordsPtr");
    w.click(p, NONE);
    w.key(CTRL, Key::F);
    w.write("imgexportdir");
    w.shot("find");
    assert!(w.painted().contains(" of "), "{}", w.painted());
    w.key(NONE, Key::Escape);
    w.act(Action::Panes(hexed::ui::panes::Do::Fill));
    for (x, y) in [(1500.0, 800.0), (700.0, 480.0), (460.0, 300.0)] {
        w.h.set_size(vec2(x, y));
        w.settle();
        assert!(!w.lines().is_empty());
        w.shot(&format!("narrow-{x}"));
    }
    w.h.set_size(vec2(260.0, 200.0));
    w.settle();
    w.h.set_size(vec2(1500.0, 800.0));
    w.settle();
    w.h.run_steps(200);
    let wanted = w.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(wanted > Duration::from_millis(100), "another frame is asked for after {wanted:?}");
}

/// The stop before has its own arrow and values, and so has a variable that the user has named in a register.
#[test]
fn looking_back_and_registers_with_names() {
    let mut w = Window::at(&FIXTURE, "mix");
    let p = w.word("iVar2 = 0", "iVar2");
    for _ in 0..2 {
        for pressed in [true, false] {
            w.h.event(Event::PointerMoved(p));
            w.h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: NONE });
            w.h.step();
        }
    }
    w.h.run_steps(3);
    w.write("int count");
    assert!(w.text().contains("count = count + 1;"), "{}", w.text());
    assert_eq!(w.doc().know.vars.values().flatten().map(|v| (&*v.1, &*v.2)).collect::<Vec<_>>(), [("count", "int")]);
    let p = w.word("count = count + 1", "count + 1");
    w.click(p, NONE);
    w.key(NONE, Key::F9);
    assert!(w.line("count = count + 1").2.contains("1 breakpoint"), "{}", w.text());
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    // What was named in the file is so in the program too.
    let (at, said) = w.arrow();
    assert!(said.contains("count = count + 1;") && w.text().contains("count = 0"), "{}", w.text());
    w.next(NONE, Key::F10);
    let (then, _) = w.arrow();
    assert!(then != at && w.text().contains("count = 1"), "{}", w.text());
    w.act(Action::Run(Cmd::LookBack));
    w.settle();
    w.shot("back");
    let text = w.text();
    let line = w.lines().into_iter().find(|l| l.0 == at).unwrap().2;
    assert!(line.contains("; in a call") && !text.contains("; next"), "{text}");
}

/// What ran is marked, and where a call went that says nothing of it itself.
#[test]
fn what_ran_is_in_the_text() {
    let mut w = Window::at(&FIXTURE, "by_table");
    let (_, r, _) = w.line("return ");
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    w.act(Action::Run(Cmd::Learn));
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    w.shot("ran");
    w.until("what was seen", |w| w.text().contains("went to half"));
    w.settle();
    w.shot("ran");
}

fn more(bits: u32) -> Fixture {
    build("pseudo_more", bits).unwrap_or_else(|| panic!("the compiler for {bits} bits"))
}

/// Whether there is a compiler for x86, too.
fn kinds() -> Vec<u32> {
    [64, 32].into_iter().filter(|&bits| build("pseudo_more", bits).is_some()).collect()
}

fn in_a_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The words of a text and what is between them, without white space, and with other names.
fn parts(text: &str, name: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let words = text.split_inclusive(|c| !in_a_word(c)).flat_map(|w| {
        let end = w.trim_end_matches(|c| !in_a_word(c)).len();
        [w[..end].to_string(), w[end..].trim().to_string()]
    });
    words.filter(|w| !w.is_empty()).map(|w| name(&w).unwrap_or(w)).collect()
}

impl Window {
    fn full(&self) -> String {
        source::pseudocode(self.h.state(), Shown::Pseudo.id()).unwrap_or_default().into()
    }
    /// The parameters and variables that the text declares.
    fn declared(&self) -> Vec<String> {
        let text = self.full();
        let (head, body) = text.split_once('{').unwrap_or_else(|| panic!("no function in\n{text}"));
        let last = |d: &str| d.split(['[', ';']).next()?.rsplit(|c: char| !in_a_word(c)).find(|w| !w.is_empty()).map(String::from);
        let params = head.split_once('(').unwrap().1.split([',', ')']).filter_map(last).filter(|n| n != "void");
        // They end with an empty line.
        let lines: Vec<&str> = body.lines().skip(1).take_while(|l| !l.trim().is_empty()).collect();
        let any = body.lines().skip(1).any(|l| l.trim().is_empty());
        params.chain(lines.iter().filter(|_| any).filter_map(|l| last(l))).collect()
    }
    /// The last place of a word on the screen.
    #[track_caller]
    fn last(&self, word: &str) -> Pos2 {
        let own = |raw: &str, at: usize| !raw[..at].ends_with(in_a_word) && !raw[at + word.len()..].starts_with(in_a_word);
        let at = self.lines().into_iter().rev().find_map(|(n, r, _)| {
            let raw = self.raw(n);
            let (at, _) = raw.rmatch_indices(word).find(|m| own(&raw, m.0))?;
            Some(pos2(r.left() + 26.0 + 3.0 * 6.6 + 14.0 + (at as f32 + word.len() as f32 / 2.0) * 7.2, r.center().y))
        });
        at.unwrap_or_else(|| panic!("no {word} in\n{}", self.text()))
    }
    /// As the user does it.
    fn rename(&mut self, word: &str, new: &str) {
        let p = self.last(word);
        self.click(p, NONE);
        self.h.key_press(Key::F2);
        self.h.run_steps(3);
        self.write(new);
    }
    fn said(&self) -> String {
        self.h.state().messages().last().map(|m| format!("{m:?}")).unwrap_or_default()
    }
}

/// Another name for a parameter or a variable changes nothing else, whatever is known of the function
/// and wherever its values are kept.
#[test]
fn a_name_is_only_a_name() {
    for bits in kinds() {
        let f = more(bits);
        for (bare, names) in [(false, &["six", "three", "roomy", "length2", "num", "use_slow"][..]), (true, &["length2", "num", "roomy", "use_method", "wave", "div64"])] {
            let f = if bare { &without_pdb(&f) } else { &f };
            for name in names {
                let mut w = Window::at(f, name);
                for (n, old) in w.declared().into_iter().enumerate() {
                    let (before, new) = (w.full(), format!("other{n}"));
                    w.rename(&old, &new);
                    let after = w.full();
                    let kind = format!("{bits} bits, bare {bare}, {name}: {old} as {new}, {}", w.said());
                    assert!(parts(&after, &|_| None).contains(&new), "{kind}\n{after}");
                    assert_eq!(parts(&after, &|w| (w == new).then(|| old.clone())), parts(&before, &|_| None), "{kind}\n{before}\n{after}");
                }
            }
        }
    }
}

/// Two variables cannot have one name, but a type for a guessed parameter belongs to the function.
#[test]
fn a_name_belongs_to_one_variable() {
    let mut w = Window::at(&more(64), "two_loops");
    let before = w.full();
    w.rename("i_1", "sum");
    assert!(w.painted().contains("sum is already the name of another variable here"), "{}", w.painted());
    w.key(NONE, Key::Escape);
    assert_eq!(w.full(), before);
    w.rename("i_1", "second");
    assert!(w.full().contains("who[second].hp * 2;") && w.full().contains("who[i].hp;"), "{}", w.full());

    let mut w = Window::at(&without_pdb(&more(64)), "num");
    assert!(w.doc().know.sigs.is_empty(), "{:?}", w.doc().know.sigs);
    w.rename("param_1", "ulonglong bits");
    assert!(w.doc().know.sigs.values().any(|s| s.params.first().is_some_and(|p| p.name == "bits")), "{}", w.full());
    assert!(w.full().contains("(ulonglong bits)"), "{}", w.full());
}

/// Behind a call the variable that takes its result has the new value, not what the place held before.
#[test]
fn results_of_calls_are_there_after_the_step() {
    for bits in kinds() {
        let f = more(bits);
        let mut w = Window::at(&f, "three");
        let (_, r, _) = w.line("one = counted(first);");
        w.click(pos2(r.left() + 9.0, r.center().y), NONE);
        w.launch(&f);
        w.act(Action::Run(Cmd::Pseudocode));
        w.settle();
        // 3 comes in, and each call doubles it and adds one.
        for (call, value, next) in [("one = counted(first);", "one = 7", "two = "), ("two = counted(one);", "two = 15", "last = "), ("last = counted(two);", "last = 31", "sink = ")] {
            assert!(w.arrow().1.contains(call), "{bits} bits: {}", w.text());
            // What is left on the stack can begin with the same digits.
            let there = |w: &Window| w.text().split(value).skip(1).any(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()));
            assert!(!there(&w), "{bits} bits: {}", w.text());
            w.next(NONE, Key::F10);
            assert!(w.arrow().1.contains(next), "{bits} bits: {}", w.text());
            assert!(there(&w), "{bits} bits: no {value} in\n{}", w.text());
        }
    }
}

/// An element in the second of two loops is that of the second counter.
#[test]
fn an_element_goes_by_its_own_counter() {
    let f = more(64);
    let mut w = Window::at(&f, "two_loops");
    let (_, r, _) = w.line(".hp * 2;");
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    w.launch(&f);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    // From 10, the first, to 20.
    for hp in [10, 20] {
        let p = w.word(".hp * 2;", "hp");
        w.hover(p);
        assert!(w.painted().contains("who[i_1].hp") && w.painted().lines().any(|l| l.contains(&hp.to_string())), "{hp}: {}", w.painted());
        w.h.hover_at(pos2(5.0, 5.0));
        w.next(NONE, Key::F5);
    }
}

/// The arrow is dragged to another statement, and the program goes on from there.
#[test]
fn the_arrow_is_dragged() {
    let mut w = Window::at(&FIXTURE, "mix");
    let p = w.word("iVar2 = iVar2 + 1", "iVar2 + 1");
    w.click(p, NONE);
    w.key(NONE, Key::F9);
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    let (from, _) = w.arrow();
    let (a, b) = (w.lines().into_iter().find(|l| l.0 == from).unwrap().1, w.line("iVar2 = 0").1);
    let (a, b) = (pos2(a.left() + 18.0, a.center().y), pos2(b.left() + 18.0, b.center().y));
    let stop = w.view().stop;
    w.h.hover_at(a);
    w.h.step();
    w.h.event(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: NONE });
    w.h.step();
    for k in 1..=8 {
        w.h.event(Event::PointerMoved(a + (b - a) * (k as f32 / 8.0)));
        w.h.step();
    }
    w.h.event(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: NONE });
    w.until("the arrow moved", |w| w.lines().iter().any(|l| l.0 != from && l.2.contains("; next")));
    w.settle();
    assert!(w.arrow().1.contains("iVar2 = 0"), "{}", w.text());
    assert!(w.view().stopped() && w.view().stop >= stop);
}

impl Window {
    /// All panes with their titles that show code, the front one of each group marked.
    fn code(&self) -> Vec<(u64, Shown, bool, String)> {
        let l = self.h.state().panes.layout();
        let of = |g: &hexed::ui::panes::tree::Group| {
            let front = g.front(|_| true).map(|p| p.id);
            g.here().filter(|p| matches!(p.view, Shown::Pseudo | Shown::Disassembly)).map(|p| (p.id, p.view, front == Some(p.id), hexed::ui::panes::Host::title(self.h.state(), p).short)).collect::<Vec<_>>()
        };
        l.groups().flat_map(|(_, g)| of(g)).collect()
    }
    fn focused(&self) -> u64 {
        self.h.state().panes.focused().unwrap().id
    }
    /// The start of a function that is not exported.
    fn go_named(&mut self, name: &str) {
        let i = self.doc().image.clone().unwrap();
        let va = i.symbols.iter().find(|s| s.name == name).unwrap().va;
        self.act(Action::Goto(i.va_to_offset(va).unwrap()));
        self.settle();
    }
}

/// A function opens in a tab of its own, in which one goes on and back, and the one before stays as it was.
#[test]
fn functions_open_in_tabs_of_their_own() {
    let mut w = Window::at(&FIXTURE, "find_export");
    w.go_named("main");
    let first = w.code();
    let here = w.doc().code();
    let p = w.word("total_of(", "total_of");
    w.click(p, NONE);
    let caret = w.doc().code();
    w.key(Modifiers::SHIFT, Key::Enter);
    w.shot("tab");
    let (now, new) = (w.code(), w.focused());
    assert_eq!(now.len(), first.len() + 1, "{now:?}");
    let it = now.iter().find(|p| p.0 == new).unwrap();
    assert!(it.1 == Shown::Pseudo && it.2 && it.3.starts_with("total_of"), "{now:?}");
    assert!(w.text().contains("scores"), "{}", w.text());
    let l = w.h.state().panes.layout();
    assert_eq!(l.find(new).unwrap().1.id, l.find(Shown::Pseudo.id()).unwrap().1.id, "beside the one that it came from");
    // The other one and the position are where they were.
    assert!(w.title().starts_with("main") && w.doc().code() == caret, "{} {here:X}", w.title());

    // Another with the middle button, from the first.
    w.act(Action::Reveal(Shown::Pseudo));
    w.settle();
    let p = w.word("mix(", "mix");
    w.h.hover_at(p);
    w.h.step();
    for pressed in [true, false] {
        w.h.event(Event::PointerButton { pos: p, button: PointerButton::Middle, pressed, modifiers: NONE });
        w.h.step();
    }
    w.settle();
    let third = w.focused();
    assert!(third != new && w.code().iter().any(|p| p.0 == third && p.3.starts_with("mix")), "{:?}", w.code());
    assert_eq!(w.code().len(), first.len() + 2);

    // Where nothing leads anywhere, the function itself: and there one goes on without touching the first.
    w.act(Action::Reveal(Shown::Pseudo));
    w.settle();
    let p = w.word("return ", "return");
    w.click(p, NONE);
    w.key(Modifiers::SHIFT, Key::Enter);
    let fourth = w.focused();
    let name = |w: &Window| w.code().into_iter().find(|p| p.0 == fourth).unwrap().3;
    assert!(name(&w).starts_with("main"), "{:?}", w.code());
    let p = w.word("run_written(", "run_written");
    w.click(p, CTRL);
    assert!(name(&w).starts_with("run_written") && w.title().starts_with("main"), "{:?}", w.code());
    w.shot("tabs");
    w.key(Modifiers::ALT, Key::ArrowLeft);
    assert!(name(&w).starts_with("main"), "{:?}", w.code());
}

/// The same for the listing, and what is no code opens as bytes.
#[test]
fn places_of_the_listing_open_in_tabs() {
    let mut w = Window::new(&FIXTURE);
    w.go_named("main");
    w.act(Action::Reveal(Shown::Disassembly));
    w.settle();
    let d = w.doc();
    let to = d.image.as_ref().unwrap().va_to_offset(d.image.as_ref().unwrap().base + FIXTURE.exports["mix"]).unwrap();
    let call = d.disasm.insns.iter().find(|i| i.target.and_then(|t| d.image.as_ref()?.va_to_offset(t)) == Some(to)).expect("no call of mix").offset;
    w.act(Action::Goto(call));
    w.act(Action::Reveal(Shown::Disassembly));
    w.settle();
    w.key(Modifiers::SHIFT, Key::Enter);
    w.shot("tab-listing");
    let (new, code) = (w.focused(), w.code());
    assert!(code.iter().any(|p| p.0 == new && p.1 == Shown::Disassembly && p.2 && p.3.starts_with("mix")), "{code:?}");
    assert_eq!(w.doc().code(), call, "the first one stays");

    let data = w.doc().image.as_ref().unwrap().base + FIXTURE.exports["player"];
    let at = w.doc().image.as_ref().unwrap().va_to_offset(data).unwrap();
    w.act(Action::InTab(at));
    w.settle();
    let p = w.h.state().panes.focused().unwrap().clone();
    assert!(p.view == Shown::Bytes && p.id != Shown::Bytes.id(), "{p:?}");
}

/// Wherever one has gone or scrolled, one button leads back to where the program stands.
#[test]
fn one_gets_back_to_where_the_program_stands() {
    let mut w = Window::at(&FIXTURE, "mix");
    let p = w.word("iVar2 = iVar2 + 1", "iVar2 + 1");
    w.click(p, NONE);
    w.key(NONE, Key::F9);
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    let ip = w.view().ip().unwrap();
    let stands = |w: &Window| w.doc().va(w.doc().code()) == Some(ip) && w.lines().iter().any(|l| l.2.contains("; next"));
    assert!(stands(&w), "{}", w.text());
    let button = |w: &Window| w.h.get_by_label_contains("Go to the current instruction").rect().center();

    // From another function.
    w.go(&FIXTURE, "find_export");
    assert!(!stands(&w));
    assert!(!w.text().contains("; ") && !w.painted().contains("rounds = "), "values of another function\n{}", w.text());
    w.shot("astray");
    let at = button(&w);
    w.click(at, NONE);
    assert!(stands(&w), "{}", w.text());

    // By the key too, and where only the text was scrolled.
    w.h.set_size(vec2(1700.0, 380.0));
    w.settle();
    w.shot("low");
    let at = button(&w);
    w.click(at, NONE);
    assert!(stands(&w), "{}", w.text());
    let within = w.line("; next").1.center();
    w.h.hover_at(within);
    for way in [1.0, -1.0] {
        for _ in 0..12 {
            w.h.event(Event::MouseWheel { unit: eframe::egui::MouseWheelUnit::Line, delta: vec2(0.0, 5.0 * way), modifiers: NONE, phase: eframe::egui::TouchPhase::Move, source: eframe::egui::MouseWheelSource::Wheel });
            w.h.step();
        }
        w.h.run_steps(30);
        if !stands(&w) {
            break;
        }
    }
    assert!(!stands(&w) && w.doc().va(w.doc().code()) == Some(ip), "it was not scrolled away\n{}", w.text());
    w.key(Modifiers::ALT, Key::Home);
    assert!(stands(&w), "{}", w.text());
}

/// What a call returned is moved to a register that lasts, and is known there from then on, but not before.
#[test]
fn results_that_are_kept_over_calls_are_shown() {
    let mut w = Window::at(&BARE, "kept_over");
    let text = w.text();
    let line = text.lines().find(|l| l.contains("!= 3")).unwrap_or_else(|| panic!("{text}")).to_string();
    let name = line.split(" != 3").next().unwrap().rsplit(['(', ' ']).next().unwrap().to_string();
    let p = w.line("!= 3").1;
    w.click(pos2(p.left() + 9.0, p.center().y), NONE);
    w.launch(&BARE);
    assert!(matches!(w.view().status, Status::Stopped(Reason::Breakpoint(_))), "{:?}", w.view().status);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    w.shot("kept-over");
    assert!(w.arrow().1.contains("!= 3") && w.arrow().1.contains(&format!("{name} = 5")), "{}", w.text());
    let p = w.word("!= 3", &name);
    w.hover(p);
    w.shot("kept-over-card");
    assert!(!w.painted().contains("may hold something else"), "{}", w.painted());
}

/// What stands in the menu that is open, from top to bottom.
fn entries(h: &H) -> Vec<String> {
    let one = h.get_by_label("Breakpoint").rect();
    let mut all: Vec<_> = h.query_all_by(|n| n.bounding_box().is_some()).filter(|n| n.accesskit_node().role() == eframe::egui::accesskit::Role::Button && (n.rect().left() - one.left()).abs() < 1.0 && n.rect().height() < 30.0 && n.accesskit_node().label().is_some_and(|l| !l.starts_with("Close "))).filter_map(|n| Some((n.rect(), n.accesskit_node().label()?))).collect();
    all.sort_by(|a, b| a.0.top().total_cmp(&b.0.top()));
    all.into_iter().map(|a| a.1).collect()
}

/// Its groups stand in the order that the bytes and the listing have, and it fits a small window.
#[test]
fn the_menu_has_the_order_of_the_others() {
    let mut w = Window::at(&FIXTURE, "find_export");
    w.act(Action::Panes(hexed::ui::panes::Do::Fill));
    w.settle();
    for (size, tail) in [([1500.0, 900.0], ""), ([760.0, 560.0], "-small")] {
        w.h.set_size(vec2(size[0], size[1]));
        w.settle();
        w.go(&FIXTURE, "find_export");
        w.act(Action::Reveal(Shown::Pseudo));
        w.settle();
        let p = w.word("ordsPtr = ", "ordsPtr");
        w.h.hover_at(p);
        w.h.step();
        for pressed in [true, false] {
            w.h.event(Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: NONE });
            w.h.step();
        }
        w.h.run_steps(20);
        w.shot(&format!("menu{tail}"));
        let all = entries(&w.h);
        println!("{all:?}");
        let places: Vec<_> = ["Find references", "Rename", "Add note", "Read as a type", "Add bookmark", "Explain", "Breakpoint", "More"].iter().filter_map(|o| all.iter().position(|a| a.starts_with(o))).collect();
        assert!(places.len() >= 4 && places.is_sorted() && all.len() <= 14, "{all:?}");
        let more = w.h.get_by_label("More").rect();
        assert!(more.bottom() <= size[1], "{more:?}");
        w.h.hover_at(more.center());
        w.h.run_steps(30);
        w.shot(&format!("menu-more{tail}"));
        w.key(NONE, Key::Escape);
        w.key(NONE, Key::Escape);
    }
}

// ---------------------------------------------------------------- As boxes

impl Window {
    /// The same function as boxes, with the keyboard in them.
    fn boxed(f: &Fixture, name: &str) -> Self {
        let mut w = Self::at(f, name);
        assert!(!w.h.state().settings.pseudo_graph, "it is on without being asked for");
        w.key(Modifiers::SHIFT, Key::Space);
        assert!(w.h.state().settings.pseudo_graph && w.boxes() > 1, "{}", w.text());
        w
    }
    fn whole(&self) -> String {
        source::pseudocode(self.h.state(), Shown::Pseudo.id()).unwrap().into()
    }
    /// Blocks have an empty line between them, and no brackets.
    fn boxes(&self) -> usize {
        let text = self.whole();
        if text.contains("\n{\n") { 0 } else { text.matches("\n\n").count().max(1) }
    }
    /// The middle of a word in a line of a box.
    #[track_caller]
    fn inside(&self, line: &str, word: &str) -> Pos2 {
        let (n, r, _) = self.line(line);
        let raw = self.raw(n);
        let col = raw.find(word).unwrap_or_else(|| panic!("no {word} in {raw}"));
        pos2(r.left() + 25.0 + (col as f32 + word.len() as f32 / 2.0) * 7.2, r.center().y)
    }
}

/// The line with the caret, as it is copied.
fn at_caret(w: &mut Window) -> String {
    w.h.event(Event::Copy);
    let mut out = String::new();
    for _ in 0..4 {
        w.h.step();
        for c in &w.h.output().platform_output.commands {
            if let eframe::egui::OutputCommand::CopyText(t) = c {
                out = t.trim().into();
            }
        }
    }
    out
}

/// It is asked for with a button or a key, says the same, and the same instruction stays in sight.
#[test]
fn the_function_as_boxes() {
    let mut w = Window::at(&FIXTURE, "find_export");
    assert!(!w.h.state().settings.pseudo_graph && w.boxes() == 0, "it is on without being asked for");
    w.h.get_by_label("Show as a graph  Shift Space").click();
    w.settle();
    assert!(w.h.state().settings.pseudo_graph && !w.h.state().settings.graph && w.boxes() == 6, "{}", w.whole());
    assert!(!w.whole().contains("goto ") && !w.whole().contains('{'), "{}", w.whole());
    w.shot("boxes");
    // The settings remember it, and those from before it was there still load.
    let json = serde_json::to_string(&w.h.state().settings).unwrap();
    assert!(serde_json::from_str::<Settings>(&json).unwrap().pseudo_graph);
    let old = json.replace("\"pseudo_graph\":true,", "");
    assert!(old != json && !serde_json::from_str::<Settings>(&old).unwrap().pseudo_graph);
    w.h.get_by_label("Show as text  Shift Space").click();
    w.settle();
    assert!(!w.h.state().settings.pseudo_graph && w.boxes() == 0);

    let p = w.word("namesPtr[i]", "namesPtr");
    w.click(p, NONE);
    let at = w.doc().code();
    w.key(Modifiers::SHIFT, Key::Space);
    assert!(w.boxes() > 1 && w.doc().code() == at && at_caret(&mut w).contains("namesPtr[i]"), "{}", at_caret(&mut w));
    assert!(w.text().contains("namesPtr[i]"), "it is out of sight: {}", w.text());
    w.shot("boxes-same-place");
    // Space alone shows what is at the caret, as in the text.
    let before = w.painted();
    w.key(NONE, Key::Space);
    assert!(w.h.state().settings.pseudo_graph && w.painted().len() > before.len(), "no card");
    w.shot("boxes-peek");
    w.key(NONE, Key::Space);
    w.key(Modifiers::SHIFT, Key::Space);
    assert!(w.boxes() == 0 && w.doc().code() == at && at_caret(&mut w).contains("namesPtr[i]"), "{}", at_caret(&mut w));

    // The command is about the text that was used last.
    w.act(Action::Run(Cmd::Graph));
    w.settle();
    assert!(w.h.state().settings.pseudo_graph && !w.h.state().settings.graph);
    w.key(NONE, Key::Tab);
    w.act(Action::Run(Cmd::Graph));
    w.settle();
    assert!(w.h.state().settings.pseudo_graph && w.h.state().settings.graph, "Tab leads to the disassembly");
    w.shot("boxes-both");
}

#[test]
fn keys_lead_through_the_boxes() {
    let mut w = Window::boxed(&FIXTURE, "find_export");
    let p = w.inside("i = 0;", "i");
    w.click(p, NONE);
    assert_eq!(at_caret(&mut w), "i = 0;");
    // On along the lines, where the condition does not hold, and back.
    for (key, line) in [
        (Key::ArrowDown, "if (imgExportDir->NumberOfNames <= i)"),
        (Key::ArrowDown, "uVar1 = strcmp("),
        (Key::PageDown, "if (uVar1 != 0)"),
        (Key::ArrowUp, "(ulonglong)namesPtr[i]),wanted);"),
        (Key::PageUp, "uVar1 = strcmp("),
        (Key::ArrowUp, "if (imgExportDir->NumberOfNames <= i)"),
        (Key::ArrowUp, "i = 0;"),
        (Key::PageUp, "void * find_export("),
    ] {
        w.key(NONE, key);
        let at = at_caret(&mut w);
        assert!(at.contains(line), "{key:?} leads to {at} and not to {line}");
    }
    let last = w.whole().lines().last().unwrap().to_string();
    w.key(CTRL, Key::End);
    assert_eq!(at_caret(&mut w), last);
    // To the boxes beside it, and within a line, which has an end.
    let p = w.inside("return (void *)0x0;", "return");
    w.click(p, NONE);
    w.key(CTRL, Key::ArrowRight);
    assert!(at_caret(&mut w).contains("strcmp"), "{}", at_caret(&mut w));
    w.key(CTRL, Key::ArrowLeft);
    assert!(at_caret(&mut w).contains("0x0"), "{}", at_caret(&mut w));
    w.key(NONE, Key::End);
    w.key(NONE, Key::ArrowRight);
    assert!(at_caret(&mut w).contains("0x0"), "{}", at_caret(&mut w));
    // What is selected stays in one box.
    w.key(CTRL, Key::A);
    assert_eq!(at_caret(&mut w), "return (void *)0x0;");
    w.key(NONE, Key::Escape);
    let (from, to) = (w.inside("if (uVar1 != 0)", "uVar1"), w.inside("return (void *)0x0;", "return"));
    drag(&mut w, from, to);
    let some = at_caret(&mut w);
    assert!(!some.contains("return") && !some.is_empty(), "{some}");
    // On the ground between them there is no caret, and it moves all of them.
    let r = w.line("return (void *)0x0;").1;
    let at = at_caret(&mut w);
    let ground = pos2(r.left() - 12.0, r.bottom() + 60.0);
    drag(&mut w, ground, ground + vec2(40.0, -50.0));
    // All of it fits in height, so it stays at the top.
    let by = w.line("return (void *)0x0;").1.min - r.min;
    assert!((by - vec2(40.0, 0.0)).length() < 2.0, "{by:?}");
    assert_eq!(at_caret(&mut w), at);
    w.shot("boxes-moved");
}

fn drag(w: &mut Window, from: Pos2, to: Pos2) {
    w.h.hover_at(from);
    w.h.step();
    w.h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: NONE });
    w.h.step();
    for n in 1..=10 {
        w.h.hover_at(from + (to - from) * (n as f32 / 10.0));
        w.h.step();
    }
    w.h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: NONE });
    w.settle();
}

/// What is done in a box is done to the function.
#[test]
fn names_breakpoints_and_words_in_boxes() {
    let mut w = Window::boxed(&BARE, "find_export");
    let p = w.inside("nameOrdinals = ", "nameOrdinals");
    w.click(p, NONE);
    let before = w.line("nameOrdinals = ").1;
    w.h.key_press(Key::F2);
    w.h.run_steps(3);
    w.shot("boxes-renaming");
    w.write("ordsPtr");
    assert!(w.boxes() > 1 && w.whole().contains("[ordsPtr["), "{}", w.whole());
    let after = w.line("ordsPtr = ");
    assert!((after.1.top() - before.top()).abs() < 1.5, "it stays where it is: {before:?} {after:?}");
    // The head of the function is one for both.
    let p = w.inside("dosHeader = ", "module");
    w.click(p, NONE);
    w.h.key_press_modifiers(CTRL, Key::K);
    w.h.run_steps(3);
    w.write("HMODULE modHandle");
    assert!(w.whole().contains("(HMODULE modHandle"), "{}", w.whole());
    w.key(Modifiers::SHIFT, Key::Space);
    assert!(w.boxes() == 0 && w.whole().contains("(HMODULE modHandle") && w.whole().contains("[ordsPtr["), "{}", w.whole());
    w.key(Modifiers::SHIFT, Key::Space);

    // A breakpoint in the margin of a box.
    let r = w.line("ordsPtr = ").1;
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    assert!(w.line("ordsPtr = ").2.contains("1 breakpoint") && w.doc().points.len() == 1, "{}", w.line("ordsPtr = ").2);
    w.key(Modifiers::SHIFT, Key::Space);
    assert!(w.line("ordsPtr = ").2.contains("1 breakpoint"), "{}", w.line("ordsPtr = ").2);
    w.key(Modifiers::SHIFT, Key::Space);

    // Words are looked for in all boxes, and the one they are in comes into sight.
    w.key(CTRL, Key::F);
    w.write("return");
    assert!(w.painted().contains("1 of 2") || w.painted().contains("2 of 2"), "{}", w.painted());
    w.shot("boxes-find");
    w.key(NONE, Key::Escape);
}

/// The lines between the boxes that are drawn for the way that is certain.
fn thick(w: &Window) -> Vec<Pos2> {
    let mut out = vec![];
    for s in &w.h.output().shapes {
        if let eframe::egui::Shape::Path(p) = &s.shape && !p.closed && p.stroke.width == 2.5 {
            out.push(*p.points.last().unwrap());
        }
    }
    out
}

#[test]
fn a_program_stops_in_a_box() {
    let mut w = Window::boxed(&FIXTURE, "total_of");
    let r = w.line("total = extra").1;
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    w.launch(&FIXTURE);
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    assert!(w.boxes() > 1 && w.arrow().1.contains("total = extra"), "{:?}", w.arrow());
    let places = |w: &Window| w.lines().iter().map(|l| l.1.min).collect::<Vec<_>>();
    let before = places(&w);
    w.shot("boxes-stopped");
    // By statement from box to box, and nothing moves for it.
    let v = w.next(NONE, Key::F10);
    assert!(matches!(v.status, Status::Stopped(Reason::Step)), "{:?}", v.status);
    assert!(w.arrow().1.contains("i = 0;"), "{:?}", w.arrow());
    w.next(NONE, Key::F10);
    assert!(w.arrow().1.contains("if ("), "{:?}", w.arrow());
    assert_eq!(before, places(&w), "the boxes stay where they are");
    let text = w.text();
    assert!(text.contains("; total = 5") || text.contains("; i = 0"), "{text}");
    assert!(thick(&w).is_empty(), "before the comparison nothing is certain");
    // At the jump itself it is: `i < 4` holds, so the loop goes on.
    for _ in 0..6 {
        if !thick(&w).is_empty() {
            break;
        }
        w.act(Action::Reveal(Shown::Disassembly));
        w.settle();
        w.next(NONE, Key::F11);
    }
    w.shot("boxes-goes");
    let ends = thick(&w);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let loops = w.line("total = total + ").1;
    assert!((ends[0].y - loops.top()).abs() < 12.0 && loops.x_range().contains(ends[0].x), "{ends:?} and not {loops:?}");
}

/// A click on a line leads to its other end.
#[test]
fn lines_between_boxes_lead() {
    let mut w = Window::boxed(&FIXTURE, "find_export");
    let p = w.inside("i = 0;", "i");
    w.click(p, NONE);
    let ends = first_way(&w, eframe::egui::emath::TSTransform::IDENTITY);
    let on = ends[0] + (ends[1] - ends[0]) * 0.4;
    w.click(on, NONE);
    assert_eq!(at_caret(&mut w), "if (imgExportDir->NumberOfNames <= i)");
    // Near the lower end it is the box above that is far.
    let on = ends[0] + (ends[1] - ends[0]) * 0.6;
    w.click(on, NONE);
    let at = at_caret(&mut w);
    assert!(at == "i = 0;" || at == "if (imgExportDir->NumberOfNames <= i)", "{at}");
}

/// The ways of a `switch`, whose values stand at the head of the boxes.
#[test]
fn cases_in_boxes() {
    let f = build("pseudo_boxes", 64).expect("the x64 compiler");
    let mut w = Window::boxed(&f, "choose");
    let text = w.whole();
    assert!(text.contains("switch(") || text.contains("switch ("), "{text}");
    assert!(["case 1:", "case 2:", "case 3:", "default:"].iter().all(|c| text.contains(c)) && !text.contains("break"), "{text}");
    w.shot("boxes-cases");
}

/// The ends of the straight line from the first box of `find_export` to the condition below it.
fn first_way(w: &Window, on_screen: eframe::egui::emath::TSTransform) -> [Pos2; 2] {
    let (from, to) = (on_screen * w.line("i = 0;").1, on_screen * w.line("if (imgExportDir->NumberOfNames <= i)").1);
    let all = paths(w).into_iter().filter_map(|p| Some([*p.first()?, *p.last()?]));
    all.filter(|[a, b]| a.y > from.bottom() && b.y < to.top() + 1.0 && b.y > a.y && (a.x - b.x).abs() < 1.0).next().expect("no line from the first box")
}

fn paths(w: &Window) -> Vec<Vec<Pos2>> {
    w.h.output().shapes.iter().filter_map(|s| if let eframe::egui::Shape::Path(p) = &s.shape && !p.closed { Some(p.points.clone()) } else { None }).collect()
}

/// A pane that is pinned to a function has boxes of its own, and a larger one is hit where it is drawn.
#[test]
fn boxes_pinned_and_zoomed() {
    let mut w = Window::boxed(&FIXTURE, "find_export");
    let p = w.inside("i = 0;", "i");
    w.click(p, NONE);
    w.act(Action::Panes(hexed::ui::panes::Do::ZoomIn));
    w.act(Action::Panes(hexed::ui::panes::Do::ZoomIn));
    w.settle();
    // Places are those of the layer, which is drawn larger as a whole.
    let layers: Vec<_> = w.h.ctx.memory(|m| m.layer_ids().collect());
    let larger = layers.into_iter().filter_map(|l| w.h.ctx.layer_transform_to_global(l)).find(|t| t.scaling > 1.1).expect("nothing is larger");
    let to = w.line("if (imgExportDir->NumberOfNames <= i)").1;
    w.click(larger * pos2(to.left() + 50.0, to.center().y), NONE);
    assert_eq!(at_caret(&mut w), "if (imgExportDir->NumberOfNames <= i)");
    // Between the boxes too.
    let p = larger * pos2(w.line("i = 0;").1.left() + 30.0, w.line("i = 0;").1.center().y);
    w.click(p, NONE);
    assert_eq!(at_caret(&mut w), "i = 0;");
    let ends = first_way(&w, larger);
    w.click(ends[0] + (ends[1] - ends[0]) * 0.4, NONE);
    assert_eq!(at_caret(&mut w), "if (imgExportDir->NumberOfNames <= i)");
    w.shot("boxes-zoomed");
    w.act(Action::Panes(hexed::ui::panes::Do::Pin));
    w.settle();
    w.go(&FIXTURE, "total_of");
    w.act(Action::Run(Cmd::Pseudocode));
    w.settle();
    w.act(Action::Panes(hexed::ui::panes::Do::Move(hexed::ui::panes::Side::Bottom)));
    w.settle();
    w.shot("boxes-pinned");
    let all = w.painted();
    assert!(all.contains("strcmp") && all.contains("total = extra;"), "the pinned one stays where one read: {all}");
}

/// In little room, and on light ground. Nothing is drawn while nothing happens.
#[test]
fn boxes_in_any_window() {
    let mut w = Window::boxed(&FIXTURE, "find_export");
    w.h.state_mut().settings.theme = "filings".into();
    w.settle();
    w.shot("boxes-light");
    let p = w.inside("i = 0;", "i");
    w.click(p, NONE);
    w.act(Action::Panes(hexed::ui::panes::Do::Fill));
    for (x, y) in [(2300.0, 1300.0), (900.0, 560.0), (460.0, 300.0)] {
        w.h.set_size(vec2(x, y));
        w.settle();
        w.shot(&format!("boxes-{x}"));
        assert!(w.boxes() > 0);
    }
    w.h.set_size(vec2(260.0, 200.0));
    w.settle();
    w.h.set_size(vec2(1500.0, 800.0));
    w.settle();
    w.h.run_steps(200);
    let wanted = w.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(wanted > Duration::from_millis(100), "another frame is asked for after {wanted:?}");
}
