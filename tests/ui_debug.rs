//! The debugger's controls, fed with made-up programs. PNGs go to `shots/debug-*.png`.
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::buffer::Buffer,
    core::{jobs::Job, narrow::Keep},
    dbg::{
        moment::{Moment, When},
        recording::{Ended, Recording, StepOf},
        *,
    },
    re::{
        flow::Want,
        image::{Arch, Image, Symbol},
        know::{Knowledge, Object},
        smart::Probe,
        source::amend::{At, Expect, Op},
        sym::Source,
        version::Differences,
    },
    ui::{
        App,
        classes::{Act, For, Go},
        commands::{self, Cmd},
        debug::{self, Debugger, Origin, Space, StandIn, Start, Tab},
        doc::{Action, Doc},
        panes::{Arrangements, View as Shown},
        settings::Settings,
        source::Of,
        theme,
        trail::Hop,
    },
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

// ------------------------------------------------------- A made-up program

struct Fake(Vec<(u64, Vec<u8>)>);
impl Memory for Fake {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let Some((at, data)) = self.0.iter().find(|(at, d)| (*at..at + d.len() as u64).contains(&va)) else { return 0 };
        let d = &data[(va - at) as usize..];
        let n = d.len().min(out.len());
        out[..n].copy_from_slice(&d[..n]);
        n
    }
}

const STACK: u64 = 0x0000_00C4_7F2F_0000;
const SP: u64 = STACK + 0xF000 + 0x8C0;
const HEAP: u64 = 0x0000_021B_60A4_0000;

fn put(b: &mut [u8], at: u64, v: u64) {
    let at = at as usize;
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// This test program, with a few functions given names worth reading.
fn image() -> Arc<Image> {
    static IMAGE: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let raw = std::fs::read(std::env::current_exe().unwrap()).unwrap();
            let img = hexed::re::image::parse(&raw).unwrap();
            let t = text(&img);
            let names = [("main", 0x1000), ("check_licence", 0x1200), ("decode_block", 0x1480), ("factorial", 0x1600), ("ThreadPoolWorker", 0x1800)];
            // Functions the headers know of would get in between: name them, then take the names away.
            let near: Vec<u64> = (t + 0x1000..t + 0x3000).filter(|&va| img.name_at(va).is_some()).collect();
            let all = |name: &str, source| near.iter().map(|&va| Symbol { name: name.into(), va, source, ..Default::default() }).collect();
            let img = img.with_symbols(all("x", Source::Derived)).with_symbols(all("", Source::User));
            Arc::new(img.with_symbols(names.iter().map(|(n, o)| Symbol { name: n.to_string(), va: t + o, size: 0x100, source: Source::User, ..Default::default() }).collect()))
        })
        .clone()
}
fn text(i: &Image) -> u64 {
    i.sections.iter().find(|s| s.exec).unwrap().va
}

fn reg(name: &'static str, group: Group, value: u128, size: u8) -> Register {
    Register { name, group, value, size, changed: false }
}

/// Memory as it goes with `view`.
fn memory() -> Arc<Fake> {
    let t = text(&image());
    let mut stack = vec![0u8; 0x10000];
    let sp = SP - STACK;
    for (i, v) in [0x18, HEAP + 0x40, 0, t + 0x14A8, HEAP, 0x48, 0xFFFF_FFFF_FFFF_FFFF, t + 0x1238, SP + 0x60, HEAP + 0x80, 0, 0x2B99_2DDF_A232, t + 0x1034, 1, HEAP + 0x100, 0].into_iter().enumerate() {
        put(&mut stack, sp + i as u64 * 8, v);
    }
    put(&mut stack, sp - 8, t + 0x1490);
    put(&mut stack, sp - 16, 0x77);
    let mut heap = vec![0u8; 0x1000];
    heap[..27].copy_from_slice(b"KEY-7F3A-19C2-EE40-B8D1-004");
    for (i, c) in "C:\\Users\\Public\\licence.dat".encode_utf16().enumerate() {
        heap[0x40 + i * 2..0x42 + i * 2].copy_from_slice(&c.to_le_bytes());
    }
    put(&mut heap, 0x80, HEAP);
    put(&mut heap, 0x100, t + 0x1200);
    Arc::new(Fake(vec![(STACK, stack), (HEAP, heap)]))
}

fn view(status: Status) -> View {
    let img = image();
    let t = text(&img);
    use Group::*;
    let mut registers: Vec<Register> = [
        ("rax", 0x48), ("rbx", HEAP), ("rcx", HEAP + 0x40), ("rdx", 0x1B), ("rsi", HEAP + 0x80), ("rdi", 0), ("rbp", SP + 0x60), ("rsp", SP),
        ("r8", 0xFFFF_FFFF_FFFF_FFFF), ("r9", t + 0x1480), ("r10", 0x2B99_2DDF_A232), ("r11", 0x246), ("r12", 0), ("r13", HEAP + 0x100), ("r14", 0x7FFB_1C2E_0000), ("r15", 1), ("rip", t + 0x1490),
    ]
    .map(|(n, v)| reg(n, General, v as u128, 8))
    .into();
    registers[0].changed = true;
    registers[16].changed = true;
    registers.push(reg("eflags", Flags, 0x246, 4));
    registers.extend([("cf", 0), ("pf", 1), ("af", 0), ("zf", 1), ("sf", 0), ("tf", 0), ("if", 1), ("df", 0), ("of", 0)].map(|(n, v)| reg(n, Flags, v, 0)));
    registers.iter_mut().find(|r| r.name == "zf").unwrap().changed = true;
    registers.extend([("cs", 0x33), ("ss", 0x2B), ("ds", 0x2B), ("es", 0x2B), ("fs", 0x53), ("gs", 0x2B)].map(|(n, v)| reg(n, Segment, v, 2)));
    registers.extend(["xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5"].iter().enumerate().map(|(i, n)| reg(n, Vector, (1.5f32 * i as f32).to_bits() as u128 | ((i as u128) << 90), 16)));
    registers.extend(["dr0", "dr1", "dr2", "dr3"].map(|n| reg(n, Debug, 0, 8)));
    let module = |name: &str, path: &str, base, size| Module { name: name.into(), path: PathBuf::from(path), base, size, build: None };
    let region = |s: u64, n: u64, kind, write, exec, guard| Region { range: s..s + n, kind, read: true, write, exec, guard };
    let end = img.sections.iter().map(|s| s.va + s.vsize).max().unwrap();
    let armed = |id, place, trigger, condition: &str, address, hits, error: &str| Armed {
        id,
        spec: Breakpoint { trigger, condition: condition.into(), ..Breakpoint::at(place) },
        address,
        hits,
        error: error.into(),
    };
    let rva = |o: u64| Place::Module("crackme.exe".into(), t + o - img.base);
    let mut breakpoints = vec![
        armed(1, rva(0x1490), Trigger::Execute, "", Some(t + 0x1490), 3, ""),
        armed(2, rva(0x1200), Trigger::Execute, "rcx == 5 && [rsp+8] != 0", Some(t + 0x1200), 0, ""),
        armed(3, Place::Address(HEAP), Trigger::Write(4), "", Some(HEAP), 12, ""),
        armed(4, Place::Module("plugin.dll".into(), 0x1A30), Trigger::Execute, "", None, 0, ""),
        armed(5, rva(0x1600), Trigger::Execute, "rcx = 5", Some(t + 0x1600), 0, "Use == to compare"),
    ];
    breakpoints[1].spec.enabled = false;
    View {
        revision: 1,
        stop: 1,
        status,
        pid: 14212,
        arch: Arch::X64,
        program: "C:/samples/crackme.exe".into(),
        threads: vec![
            Thread { id: 7844, name: "Main thread".into(), ip: t + 0x1490, teb: 0xC4_7F10_0000, suspended: false, held: false, waits: None },
            Thread { id: 9120, name: String::new(), ip: 0x7FFB_1C3A_D8A4, teb: 0xC4_7F10_2000, suspended: false, held: false, waits: None },
            Thread { id: 1312, name: "Network".into(), ip: 0x7FFB_1C3A_D8A4, teb: 0xC4_7F10_4000, suspended: true, held: false, waits: None },
        ],
        thread: 7844,
        registers,
        frames: vec![
            Frame { ip: t + 0x1490, sp: SP, ret: t + 0x1238, ..Default::default() },
            Frame { ip: t + 0x1238, sp: SP + 0x40, ret: t + 0x1034, ..Default::default() },
            Frame { ip: t + 0x1034, sp: SP + 0x68, ret: 0x7FFB_1B7D_7374, ..Default::default() },
            Frame { ip: 0x7FFB_1B7D_7374, sp: SP + 0xA0, ret: 0x7FFB_1C35_CC91, ..Default::default() },
            Frame { ip: 0x7FFB_1C35_CC91, sp: SP + 0xD0, ret: 0, ..Default::default() },
        ],
        modules: vec![
            module("crackme.exe", "C:/samples/crackme.exe", img.base, end - img.base),
            module("KERNEL32.DLL", "C:/Windows/System32/KERNEL32.DLL", 0x7FFB_1B7C_0000, 0xC4000),
            module("ntdll.dll", "C:/Windows/System32/ntdll.dll", 0x7FFB_1C2E_0000, 0x216000),
        ]
        .into(),
        regions: vec![
            region(STACK, 0x10000, RegionKind::Stack, true, false, false),
            region(0xC4_7F10_0000, 0x6000, RegionKind::Private, true, false, false),
            region(HEAP, 0x1000, RegionKind::Heap, true, false, false),
            region(HEAP + 0x10_0000, 0x3000, RegionKind::Private, true, true, false),
            region(img.base, 0x1000, RegionKind::Image, false, false, false),
            region(t, 0x20_0000, RegionKind::Image, false, true, false),
            region(0x7FFB_1B7C_0000, 0xC4000, RegionKind::Image, false, true, false),
            region(0x7FFB_1C2E_0000, 0x216000, RegionKind::Image, false, true, false),
        ]
        .into_iter()
        .collect::<Vec<_>>()
        .tap_sort()
        .into(),
        breakpoints,
        looks: false,
        readonly: false,
    }
}

fn lines(text: impl IntoIterator<Item = String>) -> Batch {
    let entry = |(i, s)| Entry::of(i, Spot::bare(0), What::Said(s));
    Batch { entries: (0..).zip(text).map(entry).collect(), ..Default::default() }
}

/// What went on until `view`.
fn told() -> Batch {
    let text = [
        "Loaded ntdll.dll at 7FFB1C2E0000",
        "Loaded KERNEL32.DLL at 7FFB1B7C0000",
        "Thread 9120 started",
        "[licence] opening C:\\Users\\Public\\licence.dat",
        "Thread 1312 started",
        "[licence] key has 27 characters",
    ];
    lines(text.map(Into::into))
}

trait TapSort {
    fn tap_sort(self) -> Self;
}
impl TapSort for Vec<Region> {
    fn tap_sort(mut self) -> Self {
        self.sort_by_key(|r| r.range.start);
        self
    }
}

/// The state one instruction later.
fn stepped(v: &View) -> View {
    let mut n = v.clone();
    n.revision += 1;
    n.stop += 1;
    n.status = Status::Stopped(Reason::Step);
    for r in &mut n.registers {
        r.changed = matches!(r.name, "rip" | "rdi");
        match r.name {
            "rip" => r.value += 4,
            "rdi" => r.value = 0x1B,
            _ => {}
        }
    }
    n.frames[0].ip += 4;
    n.threads[0].ip += 4;
    n
}

