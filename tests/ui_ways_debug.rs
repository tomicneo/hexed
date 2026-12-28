//! The ways through a program while it runs: what is opened stays open, the place where it stands is always in sight, and
//! what one was doing goes on with the next run.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod window;
use common::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, accesskit::Role, pos2, vec2};
use egui_kittest::{Node, kittest::{NodeT, Queryable}};
use hexed::{
    core::buffer::Buffer,
    dbg::{Launch, Status, View},
    re::{decompile::{Decompiler, serve}, types::Origin},
    ui::{doc::Action, panes::{Hold, View as Pane}},
};
use std::{path::PathBuf, process::Command, sync::{Arc, LazyLock}, time::{Duration, Instant}};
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

/// Without PDB and names of functions, in a folder of its own.
fn strip(what: &str) -> Fixture {
    let f = build(what, 64).expect("the x64 compiler");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ways-debug");
    std::fs::create_dir_all(&dir).unwrap();
    let mut b = std::fs::read(&f.path).unwrap();
    let pe = goblin::pe::PE::parse(&b).unwrap();
    let directories = pe.header.dos_header.pe_pointer as usize + 24 + 112;
    drop(pe);
    for d in [0, 6] {
        b[directories + d * 8..][..8].fill(0);
    }
    let path = dir.join(&f.name);
    if std::fs::read(&path).ok().as_deref() != Some(&b[..]) {
        std::fs::write(&path, b).unwrap();
    }
    Fixture { path, ..f }
}
static KEY: LazyLock<Fixture> = LazyLock::new(|| strip("keycheck"));

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const SIZE: [f32; 2] = [1600.0, 940.0];

struct W {
    h: H,
    f: &'static Fixture,
}

fn seen(n: &Node<'_>) -> Option<Rect> {
    n.accesskit_node().bounding_box()?;
    Some(n.rect()).filter(|r| r.is_positive() && Rect::from_min_size(Pos2::ZERO, SIZE.into()).contains(r.center()))
}
fn label(n: &Node<'_>) -> Option<String> {
    let n = n.accesskit_node();
    n.label().or(n.value()).filter(|l| !l.is_empty())
}

