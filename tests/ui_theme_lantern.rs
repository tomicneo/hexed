//! The theme Lantern in the real app: that everything stays readable in its light, that the light keeps
//! away from the text while one works, that it comes to rest, and what it costs. PNGs go to
//! `shots/lantern-*.png`.
#![cfg(windows)]
mod common;
mod window;
use eframe::{
    egui::{Color32, Context, FullOutput, Shape, ViewportId, Vec2, epaint::ClippedShape},
    egui_wgpu::{self, WgpuSetup},
    wgpu,
};
use egui_kittest::wgpu::WgpuTestRenderer;
use hexed::{
    dbg::{self, FirstStop, Launch, Reason, Status},
    ui::{
        anim,
        debug::StandIn,
        moments::{self, Moment},
        panes::{Do, Preset},
        themes::{ALL, skin::{self, Own}},
    },
};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
    sync::{Mutex, MutexGuard, PoisonError},
};
use window::*;

const LANTERN: &str = "lantern";

/// Tests take turns on the graphics card. Several with devices of their own at the same time have waited
/// for it forever. It is given back when the thread of the test ends.
fn my_turn() {
    static CARD: Mutex<()> = Mutex::new(());
    thread_local!(static TURN: OnceCell<MutexGuard<'static, ()>> = const { OnceCell::new() });
    TURN.with(|t| _ = t.get_or_init(|| CARD.lock().unwrap_or_else(PoisonError::into_inner)));
}

/// `size` in pixels. On the graphics card, because without one a picture takes seconds.
fn lit(size: [f32; 2], scale: f32) -> H {
    my_turn();
    let card = WgpuTestRenderer::from_setup(WgpuSetup::without_display_handle());
    let mut h = Harness::builder().with_size(vec2(size[0] / scale, size[1] / scale)).with_pixels_per_point(scale).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().renderer(card).build_eframe(|cc| App::new(cc));
    h.state_mut().settings.theme = LANTERN.into();
    h.run_steps(3);
    h
}

fn large() -> H {
    lit([1920.0, 1080.0], 1.25)
}

/// With a file of Windows, read as data.
fn working(mut h: H, file: &str, at: u64) -> H {
    h.state_mut().add(system(file));
    settle(&mut h, 60);
    act(&mut h, Action::Goto(at));
    settle(&mut h, 200);
    h
}

fn system(name: &str) -> Buffer {
    Buffer::open(&std::path::Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32").join(name)).unwrap()
}

fn act(h: &mut H, a: Action) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, a);
}

fn run(h: &mut H, c: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, c);
}

fn shot(h: &mut H, name: &str) -> image::RgbaImage {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/lantern-{name}.png")).unwrap();
    image
}

/// `n` pictures, `every` sixtieths of a second apart.
fn series(h: &mut H, name: &str, n: usize, every: usize) {
    for i in 0..n {
        shot(h, &format!("{name}-{i}"));
        h.run_steps(every);
    }
}

fn crashed() -> Status {
    Status::Stopped(Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: "reading address 0".into(), first_chance: false })
}

