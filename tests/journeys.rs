//! Whole sessions with real programs under the real debugger, as a person has them: with the keys, buttons,
//! menus and commands of the window, and checked by what can be read in it.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, Vec2, accesskit::Role, pos2, vec2};
use egui_kittest::{Harness, Node, kittest::{NodeT, Queryable}};
use hexed::{
    core::buffer::Buffer,
    dbg::{Command as Do, Launch, Learn, Place, Reason, Status, View},
    ui::{App, doc::Doc},
};
use std::{sync::{Arc, LazyLock}, time::{Duration, Instant}};

const SIZE: Vec2 = vec2(1500.0, 940.0);
const CTRL: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const NONE: Modifiers = Modifiers::NONE;
const ALT: Modifiers = Modifiers::ALT;

/// A fixture for x64 and one for x86, as somebody else would give it away: without its PDB and without
/// the names of its functions. `copy`: whoever changes the file has one of his own.
fn stranger(what: &str, copy: &str) -> Vec<Fixture> {
    [Some(build(what, 64).expect("the x64 compiler")), build(what, 32)].into_iter().flatten().map(|f| strip(f, copy)).collect()
}

fn strip(f: Fixture, copy: &str) -> Fixture {
    let dir = f.path.parent().unwrap().join(copy);
    std::fs::create_dir_all(&dir).unwrap();
    let mut b = std::fs::read(&f.path).unwrap();
    let pe = goblin::pe::PE::parse(&b).unwrap();
    let headers = pe.header.dos_header.pe_pointer as usize + 24;
    let directories = headers + if pe.is_64 { 112 } else { 96 };
    drop(pe);
    // The export and the debug directory.
    for d in [0, 6] {
        b[directories + d * 8..][..8].fill(0);
    }
    let path = dir.join(&f.name);
    std::fs::write(&path, b).unwrap();
    Fixture { path, ..f }
}

const fn part(x: f32, y: f32, to_x: f32, to_y: f32) -> Rect {
    Rect { min: pos2(x, y), max: pos2(to_x, to_y) }
}
const BAR: Rect = part(50.0, 40.0, 1500.0, 76.0);
const PANEL: Rect = part(50.0, 76.0, 342.0, 676.0);
const INSPECTOR: Rect = part(1156.0, 76.0, 1500.0, 416.0);
const CODE: Rect = part(1156.0, 416.0, 1500.0, 912.0);
const REGISTERS: Rect = part(50.0, 676.0, 525.0, 912.0);
const LISTS: Rect = part(809.0, 676.0, 1156.0, 912.0);
const ALL: Rect = part(0.0, 0.0, 1500.0, 940.0);

struct Window {
    h: Harness<'static, App>,
    f: &'static Fixture,
}

impl Window {
    /// The program is open as a file, and nothing runs yet.
    fn new(f: &'static Fixture) -> Self {
        let mut h = Harness::builder().with_size(SIZE).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
            .allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self { h, f };
        w.settle();
        w
    }

    // ---- waiting