impl W {
    fn new(f: &'static Fixture) -> Self {
        let mut h = blank(SIZE);
        h.state_mut().source.pseudo.decompiler = decompiler();
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self { h, f };
        w.settle();
        w
    }
    fn view(&self) -> Arc<View> {
        self.h.state().debug.view().unwrap()
    }
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) -> bool {
        let start = Instant::now();
        while !done(self) {
            if start.elapsed() > Duration::from_secs(12) {
                panic!("never: {what}, but {:?}", self.h.state().messages());
            }
            std::thread::sleep(Duration::from_millis(8));
            self.h.step();
        }
        true
    }
    fn settle(&mut self) {
        for _ in 0..2 {
            self.h.run_steps(12);
            self.until("background work is done", |w| !w.h.state().busy());
        }
        self.h.run_steps(12);
    }
    fn key(&mut self, m: Modifiers, k: Key) {
        self.h.key_press_modifiers(m, k);
        self.h.run_steps(3);
        self.settle();
    }
    fn typed(&mut self, text: &str) {
        for c in text.chars() {
            self.h.event(Event::Text(c.into()));
            self.h.step();
        }
        self.settle();
    }
    fn go(&mut self, to: &str) {
        self.key(CTRL, Key::G);
        self.typed(to);
        self.key(NONE, Key::Enter);
    }
    fn click_at(&mut self, p: Pos2, button: PointerButton, modifiers: Modifiers, times: usize) {
        self.h.hover_at(p);
        self.h.event_modifiers(Event::PointerMoved(p), modifiers);
        self.h.run_steps(2);
        for _ in 0..times {
            for pressed in [true, false] {
                self.h.event_modifiers(Event::PointerButton { pos: p, button, pressed, modifiers }, modifiers);
                self.h.step();
            }
        }
        self.settle();
    }
    fn nodes(&self) -> Vec<(Rect, String, Role, String)> {
        self.h.query_all_by(|_| true).filter_map(|n| Some((seen(&n)?, label(&n)?, n.accesskit_node().role(), n.accesskit_node().data().description().unwrap_or_default().to_string()))).collect()
    }
    /// The first that is called that, else the first with this in it.
    fn find(&self, what: &str) -> Option<Rect> {
        let all = self.nodes();
        all.iter().find(|n| n.1 == what).or_else(|| all.iter().find(|n| n.1.contains(what))).map(|n| n.0)
    }
    fn press_on(&mut self, what: &str, b: PointerButton, m: Modifiers, times: usize) -> bool {
        let Some(r) = self.find(what) else {
            panic!("nothing is called {what:?}");
        };
        let p = if r.width() > 250.0 { pos2(r.left() + 70.0, r.center().y) } else { r.center() };
        self.click_at(p, b, m, times);
        true
    }
    /// A word that is painted somewhere, with this in the same piece of text. `nth` of them.
    fn painted(&self) -> Vec<(Rect, String)> {
        fn walk(s: &Shape, clip: Rect, out: &mut Vec<(Rect, String)>) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                Shape::Text(t) => {
                    let r = Rect::from_min_size(t.pos, t.galley.size());
                    if clip.contains(r.center()) && t.opacity_factor > 0.05 {
                        out.push((r, t.galley.text().to_string()));
                    }
                }
                _ => {}
            }
        }
        let mut out = vec![];
        self.h.output().shapes.iter().for_each(|s| walk(&s.shape, s.clip_rect, &mut out));
        out
    }
    fn word(&self, line: &str, word: &str) -> Option<Pos2> {
        let (r, t) = self.painted().into_iter().find(|p| p.1.contains(line) && p.1.contains(word))?;
        let col = t.find(word)?;
        Some(pos2(r.left() + (col as f32 + word.len() as f32 / 2.0) * r.width() / t.chars().count().max(1) as f32, r.center().y))
    }
    fn windowless(&mut self) {
        let program = self.f.path.clone();
        self.h.state_mut().settings.launches.insert(program.clone(), Launch { program, windowless: true, ..Default::default() });
    }
    /// F5 opens the dialog and Enter starts.
    fn launch(&mut self) {
        self.windowless();
        self.key(NONE, Key::F5);
        let was = self.h.state().debug.view().map(|v| v.pid);
        self.key(NONE, Key::Enter);
        self.until("it starts", |w| w.h.state().debug.view().is_some_and(|v| Some(v.pid) != was && (v.stopped() || !v.alive())));
        self.settle();
    }
    fn stops(&mut self, act: impl FnOnce(&mut Self)) {
        let stop = self.h.state().debug.view().map_or(0, |v| v.stop);
        act(self);
        self.until("the next stop", |w| w.h.state().debug.view().is_some_and(|v| v.stop > stop || !v.alive()));
        self.settle();
    }
    fn runs(&mut self) {
        self.h.key_press(Key::F5);
        self.until("it runs", |w| w.view().status == Status::Running);
        std::thread::sleep(Duration::from_millis(300));
        self.settle();
    }
    fn press(&self, button: u32) {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent}};
        let name: Vec<u16> = format!("Local\\hexed-press-{}-{button}\0", self.view().pid).encode_utf16().collect();
        unsafe {
            let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if h.is_null() {
                panic!("no such button");
            }
            SetEvent(h);
            CloseHandle(h);
        }
    }
    fn sub(&self, name: &str) -> String {
        format!("sub_{:X}", 0x1_4000_0000 + self.f.exports[name])
    }
    fn end(&mut self) {
        if let Some(s) = &self.h.state().debug.session {
            s.send(hexed::dbg::Command::Stop);
        }
        self.until("it ends", |w| w.h.state().debug.view().is_none_or(|v| !v.alive()));
    }
}