/// A 32-bit program without any names.
fn small() -> (View, Arc<Fake>) {
    let sp = 0x0019_FF20u64;
    let mut stack = vec![0u8; 0x3000];
    for (i, v) in [0x0040_1A2Cu32, 0x0040_3010, 5, 0x0019_FF60, 0x0040_1090].into_iter().enumerate() {
        stack[0x1F20 + i * 4..0x1F24 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    let mut data = vec![0u8; 0x1000];
    data[0x10..0x1F].copy_from_slice(b"Enter password:");
    let mut registers: Vec<Register> = [("eax", 0x0040_3010), ("ebx", 0x0025_1000), ("ecx", 5), ("edx", 0), ("esi", 0x0040_1000), ("edi", 0x0040_1000), ("ebp", sp as u32 + 0x40), ("esp", sp as u32), ("eip", 0x0040_1A20)]
        .map(|(n, v)| reg(n, Group::General, v as u128, 4))
        .into();
    registers.extend([("cf", 1), ("pf", 0), ("af", 0), ("zf", 0), ("sf", 1), ("tf", 0), ("if", 1), ("df", 0), ("of", 0)].map(|(n, v)| reg(n, Group::Flags, v, 0)));
    let v = View {
        revision: 1,
        stop: 1,
        status: Status::Stopped(Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: "reading address 0".into(), first_chance: true }),
        pid: 880,
        arch: Arch::X86,
        program: "C:/samples/old.exe".into(),
        thread: 12,
        threads: vec![Thread { id: 12, name: String::new(), ip: 0x0040_1A20, teb: 0, suspended: false, held: false, waits: None }],
        registers,
        frames: vec![Frame { ip: 0x0040_1A20, sp, ret: 0x0040_1A2C, ..Default::default() }, Frame { ip: 0x0040_1A2C, sp: sp + 4, ret: 0x0040_1090, ..Default::default() }, Frame { ip: 0x0040_1090, sp: sp + 0x14, ret: 0, ..Default::default() }],
        modules: vec![Module { name: "old.exe".into(), path: "C:/samples/old.exe".into(), base: 0x0040_0000, size: 0x5000, build: None }].into(),
        regions: vec![
            Region { range: 0x0019_E000..0x001A_1000, kind: RegionKind::Stack, read: true, write: true, exec: false, guard: false },
            Region { range: 0x0040_1000..0x0040_3000, kind: RegionKind::Image, read: true, write: false, exec: true, guard: false },
            Region { range: 0x0040_3000..0x0040_4000, kind: RegionKind::Image, read: true, write: true, exec: false, guard: false },
        ]
        .into(),
        ..Default::default()
    };
    (v, Arc::new(Fake(vec![(0x0019_E000, stack), (0x0040_3000, data)])))
}

// ------------------------------------------------------------- Harnesses

/// The views of the program by themselves, at any width: the bar, the registers, the stack and one more.
struct Sheet {
    dbg: Debugger,
    doc: Doc,
    settings: Settings,
    actions: Vec<Action>,
    tab: Tab,
    ready: bool,
}
type S = Harness<'static, Sheet>;

fn sheet(view: View, memory: Arc<Fake>, width: f32) -> S {
    let mut dbg = Debugger::default();
    if view.arch == Arch::X64 {
        dbg.state.origin = Some(Origin::Launch(Launch { program: view.program.clone(), ..Default::default() }));
    }
    let batch = if view.arch == Arch::X64 { told() } else { Batch::default() };
    dbg.state.stand_in = Some(StandIn { batch, ..StandIn::new(view, Some(memory)) });
    let mut doc = Doc::new(1, Buffer::from_vec(vec![0; 0x4000]), 0.0);
    if dbg.view().unwrap().arch == Arch::X64 {
        doc.image = Some(image());
        doc.name = "crackme.exe".into();
    }
    // The mark of a running program moves in some themes, but not in this one.
    let settings = Settings { theme: "hexed".into(), ..Settings::default() };
    let state = Sheet { dbg, doc, settings, actions: vec![], tab: Tab::Calls, ready: false };
    let mut h = Harness::builder().with_size(vec2(width, 300.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_ui_state(
        |ui, s: &mut Sheet| {
            if !s.ready {
                theme::install(ui.ctx());
                s.ready = true;
                return;
            }
            theme::dress(ui.ctx(), &s.settings);
            let all = ui.ctx().content_rect();
            ui.painter().rect_filled(all, 0.0, theme::BG());
            s.dbg.observe(ui.ctx(), &|_, _| None);
            let bar = all.with_max_y(debug::height(&ui.ctx().clone(), &mut s.dbg));
            debug::strip(ui, bar, &mut s.dbg, Some(&s.doc), Some(&s.doc), &mut s.actions);
            // The log outlives the program.
            if s.dbg.shows() || s.tab == Tab::Log {
                let room = all.with_min_y(bar.bottom());
                let columns = if room.width() < 760.0 { vec![s.tab] } else { vec![Tab::Registers, Tab::Stack, s.tab] };
                for (i, t) in (0..).zip(&columns) {
                    let w = room.width() / columns.len() as f32;
                    let r = Rect::from_min_size(room.min + vec2(i as f32 * w, 0.0), vec2(w - 8.0, room.height()));
                    debug::area(ui, r, *t, &mut s.dbg, Some(&s.doc), &mut s.actions);
                }
            }
            debug::start(&ui.ctx().clone(), &mut s.dbg, &mut s.settings, &mut s.actions);
        },
        state,
    );
    steps(&mut h, 60);
    h
}

fn steps<T>(h: &mut Harness<'_, T>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

fn shot<T>(h: &mut Harness<'_, T>, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/debug-{name}.png")).unwrap();
}

fn show(h: &mut S, v: View) {
    let m = h.state().dbg.memory();
    h.state_mut().dbg.state.stand_in = Some(StandIn::new(v, m));
    h.step();
}

fn button<T>(h: &mut Harness<'_, T>, p: Pos2, b: PointerButton) {
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: p, button: b, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
}

fn at<T>(h: &Harness<'_, T>, label: &str) -> Rect {
    h.get_by_label(label).rect()
}

fn click<T>(h: &mut Harness<'_, T>, label: &str) {
    let p = at(h, label).center();
    h.hover_at(p);
    steps(h, 2);
    button(h, p, PointerButton::Primary);
    steps(h, 3);
}

fn double<T>(h: &mut Harness<'_, T>, p: Pos2) {
    h.hover_at(p);
    h.step();
    button(h, p, PointerButton::Primary);
    button(h, p, PointerButton::Primary);
    steps(h, 2);
}

fn typed<T>(h: &mut Harness<'_, T>, text: &str) {
    for c in text.chars() {
        h.event(Event::Text(c.to_string()));
        h.step();
    }
}

fn press<T>(h: &mut Harness<'_, T>, k: Key) {
    h.key_press(k);
    steps(h, 3);
}

fn stopped() -> S {
    sheet(view(Status::Stopped(Reason::Breakpoint(1))), memory(), 1046.0)
}

fn sent(h: &mut S) -> Vec<Command> {
    std::mem::take(&mut h.state_mut().actions).into_iter().filter_map(|a| if let Action::Debug(c) = a { Some(c) } else { None }).collect()
}
fn gone(h: &mut S) -> Vec<u64> {
    std::mem::take(&mut h.state_mut().actions).into_iter().filter_map(|a| if let Action::GotoAddress(v) = a { Some(v) } else { None }).collect()
}

fn app(size: [f32; 2]) -> Harness<'static, App> {
    let mut h = Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
    h.state_mut().add(Buffer::open(&std::env::current_exe().unwrap()).unwrap());
    settle(&mut h);
    h
}

/// Until background work is done, however busy the machine is.
fn settle(h: &mut Harness<'static, App>) {
    steps(h, 30);
    let start = Instant::now();
    while h.state().busy() {
        assert!(start.elapsed().as_secs() < 90, "background work never finished");
        std::thread::sleep(Duration::from_millis(3));
        h.step();
    }
    steps(h, 2);
}

// ------------------------------------------------------------- Behaviour

#[test]
fn registers_are_edited_in_place() {
    let mut h = stopped();
    let row = at(&h, "rcx 21B60A40040");
    double(&mut h, row.left_center() + vec2(60.0, 0.0));
    typed(&mut h, "1_0000");
    press(&mut h, Key::Enter);
    assert!(matches!(&sent(&mut h)[..], [Command::SetRegister(n, 0x10000)] if n == "rcx"));
    // The keyboard stays on the register; Enter edits it again and Escape gives up.
    press(&mut h, Key::Enter);
    typed(&mut h, "zz");
    steps(&mut h, 30);
    shot(&mut h, "edit-error");
    press(&mut h, Key::Enter);
    assert!(sent(&mut h).is_empty(), "nonsense is not sent");
    press(&mut h, Key::Escape);
    assert!(h.query_by_label("rcx 21B60A40040").is_some());
    assert!(sent(&mut h).is_empty());
}

#[test]
fn clicking_values_goes_there() {
    let mut h = stopped();
    click(&mut h, "rbx 21B60A40000");
    assert_eq!(gone(&mut h), [HEAP]);
    click(&mut h, "rax 48");
    assert!(gone(&mut h).is_empty(), "a small number leads nowhere");
    let slot = format!("Stack {:X} {:X}", SP + 8, HEAP + 0x40);
    click(&mut h, &slot);
    assert_eq!(gone(&mut h), [HEAP + 0x40]);
    click(&mut h, "Zero flag");
    assert!(matches!(&sent(&mut h)[..], [Command::SetRegister(n, 0)] if n == "zf"));
}

#[test]
fn stack_slots_are_edited() {
    let mut h = stopped();
    let slot = at(&h, &format!("Stack {:X} 48", SP + 0x28));
    double(&mut h, slot.left_center() + vec2(150.0, 0.0));
    typed(&mut h, "-1");
    press(&mut h, Key::Enter);
    assert!(matches!(&sent(&mut h)[..], [Command::Write(a, b)] if *a == SP + 0x28 && b[..] == [0xFF; 8]));
}

#[test]
fn stepping_keeps_rows_in_place() {
    let v = view(Status::Stopped(Reason::Breakpoint(1)));
    let mut h = sheet(v.clone(), memory(), 1046.0);
    let labels = ["rbx 21B60A40000", "r15 1", "rdi 0"];
    let before: Vec<Rect> = labels.iter().map(|l| at(&h, l)).collect();
    let slot = format!("Stack {SP:X} 18");
    let was = at(&h, &slot);
    let mut n = stepped(&v);
    show(&mut h, n.clone());
    steps(&mut h, 30);
    assert_eq!(at(&h, "rbx 21B60A40000"), before[0]);
    assert_eq!(at(&h, "r15 1"), before[1]);
    assert_eq!(at(&h, "rdi 1B"), before[2]);
    // A push moves the stack pointer, not the rows.
    n = stepped(&n);
    n.registers.iter_mut().find(|r| r.name == "rsp").unwrap().value -= 8;
    show(&mut h, n.clone());
    steps(&mut h, 40);
    assert_eq!(at(&h, &slot), was);
    // Far away it follows, and settles near the top.
    n = stepped(&n);
    n.registers.iter_mut().find(|r| r.name == "rsp").unwrap().value -= 0x4000;
    show(&mut h, n);
    steps(&mut h, 60);
    let now = at(&h, &format!("Stack {:X} 0", SP - 0x4008));
    assert!((now.top() - was.top()).abs() < 60.0, "{now:?} {was:?}");
}

#[test]
fn a_step_does_not_flicker() {
    let v = view(Status::Stopped(Reason::Step));
    let mut h = sheet(v.clone(), memory(), 1046.0);
    let running = View { status: Status::Running, revision: 2, ..v.clone() };
    show(&mut h, running);
    steps(&mut h, 3);
    assert!(h.query_by_label("Stopped after a step").is_some(), "too soon to call it running");
    steps(&mut h, 20);
    assert!(h.query_by_label("Running").is_some());
    assert!(h.query_by_label("rbx 21B60A40000").is_some(), "the last values stay");
    let row = at(&h, "rbx 21B60A40000");
    h.state_mut().actions.clear();
    double(&mut h, row.left_center() + vec2(60.0, 0.0));
    typed(&mut h, "5");
    press(&mut h, Key::Enter);
    assert!(sent(&mut h).is_empty(), "nothing can be changed while it runs");
}

#[test]
fn run_buttons_ask_for_commands() {
    let mut h = stopped();
    let places = |h: &S| ["Step over", "Step into", "Step out", "Restart", "Stop the program"].map(|n| at(h, n));
    let before = places(&h);
    for (label, cmd) in [("Continue", Cmd::DebugRun), ("Step over", Cmd::StepOver), ("Step into", Cmd::StepInto), ("Step out", Cmd::StepOut), ("Restart", Cmd::DebugRestart), ("Stop the program", Cmd::DebugStop)] {
        h.state_mut().actions.clear();
        click(&mut h, label);
        assert!(matches!(&h.state().actions[..], [Action::Run(c)] if *c == cmd), "{label}: {:?}", h.state().actions);
    }
    let v = View { status: Status::Running, revision: 5, ..view(Status::Running) };
    show(&mut h, v);
    steps(&mut h, 30);
    assert_eq!(places(&h), before, "buttons stay where they are");
    h.state_mut().actions.clear();
    click(&mut h, "Step over");
    assert!(h.state().actions.is_empty(), "disabled while running");
    click(&mut h, "Pause");
    assert!(matches!(&h.state().actions[..], [Action::Run(Cmd::DebugPause)]));
}

#[test]
fn exceptions_can_be_passed_on() {
    let (v, m) = small();
    let mut h = sheet(v, m, 1046.0);
    assert!(h.query_by_label("Access violation reading address 0").is_some());
    assert!(h.query_by_label("Continue and ignore the exception").is_some());
    click(&mut h, "Pass the exception to the program");
    assert!(matches!(&sent(&mut h)[..], [Command::ContinueWithException]));
}

#[test]
fn breakpoints_are_managed_in_place() {
    let mut h = stopped();
    h.state_mut().tab = Tab::Breakpoints;
    steps(&mut h, 3);
    steps(&mut h, 20);
    let name = "check_licence";
    click(&mut h, &format!("Enable {name}"));
    assert!(matches!(&sent(&mut h)[..], [Command::ChangeBreakpoint(2, b)] if b.enabled && b.condition == "rcx == 5 && [rsp+8] != 0"));
    // A condition the engine refused is explained where it was typed.
    assert_eq!(h.get_all_by_label("Condition of factorial").count(), 1);
    shot(&mut h, "breakpoints");
    click(&mut h, "Condition of factorial");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "rcx == 5");
    shot(&mut h, "condition");
    press(&mut h, Key::Enter);
    match &sent(&mut h)[..] {
        [Command::ChangeBreakpoint(5, b)] => assert_eq!(b.condition, "rcx == 5"),
        c => panic!("{c:?}"),
    }
    // Keys on a row.
    press(&mut h, Key::Delete);
    assert!(matches!(&sent(&mut h)[..], [Command::RemoveBreakpoint(5)]));
}

#[test]
fn watching_the_selection() {
    let mut h = stopped();
    let data = image().sections.iter().find(|s| s.name == ".rdata").unwrap().clone();
    // The document here only has to know its addresses.
    let raw = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let mut doc = Doc::new(1, Buffer::from_vec(raw), 0.0);
    doc.image = Some(image());
    let len = doc.len();
    doc.view.jump(data.offset..data.offset + 4, true, len, 0.0);
    h.state_mut().doc = doc;
    h.state_mut().tab = Tab::Breakpoints;
    steps(&mut h, 3);
    click(&mut h, "Add a breakpoint");
    steps(&mut h, 20);
    shot(&mut h, "watch-menu");
    click(&mut h, "Stop when it is written");
    // The app sets it by the same rules as the command does.
    match &std::mem::take(&mut h.state_mut().actions)[..] {
        [Action::Stop { places, then: Then::Stop }] => assert_eq!(places[..], [(Place::Module("crackme.exe".into(), data.va - image().base), Trigger::Write(4))]),
        a => panic!("{a:?}"),
    }
}

#[test]
fn calls_select_a_frame_and_threads_switch() {
    let mut h = stopped();
    let t = text(&image());
    click(&mut h, "Call 1 check_licence+38");
    assert_eq!(gone(&mut h), [t + 0x1238]);
    assert_eq!(h.state().dbg.told.moment.as_ref().unwrap().frame, 1);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert_eq!(h.state().dbg.told.moment.as_ref().unwrap().frame, 2, "arrows and Enter walk the calls");
    h.state_mut().tab = Tab::Threads;
    steps(&mut h, 3);
    click(&mut h, "Thread 1312");
    assert!(matches!(&sent(&mut h)[..], [Command::SelectThread(1312)]));
}

#[test]
fn lists_filter_and_walk_past_the_edge() {
    let mut v = view(Status::Stopped(Reason::Pause));
    v.regions = many_regions();
    let mut h = sheet(v, memory(), 1046.0);
    h.state_mut().tab = Tab::Memory;
    steps(&mut h, 3);
    let first = format!("Region {:X}", many_regions()[0].range.start);
    click(&mut h, &first);
    for _ in 0..40 {
        h.key_press(Key::ArrowDown);
        h.step();
    }
    h.state_mut().actions.clear();
    press(&mut h, Key::Enter);
    assert_eq!(gone(&mut h), [many_regions()[40].range.start]);
    h.ctx.memory_mut(|m| m.request_focus(eframe::egui::Id::unique(("debug-filter", "memory"))));
    h.step();
    typed(&mut h, "rwx");
    steps(&mut h, 3);
    shot(&mut h, "memory-filter");
    let n = many_regions().iter().filter(|r| r.exec && r.write).count();
    assert!(n > 0);
    assert!(h.query_all_by_label_contains("Region ").count() <= n.min(12));
}

#[test]
fn the_seam_changes_the_height() {
    let mut h = debugging([1440.0, 900.0]);
    let top = |h: &Harness<'static, App>| at(h, "rbx 21B60A40000").top();
    let was = top(&h);
    // Between the bytes and the views of the program.
    let r = h.state().panes.rect(Shown::Registers.id()).unwrap().1;
    let from = r.center_top();
    h.hover_at(from);
    steps(&mut h, 2);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    for i in 1..=8 {
        h.hover_at(from + vec2(0.0, i as f32 * 10.0));
        h.step();
    }
    h.event(Event::PointerButton { pos: from + vec2(0.0, 80.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    steps(&mut h, 30);
    assert!((top(&h) - was - 80.0).abs() < 12.0, "{} then {}", was, top(&h));
    // It is a preference, so it is there again after a restart.
    let kept = &h.state().panes.arrangements;
    let back = Arrangements::load(&kept.save());
    assert!(back.debugging.is_some() && back.debugging.map(|l| l.main) == kept.debugging.clone().map(|l| l.main));
}

#[test]
fn the_reason_is_shown_also_without_the_views() {
    let mut h = debugging([1440.0, 900.0]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    steps(&mut h, 40);
    h.state_mut().debug.state.stand_in = Some(StandIn::new(view(Status::Failed("The file is locked by another program.".into())), None));
    steps(&mut h, 40);
    shot(&mut h, "failed-app");
    h.state_mut().actions.clear();
    click(&mut h, "Try again");
    assert!(h.state().actions.iter().any(|a| matches!(a, Action::Launch(_))), "{:?}", h.state().actions);
}

/// A program file in a folder of its own, gone when dropped.
struct Exe(PathBuf);
impl Drop for Exe {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
        std::fs::remove_dir(self.0.parent().unwrap()).ok();
    }
}

fn write_exe(name: &str, dll: bool) -> Exe {
    let mut b = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    b.truncate(0x1000);
    let nt = u32::from_le_bytes(b[0x3C..0x40].try_into().unwrap()) as usize;
    if dll {
        b[nt + 23] |= 0x20;
    }
    let dir = std::env::temp_dir().join(format!("hexed-debug-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    Exe(p)
}

fn wait(h: &mut S) {
    let t = Instant::now();
    steps(h, 2);
    while h.state().dbg.busy() {
        assert!(t.elapsed().as_secs() < 60);
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
    steps(h, 15);
}

/// No session yet, only the dialogs.
fn dialogs(width: f32) -> S {
    let mut h = sheet(view(Status::Exited(0)), memory(), width);
    h.state_mut().dbg.state.stand_in = None;
    h.state_mut().dbg.state.origin = None;
    h.set_size(vec2(width, 640.0));
    steps(&mut h, 30);
    h
}

#[test]
fn launching_by_keyboard() {
    let file = write_exe("crackme.exe", false);
    let exe = file.0.clone();
    let mut h = dialogs(900.0);
    let s = h.state_mut();
    s.dbg.ask_launch(&s.settings, exe.clone(), true);
    wait(&mut h);
    shot(&mut h, "launch");
    assert!(h.state().actions.is_empty(), "nothing runs before it is confirmed");
    typed(&mut h, "--level 3");
    press(&mut h, Key::Enter);
    let l = match &h.state().actions[..] {
        [Action::Launch(l)] => l.clone(),
        a => panic!("{a:?}"),
    };
    assert_eq!((l.program.as_path(), &*l.arguments, l.first_stop), (exe.as_path(), "--level 3", FirstStop::Entry));
    assert!(h.state().dbg.start.is_none());
    assert_eq!(h.state().settings.launches.get(&exe), Some(&l), "remembered for next time");

    // Next time it is filled in, and Escape runs nothing.
    h.state_mut().actions.clear();
    let s = h.state_mut();
    s.dbg.ask_launch(&s.settings, exe, false);
    wait(&mut h);
    assert!(matches!(&h.state().dbg.start, Some(Start::Launch(l)) if l.arguments == "--level 3"));
    press(&mut h, Key::Escape);
    steps(&mut h, 20);
    assert!(h.state().dbg.start.is_none() && h.state().actions.is_empty());
}

#[test]
fn a_library_cannot_be_launched() {
    let dll = write_exe("plugin.dll", true);
    let mut h = dialogs(900.0);
    let s = h.state_mut();
    s.dbg.ask_launch(&s.settings, dll.0.clone(), false);
    wait(&mut h);
    shot(&mut h, "launch-dll");
    assert!(h.query_by_label_contains("This is a DLL").is_some());
    press(&mut h, Key::Enter);
    steps(&mut h, 20);
    assert!(h.state().dbg.start.is_none() && h.state().actions.is_empty());
}

fn processes() -> Vec<Process> {
    let mut v: Vec<Process> = (0..60)
        .map(|i| Process { pid: 1000 + i * 4, name: ["svchost.exe", "notepad.exe", "chrome.exe", "game.exe"][i as usize % 4].into(), path: if i % 4 == 0 { "".into() } else { "C:/x/a.exe".into() }, title: if i % 4 == 1 { format!("Notes {i}.txt - Notepad") } else { String::new() }, arch: if i % 8 == 3 { Arch::X86 } else { Arch::X64 } })
        .collect();
    v.push(Process { pid: 77, name: "phone-link.exe".into(), path: "C:/x/p.exe".into(), title: "Phone".into(), arch: Arch::Arm64 });
    v
}

#[test]
fn attaching_by_keyboard() {
    let mut h = dialogs(900.0);
    let d = &mut h.state_mut().dbg;
    d.list_from(processes);
    d.ask_attach();
    wait(&mut h);
    shot(&mut h, "attach");
    typed(&mut h, "notes 5.");
    steps(&mut h, 3);
    assert!(h.query_by_label("notepad.exe 1020").is_some());
    assert!(h.query_by_label("notepad.exe 1004").is_none());
    for _ in 0..8 {
        press(&mut h, Key::Backspace);
    }
    typed(&mut h, "note");
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowUp);
    press(&mut h, Key::Enter);
    assert!(matches!(&h.state().actions[..], [Action::Attach(1020)]), "{:?}", h.state().actions);
    assert!(h.state().dbg.start.is_none());

    // One of another architecture is listed but refused.
    h.state_mut().actions.clear();
    h.state_mut().dbg.ask_attach();
    wait(&mut h);
    typed(&mut h, "phone");
    press(&mut h, Key::Enter);
    assert!(h.state().actions.is_empty() && h.state().dbg.start.is_some());
}

#[test]
fn failure_offers_another_try() {
    let mut h = sheet(view(Status::Failed("Windows says this program needs administrator rights. Start hexed as administrator and try again.".into())), memory(), 1046.0);
    shot(&mut h, "failed");
    click(&mut h, "Try again");
    assert!(matches!(&h.state().actions[..], [Action::Launch(_)]), "{:?}", h.state().actions);
}

#[test]
fn everything_comes_to_rest() {
    let states = [Status::Starting, Status::Running, Status::Stopped(Reason::Step), Status::Exited(3), Status::Detached, Status::Failed("No".into())];
    for s in states {
        for tab in [Tab::Calls, Tab::Breakpoints, Tab::Log] {
            let mut h = sheet(view(s.clone()), memory(), 1046.0);
            h.state_mut().tab = tab;
            assert!(h.try_run().is_ok(), "{s:?} with {tab:?} never stops repainting");
        }
    }
    // While running it wakes about once a second, for the clock.
    let h = sheet(view(Status::Running), memory(), 1046.0);
    let wait = h.output().viewport_output.values().next().unwrap().repaint_delay;
    assert!(wait > Duration::from_millis(100) && wait <= Duration::from_millis(1100), "{wait:?}");
}

fn many_regions() -> Arc<[Region]> {
    let mut v = view(Status::Running).regions.to_vec();
    v.extend((0..5000u64).map(|i| Region {
        range: 0x0100_0000_0000 + i * 0x20000..0x0100_0000_0000 + i * 0x20000 + 0x1000 * (1 + i % 31),
        kind: [RegionKind::Private, RegionKind::Heap, RegionKind::Mapped, RegionKind::Stack][i as usize % 4],
        read: true,
        write: i % 3 != 0,
        exec: i % 500 == 1,
        guard: i % 40 == 3,
    }));
    v.sort_by_key(|r| r.range.start);
    v.into()
}

fn huge() -> View {
    let t = text(&image());
    let mut v = view(Status::Stopped(Reason::Breakpoint(1)));
    v.regions = many_regions();
    v.threads = (0..60).map(|i| Thread { id: 4000 + i * 4, name: if i % 3 == 0 { format!("Worker {i}") } else { String::new() }, ip: t + 0x1800 + i as u64 * 3, teb: 0, suspended: i % 7 == 0, held: false, waits: None }).collect();
    v.thread = 4000;
    let (top, last) = (v.frames[0].clone(), v.frames[4].clone());
    v.frames = std::iter::once(top).chain((0..9000).map(|i| Frame { ip: t + 0x1634, sp: SP + 0x40 + i, ret: t + 0x1634, ..Default::default() })).chain([last]).collect();
    v
}

/// Frames by themselves, without the GPU. Prints what they cost.
#[test]
fn large_programs_stay_quick() {
    for tab in [Tab::Memory, Tab::Log, Tab::Calls, Tab::Threads] {
        let mut h = sheet(huge(), memory(), 1400.0);
        let log = (0..100_000).map(|i| format!("[{i:06}] request {} took {} ms", i * 7919 % 1000, i % 37));
        h.state_mut().dbg.state.stand_in.as_mut().unwrap().batch = lines(log);
        h.state_mut().tab = tab;
        steps(&mut h, 40);
        shot(&mut h, &format!("huge-{}", tab.label().to_lowercase()));
        let mut times: Vec<Duration> = (0..60)
            .map(|_| {
                let t = Instant::now();
                h.step();
                t.elapsed()
            })
            .collect();
        times.sort();
        // Typing in the filter goes through everything once.
        let filter = match tab {
            Tab::Memory => "memory",
            Tab::Log => "log",
            _ => "",
        };
        let mut worst = Duration::ZERO;
        if !filter.is_empty() {
            h.ctx.memory_mut(|m| m.request_focus(eframe::egui::Id::unique(("debug-filter", filter))));
            h.step();
            for c in ["1", "2", "3"] {
                h.event(Event::Text(c.into()));
                let t = Instant::now();
                h.step();
                worst = worst.max(t.elapsed());
            }
        }
        println!("{tab:?}: median {:?}, slowest {:?}, filter {:?}", times[30], times[59], worst);
        // Generous, since tests share a loaded machine and are barely optimised.
        assert!(times[30] < Duration::from_millis(40), "{tab:?} takes {:?}", times[30]);
    }
}

// ------------------------------------------- What the stop, the past and the user tell

/// All text on screen, also what has no name for screen readers.
fn drawn<T>(h: &Harness<'_, T>) -> String {
    fn of(s: &eframe::egui::Shape, out: &mut String) {
        match s {
            eframe::egui::Shape::Text(t) => {
                out.push_str(t.galley.text());
                out.push('\n');
            }
            eframe::egui::Shape::Vec(all) => all.iter().for_each(|s| of(s, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    h.output().shapes.iter().for_each(|s| of(&s.shape, &mut out));
    out
}

fn secondary<T>(h: &mut Harness<'_, T>, label: &str) {
    let p = at(h, label).center();
    h.hover_at(p);
    steps(h, 2);
    button(h, p, PointerButton::Secondary);
    steps(h, 20);
}

const KEPT: [&str; 5] = ["[rbx+100] as handler", "dword [rsp+28] as length", "text(rbx) as key", "[[rbx+80]+100]", "[123456]"];

fn with_kept(width: f32) -> S {
    let mut h = stopped();
    h.set_size(vec2(width, 420.0));
    h.state_mut().doc.project.kept = KEPT.map(String::from).to_vec();
    h.state_mut().doc.revision += 1;
    steps(&mut h, 40);
    h
}

#[test]
fn kept_values_stand_below_the_flags() {
    let t = text(&image());
    let mut h = with_kept(1046.0);
    let handler = format!("handler {:X}", t + 0x1200);
    // Names at one place and values at another, below the flags and above the groups.
    let [flags, first, second, groups] = ["Zero flag", &handler, "length 48", "Segment registers"].map(|l| at(&h, l).top());
    assert!(flags < first && first < second && second < groups);
    assert!(h.query_by_label("key \"KEY-7F3A-19C2-EE40-B8D1-004\"").is_some());
    assert!(h.query_by_label_contains("[[rbx+80]+100]").is_none(), "three, and the rest is asked for");
    shot(&mut h, "kept");
    click(&mut h, "2 more watched values");
    assert!(h.query_by_label(&format!("[[rbx+80]+100] {:X}", t + 0x1200)).is_some());
    assert!(h.query_by_label_contains("[123456] The memory at 123456 cannot be read").is_some());
    steps(&mut h, 20);
    shot(&mut h, "kept-all");

    // A click goes where it points, or to where it is stored.
    click(&mut h, &handler);
    assert_eq!(gone(&mut h), [t + 0x1200]);
    click(&mut h, "length 48");
    assert_eq!(gone(&mut h), [SP + 0x28]);
    // The key for a breakpoint waits for it to change, and follows its path.
    press(&mut h, Key::F9);
    match &sent(&mut h)[..] {
        [Command::AddBreakpoint(b)] => assert_eq!((&b.place, b.trigger), (&Place::Path("rsp+28".into()), Trigger::Write(4))),
        c => panic!("{c:?}"),
    }
    click(&mut h, "key \"KEY-7F3A-19C2-EE40-B8D1-004\"");
    h.state_mut().actions.clear();
    press(&mut h, Key::F9);
    assert!(matches!(&h.state().actions[..], [Action::Error(e)] if e.contains("Only writes to memory")), "{:?}", h.state().actions);

    // Typed over in place, and taken away.
    h.state_mut().actions.clear();
    press(&mut h, Key::Enter);
    typed(&mut h, "text(rbx) as rax");
    press(&mut h, Key::Enter);
    assert!(h.state().actions.is_empty(), "a register is no name");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "text(rbx) as serial");
    press(&mut h, Key::Enter);
    assert!(matches!(&h.state().actions[..], [Action::Keep(k)] if k == "text(rbx) as serial"), "{:?}", h.state().actions);
    click(&mut h, "Watch a value");
    h.state_mut().actions.clear();
    typed(&mut h, "[rcx]");
    steps(&mut h, 3);
    shot(&mut h, "kept-typing");
    press(&mut h, Key::Enter);
    assert!(matches!(&h.state().actions[..], [Action::Keep(k)] if k == "[rcx]"), "{:?}", h.state().actions);
}

/// A program whose memory another thread changes.
struct Moving(std::sync::atomic::AtomicU64);
impl Memory for Moving {
    fn read(&self, _: u64, out: &mut [u8]) -> usize {
        let v = self.0.load(std::sync::atomic::Ordering::Relaxed).to_le_bytes();
        out.iter_mut().zip(v.iter().cycle()).for_each(|(o, b)| *o = *b);
        out.len()
    }
}

#[test]
fn kept_values_move_while_the_program_runs() {
    let mut h = stopped();
    h.set_size(vec2(1046.0, 420.0));
    h.state_mut().doc.project.kept = vec!["[5000] as health".into()];
    h.state_mut().doc.revision += 1;
    let m = Arc::new(Moving(500.into()));
    let first = View { stop: 2, revision: 2, ..view(Status::Stopped(Reason::Step)) };
    let running = View { status: Status::Running, revision: 3, ..first.clone() };
    for v in [first, running] {
        h.state_mut().dbg.state.stand_in = Some(StandIn::new(v, Some(m.clone())));
        steps(&mut h, 60);
    }
    assert!(h.query_by_label("health 1F4").is_some());
    // As long as it stays the same only the clock wants a frame.
    std::thread::sleep(Duration::from_millis(350));
    h.step();
    let wait = h.output().viewport_output.values().next().unwrap().repaint_delay;
    assert!(wait > Duration::from_millis(100), "{wait:?}");
    m.0.store(450, std::sync::atomic::Ordering::Relaxed);
    let t = Instant::now();
    while h.query_by_label("health 1C2").is_none() {
        assert!(t.elapsed().as_secs() < 10, "the new value never showed up");
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    shot(&mut h, "kept-running");
}

#[test]
fn kept_values_are_kept_with_the_program() {
    let mut h = debugging([1440.0, 900.0]);
    let ctx = h.ctx.clone();
    let program = PathBuf::from("C:/samples/crackme.exe");
    let kept = |h: &Harness<'static, App>| h.state().settings.projects.get(&program).map(|p| p.kept.clone()).unwrap_or_default();
    let keep = |h: &mut Harness<'static, App>, text: &str| h.state_mut().act(&ctx, Action::Keep(text.into()));
    keep(&mut h, "[rbx] as key");
    keep(&mut h, "[rbx] as key");
    keep(&mut h, "[rbx");
    assert_eq!(kept(&h), ["[rbx] as key"]);
    assert!(h.state().messages().iter().any(|m| m.contains("closing ] is missing")), "{:?}", h.state().messages());
    for i in 0..20 {
        keep(&mut h, &format!("[{i}000]"));
    }
    assert_eq!(kept(&h).len(), 21, "as many as are wanted");
}

#[test]
fn stack_slots_have_names() {
    let t = text(&image());
    let mut h = stopped();
    // What the function began with is above its return address, which is the last slot of its part.
    let entry = SP + 0x38;
    let at_entry = |va: u64| va.wrapping_sub(entry) as i64 as i32;
    let slots = [((t + 0x1480, at_entry(SP + 8)), ("path".into(), "wchar_t *".into())), ((t + 0x1480, 0x10), ("length".into(), "size_t".into()))].into();
    h.state_mut().doc.know = Arc::new(Knowledge { slots, ..Default::default() });
    h.state_mut().doc.revision += 1;
    steps(&mut h, 40);
    let path = format!("Stack {:X} {:X} path", SP + 8, HEAP + 0x40);
    assert!(h.query_by_label(&path).is_some());
    let above = format!("Stack {:X} {:X} length", entry + 0x10, HEAP + 0x80);
    assert!(h.query_by_label(&above).is_some(), "a parameter belongs to the function that was called");
    shot(&mut h, "slots");
    // F2 names one, like in C.
    click(&mut h, &format!("Stack {:X} 48", SP + 0x28));
    h.state_mut().actions.clear();
    press(&mut h, Key::F2);
    typed(&mut h, "int 5");
    press(&mut h, Key::Enter);
    assert!(h.state().actions.is_empty(), "that is no name");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "int left");
    press(&mut h, Key::Enter);
    match &h.state().actions[..] {
        [Action::SetSlot { function, at, name, ty }] => assert_eq!((*function, *at, &**name, &**ty), (t + 0x1480, at_entry(SP + 0x28), "left", "int")),
        a => panic!("{a:?}"),
    }
}

#[test]
fn an_outer_call_shows_its_own_registers() {
    let mut v = view(Status::Stopped(Reason::Breakpoint(1)));
    v.frames[1].regs[3] = 0x1234;
    v.frames[1].regs[4] = v.frames[1].sp;
    v.frames[1].sure = 1 << 3 | 1 << 4;
    let mut h = sheet(v, memory(), 1046.0);
    click(&mut h, "Call 1 check_licence+38");
    steps(&mut h, 40);
    for label in ["rbx 1234", "rax 48, may have changed", &format!("rsp {:X}", SP + 0x40), &format!("rip {:X}", text(&image()) + 0x1238)] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
    shot(&mut h, "outer-call");
    h.state_mut().actions.clear();
    let row = at(&h, "rbx 1234");
    double(&mut h, row.left_center() + vec2(60.0, 0.0));
    typed(&mut h, "5");
    press(&mut h, Key::Enter);
    assert!(sent(&mut h).is_empty(), "it can only be changed where the program is");
    // A call that returns to a place reached again and again is told by thread and depth.
    secondary(&mut h, "Call 0 decode_block+10");
    click(&mut h, "Run until it returns");
    match &sent(&mut h)[..] {
        [Command::AddBreakpoint(b), Command::Continue] => assert_eq!((b.once, &*b.condition), (true, &*format!("rsp > 0x{SP:X} && thread == 0x1EA4"))),
        c => panic!("{c:?}"),
    }
}

/// `mov eax, [rax+8]` where the program stopped, and a text on the stack and one on the heap.
fn crash(rax: u64) -> (View, Arc<Fake>) {
    let t = text(&image());
    let mut v = view(Status::Stopped(Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: format!("reading address {:X}", rax + 8), first_chance: true }));
    v.registers.iter_mut().find(|r| r.name == "rax").unwrap().value = rax.into();
    let mut m = Arc::try_unwrap(memory()).ok().unwrap();
    m.0.push((t + 0x1480, [[0x90; 16].as_slice(), &[0x8B, 0x40, 0x08], &[0xCC; 32]].concat()));
    (v, Arc::new(m))
}

#[test]
fn the_bar_tells_what_went_wrong() {
    let (v, m) = crash(0);
    for w in [711.0, 1046.0, 1600.0] {
        let mut h = sheet(v.clone(), m.clone(), w);
        assert!(h.query_by_label_contains("Reads address 8: rax is 0").is_some(), "{}", drawn(&h));
        shot(&mut h, &format!("bar-story-{w}"));
        // The buttons and the beginning of the text never move, and the exception can be passed on.
        assert!((h.get_by_label_contains("Reads address 8: rax is 0").rect().left() - 250.0).abs() < 30.0);
        h.state_mut().actions.clear();
        click(&mut h, "Pass the exception to the program");
        assert!(matches!(&sent(&mut h)[..], [Command::ContinueWithException]));
        if w == 1046.0 {
            click(&mut h, "Do not stop for this exception again");
            match &sent(&mut h)[..] {
                [Command::AddBreakpoint(b)] => assert_eq!((&b.place, b.trigger, b.then), (&Place::Anywhere, Trigger::Throw(0xC000_0005), Then::Pass)),
                c => panic!("{c:?}"),
            }
            // Its row in Breakpoints is all there is to say after that.
            let mut again = v.clone();
            again.revision += 1;
            again.breakpoints.push(Armed { id: 9, spec: Breakpoint { trigger: Trigger::Throw(0xC000_0005), then: Then::Pass, ..Breakpoint::at(Place::Anywhere) }, address: None, hits: 0, error: String::new() });
            show(&mut h, again);
            steps(&mut h, 3);
            assert!(h.query_by_label("Do not stop for this exception again").is_none());
        }
    }
}

#[test]
fn a_pause_in_windows_leads_back_to_your_code() {
    let t = text(&image());
    let mut v = view(Status::Stopped(Reason::Pause));
    let inside = 0x7FFB_1C3A_D8A4;
    v.registers.iter_mut().find(|r| r.name == "rip").unwrap().value = inside;
    v.frames.insert(0, Frame { ip: inside as u64, sp: SP - 0x40, ret: t + 0x1490, ..Default::default() });
    for w in [711.0, 1046.0, 1600.0] {
        let mut h = sheet(v.clone(), memory(), w);
        shot(&mut h, &format!("bar-windows-{w}"));
        h.state_mut().actions.clear();
        if w > 800.0 {
            click(&mut h, "Run back to your code");
            assert!(matches!(&h.state().actions[..], [Action::Run(Cmd::RunOut)]), "{:?}", h.state().actions);
        }
        if w > 1500.0 {
            click(&mut h, "decode_block");
            assert!(h.state().actions.iter().any(|a| matches!(a, Action::PickCall(1))), "{:?}", h.state().actions);
        }
    }
}

#[test]
fn steps_by_line_say_so() {
    let mut h = stopped();
    let was = at(&h, "Step over");
    h.state_mut().dbg.state.by_line = true;
    steps(&mut h, 3);
    assert_eq!(at(&h, "Step over the line"), was);
    // Who is being debugged is asked of the dot.
    assert!(h.query_by_label_contains("crackme.exe, process").is_some());
}

/// Only the stack is as it was. A text on the heap may be another one by now.
#[test]
fn the_past_is_told_from_what_was_kept() {
    let mut m = Arc::try_unwrap(memory()).ok().unwrap();
    let sp = (SP - STACK) as usize;
    m.0[0].1[sp + 0x200..sp + 0x20C].copy_from_slice(b"on the stack");
    put(&mut m.0[0].1, sp as u64 + 0x10, SP + 0x200);
    let m = Arc::new(m);
    let v = view(Status::Stopped(Reason::Step));
    let mut h = sheet(v.clone(), m.clone(), 1400.0);
    h.set_size(vec2(1400.0, 700.0));
    h.state_mut().doc.project.kept = vec!["text(rbx) as key".into(), "[rsp+8]".into()];
    h.state_mut().doc.revision += 1;
    steps(&mut h, 40);
    assert!(["KEY-7F3A", "licence.dat", "on the stack"].iter().all(|t| drawn(&h).contains(t)));
    let mut stack = vec![0; Past::STACK];
    let n = m.read(SP, &mut stack);
    stack.truncate(n);
    let next = View { stop: 2, ..stepped(&v) };
    let batch = Batch { stops: [Past { stack: (SP, stack.into()), ..kept(&v) }, kept(&next)].into(), modules: v.modules.clone(), ..Default::default() };
    h.state_mut().dbg.state.stand_in = Some(StandIn { batch, ..StandIn::new(next, Some(m)) });
    steps(&mut h, 10);
    // This was never on screen, so only what the stop itself kept can be told.
    h.state_mut().doc.project.kept.push("[rbx]".into());
    h.state_mut().doc.revision += 1;
    assert!(h.state_mut().dbg.look_at(When::Stop(1)));
    steps(&mut h, 40);
    shot(&mut h, "past-kept");
    let all = drawn(&h);
    assert!(all.contains("on the stack") && !all.contains("licence.dat"), "{all}");
    assert!(all.contains("not kept"));
    // What a kept value was at that stop is remembered with it.
    assert_eq!(all.matches("KEY-7F3A").count(), 1, "{all}");
    assert!(h.query_by_label("key \"KEY-7F3A-19C2-EE40-B8D1-004\"").is_some() && h.query_by_label("[rbx] not kept").is_some());
}

#[test]
fn a_recording_has_a_track() {
    let v = view(Status::Stopped(Reason::Recorded(Ended::Asked)));
    let t = text(&image());
    let steps_of = (0..9300).map(|i| StepOf { ip: t + 0x1480 + i % 32, ..Default::default() }).collect();
    let r = Arc::new(Recording::of(Arch::X64, v.modules.clone(), 7844, steps_of, Ended::Asked));
    for w in [711.0, 1046.0, 1600.0] {
        let mut h = sheet(v.clone(), memory(), w);
        let mut next = v.clone();
        next.revision += 1;
        h.state_mut().dbg.state.stand_in = Some(StandIn { recording: Some(r.clone()), ..StandIn::new(next, Some(memory())) });
        steps(&mut h, 3);
        let d = &mut h.state_mut().dbg;
        let m = d.told.moment.clone().unwrap();
        d.told.moment = Some(Moment { when: When::Step(411), known: Some(vec![]), ..m });
        (d.past.when, d.past.reached) = (When::Step(411), vec![5000..5200]);
        steps(&mut h, 30);
        assert!(h.query_by_label("412 of 9,300").is_some());
        shot(&mut h, &format!("bar-recording-{w}"));
        // Its keys walk along the steps, but nothing returns in there, which it says.
        h.state_mut().actions.clear();
        click(&mut h, "Step over");
        click(&mut h, "Step out");
        assert!(matches!(&h.state().actions[..], [Action::Run(Cmd::StepOver), Action::Error(why)] if why == "Go back to now first"), "{:?}", h.state().actions);
        h.state_mut().actions.clear();
        let track = at(&h, "Step of the recording");
        h.hover_at(track.center());
        h.step();
        button(&mut h, track.center(), PointerButton::Primary);
        assert!(matches!(&h.state().actions[..], [Action::Look(When::Step(4640..4660)), ..]), "{:?}", h.state().actions);
    }
}

#[test]
fn events_are_rows_like_breakpoints() {
    let mut v = view(Status::Stopped(Reason::Pause));
    let armed = |id, spec: Breakpoint, hits| Armed { id, spec, address: None, hits, error: String::new() };
    let any = |trigger| Breakpoint { trigger, ..Breakpoint::at(Place::Anywhere) };
    v.breakpoints = vec![
        armed(1, any(Trigger::Throw(0)), 0),
        armed(2, Breakpoint { then: Then::Pass, ..any(Trigger::Throw(0xE06D_7363)) }, 31),
        armed(3, Breakpoint { filter: "plugin".into(), ..any(Trigger::Load) }, 1),
        armed(4, Breakpoint { then: Then::Log, log: "said {said}".into(), condition: "hits > 5".into(), ..any(Trigger::Say) }, 2),
        armed(5, Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(Place::Path("[game.exe+10]+4".into())) }, 0),
    ];
    let mut h = sheet(v, memory(), 1046.0);
    h.state_mut().tab = Tab::Breakpoints;
    steps(&mut h, 40);
    for l in ["Breakpoint Any exception", "Breakpoint Exception E06D7363, C++", "Breakpoint A module loads", "Breakpoint The program prints a text", "Breakpoint [game.exe+10]+4"] {
        assert!(h.query_by_label(l).is_some(), "{l}");
    }
    shot(&mut h, "events");
    // One code only: it is typed where the row says so.
    let row = at(&h, "Breakpoint Any exception").center();
    h.hover_at(row);
    steps(&mut h, 20);
    shot(&mut h, "events-near");
    click(&mut h, "Filter of Any exception");
    typed(&mut h, "what");
    press(&mut h, Key::Enter);
    assert!(sent(&mut h).is_empty(), "no code");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "C0000094");
    press(&mut h, Key::Enter);
    assert!(matches!(&sent(&mut h)[..], [Command::ChangeBreakpoint(1, b)] if b.trigger == Trigger::Throw(0xC000_0094)));
    click(&mut h, "Filter of A module loads");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "steam");
    press(&mut h, Key::Enter);
    assert!(matches!(&sent(&mut h)[..], [Command::ChangeBreakpoint(3, b)] if b.filter == "steam"));
    click(&mut h, "Log text of The program prints a text");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "{said}!");
    press(&mut h, Key::Enter);
    assert!(matches!(&sent(&mut h)[..], [Command::ChangeBreakpoint(4, b)] if b.log == "{said}!" && b.condition == "hits > 5"));
    secondary(&mut h, "Breakpoint Any exception");
    click(&mut h, "Pass to the program");
    assert!(matches!(&sent(&mut h)[..], [Command::ChangeBreakpoint(1, b)] if b.then == Then::Pass));
    steps(&mut h, 20);
    click(&mut h, "Add a breakpoint");
    steps(&mut h, 20);
    shot(&mut h, "events-menu");
    click(&mut h, "Stop when a thread starts");
    assert!(matches!(&std::mem::take(&mut h.state_mut().actions)[..], [Action::Run(Cmd::StopAtThread)]));
}

#[test]
fn a_thread_can_be_held() {
    let mut v = view(Status::Stopped(Reason::Pause));
    v.threads[1].held = true;
    v.threads[0].waits = Some(9120);
    let mut h = sheet(v, memory(), 1046.0);
    h.state_mut().tab = Tab::Threads;
    steps(&mut h, 30);
    let all = drawn(&h);
    assert!(all.contains("Held") && all.contains("Waits for 9120"));
    // The bar tells why the program hangs.
    assert!(all.contains("is held"), "{all}");
    shot(&mut h, "held");
    secondary(&mut h, "Thread 1312");
    click(&mut h, "Hold this thread");
    assert!(matches!(&sent(&mut h)[..], [Command::Hold(1312, true)]));
    steps(&mut h, 20);
    secondary(&mut h, "Thread 9120");
    click(&mut h, "Let this thread run again");
    assert!(matches!(&sent(&mut h)[..], [Command::Hold(9120, false)]));
}

#[test]
fn a_line_of_the_log_leads_to_its_place_and_moment() {
    let v = view(Status::Stopped(Reason::Step));
    let mut h = sheet(v.clone(), memory(), 1046.0);
    h.state_mut().tab = Tab::Log;
    let at_ = |offset| Spot { module: 0, offset };
    let rva = text(&image()) - image().base;
    let on = |seq, stop, offset, what| Entry { stop, thread: 7844, micros: seq * 1_250_000, ..Entry::of(seq, at_(rva + offset), what) };
    let call = What::Call { to: Spot { module: 1, offset: 0x1000 }, name: Some("KERNEL32.DLL!CreateFileW".into()), args: [HEAP + 0x40, 0x8000_0000, 0, 0, 3, 0], kinds: Default::default(), texts: Box::new([(0, "licence.dat".into())]) };
    let entries = vec![
        on(10, 1, 0x1210, call),
        on(11, 1, 0x1210, What::Return { call: 10, value: 0x1A4, kind: Default::default(), error: 0 }),
        Entry { times: 1200, at_least: true, ..on(12, 1, 0x1490, What::Logged { id: 1, text: "health = 1F4".into() }) },
        on(13, 1, 0x1490, What::Stopped(Reason::Step)),
        on(14, 2, 0x1494, What::Threw { code: 0xC000_0005, name: "Access violation".into(), detail: "reading address 0".into(), first_chance: true, address: Some(0) }),
        on(15, 2, 0x1494, What::Stopped(Reason::Step)),
    ];
    let next = View { stop: 2, ..stepped(&v) };
    let batch = Batch { entries, stops: [kept(&v), kept(&next)].into(), modules: v.modules.clone(), ..Default::default() };
    h.state_mut().dbg.state.stand_in = Some(StandIn { batch, ..StandIn::new(next, Some(memory())) });
    steps(&mut h, 40);
    shot(&mut h, "log");
    let all = drawn(&h);
    assert!(all.contains("1,200 times or more"));
    assert!(!all.contains("Returned 1A4"), "that is part of the line of the call");
    h.state_mut().actions.clear();
    click(&mut h, "health = 1F4");
    assert!(matches!(&h.state().actions[..], [Action::GotoSpot(s, Some(When::Stop(1)))] if s.offset == rva + 0x1490), "{:?}", h.state().actions);
    steps(&mut h, 20);
    h.state_mut().actions.clear();
    secondary(&mut h, "health = 1F4");
    click(&mut h, "Keep as note");
    let va = text(&image()) + 0x1490;
    assert!(matches!(&h.state().actions[..], [Action::KeepNote(at, s)] if *at == va && s == "health = 1F4"), "{:?}", h.state().actions);
    // The moment that is looked at is marked.
    h.state_mut().dbg.look_at(When::Stop(1));
    steps(&mut h, 40);
    shot(&mut h, "log-past");
    h.state_mut().dbg.look_at(When::Now);
    // When the program and its bar are gone, what it told can still be read.
    h.state_mut().dbg.state.stand_in = None;
    steps(&mut h, 60);
    assert!(!h.state().dbg.shows());
    assert!(h.query_by_label("health = 1F4").is_some());
    h.state_mut().actions.clear();
    click(&mut h, "health = 1F4");
    assert!(h.state().actions.is_empty(), "its places are gone");
}

// -------------------------------------------------------------- Pictures

#[test]
fn pictures_of_every_state() {
    let e = |first_chance| Status::Stopped(Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: "writing address 7FF61C2010A8".into(), first_chance });
    for (name, status) in [
        ("starting", Status::Starting),
        ("running", Status::Running),
        ("step", Status::Stopped(Reason::Step)),
        ("breakpoint", Status::Stopped(Reason::Breakpoint(1))),
        ("exception", e(true)),
        ("unhandled", e(false)),
        ("exited", Status::Exited(0xC000_0005)),
        ("detached", Status::Detached),
    ] {
        let mut v = view(Status::Stopped(Reason::Step));
        if name == "starting" {
            v = View { status, program: v.program, pid: 14212, ..Default::default() };
            let mut h = sheet(v, memory(), 1046.0);
            shot(&mut h, name);
            continue;
        }
        let mut h = sheet(v.clone(), memory(), 1046.0);
        v.status = status;
        v.revision += 1;
        show(&mut h, v);
        steps(&mut h, 90);
        shot(&mut h, name);
    }
    let v = view(Status::Stopped(Reason::Step));
    let mut h = sheet(v.clone(), memory(), 1046.0);
    show(&mut h, stepped(&v));
    steps(&mut h, 4);
    shot(&mut h, "step-flash");
}

#[test]
fn pictures_of_every_width() {
    for w in [420.0, 600.0, 711.0, 760.0, 900.0, 1046.0, 1400.0, 2000.0] {
        let mut h = sheet(view(Status::Stopped(Reason::Breakpoint(1))), memory(), w);
        shot(&mut h, &format!("w{w}"));
        if w < 560.0 {
            for t in [Tab::Registers, Tab::Stack, Tab::Breakpoints] {
                h.state_mut().tab = t;
                steps(&mut h, 30);
                shot(&mut h, &format!("w{w}-{}", t.label().to_lowercase()));
            }
        }
    }
    let (v, m) = small();
    for w in [420.0, 760.0, 1046.0] {
        let mut h = sheet(v.clone(), m.clone(), w);
        shot(&mut h, &format!("x86-w{w}"));
    }
}

#[test]
fn pictures_of_the_tabs() {
    let mut h = stopped();
    for t in [Tab::Threads, Tab::Modules, Tab::Memory, Tab::Log] {
        h.state_mut().tab = t;
        steps(&mut h, 30);
        shot(&mut h, &format!("tab-{}", t.label().to_lowercase()));
    }
    for g in ["Segment registers", "Vector registers"] {
        click(&mut h, g);
    }
    let p = at(&h, "rbx 21B60A40000").center();
    h.hover_at(p);
    for _ in 0..6 {
        h.event(Event::MouseWheel { unit: eframe::egui::MouseWheelUnit::Point, delta: vec2(0.0, -60.0), phase: eframe::egui::TouchPhase::Move, source: eframe::egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE });
        steps(&mut h, 5);
    }
    steps(&mut h, 30);
    shot(&mut h, "groups");
}

// ------------------------------------------------------------ In the app

fn debugging(size: [f32; 2]) -> Harness<'static, App> {
    let mut h = app(size);
    let a = h.state_mut();
    a.docs[0].image = Some(image());
    a.docs[0].name = "crackme.exe".into();
    a.debug.memory_doc = Some(a.docs[0].id);
    a.debug.state.origin = Some(Origin::Launch(Launch { program: "C:/samples/crackme.exe".into(), ..Default::default() }));
    a.debug.state.stand_in = Some(StandIn { batch: told(), ..StandIn::new(view(Status::Stopped(Reason::Breakpoint(1))), Some(memory())) });
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::ShowNext);
    steps(&mut h, 60);
    h
}

#[test]
fn addresses_lead_to_the_file_when_memory_is_not_open() {
    let mut h = debugging([1440.0, 900.0]);
    let ctx = h.ctx.clone();
    let entry = h.state().doc().unwrap().view.cursor;
    let a = h.state_mut();
    a.debug.memory_doc = None;
    // Without memory to show there is no tab to open for it.
    a.debug.state.stand_in.as_mut().unwrap().memory = None;
    a.docs[0].view.cursor = 0;
    // The file prefers another address than the one it was loaded at.
    let by = 0x7000_0000;
    let mut img = Image::clone(&image());
    img.base += by;
    img.sections.iter_mut().for_each(|s| s.va += by);
    a.docs[0].image = Some(Arc::new(img));
    a.add(hexed::core::buffer::Buffer::from_vec(vec![0; 64]));
    assert_eq!(a.active, 1);
    a.run(&ctx, Cmd::ShowNext);
    assert_eq!((h.state().active, h.state().doc().unwrap().view.cursor), (0, entry));
    // The heap is in no file, which is said rather than ignored.
    steps(&mut h, 40);
    click(&mut h, "rbx 21B60A40000");
    steps(&mut h, 10);
    assert_eq!(h.state().doc().unwrap().view.cursor, entry);
    assert!(h.query_by_label_contains("not in an open file").is_some());
}

#[test]
fn in_the_app() {
    let mut h = debugging([1440.0, 900.0]);
    let entry = image().va_to_offset(text(&image()) + 0x1490).unwrap();
    assert_eq!(h.state().doc().unwrap().view.cursor, entry);
    shot(&mut h, "app");
    // F keys work from the panel as well, where they cannot be text.
    click(&mut h, "rbx 21B60A40000");
    h.key_press(Key::F10);
    steps(&mut h, 2);
    assert!(h.state().actions.iter().any(|a| matches!(a, Action::Run(Cmd::StepOver))), "{:?}", h.state().actions);
    // Escape gives the keyboard back to the code, as that is what is read where a program stands.
    press(&mut h, Key::Escape);
    assert!(h.state().panes.focused().is_some_and(|p| p.view == Shown::Disassembly));
    press(&mut h, Key::ArrowDown);
    assert!(h.state().doc().unwrap().code() > entry);

    // The panel closes, the bar stays, and the rest comes to a stop.
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    steps(&mut h, 5);
    shot(&mut h, "app-closing");
    steps(&mut h, 40);
    assert!(h.query_by_label("rbx 21B60A40000").is_none());
    assert!(h.query_by_label("Stopped at breakpoint").is_some());
    assert!(h.try_run().is_ok());
    // One key opens it again and moves the keyboard there; from there the lists can be reached.
    h.key_press_modifiers(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::J);
    steps(&mut h, 40);
    let on = h.ctx.memory(|m| m.focused());
    assert!(on.is_some());
    press(&mut h, Key::Tab);
    assert!(h.ctx.memory(|m| m.focused()).is_some_and(|f| Some(f) != on));
    press(&mut h, Key::Escape);
    let at = h.state().doc().unwrap().code();
    press(&mut h, Key::ArrowDown);
    assert!(h.state().doc().unwrap().code() > at);
    // An ended session is put away with the same command that stops one.
    let v = View { status: Status::Exited(0), revision: 9, ..view(Status::Running) };
    h.state_mut().debug.state.stand_in = Some(StandIn::new(v, None));
    steps(&mut h, 20);
    click(&mut h, "Close the debugger");
    steps(&mut h, 40);
    assert!(h.query_by_label_contains("Exited").is_none());
    assert!(!h.state().debug.active());
}

#[test]
fn in_a_small_window() {
    let mut h = debugging([820.0, 560.0]);
    shot(&mut h, "app-small");
}

#[test]
fn breakpoints_by_key_without_a_program() {
    let mut h = app([1200.0, 700.0]);
    let img = h.state().doc().unwrap().image.clone().unwrap();
    let va = text(&img); // A whole instruction begins there, and F9 is about whole ones.
    let p = img.va_to_offset(va).unwrap();
    let d = h.state_mut().doc_mut().unwrap();
    let len = d.len();
    d.view.jump(p..p + 1, false, len, 0.0);
    h.step();
    press(&mut h, Key::F9);
    let a = h.state();
    let space = Space::of(a.doc().unwrap(), None).unwrap();
    assert_eq!(a.debug.marks(space).iter().map(|m| m.va).collect::<Vec<_>>(), [va]);
    press(&mut h, Key::F9);
    assert!(h.state().debug.breakpoints.is_empty());
    // F5 asks first; it never runs anything by itself.
    press(&mut h, Key::F5);
    settle(&mut h);
    assert!(matches!(h.state().debug.start, Some(Start::Launch(_))));
    assert!(h.state().debug.session.is_none());
    shot(&mut h, "app-launch");
    press(&mut h, Key::Escape);
    steps(&mut h, 20);
    assert!(h.state().debug.start.is_none() && h.state().debug.session.is_none());
}

/// The log is what was handed over, however often, and also while nothing else changes.
#[test]
fn what_happens_reaches_the_log() {
    let mut h = stopped();
    h.state_mut().tab = Tab::Log;
    steps(&mut h, 3);
    assert!(h.query_by_label("[licence] key has 27 characters").is_some());
    let n = h.state().dbg.told.journal.len();
    let past = |stop| Past {
        stop,
        thread: 7844,
        reason: Reason::Step,
        registers: Default::default(),
        frames: Box::new([]),
        stack: (SP, [].into()),
        modules: [].into(),
        regions: [].into(),
    };
    let entry = |seq, what| Entry::of(seq, Spot { module: 0, offset: 0x10 }, what);
    let entries = vec![entry(1000, What::Said("one more line".into())), entry(1001, What::Module { loaded: true })];
    let modules = view(Status::Running).modules;
    h.state_mut().dbg.state.stand_in.as_mut().unwrap().batch = Batch { entries, stops: [past(1), past(2)].into(), modules, ..Default::default() };
    steps(&mut h, 40);
    let d = &h.state().dbg;
    assert_eq!((d.told.journal.len(), d.past.stops.len()), (n + 2, 2));
    assert!(h.query_by_label("one more line").is_some());
    assert!(h.query_by_label_contains("Loaded crackme.exe at").is_some());
    assert!(h.state().dbg.state.stand_in.as_ref().unwrap().batch.is_empty(), "taken once");
}

/// A comparison with the program marks the file, and F8 goes through it without a second file.
#[test]
fn what_the_program_changed_is_shown() {
    let mut h = debugging([1200.0, 700.0]);
    let img = image();
    let at = |rva: u32| img.va_to_offset(img.base + rva as u64).unwrap();
    let first = (text(&img) - img.base) as u32;
    let found = Differences { theirs: vec![first + 0x10..first + 0x18, first + 0x200..first + 0x201], ..Default::default() };
    let id = h.state().docs[0].id;
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::NextDiff);
    assert!(h.state().messages().iter().any(|m| *m == "Compare two files first"), "{:?}", h.state().messages());
    h.state_mut().debug.unpack.job = Some((id, Job::spawn(|| (), move |_| found)));
    // Messages do not wait for whatever else is going on.
    let start = Instant::now();
    while h.state().debug.unpack.job.is_some() {
        assert!(start.elapsed().as_secs() < 90);
        std::thread::sleep(Duration::from_millis(3));
        h.step();
    }
    assert!(h.state().messages().iter().any(|m| *m == "2 differences. Press F8 for the next one"), "{:?}", h.state().messages());
    assert_eq!(h.state().docs[0].differs, [at(first + 0x10)..at(first + 0x18), at(first + 0x200)..at(first + 0x201)]);
    let len = h.state().docs[0].len();
    h.state_mut().docs[0].view.jump(0..1, false, len, 0.0);
    for want in [0x10, 0x200] {
        h.state_mut().run(&ctx, Cmd::NextDiff);
        steps(&mut h, 40);
        assert_eq!(h.state().docs[0].view.cursor, at(first + want));
    }
    shot(&mut h, "differences");
    h.state_mut().run(&ctx, Cmd::EndCompare);
    assert!(h.state().docs[0].differs.is_empty());
}

/// Learning is remembered with the file, starts with the program, and turns a round when the user
/// went on after a pause.
#[test]
fn learning_goes_with_the_program() {
    let mut h = debugging([1000.0, 700.0]);
    let ctx = h.ctx.clone();
    let told = |h: &mut Harness<'static, App>| std::mem::take(&mut h.state_mut().program.sent).into_iter().filter_map(|c| if let Command::Learn(l) = c { Some((l.on, l.round)) } else { None }).collect::<Vec<_>>();
    assert_eq!(told(&mut h), [], "nobody asked for it");
    h.state_mut().run(&ctx, Cmd::Learn);
    let program = PathBuf::from("C:/samples/crackme.exe");
    assert!(h.state().settings.projects[&program].learn);
    assert_eq!(told(&mut h), [(true, 0)]);
    // Another process of the same program, such as one that was attached to.
    let again = View { pid: 77, stop: 1, status: Status::Stopped(Reason::Pause), ..view(Status::Running) };
    h.state_mut().debug.learn = Default::default();
    h.state_mut().debug.state.stand_in = Some(StandIn::new(again, None));
    steps(&mut h, 5);
    assert_eq!(told(&mut h), [(true, 0)]);
    h.state_mut().run(&ctx, Cmd::DebugRun);
    assert_eq!(told(&mut h), [(true, 1)], "a round after the pause");
    assert_eq!(h.state().debug.learn.name, "After stop 1");
    h.state_mut().run(&ctx, Cmd::Learn);
    assert!(!h.state().settings.projects.contains_key(&program), "nothing is left to keep");
    assert_eq!(told(&mut h), [(false, 1)]);
}

/// It is remembered with the file and puts marks into the code, so the bar says that it is on, and what is offered
/// is to stop it.
#[test]
fn the_bar_says_that_it_learns() {
    let mut h = debugging([1440.0, 900.0]);
    assert!(h.query_by_label("Learning").is_none());
    let menu = |h: &mut Harness<'static, App>, entry: &str| {
        h.get_by_label("More").click();
        steps(h, 20);
        h.get_by_label_contains(entry);
    };
    menu(&mut h, "Learn while it runs");
    press(&mut h, Key::Escape);
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Learn);
    steps(&mut h, 20);
    h.get_by_label("Learning");
    menu(&mut h, "Stop learning");
    shot(&mut h, "learning-menu");
    press(&mut h, Key::Escape);
    steps(&mut h, 20);
    // The words of both find it.
    for word in ["stop learning", "learn while"] {
        h.state_mut().run(&ctx, Cmd::Palette);
        steps(&mut h, 10);
        typed(&mut h, word);
        steps(&mut h, 10);
        // This program has the words in its strings too.
        h.get_by_label("Stop learning");
        press(&mut h, Key::Escape);
        steps(&mut h, 10);
    }
    // It is the first to go where there is no room.
    h.set_size(vec2(620.0, 700.0));
    steps(&mut h, 20);
    shot(&mut h, "learning-narrow");
    h.set_size(vec2(1440.0, 900.0));
    steps(&mut h, 20);
    h.get_by_label("Learning").click();
    steps(&mut h, 10);
    assert!(!h.state().debug.learn.on && h.query_by_label("Learning").is_none());
}

