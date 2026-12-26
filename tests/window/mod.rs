//! hexed's window with names and types in it, for the tests of every surface that shows them.
//!
//! What analysis would find is made by hand here, so these tests are about the interface alone.
#![allow(dead_code, unused_imports, reason = "each file uses a part")]
//! What analysis would find is made by hand here, so these tests are about the interface alone.
pub use eframe::egui::{self, Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, UiBuilder, pos2, vec2};
pub use egui_kittest::{Harness, kittest::Queryable};
pub use hexed::{
    core::buffer::Buffer,
    re::{
        image::{Image, Symbol, SymbolKind},
        know::Knowledge,
        seen::Store,
        smart::{Insight, Suggestion},
        sym::{DebugState, PdbId, Source},
        types::{Def, Field, Kind, Mark, Marks, Origin, Prim, Type, TypeLib, Types},
    },
    ui::{
        App,
        commands::{Cmd, Hands},
        dialogs::Dialog,
        look::Look,
        doc::{Action, Doc},
        dock,
        panels::{self, Panel},
        panes::View,
        settings::Settings,
        theme,
    },
};
pub use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub type H = Harness<'static, App>;

pub fn blank(size: [f32; 2]) -> H {
    Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc))
}

pub fn app(panel: Panel, buffer: Buffer) -> H {
    let mut h = blank([1440.0, 900.0]);
    bring(&mut h, panel);
    h.state_mut().add(buffer);
    settle(&mut h, 20);
    h
}

/// Show a side panel, as its button does, without giving it the keyboard.
pub fn bring(h: &mut H, panel: Panel) {
    h.state_mut().panes.edit(|l| {
        l.show(panel.into());
        true
    });
}

pub fn own() -> Buffer {
    Buffer::open(&std::env::current_exe().unwrap()).unwrap()
}

