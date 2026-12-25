//! Draper: what glows, for how long, and that only errors are cold. Pictures go to `shots/draper/`.
mod window;
use eframe::egui::Color32;
use hexed::{
    dbg::{Armed, Breakpoint, Frame as Call, Group, Launch, Memory, Place as At, Reason, Region, RegionKind, Register, Status, Thread, Trigger, View as Program},
    re::image::Arch,
    ui::{
        debug::{Origin as From, StandIn},
        moments::{self, Moment},
        theme::{Role, contrast, rgb, role},
        themes::skin::{self, Own},
    },
};
use image::RgbaImage;
use window::*;

fn draper(size: [f32; 2], with_file: bool) -> H {
    let mut h = blank(size);
    h.state_mut().settings.theme = "draper".into();
    if with_file {
        h.state_mut().add(own());
    }
    settle(&mut h, 40);
    h
}

fn picture(h: &mut H) -> RgbaImage {
    h.render().expect("render")
}

fn keep(i: &RgbaImage, name: &str) {
    std::fs::create_dir_all("shots/draper").unwrap();
    i.save(format!("shots/draper/{name}.png")).unwrap();
}

/// Pictures through time, a part of each, side by side from the upper left.
fn series(h: &mut H, name: &str, part: Rect, across: u32, times: &[f32]) {
    let ppp = h.ctx.pixels_per_point();
    let (w, high) = ((part.width() * ppp) as u32, (part.height() * ppp) as u32);
    let rows = (times.len() as u32).div_ceil(across);
    let mut all = RgbaImage::from_pixel(across * (w + 6), rows * (high + 6), image::Rgba([70, 70, 90, 255]));
    let mut at = 0.0;
    for (i, t) in times.iter().enumerate() {
        while at < t - 0.004 {
            h.step();
            at += 1.0 / 60.0;
        }
        let i = i as u32;
        let one = picture(h);
        let one = image::imageops::crop_imm(&one, (part.left() * ppp) as u32, (part.top() * ppp) as u32, w, high).to_image();
        image::imageops::replace(&mut all, &one, (i % across * (w + 6)) as i64, (i / across * (high + 6)) as i64);
    }
    keep(&all, name);
}

struct Bytes(Vec<(u64, Vec<u8>)>);
impl Memory for Bytes {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let Some((at, data)) = self.0.iter().find(|(at, d)| (*at..at + d.len() as u64).contains(&va)) else { return 0 };
        let d = &data[(va - at) as usize..];
        let n = d.len().min(out.len());
        out[..n].copy_from_slice(&d[..n]);
        n
    }
}

const STACK: u64 = 0xC4_7F2F_0000;