/// A made-up program with the code of the open file, `at` bytes into it.
fn program(h: &mut H, status: Status, stop: u64, at: u64) {
    use dbg::*;
    let d = h.state().docs.iter().find(|d| d.live.is_none()).unwrap();
    let img = d.image.clone().unwrap();
    let ip = img.sections.iter().find(|s| s.exec).unwrap().va + at;
    let reg = |(name, value): (&'static str, u64)| Register { name, group: Group::General, value: value as u128, size: 8, changed: value & 1 == 1 };
    let sp = 0xC4_7F2F_F8C0;
    let view = View {
        revision: stop,
        stop,
        status,
        pid: 14212,
        program: d.name.clone().into(),
        threads: vec![Thread { id: 7844, name: "Main thread".into(), ip, ..Default::default() }],
        thread: 7844,
        registers: [("rax", 0x48), ("rbx", 0x21B_60A4_0000), ("rcx", 0x21B_60A4_0041), ("rdx", 0x1B), ("rsi", ip - 0x200), ("rdi", 0), ("rbp", sp + 0x60), ("rsp", sp), ("r8", u64::MAX), ("r9", ip), ("r10", 0x2B99_2DDF_A232), ("r11", 0x246), ("r12", 0), ("r13", sp + 0x100), ("r14", 0x7FFB_1C2E_0000), ("r15", 1), ("rip", ip)].map(reg).into(),
        frames: vec![Frame { ip, sp, ret: ip + 0x1200, ..Default::default() }, Frame { ip: ip + 0x1200, sp: sp + 0x40, ..Default::default() }],
        modules: vec![Module { name: d.name.clone(), path: d.name.clone().into(), base: img.base, size: 0x40_0000, build: None }].into(),
        ..Default::default()
    };
    h.state_mut().debug.state.stand_in = Some(StandIn::new(view, None));
}

// --------------------------------------------- A graphics card of its own

/// Another graphics card than that of the window, which can be asked what it did and how long it took.
struct Card {
    state: egui_wgpu::RenderState,
    renderer: egui_wgpu::Renderer,
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    times: wgpu::Buffer,
}

struct Drawn {
    size: [usize; 2],
    pixels: Vec<[u8; 4]>,
    /// Milliseconds for what is prepared, for the picture, and for this processor to hand both over.
    took: [f64; 3],
}

impl Drawn {
    fn save(&self, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        let raw = self.pixels.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        image::RgbaImage::from_raw(self.size[0] as u32, self.size[1] as u32, raw).unwrap().save(format!("shots/lantern-{name}.png")).unwrap();
    }
}

/// The light is the last thing that is drawn.
fn light_of(shapes: &[ClippedShape]) -> Vec<ClippedShape> {
    shapes.last().filter(|s| matches!(s.shape, Shape::Callback(_))).cloned().into_iter().collect()
}

impl Card {
    fn new() -> Self {
        my_turn();
        let mut setup = WgpuSetup::without_display_handle();
        if let WgpuSetup::CreateNew(c) = &mut setup {
            c.power_preference = wgpu::PowerPreference::HighPerformance;
            c.device_descriptor = Arc::new(|_| wgpu::DeviceDescriptor { required_features: wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS, ..Default::default() });
        }
        let state = egui_kittest::wgpu::create_render_state(setup, egui_wgpu::RendererOptions::PREDICTABLE);
        let buffer = |usage| state.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 32, usage, mapped_at_creation: false });
        Self {
            renderer: egui_wgpu::Renderer::new(&state.device, state.target_format, egui_wgpu::RendererOptions::PREDICTABLE),
            set: state.device.create_query_set(&wgpu::QuerySetDescriptor { label: None, ty: wgpu::QueryType::Timestamp, count: 4 }),
            resolve: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            times: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            state,
        }
    }

    fn draw(&mut self, ctx: &Context, shapes: Vec<ClippedShape>, area: Rect, scale: f32) -> Drawn {
        let (device, queue) = (&self.state.device, &self.state.queue);
        let size = [area.width(), area.height()].map(|v| (v * scale).round() as u32);
        let target = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: self.state.target_format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
        let letters = egui::epaint::ImageDelta::full(ctx.fonts(|f| f.image()), egui::TextureOptions::LINEAR);
        self.renderer.update_texture(device, queue, Default::default(), &letters);
        let jobs = ctx.tessellate(shapes, scale);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: size, pixels_per_point: scale };
        let view = target.create_view(&Default::default());
        let t = Instant::now();
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.write_timestamp(&self.set, 0);
        let more = self.renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
        encoder.write_timestamp(&self.set, 1);
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
            timestamp_writes: Some(wgpu::RenderPassTimestampWrites { query_set: &self.set, beginning_of_pass_write_index: Some(2), end_of_pass_write_index: Some(3) }),
            ..Default::default()
        });
        self.renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        encoder.resolve_query_set(&self.set, 0..4, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.times, 0, 32);
        let row = (size[0] * 4).next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * size[1]) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } }, target.size());
        queue.submit(more.into_iter().chain([encoder.finish()]));
        let handing = t.elapsed().as_secs_f64() * 1e3;
        let read = |b: &wgpu::Buffer| {
            b.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let v = b.slice(..).get_mapped_range().unwrap().to_vec();
            b.unmap();
            v
        };
        let v: Vec<u64> = read(&self.times).chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
        let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * queue.get_timestamp_period() as f64 / 1e6;
        let pixels = read(&buffer).chunks_exact(row as usize).flat_map(|r| r[..size[0] as usize * 4].chunks_exact(4).map(|p| p.try_into().unwrap()).collect::<Vec<_>>()).collect();
        Drawn { size: size.map(|v| v as usize), pixels, took: [ms(v[0], v[1]), ms(v[2], v[3]), handing] }
    }

    /// Everything but the letters, with and without the light.
    fn grounds(&mut self, h: &H) -> [Drawn; 2] {
        let shapes = &h.output().shapes;
        let plain: Vec<_> = shapes[..shapes.len() - 1].iter().map(|s| ClippedShape::new(s.clip_rect, without_letters(&s.shape))).collect();
        let (area, scale) = (h.ctx.content_rect(), h.ctx.pixels_per_point());
        let with = plain.iter().cloned().chain(light_of(shapes)).collect();
        [self.draw(&h.ctx, with, area, scale), self.draw(&h.ctx, plain, area, scale)]
    }
}

fn is_letter(m: &egui::Mesh, t: &[u32]) -> bool {
    m.texture_id == Default::default() && (1..3).any(|i| m.vertices[t[i] as usize].uv != m.vertices[t[0] as usize].uv)
}

fn without_letters(s: &Shape) -> Shape {
    match s {
        Shape::Text(_) => Shape::Noop,
        Shape::Vec(v) => Shape::Vec(v.iter().map(without_letters).collect()),
        Shape::Mesh(m) => {
            let mut m = (**m).clone();
            m.indices = m.indices.chunks_exact(3).filter(|t| !is_letter(&m, t)).flatten().copied().collect();
            Shape::mesh(m)
        }
        s => s.clone(),
    }
}

/// Where each letter is, and its colour.
fn letters(s: &Shape, clip: Rect, out: &mut Vec<(Rect, Color32)>) {
    let mut mesh = |m: &egui::Mesh, by: Vec2, over: Option<Color32>, plain: Color32| {
        for t in m.indices.chunks_exact(6).filter(|t| is_letter(m, t)) {
            let of = |i: usize| &m.vertices[t[i] as usize];
            let r = Rect::from_points(&[0, 1, 2, 3, 4, 5].map(|i| of(i).pos)).translate(by);
            let c = over.unwrap_or(if of(0).color == Color32::PLACEHOLDER { plain } else { of(0).color });
            if clip.contains_rect(r.expand(1.5)) && r.is_positive() {
                out.push((r, c));
            }
        }
    };
    match s {
        Shape::Vec(v) => v.iter().for_each(|s| letters(s, clip, out)),
        Shape::Mesh(m) => mesh(m, Vec2::ZERO, None, Color32::WHITE),
        Shape::Text(t) if t.opacity_factor > 0.99 => t.galley.rows.iter().for_each(|r| mesh(&r.visuals.mesh, t.pos.to_vec2() + r.pos.to_vec2(), t.override_text_color, t.fallback_color)),
        _ => {}
    }
}