    fn view(&self) -> Arc<View> {
        self.h.state().debug.view().unwrap()
    }
    fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            if start.elapsed() > LIMIT {
                self.shot("never");
                panic!("never happened: {what}\n{:#?}\n{}", self.toasts(), self.all());
            }
            std::thread::sleep(Duration::from_millis(16));
            self.h.step();
        }
    }
    #[track_caller]
    fn settle(&mut self) {
        for _ in 0..2 {
            self.h.run_steps(12);
            self.until("background work is done", |w| !w.h.state().busy());
        }
        self.h.run_steps(6);
    }
    /// Do something, and wait for the program to stand still again or to end.
    #[track_caller]
    fn stops(&mut self, act: impl FnOnce(&mut Self)) -> String {
        let stop = self.h.state().debug.view().map_or(0, |v| v.stop);
        act(self);
        self.until("the next stop", |w| w.h.state().debug.view().is_some_and(|v| v.stop > stop || !v.alive() && stop > 0));
        self.settle();
        self.bar()
    }

    /// F5, until the program really stands still again. It stops in between where a line is entered in several
    /// places, once at each and once behind them, and goes on by itself: none of that is what the key leads to.
    #[track_caller]
    fn goes_on(&mut self) -> String {
        let stop = self.view().stop;
        self.h.key_press(Key::F5);
        self.until("the next stop", |w| {
            let v = w.view();
            !v.alive() || v.stop > stop && !matches!(v.status, Status::Stopped(Reason::Step)) && !w.h.state().source.resuming()
        });
        self.settle();
        self.bar()
    }

    /// Do something to the program while it stands still, and wait for what comes of it.
    #[track_caller]
    fn answers(&mut self, act: impl FnOnce(&mut Self)) {
        let revision = self.view().revision;
        act(self);
        self.until("the program is as it was told", |w| w.view().revision > revision);
        self.settle();
    }

    /// From its start again.
    #[track_caller]
    fn restart(&mut self) -> String {
        let pid = self.view().pid;
        self.click("Restart");
        self.until("it starts again", |w| w.h.state().debug.view().is_some_and(|v| v.pid != pid && v.stopped()));
        self.settle();
        self.bar()
    }

    // ---- hands

    fn key(&mut self, m: Modifiers, k: Key) {
        self.h.key_press_modifiers(m, k);
        self.h.run_steps(3);
    }
    fn typed(&mut self, text: &str) {
        for c in text.chars() {
            self.h.event(Event::Text(c.into()));
            self.h.step();
        }
        self.settle();
    }
    /// Pick a command from the palette by its name.
    #[track_caller]
    fn palette(&mut self, name: &str) {
        self.key(CTRL, Key::P);
        self.typed(name);
        self.key(NONE, Key::Enter);
        self.h.run_steps(3);
    }
    fn click_at(&mut self, p: Pos2, button: PointerButton, modifiers: Modifiers) {
        self.h.hover_at(p);
        self.h.run_steps(2);
        for pressed in [true, false] {
            self.h.event(Event::PointerButton { pos: p, button, pressed, modifiers });
            self.h.step();
        }
        self.h.run_steps(8);
    }
    #[track_caller]
    fn rect(&self, label: &str) -> Rect {
        self.find(label).unwrap_or_else(|| panic!("there is no {label:?}\n{}", self.all()))
    }
    /// The first thing that can be seen and is called that.
    fn find(&self, label: &str) -> Option<Rect> {
        self.h.query_all_by_label(label).find_map(|n| seen(&n))
    }
    #[track_caller]
    fn click(&mut self, label: &str) {
        let r = self.rect(label);
        self.click_at(r.center(), PointerButton::Primary, NONE);
    }
    fn seek(&self, part: &str) -> Option<String> {
        self.h.query_all_by(|_| true).filter(|n| seen(n).is_some()).filter_map(|n| label(&n)).find(|l| l.contains(part))
    }
    /// What can be seen and has this in its name, such as an instruction.
    #[track_caller]
    fn with(&self, part: &str) -> String {
        self.seek(part).unwrap_or_else(|| panic!("there is nothing with {part:?}\n{}", self.all()))
    }
    /// The program may have to do something first, so this looks for a while.
    #[track_caller]
    fn sees(&mut self, part: Rect, text: &str) {
        let start = Instant::now();
        loop {
            let lines = self.lines(part);
            if lines.iter().any(|l| l.contains(text)) {
                return;
            }
            assert!(start.elapsed() < LIMIT, "nobody sees {text:?} in\n{}\n{:?}", lines.join("\n"), self.toasts());
            std::thread::sleep(Duration::from_millis(16));
            self.h.step();
        }
    }
    /// A message on the screen.
    #[track_caller]
    fn says(&self, text: &str) {
        let toasts = self.toasts();
        assert!(toasts.iter().any(|t| t.contains(text)), "nobody says {text:?}, but {toasts:?}");
    }
    /// Put the caret on a line of the source, by clicking behind its start.
    #[track_caller]
    fn click_line(&mut self, name: &str) {
        let r = self.rect(&self.with(&format!("Line {}: ", line(name))));
        self.click_at(pos2(r.left() + 62.0, r.center().y), PointerButton::Primary, NONE);
        self.settle();
    }
    /// Click into the first field of a part of the window.
    #[track_caller]
    fn field(&mut self, part: Rect) {
        let field = |n: &Node<'_>| matches!(n.accesskit_node().role(), Role::TextInput | Role::MultilineTextInput);
        let found = self.h.query_all_by(|_| true).filter(field).find_map(|n| seen(&n).filter(|r| part.contains(r.center())));
        self.click_at(found.unwrap_or_else(|| panic!("there is no field\n{}", self.all())).left_center() + vec2(8.0, 0.0), PointerButton::Primary, NONE);
    }
    /// Move the pointer there, which shows what a row has to offer.
    #[track_caller]
    fn point(&mut self, label: &str) {
        self.h.hover_at(self.rect(label).center());
        self.h.run_steps(4);
    }
    /// An entry of the menu of something.
    #[track_caller]
    fn menu(&mut self, label: &str, entry: &str) {
        let r = self.rect(label);
        self.click_at(pos2(r.left() + 40.0f32.min(r.width() / 2.0), r.center().y), PointerButton::Secondary, NONE);
        self.click(entry);
    }

    /// Open what is behind an entry of the menu of something.
    #[track_caller]
    fn submenu(&mut self, label: &str, entry: &str) {
        let r = self.rect(label);
        self.click_at(pos2(r.left() + 40.0, r.center().y), PointerButton::Secondary, NONE);
        let there = self.h.query_all_by_label(entry).filter_map(|n| seen(&n)).find(|r| !BAR.contains(r.center()));
        self.h.hover_at(there.unwrap_or_else(|| panic!("there is no {entry:?}\n{}", self.all())).center());
        self.settle();
    }

    // ---- eyes

    /// The words in the bar of the debugger, with what a tooltip adds.
    fn bar(&self) -> String {
        self.h.query_all_by_role(Role::Status).filter_map(|n| label(&n)).collect::<Vec<_>>().join(" | ")
    }
    fn toasts(&self) -> Vec<String> {
        self.h.state().messages().iter().map(|m| m.to_string()).collect()
    }
    /// Everything there is to read, one line each.
    fn all(&self) -> String {
        let mut out = vec![];
        for n in self.h.query_all_by(|_| true) {
            if let Some(r) = seen(&n) && let Some(l) = label(&n) {
                let more = n.accesskit_node().data().description().map(|d| format!("   -- {d}")).unwrap_or_default();
                out.push(format!("{:4.0},{:4.0} {:?} {l:?}{more}", r.left(), r.top(), n.accesskit_node().role()));
            }
        }
        out.join("\n")
    }
    /// What is painted in a part of the window, line by line.
    fn lines(&self, part: Rect) -> Vec<String> {
        fn walk(s: &Shape, clip: Rect, out: &mut Vec<(Pos2, String)>) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                Shape::Text(t) => {
                    let r = Rect::from_min_size(t.pos, t.galley.size());
                    if clip.contains(r.center()) {
                        out.push((r.left_center(), t.galley.text().to_string()));
                    }
                }
                _ => {}
            }
        }
        let mut found = vec![];
        self.h.output().shapes.iter().for_each(|s| walk(&s.shape, s.clip_rect.intersect(part), &mut found));
        found.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        let mut rows: Vec<Vec<(Pos2, String)>> = vec![];
        for t in found {
            match rows.last_mut() {
                Some(r) if t.0.y - r[0].0.y < 5.0 => r.push(t),
                _ => rows.push(vec![t]),
            }
        }
        let line = |mut r: Vec<(Pos2, String)>| {
            r.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
            r.iter().flat_map(|t| t.1.split_whitespace()).collect::<Vec<_>>().join(" ")
        };
        rows.into_iter().map(line).collect()
    }
    fn shot(&mut self, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        let wide = if self.f.name.contains("64") { "x64" } else { "x86" };
        self.h.render().expect("render").save(format!("shots/journey-{name}-{wide}.png")).unwrap();
    }

    // ---- the program and who uses it

    /// The one thing set by hand is that it gets no window.
    fn windowless(&mut self, arguments: &str) {
        let program = self.f.path.clone();
        self.h.state_mut().settings.launches.insert(program.clone(), Launch { program, arguments: arguments.into(), windowless: true, ..Default::default() });
    }
    /// F5 and Enter, which leads to its first instruction. After the end of a run F5 alone does that again.
    #[track_caller]
    fn launch(&mut self, arguments: &str) -> String {
        self.windowless(arguments);
        // The stops of another start count from 1 again.
        let was = self.h.state().debug.view().map(|v| v.pid);
        self.key(NONE, Key::F5);
        if was.is_none() {
            self.settle();
            self.key(NONE, Key::Enter);
        }
        self.until("it starts", |w| w.h.state().debug.view().is_some_and(|v| Some(v.pid) != was && v.stopped()));
        self.settle();
        self.bar()
    }
    /// Let it run on, until it waits for its buttons.
    #[track_caller]
    fn runs(&mut self) {
        self.key(NONE, Key::F5);
        self.until("it runs", |w| w.view().status == Status::Running);
        std::thread::sleep(Duration::from_millis(400));
        self.settle();
    }
    fn address(&self, name: &str) -> u64 {
        let v = self.view();
        let m = v.modules.iter().find(|m| m.name.eq_ignore_ascii_case(&self.f.name)).unwrap();
        m.base + self.f.exports[name]
    }
    /// What a function is called that nobody named.
    fn sub(&self, name: &str) -> String {
        format!("sub_{:X}", if self.f.name.contains("64") { 0x1_4000_0000 } else { 0x40_0000 } + self.f.exports[name])
    }
    /// The instruction it stands at, as its row in the listing is called.
    #[track_caller]
    fn next(&self) -> String {
        self.with(&format!("{:X} ", self.view().ip().unwrap()))
    }
    fn health(&self) -> i32 {
        let me = self.address("me");
        let me = if self.f.name.contains("64") { u64::from_le_bytes(self.read(me)) } else { u32::from_le_bytes(self.read(me)) as u64 };
        self.number(me + 24)
    }
    /// Go there by name, as one does who has read the name.
    #[track_caller]
    fn go(&mut self, to: &str) {
        self.key(CTRL, Key::G);
        self.typed(to);
        self.key(NONE, Key::Enter);
        self.settle();
    }
    fn read<const N: usize>(&self, va: u64) -> [u8; N] {
        let mut b = [0; N];
        self.h.state().debug.memory().unwrap().read(va, &mut b);
        b
    }
    fn number(&self, va: u64) -> i32 {
        i32::from_le_bytes(self.read(va))
    }
    /// Press a button of the game, whether it stands still or not.
    fn press(&self, button: u32) {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent}};
        let name: Vec<u16> = format!("Local\\hexed-press-{}-{button}\0", self.view().pid).encode_utf16().collect();
        unsafe {
            let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            assert!(!h.is_null(), "no such button");
            SetEvent(h);
            CloseHandle(h);
        }
    }
    /// Press it, and wait until the game is done with that.
    #[track_caller]
    fn play(&mut self, button: u32) {
        let at = self.address("pressed");
        let before = self.number(at);
        self.press(button);
        self.until("the game has seen the button", |w| w.number(at) > before);
    }
}

