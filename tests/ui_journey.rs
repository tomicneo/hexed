//! The way of somebody who stands in a folder with sources and a program, played in hexed's window with
//! small projects of several files. It prints what each step shows. What
//! is claimed of the way to the line is in `ui_lines.rs`.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod way;
mod window;

use way::*;

// ---------------------------------------------------------------- Stopped

fn stopped_in(w: &mut Window, file: &str, n: u32, arguments: &str) {
    w.stop_at(file, n);
    w.run(arguments, FirstStop::Never);
    w.stands("stopped");
}

fn values(optimised: bool, name: &str) {
    let root = project("game", name);
    let exe = make(&root, optimised).unwrap();
    let main = root.join("src/main.cpp");
    let mut w = Window::new(&exe);
    let file = w.file("src\\main.cpp").unwrap();
    let nested = line(&main, "nested");
    stopped_in(&mut w, &file, nested, "");
    for r in w.rows() {
        say!("{r}");
    }
    w.shot(if optimised { "values-optimised" } else { "values" });
    say!("-- cards");
    for (l, n) in [(line(&main, "first"), "mode"), (line(&main, "first"), "argv"), (line(&main, "nested") - 1, "}"), (nested, "count")] {
        say!("{n}: {:?}", w.card(l, n));
    }
    for l in line(&main, "first") + 1..nested {
        for n in ["hero", "world", "count"] {
            if w.says(l).contains(n) {
                say!("line {l} {n}: {:?}", w.card(l, n));
            }
        }
    }
    say!("-- questions in the words of the program");
    for q in ["count", "count > 5", "count == 420", "count == 0n420", "i", "hero", "hero.health", "hero.name", "world.players.size()", "world.first->health", "argv[0]", "text(argv)", "mode == \"none\"", "world", "&count", "sum", "\"count\" > 5", "\"count\" == 190 && rcx != 0"] {
        say!("{q}  =>  {}", w.ask(q));
    }
    say!("-- kept values");
    w.act(Action::Keep("count".into()));
    w.act(Action::Keep("hero.health".into()));
    w.settle();
    say!("kept {:?} said {:?}", w.doc().project.kept, w.h.state().messages());
    say!("-- into the call that is meant: F11 at sum(count, sum(1, 2))");
    w.show(&file, nested);
    w.click_line(nested);
    w.next(NONE, Key::F11);
    w.stands("F11");
    say!("calls {:?}", w.calls());
    w.next(Modifiers::SHIFT, Key::F11);
    w.stands("Shift+F11");
    w.next(NONE, Key::F11);
    w.stands("F11 again");
    say!("a {} b {}", w.ask("a"), w.ask("b"));
    w.end();
}

#[test]
#[ignore = "prints what each step shows"]
fn d_values() {
    values(false, "values");
}

#[test]
#[ignore = "prints what each step shows"]
fn e_values_optimised() {
    values(true, "fast");
}

#[test]
#[ignore = "prints what each step shows"]
fn g_conditions_logs_and_errors() {
    let root = project("game", "errors");
    let exe = make(&root, false).unwrap();
    let (main, player) = (root.join("src/main.cpp"), root.join("src/game/player.cpp"));
    let mut w = Window::new(&exe);
    let (file, other) = (w.file("src\\main.cpp").unwrap(), w.file("game\\player.cpp").unwrap());

    say!("-- a condition and a log text on a line, typed as in the prompt");
    let l = line(&main, "loop");
    w.stop_at(&file, l);
    for (condition, log) in [("i == 7", ""), ("i == 12", ""), ("count > 0n50", ""), ("", "pass {i}: {count}"), ("hero.health > 5", ""), ("", "{hero.name}")] {
        let mut b = w.h.state().debug.breakpoints[0].clone();
        b.condition = condition.into();
        (b.then, b.log) = (if log.is_empty() { Then::Stop } else { Then::Log }, log.into());
        w.h.state_mut().debug.breakpoints[0] = b;
        w.settle();
        w.run("", FirstStop::Never);
        let v = w.view();
        say!("[{condition}] [{log}]: {:?}, i = {}, error {:?}, said {:?}", v.status, w.ask("i"), v.breakpoints.iter().map(|b| b.error.clone()).collect::<Vec<_>>(), w.h.state().messages());
        let j = &w.h.state().debug.told.journal;
        let log: Vec<String> = j.rows().filter(|e| matches!(e.what, dbg::What::Logged { .. })).map(|e| j.line(e)).take(3).collect();
        say!("    log {log:?}");
        w.end();
    }
    w.h.state_mut().debug.breakpoints.clear();

    say!("-- a place that is a name nobody knows, as a line without a PDB would be");
    w.h.state_mut().debug.breakpoints.push(dbg::Breakpoint::at(Place::Path("\"plugin.cpp:3\"".into())));
    w.run("plugin", FirstStop::Never);
    say!("{:?}, {:?}", w.view().status, w.points());
    w.end();
    say!("-- and one that is known: \"sum\"");
    w.h.state_mut().debug.breakpoints = vec![dbg::Breakpoint::at(Place::Path("\"sum\"".into()))];
    w.run("", FirstStop::Never);
    w.stands("sum");
    say!("{:?}", w.points());
    w.end();
    w.h.state_mut().debug.breakpoints.clear();

    say!("-- run to a line, by the command of the text");
    w.stop_at(&file, line(&main, "first"));
    w.run("", FirstStop::Never);
    w.show(&file, line(&main, "nested"));
    w.click_line(line(&main, "nested"));
    w.does(Cmd::RunToCursor);
    w.stands("run to a line");
    w.end();
    w.h.state_mut().debug.breakpoints.clear();

    say!("-- an exception that is thrown and caught by nobody");
    w.run("throw", FirstStop::Never);
    w.stands("throw");
    say!("calls {:?}", w.calls());
    say!("story {:?}", w.h.state().debug.look().story.map(|s| format!("{s:?}").chars().take(900).collect::<String>()));
    w.shot("throw");
    w.end();
    say!("-- a pointer that leads nowhere");
    w.run("crash", FirstStop::Never);
    w.stands("crash");
    w.shot("crash");
    w.end();
    say!("-- Go on from here, two lines back");
    let back = line(&player, "push");
    w.stop_at(&other, back);
    w.run("", FirstStop::Never);
    w.stands("stopped");
    w.next(NONE, Key::F10);
    w.stands("F10");
    w.click_line(back);
    say!("ip {:X?}, keyboard in the text {}", w.view().ip(), w.h.state().source.last);
    w.does(Cmd::GoOnHere);
    say!("ip {:X?}", w.view().ip());
    w.stands("Go on from here by command");
    say!("said {:?}", w.h.state().messages());
    w.end();
}