impl W {
    /// Stopped at the comparison, with the pseudocode beside the listing.
    fn at_check(f: &'static Fixture) -> Self {
        let mut w = W::new(f);
        let check = w.sub("check");
        w.go(&check);
        w.key(CTRL, Key::F5);
        let p = w.word("= lstrcmpA", "lstrcmpA").unwrap();
        w.click_at(p, PointerButton::Primary, NONE, 1);
        w.key(NONE, Key::F9);
        w.launch();
        w.runs();
        w.stops(|w| w.press(1));
        w
    }
    /// What the pseudocode that follows says, with its remarks.
    fn text(&self) -> String {
        self.nodes().into_iter().filter(|n| n.1.starts_with("Line ")).map(|n| format!("    {}", n.1)).collect::<Vec<_>>().join("\n")
    }
}

impl W {
    /// The pinned panes that are open, and the file each is held in.
    fn pins(&self) -> Vec<(u64, u64)> {
        let l = self.h.state().panes.layout();
        l.groups().flat_map(|(_, g)| g.here()).filter_map(|p| if let Hold::Place(r, _) = &p.hold { Some((p.id, r.id)) } else { None }).collect()
    }
    /// The file and the memory of the program.
    fn both(&self) -> (u64, Option<u64>) {
        let docs = &self.h.state().docs;
        (docs.iter().find(|d| d.live.is_none()).unwrap().id, docs.iter().find(|d| d.live.is_some()).map(|d| d.id))
    }
    fn marks(&self, doc: u64) -> Vec<String> {
        self.h.state().docs.iter().find(|d| d.id == doc).unwrap().bookmarks.iter().map(|b| b.name.clone()).collect()
    }
    fn shows(&self, v: Pane) -> bool {
        self.h.state().panes.rect(v.id()).is_some()
    }
    fn line(&self, what: &str) -> String {
        self.text().lines().filter(|l| l.contains(what)).collect::<Vec<_>>().join("\n")
    }
    fn restarts(&mut self, m: Modifiers, k: Key) {
        let was = self.view().pid;
        self.key(m, k);
        self.until("it runs again", |w| w.h.state().debug.view().is_some_and(|v| v.pid != was && v.stopped()));
        self.settle();
    }
    fn stop(&mut self) {
        self.key(SHIFT, Key::F5);
        self.until("it ends", |w| !w.view().alive());
        self.settle();
    }
}

/// A tab, a name and a bookmark from a run are there after it and in the next one.
#[test]
fn what_is_opened_while_it_runs_stays() {
    let mut w = W::at_check(&KEY);
    let build = w.sub("build_key");
    let p = w.word(&format!("{build}("), &build).unwrap();
    w.click_at(p, PointerButton::Primary, NONE, 1);
    w.key(SHIFT, Key::Enter);
    let (file, memory) = w.both();
    let pins = w.pins();
    assert!(pins.len() == 1 && Some(pins[0].1) == memory, "{pins:?}");
    assert!(!w.shows(Pane::Pseudo), "the tab is in front");
    w.key(CTRL, Key::D);
    assert_eq!((w.marks(file).len(), w.marks(memory.unwrap()).len()), (1, 1), "the file keeps it");
    w.key(NONE, Key::F2);
    w.typed("make_key");
    w.key(NONE, Key::Enter);
    assert!(w.line("Line 1:").contains("make_key("), "a function is called at its own head what others call it: {}", w.line("Line 1:"));

    // A step shows where it leads.
    w.stops(|w| w.key(NONE, Key::F10));
    assert!(w.shows(Pane::Pseudo), "the arrow is behind a tab");
    w.stop();
    let pins = w.pins();
    assert!(pins.len() == 1 && pins[0].1 == file, "{pins:?}");
    assert_eq!(w.marks(file).len(), 1);
    // The same as the button beside it says.
    w.restarts(NONE, Key::F5);
    let (_, memory) = w.both();
    let pins = w.pins();
    assert!(pins.len() == 1 && Some(pins[0].1) == memory, "{pins:?}");
    assert_eq!(w.marks(memory.unwrap()).len(), 1);
    w.end();
}