/// How one finds an object: something points to it. Code is none, and an address that stands at a place of the
/// program is written so that it holds in the next run.
#[test]
fn what_something_points_to_opens_as_a_class() {
    const OPEN: &str = "Open what it points to as a class";
    let opened = |h: &mut S| std::mem::take(&mut h.state_mut().actions).into_iter().find_map(|a| if let Action::Classes(Go::Program { at, ty }) = a { Some((at, ty)) } else { None });
    let mut h = stopped();
    for row in [format!("rbx {HEAP:X}"), format!("Stack {:X} {:X}", SP + 8, HEAP + 0x40)] {
        secondary(&mut h, &row);
        shot(&mut h, "points-to-menu");
        h.get_by_label(OPEN).click();
        steps(&mut h, 10);
        let (at, ty) = opened(&mut h).unwrap();
        assert!(row.ends_with(at.trim_start_matches("0x")) && ty.is_empty(), "{at} {ty}");
    }
    for row in [format!("r9 {:X}", text(&image()) + 0x1480), "rax 48".into()] {
        secondary(&mut h, &row);
        assert!(h.query_by_label(OPEN).is_none(), "{row}");
        press(&mut h, Key::Escape);
        steps(&mut h, 10);
    }
}

/// Commands whose feature is not there yet still have a way to their owner, which has to be safe.
#[test]
fn every_command_and_action_is_safe_to_run() {
    // These open a window of the system, write files, use the clipboard or the network, or start something.
    let not_here = |c: Cmd| matches!(c, Cmd::Open | Cmd::Save | Cmd::SaveAs | Cmd::SaveSelection | Cmd::Paste | Cmd::ExportPatches | Cmd::Compare | Cmd::LoadSymbols | Cmd::DownloadSymbols | Cmd::DebugRestart | Cmd::ImportClasses);
    let all = || commands::all().into_iter().map(|d| d.cmd).filter(move |c| !not_here(*c));
    let actions = || {
        let spot = Spot { module: 0, offset: 0x1490 };
        let va = text(&image()) + 0x1490;
        [
            Action::GotoSpot(spot, Some(When::Stop(1))),
            Action::Look(When::Step(3)),
            Action::WhereFrom(Want::Memory(SP..SP + 8)),
            Action::Input(HEAP..HEAP + 8),
            Action::PickCall(2),
            Action::PickCall(900),
            Action::Ask("[rcx]".into()),
            Action::Keep("rax".into()),
            Action::Stop { places: vec![(Place::Address(va), Trigger::Execute), (Place::Anywhere, Trigger::Throw(0))], then: Then::Log },
            Action::SetProto(va, "int f(char *s)".into()),
            Action::SetProto(va, "(((".into()),
            Action::SetSlot { function: va, at: -8, name: "n".into(), ty: "int".into() },
            Action::SetHolds { function: va, register: 3, at: vec![(0..0x40, "Player".into())] },
            Action::KeepNote(va, "a note".into()),
            Action::Probe(Probe::CompareModule),
            Action::Narrow(Keep::Same),
            Action::Definition(Of::Type("Player".into())),
            Action::Definition(Of::Field { ty: "Player".into(), path: "health".into(), at: u64::MAX }),
            Action::Definition(Of::Bytes(u64::MAX)),
            Action::Definition(Of::Insn(va)),
            Action::Definition(Of::Variable { name: "i".into(), at: va }),
            Action::Line { file: "C:/samples/main.cpp".into(), line: 42 },
            Action::Base(Some(u64::MAX)),
            Action::Base(Some(0x40)),
            Action::Trail(Hop::Into(0x3C)),
            Action::Trail(Hop::Into(u64::MAX)),
            Action::Trail(Hop::Back),
            Action::Trail(Hop::Forward),
            Action::Trail(Hop::Next),
            Action::Trail(Hop::Previous),
            Action::Trail(Hop::Step(900)),
            Action::Trail(Hop::CopyExpression),
            Action::Trail(Hop::CopyC),
            Action::Trail(Hop::Keep),
            Action::Class(Act::Append { doc: None, text: "struct Boss {\n    int health;\n};".into() }),
            Action::Class(Act::Append { doc: Some(u64::MAX), text: "struct Boss { int health; };".into() }),
            Action::Class(Act::Append { doc: None, text: "struct {".into() }),
            Action::Class(Act::Open { at: "rcx".into(), ty: "Nobody".into() }),
            Action::Class(Act::Open { at: "(((".into(), ty: String::new() }),
            Action::Class(Act::Object { n: 7, was: Object::default(), now: None }),
            Action::Class(Act::Change { class: "Nobody".into(), ops: vec![Op::Resize(8)], expect: Expect::default(), say: "" }),
            Action::Class(Act::Create { name: "Class_1".into(), size: 0x40, to: For::Pointer { class: "Nobody".into(), at: At::default() }, then: vec![] }),
            Action::Class(Act::RenameClass { old: "Nobody".into(), new: "Somebody".into() }),
            Action::Class(Act::RemoveClass("Nobody".into())),
            Action::Class(Act::Duplicate("Nobody".into())),
            Action::Class(Act::Undo),
            Action::Class(Act::Redo),
            Action::Classes(Go::Program { at: "rcx".into(), ty: "Nobody".into() }),
            Action::Classes(Go::Here(0, String::new())),
            Action::Classes(Go::Here(u64::MAX, "Nobody".into())),
            Action::Classes(Go::Of("Boss".into())),
            Action::Classes(Go::Of("Nobody".into())),
        ]
    };
    let mut nothing = app([1000.0, 700.0]);
    nothing.state_mut().docs.clear();
    for (what, mut h) in [("nothing open", nothing), ("a file", app([1000.0, 700.0])), ("a program", debugging([1000.0, 700.0]))] {
        let ctx = h.ctx.clone();
        for c in all() {
            eprintln!("{what}: {c:?}");
            h.state_mut().run(&ctx, c);
            steps(&mut h, 2);
            press(&mut h, Key::Escape);
        }
        for a in actions() {
            h.state_mut().act(&ctx, a);
            steps(&mut h, 2);
            press(&mut h, Key::Escape);
        }
    }
}

