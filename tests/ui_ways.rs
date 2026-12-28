//! The ways through a program: whoever goes somewhere arrives where they read, opens it in a tab or beside with the
//! same gestures everywhere, and never has the keyboard in the bytes without having put it there.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod window;

use common::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use hexed::{
    core::buffer::Buffer,
    re::decompile::{Decompiler, serve},
    ui::{
        doc::{Action, Doc},
        panes::{Hold, View as Shown},
        source,
    },
};
use std::{
    process::Command,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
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

static FIXTURE: LazyLock<Fixture> = LazyLock::new(|| build("pseudo_ui", 64).expect("the x64 compiler"));
const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;
const L: PointerButton = PointerButton::Primary;
const M: PointerButton = PointerButton::Middle;

struct W {
    h: H,
}

impl W {
    fn new() -> Self {
        let mut h = blank([1700.0, 940.0]);
        h.state_mut().source.pseudo.decompiler = decompiler();
        h.state_mut().add(Buffer::open(&FIXTURE.path).unwrap());
        let mut w = W { h };
        w.settle();
        w
    }
    fn settle(&mut self) {
        for _ in 0..2 {
            self.h.run_steps(8);
            let start = Instant::now();
            while self.h.state().busy() && start.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(2));
                self.h.step();
            }
        }
        self.h.run_steps(14);
    }
    fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.settle();
    }
    fn at(&self, name: &str) -> u64 {
        let i = self.doc().image.as_ref().unwrap();
        i.va_to_offset(i.symbols.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no {name}")).va).unwrap()
    }
    fn name(&self, at: u64) -> String {
        self.doc().va(at).and_then(|va| self.doc().image.as_ref()?.locate(va)).unwrap_or(format!("@{at:X}"))
    }
    fn key(&mut self, m: Modifiers, k: Key) {
        self.h.key_press_modifiers(m, k);
        self.settle();
    }
    fn text(&mut self, s: &str) {
        self.h.event(Event::Text(s.into()));
        self.settle();
    }
    fn mouse(&mut self, p: Pos2, button: PointerButton, modifiers: Modifiers, times: usize) {
        self.h.hover_at(p);
        self.h.event_modifiers(Event::PointerMoved(p), modifiers);
        self.h.step();
        for _ in 0..times {
            for pressed in [true, false] {
                self.h.event_modifiers(Event::PointerButton { pos: p, button, pressed, modifiers }, modifiers);
                self.h.step();
            }
        }
        self.settle();
    }
    fn rect(&self, id: u64) -> Option<Rect> {
        self.h.state().panes.rect(id).map(|r| r.1)
    }
    /// The row of a call in the listing: the link of its target.
    fn call(&self, pane: u64, to: &str) -> Pos2 {
        let r = self.rect(pane).unwrap();
        let at = self.at(to);
        let label = format!("Follow to {at:X}");
        let all: Vec<Rect> = self.h.query_all_by_label(&label).map(|n| n.rect()).collect();
        all.iter().find(|q| r.contains(q.center())).unwrap_or_else(|| panic!("{label} not seen in {pane} {r:?}: {all:?}")).center()
    }
    /// The address at the left of that row.
    fn row(&self, pane: u64, to: &str) -> Pos2 {
        pos2(self.rect(pane).unwrap().left() + 60.0, self.call(pane, to).y)
    }
    fn word(&self, pane: u64, line: &str, word: &str) -> Pos2 {
        let r = self.rect(pane).unwrap();
        let of = |n: egui_kittest::Node<'_>| {
            let said = n.accesskit_node().value()?;
            let (number, text) = said.strip_prefix("Line ")?.split_once(": ")?;
            Some((number.parse::<usize>().ok()?, n.rect(), text.to_string()))
        };
        let (n, q, _) = self.h.query_all_by_label_contains("Line ").filter_map(of).find(|l| r.contains(l.1.center()) && l.2.contains(line)).unwrap_or_else(|| panic!("no {line} in {pane}"));
        let raw = source::pseudocode(self.h.state(), pane).unwrap().lines().nth(n - 1).unwrap().to_string();
        let col = raw.find(word).unwrap();
        pos2(q.left() + 26.0 + 3.0 * 6.6 + 14.0 + (col as f32 + word.len() as f32 / 2.0) * 7.2, q.center().y)
    }
    fn focused(&self) -> u64 {
        self.h.state().panes.focused().unwrap().id
    }

    fn view(&self) -> Shown {
        self.h.state().panes.focused().unwrap().view
    }
    /// Panes of code and bytes that have a place of their own.
    fn tabs(&self) -> Vec<u64> {
        self.h.state().panes.layout().groups().flat_map(|(_, g)| g.here()).filter(|p| p.hold != Hold::Follow).map(|p| p.id).collect()
    }
    /// Where a pane stands: the function, with how far into it.
    fn stands(&self, pane: u64) -> String {
        let s = self.h.state();
        if s.panes.layout().pane(pane).unwrap().view == Shown::Pseudo {
            return source::function(s, s.panes.layout().pane(pane).unwrap()).unwrap_or_default();
        }
        let at = s.view_of(pane).map_or(self.doc().code(), |v| v.cursor);
        self.name(at)
    }
    fn follower(&self) -> String {
        self.name(self.doc().code())
    }
    /// Reading a function in a view, as after a click into it.
    fn read(&mut self, name: &str, view: Shown) {
        let at = self.at(name);
        self.act(Action::Goto(at));
        self.act(Action::Reveal(view));
        assert_eq!(self.view(), view);
    }
    /// A letter that means nothing where code is read, and overwrites a byte in the grid.
    fn harmless(&mut self) {
        self.text("a");
        assert!(!self.doc().buffer.dirty(), "a letter went into the bytes");
        self.key(NONE, Key::Escape);
    }
    fn row_of(&self, label: &str) -> Pos2 {
        let r = self.h.query_all_by_label(label).map(|n| n.rect()).find(|r| r.left() < 340.0).unwrap_or_else(|| panic!("no row {label}"));
        pos2(r.left() + 60.0, r.top() + 10.0)
    }
}