// ---------------------------------------------------------------- Rust

fn symbols(w: &Window) -> String {
    format!("{:?}", w.doc().know.debug).chars().take(260).collect()
}

#[test]
#[ignore = "prints what each step shows"]
fn j_rust() {
    let root = project("crab", "crab");
    let _turn = turn();
    let out = Command::new(env!("CARGO")).current_dir(&root).args(["build", "--offline"]).env("CARGO_TARGET_DIR", root.join("target")).env("CARGO_BUILD_JOBS", "2").env_remove("RUSTFLAGS").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    drop(_turn);
    let exe = root.join("target/debug/crab.exe");
    let main = root.join("src/main.rs");
    let mut w = Window::new(&exe);
    say!("{}", symbols(&w));
    let files = source::files(w.doc()).to_vec();
    say!("{} files, own {:#?}, others such as {:#?}", files.len(), files.iter().filter(|f| f.contains("journey-") || f.starts_with("src")).collect::<Vec<_>>(), files.iter().filter(|f| f.contains("core")).take(3).collect::<Vec<_>>());
    let Some(file) = w.file("src\\main.rs") else { return say!("main.rs is not among them") };
    w.stop_at(&file, line(&main, "look"));
    w.run("", FirstStop::Never);
    w.stands("look");
    for r in w.rows() {
        say!("{r}");
    }
    for (l, n) in [(line(&main, "look"), "world"), (line(&main, "look"), "kills"), (line(&main, "look") + 1, "near"), (line(&main, "look") + 1, "far")] {
        say!("{n}: {:?}", w.card(l, n));
    }
    w.shot("crab");
    w.end();
    w.h.state_mut().debug.breakpoints.clear();
    say!("-- F5 as it is for a program never run");
    w.run("", FirstStop::Entry);
    w.stands("F5");
    w.end();
    say!("-- a panic");
    w.run("panic", FirstStop::Never);
    w.stands("panic");
    say!("calls {:?}", w.calls());
    w.end();
    let _ = (Status::Running, Reason::Step, Place::Anywhere, CTRL);
}

/// Whether the sources of the runtimes on this computer are those the program was built with.
#[test]
#[ignore = "prints what each step shows"]
fn k_the_runtimes() {
    use hexed::re::source::{Place as Found, Roots, find};
    let root = project("game", "runtimes");
    let exe = make(&root, false).unwrap();
    let w = Window::new(&exe);
    let d = w.doc();
    let base = d.image.as_ref().unwrap().base;
    let (lines, _) = source::lines(d, base + 0x1000).unwrap();
    fn all(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.path().is_dir() { all(&e.path(), out) } else { out.push(e.path()) }
        }
    }
    let mut there = vec![];
    for r in ["C:/Program Files/Microsoft Visual Studio/18/Community/VC/Tools/MSVC", "C:/Program Files (x86)/Windows Kits/10/Source"] {
        all(Path::new(r), &mut there);
    }
    say!("{} files looked at", there.len());
    let (mut right, mut other, mut none) = (0, 0, vec![]);
    for f in lines.files().iter().filter(|f| !Path::new(f).exists()) {
        let name = f.rsplit(['/', '\\']).next().unwrap().to_lowercase();
        let source = lines.source(lines.file(f).unwrap());
        let same: Vec<_> = there.iter().filter(|p| p.file_name().unwrap().to_string_lossy().to_lowercase() == name).collect();
        let fits = same.iter().find(|p| matches!(find(&source, &Roots { picked: vec![(f.clone(), p.to_path_buf())], ..Default::default() }), Found::Right(_)));
        match (fits, same.len()) {
            (Some(p), _) => {
                right += 1;
                if right <= 4 { say!("{f} is {} by its checksum ({})", p.display(), source.checksums.len()) }
            }
            (None, 0) => none.push(f.clone()),
            _ => other += 1,
        }
    }
    say!("files that are not where the PDB says: {right} found by name and checksum, {other} only by name, {} not at all, such as {:?}", none.len(), &none[..none.len().min(6)]);
}