/// Where it is, if it can be seen.
fn seen(n: &Node<'_>) -> Option<Rect> {
    n.accesskit_node().bounding_box()?;
    Some(n.rect()).filter(|r| r.is_positive() && Rect::from_min_size(Pos2::ZERO, SIZE).contains(r.center()))
}
fn label(n: &Node<'_>) -> Option<String> {
    let n = n.accesskit_node();
    n.label().or(n.value()).filter(|l| !l.is_empty())
}

const QUIT: u32 = 0;
const ARROW: u32 = 1;
const FALL: u32 = 2;

static GAME: LazyLock<Vec<Fixture>> = LazyLock::new(|| stranger("game", "stripped"));
static CHANGED: LazyLock<Vec<Fixture>> = LazyLock::new(|| stranger("game", "changed"));

/// Find what lowers the health, and take it out.
#[test]
fn what_lowers_the_health() {
    for f in CHANGED.iter() {
        let mut w = Window::new(f);
        assert_eq!(w.launch(""), "Stopped at the start");
        w.runs();
        w.key(CTRL, Key::F);
        w.settle();
        w.click("Value");
        w.typed("100");
        for (button, now) in [(ARROW, "93"), (FALL, "83")] {
            w.play(button);
            w.click("less");
            w.settle();
            w.sees(PANEL, "1 of 1");
            w.sees(PANEL, now);
        }
        w.key(NONE, Key::F9);
        w.settle();
        w.says("Stops when 4 bytes at ");
        w.until("it is watched", |w| w.view().breakpoints.iter().any(|b| b.address.is_some()));
        // The stop names the writer.
        let bar = w.stops(|w| w.press(ARROW));
        assert!(bar.contains(": 53 → 4C") && bar.contains("by sub_"), "{bar}");
        w.sees(CODE, "+0x18], ");
        w.click("Make a type");
        w.settle();
        w.sees(PANEL, "seen running");
        w.field(PANEL);
        w.key(CTRL, Key::A);
        w.h.event(Event::Paste("struct Player { char name[16]; float x, y; int health; int armour; void* weapon; };".into()));
        w.settle();
        w.sees(PANEL, "health int32_t 76");
        w.click("Keep this type");
        w.settle();
        w.says("Player is among your types");
        w.sees(CODE, "+Player.health], ");
        w.sees(CODE, "+Player.armour]");
        assert!(!w.lines(CODE).iter().any(|l| l.contains("+0x18], ")), "one place, one name");
        let bar = w.bar();
        assert!(bar.starts_with("Player.health: 53 → 4C"), "{bar}");
        // To the branch above, the next time it comes by.
        let armour = w.with("+0x1C]");
        w.click(&armour);
        w.key(NONE, Key::F9);
        w.key(NONE, Key::F5);
        assert!(w.stops(|w| w.press(ARROW)).starts_with("Stopped at breakpoint"));
        for _ in 0..4 {
            if !w.lines(INSPECTOR).iter().any(|l| l.contains("will not jump")) {
                w.stops(|w| w.key(NONE, Key::F10));
            }
        }
        w.sees(INSPECTOR, "will not jump , because");
        w.answers(|w| w.palette("take the other way"));
        w.says("Takes the other way this once");
        w.click("Always take it");
        w.settle();
        w.until("the program is changed", |w| w.lines(CODE).iter().any(|l| l.contains("jmp short")));
        w.key(CTRL, Key::S);
        w.settle();
        w.says("Kept 1 byte in game");
        w.click("Show the file");
        w.settle();
        assert_eq!(w.doc().name, f.name);
        assert_eq!(w.doc().buffer.view().byte(w.doc().view.cursor), Some(0xEB), "at what changed");
        w.sees(CODE, "jmp short");
        w.key(CTRL, Key::S);
        w.settle();
        w.says("the program being debugged runs from it");
        // Another way to lose health, met for the first time. What is known has a name there as well.
        w.key(NONE, Key::F5);
        w.settle();
        let bar = w.stops(|w| w.press(FALL));
        assert!(bar.starts_with("Player.health: 4C → 42"), "{bar}");
        w.sees(CODE, "+Player.health], ");
        w.key(SHIFT, Key::F5);
        w.until("it is gone", |w| !w.view().alive());
        w.settle();
        w.key(CTRL, Key::S);
        w.settle();
        w.says("Saved game");
        // The arrow does nothing any more.
        assert_eq!(w.launch(""), "Stopped at the start");
        w.runs();
        assert!(w.stops(|w| w.press(ARROW)).starts_with("Stopped at breakpoint"), "it is still there");
        w.key(NONE, Key::F9);
        w.runs();
        w.play(ARROW);
        let bar = w.stops(|w| w.press(QUIT));
        assert_eq!(w.view().status, Status::Exited(100), "{bar}");
    }
}