fn luminance(p: [u8; 4]) -> f32 {
    let lin = |c: u8| {
        let v = c as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2])
}

/// Letters that the light makes hard to read: on the ground they really stand on, with its washes and
/// plates, reading text below 4.5 to 1 and quiet or large text below 3. Leading zeroes, dots for what is
/// not text and what is switched off are not there to be read.
fn unreadable(h: &mut H, card: &mut Card, name: &str) -> usize {
    // It learns the letters with the next frame.
    card.draw(&h.ctx.clone(), light_of(&h.output().shapes), h.ctx.content_rect(), h.ctx.pixels_per_point());
    h.step();
    let [with, without] = card.grounds(h);
    let (scale, [w, high]) = (h.ctx.pixels_per_point(), with.size);
    let mut all = vec![];
    h.output().shapes.iter().for_each(|s| letters(&s.shape, s.clip_rect, &mut all));
    let ratio = |a: f32, b: f32| (a.max(b) + 0.05) / (a.min(b) + 0.05);
    let (mut bad, mut worst) = (0, vec![]);
    let ground = luminance(theme::BG().to_array());
    let dot = |r: &Rect| r.height() < 4.5;
    for (r, c) in all.iter().filter(|(r, c)| !dot(r) && c.a() == 255 && ratio(luminance(c.to_array()), ground) > 2.9) {
        let ink = luminance(c.to_array());
        let need = if ratio(ink, ground) < 7.0 || r.height() > 18.0 { 2.95 } else { 4.5 };
        let a = |v: f32, most: usize| (v.max(0.0) as usize).min(most);
        let (xs, ys) = (a((r.min.x * scale - 1.0).floor(), w)..a((r.max.x * scale + 1.0).ceil(), w), a((r.min.y * scale - 1.0).floor(), high)..a((r.max.y * scale + 1.0).ceil(), high));
        let mut all = vec![];
        for i in ys.flat_map(|y| xs.clone().map(move |x| y * w + x)) {
            let (now, before) = (ratio(ink, luminance(with.pixels[i])), ratio(ink, luminance(without.pixels[i])));
            // Tokens on a selection are only held to 3, and a plate next to a letter is none of its ground.
            if before >= need || before >= 3.0 && now < 2.9 {
                all.push(now * if before >= need { 1.0 } else { need / 3.0 } / need);
            }
        }
        // The line of a frame may touch a letter, and a wide one inside the caret on both sides.
        all.sort_by(f32::total_cmp);
        let least = all.get(12).copied().unwrap_or(f32::MAX);
        if least < 1.0 {
            bad += 1;
            worst.push((least * need, *c, r.min * scale));
        }
    }
    worst.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut seen = vec![];
    worst.retain(|w| !seen.contains(&w.1) && { seen.push(w.1); true });
    println!("{name}: {bad} of {} letters, worst of each color {worst:?}", all.len());
    if bad > 0 {
        with.save(&format!("unreadable-{}", name.replace(' ', "-")));
        without.save(&format!("unreadable-dark-{}", name.replace(' ', "-")));
    }
    bad
}

// ---------------------------------------------------------------- Pictures

#[test]
fn start() {
    let mut h = large();
    h.run_steps(90);
    series(&mut h, "start", 4, 60);
    let mut h = lit([1280.0, 800.0], 1.0);
    h.run_steps(140);
    shot(&mut h, "start-small");
}

#[test]
fn work() {
    for full in [false, true] {
        let tail = if full { "-full" } else { "" };
        let mut h = large();
        h.state_mut().settings.full_light = full;
        bring(&mut h, Panel::Structure);
        let mut h = working(h, "kernel32.dll", 0x4000);
        shot(&mut h, &format!("work{tail}"));
        act(&mut h, Action::Panes(Do::Apply(Preset::Code)));
        h.run_steps(200);
        shot(&mut h, &format!("listing{tail}"));
        let mut h = lit([1280.0, 800.0], 1.0);
        h.state_mut().settings.full_light = full;
        let mut h = working(h, "version.dll", 0x1200);
        shot(&mut h, &format!("small{tail}"));
    }
}

#[test]
fn moments_of_a_file() {
    let mut h = large();
    h.run_steps(60);
    h.state_mut().add(system("kernel32.dll"));
    series(&mut h, "open", 8, 12);
    settle(&mut h, 120);
    act(&mut h, Action::Goto(0x90000));
    series(&mut h, "jump", 6, 8);
    h.run_steps(150);
    let ctx = h.ctx.clone();
    moments::tell(&ctx, Moment::Save);
    series(&mut h, "save", 4, 8);
    h.run_steps(100);
    h.state_mut().doc_mut().unwrap().write(0x90000, &[0x90], false, 0.0);
    series(&mut h, "edit", 2, 6);
    h.run_steps(100);
    for i in 0..40 {
        moments::tell(&ctx, Moment::Search(i as f32 / 40.0));
        h.step();
    }
    shot(&mut h, "search");
}