/// Both views of code, as the rules are the same in both.
const CODE: [Shown; 2] = [Shown::Disassembly, Shown::Pseudo];

#[test]
fn going_somewhere_leaves_the_keyboard_in_the_code() {
    let mut w = W::new();
    for view in CODE {
        for key in [Key::P, Key::G] {
            w.read("main", view);
            w.key(CTRL, key);
            w.text("total_of");
            w.key(NONE, Key::Enter);
            assert_eq!((w.view(), w.follower().as_str()), (view, "total_of"), "{key:?}");
            w.harmless();
        }
        w.act(Action::Reveal(Shown::Symbols));
        let p = w.row_of("mix");
        w.mouse(p, L, NONE, 1);
        assert_eq!((w.view(), w.follower().as_str()), (view, "mix"));
        w.harmless();
        // And whoever only looked at a list is back with Escape.
        w.act(Action::Reveal(Shown::Symbols));
        w.key(NONE, Key::Escape);
        w.key(NONE, Key::Escape);
        assert_eq!(w.view(), view);
        w.harmless();
    }
    // Whoever works in the bytes stays there.
    w.act(Action::Reveal(Shown::Bytes));
    w.key(CTRL, Key::G);
    w.text("total_of");
    w.key(NONE, Key::Enter);
    assert_eq!(w.view(), Shown::Bytes);
}

#[test]
fn closing_a_tab_goes_on_beside_it() {
    let mut w = W::new();
    for view in CODE {
        w.read("main", view);
        for name in ["find_export", "total_of", "mix"] {
            w.act(Action::Reveal(view));
            w.act(Action::InTab(w.at(name)));
        }
        let tabs = w.tabs();
        assert_eq!(tabs.iter().map(|t| w.stands(*t)).collect::<Vec<_>>(), ["find_export", "total_of", "mix"], "in the order in which they were opened");
        assert_eq!(w.focused(), tabs[2]);
        // The same function has its tab already.
        w.act(Action::Reveal(view));
        w.act(Action::InTab(w.at("total_of")));
        assert_eq!((w.tabs(), w.focused()), (tabs.clone(), tabs[1]));
        // From one to the next, and back.
        w.key(CTRL | Modifiers::CTRL, Key::PageDown);
        assert_eq!(w.focused(), tabs[2]);
        w.key(CTRL | Modifiers::CTRL, Key::PageUp);
        assert_eq!(w.focused(), tabs[1]);
        // The key closes the tab, and not the file.
        for left in [2, 1, 0] {
            w.key(CTRL, Key::W);
            assert_eq!((w.tabs().len(), w.h.state().docs.len(), w.view()), (left, 1, view));
            w.harmless();
        }
    }
    w.key(CTRL, Key::W);
    assert!(w.h.state().docs.is_empty(), "without a tab it is the file");
}