static KEYCHECK: LazyLock<Vec<Fixture>> = LazyLock::new(|| stranger("keycheck", "stripped"));
const CHECK: u32 = 1;

/// What is it that a button sets off, and what does it compare the key with?
#[test]
fn where_a_key_is_checked() {
    for f in KEYCHECK.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.palette("Learn while it runs");
        w.says("Learning while it runs");
        w.settle();
        w.runs();
        let mut bar = w.stops(|w| w.click("Pause"));
        // The first time it gets somewhere takes longer, so it may well be found there and not where it waits.
        // It waits in Windows, or has just come back from there: that call of its own is being learned.
        let waits = |w: &Window, bar: &str| bar.contains("called by main") || w.view().ip().and_then(|ip| w.view().module_at(ip).map(|m| m.name.eq_ignore_ascii_case(&w.f.name))) == Some(true);
        for _ in 0..3 {
            if waits(&w, &bar) {
                break;
            }
            w.runs();
            bar = w.stops(|w| w.click("Pause"));
        }
        assert!(bar.starts_with("Paused") && waits(&w, &bar), "{bar}");
        w.runs();
        w.play(CHECK);
        w.stops(|w| w.click("Pause"));
        w.key(CTRL, Key::Num2);
        // The check, and what it calls to build the right key. The clock ran before.
        w.until("what is new is counted", |w| w.seek("New in this round 2").is_some());
        w.click("New in this round 2");
        w.settle();
        let (check, build) = (w.sub("check"), w.sub("build_key"));
        w.sees(PANEL, &check);
        w.sees(PANEL, &build);
        w.key(CTRL, Key::P);
        w.settle();
        w.click(&format!("Record {check}, new in this round"));
        w.until("it runs", |w| w.view().status == Status::Running);
        assert_eq!(w.stops(|w| w.press(CHECK)), "Recorded to the return");
        w.click(&check);
        w.settle();
        w.sees(CODE, "call [lstrcmpA] = -1");
        let call = w.rect(&w.with("[lstrcmpA]"));
        w.h.hover_at(pos2(call.left() + 86.0, call.center().y));
        w.h.run_steps(60);
        w.sees(ALL, "lstrcmpA ( \"abc\" , \"K7-0B873241\" ) = -1");
        // From the right key to who wrote it.
        w.click(&w.with("\"K7-"));
        w.settle();
        w.typed("w");
        w.sees(PANEL, "exact");
        w.sees(PANEL, &format!("written at {build}+"));
        w.click(&w.with(": written at"));
        w.settle();
        assert!(w.bar().contains(" of "), "{}", w.bar());
        w.sees(CODE, &build);
    }
}

static UNPACKS: LazyLock<Vec<Fixture>> = LazyLock::new(|| stranger("unpacks", "stripped"));