/// What an engine hands over with a stop.
fn kept(v: &View) -> Past {
    let mut stack = vec![0; Past::STACK];
    let sp = v.sp().unwrap();
    let n = memory().read(sp, &mut stack);
    stack.truncate(n);
    Past { stop: v.stop, thread: v.thread, reason: Reason::Step, registers: v.registers.clone().into(), frames: v.frames.clone().into(), stack: (sp, stack.into()), modules: v.modules.clone(), regions: v.regions.clone() }
}

/// They come faster than frames are drawn, so many arrive at once.
#[test]
fn five_hundred_stops_can_be_looked_back_at() {
    let mut h = stopped();
    let first = view(Status::Stopped(Reason::Step));
    let stops: Vec<View> = (1..=620u64)
        .map(|n| {
            let mut v = View { stop: n, revision: n + 1, ..first.clone() };
            v.registers.iter_mut().find(|r| r.name == "rdx").unwrap().value = n as u128;
            v
        })
        .collect();
    let batch = Batch { stops: stops.iter().map(kept).collect(), modules: first.modules.clone(), ..Default::default() };
    h.state_mut().dbg.state.stand_in = Some(StandIn { batch, ..StandIn::new(stops[619].clone(), Some(memory())) });
    steps(&mut h, 30);
    let d = &mut h.state_mut().dbg;
    assert_eq!((d.past.stops.len(), d.past.stops[0].stop), (500, 121));
    for n in (121..620).rev() {
        let before = d.past.beside(d.told.moment.as_ref().unwrap(), false).unwrap();
        assert!(d.look_at(before));
        let m = d.told.moment.as_ref().unwrap();
        let rdx = m.view.registers.iter().find(|r| r.name == "rdx").unwrap().value;
        assert_eq!((m.when, m.back as u64, rdx), (When::Stop(n), 620 - n, n as u128));
    }
    assert_eq!(d.past.beside(d.told.moment.as_ref().unwrap(), false), None);
    assert!(!d.look_at(When::Stop(5)), "that one is gone");
    assert!(d.look_at(When::Stop(617)));
    steps(&mut h, 40);

    // Nothing can be changed there, and the heap, which was not kept, explains nothing.
    assert!(h.query_by_label("3 stops back").is_some());
    shot(&mut h, "past");
    let row = at(&h, "rcx 21B60A40040");
    double(&mut h, row.left_center() + vec2(60.0, 0.0));
    typed(&mut h, "1");
    press(&mut h, Key::Enter);
    assert!(sent(&mut h).is_empty());
    h.state_mut().actions.clear();
    click(&mut h, "Back to now");
    assert!(matches!(h.state().actions[..], [Action::Look(When::Now)]));

    // The next stop leads back by itself.
    let mut v = stops[619].clone();
    (v.stop, v.revision) = (700, 700);
    show(&mut h, v);
    let d = &h.state().dbg;
    assert_eq!((d.past.when, d.told.moment.as_ref().map(|m| (m.when, m.view.stop))), (When::Now, Some((When::Now, 700))));
}

