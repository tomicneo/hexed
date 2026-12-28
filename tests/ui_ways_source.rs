//! Source, listing and pseudocode as views of one place: what one does in the text means the same as in the others.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod way;
mod window;

use hexed::ui::panes::{Do, Hold, Host, Preset};
use std::sync::LazyLock;
use way::*;

/// This program as the helper, since hexed itself does not run in tests.
#[test]
fn helper() {
    if std::env::var_os("HEXED_HELPER").is_some() {
        hexed::re::decompile::serve();
    }
}

const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;

const HEADER: &str = "#pragma once
struct Circle { int r; int area(); };
struct Square { int a; int area(); int grow(int by); };
int hidden(int x);
int apply(int (*f)(int), int x);
";
const SHAPES: &str = "#include \"shapes.h\"

int Circle::area() {
    return 3 * r * r;       // @circle
}

int Square::area() {
    return a * a;           // @square
}

int Square::grow(int by) {
    a += by;                // @grow
    int now = area();       // @inner
    int more = hidden(now); // @hidden
    return now + more;      // @grown
}

int twice(int x) {
    return x * 2;           // @twice
}

int apply(int (*f)(int), int x) {
    int y = f(x);           // @through
    return y + 1;           // @applied
}
";
const MAIN: &str = "#include \"shapes.h\"
#include <windows.h>

int twice(int x);

int main(int argc, char** argv) {
    Circle c{argc + 1};         // @first
    Square s{argc + 2};
    int one = c.area();         // @one
    int two = s.area();         // @two
    int big = s.grow(one);      // @big
    int lib = hidden(big);      // @lib
    int pid = GetTickCount();   // @tick
    int dist = apply(hidden, two); // @apply
    int back = apply(twice, two); // @back
    return (one + two + big + lib + pid + dist + back) & 1; // @last
}
";
const HIDDEN: &str = "int hidden(int x) {\n    int y = x;\n    for (int i = 0; i < 3; i++) y += i;\n    return y;\n}\n";