/// Let a packed program unpack itself, and read what came out of it as a file.
#[test]
fn a_program_that_unpacks_itself() {
    for (f, far) in UNPACKS.iter().flat_map(|f| [(f, false), (f, true)]) {
        let mut w = Window::new(f);
        w.sees(PANEL, "Packed code in .packed");
        // Nothing runs yet, so that comes first.
        w.windowless(if far { "far" } else { "" });
        w.click("Run to new code");
        w.settle();
        assert_eq!(w.stops(|w| w.key(NONE, Key::Enter)), "Stopped at the start");
        w.click("More");
        w.settle();
        assert_eq!(w.stops(|w| w.click("Run to code that is not there yet")), "Stopped in new code");
        w.sees(CODE, "test eax, eax");
        let nobody = w.lines(CODE).iter().any(|l| l.contains("[GetCurrentProcessId]"));
        assert!(!nobody, "the program looked it up by itself");
        // What is said about it moves along. For a call the name is that of what it calls.
        w.key(NONE, Key::F2);
        w.settle();
        w.typed("begins_here");
        w.key(NONE, Key::Enter);
        w.settle();
        w.sees(CODE, "begins_here");
        w.click("More");
        w.settle();
        w.click(if far { "Open this memory as a file" } else { "Open this module as a file" });
        w.settle();
        assert!(w.doc().live.is_none() && w.doc().buffer.path.is_none(), "a new file in front");
        w.sees(CODE, "test eax, eax");
        if far {
            // Without addresses a name has become a note, where it was given.
            w.go(if f.name.contains("64") { "100" } else { "80" });
            w.sees(CODE, "begins_here");
        } else {
            w.sees(CODE, "begins_here");
            w.sees(CODE, "call [GetCurrentProcessId]");
        }
        w.key(CTRL, Key::Tab);
        w.settle();
        w.stops(|w| w.key(NONE, Key::F5));
        assert_eq!(w.view().status, Status::Exited(42));
    }
}

static CRASHES: LazyLock<Vec<Fixture>> = LazyLock::new(|| stranger("crashes", "stripped"));

/// From the words about a crash to who is to blame, and past it.
#[test]
fn why_it_crashes() {
    for (f, freed) in CRASHES.iter().flat_map(|f| [(f, false), (f, true)]) {
        let mut w = Window::new(f);
        w.launch(if freed { "freed" } else { "" });
        let cause = match (freed, f.name.contains("64")) {
            (false, _) => "Reads address 0: ",
            (_, true) => "Reads address 6867666564636261: ",
            _ => "Reads address 64636261: ",
        };
        let crash = w.stops(|w| w.key(NONE, Key::F5));
        assert!(crash.starts_with(cause) && crash.contains("\nfrom ["), "{crash}");
        assert_eq!(crash.contains("which is the text \"abcd"), freed, "{crash}");
        w.sees(BAR, "+");
        w.click("More");
        w.click("Where the bad value came from");
        w.settle();
        w.sees(PANEL, "worked out");
        w.sees(PANEL, "Record the function to see more");
        // Once more, and this time written down from the call that is to blame.
        w.go(&w.sub("turn"));
        w.key(NONE, Key::F9);
        w.settle();
        w.restart();
        for _ in 0..4 {
            assert_eq!(w.stops(|w| w.key(NONE, Key::F5)), "Stopped at breakpoint");
        }
        assert_eq!(w.stops(|w| w.key(CTRL, Key::F11)), crash);
        w.key(CTRL, Key::P);
        w.settle();
        w.click("Where the bad value came from");
        w.settle();
        w.sees(PANEL, "exact");
        let writer = w.sub(if freed { "scribble" } else { "put_down" });
        w.sees(PANEL, &format!("written at {writer}"));
        // One step back at a time is the same way, only longer.
        w.key(ALT, Key::F10);
        w.settle();
        assert!(w.bar().contains(" of "), "{}", w.bar());
        w.click(&w.with(": written at"));
        w.settle();
        w.sees(BAR, &writer);
        w.sees(BAR, "Now");
        w.key(ALT, Key::F11);
        w.key(ALT, Key::F10);
        w.settle();
        w.palette("go on from here");
        w.until("it is back", |w| w.view().stopped() && w.bar() == "Stopped after a step");
        w.settle();
        w.sees(BAR, &writer);
        let next = w.next();
        assert!(w.lines(CODE).iter().any(|l| l.contains(next.split(' ').nth(1).unwrap())), "the listing went along to {next}");
        if freed {
            continue;
        }
        // Without this write it works.
        w.answers(|w| w.palette("skip this instruction"));
        w.key(NONE, Key::F5);
        w.until("it is over or stands", |w| !w.view().alive() || w.view().stopped());
        while w.view().alive() {
            w.stops(|w| w.key(NONE, Key::F5));
        }
        assert_eq!(w.view().status, Status::Exited(6 * 14));
    }
}

static HAPPENS: LazyLock<Vec<Fixture>> = LazyLock::new(|| stranger("happens", "stripped"));

/// Rows for things that happen, each with what it is only about.
#[test]
fn things_that_happen() {
    const THROW: u32 = 1;
    const TOUCH: u32 = 2;
    const LOAD: u32 = 3;
    const SAY: u32 = 5;
    for f in HAPPENS.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.click("Breakpoints");
        w.click("Add a breakpoint");
        w.click(&w.with("Stop at exceptions in happens"));
        w.settle();
        w.sees(LISTS, "Any exception");
        w.sees(LISTS, &format!("if module(caller) == \"{}\"", f.name));
        w.runs();
        let bar = w.stops(|w| w.press(THROW));
        assert!(bar.starts_with("Exception E0001235\ncalled by sub_"), "{bar}");
        w.click("Pass the exception to the program");
        w.settle();
        w.sees(BAR, "Running");
        w.until("the program has seen to it", |w| w.number(w.address("handled")) == 1);
        let bar = w.stops(|w| w.press(TOUCH));
        assert!(bar.starts_with("Reads address 10: "), "{bar}");
        w.click("Do not stop for this exception again");
        w.settle();
        w.sees(LISTS, "access violation");
        w.sees(LISTS, "Passed to the program");
        w.click("Pass the exception to the program");
        w.settle();
        w.play(TOUCH);
        assert_eq!(w.number(w.address("handled")), 3);
        for (entry, row, filter) in [("Stop when a module loads", "A module loads", "version"), ("Stop when the program prints a text", "The program prints a text", "error")] {
            w.click("Add a breakpoint");
            w.click(entry);
            w.sees(LISTS, row);
            w.settle();
            w.point(&format!("Breakpoint {row}"));
            w.click(&format!("Filter of {row}"));
            w.typed(filter);
            w.key(NONE, Key::Enter);
            w.settle();
            w.sees(LISTS, &format!("with {filter}"));
        }
        let bar = w.stops(|w| w.press(LOAD));
        assert!(bar.starts_with("version.dll has loaded\ncalled by main"), "{bar}");
        w.runs();
        let bar = w.stops(|w| w.press(SAY));
        assert!(bar.starts_with("The program prints \"error: no such door\"\ncalled by main"), "{bar}");
        w.menu("Breakpoint The program prints a text", "Log and go on");
        w.runs();
        w.play(SAY);
        w.click("Log");
        w.settle();
        assert_eq!(w.lines(LISTS).iter().filter(|l| l.contains("error: no such door")).count(), 2);
    }
}