fn program(img: &Image, status: Status, stop: u64) -> Program {
    let t = img.sections.iter().find(|s| s.exec).unwrap().va;
    let names = ["rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "rsp", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "rip"];
    let ip = t + 0x1490 + 4 * (stop - 1);
    let registers = names.iter().enumerate().map(|(i, n)| {
        let value = match *n {
            "rip" => ip,
            "rsp" => STACK + 0x800,
            "rax" => 0x48 * stop,
            "rdi" => 7 + stop,
            _ => 0x21B_60A4_0000 + (i as u64) * 0x40,
        };
        Register { name: n, group: Group::General, value: value as u128, size: 8, changed: matches!(*n, "rip" | "rax") || *n == "rdi" && stop > 1 }
    });
    let armed = |id, at: u64, enabled, condition: &str| Armed { id, spec: Breakpoint { trigger: Trigger::Execute, condition: condition.into(), enabled, ..Breakpoint::at(At::Address(at)) }, address: Some(at), hits: 3, error: String::new() };
    Program {
        revision: stop,
        stop,
        status,
        pid: 14212,
        arch: Arch::X64,
        program: "C:/samples/crackme.exe".into(),
        threads: vec![Thread { id: 7844, name: "Main thread".into(), ip, teb: 0xC4_7F10_0000, suspended: false, held: false, waits: None }],
        thread: 7844,
        registers: registers.collect(),
        frames: vec![Call { ip, sp: STACK + 0x800, ret: t + 0x1238, ..Default::default() }, Call { ip: t + 0x1238, sp: STACK + 0x840, ret: 0, ..Default::default() }],
        regions: vec![Region { range: t..t + 0x8000, kind: RegionKind::Image, read: true, write: false, exec: true, guard: false }, Region { range: STACK..STACK + 0x1000, kind: RegionKind::Stack, read: true, write: true, exec: false, guard: false }].into(),
        breakpoints: vec![armed(1, t + 0x1490, true, ""), armed(2, t + 0x14A0, false, ""), armed(3, t + 0x14B0, true, "rcx == 5")],
        ..Default::default()
    }
}

fn be(h: &mut H, status: Status, stop: u64) {
    let img = doc(h).image.clone().unwrap();
    let mut stack = vec![0u8; 0x1000];
    (0..0x1000).step_by(16).for_each(|i| stack[i] = (i / 16) as u8);
    let memory = Arc::new(Bytes(vec![(STACK, stack), (img.sections.iter().find(|s| s.exec).unwrap().va, vec![0x90; 0x8000])]));
    let revision = h.state().debug.state.stand_in.as_ref().map_or(0, |s| s.view.revision) + 1;
    h.state_mut().debug.state.stand_in = Some(StandIn::new(Program { revision, ..program(&img, status, stop) }, Some(memory)));
    h.step();
}

/// The app at a stop of a made-up program.
fn stopped(size: [f32; 2]) -> H {
    let mut h = draper(size, true);
    let a = h.state_mut();
    a.debug.memory_doc = Some(a.docs[0].id);
    a.debug.state.origin = Some(From::Launch(Launch { program: "C:/samples/crackme.exe".into(), ..Default::default() }));
    be(&mut h, Status::Stopped(Reason::Breakpoint(1)), 1);
    let (at, len) = (doc(&h).next.expect("where it stopped"), doc(&h).len());
    doc_mut(&mut h).view.jump(at..at + 1, false, len, 0.0);
    steps(&mut h, 90);
    h
}

/// The colours of a part of the window.
fn part(i: &RgbaImage, h: &H, r: Rect) -> Vec<Color32> {
    let ppp = h.ctx.pixels_per_point();
    let (w, high) = ((r.width() * ppp) as u32, (r.height() * ppp) as u32);
    let at = image::imageops::crop_imm(i, (r.left() * ppp) as u32, (r.top() * ppp) as u32, w, high);
    at.to_image().pixels().map(|p| Color32::from_rgb(p[0], p[1], p[2])).collect()
}

fn light(of: &[Color32]) -> f32 {
    of.iter().map(|c| c.r() as f32 + c.g() as f32 + c.b() as f32).sum::<f32>() / of.len() as f32
}

fn cold(of: &[Color32]) -> usize {
    of.iter().filter(|c| c.b() as i32 > c.r() as i32 + 16).count()
}

/// The line under the title bar, far from the tab.
const LINE: Rect = Rect { min: pos2(1100.0, 40.0), max: pos2(1200.0, 42.0) };

fn crash() -> Status {
    Status::Stopped(Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: "reading address 8".into(), first_chance: true })
}