static BUILT: LazyLock<PathBuf> = LazyLock::new(|| {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ways-source");
    let _ = std::fs::remove_dir_all(&root);
    let (src, out) = (root.join("src"), root.join("build"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    for (n, t) in [("shapes.h", HEADER), ("shapes.cpp", SHAPES), ("main.cpp", MAIN), ("hidden.cpp", HIDDEN)] {
        std::fs::write(src.join(n), t).unwrap();
    }
    let s = |f: &str| src.join(f).to_string_lossy().into_owned();
    cl(&out, &["/Od", &s("main.cpp"), &s("shapes.cpp"), &s("hidden.cpp"), "/Fdobj.pdb", "/Fe:play.exe", "/link", "/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL:NO"]).unwrap();
    // A library whose text is not here.
    std::fs::remove_file(src.join("hidden.cpp")).unwrap();
    out.join("play.exe")
});

fn at(name: &str) -> (&'static str, u32) {
    let of = |t: &str| t.lines().position(|l| l.trim_end().ends_with(&format!("// @{name}"))).map(|n| n as u32 + 1);
    of(MAIN).map(|n| ("main.cpp", n)).or(of(SHAPES).map(|n| ("shapes.cpp", n))).unwrap()
}

impl Window {
    /// The program, with source, listing and pseudocode as `Preset` has them.
    fn play(preset: Option<Preset>) -> Self {
        let mut w = Self::empty();
        w.h.state_mut().source.pseudo.decompiler = Arc::new(hexed::re::decompile::Decompiler::with(|| {
            let mut command = Command::new(std::env::current_exe()?);
            command.args(["--exact", "helper", "--nocapture"]).env("HEXED_HELPER", "1");
            Ok(command)
        }));
        // Gliding panes of source and pseudocode trip a debug assertion of egui, as their rows share ids.
        w.h.state_mut().settings.reduce_motion = true;
        w.h.state_mut().add(Buffer::open(&BUILT).unwrap());
        w.settle();
        if let Some(p) = preset {
            w.act(Action::Panes(Do::Apply(p)));
            w.settle();
        }
        w
    }
    fn name_at(&self, at: u64) -> String {
        let d = self.doc();
        let n = d.va(at).and_then(|va| d.image.as_ref()?.locate(va)).unwrap_or(format!("{at:X}"));
        let l = d.va(at).and_then(|va| source::line_at(d, va)).map_or(String::new(), |l| format!(" ({})", l.short()));
        n + &l
    }
    fn button(&mut self, p: Pos2, button: PointerButton, modifiers: Modifiers) {
        self.h.hover_at(p);
        self.h.event_modifiers(Event::PointerMoved(p), modifiers);
        self.h.step();
        for pressed in [true, false] {
            self.h.event_modifiers(Event::PointerButton { pos: p, button, pressed, modifiers }, modifiers);
            self.h.step();
        }
        self.settle();
    }
    /// The middle of a word on a line of the source.
    fn word(&self, name: &str, word: &str) -> Pos2 {
        let (file, n) = at(name);
        let r = self.row(n).unwrap_or_else(|| panic!("line {n} not seen in {}", self.title()));
        let raw = if file == "main.cpp" { MAIN } else { SHAPES }.lines().nth(n as usize - 1).unwrap();
        let col = raw.find(word).unwrap();
        pos2(r.left() + 26.0 + 3.0 * 6.6 + 14.0 + (col as f32 + word.len() as f32 / 2.0) * 7.2, r.center().y)
    }
    fn goto_line(&mut self, name: &str) {
        let (file, n) = at(name);
        let f = self.file(&format!("\\{file}")).unwrap();
        self.show(&f, n);
    }
    fn symbol(&self, name: &str) -> u64 {
        let i = self.doc().image.clone().unwrap();
        i.symbols.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no {name}")).va
    }
    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.h.event(Event::Text(c.to_string()));
            self.h.step();
        }
        self.settle();
    }
    fn at(&self, name: &str) -> u64 {
        let va = self.symbol(name);
        self.doc().image.as_ref().unwrap().va_to_offset(va).unwrap()
    }
    /// The function that the listing and the commands are at.
    fn stands_in(&self) -> String {
        let n = self.name_at(self.doc().newest().0);
        n.split([' ', '+']).next().unwrap().to_string()
    }
    fn focused(&self) -> (Shown, bool) {
        let p = self.h.state().panes.focused().unwrap();
        (p.view, p.hold != Hold::Follow)
    }
    fn reading(line: &str) -> Self {
        let mut w = Self::play(None);
        w.act(Action::Reveal(Shown::Source));
        w.settle();
        w.goto_line(line);
        w
    }
}

#[test]
fn a_method_leads_to_that_of_its_class() {
    let mut w = Window::reading("one");
    for (line, word, to, file) in [("one", "area", "Circle::area", "shapes.cpp"), ("two", "area", "Square::area", "shapes.cpp"), ("big", "grow", "Square::grow", "shapes.cpp"), ("inner", "area", "Square::area", "shapes.cpp")] {
        w.goto_line(line);
        let caret = w.stands_in();
        let p = w.word(line, word);
        w.button(p, PointerButton::Primary, CTRL);
        assert!(w.title().contains(file) && w.title().contains(to), "{line}: {}", w.title());
        assert_eq!(w.stands_in(), to, "the listing goes along");
        // Back where one clicked, in all of them.
        w.key(ALT, Key::ArrowLeft);
        assert_eq!(w.stands_in(), caret, "{line}");
        assert!(w.row(at(line).1).is_some() && !w.title().contains(to) || line == "inner", "{}", w.title());
        w.key(ALT, Key::ArrowRight);
        assert_eq!(w.stands_in(), to);
        assert!(w.title().contains(to), "{}", w.title());
        w.key(ALT, Key::ArrowLeft);
    }
}

#[test]
fn a_function_without_source_shows_its_code() {
    let mut w = Window::reading("lib");
    let p = w.word("lib", "hidden");
    w.button(p, PointerButton::Primary, CTRL);
    assert_eq!((w.focused(), w.stands_in().as_str()), ((Shown::Disassembly, false), "hidden"));
    assert!(w.h.state().panes.rect(Shown::Disassembly.id()).is_some(), "nothing covers it");
    // From elsewhere too: an empty page would only stand in front of the code.
    let mut w = Window::reading("lib");
    w.act(Action::Goto(w.at("hidden")));
    w.settle();
    assert!(w.h.state().panes.rect(Shown::Disassembly.id()).is_some());
    w.key(ALT, Key::ArrowLeft);
    assert_eq!(w.stands_in(), "main");
    assert!(w.h.state().panes.rect(Shown::Source.id()).is_some(), "and the text is back with the place");
}