#[test]
fn a_click_in_a_tab_stays_in_it() {
    let mut w = W::new();
    for view in CODE {
        w.read("main", view);
        w.act(Action::InTab(w.at("main")));
        let tab = w.focused();
        let to = if view == Shown::Pseudo { "total_of" } else { "find_export" };
        let p = if view == Shown::Pseudo { w.word(tab, "total_of(", "total_of") } else { w.call(tab, to) };
        w.mouse(p, L, CTRL, 1);
        assert_eq!((w.focused(), w.stands(tab).as_str(), w.follower().as_str()), (tab, to, "main"), "{view:?}");
        w.key(ALT, Key::ArrowLeft);
        assert!(w.stands(tab).starts_with("main"), "{view:?}: {}", w.stands(tab));
        w.key(CTRL, Key::W);
    }
}

#[test]
fn the_same_gestures_open_it_in_a_tab_or_beside() {
    let mut w = W::new();
    for view in CODE {
        // From a list it opens as it was read last.
        w.read("main", view);
        w.act(Action::Reveal(Shown::Symbols));
        let p = w.row_of("mix");
        w.mouse(p, M, NONE, 1);
        assert_eq!((w.view(), w.stands(w.focused()).as_str(), w.follower().as_str()), (view, "mix", "main"));
        w.key(CTRL, Key::W);
        for (key, m) in [(Key::P, SHIFT), (Key::P, CTRL), (Key::G, SHIFT), (Key::G, CTRL)] {
            w.act(Action::Reveal(view));
            w.key(CTRL, key);
            w.text("total_of");
            w.key(m, Key::Enter);
            let tab = w.focused();
            assert_eq!((w.tabs(), w.view(), w.stands(tab).as_str(), w.follower().as_str()), (vec![tab], view, "total_of", "main"), "{key:?} {m:?}");
            assert_eq!(w.rect(view.id()).is_some_and(|r| !r.shrink(1.0).intersects(w.rect(tab).unwrap())), m == CTRL, "only beside it both are seen");
            w.key(CTRL, Key::W);
        }
        // Beside, from the code itself.
        w.act(Action::Reveal(view));
        if view == Shown::Pseudo {
            let p = w.word(view.id(), "total_of(", "total_of");
            w.mouse(p, L, NONE, 1);
        } else {
            let p = w.row(view.id(), "find_export");
            w.mouse(p, L, NONE, 1);
        }
        w.key(CTRL, Key::Enter);
        let first = w.focused();
        assert_ne!(first, view.id());
        assert!(!w.rect(view.id()).unwrap().shrink(1.0).intersects(w.rect(first).unwrap()));
        // The next one joins it there, so that the room is not cut up further.
        w.act(Action::Reveal(view));
        w.key(CTRL, Key::P);
        w.text("mix");
        w.key(CTRL, Key::Enter);
        assert_eq!(w.rect(w.focused()), w.rect(first).or(w.rect(w.focused())));
        assert!(w.rect(view.id()).is_some() && w.tabs().len() == 2);
        w.key(CTRL, Key::W);
        w.key(CTRL, Key::W);
    }
}

#[test]
fn the_middle_button_closes_the_tab_it_is_on() {
    let mut w = W::new();
    w.read("main", Shown::Disassembly);
    for name in ["find_export", "total_of"] {
        w.act(Action::InTab(w.at(name)));
    }
    let tabs = w.tabs();
    let behind = w.h.query_all_by_label_contains("find_export").map(|n| n.rect()).find(|r| r.height() < 45.0 && r.top() < w.rect(tabs[1]).unwrap().top() + 40.0 && r.left() >= w.rect(tabs[1]).unwrap().left()).expect("its tab");
    w.mouse(behind.center(), M, NONE, 1);
    assert_eq!((w.tabs(), w.focused()), (vec![tabs[1]], tabs[1]));
}

/// The key of a list leads into it, one types what to look for, and the commands are about the row that is chosen.
#[test]
fn a_list_is_worked_with_by_key() {
    let mut w = W::new();
    let (main, total) = (w.at("main"), w.at("total_of"));
    w.act(Action::Goto(main));
    w.key(CTRL, Key::Num2);
    assert_eq!(w.view(), Shown::Symbols);
    w.text("total_of");
    w.key(NONE, Key::ArrowDown);
    w.key(CTRL, Key::D);
    assert_eq!(w.doc().bookmarks.iter().map(|b| b.start).collect::<Vec<_>>(), [total], "the row, and not where the code is at");
    assert_eq!(w.doc().newest().0, main, "nothing went anywhere");
    // From elsewhere the key leads back to it, and only who is in it puts it away.
    w.act(Action::Reveal(Shown::Disassembly));
    w.key(CTRL, Key::Num2);
    assert_eq!(w.view(), Shown::Symbols);
    w.key(CTRL, Key::Num2);
    assert!(!w.h.state().panes.is_open(Shown::Symbols));
}