#[test]
fn a_byte_that_was_left_cools_and_can_be_read_while_it_is_hot() {
    let mut h = draper([1280.0, 800.0], true);
    let len = doc(&h).len();
    doc_mut(&mut h).view.jump(0x20..0x21, false, len, 0.0);
    steps(&mut h, 180);
    let before = picture(&mut h);
    h.key_press(Key::ArrowDown);
    h.step();
    let mut glows = vec![];
    let mut cell = None;
    for i in 0..181 {
        if i % 30 == 0 {
            let now = picture(&mut h);
            // Where the caret was: the one part of the bytes that is darker now, but not as dark as others.
            let r = *cell.get_or_insert_with(|| {
                let row = |y: f32| Rect::from_min_size(pos2(440.0, y), vec2(24.0, 23.0));
                (0..300).map(|y| row(90.0 + y as f32)).max_by(|a, b| light(&part(&before, &h, *a)).total_cmp(&light(&part(&before, &h, *b)))).unwrap()
            });
            // Between the top of the cell and the digits.
            let behind = part(&now, &h, Rect::from_min_size(r.min + vec2(2.0, 2.0), vec2(20.0, 2.0)));
            for c in behind {
                assert!(contrast(role(Role::ASCII), c) > 4.5 && contrast(role(Role::ZERO), c) > 2.9, "{c:?} after {i} frames");
            }
            glows.push(light(&part(&now, &h, r)));
        }
        h.step();
    }
    assert!(glows[0] > glows[1] + 5.0 && glows.windows(2).all(|w| w[1] <= w[0] + 0.5), "{glows:?}");
    let last = glows.len() - 1;
    assert!((glows[last] - glows[last - 1]).abs() < 0.5, "it still glows after two seconds and a half: {glows:?}");
}

#[test]
fn the_wire_is_hot_while_a_program_runs_and_only_errors_are_cold() {
    let mut h = stopped([1280.0, 800.0]);
    let i = picture(&mut h);
    let (all, idle) = (h.ctx.content_rect(), light(&part(&i, &h, LINE)));
    assert_eq!(cold(&part(&i, &h, all)), 0, "stopped");
    be(&mut h, Status::Running, 1);
    steps(&mut h, 90);
    let i = picture(&mut h);
    let hot = light(&part(&i, &h, LINE));
    assert!(hot > idle + 60.0, "running {hot}, before {idle}");
    assert_eq!(cold(&part(&i, &h, all)), 0, "running");
    be(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2);
    steps(&mut h, 10);
    let i = picture(&mut h);
    let cools = light(&part(&i, &h, LINE));
    assert!(cools < hot && cools > idle, "{idle} < {cools} < {hot}");
    steps(&mut h, 120);
    let i = picture(&mut h);
    assert!(light(&part(&i, &h, LINE)) < idle + 3.0, "it went out");
    assert_eq!(cold(&part(&i, &h, all)), 0, "stopped again");
    be(&mut h, crash(), 3);
    steps(&mut h, 120);
    let i = picture(&mut h);
    let tab = part(&i, &h, Rect::from_min_max(pos2(90.0, 40.0), pos2(150.0, 42.0)));
    assert!(cold(&tab) > tab.len() / 2, "the wire is cold after a crash");
}

#[test]
fn the_hexagon_keeps_away_from_what_is_written() {
    // Weaker, it is no logo any more and goes round everything.
    for (size, reduced, strength) in [([1920.0, 1080.0], false, 1.0), ([1280.0, 800.0], true, 1.0), ([640.0, 420.0], false, 1.0), ([1280.0, 800.0], false, 0.3)] {
        let mut h = draper(size, false);
        h.state_mut().settings.reduce_motion = reduced;
        skin::change(&mut h.state_mut().settings, Own { base: "draper".into(), strength: Some(strength), ..Default::default() });
        steps(&mut h, 60);
        let i = picture(&mut h);
        let hint = h.get_by_label_contains("or drop a file anywhere").rect();
        // Round the text, where nothing is written.
        for r in [hint.with_max_y(hint.top() + 1.0).translate(vec2(0.0, -3.0)), hint.with_min_y(hint.bottom() - 1.0).translate(vec2(0.0, 3.0)), Rect::from_min_size(hint.left_top() - vec2(8.0, 0.0), vec2(6.0, hint.height())), Rect::from_min_size(hint.right_top() + vec2(2.0, 0.0), vec2(6.0, hint.height()))] {
            for c in part(&i, &h, r) {
                assert!(contrast(role(Role::DIM), c) > 4.5, "{size:?} {c:?}");
            }
        }
        let at = if strength == 1.0 { hint.center() - vec2(0.0, 190.0) } else { pos2(size[0] / 2.0 + 25.0, 21.0 + 0.14 * size[1]) };
        assert!(light(&part(&i, &h, Rect::from_center_size(at, vec2(300.0, 160.0)))) > 30.0 * strength, "{size:?} {strength}: the hexagon is there");
        if strength < 1.0 {
            keep(&i, "start-weak");
        }
    }
}