/// Whoever looks elsewhere in the code and steps has bytes and code at the same place again.
#[test]
fn bytes_and_code_stay_together() {
    let mut w = W::at_check(&KEY);
    let build = w.sub("build_key");
    w.go(&build);
    w.stops(|w| w.key(NONE, Key::F10));
    let ip = w.view().ip().unwrap();
    let d = w.h.state().doc().unwrap();
    assert_eq!((d.va(d.view.cursor), d.va(d.code())), (Some(ip), Some(ip)));
    w.end();
}

#[test]
fn a_changed_register_is_seen_in_the_text() {
    let mut w = W::at_check(&KEY);
    w.stops(|w| w.key(NONE, Key::F10));
    let before = w.text();
    let r = w.painted().into_iter().find(|p| p.1 == "rax" && p.0.top() > 670.0).map(|p| p.0).unwrap();
    w.click_at(r.center() + vec2(70.0, 0.0), PointerButton::Primary, NONE, 2);
    w.h.key_press_modifiers(CTRL, Key::A);
    w.typed("0");
    w.key(NONE, Key::Enter);
    w.until("the register is changed", |w| w.view().registers.iter().any(|r| r.name == "rax" && r.value == 0));
    w.settle();
    assert_ne!(w.text(), before, "the text still has the old value");
    w.end();
}

impl W {
    /// The cursor on the slot of the import table that leads to `HeapAlloc`, with the keyboard in the bytes.
    fn at_import(&mut self) -> u64 {
        let b = std::fs::read(&self.f.path).unwrap();
        let rva = goblin::pe::PE::parse(&b).unwrap().imports.iter().find(|i| i.name == "HeapAlloc").unwrap().offset as u64;
        let base = self.view().modules.iter().find(|m| m.path.file_name() == self.f.path.file_name()).unwrap().base;
        self.go(&format!("{:X}", base + rva));
        self.h.state_mut().panes.go_to(Pane::Bytes.id());
        self.settle();
        let d = self.h.state().doc().unwrap();
        assert_eq!(d.va(d.view.cursor), Some(base + rva));
        d.view.cursor
    }
    /// Where the byte under the cursor is seen.
    fn cursor_at(&mut self) -> Pos2 {
        let at = self.h.state().doc().unwrap().view.cursor;
        let r = self.h.state().panes.rect(Pane::Bytes.id()).unwrap().1;
        for y in (r.top() as i32 + 40..r.bottom() as i32).step_by(9) {
            for x in (r.left() as i32 + 120..r.right() as i32).step_by(18) {
                let p = pos2(x as f32, y as f32);
                self.h.hover_at(p);
                self.h.step();
                if self.h.state().doc().unwrap().view.hover == Some(at) {
                    return p;
                }
            }
        }
        panic!("the byte at {at:X} is not seen");
    }
    fn cursors(&self) -> (u64, Option<String>) {
        let d = self.h.state().doc().unwrap();
        (d.view.cursor, d.va(d.code()).and_then(|va| d.image.as_ref()?.locate(va)))
    }
}

