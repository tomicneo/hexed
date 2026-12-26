//! Values in the words of the program: the view Variables, conditions and logs, cards, and what is
//! typed over.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod way;
mod window;

use egui_kittest::Harness;
use hexed::ui::panes::Do;
use std::{ffi::OsString, sync::LazyLock};
use way::*;

/// The C++ project, built once without optimising and once with it.
static BUILT: LazyLock<[PathBuf; 2]> = LazyLock::new(|| [false, true].map(|fast| make(&project("game", if fast { "values-fast" } else { "values" }), fast).unwrap()));
static CRAB: LazyLock<PathBuf> = LazyLock::new(|| {
    let root = project("crab", "values-crab");
    let _turn = turn();
    let mut cargo = Command::new(env!("CARGO"));
    cargo.current_dir(&root).args(["build", "--offline"]).env("CARGO_TARGET_DIR", root.join("target")).env("CARGO_BUILD_JOBS", "2").env_remove("RUSTFLAGS");
    let out = cargo.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    root.join("target/debug/crab.exe")
});

/// One where the same names mean different things, with a library, linked bit by bit as Visual Studio does.
static WORDS: LazyLock<PathBuf> = LazyLock::new(|| words_in("values-words"));

fn words_in(name: &str) -> PathBuf {
    let r = project("words", name);
    let out = r.join("build/Debug");
    std::fs::create_dir_all(&out).unwrap();
    let src = |f: &str| r.join(f).to_string_lossy().into_owned();
    cl(&out, &["/Od", "/LD", &src("lib/lib.cpp"), "/Fe:wordlib.dll", "/Fdlib-obj.pdb", "/link", "/INCREMENTAL"]).unwrap();
    cl(&out, &["/Od", &src("src/main.cpp"), &src("src/a.cpp"), &src("src/b.cpp"), "/Fdobj.pdb", "/Fe:words.exe", "/link", "wordlib.lib", "/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL"]).unwrap();
    out.join("words.exe")
}

fn root(exe: &Path) -> &Path {
    exe.ancestors().nth(3).unwrap()
}

/// The line with a mark, in the file of the project.
fn mark(exe: &Path, file: &str, name: &str) -> (String, u32) {
    let path = root(exe).join(file);
    (path.to_string_lossy().replace('/', "\\"), line(&path, name))
}

const TALL: [f32; 2] = [1920.0, 2400.0];

impl Window {
    /// As `hexed /debugexe` in the folder of the sources, in a window of so many pixels.
    fn of(exe: &Path, size: [f32; 2]) -> Self {
        let h = Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu();
        let mut w = Self { h: h.build_eframe(|cc| hexed::ui::App::new(cc)) };
        let ctx = w.h.ctx.clone();
        let words: Vec<OsString> = vec!["/debugexe".into(), exe.strip_prefix(root(exe)).unwrap().into()];
        source::begin(w.h.state_mut(), &ctx, &words, root(exe));
        w.settle();
        let program = w.doc().buffer.path.clone().unwrap();
        w.h.state_mut().settings.launches.get_mut(&program).unwrap().windowless = true;
        w
    }
    /// The same, stopped at a line with a mark for the first time.
    fn at(exe: &Path, file: &str, name: &str, size: [f32; 2]) -> Self {
        let mut w = Self::of(exe, size);
        let (file, n) = mark(exe, file, name);
        w.stop_at(&file, n);
        w.go();
        w.to(name);
        if size == TALL {
            w.act(Action::Reveal(Shown::Variables));
            w.act(Action::Panes(Do::Fill));
            w.settle();
        }
        w
    }
    #[track_caller]
    fn go(&mut self) {
        self.h.key_press(Key::F5);
        self.h.run_steps(3);
        self.until("a stop", |w| w.h.state().debug.view().is_some_and(|v| v.stopped() || !v.alive()));
        self.settle();
    }
    /// Go on until the arrow is at a line with this mark.
    #[track_caller]
    fn to(&mut self, name: &str) {
        for _ in 0..5 {
            if self.arrow().contains(&format!("@{name}")) {
                return;
            }
            self.next(NONE, Key::F5);
        }
        panic!("not at {name} but at {}", self.arrow());
    }
    /// The rows of Variables from top to bottom, and where they are.
    fn places(&self) -> Vec<(String, Rect)> {
        let head = self.h.query_all_by_label("Here").map(|n| n.rect()).find(|r| r.width() > 100.0);
        let Some(head) = head.or_else(|| self.h.query_by_label("Watch a value").map(|n| Rect::from_min_max(pos2(0.0, 0.0), n.rect().max + vec2(16.0, 0.0)))) else { return vec![] };
        let near = |r: Rect| (r.width() - head.width()).abs() < 1.0 && (r.left() - head.left()).abs() < 1.0 && r.height() < 24.0;
        let mut all: Vec<(String, Rect)> = self.h.query_all_by(|_| true).filter_map(|n| Some((n.accesskit_node().label().or(n.accesskit_node().value())?, n.rect()))).filter(|(_, r)| near(*r)).collect();
        all.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        all
    }
    fn values(&self) -> Vec<String> {
        self.places().into_iter().map(|r| r.0).collect()
    }
    /// The last row that begins so: what is used here stands above all the variables.
    #[track_caller]
    fn place(&self, begins: &str) -> Rect {
        self.places().into_iter().rfind(|r| r.0.starts_with(begins)).unwrap_or_else(|| panic!("no {begins} in {:#?}", self.values())).1
    }
    #[track_caller]
    fn value(&self, name: &str) -> String {
        self.values().into_iter().rfind(|r| r.starts_with(&format!("{name} "))).unwrap_or_else(|| panic!("no {name} in {:#?}", self.values()))[name.len() + 1..].into()
    }
    /// Open or close a row as the keyboard does it.
    fn turn(&mut self, begins: &str, key: Key) {
        let r = self.place(begins);
        self.click(pos2(r.center().x, r.center().y));
        self.key(NONE, key);
    }
    fn twice(&mut self, p: Pos2) {
        self.h.event(Event::PointerMoved(p));
        self.h.step();
        for pressed in [true, false, true, false] {
            self.h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: NONE });
            self.h.step();
        }
        self.settle();
    }
    /// Type over a field that has the keyboard, or into it.
    fn write(&mut self, text: &str) {
        self.h.key_press_modifiers(CTRL, Key::A);
        self.h.step();
        self.h.event(Event::Text(text.into()));
        self.h.run_steps(4);
    }
    fn logged(&self) -> Vec<String> {
        let j = &self.h.state().debug.told.journal;
        j.rows().filter(|e| matches!(e.what, dbg::What::Logged { .. })).map(|e| j.line(e)).collect()
    }
    /// As it is kept with the program's file.
    fn kept(&self) -> Vec<String> {
        self.h.state().debug.kept.lines.iter().map(|l| l.text.clone()).collect()
    }
    fn wait(&self) -> Duration {
        self.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap()
    }
}