#[test]
fn debugging() {
    let mut h = working(large(), "version.dll", 0x1200);
    program(&mut h, Status::Running, 1, 0x600);
    series(&mut h, "run", 5, 30);
    h.run_steps(60);
    program(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2, 0x640);
    series(&mut h, "stop", 6, 10);
    h.run_steps(200);
    shot(&mut h, "stopped");
    program(&mut h, crashed(), 3, 0x700);
    series(&mut h, "crash", 5, 15);
    h.run_steps(200);
    shot(&mut h, "crashed");
    program(&mut h, Status::Exited(0), 4, 0x700);
    h.run_steps(200);
    shot(&mut h, "exited");
}

#[test]
fn floating() {
    for (h, size) in [(large(), ""), (lit([1280.0, 800.0], 1.0), "-small")] {
        let mut h = working(h, "kernel32.dll", 0x8C000);
        for (name, cmd) in [("palette", Cmd::Palette), ("picker", Cmd::Preferences), ("dialog", Cmd::Shortcuts)] {
            run(&mut h, cmd);
            h.run_steps(60);
            shot(&mut h, &format!("{name}{size}"));
            h.key_press(Key::Escape);
            h.run_steps(40);
        }
        let at = pos2(500.0, 400.0);
        h.hover_at(at);
        h.step();
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        h.run_steps(40);
        shot(&mut h, &format!("menu{size}"));
    }
}

/// The interface made as small and as large as it goes.
#[test]
fn sizes() {
    let mut h = working(large(), "version.dll", 0x1200);
    let mut card = Card::new();
    for (i, zoom) in [0.6, 1.5, 3.0].into_iter().enumerate() {
        h.state_mut().settings.interface = zoom;
        h.run_steps(200);
        assert_eq!(unreadable(&mut h, &mut card, &format!("zoom {i}")), 0);
    }
    drop(card);
    for (zoom, name) in [(0.6, "zoom-60"), (3.0, "zoom-300")] {
        let mut h = working(large(), "version.dll", 0x1200);
        h.state_mut().settings.interface = zoom;
        h.run_steps(200);
        shot(&mut h, name);
    }
    let mut h = working(lit([1280.0, 800.0], 1.0), "version.dll", 0x1200);
    act(&mut h, Action::Shown(View::Map, false));
    h.run_steps(90);
    shot(&mut h, "no-map");
    h.set_size(vec2(2560.0, 1440.0));
    act(&mut h, Action::Shown(View::Map, true));
    h.run_steps(200);
    shot(&mut h, "large");
}

// -------------------------------------------------------------- Readable

#[test]
fn everything_stays_readable() {
    let mut card = Card::new();
    let mut h = large();
    h.run_steps(60);
    for i in 0..4 {
        h.run_steps(40);
        assert_eq!(unreadable(&mut h, &mut card, &format!("start {i}")), 0);
    }
    for full in [false, true] {
        let mut h = large();
        h.state_mut().settings.full_light = full;
        bring(&mut h, Panel::Structure);
        let mut h = working(h, "version.dll", 0x1200);
        let mut count = |h: &mut H, what: &str| unreadable(h, &mut card, &format!("{what}{}", if full { ", full" } else { "" }));
        let mut check = |h: &mut H, what: &str| assert_eq!(count(h, what), 0);
        check(&mut h, "bytes");
        {
            let d = h.state_mut().doc_mut().unwrap();
            d.view.anchor = Some(0x1210);
            d.view.cursor = 0x1254;
            d.write(0x1280, &[0x90; 6], false, 0.0);
            d.differs = vec![0x12A0..0x12B9];
            d.bookmarks.push(hexed::ui::doc::Bookmark { start: 0x12D0, end: 0x12E4, name: "check licence".into() });
        }
        h.run_steps(10);
        check(&mut h, "washes");
        h.run_steps(100);
        for (i, at) in [0x3000, 0x6000, 0x1200].into_iter().enumerate() {
            act(&mut h, Action::Goto(at));
            for k in 0..4 {
                h.run_steps(12);
                check(&mut h, &format!("jump {i} {k}"));
            }
            h.run_steps(100);
        }
        program(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2, 0x640);
        h.run_steps(90);
        check(&mut h, "stopped");
        run(&mut h, Cmd::Palette);
        h.run_steps(60);
        check(&mut h, "palette");
        h.key_press(Key::Escape);
        h.run_steps(60);
        for k in 0..5 {
            program(&mut h, crashed(), 3 + k, 0x700);
            h.run_steps(20);
            // On its way to the line the moth may be over a letter.
            assert!(count(&mut h, &format!("crash {k}")) < 3);
        }
    }
}

