//! hexed, the theme everything began with: the field of digits, what it does when something happens, and
//! that it stays out of the way. Pictures go to `shots/hexed/`; those of a moment show it through time.
mod window;

use hexed::{
    dbg::{Breakpoint, Frame as Call, Group, Module, Place as Spot, Reason, Register, Status, Thread, View as Seen},
    ui::{
        debug::StandIn,
        moments,
        stage::{self, Frame, Place, Scene},
        themes::{self, World},
    },
};
use image::{RgbaImage, imageops};
use window::*;

/// A window of the size in points, large ones with as many pixels.
fn sized(size: [f32; 2]) -> H {
    begun(size, 400)
}

/// The same after at most this many frames.
fn begun(size: [f32; 2], frames: u64) -> H {
    let ppp = if size[0] > 1500.0 { 1.0 } else { 1.5 };
    Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(ppp).with_step_dt(1.0 / 60.0).with_max_steps(frames).allow_missing_glyphs().wgpu().build_eframe(|cc| {
        let mut app = App::new(cc);
        app.settings.theme = "hexed".into();
        app
    })
}

fn save(i: &RgbaImage, name: &str) {
    std::fs::create_dir_all("shots/hexed").unwrap();
    i.save(format!("shots/hexed/{name}.png")).unwrap();
}

/// Pictures of `r`, one every `apart` frames, side by side from the upper left on.
fn series(h: &mut H, name: &str, r: Rect, n: u32, apart: usize) -> Vec<RgbaImage> {
    let ppp = h.ctx.pixels_per_point();
    let all: Vec<_> = (0..n)
        .map(|i| {
            if i > 0 {
                steps(h, apart);
            }
            let whole = h.render().unwrap();
            let [x, y, w, h] = [r.left(), r.top(), r.width(), r.height()].map(|v| (v * ppp) as u32);
            imageops::crop_imm(&whole, x, y, w, h).to_image()
        })
        .collect();
    let (w, high, across) = (all[0].width() + 4, all[0].height() + 4, if r.width() > r.height() * 2.5 { 2 } else { 4 });
    let mut sheet = RgbaImage::from_pixel(w * across, high * n.div_ceil(across), image::Rgba([90, 90, 90, 255]));
    for (i, p) in (0..).zip(&all) {
        imageops::replace(&mut sheet, p, (i % across * w) as i64, (i / across * high) as i64);
    }
    // Small enough to be looked at as a whole.
    let less = (2400.0 / sheet.width() as f32).min(1.0);
    let small = imageops::resize(&sheet, (sheet.width() as f32 * less) as u32, (sheet.height() as f32 * less) as u32, imageops::FilterType::Triangle);
    save(&small, name);
    all
}

fn command(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    h.step();
}