// ---------------------------------------------------------------- What is shown

#[test]
fn every_member_reads_as_the_program_means_it() {
    every_member(&BUILT[0]);
}

#[test]
fn every_member_of_a_32_bit_program() {
    every_member(&make_for(X86, &project("game", "values-x86"), false).unwrap());
}

fn every_member(exe: &Path) {
    let mut w = Window::at(exe, "src/main.cpp", "last", TALL);
    let first = w.values();
    // The line where it stands and the one before come first.
    assert_eq!(first[0], "Used here", "{first:#?}");
    assert_eq!((&*w.value("argc"), &*w.value("count"), &*w.value("both"), &*w.value("mode")), ("1", "400", "403", "\"none\""));
    assert!(w.value("hero").starts_with("\"Ada\", health 90"), "{}", w.value("hero"));
    w.turn("hero ", Key::ArrowRight);
    assert_eq!((&*w.value("name"), &*w.value("health"), &*w.value("scores"), &*w.value("mood"), &*w.value("armor")), ("\"Ada\"", "90", "empty", "Calm", "none"), "{:#?}", w.values());
    // How it lies in memory comes last, for a container as well.
    w.turn("name ", Key::ArrowRight);
    assert!(w.values().iter().any(|v| v.starts_with("as it is stored")), "{:#?}", w.values());
    let open = w.values().len();
    w.turn("hero ", Key::ArrowLeft);
    assert_eq!(w.values(), first, "closed again, it is as before, from {open}");
    // A global variable is kept in the same words.
    w.act(Action::Keep("\"world\"".into()));
    w.settle();
    w.turn("world ", Key::ArrowRight);
    let all = w.values();
    let at = all.iter().rposition(|v| v.starts_with("world ")).unwrap();
    say!("{:#?}", &all[at..]);
    w.turn("players ", Key::ArrowRight);
    w.turn("[1] ", Key::ArrowRight);
    assert_eq!(w.value("name"), "\"A name that is far too long to be kept inside of the string itself\"");
    assert_eq!((&*w.value("health"), &*w.value("mood")), ("2", "Angry"), "{:#?}", w.values());
    w.turn("scores ", Key::ArrowRight);
    assert_eq!((&*w.value("[0]"), &*w.value("[2]")), ("4", "6"));
    w.turn("kills ", Key::ArrowRight);
    assert_eq!(w.value("\"Ada\""), "90", "{:#?}", w.values());
    assert!(w.values().iter().any(|v| v.starts_with("first ") && v.contains("403")), "{:#?}", w.values());
    w.end();
}