#[test]
fn the_other_views_go_where_the_text_is() {
    let mut w = Window::reading("one");
    assert_eq!(w.stands_in(), "main", "a line that was asked for");
    let first = w.doc().newest().0;
    w.click_line(at("one").1);
    let one = w.doc().newest().0;
    w.key(NONE, Key::ArrowDown);
    assert!(w.doc().newest().0 > one && one >= first, "with the keys as with a click");
    // Tab goes on to the pseudocode and the listing of the same function.
    w.goto_line("grow");
    w.key(NONE, Key::Tab);
    assert_eq!((w.focused(), w.stands_in().as_str()), ((Shown::Pseudo, false), "Square::grow"));
    w.key(NONE, Key::Tab);
    assert_eq!((w.focused(), w.stands_in().as_str()), ((Shown::Disassembly, false), "Square::grow"));
}

#[test]
fn it_opens_in_tabs_and_beside_as_well() {
    let mut w = Window::reading("two");
    for (how, m) in [(PointerButton::Middle, NONE), (PointerButton::Primary, SHIFT), (PointerButton::Primary, CTRL)] {
        w.act(Action::Reveal(Shown::Source));
        w.goto_line("two");
        let p = w.word("two", "area");
        w.button(p, how, NONE);
        if how == PointerButton::Primary {
            w.key(m, Key::Enter);
        }
        assert_eq!(w.focused(), (Shown::Source, true));
        let app = w.h.state();
        let pane = app.panes.focused().unwrap();
        let title = app.title(pane);
        assert!(title.text.contains("Square::area"), "{:?}", title.text);
        let both = app.panes.rect(Shown::Source.id()).is_some_and(|r| app.panes.rect(pane.id).is_some_and(|q| !r.1.shrink(1.0).intersects(q.1)));
        assert_eq!(both, m == CTRL && how == PointerButton::Primary);
        w.key(CTRL, Key::W);
        assert_eq!(w.focused(), (Shown::Source, false));
        assert_eq!(w.h.state().docs.len(), 1);
    }
}

#[test]
fn names_references_and_search_are_about_the_text() {
    let mut w = Window::reading("two");
    let p = w.word("two", "area");
    w.button(p, PointerButton::Primary, NONE);
    // The name of the function at the caret, and not of whatever the bytes are at.
    w.write("n");
    let dialog = format!("{:?}", w.h.state().dialog.as_ref().map(|d| matches!(d, hexed::ui::dialogs::Dialog::Rename { va, .. } if *va == w.symbol("Square::area"))));
    assert_eq!(dialog, "Some(true)");
    w.key(NONE, Key::Escape);
    w.act(Action::Reveal(Shown::Source));
    w.button(p, PointerButton::Primary, NONE);
    w.write("x");
    assert!(w.h.state().panes.is_open(Shown::Search), "its references");
    // Words are looked for in the text, and the bytes are left alone.
    w.act(Action::Reveal(Shown::Source));
    w.key(CTRL, Key::F);
    w.write("windows");
    w.key(NONE, Key::Enter);
    assert!(w.rows().iter().any(|r| r.contains("windows.h")), "{:?}", w.rows());
    assert!(!w.doc().buffer.dirty());
    w.key(NONE, Key::Escape);
}

/// F11 at a function without a text goes over it, and says so.
#[test]
fn a_step_into_nothing_to_read_is_explained() {
    let mut w = Window::reading("lib");
    let p = w.word("lib", "int lib");
    w.button(p, PointerButton::Primary, NONE);
    w.key(NONE, Key::F9);
    w.run("", hexed::dbg::FirstStop::Main);
    let stop = w.view().stop;
    w.key(NONE, Key::F5);
    w.until("the breakpoint", |w| w.view().stopped() && w.view().stop > stop);
    w.settle();
    let stop = w.view().stop;
    w.key(NONE, Key::F11);
    w.until("the step", |w| w.view().stopped() && w.view().stop > stop);
    w.settle();
    assert!(w.h.state().messages().iter().any(|m| m.contains("There is no source for hidden")), "{:?}", w.h.state().messages());
    assert!(w.arrow().contains("GetTickCount"), "{}", w.arrow());
}