/// The file with a program made from it, which stands at `entry + at`.
fn program(h: &H, status: Status, stop: u64, at: u64) -> Seen {
    let i = doc(h).image.clone().unwrap();
    let ip = i.entry.unwrap() + at;
    let reg = |name, value: u64| Register { name, group: Group::General, value: value as u128, size: 8, changed: false };
    let mut registers: Vec<_> = ["rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "r8", "r9", "r10", "r11", "r12"].into_iter().zip((1..).map(|k: u64| k.wrapping_mul(0x2545_F491_4F6C) >> (k % 5 * 8))).map(|(n, v)| reg(n, v)).collect();
    registers[2].changed = true;
    registers.push(reg("rip", ip));
    let end = i.sections.iter().map(|s| s.va + s.vsize).max().unwrap();
    Seen {
        revision: stop + 1,
        stop,
        status,
        pid: 14212,
        arch: hexed::re::image::Arch::X64,
        program: "C:/samples/crackme.exe".into(),
        threads: vec![Thread { id: 7844, name: "Main thread".into(), ip, teb: 0, suspended: false, held: false, waits: None }],
        thread: 7844,
        registers,
        frames: vec![Call { ip, sp: 0x1000, ret: ip + 0x40, ..Default::default() }],
        modules: vec![Module { name: "crackme.exe".into(), path: "C:/samples/crackme.exe".into(), base: i.base, size: end - i.base, build: None }].into(),
        breakpoints: vec![hexed::dbg::Armed { id: 1, spec: Breakpoint::at(Spot::Address(i.entry.unwrap())), address: i.entry, hits: 1, error: String::new() }],
        ..Default::default()
    }
}

fn is(h: &mut H, status: Status, stop: u64, at: u64) {
    let v = program(h, status, stop, at);
    h.state_mut().debug.state.stand_in = Some(StandIn::new(v, None));
}

/// The program stands at a breakpoint, its listing and its values around the bytes.
fn stopped(size: [f32; 2]) -> H {
    let mut h = working(size);
    let id = doc(&h).id;
    h.state_mut().debug.memory_doc = Some(id);
    is(&mut h, Status::Stopped(Reason::Breakpoint(1)), 1, 0);
    steps(&mut h, 60);
    h
}

fn working(size: [f32; 2]) -> H {
    let mut h = sized(size);
    h.state_mut().add(own());
    settle(&mut h, 40);
    let d = doc_mut(&mut h);
    let (entry, len) = (d.image.as_ref().unwrap().resolve("entry").unwrap(), d.len());
    d.view.jump(entry..entry + 1, false, len, 0.0);
    d.write(entry + 36, &[0x90; 6], false, 0.0);
    d.view.cursor = entry;
    settle(&mut h, 60);
    h
}

fn access() -> Status {
    Status::Stopped(Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: "reading address 0".into(), first_chance: true })
}

const LARGE: [f32; 2] = [1920.0, 1080.0];
const SMALL: [f32; 2] = [1280.0, 800.0];

// ---------------------------------------------------------------- Pictures

/// Everything at the two sizes, to be looked at.
#[test]
fn every_screen() {
    for (size, at) in [(LARGE, "large"), (SMALL, "small")] {
        let mut h = sized(size);
        steps(&mut h, 200);
        save(&h.render().unwrap(), &format!("start-{at}"));
        h.state_mut().settings.reduce_motion = true;
        steps(&mut h, 4);
        save(&h.render().unwrap(), &format!("still-{at}"));
        h.state_mut().settings.reduce_motion = false;
        h.state_mut().settings.recent = ["crackme.exe", "firmware_v2.bin", "ntdll.dll", "licence.dat", "dump_0424.dmp", "unpacked.dll"].map(|n| format!("C:/samples/work/2026/{n}").into()).into();
        h.event(Event::PointerMoved(pos2(size[0] * 0.72, size[1] * 0.3)));
        steps(&mut h, 40);
        save(&h.render().unwrap(), &format!("start-recent-{at}"));
        for (name, cmd) in [("start-palette", Cmd::Palette), ("start-dialog", Cmd::Shortcuts), ("picker", Cmd::Preferences)] {
            command(&mut h, cmd);
            steps(&mut h, 40);
            save(&h.render().unwrap(), &format!("{name}-{at}"));
            h.key_press(Key::Escape);
            steps(&mut h, 30);
        }

        let mut h = working(size);
        save(&h.render().unwrap(), &format!("bytes-{at}"));
        command(&mut h, Cmd::Palette);
        steps(&mut h, 30);
        save(&h.render().unwrap(), &format!("palette-{at}"));
        h.key_press(Key::Escape);
        steps(&mut h, 20);
        bring(&mut h, Panel::Search);
        settle(&mut h, 40);
        save(&h.render().unwrap(), &format!("empty-{at}"));

        let mut h = stopped(size);
        save(&h.render().unwrap(), &format!("stopped-{at}"));
        is(&mut h, access(), 2, 0x20);
        steps(&mut h, 150);
        bring(&mut h, Panel::Search);
        settle(&mut h, 40);
        save(&h.render().unwrap(), &format!("crashed-{at}"));
    }
}