#[test]
fn optimised_code_says_what_is_known_and_why_the_rest_is_not() {
    let mut w = Window::at(&BUILT[1], "src/main.cpp", "assigned", TALL);
    let all = w.values();
    say!("{all:#?}");
    for (name, right) in [("count", "400"), ("both", "403")] {
        let v = w.value(name);
        assert!(v == right || v.parse::<i64>().is_err(), "{name} is {v}");
    }
    w.end();
}

#[test]
fn rust_reads_as_rust() {
    let mut w = Window::at(&CRAB, "src/main.rs", "look", TALL);
    say!("{:#?}", w.values());
    assert!(w.value("near").ends_with("7"), "{}", w.value("near"));
    assert!(w.value("far").contains("\"far\""), "{}", w.value("far"));
    w.turn("world ", Key::ArrowRight);
    assert_eq!(w.value("title"), "\"Crab\"", "{:#?}", w.values());
    w.turn("people ", Key::ArrowRight);
    w.turn("[1] ", Key::ArrowRight);
    assert_eq!((&*w.value("name"), &*w.value("health")), ("\"Corro\"", "12"));
    w.turn("kills ", Key::ArrowRight);
    assert_eq!(w.value("\"Ferris\""), "3", "{:#?}", w.values());
    w.end();
}

