//! hexed's window with a project of several files and the programs made of it, for the tests of working
//! from the text.
#![allow(dead_code, unused_imports, reason = "each file uses a part")]
pub use crate::common::*;
pub use crate::window::{H, blank};
pub use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2, vec2};
pub use egui_kittest::kittest::{NodeT, Queryable};
pub use hexed::{
    core::buffer::Buffer,
    dbg::{self, FirstStop, Launch, Place, Reason, Status, Then, View},
    ui::{
        commands::Cmd,
        doc::{Action, Doc},
        look,
        panes::View as Shown,
        session::Asking,
        source,
    },
};
pub use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

pub const NONE: Modifiers = Modifiers::NONE;
pub const CTRL: Modifiers = Modifiers::COMMAND;

#[macro_export]
macro_rules! say { ($($t:tt)*) => { eprintln!("  | {}", format!($($t)*)) } }

pub fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() { copy(&e.path(), &to) } else { std::fs::copy(e.path(), to).map(drop).unwrap() }
    }
}

/// A project of its own, as it would be cloned.
pub fn project(what: &str, name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("journey-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/journey").join(what), &dir);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    dir
}

pub const X64: &str = "x86_64-pc-windows-msvc";
pub const X86: &str = "i686-pc-windows-msvc";

pub fn cl(dir: &Path, args: &[&str]) -> Result<(), String> {
    cl_for(X64, dir, args)
}

fn cl_for(target: &str, dir: &Path, args: &[&str]) -> Result<(), String> {
    let mut cl = cc::windows_registry::find(target, "cl.exe").expect("the compiler");
    let _turn = turn();
    let out = cl.current_dir(dir).args(["/nologo", "/EHsc", "/MT", "/std:c++17", "/Zi", "/FS"]).args(args).output().unwrap();
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stdout).into_owned()) }
}

/// As CMake does it: the program in build/, the sources in src/.
pub fn make(root: &Path, optimised: bool) -> Result<PathBuf, String> {
    make_for(X64, root, optimised)
}

pub fn make_for(target: &str, root: &Path, optimised: bool) -> Result<PathBuf, String> {
    let cl = |dir: &Path, args: &[&str]| cl_for(target, dir, args);
    let out = root.join(if optimised { "build/Release" } else { "build/Debug" });
    std::fs::create_dir_all(&out).unwrap();
    let kind = if optimised { "/O2" } else { "/Od" };
    let src = |f: &str| root.join(f).to_string_lossy().into_owned();
    cl(&out, &[kind, "/LD", &src("plugin/plugin.cpp"), "/Fe:plugin.dll", "/Fdplugin-obj.pdb", "/link", "/INCREMENTAL:NO"])?;
    // Two objects of one name, as there are two files of one name.
    cl(&out, &[kind, "/c", &src("src/tools/text.cpp"), "/Fotools-text.obj", "/Fdobj.pdb"])?;
    cl(&out, &[kind, &src("src/main.cpp"), &src("src/game/player.cpp"), &src("src/util/text.cpp"), "/Fdobj.pdb", "/Fe:game.exe", "/link", "tools-text.obj", "/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL:NO"])?;
    Ok(out.join("game.exe"))
}

/// The line with `// @name` in a file of the project.
pub fn line(file: &Path, name: &str) -> u32 {
    std::fs::read_to_string(file).unwrap().lines().position(|l| l.trim_end().ends_with(&format!("// @{name}"))).unwrap_or_else(|| panic!("no {name}")) as u32 + 1
}

pub struct Window {
    pub h: H,
}

pub fn words(n: &egui_kittest::Node<'_>) -> Option<String> {
    n.accesskit_node().value()
}