/// To be looked at: `cargo test --test ui_theme_draper look -- --ignored`
#[test]
#[ignore = "draws many pictures"]
fn look_at_the_start() {
    for size in [[1920.0, 1080.0], [1280.0, 800.0], [640.0, 420.0]] {
        let mut h = draper(size, false);
        steps(&mut h, 60);
        keep(&picture(&mut h), &format!("start-{}", size[0]));
    }
    let mut h = blank([1280.0, 800.0]);
    h.state_mut().settings.theme = "draper".into();
    h.state_mut().settings.recent = ["C:/samples/crackme.exe", "C:/samples/plugin.dll", "D:/dumps/firmware-2.4.bin", "C:/Users/Public/licence.dat"].map(Into::into).into();
    h.step();
    series(&mut h, "start-lights", Rect::from_min_size(pos2(420.0, 60.0), vec2(480.0, 340.0)), 4, &[0.0, 0.07, 0.13, 0.2, 0.3, 0.45, 0.7, 1.2]);
    keep(&picture(&mut h), "start-recent");
    h.event(Event::PointerMoved(pos2(900.0, 500.0)));
    h.step();
    series(&mut h, "start-breathes", Rect::from_min_size(pos2(420.0, 60.0), vec2(480.0, 340.0)), 4, &[0.0, 0.3, 0.8, 1.4, 1.8, 2.0, 2.3, 2.7, 3.2, 4.0, 5.0, 6.0]);
    h.state_mut().settings.reduce_motion = true;
    steps(&mut h, 4);
    keep(&picture(&mut h), "start-still");
}

#[test]
#[ignore = "draws many pictures"]
fn look_at_the_work() {
    for size in [[1920.0, 1080.0], [1280.0, 800.0]] {
        let mut h = draper(size, true);
        let d = h.state_mut().doc_mut().unwrap();
        let entry = d.image.as_ref().unwrap().resolve("entry").unwrap();
        let len = d.len();
        d.view.jump(entry..entry + 1, false, len, 0.0);
        d.view.anchor = Some(entry + 5);
        d.view.cursor = entry + 44;
        d.bookmarks.push(hexed::ui::doc::Bookmark { start: entry + 80, end: entry + 100, name: "check licence".into() });
        d.write(entry + 110, &[0x90; 6], false, 0.0);
        d.differs = vec![entry + 130..entry + 139];
        d.next = Some(entry + 160);
        steps(&mut h, 180);
        let n = size[0];
        keep(&picture(&mut h), &format!("bytes-{n}"));
        let ctx = h.ctx.clone();
        for (name, cmd) in [("palette", Cmd::Palette), ("preferences", Cmd::Preferences), ("themes", Cmd::Theme)] {
            h.state_mut().run(&ctx, cmd);
            steps(&mut h, 90);
            keep(&picture(&mut h), &format!("{name}-{n}"));
            h.key_press(Key::Escape);
            steps(&mut h, 30);
        }
        bring(&mut h, Panel::Search);
        steps(&mut h, 90);
        keep(&picture(&mut h), &format!("search-{n}"));
        let mut h = stopped(size);
        keep(&picture(&mut h), &format!("stopped-{n}"));
        be(&mut h, Status::Running, 1);
        steps(&mut h, 90);
        keep(&picture(&mut h), &format!("running-{n}"));
        be(&mut h, crash(), 2);
        steps(&mut h, 90);
        keep(&picture(&mut h), &format!("crashed-{n}"));
    }
}