/// Two remarks, of which the first fits long before the second does.
#[test]
fn a_narrow_bar_keeps_the_remarks_that_fit() {
    let mut v = view(Status::Stopped(Reason::Pause));
    v.threads[0].waits = Some(v.threads[2].id);
    v.threads[1].held = true;
    v.threads[1].name = "the thread that writes everything down".into();
    let mut seen = vec![];
    for w in [400.0, 711.0, 900.0, 1046.0, 1600.0] {
        let mut h = sheet(v.clone(), memory(), w);
        // Who listens instead of looking is told everything in any case.
        assert!(h.query_by_label_contains("everything down is held").is_some());
        let shown = drawn(&h);
        seen.push((shown.contains(" waits for "), shown.contains(" is held")));
        shot(&mut h, &format!("bar-remarks-{w}"));
    }
    assert!(seen.contains(&(true, false)) && seen.last() == Some(&(true, true)), "{seen:?}");
}

#[test]
fn another_thread_does_not_change_the_story() {
    let (v, m) = crash(0);
    let mut h = sheet(v.clone(), m, 1600.0);
    let told = |h: &S| h.query_by_label_contains("Reads address 8: rax is 0").is_some();
    assert!(told(&h));
    let mut other = v.clone();
    other.revision += 1;
    other.thread = 9120;
    other.registers.iter_mut().find(|r| r.name == "rax").unwrap().value = 0x77;
    let inside = 0x7FFB_1C3A_D8A4;
    other.registers.iter_mut().find(|r| r.name == "rip").unwrap().value = inside;
    other.frames.insert(0, Frame { ip: inside as u64, sp: SP - 0x40, ret: text(&image()) + 0x1490, ..Default::default() });
    show(&mut h, other);
    // Something is named meanwhile.
    h.state_mut().doc.revision += 1;
    steps(&mut h, 3);
    assert!(told(&h) && h.query_by_label("Run back to your code").is_none(), "{}", drawn(&h));
    assert!(h.state().dbg.look().story.is_some_and(|s| s.blame.is_none() && s.ask.is_none()), "its registers are not shown now");
    show(&mut h, View { revision: v.revision + 2, ..v });
    steps(&mut h, 3);
    assert!(told(&h) && h.state().dbg.look().story.is_some_and(|s| s.blame == Some(0) && s.ask.is_some()));
}