/// The moth itself may fly past a word, and nothing else may.
#[test]
fn a_running_program_leaves_the_text_alone() {
    let mut card = Card::new();
    let mut h = working(large(), "version.dll", 0x1200);
    program(&mut h, Status::Running, 1, 0x600);
    // The moment is over, and the light has gone back.
    h.run_steps(300);
    // The moth is over a word at times.
    assert!(unreadable(&mut h, &mut card, "running") < 12);
    let mut boxes = vec![];
    h.output().shapes.iter().for_each(|s| letters(&s.shape, s.clip_rect, &mut boxes));
    let scale = h.ctx.pixels_per_point();
    // Below the bar, which counts the seconds.
    boxes.retain(|(r, c)| r.top() > 100.0 && c.r().max(c.g()).max(c.b()) > 60);
    assert!(boxes.len() > 1000);
    let pictures: Vec<[Drawn; 2]> = (0..5)
        .map(|_| {
            h.input_mut().events.push(Event::PointerMoved(pos2(900.0, 40.0)));
            h.run_steps(30);
            card.grounds(&h)
        })
        .collect();
    for (i, p) in pictures.iter().enumerate() {
        p[0].save(&format!("running-ground-{i}"));
    }
    let (w, mut moved, mut most) = (pictures[0][0].size[0], 0, 0);
    for (r, _) in &boxes {
        let (x, y) = ((r.center().x * scale) as usize, (r.center().y * scale) as usize);
        // With the light, and what moves without it.
        let [with, without] = [0, 1].map(|k| {
            let all: Vec<[u8; 4]> = pictures.iter().map(|p| p[k].pixels[y * w + x]).collect();
            (0..3).map(|c| all.iter().map(|p| p[c]).max().unwrap() - all.iter().map(|p| p[c]).min().unwrap()).max().unwrap()
        });
        let off = with.saturating_sub(without);
        if off > 6 {
            println!("{r:?} by {off}");
            moved += 1;
        }
        most = most.max(off);
    }
    println!("{moved} of {} letters have something moving behind them, by {most} at most", boxes.len());
    assert_eq!(moved, 0);
}

/// The light keeps to itself until something happens, and goes back by itself.
#[test]
fn the_light_comes_out_for_a_moment() {
    let mut card = Card::new();
    let mut h = working(large(), "version.dll", 0x1200);
    let mut sum = |h: &mut H| {
        let area = h.ctx.content_rect();
        let d = card.draw(&h.ctx.clone(), light_of(&h.output().shapes), area, h.ctx.pixels_per_point());
        h.step();
        // Left of the drum, over all that is written there: how much it differs from one place to the
        // next, for an even glow is always there.
        let (w, down) = (d.size[0], 40 * d.size[0]);
        let light = |i: usize| luminance(d.pixels[i]) as f64;
        (0..d.pixels.len() - down).filter(|i| i % w < w * 5 / 8).map(|i| (light(i) - light(i + down)).abs()).sum::<f64>()
    };
    sum(&mut h);
    let calm = sum(&mut h);
    let ctx = h.ctx.clone();
    moments::tell(&ctx, Moment::Crash);
    h.run_steps(40);
    let out = sum(&mut h);
    h.run_steps(240);
    let back = sum(&mut h);
    h.state_mut().settings.full_light = true;
    h.run_steps(150);
    let full = sum(&mut h);
    println!("light over the left side: calm {calm:.0}, in a moment {out:.0}, afterwards {back:.0}, always out {full:.0}");
    // The shadows of the letters are in all of them.
    assert!(out > calm * 1.6 && full > calm * 1.6 && (back - calm).abs() < calm * 0.1 + 1.0);
}

// ------------------------------------------------------------ The option

#[test]
fn the_option_is_in_preferences_and_in_the_palette() {
    let mut h = working(lit([1280.0, 800.0], 1.0), "version.dll", 0x1200);
    let label = "Full light while working";
    run(&mut h, Cmd::Preferences);
    h.run_steps(40);
    h.get_by_label(label).scroll_to_me();
    h.run_steps(40);
    shot(&mut h, "option");
    h.get_by_label(label).click();
    h.run_steps(20);
    assert!(h.state().settings.full_light);
    // It is a setting like the others, which come back.
    let json = serde_json::to_string(&h.state().settings).unwrap();
    assert!(serde_json::from_str::<Settings>(&json).unwrap().full_light && !Settings::default().full_light);
    h.key_press(Key::Escape);
    h.run_steps(30);
    let ask = |h: &mut H| {
        run(h, Cmd::Palette);
        h.run_steps(30);
        h.event(Event::Text("full light".into()));
        h.run_steps(20);
    };
    // Where no command fits, the palette keeps Enter until all names are looked through. What is offered must
    // not change before that, or Enter would mean something else.
    let enter = |h: &mut H| {
        h.key_press(Key::Enter);
        h.run_steps(20);
        let start = Instant::now();
        while h.state().palette.busy() {
            assert!(start.elapsed().as_secs() < 30, "the palette never comes to an end");
            std::thread::sleep(Duration::from_millis(4));
            h.step();
        }
        h.run_steps(10);
        assert!(!h.state().palette.open);
    };
    ask(&mut h);
    shot(&mut h, "option-palette");
    enter(&mut h);
    assert!(!h.state().settings.full_light, "the palette turns it off again");
    // Other themes have no lamp.
    h.state_mut().settings.theme = "horizon".into();
    h.run_steps(60);
    run(&mut h, Cmd::Preferences);
    h.run_steps(40);
    assert!(h.query_by_label(label).is_none());
    h.key_press(Key::Escape);
    h.run_steps(30);
    ask(&mut h);
    enter(&mut h);
    assert!(!h.state().settings.full_light);
    // Unless it is borrowed, and then both places have it.
    skin::change(&mut h.state_mut().settings, Own { base: "horizon".into(), background: Some(LANTERN.into()), ..Default::default() });
    h.run_steps(60);
    run(&mut h, Cmd::Preferences);
    h.run_steps(40);
    assert!(h.query_by_label(label).is_some());
    h.key_press(Key::Escape);
    h.run_steps(30);
    ask(&mut h);
    enter(&mut h);
    assert!(h.state().settings.full_light);
}

// ------------------------------------------------------------------- Rest