/// What moves, through time.
#[test]
fn every_moment() {
    let mut h = begun(SMALL, 1);
    let all = Rect::from_min_size(Pos2::ZERO, vec2(SMALL[0], SMALL[1]));
    series(&mut h, "time-launch", all, 12, 5);
    steps(&mut h, 60);
    series(&mut h, "time-field", all, 12, 45);
    h.event(Event::PointerMoved(pos2(300.0, 250.0)));
    steps(&mut h, 40);
    h.event(Event::PointerMoved(pos2(600.0, 200.0)));
    h.step();
    series(&mut h, "time-pointer", Rect::from_min_size(pos2(60.0, 50.0), vec2(800.0, 420.0)), 8, 4);
    h.event(Event::PointerGone);
    h.step();
    series(&mut h, "time-pointer-gone", Rect::from_min_size(pos2(60.0, 50.0), vec2(800.0, 420.0)), 8, 4);

    let mut h = sized(SMALL);
    steps(&mut h, 60);
    h.state_mut().add(own());
    h.step();
    series(&mut h, "time-open", all, 12, 4);

    let mut h = working(SMALL);
    let bytes = Rect::from_min_size(pos2(345.0, 40.0), vec2(560.0, 700.0));
    let near = |h: &H| doc(h).view.cursor;
    let from = near(&h);
    let len = doc(&h).len();
    let now = h.ctx.input(|i| i.time);
    doc_mut(&mut h).view.jump(from + 200..from + 204, true, len, now);
    h.step();
    series(&mut h, "time-jump-near", all, 12, 4);
    steps(&mut h, 60);
    let now = h.ctx.input(|i| i.time);
    doc_mut(&mut h).view.jump(0x9000..0x9004, true, len, now);
    h.step();
    series(&mut h, "time-jump-far", all, 12, 4);
    steps(&mut h, 60);
    let now = h.ctx.input(|i| i.time);
    doc_mut(&mut h).view.jump(from..from + 1, false, len, now);
    steps(&mut h, 80);
    h.key_press(Key::ArrowDown);
    h.key_press(Key::ArrowDown);
    h.key_press(Key::ArrowRight);
    h.step();
    series(&mut h, "time-caret", Rect::from_min_size(bytes.min + vec2(0.0, 220.0), vec2(300.0, 160.0)), 12, 1);

    // A file of its own, since this one is really written.
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hexed-theme-save.bin");
    std::fs::write(&path, (0..0x20000u32).map(|i| (i.wrapping_mul(0x9E37_79B9) >> 24) as u8).collect::<Vec<_>>()).unwrap();
    let mut h = sized(SMALL);
    h.state_mut().settings.backup = false;
    h.state_mut().add(Buffer::open(&path).unwrap());
    settle(&mut h, 60);
    doc_mut(&mut h).write(0x22, &[0x41; 24], false, 0.0);
    steps(&mut h, 80);
    command(&mut h, Cmd::Save);
    series(&mut h, "time-save", Rect::from_min_size(pos2(120.0, 0.0), vec2(560.0, 200.0)), 10, 2);

    let mut h = stopped(SMALL);
    is(&mut h, Status::Running, 1, 0);
    steps(&mut h, 40);
    is(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2, 0);
    h.step();
    series(&mut h, "time-break", all, 8, 2);
    is(&mut h, Status::Running, 2, 0);
    steps(&mut h, 60);
    bring(&mut h, Panel::Search);
    steps(&mut h, 60);
    is(&mut h, access(), 3, 0x20);
    h.step();
    series(&mut h, "time-crash", all, 12, 4);
}

// -------------------------------------------------------------- What holds