/// What the line did is seen, in a row that is closed as well.
#[test]
fn what_has_changed_is_marked_once() {
    let mut w = Window::at(&BUILT[0], "src/main.cpp", "assigned", [1920.0, 1080.0]);
    w.act(Action::Keep("\"world.first\"".into()));
    w.settle();
    assert_eq!(w.value("world.first->health"), "90");
    w.next(NONE, Key::F10);
    assert_eq!(w.value("world.first->health"), "403");
    let pink = |w: &Window| {
        fn of(s: &Shape, out: &mut Vec<String>) {
            match s {
                Shape::Text(t) if t.override_text_color.unwrap_or(t.galley.job.sections.first().map_or(t.fallback_color, |s| s.format.color)) == hexed::ui::theme::MOVED() => out.push(t.galley.text().into()),
                Shape::Vec(v) => v.iter().for_each(|s| of(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        w.h.output().shapes.iter().for_each(|s| of(&s.shape, &mut out));
        out
    };
    let marked = pink(&w);
    assert!(marked.iter().any(|t| t == "world.first->health") && marked.iter().any(|t| t == "world.first") && !marked.iter().any(|t| t == "hero" || t == "both"), "{marked:?}");
    w.next(NONE, Key::F10);
    assert!(!pink(&w).iter().any(|t| t.starts_with("world.first")), "{:?}", pink(&w));
    w.end();
}

// ---------------------------------------------------------------- What is done with it

#[test]
fn a_changed_value_is_what_the_program_goes_on_with() {
    let mut w = Window::at(&BUILT[0], "src/main.cpp", "assigned", [1920.0, 1080.0]);
    let r = w.place("both ");
    w.twice(r.center());
    w.write("-77");
    w.key(NONE, Key::Enter);
    w.until("the new value", |w| w.value("both") == "-77");
    // By the keyboard as well, and a mistake is not taken.
    w.turn("count ", Key::F2);
    w.write("many");
    w.key(NONE, Key::Enter);
    assert!(!w.values().iter().any(|v| v.starts_with("count many")));
    w.key(NONE, Key::Escape);
    assert_eq!(w.value("count"), "400");
    w.next(NONE, Key::F10);
    assert_eq!(w.value("world.first->health"), "-77");
    // One of a list of names, by its name.
    w.turn("hero ", Key::ArrowRight);
    w.turn("mood ", Key::F2);
    w.write("Angry");
    w.key(NONE, Key::Enter);
    w.until("the new mood", |w| w.value("mood") == "Angry");
    // Looking back there is nothing to change.
    let before = w.values();
    w.act(Action::Run(Cmd::LookBack));
    w.settle();
    // One stop back it is as the program had left it. What was on the heap is not known, and is not made up.
    assert_eq!((&*w.value("both"), &*w.value("mood")), ("403", "Calm"), "{:#?} before {before:#?}", w.values());
    let old = w.values().into_iter().find(|v| v.starts_with("world.first->health "));
    assert!(old.as_deref().is_none_or(|v| v.ends_with("90") || v.contains("Not known as it was then")), "{old:?}");
    assert!(w.value("argv").ends_with(", not known as it was then"), "{}", w.value("argv"));
    w.turn("both ", Key::F2);
    w.shot("looking-back");
    assert!(w.h.state().messages().iter().any(|m| format!("{m:?}").to_lowercase().contains("now")), "{:?}", w.h.state().messages());
    w.end();
}

/// The menu leads on from a value: to its bytes, its type, and to who changes it.
#[test]
fn a_value_leads_on() {
    let mut w = Window::at(&BUILT[0], "src/main.cpp", "loop", [1920.0, 1080.0]);
    let own = |w: &Window| w.view().breakpoints.iter().filter(|b| !b.spec.quiet && matches!(b.spec.trigger, dbg::Trigger::Write(4))).map(|b| b.spec.clone()).collect::<Vec<_>>();
    w.turn("count ", Key::F9);
    assert_eq!(own(&w).len(), 1, "{:?} {:?}", w.points(), w.h.state().messages());
    let at = w.view().breakpoints.iter().find_map(|b| b.address.filter(|_| matches!(b.spec.trigger, dbg::Trigger::Write(4)))).unwrap();
    w.turn("count ", Key::F9);
    assert!(own(&w).is_empty());
    // One that only counts at the same place, for a question of the classes, is not the user's. It makes room for
    // his, which tells as much, and comes back after that.
    w.act(Action::Class(hexed::ui::classes::Act::Open { at: format!("{at:X}"), ty: "int".into() }));
    w.act(Action::Reveal(Shown::Classes));
    w.settle();
    w.h.state_mut().classes.pane.focus = Some(hexed::ui::classes::model::Key("0".into()));
    w.act(Action::Run(Cmd::WhoWrites));
    let counts = |w: &Window| w.view().breakpoints.iter().filter(|b| b.spec.quiet).count();
    w.until("the one that counts", |w| counts(w) == 1);
    assert!(own(&w).is_empty() && w.h.state().debug.breakpoints.iter().all(|b| !b.quiet));
    w.act(Action::Reveal(Shown::Variables));
    w.settle();
    w.turn("count ", Key::F9);
    w.until("the user's alone", |w| counts(w) == 0);
    assert_eq!(own(&w).len(), 1, "{:?} {:?}", w.points(), w.h.state().messages());
    w.next(NONE, Key::F5);
    // Where the sum of the first round was written.
    assert_eq!((&*w.value("i"), &*w.value("count")), ("0", "1"), "{:#?} {:?}", w.values(), w.view().status);
    w.turn("count ", Key::F9);
    w.until("the one that counts again", |w| counts(w) == 1);
    assert!(own(&w).is_empty());
    assert!(w.h.query_by_label_contains("1 time").is_some(), "the write was counted all the same");
    w.act(Action::Run(Cmd::Classes));
    w.settle();
    w.h.get_by_label("Close, and watch it no longer").click();
    w.until("nothing is watched", |w| counts(w) == 0);
    w.act(Action::Panes(Do::Close));
    w.settle();
    let r = w.place("hero ");
    w.h.hover_at(r.center());
    w.h.step();
    for pressed in [true, false] {
        w.h.event(Event::PointerButton { pos: r.center(), button: PointerButton::Secondary, pressed, modifiers: NONE });
        w.h.step();
    }
    w.h.run_steps(20);
    w.shot("menu");
    w.h.get_by_label("Watch this value").click();
    w.settle();
    // All of its bytes are selected, and the same menu leads there.
    let menu = |w: &mut Window, item: &str| {
        // The list goes to what the cursor is in.
        let r = w.place("hero ");
        for pressed in [true, false] {
            w.h.event(Event::PointerButton { pos: r.center(), button: PointerButton::Secondary, pressed, modifiers: NONE });
            w.h.step();
        }
        w.h.run_steps(20);
        w.h.get_by_label(item).click();
        w.settle();
    };
    menu(&mut w, "Go to its bytes");
    let at = w.doc().focus();
    assert!(at.end - at.start > 64, "{at:X?}");
    // Wherever the cursor was put there, the row says that it is in this one.
    let under = |w: &Window| w.h.query_all_by(|n| n.toggled() == Some(eframe::egui::accesskit::Toggled::True) && n.label().is_some_and(|l| l.starts_with("hero ") || l.starts_with("count "))).count();
    assert!(under(&w) >= 1, "{:#?}", w.values());
    // The text is that of its type, with what each field holds. Of bytes nobody knows, it stays.
    assert!(w.title().contains("Player"), "{}", w.title());
    w.shot("its-bytes");
    let title = w.title();
    w.act(Action::Goto(at.end + 0x40));
    w.settle();
    assert_eq!(under(&w), 0, "{:#?}", w.values());
    assert_eq!(w.title(), title);
    menu(&mut w, "Show its type");
    assert!(w.title().contains("Player"), "{}", w.title());
    w.shot("its-type");
    assert_eq!(w.kept(), ["\"hero\""]);
    w.end();
}

// ---------------------------------------------------------------- Questions

/// Asked in the window and by the engine, and both agree.
#[test]
fn conditions_in_the_words_of_the_program() {
    let exe = &BUILT[0];
    let (file, n) = mark(exe, "src/main.cpp", "loop");
    for (condition, i) in [("i == 12", Some("12")), ("count > 50 && mode == \"none\"", Some("8")), ("hero.health > 5 && i == 3", Some("3")), ("hero.health < 5", None), ("mode == \"some\"", None)] {
        let mut w = Window::of(exe, [1920.0, 1080.0]);
        w.go();
        w.stop_at(&file, n);
        w.act(Action::Reveal(Shown::Breakpoints));
        w.settle();
        // Its lower half is the condition.
        w.h.get_by_label("Breakpoint main.cpp:26").click();
        w.settle();
        w.write(condition);
        w.shot("condition-typed");
        w.key(NONE, Key::Enter);
        let kept = w.view().breakpoints[0].spec.condition.clone();
        assert!(kept.starts_with('"') && kept.ends_with('"'), "{kept}");
        w.next(NONE, Key::F5);
        match i {
            Some(i) => assert_eq!((w.view().stopped(), &*w.value("i")), (true, i), "{condition}: {:?}", w.points()),
            None => assert!(!w.view().alive(), "{condition}: {:?}", w.points()),
        }
        if i == Some("8") {
            w.shot("condition");
        }
        if i == Some("12") {
            // Whether it holds is said large, and of a calculation the number in the words of the program.
            w.act(Action::Reveal(Shown::Source));
            w.settle();
            w.act(Action::Run(Cmd::RunUntil));
            w.settle();
            for (text, says) in [("i == 12", "True"), ("i + 1", "True, 13 is not 0"), ("i - 12", "False, The result is 0")] {
                w.write(text);
                w.settle();
                w.shot("until");
                assert!(w.h.query_by_label(says).is_some(), "{text}");
            }
            w.key(NONE, Key::Escape);
        }
        w.end();
    }
}

/// Every question is one breakpoint, set before the program starts, that writes a line when it holds. How
/// often that has to be is what the source says.
#[test]
fn the_engine_means_what_the_source_means() {
    const ASKED: [(&str, &str, &str, usize); 41] = [
        // Of a file, of the namespace around, and of a class.
        ("src/a.cpp", "a", "counter == 102", 1),
        ("src/b.cpp", "b", "counter == 201", 1),
        ("src/b.cpp", "b", "counter == 101", 0),
        ("src/b.cpp", "b", "hidden == 31", 4),
        ("src/a.cpp", "one", "limit == 11", 4),
        ("src/a.cpp", "one", "two::limit == 22", 4),
        ("src/b.cpp", "two", "limit == 22", 4),
        ("src/b.cpp", "two", "limit == 11", 0),
        ("src/b.cpp", "two", "width == 5 && n == 2", 1),
        // Members come before what has the same name outside.
        ("src/main.cpp", "method", "counter == 3", 1),
        ("src/main.cpp", "method", "counter > 50", 0),
        ("src/main.cpp", "method", "balance == 16", 1),
        ("src/main.cpp", "lambda", "balance == 10 && counter == 3 && amount == 5", 1),
        // A reference is what it leads to.
        ("src/main.cpp", "byref", "done", 1),
        ("src/main.cpp", "byref", "!done", 4),
        ("src/main.cpp", "byref", "left", 4),
        ("src/main.cpp", "byref", "left < 0", 2),
        // Numbers at the edge of their types.
        ("src/main.cpp", "numbers", "hr == 0x80004005", 1),
        ("src/main.cpp", "numbers", "hr >= 0x80000000", 1),
        ("src/main.cpp", "numbers", "hr < 0", 1),
        ("src/main.cpp", "numbers", "ff == -1", 1),
        ("src/main.cpp", "numbers", "ff == 0xFFFFFFFF", 1),
        ("src/main.cpp", "numbers", "ff > -1", 1),
        ("src/main.cpp", "numbers", "sc == 200", 1),
        ("src/main.cpp", "numbers", "sc == -56", 1),
        ("src/main.cpp", "numbers", "neg == -1", 1),
        ("src/main.cpp", "numbers", "neg < 0", 1),
        ("src/main.cpp", "numbers", "letter == 'A'", 1),
        ("src/main.cpp", "numbers", "wide == 'ß'", 1),
        ("src/main.cpp", "numbers", "res == -1", 1),
        ("src/main.cpp", "numbers", "res == Bad", 1),
        ("src/main.cpp", "numbers", "res < Good", 1),
        ("src/main.cpp", "numbers", "low < 0", 1),
        ("src/main.cpp", "numbers", "low == Tiny::Low", 1),
        ("src/main.cpp", "numbers", "away == -7", 1),
        ("src/main.cpp", "numbers", "odd == 9 && both & Read == 1", 1),
        // Of a library, before it is loaded.
        ("lib/lib.cpp", "lib", "x == 12", 1),
        ("lib/lib.cpp", "lib", "x == 99", 0),
        ("lib/lib.cpp", "lib", "passes >= 3", 2),
        ("lib/lib.cpp", "lib", "load.size == 39", 1),
        ("lib/lib.cpp", "lib", "load.kind", 2),
    ];
    let exe = &WORDS;
    let mut w = Window::of(exe, [1920.0, 1080.0]);
    let mut all = vec![];
    for (file, name) in [("src/a.cpp", "a"), ("src/a.cpp", "one"), ("src/b.cpp", "b"), ("src/b.cpp", "two"), ("lib/lib.cpp", "lib")].into_iter().chain(["method", "lambda", "byref", "numbers"].map(|n| ("src/main.cpp", n))) {
        let (path, n) = mark(exe, file, name);
        w.stop_at(&path, n);
        w.settle();
        let point = w.h.state_mut().debug.breakpoints.pop().unwrap();
        for (i, a) in ASKED.iter().enumerate().filter(|(_, a)| (a.0, a.1) == (file, name)) {
            // Each has a number to be told apart by.
            all.push(dbg::Breakpoint { condition: source::say::stored(a.2, true), then: Then::Log, log: format!("question {i}."), ..point.clone() });
        }
    }
    assert_eq!(all.len(), ASKED.len());
    let (end, n) = mark(exe, "src/main.cpp", "end");
    w.stop_at(&end, n);
    w.h.state_mut().debug.breakpoints.extend(all);
    for run in ["the first run", "the second"] {
        w.go();
        w.to("end");
        let logged = w.logged();
        let wrong: Vec<String> = ASKED.iter().enumerate().filter_map(|(i, (.., text, times))| {
            let n = logged.iter().filter(|l| l.contains(&format!("question {i}."))).count();
            (n != *times).then(|| format!("{text}: {n} times and not {times}"))
        }).collect();
        let errors: Vec<String> = w.view().breakpoints.iter().filter(|b| !b.error.is_empty()).map(|b| format!("{}: {}", b.spec.condition, b.error)).collect();
        assert!(wrong.is_empty() && errors.is_empty(), "{run}: {wrong:#?} {errors:#?}");
        w.end();
    }
}

/// The window says the same, and how several of one name are told apart.
#[test]
fn the_window_means_what_the_source_means() {
    let exe = &WORDS;
    let own = |w: &Window, text: &str| w.ask(&source::say::stored(text, true));
    let mut w = Window::at(exe, "src/b.cpp", "b", TALL);
    for (kept, value) in [("counter", "200"), ("one::limit", "11"), ("two::limit", "22"), ("hidden", "31")] {
        w.act(Action::Keep(source::say::stored(kept, true)));
        w.settle();
        assert_eq!(w.value(kept), value, "{:#?}", w.values());
    }
    let wrong = |w: &Window, text: &str| {
        let place = w.view().breakpoints[0].spec.place.clone();
        source::say::wrong(w.doc(), &place, text, false)
    };
    assert_eq!(wrong(&w, "limit == 1").as_deref(), Some("Several variables are called 'limit', such as one::limit and two::limit. Write which one"), "{}", own(&w, "limit"));
    assert_eq!((wrong(&w, "one::limit == 1"), wrong(&w, "passes == 1")), (None, None));
    w.end();
    let mut w = Window::at(exe, "src/main.cpp", "numbers", TALL);
    for (name, value) in [("res", "Bad"), ("away", "-7"), ("both", "Read | Exec"), ("odd", "Read | 0x8"), ("wide", "'ß'"), ("low", "Low")] {
        assert!(w.value(name).starts_with(value), "{name} is {}", w.value(name));
    }
    assert!(w.value("member").starts_with("function ") && w.value("member").ends_with(", offset 16"), "{}", w.value("member"));
    // A letter is one without quotes, and digits are decimal unless they say otherwise.
    w.turn("letter ", Key::F2);
    w.write("C");
    w.key(NONE, Key::Enter);
    w.until("the letter", |w| w.value("letter").starts_with("'C'"));
    w.turn("ff ", Key::F2);
    w.write("1A");
    w.key(NONE, Key::Enter);
    assert!(w.painted().iter().any(|t| t == "Write 0x1A for hexadecimal"), "{:?}", w.painted());
    w.key(NONE, Key::Escape);
    assert!(w.value("ff").starts_with("4294967295"), "{}", w.value("ff"));
    w.end();
}

#[test]
fn a_card_knows_which_one_of_a_name() {
    for (file, name, word, value) in [("src/a.cpp", "a", "counter", "101"), ("src/b.cpp", "b", "counter", "200"), ("src/b.cpp", "b", "hidden", "31"), ("src/a.cpp", "one", "limit", "11"), ("src/b.cpp", "two", "limit", "22"), ("src/main.cpp", "method", "balance", "16")] {
        let mut w = Window::at(&WORDS, file, name, [1920.0, 1080.0]);
        let card = w.card(mark(&WORDS, file, name).1, word);
        assert!(card.iter().any(|t| t.split(" (").next() == Some(value)), "{word} at {name}: {card:?}");
        w.end();
    }
}

/// A line in a library that nobody has looked at yet, with a question from an earlier day.
#[test]
fn a_question_in_a_library_is_understood_when_it_loads() {
    let exe = &WORDS;
    let mut w = Window::of(exe, [1920.0, 1080.0]);
    let (file, n) = mark(exe, "lib/lib.cpp", "lib");
    w.stop_at(&file, n);
    let point = dbg::Breakpoint { condition: source::say::stored("x == 12", true), ..w.h.state_mut().debug.breakpoints.pop().unwrap() };
    w.end();
    let mut w = Window::of(exe, [1920.0, 1080.0]);
    w.h.state_mut().debug.breakpoints.push(point);
    w.go();
    w.to("lib");
    assert_eq!(w.ask(&source::say::stored("x == 12", true)), "Number { v: 1, bytes: 1 }", "{:?}", w.points());
    w.next(NONE, Key::F5);
    assert!(!w.view().alive(), "{:?}", w.points());
}

#[test]
fn a_log_in_the_words_of_the_program() {
    let exe = &BUILT[0];
    let (file, n) = mark(exe, "src/main.cpp", "loop");
    let mut w = Window::of(exe, [1280.0, 800.0]);
    w.go();
    w.show(&file, n);
    assert!(w.click_line(n));
    w.does(Cmd::LogHere);
    // The text leaves the line's instruction to the command.
    w.act(Action::Run(Cmd::LogHere));
    w.settle();
    w.write("pass {i}: {hero.name} {hero.mood} {-count}");
    w.shot("log-typed");
    w.key(NONE, Key::Enter);
    say!("{:?} {:?}", w.points(), w.view().breakpoints.iter().map(|b| b.spec.log.clone()).collect::<Vec<_>>());
    w.next(NONE, Key::F5);
    let all = w.logged();
    assert_eq!(all.len(), 20, "{all:?}");
    assert!(all[2].contains("pass 2: Ada Calm -4"), "{all:?}");
    w.end();
}

/// What is kept can be in either words, and more than a dozen of it.
#[test]
fn an_eye_on_values_in_either_words() {
    let mut w = Window::at(&BUILT[0], "src/main.cpp", "assigned", TALL);
    w.h.get_by_label("Watch a value").click();
    w.settle();
    w.write("world.players[1].health * 10 as tenfold");
    w.key(NONE, Key::Enter);
    assert_eq!(w.value("tenfold"), "20", "{:#?}", w.values());
    w.h.get_by_label("Watch a value").click();
    w.settle();
    // The other words.
    w.key(NONE, Key::Tab);
    w.write("rsp & F as low");
    w.key(NONE, Key::Enter);
    assert_eq!(w.value("low"), "0", "{:#?}", w.values());
    assert_eq!(w.kept(), ["\"world.players[1].health * 10\" as tenfold", "rsp & F as low"]);
    for i in 0..14 {
        w.act(Action::Keep(format!("\"count + {i}\"")));
    }
    w.settle();
    assert_eq!(w.value("count + 13"), "413", "{:#?}", w.values());
    w.end();
}

#[test]
fn the_palette_speaks_both_and_finds_files() {
    let exe = &BUILT[0];
    let mut w = Window::at(exe, "src/main.cpp", "assigned", [1280.0, 800.0]);
    let r = w.row(mark(exe, "src/main.cpp", "assigned").1).unwrap();
    w.click(pos2(r.left() + 100.0, r.center().y));
    w.h.state_mut().palette.show_mode(hexed::ui::palette::Mode::Ask);
    w.settle();
    w.h.event(Event::Text("count + 10".into()));
    w.settle();
    w.shot("ask-own");
    assert!(w.painted().iter().any(|t| t.contains("410")), "{:?}", w.painted());
    w.key(NONE, Key::Tab);
    w.shot("ask-hexed");
    // Hexadecimal now.
    assert!(!w.painted().iter().any(|t| t.contains("410") && !t.contains("0x")), "{:?}", w.painted());
    w.key(NONE, Key::Escape);
    w.h.state_mut().palette.files();
    w.settle();
    w.h.event(Event::Text("play".into()));
    w.settle();
    w.shot("files");
    w.key(NONE, Key::Enter);
    assert!(w.title().starts_with("player."), "{}", w.title());
    w.end();
}

/// A card stays while the pointer is on it, and what it shows opens there.
#[test]
fn a_card_can_be_entered() {
    let exe = &BUILT[0];
    let mut w = Window::at(exe, "src/main.cpp", "assigned", [1920.0, 1080.0]);
    let n = line(&root(exe).join("src/main.cpp"), "first") + 2;
    let r = w.row(n).unwrap();
    // Over the first word of the line.
    let name = pos2(r.left() + 100.0, r.center().y);
    w.h.hover_at(name);
    let has = |w: &Window, what: &str| w.painted().iter().any(|t| t == what);
    w.until("the card", |w| has(w, "scores"));
    w.h.run_steps(20);
    w.shot("card");
    assert!(!has(&w, "as it is stored"));
    // Down to the row of the name, and that is opened.
    let row = w.h.get_by_label_contains("name \"Ada\"").rect();
    for k in 1..=8 {
        w.h.hover_at(name + (row.left_center() + vec2(6.0, 0.0) - name) * (k as f32 / 8.0));
        w.h.run_steps(10);
    }
    assert!(has(&w, "scores"), "it is gone before the pointer is there");
    w.click(row.left_center() + vec2(6.0, 0.0));
    w.until("its parts", |w| has(w, "as it is stored"));
    w.h.run_steps(60);
    assert!(has(&w, "as it is stored") && has(&w, "scores"));
    w.shot("card-open");
    w.h.hover_at(pos2(1500.0, 300.0));
    w.h.run_steps(60);
    assert!(!has(&w, "scores"), "and it goes with the pointer");
    w.end();
}

// ---------------------------------------------------------------- At rest, and small

#[test]
fn small_zoomed_and_at_rest() {
    let mut w = Window::at(&BUILT[0], "src/main.cpp", "assigned", [1920.0, 1080.0]);
    w.turn("hero ", Key::ArrowRight);
    // The least size that the window can have, and the view at the ends of its own zoom.
    for (size, zoom, times) in [([1280.0, 800.0], Do::ZoomOut, 3), ([1280.0, 800.0], Do::ZoomIn, 8), ([760.0, 480.0], Do::ZoomIn, 0), ([760.0, 480.0], Do::ZoomReset, 1)] {
        w.h.set_size(vec2(size[0], size[1]));
        w.act(Action::Reveal(Shown::Variables));
        w.settle();
        // Where the bytes leave no room it is folded into the edge.
        if let Some(n) = w.h.query_by_label("Show Variables") {
            n.click();
        }
        w.h.run_steps(20);
        (0..times).for_each(|_| w.act(Action::Panes(zoom.clone())));
        w.settle();
        w.shot(&format!("variables-{}-{zoom:?}", size[0]));
        assert!(w.painted().iter().any(|t| t == "Used here") && !w.painted().iter().any(|t| t.contains("use of widget")), "{size:?} {zoom:?}: {:?}", w.painted());
        // A row leads to its card and its menu at any zoom.
        assert!(w.values().iter().any(|v| v.starts_with("both ")));
    }
    w.h.set_size(vec2(1920.0, 1080.0));
    w.settle();
    w.h.hover_at(pos2(2.0, 2.0));
    w.h.run_steps(200);
    assert!(w.wait() > Duration::from_millis(100), "another frame is asked for after {:?}", w.wait());
    w.end();
    w.h.run_steps(200);
    assert!(w.wait() > Duration::from_millis(100), "another frame is asked for after {:?}", w.wait());
}

#[test]
#[ignore = "makes pictures"]
fn pictures() {
    let exe = &BUILT[0];
    for (name, size) in [("full", [1920.0, 1080.0]), ("small", [1280.0, 800.0])] {
        let mut w = Window::of(exe, size);
        w.shot(&format!("{name}-0-opened"));
        w.go();
        let (file, n) = mark(exe, "src/main.cpp", "assigned");
        w.stop_at(&file, n);
        w.next(NONE, Key::F5);
        w.act(Action::Keep("\"world\"".into()));
        w.settle();
        w.turn("hero ", Key::ArrowRight);
        w.next(NONE, Key::F10);
        w.shot(&format!("{name}-1-after"));
        w.act(Action::Reveal(Shown::Breakpoints));
        w.settle();
        w.shot(&format!("{name}-2-points"));
        w.act(Action::Run(Cmd::LookBack));
        w.settle();
        w.shot(&format!("{name}-3-back"));
        w.end();
        w.shot(&format!("{name}-4-ended"));
    }
}