/// Who waits for whom, and a thread that has to stand still.
#[test]
fn threads_and_who_waits() {
    const THREAD: u32 = 4;
    const LOCK: u32 = 6;
    for f in HAPPENS.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.runs();
        w.click("Breakpoints");
        w.click("Add a breakpoint");
        w.click("Stop when a thread starts");
        w.sees(LISTS, "A thread starts");
        let bar = w.stops(|w| w.press(THREAD));
        assert!(bar.starts_with("A thread begins with ThreadProc_"), "{bar}");
        w.click("Threads");
        w.settle();
        let thread = format!("Thread {}", w.view().thread);
        w.menu(&thread, "Hold this thread");
        w.settle();
        w.runs();
        w.sees(LISTS, "Held");
        let laps = w.address("laps");
        let before = w.number(laps);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(w.number(laps), before);
        w.menu(&thread, "Let this thread run again");
        w.until("it runs again", |w| w.number(laps) > before);
        // Two that have each what the other one wants.
        let bar = w.stops(|w| w.press(LOCK));
        assert!(bar.starts_with("A thread begins with ThreadProc_"), "{bar}");
        w.runs();
        let bar = w.stops(|w| w.click("Pause"));
        assert!(bar.starts_with("Paused\n") && bar.contains(" wait for each other"), "{bar}");
        assert_eq!(w.lines(LISTS).iter().filter(|l| l.contains("Waits for ")).count(), 2);
    }
}

/// A watch on a path stays with what the path leads to.
#[test]
fn a_watch_follows_its_path() {
    const SWAP: u32 = 5;
    for f in GAME.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.runs();
        w.stops(|w| w.click("Pause"));
        let path = format!("[{}+{:X}]+18", f.name, f.exports["me"]);
        w.click("Watch a value");
        w.typed(&format!("dword [{path}] as health"));
        w.key(NONE, Key::Enter);
        w.settle();
        w.sees(REGISTERS, "health 64 100");
        w.key(NONE, Key::F9);
        w.settle();
        w.click("Breakpoints");
        w.settle();
        w.sees(LISTS, &path);
        w.sees(LISTS, "Writes to 4 bytes");
        w.runs();
        let bar = w.stops(|w| w.press(ARROW));
        assert!(bar.starts_with(&format!("{path}: 64 → 5D\nby {}+", w.sub("arrow"))), "{bar}");
        let old = w.view().breakpoints[0].address;
        w.runs();
        // Somebody else is hit from now on, whose health lies elsewhere.
        w.play(SWAP);
        w.until("the watch has gone along", |w| w.view().breakpoints[0].address != old);
        let bar = w.stops(|w| w.press(ARROW));
        assert!(bar.starts_with(&format!("{path}: 46 → 3F")), "{bar}");
        w.sees(REGISTERS, "health 3F");
        w.sees(LISTS, "2 hits");
    }
}

static SHARED: LazyLock<Vec<Fixture>> = LazyLock::new(|| stranger("shared", "stripped"));
static NAMED: LazyLock<Fixture> = LazyLock::new(|| build("shared", 64).expect("the x64 compiler"));
const HURT: u32 = 1;
const TICK: u32 = 2;
const BEGIN: u32 = 3;
const END: u32 = 4;
const STING: u32 = 5;
const THROW: u32 = 6;
const WRITE: u32 = 7;

/// A path through a pointer that is not there yet leads somewhere as soon as it is, and nowhere once it is
/// gone.
#[test]
fn a_watch_waits_for_its_path() {
    for f in SHARED.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.runs();
        w.play(BEGIN);
        w.stops(|w| w.click("Pause"));
        let path = format!("[[{}+{:X}]+8]", f.name, f.exports["world"]);
        w.click("Watch a value");
        w.typed(&format!("dword [{path}]"));
        w.key(NONE, Key::Enter);
        w.settle();
        w.key(NONE, Key::F9);
        w.settle();
        w.click("Breakpoints");
        w.settle();
        w.runs();
        let hurt = format!("{path}: 64 → 5D\nby ");
        let bar = w.stops(|w| w.press(HURT));
        assert!(bar.starts_with(&hurt), "{bar}");
        w.restart();
        let point = |w: &Window| w.view().breakpoints[0].clone();
        assert!(point(&w).address.is_none() && point(&w).error.contains("cannot be read"), "{:?}", point(&w));
        w.runs();
        w.play(BEGIN);
        w.until("the watch has a place", |w| point(w).address.is_some() && point(w).error.is_empty());
        let bar = w.stops(|w| w.press(HURT));
        assert!(bar.starts_with(&hurt), "{bar}");
        w.runs();
        w.play(END);
        w.until("the watch has none", |w| point(w).address.is_none() && !point(w).error.is_empty());
    }
}