/// An address among the bytes that leads to code is opened as code, and whatever offers it says where it leads.
#[test]
fn an_address_in_the_bytes_leads_to_the_disassembly() {
    let mut w = W::at_check(&KEY);
    let heap = Some("RtlAllocateHeap".to_string());
    for m in [SHIFT, CTRL] {
        let slot = w.at_import();
        w.key(m, Key::Enter);
        let p = w.h.state().panes.focused().unwrap().clone();
        assert!(p.view == Pane::Disassembly && matches!(p.hold, Hold::Place(..)), "{m:?}: {:?} {:?}", p.view, p.hold);
        let at = w.h.state().view_of(p.id).unwrap().cursor;
        let d = w.h.state().doc().unwrap();
        assert_eq!(d.va(at).and_then(|va| d.image.as_ref()?.locate(va)), heap);
        assert!(w.shows(Pane::Bytes), "the bytes one came from are still there");
        assert_eq!(d.view.cursor, slot);
        w.key(CTRL, Key::W);
    }

    let slot = w.at_import();
    assert_ne!(w.cursors().1, heap);
    let p = w.cursor_at();
    w.click_at(p, PointerButton::Secondary, NONE, 1);
    assert!(w.find("Open RtlAllocateHeap in a new tab").is_some() && w.find("Open RtlAllocateHeap beside").is_some());
    w.press_on("Show RtlAllocateHeap in the disassembly", PointerButton::Primary, NONE, 1);
    assert_eq!(w.cursors(), (slot, heap.clone()));
    // Saying it again changes nothing.
    w.h.state_mut().panes.go_to(Pane::Bytes.id());
    w.settle();
    let p = w.cursor_at();
    w.click_at(p, PointerButton::Secondary, NONE, 1);
    w.press_on("Show RtlAllocateHeap in the disassembly", PointerButton::Primary, NONE, 1);
    assert_eq!(w.cursors(), (slot, heap.clone()));
    w.key(Modifiers::ALT, Key::ArrowLeft);
    assert_ne!(w.cursors().1, heap, "there is a way back");

    // The cursor is the one in the bytes for whoever works there.
    w.at_import();
    w.press_on("Disassemble from the cursor", PointerButton::Primary, NONE, 1);
    assert_eq!(w.cursors(), (slot, heap));
    assert!(w.h.state().messages().last().is_some_and(|m| m.contains("RtlAllocateHeap")), "{:?}", w.h.state().messages());
    w.end();
}

/// A type that was set by accident goes away where it was set, also in a library.
#[test]
fn a_type_in_a_library_is_taken_back() {
    let mut w = W::at_check(&KEY);
    let base = w.view().modules.iter().find(|m| m.name.eq_ignore_ascii_case("kernel32.dll")).unwrap().base;
    let b = std::fs::read(w.view().modules.iter().find(|m| m.base == base).unwrap().path.clone()).unwrap();
    let text = goblin::pe::PE::parse(&b).unwrap().export_data.unwrap().export_directory_table.name_rva as u64;
    w.go(&format!("{:X}", base + text));
    w.h.state_mut().panes.go_to(Pane::Bytes.id());
    w.settle();
    let at = w.h.state().doc().unwrap().view.cursor;
    let types = |w: &W| w.h.state().doc().unwrap().project.types.clone();
    let mine = |w: &W| w.h.state().doc().unwrap().know.marks.at(at).iter().any(|m| m.origin == Origin::User);
    assert!(types(&w).is_empty() && !mine(&w));
    let ctx = w.h.ctx.clone();
    w.h.state_mut().act(&ctx, Action::SetType(at, "IMAGE_DATA_DIRECTORY".into(), String::new()));
    w.settle();
    assert!(mine(&w));
    // From anywhere inside of it.
    w.key(NONE, Key::ArrowRight);
    w.typed("u");
    assert!(types(&w).is_empty() && !mine(&w), "{:?}", types(&w));
    w.typed("u");
    assert!(types(&w).is_empty(), "nothing is ruled out by asking twice: {:?}", types(&w));
    w.end();
}

/// Out of a library one is back in the file that one looked at.
#[test]
fn a_library_is_only_a_detour() {
    let mut w = W::at_check(&KEY);
    let (file, memory) = w.both();
    w.press_on("lea rcx, [rbx+0x20]", PointerButton::Primary, NONE, 1);
    w.stops(|w| w.key(NONE, Key::F10));
    w.stops(|w| w.key(NONE, Key::F10));
    w.key(Modifiers::CTRL, Key::Tab);
    assert_eq!(w.h.state().doc().unwrap().id, file);
    w.stops(|w| w.key(NONE, Key::F11));
    assert_eq!(Some(w.h.state().doc().unwrap().id), memory);
    w.stops(|w| w.key(SHIFT, Key::F11));
    assert_eq!(w.h.state().doc().unwrap().id, file);
    w.end();
}