/// What a kept value was at a stop, whatever happens before the next one.
#[test]
fn running_values_belong_to_no_stop() {
    let mut h = stopped();
    h.set_size(vec2(1046.0, 420.0));
    h.state_mut().doc.project.kept = vec!["[5000] as health".into()];
    h.state_mut().doc.revision += 1;
    let m = Arc::new(Moving(500.into()));
    let first = View { stop: 2, revision: 2, ..view(Status::Stopped(Reason::Step)) };
    let running = View { status: Status::Running, revision: 3, ..first.clone() };
    let next = View { stop: 3, revision: 4, ..first.clone() };
    let stand = |v: &View, stops: Vec<Past>| Some(StandIn { batch: Batch { stops: stops.into(), modules: v.modules.clone(), ..Default::default() }, ..StandIn::new(v.clone(), Some(m.clone())) });
    h.state_mut().dbg.state.stand_in = stand(&first, vec![kept(&first)]);
    steps(&mut h, 10);
    assert!(h.query_by_label("health 1F4").is_some());
    h.state_mut().dbg.state.stand_in = stand(&running, vec![]);
    steps(&mut h, 20);
    m.0.store(450, std::sync::atomic::Ordering::Relaxed);
    h.state_mut().doc.revision += 1;
    steps(&mut h, 5);
    h.state_mut().dbg.state.stand_in = stand(&next, vec![kept(&next)]);
    steps(&mut h, 10);
    assert!(h.query_by_label("health 1C2").is_some());
    assert!(h.state_mut().dbg.look_at(When::Stop(2)));
    steps(&mut h, 10);
    assert!(h.query_by_label("health 1F4").is_some(), "{}", drawn(&h));
}