/// What ties sources to a program when there is no PDB. The PDB, set aside, says what is true.
#[test]
#[ignore = "prints what each step shows"]
fn l_without_a_pdb() {
    for optimised in [false, true] {
        let root = project("game", if optimised { "bare-fast" } else { "bare" });
        let exe = make(&root, optimised).unwrap();
        let with = Window::new(&exe);
        let truth = with.doc().image.clone().unwrap();
        let alone = root.join("bare/game.exe");
        std::fs::create_dir_all(alone.parent().unwrap()).unwrap();
        std::fs::copy(&exe, &alone).unwrap();
        // The path to the PDB is still in it, so that has to go.
        std::fs::rename(exe.with_extension("pdb"), root.join("aside")).unwrap();
        let w = Window::new(&alone);
        say!("optimised {optimised}: symbols {}; {} named places", symbols(&w).chars().take(60).collect::<String>(), w.doc().image.as_ref().unwrap().symbols.len());
        let bytes = std::fs::read(&alone).unwrap();
        let image = w.doc().image.clone().unwrap();
        let mut texts = vec![];
        for f in ["src/main.cpp", "src/game/player.cpp", "src/game/player.h", "src/util/text.cpp", "src/tools/text.cpp"] {
            let text = std::fs::read_to_string(root.join(f)).unwrap();
            for (n, l) in text.lines().enumerate().filter(|l| !l.1.starts_with("#include")) {
                texts.extend(l.split('"').skip(1).step_by(2).filter(|t| t.len() > 2).map(|t| (f, n + 1, t.to_string())));
            }
        }
        for (f, n, t) in texts {
            let whole = [t.as_bytes(), b"\0"].concat();
            let at: Vec<usize> = memchr_all(&bytes, &whole);
            let mut users = vec![];
            for at in at.iter().filter_map(|a| image.offset_to_va(*a as u64)) {
                for s in image.sections.iter().filter(|s| s.exec) {
                    let code = &bytes[s.offset as usize..(s.offset + s.size) as usize];
                    let start = image.offset_to_va(s.offset).unwrap();
                    for (i, d) in code.windows(4).enumerate() {
                        let to = (start + i as u64 + 4).wrapping_add_signed(i32::from_le_bytes(d.try_into().unwrap()) as i64);
                        if to == at {
                            users.push(truth.named_before(start + i as u64).map_or("?", |n| &n.1).to_string());
                        }
                    }
                }
            }
            say!("    {f}:{n} {t:?}: {} times in the file, used by {users:?}", at.len());
        }
    }
    let root = project("crab", "bare-crab");
    let build = |extra: &[&str]| {
        let _turn = turn();
        let out = Command::new(env!("CARGO")).current_dir(&root).args(["build", "--offline"]).args(extra).env("CARGO_TARGET_DIR", root.join("target")).env("CARGO_BUILD_JOBS", "2").env_remove("RUSTFLAGS").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    build(&["--release"]);
    let (exe, alone) = (root.join("target/release/crab.exe"), root.join("bare/crab.exe"));
    std::fs::create_dir_all(alone.parent().unwrap()).unwrap();
    std::fs::copy(&exe, &alone).unwrap();
    let _ = std::fs::remove_file(exe.with_extension("pdb"));
    let w = Window::new(&alone);
    let image = w.doc().image.clone().unwrap();
    let all: Vec<_> = image.symbols.iter().filter(|s| s.name.contains(".rs:")).map(|s| s.name.clone()).collect();
    say!("Rust, optimised, without a PDB: {}; {} source positions, own {:?}", symbols(&w).chars().take(60).collect::<String>(), all.len(), all.iter().filter(|n| n.starts_with("main.rs") || n.starts_with("mod.rs")).collect::<Vec<_>>());
}

fn memchr_all(bytes: &[u8], what: &[u8]) -> Vec<usize> {
    bytes.windows(what.len()).enumerate().filter(|w| w.1 == what).map(|w| w.0).collect()
}