/// Whether a frame is wanted within the next second, but for the clock of a running program.
fn wants(h: &H) -> bool {
    h.output().viewport_output[&ViewportId::ROOT].repaint_delay < Duration::from_secs(1) && h.ctx.repaint_causes().iter().any(|c| !c.file.ends_with("bar.rs"))
}

/// Seconds until nothing is drawn any more.
fn rests(h: &mut H, most: usize) -> f32 {
    let mut last = 0;
    for i in 0..most * 60 {
        h.step();
        if wants(h) {
            last = i + 1;
        }
    }
    if last == most * 60 {
        println!("still: {:?}", h.ctx.repaint_causes());
    }
    last as f32 / 60.0
}

#[test]
fn it_comes_to_rest() {
    for full in [false, true] {
        let mut h = lit([1280.0, 800.0], 1.0);
        h.state_mut().settings.full_light = full;
        let start = rests(&mut h, 30);
        h.state_mut().add(system("version.dll"));
        settle(&mut h, 60);
        let opened = rests(&mut h, 12);
        act(&mut h, Action::Goto(0x4000));
        let jumped = rests(&mut h, 12);
        program(&mut h, Status::Running, 1, 0x640);
        let running = rests(&mut h, 16);
        program(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2, 0x640);
        let stop = rests(&mut h, 12);
        program(&mut h, Status::Exited(0), 3, 0x640);
        let ended = rests(&mut h, 12);
        println!("rest, full {full}: start {start}, opened {opened}, jump {jumped}, running {running}, stop {stop}, exit {ended}");
        assert!(start < 25.0 && running < 12.0 && [opened, jumped, stop, ended].iter().all(|s| *s < 6.0));
    }
}

#[test]
fn with_reduced_motion_it_is_a_picture() {
    let mut h = large();
    h.state_mut().settings.reduce_motion = true;
    h.run_steps(10);
    let below = |i: &image::RgbaImage| i.as_raw()[(125 * i.width() * 4) as usize..].to_vec();
    let still = |h: &mut H, name: &str| {
        let a = shot(h, &format!("reduced-{name}"));
        h.run_steps(40);
        // Below the bar, which counts the seconds.
        assert!(below(&a) == below(&h.render().unwrap()), "{name} moves");
    };
    still(&mut h, "start");
    let mut h = working(h, "version.dll", 0x1200);
    still(&mut h, "file");
    program(&mut h, Status::Running, 1, 0x600);
    h.run_steps(10);
    still(&mut h, "running");
    program(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2, 0x640);
    h.run_steps(10);
    still(&mut h, "stopped");
    assert!(anim::reduced());
}

/// While the program is in front of the window, what it does is shown at once and nothing moves.
#[test]
fn without_focus_it_shows_what_is_and_nothing_moves() {
    let mut h = working(lit([1280.0, 800.0], 1.0), "version.dll", 0x1200);
    program(&mut h, Status::Running, 1, 0x600);
    h.run_steps(60);
    h.input_mut().focused = false;
    h.input_mut().viewports.get_mut(&ViewportId::ROOT).unwrap().focused = Some(false);
    let lost = rests(&mut h, 6);
    program(&mut h, Status::Stopped(Reason::Breakpoint(1)), 2, 0x640);
    let stop = rests(&mut h, 6);
    shot(&mut h, "unfocused");
    println!("looked away {lost}, stopped meanwhile {stop}");
    assert!(lost < 0.5 && stop < 1.5);
}

#[test]
fn nothing_flashes() {
    for full in [false, true] {
        let mut h = lit([960.0, 600.0], 1.0);
        h.state_mut().settings.full_light = full;
        let mut h = working(h, "version.dll", 0x400);
        program(&mut h, Status::Running, 1, 0x600);
        let mut turns = [0usize; 24];
        let mut seen = [[0.0f32; 2]; 24]; // last extreme, direction
        for f in 0..60 {
            if f % 10 == 5 {
                act(&mut h, Action::Goto(if f % 20 == 5 { 0x400 } else { 0xA000 }));
            }
            // A program that stops and goes on six times a second.
            if f % 5 == 0 {
                program(&mut h, if f % 10 == 0 { Status::Running } else { crashed() }, f, 0x600);
            }
            h.run_steps(2);
            let image = h.render().unwrap();
            // Six by four fields, because a flash need not fill the window.
            let mut sum = [0.0f32; 24];
            for (x, y, p) in image.enumerate_pixels() {
                sum[(y * 4 / image.height() * 6 + x * 6 / image.width()) as usize] += p.0[..3].iter().map(|c| *c as f32).sum::<f32>();
            }
            for ((v, s), t) in sum.iter().map(|v| v / (160.0 * 150.0 * 3.0)).zip(&mut seen).zip(&mut turns) {
                if f == 0 {
                    *s = [v, 0.0];
                }
                let way = (v - s[0]).signum();
                // A tenth of what the eye would call white.
                let much = (v - s[0]).abs() > 25.0;
                if much && way != s[1] {
                    *t += 1;
                    s[1] = way;
                }
                if way == s[1] || s[1] == 0.0 && much {
                    s[0] = v;
                }
            }
        }
        println!("turns of brightness in two seconds, full {full}: {turns:?}");
        assert!(turns.iter().all(|t| *t <= 6));
    }
}

// ----------------------------------------------------- With everything else

