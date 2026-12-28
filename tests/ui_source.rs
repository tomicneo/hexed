//! Text beside bytes and beside code, in hexed's window: definitions and their values without any program,
//! lines, steps, breakpoints and variables with small ones built from `fixtures/source_ui.cpp`.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod window;

use common::*;
use eframe::egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect, Role, TouchPhase, pos2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use hexed::{
    core::buffer::Buffer,
    dbg::{self, Frame, Memory, Module, Reason, Register, Status, View},
    ui::{
        commands::Cmd,
        debug::StandIn,
        doc::{Action, Doc},
        panes::{Do, Side, View as Shown},
        source,
    },
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use hexed::ui::panels::Panel;
use window::{H, app, blank, own, settle};

const TEXT: &str = include_str!("fixtures/source_ui.cpp");

/// The fixture with its source beside it, built in a folder of its own.
fn build_in(dir: &Path, text: &str, optimised: bool) -> Fixture {
    std::fs::create_dir_all(dir).unwrap();
    let source = dir.join("source_ui.cpp");
    std::fs::write(&source, text).unwrap();
    let mut cl = cc::windows_registry::find("x86_64-pc-windows-msvc", "cl.exe").expect("the x64 compiler");
    cl.current_dir(dir).args(["/nologo", "/GS-", "/EHsc", "/MT", "/std:c++17", "/Zi", "/Fe:source_ui.exe"]);
    cl.args(if optimised { &["/O2", "/Oy"][..] } else { &["/Od"] }).arg(&source);
    let _turn = common::turn();
    let out = cl.args(["/link", "/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL:NO", "/OPT:REF,NOICF"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let path = dir.join("source_ui.exe");
    Fixture { name: "source_ui.exe".into(), exports: exports(&path), path }
}

fn folder(what: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("source-ui-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // A project of its own, so that files of the same name in others are not found.
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    dir
}

static PLAIN: LazyLock<Fixture> = LazyLock::new(|| build_in(&folder("plain"), TEXT, false));
static OPTIMISED: LazyLock<Fixture> = LazyLock::new(|| build_in(&folder("optimised"), TEXT, true));

/// The line with `// @name`.
fn line(name: &str) -> u32 {
    line_in(TEXT, name)
}
fn line_in(text: &str, name: &str) -> u32 {
    text.lines().position(|l| l.trim_end().ends_with(&format!("// @{name}"))).unwrap_or_else(|| panic!("no {name}")) as u32 + 1
}

struct Window {
    h: H,
}

impl Window {
    fn new(f: &Fixture) -> Self {
        let mut h = blank([1500.0, 940.0]);
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self { h };
        w.settle();
        w.act(Action::Reveal(Shown::Source));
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
        self.h.run_steps(12);
        self.until("background work is done", |w| !w.h.state().busy());
        self.h.run_steps(12);
        self.until("background work is done", |w| !w.h.state().busy());
        self.h.run_steps(4);
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.h.run_steps(3);
    }
    /// A key, with the text having the keyboard.
    fn key(&mut self, m: Modifiers, k: Key) {
        self.h.key_press_modifiers(m, k);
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
        self.h.key_press(Key::F5);
        self.settle();
        self.h.key_press(Key::Enter);
        self.h.run_steps(3);
        assert!(self.h.state().debug.session.is_some(), "the dialog did not start it");
        self.until("the breakpoint", |w| w.view().stopped() || !w.view().alive());
        self.settle();
    }
    /// What the text is of.
    fn title(&self) -> String {
        source::title(self.h.state(), &pane(&self.h, Shown::Source.id()))
    }
    fn row(&self, n: u32) -> Option<Rect> {
        self.h.query_all_by_label_contains(&format!("Line {n}: ")).next().map(|n| n.rect())
    }
    /// A line with all that stands beside it, if it can be seen.
    fn says(&self, n: u32) -> String {
        self.h.query_all_by_label_contains(&format!("Line {n}: ")).next().and_then(|n| words(&n)).unwrap_or_default()
    }
    /// The line of the arrow.
    #[track_caller]
    fn arrow(&self) -> u32 {
        let all: Vec<String> = self.h.query_all_by_label_contains("; next").filter_map(|n| words(&n)).collect();
        assert_eq!(all.len(), 1, "{all:?} in {}", self.title());
        all[0]["Line ".len()..].split(':').next().unwrap().parse().unwrap()
    }
    fn points(&self) -> Vec<dbg::Breakpoint> {
        let d = &self.h.state().debug;
        match d.view().filter(|v| v.alive()) {
            Some(v) => v.breakpoints.iter().map(|b| b.spec.clone()).collect(),
            None => d.breakpoints.clone(),
        }
    }
    /// Put the caret on a line, by clicking behind its start.
    fn click_line(&mut self, n: u32) {
        let r = self.row(n).unwrap_or_else(|| panic!("line {n} cannot be seen in {}", self.title()));
        self.click(pos2(r.left() + 62.0, r.center().y), Modifiers::NONE);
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
    fn show_line(&mut self, name: &str) -> u32 {
        let n = line(name);
        let file = self.file();
        self.act(Action::Line { file, line: n });
        self.settle();
        n
    }
    fn file(&self) -> String {
        source::files(self.doc()).iter().find(|f| f.ends_with("source_ui.cpp")).cloned().expect("the PDB names it")
    }
    fn shot(&mut self, name: &str) {
        self.h.run_steps(30);
        shot(&mut self.h, name);
    }
    /// Listing and text beside each other.
    fn side_by_side(&mut self) {
        self.act(Action::Reveal(Shown::Source));
        self.act(Action::Panes(Do::Move(Side::Left)));
        self.settle();
    }
}

fn shot(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/source-{name}.png")).unwrap();
}

fn pane(h: &H, id: u64) -> hexed::ui::panes::Pane {
    h.state().panes.layout().pane(id).cloned().unwrap()
}

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::COMMAND;

fn with_own() -> (Window, u64) {
    let mut h = app(Panel::Structure, own());
    h.set_size(vec2(1500.0, 940.0));
    settle(&mut h, 10);
    let mut w = Window { h };
    let nt = {
        let v = w.doc().buffer.view();
        (0..4).map(|i| (v.byte(0x3C + i).unwrap() as u64) << (8 * i)).sum::<u64>()
    };
    w.act(Action::Reveal(Shown::Source));
    w.settle();
    (w, nt)
}

/// What a line is called for those who cannot see it.
fn words(n: &egui_kittest::Node<'_>) -> Option<String> {
    n.accesskit_node().value()
}

/// The visible line with this text.
#[track_caller]
fn find(w: &Window, text: &str) -> (u32, Rect, String) {
    let n = w.h.query_all_by_label_contains(text).find(|n| words(&n).is_some_and(|l| l.starts_with("Line "))).unwrap_or_else(|| panic!("{text} is not in {}", w.title()));
    let label = words(&n).unwrap();
    (label["Line ".len()..].split(':').next().unwrap().parse().unwrap(), n.rect(), label)
}

impl Window {
    /// The middle of a name in the text, which has to be on screen.
    #[track_caller]
    fn word(&self, n: u32, name: &str, margin: bool) -> Pos2 {
        let r = self.row(n).unwrap_or_else(|| panic!("line {n} cannot be seen in {}", self.title()));
        let raw = self.raw(n);
        let col = raw.find(name).unwrap_or_else(|| panic!("no {name} in {raw}"));
        let digits = if n > 9_999 { 5.0 } else { 3.0 };
        pos2(r.left() + if margin { 26.0 } else { 8.0 } + digits * 6.6 + 14.0 + (col as f32 + name.len() as f32 / 2.0) * 7.2, r.center().y)
    }
    /// A line of the fixture, or of a header as far as it is on screen. Tabs do not occur in either.
    fn raw(&self, n: u32) -> String {
        if self.title().starts_with("source_ui.cpp") {
            return TEXT.lines().nth(n as usize - 1).unwrap().into();
        }
        let header = headers().join("um/winnt.h");
        let text = std::fs::read(header).unwrap();
        String::from_utf8_lossy(&text).lines().nth(n as usize - 1).unwrap().into()
    }
    /// Click on something with a name.
    #[track_caller]
    fn press(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.settle();
    }
    /// The text of a card or a message on screen.
    fn shows(&mut self, what: &str) -> bool {
        self.h.run_steps(60);
        painted(&self.h).iter().any(|t| t.contains(what))
    }
    fn hover(&mut self, p: Pos2) {
        self.h.hover_at(p);
        self.h.run_steps(60);
        // What is pointed at may have to be looked up first.
        self.until("background work is done", |w| !w.h.state().busy());
        self.h.run_steps(60);
        self.settle();
    }
}

/// All text that is painted.
fn painted(h: &H) -> Vec<String> {
    fn of(s: &eframe::egui::Shape, out: &mut Vec<String>) {
        match s {
            eframe::egui::Shape::Text(t) => out.push(t.galley.text().into()),
            eframe::egui::Shape::Vec(v) => v.iter().for_each(|s| of(s, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    h.output().shapes.iter().for_each(|s| of(&s.shape, &mut out));
    out
}

/// The newest SDK here.
fn headers() -> PathBuf {
    let root = Path::new("C:/Program Files (x86)/Windows Kits/10/Include");
    let mut all: Vec<_> = std::fs::read_dir(root).unwrap().filter_map(|e| Some(e.ok()?.path())).filter(|p| p.join("um/winnt.h").exists()).collect();
    all.sort();
    all.pop().unwrap()
}

// ---------------------------------------------------------------- Beside bytes

/// A header of Windows stands beside the bytes, at the field of the cursor, with the values behind it,
/// and leads on to other bytes.
#[test]
fn a_header_stands_beside_its_bytes() {
    let (mut w, nt) = with_own();
    w.act(Action::Goto(nt + 6));
    w.settle();
    w.shot("header");
    let title = w.title();
    assert!(title.contains("IMAGE_FILE_HEADER"), "{title}");
    if title.contains("as hexed knows it") {
        eprintln!("NOT TESTED: headers of the SDK, because there is none here");
        return;
    }
    assert!(title.starts_with("winnt.h · IMAGE_FILE_HEADER · ui_source") && title.ends_with(&format!("+{:X}", nt + 4)), "{title}");
    let sections = w.doc().buffer.view().byte(nt + 6).unwrap();
    let label = find(&w, "NumberOfSections;").2;
    assert!(label.ends_with(&format!("NumberOfSections;; {sections}")), "{label}");

    // From the text to the bytes, which light up when a field is only pointed at.
    let (n, ..) = find(&w, "SizeOfOptionalHeader;");
    let p = w.word(n, "SizeOfOptionalHeader", false);
    w.h.hover_at(p);
    w.h.run_steps(3);
    assert_eq!(w.doc().view.highlight, Some(nt + 20..nt + 22));
    assert!(w.shows("offset 10, 2 bytes"), "{:?}", painted(&w.h));
    w.click(p, NONE);
    assert_eq!(w.doc().focus(), nt + 20..nt + 22);
    assert!(w.title().contains("IMAGE_FILE_HEADER"), "{}", w.title());

    // One field on in the bytes is one field on in the text.
    w.act(Action::Goto(0x3C));
    w.settle();
    assert!(w.title().starts_with("winnt.h · IMAGE_DOS_HEADER"), "{}", w.title());
    let (n, ..) = find(&w, "e_lfanew;");
    // Ctrl and a click go where a field leads, and the way back is kept.
    let p = w.word(n, "e_lfanew", false);
    w.hover(p);
    w.shot("lead");
    w.click(p, CTRL);
    assert_eq!(w.doc().view.cursor, nt);
    assert!(w.title().starts_with("winnt.h · IMAGE_NT_HEADERS64"), "{}", w.title());
    let (n, ..) = find(&w, "OptionalHeader;");
    let p = w.word(n, "OptionalHeader", false);
    w.click(p, CTRL);
    assert!(w.title().starts_with("winnt.h · IMAGE_OPTIONAL_HEADER64") && w.title().ends_with(&format!("+{:X}", nt + 24)), "{}", w.title());
    w.key(Modifiers::ALT, Key::ArrowLeft);
    assert!(w.title().starts_with("winnt.h · IMAGE_NT_HEADERS64"), "{}", w.title());
}

/// Elements of an array have siblings, and values can be changed where they stand.
#[test]
fn siblings_and_values_that_are_typed() {
    let (mut w, nt) = with_own();
    let optional = { let v = w.doc().buffer.view(); v.byte(nt + 20).unwrap() as u64 | (v.byte(nt + 21).unwrap() as u64) << 8 };
    let table = nt + 24 + optional;
    let count = w.doc().buffer.view().byte(nt + 6).unwrap();
    w.act(Action::Goto(table + 12));
    w.settle();
    let title = w.title();
    assert!(title.contains("IMAGE_SECTION_HEADER") && title.ends_with(&format!("[0] of {count}")), "{title}");
    let (n, ..) = find(&w, "VirtualAddress;");
    let p = w.row(n).unwrap();
    w.click(pos2(p.left() + 100.0, p.center().y), NONE);
    // Alt and an arrow do the same as soon as `trail` offers them.
    w.press("Next one");
    assert!(w.title().ends_with(&format!("[1] of {count}")), "{}", w.title());
    assert_eq!(w.doc().view.cursor, table + 40 + 12, "the same field of the next one");
    w.press("Previous one");
    assert!(w.title().ends_with(&format!("[0] of {count}")), "{}", w.title());

    w.act(Action::Goto(table + 32));
    w.settle();
    let (_, r, label) = find(&w, "NumberOfRelocations;");
    assert!(label.ends_with("; 0"), "{label}");
    // Where the value is painted.
    let x = w.value_at(r);
    for _ in 0..2 {
        for pressed in [true, false] {
            w.h.event(Event::PointerMoved(x));
            w.h.event(Event::PointerButton { pos: x, button: PointerButton::Primary, pressed, modifiers: NONE });
        }
        w.h.step();
    }
    w.h.run_steps(3);
    w.shot("typing");
    w.h.event(Event::Text("0x1234".into()));
    w.h.run_steps(2);
    w.h.key_press(Key::Enter);
    w.settle();
    assert_eq!(w.doc().buffer.view().slice(table + 32..table + 34).to_vec(), [0x34, 0x12]);
    assert!(find(&w, "NumberOfRelocations;").2.contains("4660"), "{}", find(&w, "NumberOfRelocations;").2);
    w.act(Action::Run(Cmd::Undo));
    w.settle();
    assert!(find(&w, "NumberOfRelocations;").2.ends_with("; 0"));

    // Values can be hidden.
    w.press("Hide values beside the text");
    assert!(find(&w, "NumberOfRelocations;").2.ends_with("NumberOfRelocations;"));
}

impl Window {
    /// Where a piece of text is painted.
    #[track_caller]
    fn text_at(&self, what: &str) -> Pos2 {
        let all = self.h.output().shapes.iter().filter_map(|s| if let eframe::egui::Shape::Text(t) = &s.shape { Some(t) } else { None });
        all.filter(|t| t.galley.text().starts_with(what)).map(|t| t.visual_bounding_rect().center()).next().unwrap_or_else(|| panic!("no {what}"))
    }
    /// Where the value of a line is painted.
    fn value_at(&self, row: Rect) -> Pos2 {
        let mut all: Vec<Rect> = vec![];
        for s in &self.h.output().shapes {
            if let eframe::egui::Shape::Text(t) = &s.shape {
                let r = t.visual_bounding_rect();
                if row.contains(r.center()) {
                    all.push(r);
                }
            }
        }
        all.sort_by(|a, b| a.left().total_cmp(&b.left()));
        all.last().unwrap().center()
    }
}

/// A type that no bytes are read as has offsets, and can be given to the bytes at the cursor.
#[test]
fn a_type_without_bytes_can_be_placed() {
    let mut w = Window::new(&PLAIN);
    w.act(Action::Definition(source::Of::Type("Player".into())));
    w.settle();
    assert_eq!(w.title(), "source_ui.cpp · Player");
    let (n, _, label) = find(&w, "int armor{50};");
    assert_eq!(label, format!("Line {n}: int armor{{50}};; 14h"));
    w.shot("type");
    w.press("Place it at the cursor");
    let at = w.doc().focus().start;
    assert!(w.doc().know.marks.at(at).iter().any(|m| hexed::re::types::read::name(&m.ty) == "Player"), "{:?}", w.doc().know.marks.at(at));
    assert!(w.title().starts_with("source_ui.cpp · Player · source_ui+"), "{}", w.title());

    // What the PDB says of a variable of the program is read the same way.
    let hero = w.global("hero");
    w.act(Action::Goto(hero + 0x14));
    w.settle();
    assert!(w.title().starts_with("source_ui.cpp · Player · source_ui+"), "{}", w.title());
    assert!(find(&w, "int health;").2.ends_with("; 100 (0x64)"), "{}", find(&w, "int health;").2);
    assert!(find(&w, "unsigned alive : 1, team : 3;").2.ends_with("; alive 1; team 5"));
    w.shot("instance");
    // F12 on the name of a type goes to that.
    let (n, ..) = find(&w, "Item slots[4];");
    let p = w.word(n, "Item", false);
    w.click(p, NONE);
    w.key(NONE, Key::F12);
    assert!(w.title().starts_with("source_ui.cpp · Item"), "{}", w.title());
}

impl Window {
    /// The offset of a variable of the program.
    fn global(&self, name: &str) -> u64 {
        let d = self.doc();
        let i = d.image.as_ref().unwrap();
        i.va_to_offset(i.symbols.iter().find(|s| s.name == name).unwrap().va).unwrap()
    }
}

// ---------------------------------------------------------------- Beside code, with moments made by hand

/// Memory made by hand, over the bytes of the program's file.
struct Ram {
    own: Vec<(u64, Vec<u8>)>,
    file: Vec<(u64, Vec<u8>)>,
}

impl Memory for Ram {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        for (at, b) in self.own.iter().chain(&self.file) {
            if let Some(from) = va.checked_sub(*at).filter(|d| *d < b.len() as u64) {
                let n = out.len().min(b.len() - from as usize);
                out[..n].copy_from_slice(&b[from as usize..from as usize + n]);
                return n;
            }
        }
        0
    }
}

const BASE: u64 = 0x7FF6_1000_0000;
const STACK: u64 = 0x50_0000;

/// The program as it stands before the line `at` of `hit`, called by `play`, with nothing running. What
/// variables hold goes to where the PDB says they are.
fn stands(w: &Window, stop: u64, at: &str, vars: &[(&str, u64)]) -> StandIn {
    let d = w.h.state().docs.iter().find(|d| d.live.is_none()).unwrap();
    let image = d.image.clone().unwrap();
    let (lines, _) = source::lines(d, image.base + 0x1000).unwrap();
    let file = lines.file(&w.file()).unwrap();
    let rva = lines.of(file, line(at))[0].entries[0];
    let ret = lines.of(file, line("call"))[0].ranges.last().unwrap().end - 1;
    let rva_of = |va: u64| va - image.base + BASE;
    let mut own = vec![(STACK, vec![0; 0x400])];
    for (name, value) in vars {
        let v = lines.variables(rva).into_iter().find(|v| v.name == *name).unwrap_or_else(|| panic!("no {name}"));
        let to = v.address(BASE, |r| (r == "rsp").then_some(STACK as u128 + 0x100), |_, _| false).unwrap_or_else(|| panic!("{name} is not on the stack: {:?}", v.parts));
        own[0].1[(to - STACK) as usize..][..v.size as usize].copy_from_slice(&value.to_le_bytes()[..v.size as usize]);
    }
    let file = image.sections.iter().filter(|s| s.size > 0).map(|s| (rva_of(s.va), d.buffer.view().slice(s.offset..s.offset + s.size).into_owned())).collect();
    let reg = |name, value| Register { name, group: dbg::Group::General, value, size: 8, changed: false };
    let view = View {
        stop,
        status: Status::Stopped(Reason::Step),
        pid: 1,
        program: d.buffer.path.clone().unwrap(),
        thread: 1,
        threads: vec![dbg::Thread { id: 1, ip: BASE + rva as u64, ..Default::default() }],
        registers: vec![reg("rip", (BASE + rva as u64) as u128), reg("rsp", STACK as u128 + 0x100)],
        frames: vec![Frame { ip: BASE + rva as u64, sp: STACK + 0x100, ret: BASE + ret as u64, ..Default::default() }, Frame { ip: BASE + ret as u64, sp: STACK + 0x200, ..Default::default() }],
        modules: [Module { name: "source_ui.exe".into(), path: d.buffer.path.clone().unwrap(), base: BASE, size: 0x10_0000, build: image.build.clone() }].into(),
        ..Default::default()
    };
    StandIn::new(view, Some(Arc::new(Ram { own, file })))
}

impl Window {
    #[track_caller]
    fn stand(&mut self, s: StandIn) {
        self.h.state_mut().debug.state.stand_in = Some(s);
        self.settle();
    }
}

/// The arrow, what variables hold, what is new, and other calls.
#[test]
fn a_moment_shows_its_line_and_its_values() {
    let mut w = Window::new(&PLAIN);
    let hero = {
        let i = w.doc().image.as_ref().unwrap();
        i.symbols.iter().find(|s| s.name == "hero").unwrap().va - i.base + BASE
    };
    let s = stands(&w, 1, "lose", &[("taken", 7), ("damage", 10), ("player", hero)]);
    w.stand(s);
    assert_eq!((w.title().as_str(), w.arrow()), ("source_ui.cpp · hit", line("lose")));
    assert!(w.says(line("lose")).ends_with("; player = -> \"hero\", health 100; taken = 7; next"), "{}", w.says(line("lose")));
    assert!(w.says(line("reduce")).ends_with("; damage = 10 (0xA)"), "{}", w.says(line("reduce")));
    // Nothing is said of lines that did not run yet.
    assert!(w.says(line("look")).ends_with("// @look"), "{}", w.says(line("look")));
    w.shot("moment");

    let s = stands(&w, 2, "check", &[("taken", 8), ("damage", 10), ("player", hero)]);
    w.stand(s);
    assert_eq!(w.arrow(), line("check"));
    assert!(w.says(line("lose")).ends_with("; taken = 8"), "{}", w.says(line("lose")));
    let p = w.word(line("lose"), "player", true);
    w.hover(p);
    w.shot("hover");
    for says in ["Player *", "\"hero\"", "x 1.5, y 2, z -3.25", "Running (1)"] {
        assert!(w.shows(says), "no {says}: {:?}", painted(&w.h));
    }
    let p = w.word(line("lose"), "health", true);
    w.hover(p);
    assert!(w.shows("player->health") && w.shows("100 (0x64)"), "{:?}", painted(&w.h));
    // F12 on a variable goes to its type, with the instance it leads to.
    let p = w.word(line("lose"), "player", true);
    w.click(p, NONE);
    w.key(NONE, Key::F12);
    assert!(w.title().starts_with("source_ui.cpp · Player"), "{}", w.title());
    w.key(Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(w.title(), "source_ui.cpp · hit");

    w.act(Action::PickCall(1));
    w.settle();
    assert_eq!(w.title(), "source_ui.cpp · play");
    assert!(w.says(line("call")).contains("; in a call"), "{}", w.says(line("call")));
}

/// Inlined functions stand above each other, and each has its own variables.
#[test]
fn inlined_functions_have_their_callers_above() {
    let mut w = Window::new(&OPTIMISED);
    let s = stands(&w, 1, "lose", &[]);
    w.stand(s);
    let before = w.row(line("lose")).unwrap();
    let s = stands(&w, 1, "reduce_last", &[]);
    w.stand(s);
    assert_eq!(w.row(line("lose")).unwrap(), before, "the row of callers moves no line");
    // The first instruction of the inlined function has this line, so the program stands before the call.
    assert_eq!((w.title().as_str(), w.arrow()), ("source_ui.cpp · hit", line("reduce")));
    w.shot("inlined");
    let ip = w.view().ip();
    w.press(&format!("reduce at source_ui.cpp:{}", line("reduce_last")));
    assert_eq!((w.title().as_str(), w.view().ip()), ("source_ui.cpp · reduce", ip));
    // A step into it only goes there in the text.
    w.press(&format!("hit at source_ui.cpp:{}", line("reduce")));
    w.click_line(line("reduce"));
    w.key(NONE, Key::F11);
    assert_eq!((w.title().as_str(), w.arrow(), w.view().ip()), ("source_ui.cpp · reduce", line("reduce_last"), ip));
}

/// Code that nobody has the text of says so and offers the caller, and paths out of a PDB open nothing.
#[test]
fn what_is_missing_is_said() {
    let mut w = Window::new(&PLAIN);
    let far = w.exported("remote");
    w.act(Action::Goto(far));
    w.settle();
    // Without a text the code is what is shown, and the page that says so is behind it.
    w.act(Action::Reveal(Shown::Source));
    w.settle();
    assert!(w.shows("secret.cpp:7") && w.shows("This path leads away from this computer"), "{:?}", painted(&w.h));
    // On the page and in the message that came with the code.
    assert_eq!(w.h.query_all_by_label("Find it…").count(), 2);
    w.shot("refused");
    let gone = w.exported("gone");
    w.act(Action::Goto(gone));
    w.settle();
    // Without a text the code is what is shown, and the page that says so is behind it.
    assert_eq!(w.title(), "");
    w.act(Action::Reveal(Shown::Source));
    w.settle();
    assert!(w.shows("gone.cpp:7") && w.shows("This file is not where the PDB says it is."), "{:?}", painted(&w.h));
    w.shot("missing");

    // The user shows where it is.
    let dir = folder("found");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("gone.cpp");
    std::fs::write(&file, "one\n\n\n\n\n\nOUT int gone(int n) { touch(n); return n + 2; }\n").unwrap();
    let id = w.doc().id;
    let ctx = w.h.ctx.clone();
    source::found(w.h.state_mut(), &ctx, id, "C:\\nowhere\\gone.cpp", &file);
    w.settle();
    assert_eq!(w.title(), "gone.cpp · gone");

    // A stop in code without a text, called from one that has it.
    let mut s = stands(&w, 1, "check", &[]);
    let mut v = (*s.view).clone();
    v.frames.insert(0, Frame { ip: 0x7FFF_0000_1000, sp: STACK + 0x80, ret: v.frames[0].ip, ..Default::default() });
    v.registers[0].value = 0x7FFF_0000_1000;
    v.threads[0].ip = 0x7FFF_0000_1000;
    s.view = Arc::new(v);
    let title = w.title();
    w.stand(s);
    // The file has no such address, so the text stays where it is.
    assert_eq!(w.title(), title);
}

impl Window {
    fn exported(&self, name: &str) -> u64 {
        let i = self.doc().image.as_ref().unwrap();
        i.va_to_offset(i.symbols.iter().find(|s| s.name == name).unwrap().va).unwrap()
    }
}

/// However little room there is, nothing breaks, and nothing is drawn while nothing happens.
#[test]
fn narrow_and_at_rest() {
    let mut w = Window::new(&PLAIN);
    let s = stands(&w, 1, "lose", &[("taken", 7), ("damage", 10), ("player", 0)]);
    w.stand(s);
    // Alone in a window that gets smaller, from an editor to a strip.
    w.act(Action::Panes(Do::Fill));
    w.settle();
    for (x, y) in [(1200.0, 700.0), (760.0, 480.0)] {
        w.h.set_size(vec2(x, y));
        w.settle();
        assert_eq!((w.title().as_str(), w.arrow()), ("source_ui.cpp · hit", line("lose")));
        assert!(w.says(line("lose")).contains("taken = 7"));
        w.shot(&format!("narrow-{x}"));
    }
    w.h.set_size(vec2(260.0, 200.0));
    w.settle();
    w.act(Action::Panes(Do::Fill));
    w.h.set_size(vec2(1500.0, 940.0));
    w.settle();
    w.h.run_steps(200);
    let wanted = w.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(wanted > Duration::from_millis(100), "another frame is asked for after {wanted:?}");
}

// ---------------------------------------------------------------- With programs that run

/// Set on a line of the text, a breakpoint stops there, and steps go from line to line.
#[test]
fn the_program_goes_by_line() {
    let f = &*PLAIN;
    let mut w = Window::new(f);
    w.side_by_side();
    let call = w.show_line("call");
    w.click_line(call);
    assert!(w.h.state().source.last);
    w.key(NONE, Key::F9);
    assert!(w.says(call).ends_with("; 1 breakpoint"), "{}", w.says(call));
    assert_eq!(w.points()[0].line.as_ref().map(|l| l.line), Some(call));
    // Again removes it, and a click in the margin does the same.
    w.key(NONE, Key::F9);
    assert!(w.points().is_empty());
    let r = w.row(call).unwrap();
    w.click(pos2(r.left() + 9.0, r.center().y), NONE);
    assert_eq!(w.points().len(), 1);
    w.launch(f);
    assert_eq!((w.view().status.clone(), w.arrow(), w.title().as_str()), (Status::Stopped(Reason::Breakpoint(1)), call, "source_ui.cpp · play"));
    w.shot("live");
    assert_eq!(w.h.state().docs.len(), 2);
    // An instruction that is pointed at lights its line, and a line its instructions.
    let p = w.text_at("cwde");
    w.hover(p);
    assert!(w.says(line("templates")).ends_with("; pointed at"), "{}", w.says(line("templates")));
    let ip = w.view().ip().unwrap();
    assert!(!source::lit(w.doc(), ip));
    let r = w.row(call).unwrap();
    w.hover(pos2(r.left() + 150.0, r.center().y));
    assert!(source::lit(w.doc(), ip));
    w.shot("lit");

    // By line, because the user was last in the text. Into goes to the first line of the function.
    let steps = [
        (NONE, Key::F11, "reduce"), (NONE, Key::F11, "reduce_first"), (NONE, Key::F10, "reduce_last"),
        (Modifiers::SHIFT, Key::F11, "reduce"), (NONE, Key::F10, "lose"), (NONE, Key::F10, "check"), (NONE, Key::F10, "look"),
        // Into a function whose text is here, and over what it calls without one.
        (NONE, Key::F11, "touch_all"),
    ];
    for (m, k, to) in steps {
        let v = w.next(m, k);
        assert_eq!(v.status, Status::Stopped(Reason::Step));
        if to == "reduce_first" || to == "touch_all" {
            if w.arrow() + 1 == line(to) {
                w.next(NONE, Key::F10);
            }
        }
        assert_eq!(w.arrow(), line(to), "{to}");
    }
    let frames = w.view().frames.len() - 1;
    w.shot("live-later");

    // Run to a line, and go on from another one.
    let v = w.next(Modifiers::SHIFT, Key::F11);
    assert_eq!((w.title().as_str(), v.frames.len()), ("source_ui.cpp · hit", frames));
    w.show_line("call");
    w.click_line(call);
    w.key(NONE, Key::F9);
    let after = line("after");
    w.click_line(after);
    w.next(CTRL, Key::F10);
    assert_eq!(w.arrow(), after);
    assert!(w.says(after).contains("; total = "), "{}", w.says(after));
    // Only inside the function that is running.
    let (ctx, p) = (w.h.ctx.clone(), pane(&w.h, Shown::Source.id()));
    w.click_line(line("look"));
    assert!(source::does(w.h.state_mut(), &ctx, &p, Cmd::GoOnHere));
    assert!(w.shows("The program can only go on in the function it is in"));
}

/// Who reads the source and starts the program goes on reading there, also if programs ran before without it.
#[test]
fn the_source_stays_when_a_program_starts() {
    let f = &*PLAIN;
    let mut w = Window::new(f);
    // Programs that ran before left an arrangement of their own, without the source.
    w.act(Action::Panes(Do::Close));
    let open = |w: &Window| w.h.state().panes.is_open(Shown::Source);
    assert!(!open(&w));
    w.launch(f);
    // Once to end it, if it has not, and once to put the debugger away.
    for _ in 0..2 {
        if w.h.state().debug.shows() {
            w.act(Action::Run(Cmd::DebugStop));
            w.until("it has ended", |w| w.h.state().debug.view().is_none_or(|v| !v.alive()));
            w.settle();
        }
    }
    assert!(!w.h.state().debug.shows() && !open(&w));

    w.act(Action::Reveal(Shown::Source));
    w.settle();
    let call = w.show_line("call");
    w.click_line(call);
    w.key(NONE, Key::F9);
    assert_eq!(w.points().len(), 1);
    w.launch(f);
    w.shot("carried");
    assert!(open(&w), "the source is gone");
    assert_eq!(w.arrow(), call);
    // One who closes it then does not get it back by the next step.
    w.act(Action::Toggle(Shown::Source));
    w.settle();
    w.next(NONE, Key::F10);
    assert!(!open(&w));
}

/// In the listing a variable leads to what it holds and to where it lies, also in rows the program is not
/// at, and the code stays where it is.
#[test]
fn a_variable_in_the_listing_can_be_clicked() {
    let f = &*PLAIN;
    let mut w = Window::new(f);
    w.side_by_side();
    let n = w.show_line("check");
    w.click_line(n);
    w.key(NONE, Key::F9);
    let hero = {
        let i = w.doc().image.as_ref().unwrap();
        i.symbols.iter().find(|s| s.name == "hero").unwrap().va - i.base
    };
    w.launch(f);
    assert_eq!(w.arrow(), n);
    let v = w.view();
    let hero = v.modules[0].base + hero;
    let cw = w.h.ctx.fonts_mut(|f| f.glyph_width(&hexed::ui::theme::mono(12.0), '0'));
    let row = "mov rax, [rsp+player]";
    let middle = w.text_at(row);
    let at = |what: &str| pos2(middle.x + (row.find(what).unwrap() as f32 + what.len() as f32 / 2.0 - row.len() as f32 / 2.0) * cw, middle.y);
    let cursor = |w: &Window| w.doc().va(w.doc().view.cursor).unwrap();
    w.hover(at("player"));
    w.shot("variable-card");
    w.click(at("player"), NONE);
    assert_eq!(cursor(&w), hero, "what it holds");
    assert!(painted(&w.h).iter().any(|t| t == row), "the code is still there");
    w.shot("variable-held");
    w.click(at("["), NONE);
    let slot = cursor(&w);
    let mut b = [0; 8];
    assert_eq!(w.h.state().debug.session.as_ref().unwrap().memory().read(slot, &mut b), 8);
    assert_eq!(u64::from_le_bytes(b), hero, "{slot:X} is where it lies");
    let sp = v.registers.iter().find(|r| r.name == "rsp").unwrap().value as u64;
    assert!((sp..sp + 0x100).contains(&slot));
    assert!(painted(&w.h).iter().any(|t| t == row), "the code is still there");
    w.shot("variable-place");
    // Back to the instruction, and with the keyboard to the same.
    w.key(Modifiers::ALT, Key::ArrowLeft);
    assert_ne!(cursor(&w), slot);
    let code = w.doc().code();
    w.act(Action::Goto(code));
    w.key(NONE, Key::Enter);
    assert_eq!(cursor(&w), hero, "Enter leads there too");
}

/// Of a template every instance stops, of a line that is inlined every place.
#[test]
fn a_line_is_all_the_places_it_became() {
    let f = &*OPTIMISED;
    let mut w = Window::new(f);
    let twice = w.show_line("twice");
    w.click_line(twice);
    w.key(NONE, Key::F9);
    let all = w.points();
    assert!(w.says(twice).ends_with("; 2 breakpoints"), "{} {all:#?}", w.says(twice));
    w.launch(f);
    let first = w.title();
    w.shot("places");
    w.next(NONE, Key::F5);
    let mut both = [first, w.title()];
    // The compiler chooses which one comes first.
    both.sort();
    assert_eq!((both, w.arrow()), (["int", "short"].map(|t| format!("source_ui.cpp · twice<{t}>")), twice));
    // Off and on again while it runs, both together.
    w.click_line(twice);
    w.key(NONE, Key::F9);
    assert!(w.points().is_empty());

    // Looking back shows the text as it was.
    w.next(NONE, Key::F10);
    let now = w.arrow();
    assert!(now > twice);
    w.act(Action::Run(Cmd::LookBack));
    w.settle();
    assert!(w.says(twice).ends_with("; in a call") , "{}", w.says(twice));
    w.act(Action::Run(Cmd::LookAhead));
    w.settle();
    assert_eq!(w.arrow(), now);
}

/// Every step by line through a function in which others are inlined, and in and out of those.
#[test]
fn inlined_functions_are_stepped_like_others() {
    let f = &*OPTIMISED;
    let mut w = Window::new(f);
    let reduce = w.show_line("reduce");
    w.click_line(reduce);
    w.key(NONE, Key::F9);
    w.launch(f);
    assert_eq!(w.title(), "source_ui.cpp · hit");
    // Over the call that is none.
    let mut seen = vec![];
    for _ in 0..12 {
        if !w.title().ends_with("· hit") {
            break;
        }
        seen.push(w.arrow());
        w.next(NONE, Key::F10);
    }
    println!("{seen:?} then {}", w.title());
    assert!(seen.windows(2).all(|p| p[0] != p[1]), "{seen:?}");
    assert!([line("reduce"), line("lose"), line("look")].iter().all(|l| seen.contains(l)), "{seen:?}");
    // Around the loop to the same place, then in and out.
    w.next(NONE, Key::F5);
    assert_eq!(w.arrow(), reduce);
    let stop = w.view().stop;
    let mut into = vec![];
    for _ in 0..4 {
        w.h.key_press(Key::F11);
        w.h.run_steps(3);
        w.until("it stands", |w| w.view().stopped());
        w.settle();
        into.push((w.title(), w.view().stop - stop));
        if w.title().ends_with("· reduce") {
            break;
        }
    }
    println!("{into:?}");
    assert!(into.last().unwrap().0.ends_with("· reduce"), "{into:?}");
    w.next(Modifiers::SHIFT, Key::F11);
    assert!(w.title().ends_with("· hit"), "{}", w.title());
}

/// Where the compiler has put a line in several places, each time it is come to counts once.
#[test]
fn each_pass_of_a_line_stops_once() {
    for (f, names, stops) in [(&*OPTIMISED, vec!["reduce", "lose"], ["reduce", "lose"].repeat(3)), (&*PLAIN, vec!["doors"], vec!["doors"; 2])] {
        let mut w = Window::new(f);
        for name in &names {
            let n = w.show_line(name);
            w.click_line(n);
            w.key(NONE, Key::F9);
        }
        // The second half of that line is come to from the first one and from elsewhere.
        assert_eq!(w.points().len(), 2);
        w.launch(f);
        let mut seen = vec![];
        while w.view().stopped() && seen.len() < 20 {
            seen.push(w.arrow());
            w.next(NONE, Key::F5);
            w.until("it stops or ends", |w| !w.view().alive() || !w.h.state().source.resuming());
            w.settle();
        }
        assert!(!w.view().alive());
        assert_eq!(seen, stops.iter().map(|s| line(s)).collect::<Vec<_>>());
    }
}

// ---------------------------------------------------------------- What it tells the others

fn said(all: &[dbg::Breakpoint]) -> Vec<(String, u32, bool, bool)> {
    all.iter().map(|b| (format!("{:X?}", b.place), b.line.as_ref().map_or(0, |l| l.line), b.enabled, b.lost)).collect()
}

/// Breakpoints go where their line is after the program was built again, or are set aside.
#[test]
fn breakpoints_keep_their_line() {
    let dir = folder("rebuilt");
    let f = build_in(&dir, TEXT, false);
    let mut w = Window::new(&f);
    for name in ["lose", "look", "twice"] {
        let n = w.show_line(name);
        w.click_line(n);
        w.key(NONE, Key::F9);
    }
    let old = w.points();
    assert_eq!(old.len(), 4);
    drop(w);
    // Two lines more above, and one is another now.
    let text = TEXT.replace("static volatile", "// New.\nOUT int before(int n) { return n * 3; }\nstatic volatile").replace("touch(player->health); // @look", "touch(player->health + 1);");
    let f = build_in(&dir, &text, false);
    let again = |points: Vec<dbg::Breakpoint>| {
        let mut h = blank([1500.0, 940.0]);
        h.state_mut().debug.breakpoints = points;
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Window { h };
        w.settle();
        w.act(Action::Reveal(Shown::Source));
        w.settle();
        w
    };
    let mut w = again(old.clone());
    let new = w.points();
    let at = |all: &[dbg::Breakpoint], n: u32| all.iter().filter(|b| b.line.as_ref().is_some_and(|l| l.line == n)).cloned().collect::<Vec<_>>();
    let (lose, twice) = (at(&new, line("lose") + 2), at(&new, line("twice") + 2));
    assert_eq!((new.len(), lose.len(), twice.len()), (4, 1, 2), "{:?}", said(&new));
    assert!(lose.iter().chain(&twice).all(|b| b.enabled && !b.lost && !old.iter().any(|o| o.place == b.place)), "{:?}", said(&new));
    let lost: Vec<_> = new.iter().filter(|b| b.lost).collect();
    assert!(lost.len() == 1 && !lost[0].enabled && lost[0].line.as_ref().unwrap().line == line("look"), "{:?}", said(&new));
    let n = line("lose") + 2;
    let file = w.file();
    w.act(Action::Line { file, line: n });
    w.settle();
    assert!(w.says(n).contains("player->health -= taken") && w.says(n).ends_with("; 1 breakpoint"), "{}", w.says(n));
    drop(w);
    // When the line is back, so is its breakpoint.
    let f = build_in(&dir, TEXT, false);
    let w = again(new);
    assert!(w.points().iter().all(|b| b.enabled && !b.lost), "{:#?}", w.points());
    assert_eq!(w.points().len(), 4);

    // A file that was changed since is shown, and says so.
    drop(w);
    std::fs::write(f.path.with_file_name("source_ui.cpp"), format!("// New\n{TEXT}")).unwrap();
    let mut w = Window::new(&f);
    let at = w.exported("hit");
    w.act(Action::Goto(at));
    w.settle();
    assert!(w.shows("This file has changed since the program was built, lines may be off"));
    w.shot("changed");
}

/// Lines, files, variables and copied addresses, for whoever asks.
#[test]
fn others_can_ask() {
    let w = Window::new(&PLAIN);
    let d = w.doc();
    let base = d.image.as_ref().unwrap().base;
    let (lines, _) = source::lines(d, base + 0x1000).unwrap();
    let file = lines.file(&w.file()).unwrap();
    let rva = lines.of(file, line("lose"))[0].entries[0];
    let va = base + rva as u64;
    drop(w);

    let mut w = Window::new(&PLAIN);
    // Unknown for a frame, then there for good.
    source::line_at(w.doc(), va);
    w.settle();
    let at = source::line_at(w.doc(), va).unwrap();
    assert_eq!((at.line, &*at.text, at.short().as_str()), (line("lose"), "player->health -= taken; // @lose", &*format!("source_ui.cpp:{}", line("lose"))));
    assert_eq!(source::copied(w.doc(), va), format!("{va:X} source_ui.cpp:{}", line("lose")));
    let all: Vec<u64> = (0..60).map(|i| va + i).collect();
    all.iter().for_each(|v| drop(source::line_at(w.doc(), *v)));
    w.settle();
    let start = Instant::now();
    for _ in 0..100 {
        all.iter().for_each(|v| drop(source::line_at(w.doc(), *v)));
    }
    let each = start.elapsed() / 100;
    println!("line_at for a screen of 60 instructions: {each:?}");
    assert!(each < Duration::from_micros(500), "{each:?}");

    // Names for conditions, as the compiler of this build keeps them.
    let place = dbg::Place::Module("source_ui.exe".into(), rva as u64);
    let taken = source::variable(w.doc(), &place, "taken").unwrap();
    assert!(taken.starts_with("dword [rsp+") && taken.ends_with(']'), "{taken}");
    let player = source::variable(w.doc(), &place, "player").unwrap();
    assert!(player.starts_with("qword [rsp+"), "{player}");
    assert_eq!(source::variable(w.doc(), &place, "nobody"), None);
    // Names of stack slots, for the listing.
    let function = va - va % 16;
    let known = &w.doc().know;
    let hit = w.doc().image.as_ref().unwrap().symbols.iter().find(|s| s.name == "hit").unwrap().va;
    let slots = known.locals.as_ref().expect("the listing has names of variables").slots(hit);
    assert!(slots.iter().any(|s| s.1 == "taken"), "{function:X} {slots:?}");
}

/// Types of the user are read and changed in the same place.
#[test]
fn own_types_are_changed_here() {
    let mut w = Window::new(&PLAIN);
    w.act(Action::SetSource("struct Mine {\n    int first;\n    float second;\n};\n".into()));
    w.settle();
    w.act(Action::SetType(0x300, "Mine".into(), String::new()));
    w.settle();
    w.act(Action::Goto(0x304));
    w.settle();
    assert!(w.title().starts_with("Your types · Mine · source_ui+"), "{}", w.title());
    assert!(!w.says(3).is_empty());
    w.press("Change your types");
    w.shot("own");
    w.h.get_by_label("Your types").focus();
    w.h.step();
    w.h.event(Event::Text("struct Other { int x; };\n".into()));
    w.h.run_steps(60);
    w.settle();
    assert!(w.doc().project.source.contains("struct Other"), "{}", w.doc().project.source);
    w.press("Show the definition");
    assert!(w.title().starts_with("Your types · Mine"), "{}", w.title());
    assert!(find(&w, "float second;").2.starts_with("Line 3: "));
}

fn texts(w: &Window) -> Vec<u64> {
    w.h.state().panes.layout().groups().flat_map(|(_, g)| g.here()).filter(|p| p.view == Shown::Source).map(|p| p.id).collect()
}

/// A pinned text stays at its own place while the other one goes on.
#[test]
fn a_pinned_text_stays() {
    let mut w = Window::new(&PLAIN);
    w.show_line("lose");
    let of = |w: &Window, id| source::title(w.h.state(), &pane(&w.h, id));
    w.act(Action::Panes(Do::Pin));
    w.settle();
    let ids = texts(&w);
    println!("{ids:?} {:?}", ids.iter().map(|i| of(&w, *i)).collect::<Vec<_>>());
    let hero = w.global("hero");
    w.act(Action::Definition(source::Of::Bytes(hero)));
    w.settle();
    let ids = texts(&w);
    let titles: Vec<String> = ids.iter().map(|i| of(&w, *i)).collect();
    println!("{titles:?}");
    assert!(titles.iter().any(|t| t == "source_ui.cpp") && titles.iter().any(|t| t.starts_with("source_ui.cpp · Player")), "{titles:?}");
}

// ---------------------------------------------------------------- What one looks at stays in view

impl Window {
    fn sees(&self, n: u32) -> bool {
        // Rows are there for screen readers as far as a part of them can be seen.
        self.row(n).is_some()
    }
    /// Turn the wheel over the text.
    fn wheel(&mut self, y: f32) {
        let over = self.h.get_by_label("Source text").rect().center();
        self.h.hover_at(over);
        self.h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, y), phase: TouchPhase::Move, source: MouseWheelSource::Unknown, modifiers: NONE });
        self.h.run_steps(20);
    }
    /// Where the values of the lines that can be seen are, by line.
    fn values_at(&self) -> Vec<(String, f32)> {
        let text = self.h.get_by_label("Source text").rect();
        let rows = self.h.query_all_by_label_contains(";; ").filter_map(|n| Some((words(&n)?, n.rect()))).filter(|(l, r)| l.starts_with("Line ") && text.contains_rect(*r));
        rows.map(|(l, r)| (l, self.value_at(r).x)).collect()
    }
}

/// After a short text a long one stays where it was opened, and does not glide back to its beginning.
#[test]
fn a_long_text_stays_where_it_opens() {
    let mut w = Window::new(&PLAIN);
    w.show_line("play_last");
    w.act(Action::Goto(0x3C));
    w.settle();
    w.h.run_steps(100);
    let title = w.title();
    assert!(title.contains("IMAGE_DOS_HEADER"), "{title}");
    find(&w, "e_lfanew;");
}

/// A field of another structure in the same file is shown with the structure around it, not at the edge.
#[test]
fn another_structure_of_the_same_file_has_its_context() {
    let (mut w, nt) = with_own();
    let optional = { let v = w.doc().buffer.view(); v.byte(nt + 20).unwrap() as u64 | (v.byte(nt + 21).unwrap() as u64) << 8 };
    w.act(Action::Goto(nt + 24 + 16));
    w.settle();
    find(&w, "AddressOfEntryPoint;");
    w.act(Action::Goto(nt + 24 + optional));
    w.settle();
    assert!(w.title().contains("IMAGE_SECTION_HEADER"), "{}", w.title());
    let first = find(&w, "Name[IMAGE_SIZEOF_SHORT_NAME];").1;
    let last = find(&w, "DWORD   Characteristics;").1;
    let text = w.h.get_by_label("Source text").rect();
    assert!(text.contains_rect(first) && text.contains_rect(last), "{first:?} {last:?} in {text:?}");
}

/// Values stand in one column, wherever one scrolls to.
#[test]
fn values_keep_their_column() {
    let (mut w, nt) = with_own();
    w.act(Action::Goto(nt + 24));
    // With room for the whole column.
    w.act(Action::Panes(Do::Fill));
    w.settle();
    let mut all: HashMap<String, f32> = HashMap::new();
    for i in 0..8 {
        for (line, x) in w.values_at() {
            let was = *all.entry(line.clone()).or_insert(x);
            assert!((was - x).abs() < 1.0, "after {i} turns of the wheel the value of {line} went from {was} to {x}");
        }
        w.wheel(-60.0);
    }
    assert!(all.len() > 20, "{all:?}");
}

/// Lines of thousands of characters cost what can be seen of them.
#[test]
fn long_lines_are_drawn_in_part() {
    let row = format!("static const int table[] = {{{}}};", (0..5_000).map(|i| i.to_string()).collect::<Vec<_>>().join(", "));
    let names: String = (0..30).map(|i| row.replace("table", &format!("table{i}")) + "\n").collect();
    let f = build_in(&folder("long"), &format!("{names}{TEXT}"), false);
    let mut w = Window::new(&f);
    let n = line("reduce_first") + 30;
    let file = w.file();
    w.act(Action::Line { file: file.clone(), line: n });
    w.settle();
    let time = |w: &mut Window| {
        let start = Instant::now();
        w.h.run_steps(20);
        start.elapsed() / 20
    };
    let short = time(&mut w);
    w.act(Action::Line { file, line: 12 });
    w.settle();
    assert!(w.sees(12));
    let long = time(&mut w);
    println!("a frame of short lines {short:?}, of long ones {long:?}");
    assert!(long < short * 4 + Duration::from_millis(4), "a frame takes {long:?} instead of {short:?}");
    // The end of such a line is where it belongs, and the caret gets there.
    let r = w.row(12).unwrap();
    w.click(pos2(r.left() + 100.0, r.center().y), NONE);
    w.key(NONE, Key::End);
    w.shot("long");
    // Of such a line the first 4,096 characters are shown, and a sign that there are more.
    let parts: Vec<usize> = painted(&w.h).iter().filter(|t| t.len() > 100 && t.ends_with('…')).map(String::len).collect();
    assert!(parts.len() > 20 && parts.iter().all(|l| *l < 600), "{parts:?}");
}

/// Who asks for the line of the caret wants to see it, though the caret stays.
#[test]
fn the_line_of_the_caret_is_shown_when_asked_for() {
    let mut w = Window::new(&PLAIN);
    let call = w.show_line("call");
    w.wheel(3_000.0);
    assert!(!w.sees(call), "{}", w.title());
    w.show_line("call");
    assert!(w.sees(call));
}

/// So does the text of a program that comes to the same line again.
#[test]
fn the_same_line_comes_into_view_again() {
    let f = &*PLAIN;
    let mut w = Window::new(f);
    w.h.set_size(vec2(1500.0, 420.0));
    w.settle();
    let call = w.show_line("call");
    w.click_line(call);
    w.key(NONE, Key::F9);
    w.launch(f);
    assert_eq!(w.arrow(), call);
    w.wheel(3_000.0);
    assert!(!w.sees(call), "{}", w.title());
    w.next(NONE, Key::F5);
    assert_eq!(w.arrow(), call);
}

// ---------------------------------------------------------------- What stands at a place

/// Structures between code are what the user or the file says they are, and not code without lines.
#[test]
fn structures_in_code_are_shown() {
    let mut w = Window::new(&PLAIN);
    let hit = w.exported("hit");
    w.act(Action::SetType(hit, "Player".into(), String::new()));
    w.settle();
    w.act(Action::Goto(hit + 0x10));
    w.settle();
    assert!(w.title().starts_with("source_ui.cpp · Player · source_ui+"), "{}", w.title());
    // Around it there is code as ever.
    let play = w.exported("play");
    w.act(Action::Goto(play));
    w.settle();
    assert_eq!(w.title(), "source_ui.cpp · play");
}

/// Elements of a table of plain values say which one they are and lead to the next.
#[test]
fn elements_of_a_table_have_siblings() {
    let (mut w, _) = with_own();
    let table = {
        let d = w.doc();
        let all = d.know.marks.all().iter();
        let m = all.filter(|m| hexed::re::types::read::name(&m.ty).starts_with("IMAGE_THUNK_DATA")).max_by_key(|m| m.range.end - m.range.start).expect("a table of imports");
        m.range.clone()
    };
    w.act(Action::Goto(table.start + 8));
    w.settle();
    let of = (table.end - table.start) / 8;
    assert!(w.title().contains(" · [1] of ") , "{} for {of}", w.title());
    w.press("Next one");
    assert_eq!(w.doc().view.cursor, table.start + 16);
    assert!(w.title().contains(" · [2] of "), "{}", w.title());
}

/// A pinned text stays on its instance while the program goes on, also when its memory is laid out anew.
#[test]
fn a_pinned_instance_stays_while_the_program_runs() {
    let f = &*PLAIN;
    let mut w = Window::new(f);
    let grow = w.show_line("grow");
    w.click_line(grow);
    w.key(NONE, Key::F9);
    w.launch(f);
    assert_eq!(w.arrow(), grow);
    let hero = {
        let i = w.h.state().docs.iter().find(|d| d.live.is_none()).unwrap().image.clone().unwrap();
        i.symbols.iter().find(|s| s.name == "hero").unwrap().va - i.base + w.view().modules.iter().find(|m| m.name.eq_ignore_ascii_case("source_ui.exe")).unwrap().base
    };
    let at = |w: &Window| w.doc().live.as_ref().unwrap().layout.offset(hero).unwrap();
    w.act(Action::Definition(source::Of::Bytes(at(&w))));
    w.settle();
    let title = w.title();
    assert!(title.starts_with("source_ui.cpp · Player · source_ui+"), "{title}");
    w.act(Action::Panes(Do::Pin));
    w.settle();
    let pinned = texts(&w).into_iter().find(|i| *i != Shown::Source.id()).expect("a pinned text");
    let of = |w: &Window, id| source::title(w.h.state(), &pane(&w.h, id));
    assert_eq!(of(&w, pinned), title);
    let old = at(&w);
    w.h.state_mut().source.last = true;
    w.act(Action::Run(Cmd::StepOver));
    w.until("the step", |w| w.view().stopped() && w.view().stop > 1 && w.view().threads.iter().any(|t| t.id == w.view().thread));
    w.settle();
    w.act(Action::Run(Cmd::StepOver));
    w.settle();
    assert_ne!(at(&w), old, "the memory is laid out as before, which proves nothing");
    assert_eq!(of(&w, pinned), title);
}

/// A name means the variable of the function it stands in, not one elsewhere with the same name.
#[test]
fn a_variable_hides_a_global_of_its_name() {
    let mut w = Window::new(&PLAIN);
    // Also where it is defined, just above that function.
    for name in ["global", "level"] {
        let n = w.show_line(name);
        let p = w.word(n, "level", true);
        w.hover(p);
        assert!(w.shows("77 (0x4D)"), "{name}: {:?}", painted(&w.h));
    }
    let n = w.show_line("shadowed");
    // The card lies over this line, and stays as long as the pointer is on it.
    w.hover(pos2(5.0, 5.0));
    let p = w.word(n, "level", true);
    w.hover(p);
    assert!(w.shows("A variable of shadow, which is not running"), "{:?}", painted(&w.h));
    assert!(!w.shows("77 (0x4D)"), "{:?}", painted(&w.h));
}

/// Of many functions inside each other the ones that matter are there, and the others behind a button.
#[test]
fn many_callers_fit_in_the_row() {
    let mut w = Window::new(&OPTIMISED);
    let at = {
        let d = w.doc();
        let base = d.image.as_ref().unwrap().base;
        let (lines, _) = source::lines(d, base + 0x1000).unwrap();
        let file = lines.file(&w.file()).unwrap();
        let rva = lines.of(file, line("deepest"))[0].entries[0];
        d.image.as_ref().unwrap().va_to_offset(base + rva as u64).unwrap()
    };
    w.act(Action::Goto(at));
    w.settle();
    w.shot("callers");
    let text = w.h.get_by_label("Source text").rect();
    let all: Vec<(String, Rect)> = w.h.query_all_by_role(Role::Button).filter_map(|n| Some((n.accesskit_node().label()?, n.rect()))).filter(|(l, _)| l.contains(" at source_ui.cpp:") || l.contains(" at winnt.h:") || l.ends_with(" more callers")).collect();
    println!("{all:?} in {text:?}");
    assert!(all.iter().all(|(_, r)| r.right() <= text.right() + 1.0), "{all:?} in {text:?}");
    assert!(!all[0].0.ends_with("callers") && all.last().unwrap().0.starts_with("deep at"), "{all:?}");
    assert!(all.iter().any(|(l, _)| *l == format!("descend at source_ui.cpp:{}", line("deepest"))), "what is shown is not there: {all:?}");
    let more = all.iter().find(|(l, _)| l.ends_with(" more callers")).expect("a button for the others").0.clone();
    w.press(&more);
    w.shot("callers-more");
    // One in the middle, which then has its place in the row.
    let entry = format!("source_ui.cpp:{} · descend", line("deepest") - 1);
    let at = w.h.query_all_by_label(&entry).nth(3).unwrap().rect().center();
    w.click(at, NONE);
    assert_eq!(w.title(), "source_ui.cpp · descend");
    assert!(w.h.query_all_by_label(&format!("descend at source_ui.cpp:{}", line("deepest") - 1)).next().is_some());
    assert_eq!(w.h.query_all_by_label_contains(" more callers").count(), 2);
    w.shot("callers-middle");
}

// ---------------------------------------------------------------- Breakpoints and lines

/// A breakpoint inside a line is seen there, and the same key takes it away again.
#[test]
fn a_breakpoint_inside_a_line_belongs_to_it() {
    let mut w = Window::new(&PLAIN);
    let (n, rva) = {
        let d = w.doc();
        let base = d.image.as_ref().unwrap().base;
        let (lines, _) = source::lines(d, base + 0x1000).unwrap();
        let file = lines.file(&w.file()).unwrap();
        let code = &lines.of(file, line("lose"))[0];
        (line("lose"), code.entries[0] as u64)
    };
    let second = {
        let d = w.doc();
        let base = d.image.as_ref().unwrap().base;
        // The next instruction: this one is `mov rax, [rsp+40h]`.
        let _ = base;
        rva + 5
    };
    w.h.state_mut().debug.breakpoints.push(dbg::Breakpoint::at(dbg::Place::Module("source_ui.exe".into(), second)));
    w.settle();
    w.show_line("lose");
    assert!(w.says(n).ends_with("; 1 breakpoint"), "{}", w.says(n));
    w.click_line(n);
    w.key(NONE, Key::F9);
    assert!(w.points().is_empty(), "{:?}", w.points());
    assert!(!w.says(n).contains("breakpoint"), "{}", w.says(n));
}

/// Running to a line that became several places leaves nothing behind at the others.
#[test]
fn running_to_a_line_leaves_nothing_behind() {
    let f = &*OPTIMISED;
    let mut w = Window::new(f);
    let first = w.show_line("reduce");
    w.click_line(first);
    w.key(NONE, Key::F9);
    w.launch(f);
    w.show_line("reduce");
    w.click_line(first);
    w.key(NONE, Key::F9);
    assert!(w.points().is_empty());
    let twice = w.show_line("twice");
    w.click_line(twice);
    w.next(CTRL, Key::F10);
    assert_eq!(w.arrow(), twice);
    assert!(w.points().is_empty(), "{:?}", w.points());
    w.next(NONE, Key::F5);
    assert!(!w.view().alive(), "it stopped again: {:?}", w.view().status);
}

/// A program that was built again while its file is still shown is started with its breakpoints on their
/// lines, not where these were.
#[test]
fn a_program_that_was_built_again_stops_on_its_lines() {
    let dir = folder("between");
    let f = build_in(&dir, TEXT, false);
    let mut w = Window::new(&f);
    let n = w.show_line("lose");
    w.click_line(n);
    w.key(NONE, Key::F9);
    w.launch(&f);
    assert_eq!(w.arrow(), n);
    w.act(Action::Run(Cmd::DebugStop));
    w.until("the end", |w| w.h.state().debug.view().is_none_or(|v| !v.alive()));
    w.settle();
    let old = w.points();
    // The file is not held by anything once its program has ended, but that takes a moment.
    std::thread::sleep(Duration::from_millis(300));
    build_in(&dir, &TEXT.replace("static volatile", "// New.\nOUT int before(int n) {\n    n += 2;\n    return n * 3;\n}\nstatic volatile"), false);
    w.act(Action::Run(Cmd::DebugRestart));
    w.until("the breakpoint", |w| w.h.state().debug.view().is_some_and(|v| v.stopped() || !v.alive()) && !w.h.state().busy());
    w.settle();
    let new = w.points();
    assert_eq!(new.iter().map(|b| b.line.as_ref().map(|l| l.line)).collect::<Vec<_>>(), [Some(n + 5)], "{:?} was {:?}", said(&new), said(&old));
    assert_ne!(new[0].place, old[0].place);
    assert!(matches!(w.view().status, Status::Stopped(Reason::Breakpoint(_))), "{:?}", w.view().status);
    assert_eq!(w.arrow(), n + 5);
}

/// The file the user has picked is opened, however its path is spelled.
#[test]
fn a_picked_file_is_opened() {
    let mut w = Window::new(&PLAIN);
    let gone = w.exported("gone");
    w.act(Action::Goto(gone));
    w.settle();
    // Without a text the code is what is shown, and the page that says so is behind it.
    assert_eq!(w.title(), "");
    w.act(Action::Reveal(Shown::Source));
    w.settle();
    let dir = folder("picked");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("gone.cpp");
    std::fs::write(&file, "one\n\n\n\n\n\nOUT int gone(int n) { touch(n); return n + 2; }\n").unwrap();
    let spelled = std::fs::canonicalize(&file).unwrap();
    assert!(spelled.to_string_lossy().starts_with(r"\\?\"));
    let (id, ctx) = (w.doc().id, w.h.ctx.clone());
    source::found(w.h.state_mut(), &ctx, id, "C:\\nowhere\\gone.cpp", &spelled);
    w.settle();
    assert_eq!(w.title(), "gone.cpp · gone");
}

// ---------------------------------------------------------------- By keyboard

/// Fields are gone through, read and changed without the mouse.
#[test]
fn fields_by_keyboard() {
    let mut w = Window::new(&PLAIN);
    let hero = w.global("hero");
    w.act(Action::Goto(hero + 0x10));
    w.settle();
    let (n, ..) = find(&w, "int health;");
    let p = w.word(n, "health", false);
    w.click(p, NONE);
    assert_eq!(w.doc().focus(), hero + 0x10..hero + 0x14);
    w.key(NONE, Key::ArrowDown);
    assert_eq!(w.doc().focus(), hero + 0x14..hero + 0x18);
    assert!(w.title().contains("· Player ·"), "{}", w.title());
    w.key(NONE, Key::Space);
    assert!(w.shows("offset 14, 4 bytes"), "{:?}", painted(&w.h));
    w.shot("peek");
    w.key(NONE, Key::Escape);
    assert!(!w.shows("offset 14, 4 bytes"));
    w.key(NONE, Key::F2);
    w.h.event(Event::Text("55".into()));
    w.h.run_steps(2);
    w.h.key_press(Key::Enter);
    w.settle();
    assert_eq!(w.doc().buffer.view().slice(hero + 0x14..hero + 0x18).to_vec(), [55, 0, 0, 0]);
    // The keys are in the text again.
    w.key(NONE, Key::ArrowUp);
    assert_eq!(w.doc().focus(), hero + 0x10..hero + 0x14);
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
    let mut w = Window::new(&PLAIN);
    let n = w.show_line("call");
    w.act(Action::Panes(Do::Fill));
    w.settle();
    for (size, tail) in [([1500.0, 900.0], ""), ([760.0, 560.0], "-small")] {
        w.h.set_size(vec2(size[0], size[1]));
        w.settle();
        w.show_line("call");
        let p = pos2(w.row(n).unwrap().left() + 100.0, w.row(n).unwrap().center().y);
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
        let places: Vec<_> = ["Find references", "Rename", "Add note", "Add bookmark", "Explain", "Breakpoint", "Copy"].iter().filter_map(|o| all.iter().position(|a| a.starts_with(o))).collect();
        assert!(places.len() >= 3 && places.is_sorted() && all.len() <= 14, "{all:?}");
        assert!(w.h.get_by_label("Copy address").rect().bottom() <= size[1]);
        w.key(NONE, Key::Escape);
        w.key(NONE, Key::Escape);
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleA(name: *const std::ffi::c_char) -> *const std::ffi::c_void;
    fn GetProcAddress(module: *const std::ffi::c_void, name: *const std::ffi::c_char) -> *const std::ffi::c_void;
}

/// `library!function` leads to where Windows says that the function is, from "Find anything" and from the filter of
/// the names, whichever file is in front. Many a function of kernel32 is really one of another library.
#[test]
fn functions_are_found_by_the_name_of_their_library() {
    let f = &*PLAIN;
    let mut w = Window::new(f);
    let call = w.show_line("call");
    w.click_line(call);
    w.key(NONE, Key::F9);
    w.launch(f);
    // The libraries of Windows are at one place in all programs.
    let real = |library: &std::ffi::CStr, name: &std::ffi::CStr| unsafe { GetProcAddress(GetModuleHandleA(library.as_ptr()), name.as_ptr()) as u64 };
    let (heap, write) = (real(c"kernel32.dll", c"HeapAlloc"), real(c"ntdll.dll", c"NtWriteFile"));
    assert!(real(c"ntdll.dll", c"RtlAllocateHeap") == heap && write != 0);
    let file = w.h.state().docs.iter().position(|d| d.live.is_none()).unwrap();
    let at = |w: &Window| w.doc().live.as_ref().and_then(|_| w.doc().va(w.doc().view.cursor));
    for (text, to) in [("kernel32.dll!HeapAlloc", heap), ("KERNEL32!heapalloc", heap), ("ntdll.dll!NtWriteFile", write)] {
        for palette in [true, false] {
            for from_file in [true, false] {
                w.act(Action::GotoAddress(w.view().ip().unwrap()));
                if from_file {
                    w.act(Action::Activate(file));
                }
                w.settle();
                assert_ne!(at(&w), Some(to));
                if palette {
                    w.act(Action::Run(Cmd::Palette));
                } else {
                    window::bring(&mut w.h, Panel::Symbols);
                    w.settle();
                    w.h.ctx.memory_mut(|m| m.request_focus(eframe::egui::Id::unique("symbol-filter")));
                }
                w.settle();
                w.h.key_press_modifiers(CTRL, Key::A);
                w.h.event(Event::Text(text.into()));
                w.settle();
                if text.contains("HeapAlloc") {
                    w.shot(&format!("library-{}-{}", if palette { "find" } else { "symbols" }, if from_file { "file" } else { "memory" }));
                }
                w.key(NONE, Key::Enter);
                assert_eq!(at(&w), Some(to), "{text}, palette {palette}, from the file {from_file}: {:?}", w.h.state().messages());
            }
        }
    }
    // What is not there is said.
    for (text, why) in [("never.dll!Anything", "never.dll is not loaded"), ("kernel32.dll!NoSuchThing", "kernel32.dll has no function called NoSuchThing")] {
        w.act(Action::Run(Cmd::Palette));
        w.settle();
        w.h.event(Event::Text(text.into()));
        w.settle();
        w.shot(if text.starts_with('n') { "library-missing" } else { "library-without" });
        assert!(w.h.query_all_by_label_contains(why).next().is_some(), "{text}");
        w.key(NONE, Key::Escape);
        w.key(NONE, Key::Escape);
    }
}