/// The colour of a text on screen.
fn color_of(h: &S, text: &str) -> eframe::egui::Color32 {
    let found = h.output().shapes.iter().find_map(|s| match &s.shape {
        eframe::egui::Shape::Text(t) if t.galley.text() == text => Some(t.override_text_color.unwrap_or_else(|| t.galley.job.sections[0].format.color)),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("{text} is not there"))
}

#[test]
fn another_call_changes_no_kept_value() {
    let mut v = view(Status::Stopped(Reason::Breakpoint(1)));
    v.frames[1].regs[3] = 0x1234;
    v.frames[1].sure = 1 << 3;
    let mut h = sheet(v.clone(), memory(), 1046.0);
    h.set_size(vec2(1046.0, 420.0));
    h.state_mut().doc.project.kept = vec!["rbx as mine".into(), "[5000] as other".into()];
    h.state_mut().doc.revision += 1;
    steps(&mut h, 40);
    let next = View { stop: 2, revision: 2, ..v.clone() };
    h.state_mut().dbg.state.stand_in = Some(StandIn { batch: Batch { stops: [kept(&v), kept(&next)].into(), modules: v.modules.clone(), ..Default::default() }, ..StandIn::new(next, Some(memory())) });
    steps(&mut h, 60);
    let was = color_of(&h, "mine");
    click(&mut h, "Call 1 check_licence+38");
    steps(&mut h, 40);
    assert!(h.query_by_label("mine 1234").is_some(), "{}", drawn(&h));
    assert_eq!(color_of(&h, "mine"), was);
}

/// The track lies along the lower edge, where the buttons reach too.
#[test]
fn buttons_win_over_the_track() {
    let v = view(Status::Stopped(Reason::Recorded(Ended::Asked)));
    let t = text(&image());
    let steps_of = (0..9300).map(|i| StepOf { ip: t + 0x1480 + i % 32, ..Default::default() }).collect();
    let r = Arc::new(Recording::of(Arch::X64, v.modules.clone(), 7844, steps_of, Ended::Asked));
    let mut h = sheet(v.clone(), memory(), 1046.0);
    h.state_mut().dbg.state.stand_in = Some(StandIn { recording: Some(r), ..StandIn::new(View { revision: v.revision + 1, ..v }, Some(memory())) });
    steps(&mut h, 3);
    let d = &mut h.state_mut().dbg;
    let m = d.told.moment.clone().unwrap();
    d.told.moment = Some(Moment { when: When::Step(5000), known: Some(vec![]), ..m });
    d.past.when = When::Step(5000);
    steps(&mut h, 30);
    for name in ["Step over", "Look back"] {
        let b = at(&h, name);
        let p = Pos2::new(b.center().x, b.bottom() - 1.0);
        assert!(at(&h, "Step of the recording").contains(p), "or this proves nothing");
        h.state_mut().actions.clear();
        h.hover_at(p);
        h.step();
        button(&mut h, p, PointerButton::Primary);
        assert!(matches!(&h.state().actions[..], [Action::Run(_)]), "{name}: {:?}", h.state().actions);
    }
}

/// The instruction of a C++ exception is never in the module that threw it.
#[test]
fn exceptions_of_one_module() {
    let mut h = stopped();
    h.state_mut().tab = Tab::Breakpoints;
    steps(&mut h, 3);
    click(&mut h, "Add a breakpoint");
    h.state_mut().actions.clear();
    click(&mut h, "Stop at exceptions in crackme.exe");
    match &sent(&mut h)[..] {
        [Command::AddBreakpoint(b)] => assert_eq!((b.trigger, &*b.condition), (Trigger::Throw(0), "module(caller) == \"crackme.exe\"")),
        c => panic!("{c:?}"),
    }
}

/// Every letter used to search all lines before the next frame.
#[test]
fn a_long_log_can_be_filtered_while_typing() {
    let v = view(Status::Stopped(Reason::Pause));
    let mut h = sheet(v.clone(), memory(), 1046.0);
    let entries = (0..100_000).map(|i| Entry::of(i, Spot::bare(0), What::Said(if i == 7 { "the first door".into() } else { format!("line {i} of many") }))).collect();
    h.state_mut().dbg.state.stand_in.as_mut().unwrap().batch = Batch { entries, modules: v.modules.clone(), ..Default::default() };
    h.state_mut().tab = Tab::Log;
    steps(&mut h, 30);
    let filter = eframe::egui::Id::unique(("debug-filter", "log"));
    h.ctx.memory_mut(|m| m.request_focus(filter));
    h.step();
    for c in ["d", "o", "o", "r"] {
        h.event(Event::Text(c.into()));
        h.step();
    }
    // It is among the oldest, so it takes a few frames, and hexed keeps asking for them.
    let frames = (0..5000).take_while(|_| !drawn(&h).contains("the first door") && { h.step(); true }).count();
    assert!(frames > 0 && frames < 5000, "{frames}");
    assert!(!drawn(&h).contains("No line has this in it"));
}