/// How bright a colour is, as contrast is reckoned.
fn bright(p: &image::Rgba<u8>) -> f32 {
    let c = |i: usize| if p.0[i] as f32 / 255.0 <= 0.04045 { p.0[i] as f32 / 255.0 / 12.92 } else { ((p.0[i] as f32 / 255.0 + 0.055) / 1.055).powf(2.4) };
    0.2126 * c(0) + 0.7152 * c(1) + 0.0722 * c(2)
}

/// The same app without a background.
fn bare(h: &mut H) {
    let s = &mut h.state_mut().settings;
    themes::skin::change(s, themes::skin::Own { base: "hexed".into(), background: Some("none".into()), ..Default::default() });
}

/// What the background adds to a picture, where it does. Text is on both.
fn added<'a>(with: &'a RgbaImage, without: &'a RgbaImage) -> impl Iterator<Item = (u32, u32, &'a image::Rgba<u8>)> {
    assert_eq!(with.dimensions(), without.dimensions());
    with.enumerate_pixels().zip(without.pixels()).filter(|((.., a), b)| (0..3).any(|c| a.0[c].abs_diff(b.0[c]) > 2)).map(|(a, _)| a)
}

/// Quiet words keep 3:1 to the brightest thing beside them and others 4.5:1, whatever the waves and the
/// pointer do.
#[test]
fn words_can_be_read_over_the_field() {
    let faint = bright(&image::Rgba(theme::FAINT().to_array()));
    let make = |background: bool, beside: bool| {
        let mut h = if beside { working(SMALL) } else { sized(SMALL) };
        h.state_mut().settings.recent = ["crackme.exe", "firmware_v2.bin", "ntdll.dll", "licence.dat", "dump_0424.dmp", "unpacked.dll"].map(|n| format!("C:/samples/work/on/a/long/way/2026/{n}").into()).into();
        if beside {
            bring(&mut h, Panel::Search);
        }
        if !background {
            bare(&mut h);
        }
        settle(&mut h, 60);
        h
    };
    for beside in [false, true] {
        let (mut with, mut without) = (make(true, beside), make(false, beside));
        let points = if beside { [pos2(200.0, 200.0), pos2(150.0, 330.0), pos2(260.0, 260.0)] } else { [pos2(560.0, 520.0), pos2(820.0, 560.0), pos2(660.0, 300.0)] };
        let mut worst = (f32::MAX, Pos2::ZERO, Pos2::ZERO);
        for at in points {
            for h in [&mut with, &mut without] {
                h.event(Event::PointerMoved(at));
                steps(h, 80);
            }
            let (a, b) = (with.render().unwrap(), without.render().unwrap());
            // Text is what is there without the background.
            for (x, y, p) in added(&a, &b) {
                // At the soft edge of a letter some of the light is its own.
                let field = bright(p) - bright(b.get_pixel(x, y));
                if x < 80 || !(75..1100).contains(&y) || bright(b.get_pixel(x, y)) > 0.01 {
                    continue;
                }
                // The pointer is on both pictures too.
                if Rect::from_min_size(at, vec2(16.0, 22.0)).expand(5.0).contains(pos2(x as f32, y as f32) / 1.5) {
                    continue;
                }
                // The words of the button stand on the button, which hides the field.
                if !beside && (475..540).contains(&y) {
                    continue;
                }
                // The name is large, so it may have less, and its colour is further from its edge.
                let name = !beside && y < 460;
                let far = if name { 12 } else { 5 };
                let around = (y - far..=y + far).flat_map(|i| (x - far..=(x + far).min(b.width() - 1)).map(move |j| (j, i)));
                let word = around.map(|(j, i)| bright(b.get_pixel(j, i))).fold(0.0, f32::max);
                // Thin strokes do not reach the colour they are written in.
                if word > 0.06 {
                    let is = (word.max(faint) + 0.05) / (field + 0.05) / if word > 0.25 && !name { 1.5 } else { 1.0 };
                    if is < worst.0 {
                        worst = (is, at, pos2(x as f32 / 1.5, y as f32 / 1.5));
                    }
                }
            }
        }
        println!("beside a file: {beside}, worst {worst:?}");
        assert!(worst.0 >= 3.0, "beside a file: {beside}, {worst:?}");
    }
}