/// What was closed is opened again where the views are chosen.
#[test]
fn closed_views_are_in_the_layout_menu() {
    let mut w = W::new();
    w.act(Action::Shown(Shown::Disassembly, false));
    assert!(w.rect(Shown::Disassembly.id()).is_none());
    let p = w.h.get_by_label("Layout").rect().center();
    w.mouse(p, L, NONE, 1);
    let p = w.h.query_all_by_label("Disassembly").last().expect("in the menu").rect().center();
    w.mouse(p, L, NONE, 1);
    assert!(w.rect(Shown::Disassembly.id()).is_some());
}

/// Whoever gave some bytes the wrong type gets rid of it where they are, by key, from the menu or by its name.
#[test]
fn a_type_set_by_accident_is_taken_back() {
    let mut w = W::new();
    let at = w.doc().image.as_ref().unwrap().sections.iter().find(|s| s.name == ".rdata").unwrap().offset + 0x40;
    w.act(Action::Goto(at));
    w.act(Action::Reveal(Shown::Bytes));
    let said = |w: &W| w.h.state().messages().last().map(|m| m.to_string()).unwrap_or_default();
    for way in 0..3 {
        w.act(Action::SetType(at, "IMAGE_DATA_DIRECTORY".into(), String::new()));
        assert_eq!(w.doc().project.types.len(), 1);
        w.act(Action::Select(at..at + 8));
        w.act(Action::Reveal(Shown::Bytes));
        match way {
            0 => w.text("u"),
            1 => {
                let r = w.rect(Shown::Bytes.id()).unwrap();
                let spots = (r.top() as i32 + 40..r.bottom() as i32).step_by(9).flat_map(|y| (r.left() as i32 + 100..r.right() as i32).step_by(18).map(move |x| pos2(x as f32, y as f32)));
                let p = spots.into_iter().find(|p| {
                    w.h.hover_at(*p);
                    w.h.step();
                    w.doc().view.hover == Some(at + 1)
                });
                w.mouse(p.expect("the bytes are seen"), PointerButton::Secondary, NONE, 1);
                w.h.get_by_label("Remove type IMAGE_DATA_DIRECTORY").click();
                w.settle();
            }
            _ => {
                w.key(CTRL, Key::P);
                w.text("undefine");
                w.key(NONE, Key::Enter);
            }
        }
        assert!(w.doc().project.types.is_empty(), "{way}: {:?}", w.doc().project.types);
        assert!(said(&w).contains("IMAGE_DATA_DIRECTORY"), "{way}: {}", said(&w));
    }
    // There is nothing to take back, and nothing is ruled out instead.
    w.act(Action::Reveal(Shown::Bytes));
    w.text("u");
    assert!(w.doc().project.types.is_empty() && !w.doc().buffer.dirty());
    assert!(said(&w).contains("no type"), "{}", said(&w));
}

fn painted(h: &H) -> Vec<String> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) if clip.contains(t.visual_bounding_rect().center()) => out.push(t.galley.rows.iter().flat_map(|r| r.glyphs.iter().map(|g| g.chr)).collect()),
            _ => {}
        }
    }
    let mut out = vec![];
    h.output().shapes.iter().for_each(|s| walk(&s.shape, s.clip_rect, &mut out));
    out
}

/// With many tabs in a narrow place each still says a part of its name.
#[test]
fn many_tabs_keep_their_names() {
    let mut w = W::new();
    w.act(Action::Reveal(Shown::Disassembly));
    let names = ["total_of", "find_export", "mix"];
    for name in names {
        let at = w.at(name);
        w.act(Action::InTab(at));
    }
    window::shot(&mut w.h, "ways-many-tabs");
    let painted: Vec<String> = painted(&w.h);
    for name in names {
        let start = &name[..3];
        assert!(painted.iter().any(|t| t.starts_with(start)), "no {name} in {painted:?}");
    }
    // What had to make room for them is in a menu, the processor as well.
    let p = w.h.get_by_label("How the disassembly is shown").rect().center();
    w.mouse(p, L, NONE, 1);
    window::shot(&mut w.h, "ways-many-tabs-menu");
    let p = w.h.get_by_label("x86").rect().center();
    w.mouse(p, L, NONE, 1);
    assert_eq!(w.doc().arch().0, hexed::re::image::Arch::X86);
}