/// Step frames, then keep going until background work is done, however busy the machine is.
pub fn settle(h: &mut H, frames: usize) {
    for _ in 0..frames {
        h.step();
    }
    let start = Instant::now();
    while h.state().busy() || h.state().docs.iter().any(|d| d.symbols.job.is_some()) {
        assert!(start.elapsed().as_secs() < 90, "background work never finished");
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
    for _ in 0..2 {
        h.step();
    }
}

pub fn doc(h: &H) -> &Doc {
    &h.state().docs[0]
}

pub fn doc_mut(h: &mut H) -> &mut Doc {
    &mut h.state_mut().docs[0]
}

pub fn go(h: &mut H, r: std::ops::Range<u64>) {
    let d = doc_mut(h);
    let len = d.len();
    d.view.jump(r.clone(), r.end - r.start > 1, len, 0.0);
    settle(h, 30);
}

/// Stand in for the analysis: change what is known and tell every view.
pub fn learn(h: &mut H, change: impl FnOnce(&mut Knowledge)) {
    let d = doc_mut(h);
    let mut k = (*d.know).clone();
    change(&mut k);
    if let Some(i) = &k.image {
        d.image = Some(i.clone());
    }
    d.know = Arc::new(k);
    d.revision += 1;
    settle(h, 10);
}

pub fn guess(h: &mut H, m: Vec<Mark>) {
    doc_mut(h).guesses = m;
    settle(h, 20);
}

pub fn shot<S>(h: &mut Harness<'_, S>, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/know-{name}.png")).unwrap();
}

pub fn press(h: &mut H, k: Key) {
    h.key_press(k);
    settle(h, 14);
}

pub fn typed(h: &mut H, s: &str) {
    for c in s.chars() {
        h.event(Event::Text(c.to_string()));
        h.step();
    }
    settle(h, 12);
}

pub fn click_at(h: &mut H, p: Pos2, button: PointerButton) {
    h.hover_at(p);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    settle(h, 10);
}

/// Click the left part of a row, where its name is.
pub fn click_name(h: &mut H, label: &str) {
    let r = h.get_by_label(label).rect();
    click_at(h, pos2(r.left() + 60.0, r.center().y), PointerButton::Primary);
}

pub fn click(h: &mut H, label: &str) {
    let r = h.get_by_label(label).rect();
    click_at(h, r.center(), PointerButton::Primary);
}

pub fn last(h: &H) -> &[Action] {
    &h.state().actions
}

pub fn named(n: &str) -> Type {
    Type::Named(n.into())
}

pub fn mark(at: u64, size: u64, ty: Type, name: &str, origin: Origin, confidence: f32, why: &str) -> Mark {
    Mark { range: at..at + size, ty, name: name.into(), origin, confidence, why: why.into() }
}

/// A few Windows types, so nothing here depends on how complete the real library is.
pub fn lib() -> TypeLib {
    let mut l = TypeLib::new("Win32", 8);
    let f = |name: &str, ty: Type, offset: u32| Field { name: name.into(), ty, offset, bits: None };
    let int = |n| Type::Prim(Prim::Int(n, false));
    let machines = [("I386", 0x14cu64), ("AMD64", 0x8664), ("ARM64", 0xaa64)].map(|(a, b)| (Arc::from(a), b)).to_vec();
    l.insert(Def { name: "IMAGE_FILE_MACHINE".into(), kind: Kind::Enum { flags: false, values: machines }, size: 2, align: 2 });
    let header = vec![
        f("Machine", named("IMAGE_FILE_MACHINE"), 0),
        f("NumberOfSections", int(2), 2),
        f("TimeDateStamp", Type::Prim(Prim::UnixTime(4)), 4),
        f("PointerToSymbolTable", Type::Prim(Prim::FileOffset), 8),
        f("NumberOfSymbols", int(4), 12),
        f("SizeOfOptionalHeader", int(2), 16),
        f("Characteristics", Type::Prim(Prim::Hex(2)), 18),
    ];
    l.insert(Def { name: "IMAGE_FILE_HEADER".into(), kind: Kind::Struct(header), size: 20, align: 4 });
    let nt = vec![f("Signature", Type::Prim(Prim::Hex(4)), 0), f("FileHeader", named("IMAGE_FILE_HEADER"), 4)];
    l.insert(Def { name: "IMAGE_NT_HEADERS64".into(), kind: Kind::Struct(nt), size: 24, align: 4 });
    let text = Type::Pointer(Box::new(Type::Prim(Prim::Char(2))));
    l.insert(Def { name: "UNICODE_STRING".into(), kind: Kind::Struct(vec![f("Length", int(2), 0), f("MaximumLength", int(2), 2), f("Buffer", text, 8)]), size: 16, align: 8 });
    let link = Type::Pointer(Box::new(named("LIST_ENTRY")));
    l.insert(Def { name: "LIST_ENTRY".into(), kind: Kind::Struct(vec![f("Flink", link.clone(), 0), f("Blink", link, 8)]), size: 16, align: 8 });
    l
}

pub fn u(b: &[u8], at: u64, n: usize) -> u64 {
    b[at as usize..at as usize + n].iter().rev().fold(0, |a, &x| a << 8 | x as u64)
}

/// Marks for the headers of a PE file, as the format states them.
pub fn headers(b: &[u8]) -> (u64, Vec<Mark>) {
    let nt = u(b, 0x3C, 4);
    let known = |at, size, ty, name| mark(at, size, ty, name, Origin::Known, 1.0, "");
    (nt, vec![known(nt, 24, named("IMAGE_NT_HEADERS64"), "NT headers"), known(nt + 4, 20, named("IMAGE_FILE_HEADER"), "File header")])
}

pub fn pdb() -> PdbId {
    PdbId { name: "sample.pdb".into(), path: "D:\\build\\release\\sample.pdb".into(), key: "3844DBB920174967BE7AA4A2C20430FA2".into() }
}

/// The app with this binary open and a hand-made idea of its headers.
pub fn exe(panel: Panel) -> (H, u64) {
    let mut h = app(panel, own());
    let bytes = doc(&h).buffer.view().slice(0..0x400).into_owned();
    let (nt, marks) = headers(&bytes);
    learn(&mut h, |k| {
        k.types = Types { libs: vec![Arc::new(lib())] };
        k.marks = Marks::new(marks);
    });
    (h, nt)
}

pub fn entry(h: &H) -> (u64, u64) {
    let i = doc(h).image.as_ref().unwrap();
    let va = i.entry.unwrap();
    (va, i.va_to_offset(va).unwrap())
}

pub fn symbol(name: &str, va: u64, source: Source, detail: &str) -> Symbol {
    Symbol { name: name.into(), va, source, detail: detail.into(), kind: SymbolKind::Symbol, ..Default::default() }
}

pub fn named_image(img: &Image) -> Arc<Image> {
    let text = img.sections.iter().find(|s| s.exec).unwrap().va;
    // A real function may start at one of these places, depending on how this program was linked.
    let mut img = img.clone();
    img.symbols.retain(|s| ![0x40, 0x80, 0x100, 0x300, 0x500].contains(&s.va.wrapping_sub(text)));
    Arc::new(img.with_symbols(vec![
        symbol("CRC32::update", text + 0x40, Source::Derived, "vtable slot 2"),
        symbol("j_HeapAlloc", text + 0x80, Source::Derived, "jumps to HeapAlloc"),
        Symbol { raw: Some("?check@License@app@@QEAA_NPEB_W@Z".into()), size: 412, ..symbol("app::License::check", text + 0x100, Source::Debug, "bool (wchar_t const *)") },
        symbol("app::License::load_from_the_registry_or_the_file_beside_the_program", text + 0x300, Source::Debug, "bool ()"),
        symbol("decrypt_config", text + 0x500, Source::User, ""),
    ]))
}

pub struct Sheet {
    pub doc: Doc,
    settings: Settings,
    poll: bool,
    /// The panels side by side, then the dock if there is a column left.
    panels: Vec<Option<Panel>>,
    width: f32,
    ready: bool,
}

pub fn sheet(d: Doc, panels: &[Option<Panel>], width: f32, height: f32) -> Harness<'static, Sheet> {
    let state = Sheet { doc: d, settings: Settings::default(), poll: true, panels: panels.into(), width, ready: false };
    let mut h = Harness::builder().with_size(vec2(panels.len() as f32 * (width + 1.0), height)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_ui_state(
        |ui, s: &mut Sheet| {
            if !s.ready {
                theme::install(ui.ctx());
                s.ready = true;
                return;
            }
            ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, theme::BG());
            if s.poll {
                s.doc.poll(&ui.ctx().clone(), &Store::default());
            }
            s.doc.view.highlight = None;
            let mut actions = vec![];
            for (i, p) in s.panels.iter().enumerate() {
                let r = Rect::from_min_size(pos2(i as f32 * (s.width + 1.0), 0.0), vec2(s.width, ui.ctx().content_rect().height()));
                ui.painter().vline(r.right() + 0.5, r.y_range(), egui::Stroke::new(1.0, theme::LINE()));
                let mut child = ui.new_child(UiBuilder::new().id_salt(i).max_rect(r.shrink(8.0)));
                child.set_clip_rect(r);
                match p {
                    Some(p) => panels::show(&mut child, *p, &mut s.doc, &Look::empty(), &mut s.settings, &mut actions),
                    None => dock::inspector(&mut child, &mut s.doc, &Look::empty(), &mut actions),
                }
            }
        },
        state,
    );
    let start = Instant::now();
    loop {
        for _ in 0..10 {
            h.step();
        }
        let d = &h.state().doc;
        if d.activity().is_none() && d.know.image.is_some() && d.model.is_some() || !h.state().poll {
            break;
        }
        assert!(start.elapsed().as_secs() < 60, "analysis never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.state_mut().poll = false;
    h
}

pub fn steps<S>(h: &mut Harness<'_, S>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

pub fn furnish(d: &mut Doc) -> u64 {
    let bytes = d.buffer.view().slice(0..0x400).into_owned();
    let (nt, marks) = headers(&bytes);
    let mut k = (*d.know).clone();
    k.types = Types { libs: vec![Arc::new(lib())] };
    k.marks = Marks::new(marks);
    k.image = Some(named_image(k.image.as_ref().unwrap()));
    k.debug = DebugState::Loaded { id: Some(pdb()), from: "C:/symbols/sample.pdb".into(), names: 48_211, types: 1_204 };
    d.image = k.image.clone();
    d.know = Arc::new(k);
    d.revision += 1;
    nt
}

/// A small program that stands, with objects in its memory.
pub mod game {
    use super::*;
    use hexed::{
        dbg::{Frame, Group, Memory, Module, Reason, Region, RegionKind, Register, Status, View as State},
        ui::debug::StandIn,
    };
    use std::{
        collections::{BTreeMap, HashMap},
        sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
        thread::ThreadId,
    };

    pub const BASE: u64 = 0x1_4000_0000;
    pub const CODE: u64 = BASE + 0x1000;
    pub const DATA: u64 = BASE + 0x3000;
    pub const HEAP: u64 = 0x21B_60A4_0000;

    /// Memory that can change while somebody looks, and that a background job may have to wait for.
    pub struct Fake(pub Mutex<BTreeMap<u64, Vec<u8>>>, pub AtomicBool, Mutex<HashMap<ThreadId, usize>>, pub Mutex<Option<Vec<Region>>>);
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            *self.2.lock().unwrap().entry(std::thread::current().id()).or_default() += 1;
            // Only the thread of the test has a name.
            if self.1.load(Relaxed) && std::thread::current().name().is_none() {
                std::thread::sleep(Duration::from_millis(60));
            }
            let all = self.0.lock().unwrap();
            let Some((at, data)) = all.range(..=va).next_back().filter(|(at, d)| va < *at + d.len() as u64) else { return 0 };
            let d = &data[(va - at) as usize..];
            let n = d.len().min(out.len());
            out[..n].copy_from_slice(&d[..n]);
            n
        }
        /// The memory there is by now, if that is not what the stop tells.
        fn map(&self) -> Option<Vec<Region>> {
            self.3.lock().unwrap().clone()
        }
    }
    impl Fake {
        /// How often this thread has read, which in a test is the one that draws.
        pub fn reads(&self) -> usize {
            self.2.lock().unwrap().get(&std::thread::current().id()).copied().unwrap_or(0)
        }
        pub fn put(&self, va: u64, bytes: &[u8]) {
            let mut all = self.0.lock().unwrap();
            let (at, data) = all.range_mut(..=va).next_back().unwrap();
            let at = (va - at) as usize;
            data[at..at + bytes.len()].copy_from_slice(bytes);
        }
    }

    /// `hurt` takes health from a player, and `turn` calls it.
    pub const HURT: [u8; 18] = [0x8B, 0x41, 0x18, 0x2B, 0xC2, 0x89, 0x41, 0x18, 0xF3, 0x0F, 0x10, 0x41, 0x0C, 0x85, 0xC0, 0x7F, 0x00, 0xC3];

    /// A program that stands in `hurt`, with eight players of 48 bytes. The memory is opened as when a
    /// program stops for the first time.
    pub fn program() -> (H, Arc<Fake>) {
        with(|_| {})
    }

    /// The same with something else about it from the start.
    pub fn with(change: impl FnOnce(&mut State)) -> (H, Arc<Fake>) {
        let mut code = vec![0xCC; 0x1000];
        code[..18].copy_from_slice(&HURT);
        // push rbx; mov rbx,rcx; movzx edx,word [rbx+1C]; call hurt; mov rax,[rbx+20]; pop rbx; ret
        code[0x40..0x54].copy_from_slice(&[0x53, 0x48, 0x8B, 0xD9, 0x0F, 0xB7, 0x53, 0x1C, 0xE8, 0xB3, 0xFF, 0xFF, 0xFF, 0x48, 0x8B, 0x43, 0x20, 0x5B, 0xC3, 0xCC]);
        let memory = Arc::new(Fake(Mutex::new([(CODE, code), (DATA, vec![0; 0x1000]), (HEAP, vec![0; 0x4000])].into()), AtomicBool::new(false), Mutex::default(), Mutex::default()));
        memory.put(DATA + 0x10, &(HEAP + 0x100).to_le_bytes());
        for i in 0..8 {
            let at = HEAP + 0x100 + i * 0x40;
            memory.put(at, &(DATA + 0x100).to_le_bytes());
            memory.put(at + 8, &(i as u32).to_le_bytes());
            memory.put(at + 0xC, &1.5f32.to_le_bytes());
            memory.put(at + 0x18, &100u32.to_le_bytes());
            memory.put(at + 0x20, &(HEAP + 0x100).to_le_bytes());
        }
        memory.put(HEAP + 0x2000, &100f32.to_le_bytes());
        memory.put(HEAP + 0x2010, &100f64.to_le_bytes());
        let region = |s: u64, n: u64, kind, write, exec| Region { range: s..s + n, kind, read: true, write, exec, guard: false };
        let mut registers: Vec<Register> = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]
            .map(|n| Register { name: n, group: Group::General, value: if n == "rcx" { HEAP as u128 + 0x100 } else { 0 }, size: 8, changed: false })
            .into();
        registers.push(Register { name: "rip", group: Group::General, value: CODE as u128, size: 8, changed: true });
        let mut view = State {
            revision: 1,
            stop: 1,
            status: Status::Stopped(Reason::Step),
            pid: 4242,
            program: "C:/samples/game.exe".into(),
            thread: 1,
            threads: vec![hexed::dbg::Thread { id: 1, name: "Main thread".into(), ip: CODE, teb: 0, suspended: false, held: false, waits: None }],
            registers,
            frames: vec![Frame { ip: CODE, sp: 0x7_F000, ..Default::default() }],
            modules: vec![Module { name: "game.exe".into(), path: "C:/samples/game.exe".into(), base: BASE, size: 0x5000, build: None }].into(),
            regions: vec![region(CODE, 0x1000, RegionKind::Image, false, true), region(DATA, 0x1000, RegionKind::Image, true, false), region(HEAP, 0x4000, RegionKind::Heap, true, false)].into(),
            ..Default::default()
        };
        change(&mut view);
        let mut h = blank([1100.0, 860.0]);
        h.state_mut().panes.edit(|l| {
            l.show(View::Search);
            l.close(View::Inspector.id()) | l.close(View::Disassembly.id())
        });
        h.state_mut().debug.state.stand_in = Some(StandIn::new(view, Some(memory.clone())));
        settle(&mut h, 20);
        assert!(doc(&h).live.is_some());
        (h, memory)
    }
}