/// On a working screen a jump and a crash send a wave through the empty space between the text, which
/// stays below the limit, is over when the ring round the target is, and leaves nothing behind.
#[test]
fn a_wave_goes_through_a_working_screen_and_is_gone() {
    let limit = theme::LIMIT();
    let mut both = [true, false].map(|with| {
        let mut h = stopped(SMALL);
        if !with {
            bare(&mut h);
        }
        steps(&mut h, 90);
        h
    });
    for crash in [false, true] {
        let mut seen = vec![];
        for h in &mut both {
            if crash {
                is(h, access(), 2, 0);
            } else {
                let (at, len, now) = (doc(h).view.cursor + 60, doc(h).len(), h.ctx.input(|i| i.time));
                doc_mut(h).view.jump(at..at + 1, false, len, now);
            }
            steps(h, 16);
            seen.push(h.render().unwrap());
            steps(h, 60);
            seen.push(h.render().unwrap());
        }
        let wave: Vec<_> = added(&seen[0], &seen[2]).collect();
        assert!(wave.len() > 20_000, "crash {crash}: {}", wave.len());
        // Below that is a pane with nothing in it, where digits are.
        let above = |y: u32| y < 750;
        let ground: Vec<_> = wave.iter().filter(|(x, y, _)| above(*y) && bright(seen[2].get_pixel(*x, *y)) == 0.0).collect();
        assert!(ground.iter().all(|(.., p)| (0..3).all(|c| p.0[c] <= limit[c] + 1)), "crash {crash}");
        if crash {
            assert!(ground.iter().filter(|(.., p)| p.0[0] > p.0[2]).count() > ground.len() / 2, "it is red");
        }
        assert_eq!(added(&seen[1], &seen[3]).filter(|(_, y, _)| above(*y)).count(), 0, "crash {crash}: something is left");
    }
}

/// The wave of the first picture is not caught in a pane when a file comes at once, nor in the still
/// picture.
#[test]
fn the_first_wave_does_not_stand_still() {
    let ctx = egui::Context::default();
    let age = |still: f32, places: &[(Place, Rect)]| {
        let mut own = [[0.0; 4]; 32];
        themes::hexed::Hexed.feed(&ctx, &Frame { still, ..field(SMALL, 2.1) }, places, &mut own);
        own[0][3]
    };
    assert_eq!(age(0.0, &[]), 0.0);
    assert!(age(1.0, &[]) > 100.0);
    assert!(age(0.0, &[(Place::Tab, Rect::ZERO)]) > 100.0);
}

/// Seconds go by as they do in a window, which only draws when it is asked to.
fn wait(h: &mut H, secs: f32) {
    let mut left = secs;
    loop {
        let next = h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay.as_secs_f32();
        if next >= left {
            return;
        }
        let dt = next.max(1.0 / 60.0);
        h.input_mut().time = Some(h.ctx.input(|i| i.time) + dt as f64);
        h.step();
        h.input_mut().time = None;
        left -= dt;
    }
}

/// The dot of the state grows when the program stops, and does not stay half grown.
#[test]
fn what_begins_to_grow_is_finished() {
    let mut h = stopped(SMALL);
    is(&mut h, Status::Running, 1, 0);
    steps(&mut h, 60);
    is(&mut h, Status::Stopped(Reason::Pause), 2, 0);
    h.step();
    wait(&mut h, 5.0);
    // Only the dot, since what is found out about the file may still come in elsewhere.
    let dot = |h: &mut H| imageops::crop_imm(&h.render().unwrap(), 395, 70, 40, 40).to_image();
    let a = dot(&mut h);
    assert!(a.pixels().any(|p| bright(p) > 0.1), "the dot is there");
    steps(&mut h, 60);
    assert_eq!(added(&a, &dot(&mut h)).count(), 0);
}