#[test]
fn it_comes_and_goes_with_any_other_theme() {
    let mut h = working(lit([1280.0, 800.0], 1.0), "version.dll", 0x1200);
    for key in ALL.iter().map(|w| w.spec().key).filter(|k| *k != LANTERN) {
        for (way, to) in [("to", key), ("from", LANTERN)] {
            h.state_mut().settings.theme = to.into();
            for i in 0..4 {
                h.run_steps(5);
                shot(&mut h, &format!("change-{way}-{key}-{i}"));
            }
            h.run_steps(120);
        }
        // What of it is left when it is gone: nothing at all, and the map is back.
        h.state_mut().settings.theme = key.into();
        h.run_steps(150);
        let ours = h.output().shapes.iter().filter(|s| matches!(&s.shape, Shape::Callback(c) if c.rect == h.ctx.content_rect())).count();
        assert!(ours <= 1, "{key}: {ours}");
        h.state_mut().settings.theme = LANTERN.into();
        h.run_steps(150);
    }
}

/// Its light in the colours of the others, which must be readable too.
#[test]
fn behind_the_palette_of_any_other_theme() {
    let mut card = Card::new();
    for with_file in [false, true] {
        for key in ALL.iter().map(|w| w.spec().key) {
            let mut h = lit([1280.0, 800.0], 1.0);
            let s = &mut h.state_mut().settings;
            skin::change(s, Own { base: key.into(), background: Some(LANTERN.into()).filter(|b| b != key), strength: Some(0.99), ..Default::default() });
            s.full_light = true;
            h.run_steps(60);
            if with_file {
                h = working(h, "version.dll", 0x1200);
            }
            let name = format!("with-{key}-{}", if with_file { "file" } else { "start" });
            assert_eq!(unreadable(&mut h, &mut card, &name), 0);
            let (area, scale) = (h.ctx.content_rect(), h.ctx.pixels_per_point());
            card.draw(&h.ctx.clone(), h.output().shapes.clone(), area, scale).save(&name);
        }
    }
}

#[test]
fn it_can_be_made_weaker_and_given_another_flame() {
    let mut h = working(lit([1280.0, 800.0], 1.0), "version.dll", 0x1200);
    for (name, own) in [
        ("weak", Own { base: LANTERN.into(), strength: Some(0.4), ..Default::default() }),
        ("none", Own { base: LANTERN.into(), strength: Some(0.0), ..Default::default() }),
        ("no-background", Own { base: LANTERN.into(), background: Some("none".into()), ..Default::default() }),
        ("blue", Own { base: LANTERN.into(), accent: Some(theme::rgb(0x57C7FF)), second: Some(theme::rgb(0x3DDC97)), ..Default::default() }),
    ] {
        skin::change(&mut h.state_mut().settings, own);
        h.state_mut().settings.full_light = true;
        h.run_steps(150);
        shot(&mut h, &format!("own-{name}"));
    }
}

/// A view pulled out into a window of its own: the light comes from where the lantern hangs on the desk.
#[test]
fn windows_pulled_out() {
    let mut h = working(lit([1280.0, 800.0], 1.0), "version.dll", 0x1200);
    let out: Rc<RefCell<Option<(FullOutput, Rect)>>> = Default::default();
    let to = out.clone();
    h.ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut v| {
        let place = |x: f32, size: Vec2, focused| egui::ViewportInfo { inner_rect: Some(Rect::from_min_size(pos2(x, 100.0), size)), native_pixels_per_point: Some(1.0), focused: Some(focused), ..Default::default() };
        let area = Rect::from_min_size(Pos2::ZERO, vec2(560.0, 420.0));
        let input = egui::RawInput {
            viewport_id: v.ids.this,
            viewports: [(ViewportId::ROOT, place(0.0, vec2(1280.0, 800.0), true)), (v.ids.this, place(1300.0, area.size(), false))].into_iter().collect(),
            screen_rect: Some(area),
            time: Some(ctx.input(|i| i.time)),
            focused: false,
            ..Default::default()
        };
        let new = ctx.run_ui(input, |ui| (v.viewport_ui_cb)(ui));
        if let Some((old, _)) = to.borrow_mut().replace((new, area)) {
            old.drop_without_applying_deltas();
        }
    });
    act(&mut h, Action::Reveal(View::Structure));
    h.run_steps(30);
    run(&mut h, Cmd::Show(Panel::Structure));
    h.run_steps(10);
    let what = hexed::ui::panes::Do::Out;
    act(&mut h, Action::Panes(what));
    let mut card = Card::new();
    for full in [false, true] {
        h.state_mut().settings.full_light = full;
        h.run_steps(150);
        let ctx = h.ctx.clone();
        for _ in 0..2 {
            let shapes = out.borrow().as_ref().expect("a window of its own").0.shapes.clone();
            assert!(matches!(shapes.last().unwrap().shape, Shape::Callback(_)));
            card.draw(&ctx, shapes, out.borrow().as_ref().unwrap().1, 1.0).save(&format!("window{}", if full { "-full" } else { "" }));
            h.step();
        }
    }
    if let Some((o, _)) = out.borrow_mut().take() {
        o.drop_without_applying_deltas();
    }
}

