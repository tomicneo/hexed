//! Working from the text: the way from a folder with sources to a line where the program stands, and
//! breakpoints on lines whose module is not there yet.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod way;
mod window;

use hexed::ui::{debug::Start, panes::Do};
use std::{collections::HashMap, ffi::OsString, sync::LazyLock};
use way::*;

/// The C++ project, built once without optimising and once with it.
static BUILT: LazyLock<[PathBuf; 2]> = LazyLock::new(|| [false, true].map(|fast| make(&project("game", if fast { "lines-fast" } else { "lines" }), fast).unwrap()));

fn root(exe: &Path) -> &Path {
    exe.ancestors().nth(3).unwrap()
}

fn crab(name: &str, release: bool) -> PathBuf {
    let root = project("crab", name);
    let _turn = turn();
    let mut cargo = Command::new(env!("CARGO"));
    cargo.current_dir(&root).args(["build", "--offline"]).env("CARGO_TARGET_DIR", root.join("target")).env("CARGO_BUILD_JOBS", "2").env_remove("RUSTFLAGS");
    if release {
        cargo.arg("--release").env("CARGO_PROFILE_RELEASE_DEBUG", "true");
    }
    let out = cargo.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    root.join(if release { "target/release/crab.exe" } else { "target/debug/crab.exe" })
}

impl Window {
    /// What the arrow is at: file, function and line.
    fn at(&self) -> (String, u32) {
        let a = self.arrow();
        (self.title(), a.strip_prefix("Line ").and_then(|a| a.split(':').next()?.parse().ok()).unwrap_or(0))
    }
    /// What is said about a line beside its text.
    fn said(&self, n: u32) -> String {
        let row = self.says(n);
        row.split_once(';').map_or(String::new(), |s| s.1.trim().to_string())
    }
    fn shows(&self, what: &str) -> bool {
        self.painted().iter().any(|t| t.contains(what))
    }
    fn heard(&self, what: &str) -> bool {
        self.h.state().messages().iter().any(|m| format!("{m:?}").contains(what))
    }
    /// Start as before, without the dialog.
    fn start(&mut self, arguments: &str, first_stop: FirstStop) {
        let program = self.doc().buffer.path.clone().unwrap();
        self.act(Action::Launch(Launch { program, arguments: arguments.into(), first_stop, windowless: true, ..Default::default() }));
        self.stopped();
    }
    #[track_caller]
    fn stopped(&mut self) {
        self.until("a stop", |w| w.h.state().debug.view().is_some_and(|v| v.stopped() || !v.alive()));
        self.settle();
    }
    /// Move the mouse from one place to another with the button held.
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.h.event(Event::PointerMoved(from));
        self.h.step();
        self.h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: NONE });
        self.h.step();
        for k in 1..=4 {
            self.h.event(Event::PointerMoved(from + (to - from) * (k as f32 / 4.0)));
            self.h.step();
        }
        self.h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: NONE });
        self.h.step();
    }
    fn hover(&mut self, p: Pos2) {
        self.h.hover_at(p);
        self.h.run_steps(80);
    }
}

fn mark(exe: &Path, file: &str, name: &str) -> (String, u32) {
    let path = root(exe).join(file);
    (path.to_string_lossy().replace('/', "\\"), line(&path, name))
}

// ---------------------------------------------------------------- Getting there

