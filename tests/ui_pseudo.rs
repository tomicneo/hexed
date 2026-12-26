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