impl Window {
    pub fn empty() -> Self {
        Self { h: blank([1500.0, 940.0]) }
    }
    pub fn new(program: &Path) -> Self {
        let mut w = Self::empty();
        w.h.state_mut().add(Buffer::open(program).unwrap());
        w.settle();
        w.act(Action::Reveal(Shown::Source));
        w.settle();
        w
    }
    pub fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    pub fn view(&self) -> Arc<View> {
        self.h.state().debug.view().unwrap()
    }
    #[track_caller]
    pub fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < LIMIT, "never happened: {what}\n{:?}\n{:#?}", self.h.state().debug.view().map(|v| v.status.clone()), self.h.state().messages());
            std::thread::sleep(Duration::from_millis(2));
            self.h.step();
        }
    }
    #[track_caller]
    pub fn settle(&mut self) {
        for _ in 0..2 {
            self.h.run_steps(12);
            self.until("background work is done", |w| !w.h.state().busy());
        }
        self.h.run_steps(4);
    }
    pub fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.h.run_steps(3);
    }
    pub fn key(&mut self, m: Modifiers, k: Key) {
        self.h.key_press_modifiers(m, k);
        self.settle();
    }
    /// A key after which the program stops or ends.
    pub fn next(&mut self, m: Modifiers, k: Key) {
        let (stop, arrow) = (self.view().stop, self.arrow());
        self.h.key_press_modifiers(m, k);
        // A step into an inlined function only moves the arrow.
        let start = Instant::now();
        self.until("the next stop", |w| w.view().stop > stop || !w.view().alive() || w.view().stopped() && (w.arrow() != arrow || start.elapsed().as_secs() > 2));
        self.settle();
    }
    /// F5 and Enter, as with a program that was never run before.
    pub fn run(&mut self, arguments: &str, first_stop: FirstStop) {
        let program = self.doc().buffer.path.clone().unwrap();
        self.h.state_mut().settings.launches.insert(program.clone(), Launch { program, arguments: arguments.into(), first_stop, windowless: true, ..Default::default() });
        self.h.key_press(Key::F5);
        self.settle();
        self.h.key_press(Key::Enter);
        self.h.run_steps(3);
        self.until("a stop", |w| w.h.state().debug.view().is_some_and(|v| v.stopped() || !v.alive()));
        self.settle();
    }
    /// A command of the text, as its keys and its menu give it.
    pub fn does(&mut self, cmd: Cmd) -> bool {
        let (ctx, app) = (self.h.ctx.clone(), self.h.state_mut());
        let pane = app.panes.layout().pane(Shown::Source.id()).unwrap().clone();
        let done = source::does(app, &ctx, &pane, cmd);
        std::thread::sleep(Duration::from_millis(500));
        self.settle();
        done
    }
    pub fn title(&self) -> String {
        source::title(self.h.state(), self.h.state().panes.layout().pane(Shown::Source.id()).unwrap())
    }
    pub fn rows(&self) -> Vec<String> {
        self.h.query_all_by_label_contains("Line ").filter_map(|n| words(&n)).filter(|w| w.starts_with("Line ")).collect()
    }
    pub fn row(&self, n: u32) -> Option<Rect> {
        self.h.query_all_by_label_contains(&format!("Line {n}: ")).next().map(|n| n.rect())
    }
    pub fn says(&self, n: u32) -> String {
        self.rows().into_iter().find(|r| r.starts_with(&format!("Line {n}: "))).unwrap_or("not on screen".into())
    }
    pub fn arrow(&self) -> String {
        self.rows().into_iter().find(|r| r.contains("; next")).unwrap_or("none".into())
    }
    /// Where the program stands and what the text shows of it.
    pub fn stands(&self, what: &str) {
        let v = self.view();
        say!("{what}: {:?}; title [{}]; arrow [{}]", v.status, self.title(), self.arrow());
        if self.arrow() == "none" {
            say!("    pane: {:?}", self.pane());
        }
    }
    /// Texts painted in the source pane, if it is no text.
    pub fn pane(&self) -> Vec<String> {
        let all = self.painted();
        let from = all.iter().position(|t| t.contains("No source") || t.contains("No such") || t.contains("not where") || t.contains("No text") || t.contains("Find it"));
        from.map_or(vec![], |i| all[i.saturating_sub(2)..(i + 5).min(all.len())].to_vec())
    }
    pub fn painted(&self) -> Vec<String> {
        fn of(s: &Shape, out: &mut Vec<String>) {
            match s {
                Shape::Text(t) => out.push(t.galley.text().into()),
                Shape::Vec(v) => v.iter().for_each(|s| of(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        self.h.output().shapes.iter().for_each(|s| of(&s.shape, &mut out));
        out
    }
    pub fn click(&mut self, p: Pos2) {
        self.h.event(Event::PointerMoved(p));
        self.h.step();
        for pressed in [true, false] {
            self.h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: NONE });
            self.h.step();
        }
        self.settle();
    }
    pub fn click_line(&mut self, n: u32) -> bool {
        let Some(r) = self.row(n) else {
            say!("line {n} cannot be seen in [{}], {:?}", self.title(), self.pane());
            return false;
        };
        self.click(pos2(r.left() + 62.0, r.center().y));
        true
    }
    /// Open a file at a line by the path the PDB has.
    pub fn show(&mut self, file: &str, n: u32) {
        self.act(Action::Line { file: file.into(), line: n });
        self.settle();
    }
    pub fn file(&self, ends: &str) -> Option<String> {
        source::files(self.doc()).iter().find(|f| f.replace('/', "\\").to_lowercase().ends_with(ends)).cloned()
    }
    pub fn points(&self) -> Vec<String> {
        let d = &self.h.state().debug;
        let one = |b: &dbg::Breakpoint, at: String| format!("{:?} line {:?} on {} lost {} {at}", b.place, b.line.as_ref().map(|l| l.line), b.enabled, b.lost);
        match d.view().filter(|v| v.alive()) {
            Some(v) => v.breakpoints.iter().map(|b| one(&b.spec, format!("at {:X?} hits {} {}", b.address, b.hits, b.error))).collect(),
            None => d.breakpoints.iter().map(|b| one(b, String::new())).collect(),
        }
    }
    pub fn stop_at(&mut self, file: &str, n: u32) {
        self.show(file, n);
        if self.click_line(n) {
            self.key(NONE, Key::F9);
        }
    }
    /// What the card of a name on a line says.
    pub fn card(&mut self, n: u32, name: &str) -> Vec<String> {
        let Some(r) = self.row(n) else { return vec!["the line is not on screen".into()] };
        let row = self.says(n);
        let text = &row[row.find(": ").unwrap() + 2..];
        let indent = self.indent(n);
        let Some(col) = text.find(name) else { return vec![format!("no {name} in {text}")] };
        let before = self.painted();
        let x = r.left() + 26.0 + 3.0 * 6.6 + 14.0 + (indent as f32 + col as f32 + name.len() as f32 / 2.0) * 7.2;
        self.h.hover_at(pos2(x, r.center().y));
        self.h.run_steps(80);
        let after = self.painted();
        self.h.hover_at(pos2(2.0, 2.0));
        self.h.run_steps(10);
        after.into_iter().filter(|t| !before.contains(t)).collect()
    }
    pub fn indent(&self, n: u32) -> usize {
        let Some(file) = self.text_file() else { return 0 };
        let row = self.says(n);
        let first = row[row.find(": ").unwrap() + 2..].chars().next();
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let l = text.lines().nth(n as usize - 1).unwrap_or("");
        // Whether what is said of the line has the space in front of it.
        if first == Some(' ') { 0 } else { l.len() - l.trim_start().len() }
    }
    pub fn text_file(&self) -> Option<PathBuf> {
        let name = self.title().split(" · ").next()?.to_lowercase();
        self.file(&format!("\\{name}")).map(PathBuf::from)
    }
    /// What a question typed at this stop answers.
    pub fn ask(&self, text: &str) -> String {
        let look: look::Look = self.h.state().debug.look();
        let asking = Asking::new(self.doc(), &look);
        match asking.read(text) {
            Ok(a) => match asking.value(&a) {
                Ok(v) => format!("{v:?}"),
                Err(e) => format!("no value: {e}"),
            },
            Err(m) => format!("not understood: {}", m.text),
        }
    }
    pub fn calls(&self) -> Vec<String> {
        let d = self.doc();
        self.view().frames.iter().take(12).enumerate().map(|(n, f)| {
            let l = source::line_at(d, f.ip.wrapping_sub((n > 0) as u64)).map(|l| l.short());
            format!("{:X} {}", f.ip, l.unwrap_or("-".into()))
        }).collect()
    }
    pub fn end(&mut self) {
        if self.h.state().debug.view().is_some_and(|v| v.alive()) {
            self.act(Action::Run(Cmd::DebugStop));
            self.until("the end", |w| w.h.state().debug.view().is_none_or(|v| !v.alive()));
        }
        self.settle();
        std::thread::sleep(Duration::from_millis(300));
    }
    pub fn shot(&mut self, name: &str) {
        self.h.run_steps(30);
        std::fs::create_dir_all("shots").unwrap();
        let mut image = self.h.render().expect("render");
        image.pixels_mut().for_each(|p| p.0[3] = 255);
        image.save(format!("shots/journey-{name}.png")).unwrap();
    }
}

impl Window {
    /// Give the text the keyboard, as working in it does.
    pub fn click_or_focus(&mut self) {
        self.act(Action::Reveal(Shown::Source));
        self.h.state_mut().source.last = true;
    }
}