/// `hexed /debugexe game.exe --level 3`, typed in the folder of the sources.
#[test]
fn a_command_line_says_everything() {
    let exe = &BUILT[0];
    let mut w = Window::empty();
    let ctx = w.h.ctx.clone();
    let words: Vec<OsString> = ["/debugexe", "build\\Debug\\game.exe", "--level", "3 4"].map(Into::into).into();
    source::begin(w.h.state_mut(), &ctx, &words, root(exe));
    w.settle();
    let program = w.doc().buffer.path.clone().unwrap();
    assert_eq!(program.file_name(), exe.file_name());
    let l = w.h.state_mut().settings.launches.get_mut(&program).unwrap();
    assert_eq!((l.arguments.as_str(), l.folder.as_deref(), l.first_stop), ("--level \"3 4\"", Some(root(exe)), FirstStop::Main));
    // The test must not open a console.
    l.windowless = true;
    // The text of main is in sight before anything runs.
    assert!(w.title().starts_with("main.cpp"), "{} {:?}", w.title(), w.pane());
    // There is nothing left to ask.
    w.h.key_press(Key::F5);
    w.h.run_steps(3);
    w.stopped();
    assert!(w.h.state().debug.start.is_none());
    assert_eq!(w.at(), ("main.cpp · main".into(), mark(exe, "src/main.cpp", "first").1));
    w.end();
    // Nothing of that stop is left.
    assert!(w.h.state().debug.breakpoints.is_empty(), "{:?}", w.points());
}

/// The first stop offered for a program with a text is `main`, in C++ and in Rust, optimised or not.
#[test]
fn the_first_stop_is_main() {
    let all = [(BUILT[0].clone(), "src/main.cpp", "main.cpp"), (BUILT[1].clone(), "src/main.cpp", "main.cpp"), (crab("crab-lines", false), "src/main.rs", "main.rs"), (crab("crab-fast", true), "src/main.rs", "main.rs")];
    for (exe, file, name) in all {
        let mut w = Window::new(&exe);
        w.h.key_press(Key::F5);
        w.settle();
        let Some(Start::Launch(l)) = &w.h.state().debug.start else { panic!("no dialog") };
        assert_eq!(l.first_stop, FirstStop::Main, "{}", exe.display());
        assert!(w.shows("Stops at the first line of main"));
        w.shot("first-stop");
        w.h.key_press(Key::Escape);
        w.settle();
        w.start("", FirstStop::Main);
        let (title, n) = w.at();
        assert!(title.starts_with(name) && title.contains("main"), "{}: {title}", exe.display());
        let first = line(&exe.ancestors().nth(3).unwrap().join(file), "first");
        // In optimised code the first instruction may be of the line that saves registers.
        assert!(n == first || (first - 1..=first + 1).contains(&n) && exe.to_string_lossy().contains("fast"), "{}: line {n}", exe.display());
        w.end();
    }
}

/// F10 starts what was started before and nothing else.
#[test]
fn a_step_starts_a_known_program() {
    let exe = &BUILT[0];
    let mut w = Window::new(exe);
    w.key(NONE, Key::F10);
    assert!(w.h.state().debug.start.is_some() && w.h.state().debug.view().is_none(), "somebody has to say that it may run");
    w.key(NONE, Key::Escape);
    let program = w.doc().buffer.path.clone().unwrap();
    w.h.state_mut().settings.launches.insert(program.clone(), Launch { program, first_stop: FirstStop::Entry, windowless: true, ..Default::default() });
    w.h.key_press(Key::F10);
    w.h.run_steps(3);
    w.stopped();
    assert_eq!(w.at().1, mark(exe, "src/main.cpp", "first").1);
    w.end();
}

// ---------------------------------------------------------------- Finding the files

const FILES: [&str; 5] = ["src\\main.cpp", "game\\player.cpp", "game\\player.h", "util\\text.cpp", "tools\\text.cpp"];

/// All files of the project are found, each the right one, without a question.
#[track_caller]
fn found(w: &mut Window, from: &Path) {
    for f in FILES {
        let path = w.file(f).unwrap_or_else(|| panic!("{f} is not in the list, {:?}", w.doc().know.debug));
        w.show(&path, 3);
        let text = std::fs::read_to_string(from.join(f.replace("src\\", ""))).unwrap();
        let third = text.lines().nth(2).unwrap().trim();
        assert!(w.says(3).contains(third), "{f}: {} {:?}", w.says(3), w.pane());
        assert!(!w.shows("has changed since the program was built"), "{f}");
    }
}