// ------------------------------------------------------------------- Field

/// A window with nothing but the field in it.
struct Field(Vec<Frame>);
impl eframe::App for Field {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        for (i, f) in self.0.iter().enumerate() {
            stage::draw(ui.painter(), Rect::from_min_size(Pos2::ZERO, f.size.into()), &themes::hexed::Hexed, f.clone(), Id::unique(("field", i)));
        }
    }
}

fn field(size: [f32; 2], tau: f32) -> Frame {
    let mut f = Frame { size, tau, ..Default::default() };
    f.set_colors();
    (f.rooms[0], f.weights[0]) = ([0.0, 0.0, size[0], size[1]], 1.0);
    f
}

/// Nothing in it twitches: from one frame to the next no point changes by more than can be seen as a
/// steady change, also while the first wave goes out.
#[test]
fn the_field_flows() {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).wgpu().build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        stage::install(cc);
        Field(vec![])
    });
    let Scene::Wgsl(s) = &themes::hexed::Hexed.spec().scene else { unreachable!() };
    let speed = (s.ambient)(moments::State::None);
    let mut before: Option<RgbaImage> = None;
    let mut most = 0;
    for i in 0..90 {
        h.state_mut().0 = vec![field(SMALL, s.still + speed * i as f32 / 30.0)];
        h.step();
        let now = h.render().unwrap();
        if let Some(b) = &before {
            most = most.max(b.pixels().zip(now.pixels()).map(|(a, b)| (0..3).map(|c| a.0[c].abs_diff(b.0[c])).max().unwrap()).max().unwrap());
        }
        before = Some(now);
    }
    println!("most in a thirtieth of a second: {most}");
    assert!(most <= 30, "{most}");
}

/// Prints what the field costs on the graphics card:
/// `cargo test --test ui_theme_hexed what_the_field_costs -- --ignored --nocapture`
#[test]
#[ignore = "measures time, so it wants the machine for itself"]
fn what_the_field_costs() {
    use eframe::{egui_wgpu::{WgpuSetup, WgpuSetupCreateNew}, wgpu::DeviceType};
    let mut s = WgpuSetupCreateNew::without_display_handle();
    s.native_adapter_selector = Some(Arc::new(|all, _| {
        let rank = |t| [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu].iter().position(|k| *k == t).unwrap_or(2);
        all.iter().min_by_key(|a| rank(a.get_info().device_type)).cloned().inspect(|a| println!("{}", a.get_info().name)).ok_or("no graphics card".into())
    }));
    let size = [2560.0, 1440.0];
    let mut h = Harness::builder().with_size(vec2(size[0], size[1])).wgpu_setup(WgpuSetup::CreateNew(s)).build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        stage::install(cc);
        Field(vec![])
    });
    // The difference between one and 41 of them is what 40 cost, without fetching the picture. The least
    // of all times counts, since other programs can only add to it.
    let mut tau = 2.1;
    for events in [0, 4] {
        let mut time = |n: usize| {
            (0..40)
                .map(|_| {
                    tau += 0.01;
                    let mut f = field(size, tau);
                    for (i, e) in f.events.iter_mut().enumerate().take(events) {
                        *e = [900.0, 700.0, 300.0, 200.0, 5.0, 0.1 + 0.1 * i as f32, 1.0, 1.0];
                        f.energy = 1.0;
                    }
                    h.state_mut().0 = vec![f; n];
                    h.step();
                    let t = Instant::now();
                    h.render().unwrap();
                    t.elapsed().as_secs_f32() * 1000.0
                })
                .fold(f32::MAX, f32::min)
        };
        let (one, many) = (time(1), time(41));
        println!("{events} events: {:.3} ms each at 2560 by 1440 ({one:.2} and {many:.2} in all)", (many - one) / 40.0);
    }
}