/// What goes through the same helper as a value of a type is not one for that.
#[test]
fn a_helper_that_many_use() {
    for f in SHARED.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.runs();
        w.play(BEGIN);
        w.key(CTRL, Key::F);
        w.settle();
        w.click("Value");
        w.typed("100");
        w.play(STING);
        w.click("less");
        w.settle();
        w.sees(PANEL, "1 of 1");
        w.key(NONE, Key::F9);
        w.settle();
        w.stops(|w| w.press(STING));
        w.click("Make a type");
        w.settle();
        w.field(PANEL);
        w.key(CTRL, Key::A);
        w.h.event(Event::Paste("struct Player { int health; int armour; char name[16]; };".into()));
        w.settle();
        w.click("Keep this type");
        w.settle();
        w.sees(CODE, "+Player.health], ");
        w.runs();
        let bar = w.stops(|w| w.press(HURT));
        assert!(bar.starts_with("Player.health: 5E → 57"), "{bar}");
        // The number that is lowered here is that of a player only this time.
        let named = |w: &Window| w.lines(CODE).iter().any(|l| l.contains("Player."));
        assert!(!named(&w), "{:#?}", w.lines(CODE));
        let timer = w.address("timer");
        let timer = if f.name.contains("64") { u64::from_le_bytes(w.read(timer)) } else { u32::from_le_bytes(w.read(timer)) as u64 };
        w.go(&format!("{timer:X}"));
        w.key(NONE, Key::F9);
        w.settle();
        w.runs();
        let bar = w.stops(|w| w.press(TICK));
        assert!(bar.starts_with(&format!("{timer:X}: 55 → 54")), "{bar}");
        // What was said about a register can be taken back, and that lasts.
        w.go(&w.sub("sting"));
        w.submenu(&w.with("], 0xFFFFFFFD"), "More");
        w.click(&w.with("Forget that "));
        w.settle();
        assert!(!named(&w), "{:#?}", w.lines(CODE));
        w.runs();
        let bar = w.stops(|w| w.press(STING));
        assert!(bar.starts_with("Player.health: 57 → 54"), "{bar}");
        assert!(!named(&w), "{:#?}", w.lines(CODE));
    }
}

/// The name of who throws may end like that of who handles it.
#[test]
fn whose_handler_it_is() {
    let mut w = Window::new(&NAMED);
    w.launch("");
    w.runs();
    w.click("Breakpoints");
    w.click("Add a breakpoint");
    w.click(&w.with("Stop at exceptions in shared"));
    w.sees(LISTS, "Any exception");
    let bar = w.stops(|w| w.press(THROW));
    assert!(bar.starts_with("Exception E0001235\ncalled by run_throws, throws may handle it"), "{bar}");
}

/// Going on where less is on the stack than now, or more, is a mistake that has to be made twice.
#[test]
fn where_the_stack_is_another() {
    for f in SHARED.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.go(&w.sub("write"));
        w.key(NONE, Key::F9);
        w.settle();
        w.runs();
        w.stops(|w| w.press(WRITE));
        let first = w.view().ip();
        let start = w.address("write");
        let rows = w.h.query_all_by(|_| true).filter(|n| seen(n).is_some()).filter_map(|n| label(&n));
        let mut code: Vec<(u64, String)> = rows.filter_map(|l| Some((u64::from_str_radix(l.split(' ').next()?, 16).ok()?, l))).filter(|l| (start..start + 0x80).contains(&l.0)).collect();
        code.sort();
        let behind: Vec<String> = code.windows(2).filter(|p| p[0].1.contains(" call ")).map(|p| p[1].1.clone()).collect();
        assert!(behind.len() >= 2, "{code:#?}");
        for row in behind {
            w.click(&row);
            w.palette("go on from here");
            w.settle();
            w.says("The stack is not as it was there");
            assert_eq!(w.view().ip(), first, "{row}");
        }
    }
}

/// Whoever starts again right after setting a breakpoint wants it to be there.
#[test]
fn nothing_is_forgotten_at_a_restart() {
    for f in SHARED.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.go(&w.sub("begin"));
        let pid = w.view().pid;
        // The engine has its hands full, as on a busy machine, and does not get to it before the next key.
        let main = w.address("write");
        w.h.state().debug.session.as_ref().unwrap().send(Do::Learn(Learn { on: true, round: 1, starts: vec![Place::Address(main); 3_000_000], ..Default::default() }));
        w.h.key_press(Key::F9);
        w.h.key_press_modifiers(CTRL.plus(SHIFT), Key::F5);
        w.h.step();
        w.until("it starts again", |w| w.h.state().debug.view().is_some_and(|v| v.pid != pid && v.stopped()));
        w.settle();
        assert_eq!(w.view().breakpoints.len(), 1);
        w.runs();
        assert!(w.stops(|w| w.press(BEGIN)).starts_with("Stopped at breakpoint"));
    }
}

/// Logs are set where the thing to log is seen, and their lines lead back to where and when.
#[test]
fn logs_from_everywhere() {
    const DOOR: u32 = 4;
    for f in GAME.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.key(CTRL, Key::Num2);
        w.settle();
        w.field(PANEL);
        w.typed("wsprintfA");
        w.menu("wsprintfA", "Log it without stopping");
        w.settle();
        w.field(PANEL);
        w.key(CTRL, Key::A);
        w.typed("OutputDebugStringA");
        w.click("OutputDebugStringA");
        w.settle();
        w.key(CTRL.plus(SHIFT), Key::X);
        w.settle();
        // Now and then some bytes in ntdll look like a pointer there too, depending on where the program lies.
        w.sees(PANEL, "ptr [OutputDebugStringA]");
        w.click("Log all of these");
        w.settle();
        w.says("Logs at 2 places");
        w.runs();
        w.play(DOOR);
        w.stops(|w| w.click("Pause"));
        w.click("Log");
        w.settle();
        w.sees(LISTS, "\"door %d is locked\" , 7 ) = 10");
        w.sees(LISTS, "OutputDebugStringA ( \"door 7 is locked\" )");
        w.sees(LISTS, "door 7 is locked");
    }
    for f in KEYCHECK.iter() {
        let mut w = Window::new(f);
        w.launch("");
        w.key(CTRL, Key::Num2);
        w.settle();
        w.field(PANEL);
        w.typed("lstrcmpA");
        w.click("lstrcmpA");
        w.settle();
        w.key(CTRL.plus(SHIFT), Key::X);
        w.settle();
        w.click("Stop at all of these");
        w.settle();
        w.runs();
        assert!(w.stops(|w| w.press(CHECK)).starts_with("Stopped at breakpoint"));
        let place = w.next();
        // What is offered at such a stop makes a log of it.
        w.key(CTRL, Key::P);
        w.settle();
        w.click(&w.with("Log what "));
        w.settle();
        w.says("and no longer stops");
        w.runs();
        w.play(CHECK);
        w.stops(|w| w.click("Pause"));
        w.click("Log");
        w.settle();
        w.sees(LISTS, "lstrcmpA(\"abc\", \"K7-0B873241\")");
        w.click(&w.with("lstrcmpA(\"abc\""));
        w.settle();
        w.with(&place);
    }
}