#[test]
fn files_are_found_wherever_they_are() {
    // Copied from another computer, so nothing is where the PDB says.
    let there = project("game", "there");
    make(&there, false).unwrap();
    let here = there.with_file_name(format!("journey-here-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&here);
    move_to(&there, &here);
    let exe = here.join("build/Debug/game.exe");
    found(&mut Window::new(&exe), &here.join("src"));

    // The program lies far below its sources.
    let deep = here.join("out/x64/windows/Debug/bin/game");
    std::fs::create_dir_all(&deep).unwrap();
    for f in ["game.exe", "game.pdb"] {
        std::fs::copy(here.join("build/Debug").join(f), deep.join(f)).unwrap();
    }
    found(&mut Window::new(&deep.join("game.exe")), &here.join("src"));

    // The PDB lies in another folder of the project, where no build has said.
    std::fs::create_dir_all(here.join("symbols")).unwrap();
    move_to(&deep.join("game.pdb"), &here.join("symbols/game.pdb"));
    std::fs::remove_file(here.join("build/Debug/game.pdb")).unwrap();
    found(&mut Window::new(&deep.join("game.exe")), &here.join("src"));

    // The sources lie in a folder of another name.
    move_to(&here.join("src"), &here.join("code"));
    let from = here.join("code");
    found(&mut Window::new(&exe), &from);

    // The program was taken out of its project: the user drops the folder on it.
    let out = here.with_file_name(format!("journey-alone-{}", std::process::id()));
    std::fs::create_dir_all(out.join(".git")).unwrap();
    std::fs::copy(&exe, out.join("game.exe")).unwrap();
    let mut w = Window::new(&out.join("game.exe"));
    assert!(source::files(w.doc()).is_empty());
    let ctx = w.h.ctx.clone();
    w.h.state_mut().open(&ctx, here.clone());
    w.settle();
    assert!(w.heard("Sources are also looked for in"), "{:?}", w.h.state().messages());
    found(&mut w, &from);
}

fn move_to(from: &Path, to: &Path) {
    let start = Instant::now();
    while let Err(e) = std::fs::rename(from, to) {
        assert!(start.elapsed() < LIMIT, "{} to {}: {e}", from.display(), to.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A source file that is opened shows its text beside its bytes, and a line of it can be stopped at.
#[test]
fn a_source_file_has_its_text_beside_its_bytes() {
    let exe = &BUILT[0];
    let (path, sum) = mark(exe, "src/main.cpp", "total");
    let mut w = Window::empty();
    let ctx = w.h.ctx.clone();
    w.h.state_mut().open(&ctx, path.clone().into());
    w.settle();
    w.act(Action::Reveal(Shown::Source));
    w.settle();
    assert!(w.title().starts_with("main.cpp"), "{}", w.title());
    assert!(w.says(sum).contains("int total = a + b;"), "{:?}", w.rows());
    // A click on a line goes to its bytes.
    w.click_line(sum);
    let at = std::fs::read_to_string(&path).unwrap().lines().take(sum as usize - 1).map(|l| l.len() as u64 + 1).sum::<u64>();
    let crlf = std::fs::read(&path).unwrap().windows(2).filter(|w| w == b"\r\n").count() as u64;
    let want = at + if crlf > 0 { sum as u64 - 1 } else { 0 };
    assert_eq!(w.doc().focus().start, want, "the line begins there");
}

/// The text goes on as it is on the disk once the window comes back.
#[test]
fn an_edited_file_is_read_again() {
    let here = project("game", "edited");
    let exe = make(&here, false).unwrap();
    let main = here.join("src/main.cpp");
    let mut w = Window::new(&exe);
    let file = w.file("src\\main.cpp").unwrap();
    let n = line(&main, "total");
    w.show(&file, n);
    let text = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, text.replace("int sum(", "// One\nint sum(")).unwrap();
    w.h.input_mut().focused = false;
    w.h.run_steps(3);
    w.h.input_mut().focused = true;
    w.settle();
    assert!(w.says(n + 1).contains("int total = a + b;"), "{:?}", w.rows());
    assert!(w.shows("has changed since the program was built"));
}

// ---------------------------------------------------------------- Lines of what is not loaded

/// A line of a library that loads later is stopped at although only the program was ever opened, and a
/// header in both of them stops in both.
#[test]
fn a_line_stops_in_every_module() {
    let exe = &BUILT[0];
    let mut w = Window::new(exe);
    let (plugin, n) = mark(exe, "plugin/plugin.cpp", "plugin");
    w.show(&plugin, n);
    assert!(w.title().starts_with("plugin.cpp"), "{} {:?}", w.title(), w.pane());
    assert!(w.click_line(n));
    w.key(NONE, Key::F9);
    assert_eq!(w.h.state().debug.breakpoints.len(), 1, "{:?}", w.points());
    let b = w.h.state().debug.breakpoints[0].clone();
    assert!(matches!(&b.place, Place::Module(m, _) if m == "plugin.dll"), "{:?}", b.place);

    let header = w.file("util\\shared.h").unwrap();
    let step = mark(exe, "src/util/shared.h", "step").1;
    w.stop_at(&header, step);
    let mut places: Vec<String> = w.h.state().debug.breakpoints.iter().filter(|b| b.line.as_ref().is_some_and(|l| l.path.contains("shared.h"))).filter_map(|b| if let Place::Module(m, _) = &b.place { Some(m.clone()) } else { None }).collect();
    places.sort();
    assert_eq!(places, ["game.exe", "plugin.dll"], "{:?}", w.points());

    w.start("plugin", FirstStop::Never);
    let mut stops: HashMap<String, usize> = HashMap::new();
    let mut waited = false;
    for _ in 0..40 {
        if !w.view().alive() {
            break;
        }
        let (title, line) = w.at();
        *stops.entry(format!("{}:{line}", title.split(" · ").next().unwrap())).or_default() += 1;
        if title.starts_with("shared.h") && !waited {
            // The library is not there yet, so its line waits, and says for what.
            waited = true;
            w.show(&plugin, n);
            assert!(w.said(n).contains("Waits until plugin.dll loads"), "{}", w.says(n));
        }
        w.next(NONE, Key::F5);
    }
    assert!(waited);
    assert_eq!(stops, HashMap::from([(format!("shared.h:{step}"), 21), (format!("plugin.cpp:{n}"), 1)]), "20 passes in the program and one in the library");
    w.end();
    // The same press takes all of them away.
    w.stop_at(&header, step);
    assert_eq!(w.h.state().debug.breakpoints.len(), 1, "{:?}", w.points());
}

/// A line that no PDB has waits, with a ring and a reason, and is put where it belongs once one has it.
#[test]
fn a_line_that_nobody_knows_waits() {
    let here = project("game", "waits");
    let exe = make(&here, false).unwrap();
    let (dll, pdb) = (here.join("build/Debug/plugin.dll"), here.join("build/Debug/plugin.pdb"));
    let aside = [here.join("plugin.aside"), here.join("pdb.aside")];
    move_to(&dll, &aside[0]);
    move_to(&pdb, &aside[1]);
    let path = here.join("plugin/plugin.cpp");
    let n = line(&path, "plugin");
    let mut w = Window::new(&exe);
    w.show(&path.to_string_lossy(), n);
    assert!(w.title().starts_with("plugin.cpp"), "{} {:?}", w.title(), w.pane());
    assert!(w.click_line(n));
    w.key(NONE, Key::F9);
    let b = w.h.state().debug.breakpoints[0].clone();
    assert_eq!(b.place, Place::Path(format!("\"plugin.cpp:{n}\"")));
    assert!(w.said(n).contains("No PDB with this line is known"), "{}", w.says(n));
    // It does no harm to a program that never has it.
    w.start("", FirstStop::Never);
    assert!(matches!(w.view().status, Status::Exited(_)), "{:?}", w.view().status);
    assert_eq!(w.h.state().debug.breakpoints.len(), 1);

    // The library is built.
    move_to(&aside[0], &dll);
    move_to(&aside[1], &pdb);
    drop(w);
    let mut w = Window::new(&exe);
    w.show(&path.to_string_lossy(), n);
    w.h.state_mut().debug.breakpoints = vec![b];
    w.start("plugin", FirstStop::Main);
    // The library is there at the latest when it has loaded, so stop behind that.
    let (main, enter) = (here.join("src/main.cpp").to_string_lossy().into_owned(), line(&here.join("src/main.cpp"), "enter"));
    w.stop_at(&main, enter);
    for _ in 0..3 {
        if w.at().0.starts_with("plugin.cpp") || !w.view().alive() {
            break;
        }
        w.next(NONE, Key::F5);
    }
    assert_eq!(w.at(), ("plugin.cpp · run".into(), n), "{:?}", w.points());
    assert!(w.points().iter().any(|p| p.contains("plugin.dll")), "{:?}", w.points());
    w.end();
}

/// Whatever takes an address takes a line.
#[test]
fn a_line_is_a_place() {
    let exe = &BUILT[0];
    let w = Window::new(exe);
    let n = mark(exe, "src/main.cpp", "total").1;
    let va = source::variable(w.doc(), &Place::Anywhere, &format!("main.cpp:{n}"));
    assert!(va.is_some_and(|v| v.starts_with("\"game.exe\"+")), "a line of the program");
    assert_eq!(source::variable(w.doc(), &Place::Anywhere, "nobody.cpp:3"), None);
    let ip = w.ask(&format!("main.cpp:{n}"));
    assert!(!ip.starts_with('n') && ip == w.ask(&format!("\"main.cpp:{n}\"")), "{ip}");
}

// ---------------------------------------------------------------- Steps

#[test]
fn steps_stay_in_the_users_own_code() {
    let exe = &BUILT[0];
    let mut w = Window::new(exe);
    let first = mark(exe, "src/main.cpp", "first").1;
    w.start("", FirstStop::Main);
    assert_eq!(w.at().1, first);
    // The line builds a std::string, whose code has a text here as well.
    w.click_or_focus();
    w.next(NONE, Key::F11);
    assert_eq!(w.at(), ("main.cpp · main".into(), first + 1));
    let mut steps = 0;
    while w.at().0.starts_with("main.cpp") && steps < 12 {
        w.click_or_focus();
        w.next(NONE, Key::F11);
        steps += 1;
    }
    let (title, _) = w.at();
    assert!(title.starts_with("player.") , "{title} after {steps}");
    w.end();
}

/// A line with several calls offers each of them, and a click goes into that one.
#[test]
fn into_the_call_that_is_meant() {
    let exe = &BUILT[0];
    let (file, n) = mark(exe, "src/main.cpp", "nested");
    let mut w = Window::new(exe);
    // One of the text's lines calls World::add and builds a Player before.
    let text = std::fs::read_to_string(&file).unwrap();
    let add = text.lines().position(|l| l.contains("far too long")).unwrap() as u32 + 1;
    for (n, wanted, title) in [(add, "Step into World::add", "player.cpp · World::add"), (n, "", "main.cpp · sum")] {
        w.stop_at(&w.file("src\\main.cpp").unwrap(), n);
        w.start("", FirstStop::Never);
        assert_eq!(w.at().1, n);
        if wanted.is_empty() {
            w.click_or_focus();
            w.next(NONE, Key::F11);
        } else {
            let r = w.row(n).unwrap();
            let p = pos2(r.left() + 120.0, r.center().y);
            w.h.event(Event::PointerMoved(p));
            w.h.step();
            for pressed in [true, false] {
                w.h.event(Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: NONE });
                w.h.step();
            }
            w.h.run_steps(10);
            w.h.get_by_label_contains(wanted);
            w.shot("step-into");
            let stop = w.view().stop;
            w.h.get_by_label_contains(wanted).click();
            w.h.run_steps(3);
            w.until("the step", |w| w.view().stop > stop && w.view().stopped());
            w.settle();
        }
        assert_eq!(w.at().0, title);
        w.end();
        w.h.state_mut().debug.breakpoints.clear();
    }
}

/// The arrow is dragged to another line, and a click beside a number runs to that line.
#[test]
fn the_margin_moves_the_program() {
    let exe = &BUILT[0];
    let nested = mark(exe, "src/main.cpp", "nested").1;
    let mut w = Window::new(exe);
    w.start("", FirstStop::Main);
    let r = w.row(nested).unwrap();
    let stop = w.view().stop;
    // Between the points and the text, over the number.
    w.click(pos2(r.left() + 34.0, r.center().y));
    w.until("the stop at the line", |w| w.view().stop > stop && w.view().stopped());
    w.settle();
    assert_eq!(w.at().1, nested, "{:?}", w.arrow());

    let to = nested - 5;
    let (a, b) = (w.row(nested).unwrap(), w.row(to).unwrap());
    let ip = w.view().ip();
    w.drag(pos2(a.left() + 18.0, a.center().y), pos2(b.left() + 18.0, b.center().y));
    w.until("the arrow is moved", |w| w.view().ip() != ip);
    w.settle();
    assert_eq!(w.at().1, to);
    // Outside of the function it goes nowhere.
    let ip = w.view().ip();
    let (a, b) = (w.row(to).unwrap(), w.row(mark(exe, "src/main.cpp", "fault").1).unwrap());
    w.drag(pos2(a.left() + 18.0, a.center().y), pos2(b.left() + 18.0, b.center().y));
    w.settle();
    assert_eq!(w.view().ip(), ip);
    assert!(w.view().stopped() && w.h.state().debug.breakpoints.is_empty());
    w.end();
}

/// What nobody handles is shown at the line of the user that led to it.
#[test]
fn an_exception_is_shown_at_its_line() {
    let exe = &BUILT[0];
    let mut w = Window::new(exe);
    w.start("throw", FirstStop::Never);
    let at = mark(exe, "src/game/player.cpp", "throw").1;
    assert!(w.title().starts_with("player.cpp · World::fail"), "{} {:?}", w.title(), w.pane());
    assert!(w.painted().iter().any(|t| t == "Thrown in RaiseException, called from here"), "{:?}", w.painted());
    assert!(w.said(at).contains("then") || !w.said(at).is_empty(), "{}", w.says(at));
    // The call that is chosen stays the one where it was thrown.
    assert_eq!(w.h.state().debug.look().moment.unwrap().frame, 0);
    w.shot("thrown");
    w.end();
    w.start("crash", FirstStop::Never);
    assert_eq!(w.at(), ("main.cpp · crash".into(), mark(exe, "src/main.cpp", "fault").1));
    w.end();
}

/// Ctrl+Click on an include opens it.
#[test]
fn an_include_leads_to_its_file() {
    let exe = &BUILT[0];
    let mut w = Window::new(exe);
    let main = w.file("src\\main.cpp").unwrap();
    w.show(&main, 1);
    for (n, title) in [(1, "player.h"), (2, "shared.h")] {
        w.show(&main, n);
        w.click_line(n);
        w.does(Cmd::Definition);
        assert!(w.title().starts_with(title), "{}", w.title());
    }
    // Any other file is a few letters away.
    w.h.get_by_label("Open a source file").click();
    w.settle();
    assert!(w.h.state().palette.open);
}

// ---------------------------------------------------------------- At rest, and small

#[test]
fn small_zoomed_and_at_rest() {
    let exe = &BUILT[0];
    let mut w = Window::new(exe);
    let (plugin, n) = mark(exe, "plugin/plugin.cpp", "plugin");
    w.act(Action::Panes(Do::Fill));
    w.show(&plugin, n);
    for (size, zoom) in [([1200.0, 700.0], 1.0), ([420.0, 300.0], 1.0), ([260.0, 200.0], 1.0), ([1000.0, 700.0], 0.8), ([1000.0, 700.0], 1.5)] {
        w.h.ctx.set_zoom_factor(zoom);
        w.h.set_size(vec2(size[0], size[1]));
        w.settle();
        assert!(w.title().starts_with("plugin.cpp"));
    }
    w.h.ctx.set_zoom_factor(1.0);
    w.h.set_size(vec2(1500.0, 940.0));
    w.settle();
    // Also with a point whose module is not there, and with the row above the text.
    assert!(w.click_line(n));
    w.key(NONE, Key::F9);
    w.start("throw", FirstStop::Never);
    w.settle();
    w.hover(pos2(2.0, 2.0));
    w.h.run_steps(200);
    let wanted = w.h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(wanted > Duration::from_millis(100), "another frame is asked for after {wanted:?}");
    w.end();
}

/// A project with a great many files is searched without holding up the window.
#[test]
fn many_files_keep_the_window_smooth() {
    let here = project("game", "many");
    let exe = make(&here, false).unwrap();
    for d in 0..100 {
        let d = here.join(format!("assets/{d}"));
        std::fs::create_dir_all(&d).unwrap();
        for f in 0..200 {
            std::fs::File::create(d.join(format!("{f}.txt"))).unwrap();
        }
    }
    let mut w = Window::empty();
    w.h.state_mut().add(Buffer::open(&exe).unwrap());
    w.act(Action::Reveal(Shown::Source));
    let mut longest = Duration::ZERO;
    w.h.run_steps(20);
    while w.h.state().busy() {
        let t = Instant::now();
        w.h.step();
        longest = longest.max(t.elapsed());
    }
    eprintln!("20,000 files: the longest frame took {longest:?}");
    assert!(longest < Duration::from_millis(400), "a frame took {longest:?}");
    found(&mut w, &here.join("src"));
    drop(w);
    let _ = std::fs::remove_dir_all(&here);
}

/// Without a PDB Rust still names the lines that can panic, and the text is found by that name.
#[test]
fn rust_names_its_lines_without_a_pdb() {
    let exe = crab("crab-bare", true);
    let root = exe.ancestors().nth(3).unwrap().to_path_buf();
    let alone = root.join("bare/crab.exe");
    std::fs::create_dir_all(alone.parent().unwrap()).unwrap();
    std::fs::copy(&exe, &alone).unwrap();
    fn without_pdbs(dir: &Path) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                without_pdbs(&e.path());
            } else if e.path().extension().is_some_and(|x| x == "pdb") {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
    }
    without_pdbs(&root.join("target"));
    let mut w = Window::new(&alone);
    assert!(source::files(w.doc()).is_empty());
    let n = line(&root.join("src/main.rs"), "panics");
    let d = w.doc();
    let at = d.know.notes.iter().find(|x| x.1.ends_with(&format!("main.rs:{n}:9"))).map(|x| *x.0);
    let at = at.unwrap_or_else(|| panic!("no position of its own in {:?}", d.know.notes.values().filter(|n| n.contains(".rs:")).take(5).collect::<Vec<_>>()));
    w.act(Action::Goto(at));
    w.settle();
    assert!(w.title().starts_with("main.rs"), "{} {:?}", w.title(), w.pane());
    assert!(w.says(n).contains("panic!") && w.shows("This line is named by the program itself, there is no PDB"));
}