/// The driver was updated, or the card taken away: a new one starts with nothing and has everything a
/// frame later.
#[test]
fn another_graphics_card_takes_over() {
    let mut h = working(lit([1280.0, 800.0], 1.0), "version.dll", 0x1200);
    let (area, scale) = (h.ctx.content_rect(), h.ctx.pixels_per_point());
    let draw = |h: &mut H, card: &mut Card| {
        let d = card.draw(&h.ctx.clone(), light_of(&h.output().shapes), area, scale);
        h.step();
        d
    };
    let mut first = Card::new();
    (0..3).for_each(|_| drop(draw(&mut h, &mut first)));
    let was = draw(&mut h, &mut first);
    drop(first);
    let mut second = Card::new();
    let without = draw(&mut h, &mut second);
    let is = draw(&mut h, &mut second);
    let differ = |a: &Drawn, b: &Drawn| a.pixels.iter().zip(&b.pixels).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 2)).count();
    println!("pixels that differ from before: {} in the first frame, {} in the second", differ(&was, &without), differ(&was, &is));
    assert_eq!(differ(&was, &is), 0);
}

#[test]
fn every_kind_of_file() {
    let mut h = lit([1000.0, 640.0], 1.0);
    let huge = std::env::temp_dir().join(format!("hexed-lantern-{}.bin", std::process::id()));
    std::fs::File::create(&huge).unwrap().set_len(300 << 20).unwrap();
    let files = [Buffer::from_vec(vec![]), Buffer::from_vec(vec![0xA5]), Buffer::from_vec(vec![1, 2, 3, 4, 5]), Buffer::open(&huge).unwrap()];
    for (i, b) in files.into_iter().enumerate() {
        h.state_mut().add(b);
        settle(&mut h, 60);
        act(&mut h, Action::Goto(u64::MAX >> 1));
        h.run_steps(20);
        shot(&mut h, &format!("kind-{i}"));
    }
    for size in [vec2(1.0, 1.0), vec2(300.0, 100.0), vec2(100.0, 900.0)] {
        h.set_size(size);
        h.run_steps(3);
        h.render().unwrap();
    }
    drop(h);
    std::fs::remove_file(huge).unwrap();
}

#[track_caller]
fn wait(h: &mut H, what: &str, done: impl Fn(&H) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < common::LIMIT, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
}

/// The small program of the debugger's tests, started, stopped at a breakpoint and let go.
#[test]
fn a_program_really_being_debugged() {
    let f = &*common::WIDE;
    let mut h = large();
    h.state_mut().add(Buffer::open(&f.path).unwrap());
    settle(&mut h, 60);
    let i = h.state().doc().unwrap().image.clone().unwrap();
    let at = i.va_to_offset(i.base + f.exports["counted"]).unwrap();
    act(&mut h, Action::Goto(at));
    settle(&mut h, 60);
    run(&mut h, Cmd::ToggleBreakpoint);
    h.step();
    act(&mut h, Action::Launch(Launch { program: f.path.clone(), arguments: "calls".into(), first_stop: FirstStop::Never, windowless: true, ..Default::default() }));
    wait(&mut h, "the breakpoint", |h| h.state().debug.view().is_some_and(|v| v.stopped()));
    series(&mut h, "real-stop", 4, 12);
    settle(&mut h, 240);
    shot(&mut h, "real");
    let mut card = Card::new();
    assert_eq!(unreadable(&mut h, &mut card, "a real program"), 0);
    for _ in 0..4 {
        let before = h.state().debug.view().unwrap().stop;
        run(&mut h, Cmd::StepOver);
        wait(&mut h, "a step", |h| h.state().debug.view().is_some_and(|v| v.stopped() && v.stop > before));
        h.run_steps(20);
    }
    settle(&mut h, 60);
    assert!(rests(&mut h, 10) < 6.0);
    run(&mut h, Cmd::ToggleBreakpoint);
    run(&mut h, Cmd::DebugStop);
    wait(&mut h, "its end", |h| !h.state().debug.active() || h.state().debug.view().is_none_or(|v| matches!(v.status, Status::Exited(_))));
    h.run_steps(30);
}

/// What a frame costs at 2560 by 1440, on both processors.
/// `cargo test --test ui_theme_lantern what_it_costs -- --ignored --nocapture`
#[test]
#[ignore = "measures time, so it wants the machine for itself"]
fn what_it_costs() {
    let mut card = Card::new();
    println!("{}", card.state.adapter.get_info().name);
    let mut h = lit([2560.0, 1440.0], 1.5);
    h.run_steps(60);
    let start = measure(&mut h, &mut card, "start screen");
    let mut h = working(h, "kernel32.dll", 0x4000);
    let calm = measure(&mut h, &mut card, "working");
    h.state_mut().settings.full_light = true;
    program(&mut h, Status::Running, 1, 0x600);
    h.run_steps(60);
    let full = measure(&mut h, &mut card, "program running, full light");
    assert!([start, calm, full].iter().all(|t| *t < 2.0));
}

fn measure(h: &mut H, card: &mut Card, name: &str) -> f64 {
    let mut all: [Vec<f64>; 4] = Default::default();
    for _ in 0..80 {
        let t = Instant::now();
        h.step();
        all[3].push(t.elapsed().as_secs_f64() * 1e3);
        let d = card.draw(&h.ctx.clone(), light_of(&h.output().shapes), h.ctx.content_rect(), h.ctx.pixels_per_point());
        d.took.iter().zip(&mut all).for_each(|(t, v)| v.push(*t));
    }
    let mut on_card = 0.0;
    for (i, (what, mut v)) in ["relief", "light", "handing over", "working out the whole frame"].into_iter().zip(all).enumerate() {
        v.drain(..10);
        v.sort_by(f64::total_cmp);
        println!("{name}, {what}: {:.3} ms, best {:.3}, worst {:.3}", v[v.len() / 2], v[0], v[v.len() - 1]);
        on_card += if i < 2 { v[v.len() / 2] } else { 0.0 };
    }
    on_card
}