#[test]
#[ignore = "draws many pictures"]
fn look_at_mixtures() {
    for (name, theme, scene, accent) in [("hexed", "hexed", Some("draper"), None), ("horizon", "horizon", Some("draper"), None), ("filings", "filings", Some("draper"), None), ("blue", "draper", None, Some(0x3A7BFF)), ("green", "draper", None, Some(0x37D67A))] {
        let mut h = blank([1280.0, 800.0]);
        let mix = Own { base: theme.into(), background: scene.map(Into::into), accent: accent.map(rgb), ..Default::default() };
        skin::change(&mut h.state_mut().settings, mix);
        settle(&mut h, 60);
        keep(&picture(&mut h), &format!("mix-{name}"));
        h.state_mut().add(own());
        steps(&mut h, 60);
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::Palette);
        steps(&mut h, 60);
        keep(&picture(&mut h), &format!("mix-{name}-palette"));
    }
}

const EARLY: [f32; 8] = [0.0, 0.05, 0.1, 0.2, 0.35, 0.6, 0.9, 1.3];

#[test]
#[ignore = "draws many pictures"]
fn look_at_the_moments() {
    let whole = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
    let mut h = draper([1280.0, 800.0], true);
    let ctx = h.ctx.clone();
    moments::tell(&ctx, Moment::Open(1.0));
    h.step();
    series(&mut h, "m-open", Rect::from_min_max(pos2(700.0, 0.0), pos2(960.0, 800.0)), 8, &EARLY);
    let grid = Rect::from_min_size(pos2(340.0, 90.0), vec2(400.0, 260.0));
    // Walking: the bytes that were left cool.
    let len = doc(&h).len();
    doc_mut(&mut h).view.jump(0x40..0x41, false, len, 0.0);
    steps(&mut h, 180);
    for _ in 0..14 {
        h.key_press(Key::ArrowRight);
        steps(&mut h, 2);
    }
    h.key_press(Key::ArrowDown);
    series(&mut h, "m-caret", grid, 4, &EARLY);
    // Typing, then saving, which is only told here: this program is not to be written to.
    typed(&mut h, "9090909090");
    h.step();
    series(&mut h, "m-edit", grid, 4, &EARLY[..4]);
    steps(&mut h, 60);
    moments::tell(&ctx, Moment::Save);
    h.step();
    series(&mut h, "m-save", Rect::from_min_max(pos2(50.0, 0.0), pos2(740.0, 350.0)), 2, &[0.0, 0.03, 0.07, 0.12, 0.17, 0.22, 0.27, 0.4]);
    // A jump.
    steps(&mut h, 120);
    let now = ctx.input(|i| i.time);
    doc_mut(&mut h).view.jump(0x1400..0x1408, true, len, now);
    h.step();
    series(&mut h, "m-jump", Rect::from_min_max(pos2(340.0, 0.0), pos2(960.0, 800.0)), 4, &EARLY);

    let mut h = stopped([1280.0, 800.0]);
    keep(&picture(&mut h), "m-0");
    let ctx = h.ctx.clone();
    moments::tell(&ctx, Moment::Break);
    h.step();
    series(&mut h, "m-break", Rect::from_min_size(pos2(345.0, 215.0), vec2(200.0, 100.0)), 8, &EARLY);
    be(&mut h, Status::Running, 1);
    series(&mut h, "m-run", whole, 3, &[0.0, 0.1, 0.25, 0.5, 0.9, 1.4]);
    be(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2);
    series(&mut h, "m-stop", whole, 3, &[0.0, 0.1, 0.25, 0.5, 0.9, 1.4]);
    be(&mut h, Status::Stopped(Reason::Step), 3);
    series(&mut h, "m-step", whole, 3, &[0.0, 0.2, 0.6]);
    be(&mut h, crash(), 4);
    series(&mut h, "m-crash", whole, 3, &[0.0, 0.08, 0.18, 0.3, 0.5, 1.4]);
}