/// Every way to lead the program elsewhere, from every place that offers it.
#[test]
fn another_course() {
    const DOOR: u32 = 4;
    for f in GAME.iter() {
        let mut w = Window::new(f);
        w.launch("");
        for (i, way) in ["button", "more", "palette"].into_iter().enumerate() {
            w.runs();
            w.stops(|w| w.click("Pause"));
            let bar = w.stops(|w| {
                match way {
                    "button" => w.click("Run back to your code"),
                    "more" => {
                        w.click("More");
                        w.click("Run back to your code");
                    }
                    _ => w.palette("run back to your code"),
                }
                w.press(ARROW);
            });
            assert!(bar.starts_with("Stopped after a step"), "{way}: {bar}");
            w.sees(BAR, "main");
            assert_eq!(w.health(), 100 - 7 * i as i32, "right behind the wait");
        }
        w.go(&w.sub("arrow"));
        w.key(NONE, Key::F9);
        w.settle();
        assert!(w.stops(|w| w.key(NONE, Key::F5)).starts_with("Stopped at breakpoint"));
        while !w.next().contains(" jle ") {
            w.stops(|w| w.key(NONE, Key::F10));
        }
        // The branch over what hurts.
        w.answers(|w| w.menu(&w.next(), "Take the other way"));
        w.says("Takes the other way this once");
        assert!(w.next().contains(" lock inc "), "{}", w.next());
        // And the count of it, in the menu of the row.
        w.answers(|w| w.menu(&w.next(), "Skip this instruction"));
        assert!(w.next().contains(" ret"), "{}", w.next());
        assert_eq!(w.health(), 86);
        // Once more from its start, this time for real.
        let first = w.with(&format!("{:X} ", w.address("arrow")));
        w.submenu(&first, "Run");
        w.answers(|w| w.click("Go on from here"));
        assert_eq!(w.next(), first);
        w.go(&w.sub("open_door"));
        w.key(NONE, Key::F9);
        w.settle();
        let hit = w.number(w.address("pressed"));
        w.key(NONE, Key::F5);
        w.until("the arrow has hit", |w| w.number(w.address("pressed")) > hit);
        assert!(w.health() < 86, "{}", w.health());
        assert!(w.stops(|w| w.press(DOOR)).starts_with("Stopped at breakpoint"));
        // A call that is not made has to give something back all the same.
        while !w.next().contains(" call ") {
            w.stops(|w| w.key(NONE, Key::F10));
        }
        w.palette("skip this instruction");
        w.settle();
        w.sees(ALL, "What should it have returned?");
        w.typed("3");
        w.answers(|w| w.key(NONE, Key::Enter));
        w.with("ax 3");
        w.runs();
    }
}

static LINES: LazyLock<Vec<Fixture>> = LazyLock::new(|| [64, 32].into_iter().filter_map(|bits| build("source_ui", bits)).collect());
const TEXT: &str = include_str!("fixtures/source_ui.cpp");

/// The line with `// @name`.
fn line(name: &str) -> usize {
    TEXT.lines().position(|l| l.ends_with(&format!("// @{name}"))).unwrap() + 1
}

/// Text and program together: from line to line, over a line that logs, back to another one, and a line
/// that has two ways in.
#[test]
fn a_program_with_its_source() {
    for f in LINES.iter() {
        let mut w = Window::new(f);
        w.palette("put code in the middle");
        w.settle();
        w.go("play");
        w.key(NONE, Key::F9);
        w.settle();
        w.launch("");
        let bar = w.stops(|w| w.key(NONE, Key::F5));
        assert!(bar.starts_with("Stopped at breakpoint"), "{bar}");
        w.key(NONE, Key::F12);
        w.settle();
        w.click_line("call");
        w.key(SHIFT, Key::F9);
        w.settle();
        w.typed("{i} of {rounds}");
        w.key(NONE, Key::Enter);
        w.settle();
        let at = |w: &mut Window, name: &str| w.sees(BAR, &format!("source_ui.cpp:{}", line(name)));
        let here = |w: &Window| (0..TEXT.lines().count()).find(|n| (w.lines(BAR)[0].clone() + " ").contains(&format!("source_ui.cpp:{n} "))).unwrap_or_else(|| panic!("{:?}", w.lines(BAR)));
        // The line that logs does not stop the step that runs over it.
        let mut lines = vec![];
        while lines.len() < 9 && lines.last() != Some(&line("templates")) {
            w.stops(|w| w.key(NONE, Key::F10));
            lines.push(here(&w));
        }
        // The compiler has made one line of the loop.
        assert_eq!(lines, [line("play_first"), line("loop"), line("call"), line("templates")]);
        at(&mut w, "templates");
        w.click("Log");
        w.settle();
        for i in 0..3 {
            w.sees(LISTS, &format!("{i} of 3"));
        }
        // Back to the first line, and through the lines behind it once more.
        w.click_line("play_first");
        w.answers(|w| w.palette("go on from here"));
        at(&mut w, "play_first");
        // Whichever way a line is entered, it is stopped at.
        w.go("doors");
        w.click_line("doors");
        w.key(NONE, Key::F9);
        w.settle();
        for _ in 0..2 {
            assert!(w.goes_on().starts_with("Stopped at breakpoint"));
            at(&mut w, "doors");
        }
        w.goes_on();
        assert!(!w.view().alive(), "both calls have gone by: {}", w.bar());
    }
}
