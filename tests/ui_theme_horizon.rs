//! Horizon: that its black hole is one, that everything stays readable and still, and pictures to look at.
mod window;
use eframe::{egui::Color32, wgpu};
use hexed::ui::{
    moments::{self, Moment},
    stage::{self, Frame, Scene, Wgsl},
    theme,
    themes::{self, World},
};
use window::*;

fn horizon() -> &'static dyn World {
    themes::find("horizon").unwrap()
}
fn scene() -> &'static Wgsl {
    let Scene::Wgsl(s) = &horizon().spec().scene else { panic!() };
    s
}

/// The app at one pixel a point, for pictures that are looked at.
fn at(size: [f32; 2], file: Option<Buffer>) -> H {
    let mut h = Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
    h.state_mut().settings.theme = "horizon".into();
    if let Some(b) = file {
        h.state_mut().add(b);
    }
    settle(&mut h, 60);
    h
}

fn picture(h: &mut H, name: &str) -> image::RgbaImage {
    std::fs::create_dir_all("shots/horizon").unwrap();
    let i = h.render().expect("render");
    i.save(format!("shots/horizon/{name}.png")).unwrap();
    i
}

fn touch(h: &mut H, p: Pos2) {
    h.event(Event::PointerMoved(p));
    h.step();
}

const LARGE: [f32; 2] = [1920.0, 1080.0];
const SMALL: [f32; 2] = [1280.0, 800.0];

/// `cargo test --test ui_theme_horizon -- --ignored look` writes what a person has to look at.
#[test]
#[ignore = "only makes pictures"]
fn look_at_the_start() {
    for (n, size) in [("large", LARGE), ("small", SMALL), ("tiny", [640.0, 420.0]), ("wide", [2560.0, 1440.0])] {
        let mut h = at(size, None);
        picture(&mut h, &format!("start-{n}"));
        h.state_mut().settings.recent = ["C:/work/firmware/router-2.4.1.bin", "C:/Windows/System32/ntdll.dll", "D:/samples/packed/loader.exe", "D:/samples/save.dat"].map(Into::into).to_vec();
        settle(&mut h, 4);
        picture(&mut h, &format!("start-{n}-recent"));
    }
}

#[test]
#[ignore = "only makes pictures"]
fn look_at_the_start_through_time() {
    let mut h = at(SMALL, None);
    for i in 0..10 {
        touch(&mut h, pos2(300.0 + 60.0 * i as f32, 250.0));
        picture(&mut h, &format!("time-{i:02}"));
        (0..60).for_each(|_| h.step());
    }
}

// --------------------------------------------------------- The shader alone

/// A graphics card, or what stands in for one, without a window.
struct Card {
    device: wgpu::Device,
    queue: wgpu::Queue,
    module: wgpu::ShaderModule,
}

fn now<T>(f: impl Future<Output = T>) -> T {
    let mut f = std::pin::pin!(f);
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
            return v;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

impl Card {
    fn new(kind: wgpu::DeviceType, features: wgpu::Features) -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = now(instance.enumerate_adapters(wgpu::Backends::PRIMARY)).into_iter().find(|a| a.get_info().device_type == kind && a.features().contains(features))?;
        println!("{} with {}", adapter.get_info().name, adapter.get_info().backend);
        let (device, queue) = now(adapter.request_device(&wgpu::DeviceDescriptor { required_features: features, ..Default::default() })).unwrap();
        // As it lies on the disk, so that it can be worked on without building anything.
        let read = |f: &str| std::fs::read_to_string(format!("src/ui/themes/{f}.wgsl")).unwrap();
        let all = stage::source(scene());
        let source = format!("{}{}{}", read("common"), read("horizon"), &all[all.rfind("\n@fragment").unwrap()..]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(source.into()) });
        Some(Self { device, queue, module })
    }

    fn pipeline(&self, entry: &str, targets: usize) -> wgpu::RenderPipeline {
        let target = Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba16Float, blend: None, write_mask: wgpu::ColorWrites::ALL });
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState { module: &self.module, entry_point: Some("whole"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &self.module, entry_point: Some(entry), compilation_options: Default::default(), targets: &vec![target; targets] }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    fn target(&self, w: u32, h: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    fn pass(&self, to: &[&wgpu::Texture], with: &wgpu::RenderPipeline, group: Option<&wgpu::BindGroup>, times: Option<&wgpu::QuerySet>, more: impl FnOnce(&mut wgpu::CommandEncoder)) {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let views: Vec<_> = to.iter().map(|t| t.create_view(&Default::default())).collect();
        let ops = wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store };
        let all: Vec<_> = views.iter().map(|view| Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, ops, depth_slice: None })).collect();
        let timestamp_writes = times.map(|query_set| wgpu::RenderPassTimestampWrites { query_set, beginning_of_pass_write_index: Some(0), end_of_pass_write_index: Some(1) });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &all, timestamp_writes, ..Default::default() });
        pass.set_pipeline(with);
        if let Some(g) = group {
            pass.set_bind_group(0, g, &[]);
        }
        pass.draw(0..3, 0..1);
        drop(pass);
        more(&mut encoder);
        self.queue.submit([encoder.finish()]);
    }

    fn read(&self, b: &wgpu::Buffer) -> Vec<u8> {
        b.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        self.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let out = b.slice(..).get_mapped_range().unwrap().to_vec();
        b.unmap();
        out
    }

    fn buffer(&self, size: u64) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }
}

fn half(b: [u8; 2]) -> f32 {
    let n = u16::from_le_bytes(b);
    let (sign, e, m) = (if n >> 15 == 1 { -1.0 } else { 1.0 }, (n >> 10 & 31) as i32, (n & 1023) as f32);
    sign * if e == 0 { m / 1024.0 * 2f32.powi(-14) } else { (1.0 + m / 1024.0) * 2f32.powi(e - 15) }
}

/// What is swallowed is as wide as theory says: the square root of 27 masses, seen from afar.
#[test]
fn the_shadow_has_the_right_size() {
    let c = Card::new(wgpu::DeviceType::Cpu, wgpu::Features::empty()).or_else(|| Card::new(wgpu::DeviceType::DiscreteGpu, wgpu::Features::empty())).expect("something that draws");
    let (hits, sky) = (c.target(1024, 1024), c.target(1024, 1024));
    let out = c.buffer(1024 * 1024 * 8);
    c.pass(&[&hits, &sky], &c.pipeline("bake_all", 2), None, None, |e| {
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(1024 * 8), rows_per_image: None };
        e.copy_texture_to_buffer(sky.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &out, layout }, wgpu::Extent3d { width: 1024, height: 1024, depth_or_array_layers: 1 });
    });
    let swallowed = c.read(&out).as_chunks::<8>().0.iter().filter(|p| half([p[4], p[5]]) > 0.5).count();
    // Half of it is baked, 24 masses wide and 24.5 high.
    let area = 2.0 * swallowed as f32 * 24.0 * 24.5 / (1024.0 * 1024.0);
    let radius = (area / std::f32::consts::PI).sqrt();
    println!("radius of the shadow: {radius}");
    assert!((radius - 27f32.sqrt()).abs() < 0.05, "{radius}");
}

/// The background by itself, drawn by the graphics card from the shader on the disk.
struct Lab {
    card: Card,
    paint: wgpu::RenderPipeline,
    baked: [wgpu::Texture; 2],
    times: wgpu::QuerySet,
}

impl Lab {
    fn new(kind: wgpu::DeviceType) -> Option<Self> {
        let card = Card::new(kind, wgpu::Features::TIMESTAMP_QUERY)?;
        let baked = [card.target(1024, 1024), card.target(1024, 1024)];
        let times = card.device.create_query_set(&wgpu::QuerySetDescriptor { label: None, ty: wgpu::QueryType::Timestamp, count: 2 });
        card.pass(&[&baked[0], &baked[1]], &card.pipeline("bake_all", 2), None, Some(&times), |_| {});
        let paint = card.pipeline("paint", 1);
        let l = Self { paint, card, baked, times };
        println!("baked in {:.2} ms", l.took());
        Some(l)
    }

    /// Milliseconds of the last pass.
    fn took(&self) -> f32 {
        let c = &self.card;
        let kept = c.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let out = c.buffer(16);
        let mut e = c.device.create_command_encoder(&Default::default());
        e.resolve_query_set(&self.times, 0..2, &kept, 0);
        e.copy_buffer_to_buffer(&kept, 0, &out, 0, 16);
        c.queue.submit([e.finish()]);
        let t = c.read(&out);
        let at = |i: usize| u64::from_le_bytes(t[i..i + 8].try_into().unwrap());
        at(8).saturating_sub(at(0)) as f32 * c.queue.get_timestamp_period() / 1e6
    }

    fn draw(&self, f: &Frame) -> image::RgbaImage {
        self.run(f, true).unwrap()
    }

    fn run(&self, f: &Frame, keep: bool) -> Option<image::RgbaImage> {
        let c = &self.card;
        let [w, h] = f.size.map(|v| (v * f.scale).round() as u32);
        let bytes = bytes(f);
        let frame = c.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: bytes.len() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        c.queue.write_buffer(&frame, 0, &bytes);
        let linear = wgpu::FilterMode::Linear;
        let sampler = c.device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: linear, min_filter: linear, ..Default::default() });
        let views = self.baked.each_ref().map(|t| t.create_view(&Default::default()));
        let view = |binding, v| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(v) };
        let entries = [wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) }, view(3, &views[0]), view(4, &views[1])];
        let group = c.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.paint.get_bind_group_layout(0), entries: &entries });
        let to = c.target(w, h);
        let row = (w * 8).next_multiple_of(256);
        let out = c.buffer((row * h) as u64);
        c.pass(&[&to], &self.paint, Some(&group), Some(&self.times), |e| {
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
            e.copy_texture_to_buffer(to.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &out, layout }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        });
        if !keep {
            return None;
        }
        let all = c.read(&out);
        Some(image::RgbaImage::from_fn(w, h, |x, y| {
            let i = (y * row + x * 8) as usize;
            image::Rgba([0, 2, 4].map(|k| (half([all[i + k], all[i + k + 1]]) * 255.0 + 0.5) as u8).into_iter().chain([255]).collect::<Vec<_>>().try_into().unwrap())
        }))
    }
}

/// As the stage hands it to the shader.
fn bytes(f: &Frame) -> Vec<u8> {
    let head = [f.size[0], f.size[1], f.scale, f.tau, f.pointer[0], f.pointer[1], f.caret[0], f.caret[1], f.scroll, f.speed, f.state, f.since, f.energy, f.amount, f.light, f.foreign, f.file, f.steps, f.still, f.over];
    let parts: [&[f32]; 7] = [&head, f.colors.as_flattened(), &f.dense, f.events.as_flattened(), f.rooms.as_flattened(), &f.weights, f.own.as_flattened()];
    parts.concat().into_iter().flat_map(f32::to_le_bytes).collect()
}

/// The start screen at this size, with its writing left out.
fn started(size: [f32; 2], tau: f32) -> Frame {
    let mut f = Frame { size, tau, ..Default::default() };
    theme::with(&themes::skin::find("horizon", ""), || f.set_colors());
    (f.rooms[0], f.weights[0]) = ([0.0, 0.0, size[0], size[1]], 1.0);
    let mut own = [[0.0; 4]; 32];
    horizon().feed(&egui::Context::default(), &f, &[], &mut own);
    let name = size[1] * 0.5 + 10.0;
    let mass = ((name - 41.0) / 25.0).min(size[0] / 46.0).clamp(4.0, 26.0);
    own[0] = [size[0] / 2.0 + 25.0, name - 12.3 * mass, mass, 1.0];
    own[2][2] = 45.0 * mass;
    own[21] = [size[0] / 2.0 - 205.0, name - 26.0, size[0] / 2.0 + 255.0, size[1]];
    f.own = own;
    f
}

fn put(i: &image::RgbaImage, name: &str) {
    std::fs::create_dir_all("shots/horizon").unwrap();
    i.save(format!("shots/horizon/{name}.png")).unwrap();
}

/// The black hole beside bytes, with what was edited going round it.
fn beside(mass: f32) -> Frame {
    let mut f = started([480.0, 480.0], 40.0);
    f.weights[0] = 0.35;
    f.own[0] = [240.0, 240.0, mass, 0.8];
    f.own[2] = [0.67, 1.0, 1000.0, 5.0];
    f.own[15] = [18.0, 14.5, 11.0, 9.0];
    f.own[16][0] = 7.0;
    f.own[21] = [0.0; 4];
    f
}

/// Names of bookmarks are written over it there, in the grey of quiet text.
#[test]
fn beside_bytes_it_is_dark_and_nowhere_it_has_a_hue() {
    let l = Lab::new(wgpu::DeviceType::Cpu).or_else(|| Lab::new(wgpu::DeviceType::DiscreteGpu)).expect("something that draws");
    let grey = |i: &image::RgbaImage| i.pixels().all(|p| p[0] == p[1] && p[1] == p[2]);
    let brightest = |i: &image::RgbaImage| i.pixels().map(|p| p[0]).max().unwrap();
    for mass in [9.0, 2.4] {
        for t in 0..6 {
            let mut f = beside(mass);
            f.tau = 40.0 + 3.7 * t as f32;
            f.energy = 1.0;
            f.events[0] = [240.0, 240.0, 0.0, 0.0, Moment::Save.number() as f32, 0.2 * t as f32, 0.0, 0.0];
            let i = l.draw(&f);
            assert!(grey(&i));
            let text = theme::with(&themes::skin::find("horizon", ""), || theme::role(theme::Role::DIM));
            let c = theme::contrast(text, Color32::from_gray(brightest(&i)));
            assert!(c >= 4.5, "{c}: {}", brightest(&i));
            assert!(brightest(&i) > 0x28, "it cannot be seen at all");
        }
    }
    let i = l.draw(&started([640.0, 420.0], 40.0));
    assert!(grey(&i) && brightest(&i) > 0xE0);
}

/// The start of the file is the outermost ring. Those with a match are brighter, and so is what has run, and
/// where there are only zeroes there is a gap.
#[test]
fn the_rings_say_what_is_in_the_file() {
    let ring = |j: usize, set: &dyn Fn(&mut [u8], &mut [u8])| {
        let mut strip = vec![0u8; 512 * 8];
        let (file, seen) = strip.split_at_mut(512 * 4);
        file.chunks_mut(4).for_each(|v| v[0] = 128);
        set(file, seen);
        let mut own = [[0.0; 4]; 32];
        let f = Frame { size: [800.0, 600.0], file: 1.0, strip: strip.into(), ..Default::default() };
        horizon().feed(&egui::Context::default(), &f, &[], &mut own);
        own[3 + j / 4][j % 4]
    };
    let plain = ring(47, &|_, _| {});
    let near = |a: f32, b: f32| assert!((a / plain - b).abs() < 0.01, "{a} {plain} {b}");
    near(ring(47, &|_, seen| seen[2] = 255), 1.6);
    near(ring(0, &|_, seen| seen[2] = 255), 1.0);
    near(ring(47, &|_, seen| seen.chunks_mut(4).for_each(|v| v[0] = 255)), 2.2);
    near(ring(47, &|file, _| file.chunks_mut(4).for_each(|v| v[1] = 255)), 0.0);
}

/// What was edited goes round in the ring of its place, and falls in when it is saved.
#[test]
fn edits_become_satellites() {
    let mut strip = vec![90u8; 2048 * 8];
    // Two of them, at a quarter and at three quarters of the file.
    let seen = strip.len() / 2;
    strip[seen..].fill(0);
    for part in [512, 513, 1536] {
        strip[seen + part * 4 + 1] = 128;
    }
    let mut f = Frame { size: [800.0, 600.0], file: 1.0, strip: strip.into(), ..Default::default() };
    let feed = |f: &Frame| {
        let mut own = [[0.0; 4]; 32];
        horizon().feed(&egui::Context::default(), f, &[], &mut own);
        own
    };
    let own = feed(&f);
    assert_eq!(own[2][3], 2.0);
    let [a, b, ..] = own[15];
    assert!((a - 16.5).abs() < 0.1 && (b - 9.5).abs() < 0.1, "{a} {b}");
    f.events[0][4] = Moment::Save.number() as f32;
    let at = |age: f32| {
        f.events[0][5] = age;
        feed(&f)[15][0]
    };
    let way = [0.1, 0.3, 0.5, 0.64].map(at);
    assert!(way.is_sorted_by(|a, b| a > b) && way[0] > 14.0 && way[3] < 6.0, "{way:?}");
}

/// Only what was written counts, not what was found out about the file.
#[test]
fn what_was_written_is_known() {
    let mut b = Buffer::from_vec(vec![0; 100]);
    assert_eq!(b.view().written().count(), 0);
    b.overwrite(10, &[1, 2, 3], false);
    b.overwrite(90, &[4], false);
    assert_eq!(b.view().written().collect::<Vec<_>>(), [10..13, 90..91]);
}

#[test]
#[ignore = "a workshop, needs a graphics card"]
fn lab() {
    let Some(l) = Lab::new(wgpu::DeviceType::DiscreteGpu) else { return println!("no graphics card") };
    put(&l.draw(&started(LARGE, 40.0)), "lab-large");
    put(&l.draw(&started(SMALL, 40.0)), "lab-small");
    put(&l.draw(&Frame { scale: 2.0, ..started(SMALL, 40.0) }), "lab-fine");
    // As large as it gets beside bytes, and as small.
    put(&l.draw(&beside(9.0)), "lab-edits");
    put(&l.draw(&beside(2.4)), "lab-edits-tiny");
    // The stars of a long recording, a program that crashed, and a file that has just been opened.
    put(&l.draw(&Frame { steps: 1e5, ..started(SMALL, 40.0) }), "lab-recorded");
    let mut crashed = Frame { state: 4.0, since: 2.0, ..started(SMALL, 40.0) };
    crashed.own[1][2] = 22.0;
    put(&l.draw(&crashed), "lab-crashed");
    for i in 0..8 {
        let mut f = started(SMALL, 40.0);
        f.own[1][1] = 22.0 - 3.0 * i as f32;
        put(&l.draw(&f), &format!("lab-open-{i:02}"));
    }
    let wide = started([2560.0, 1440.0], 40.0);
    let mut all: Vec<f32> = (0..60)
        .map(|_| {
            l.run(&wide, false);
            l.took()
        })
        .collect();
    all.sort_by(f32::total_cmp);
    println!("2560 by 1440: {:.2} ms, at worst {:.2}", all[30], all[59]);
}

/// Everything a byte can be, on one screen.
fn furnished(size: [f32; 2]) -> H {
    let mut h = at(size, Some(own()));
    let d = h.state_mut().doc_mut().unwrap();
    let entry = d.image.as_ref().unwrap().resolve("entry").unwrap() & !15;
    let len = d.len();
    d.view.jump(entry..entry + 1, false, len, 0.0);
    d.bookmarks.push(hexed::ui::doc::Bookmark { start: entry + 80, end: entry + 100, name: "check licence".into() });
    d.write(entry + 110, &[0x90; 6], false, 0.0);
    d.write(entry + 190, &[0x41], false, 0.0);
    d.write(len / 7, &[1, 2, 3], false, 0.0);
    d.write(len / 2, &[1, 2, 3], false, 0.0);
    d.write(len / 5 * 4, &[1, 2, 3], false, 0.0);
    d.differs = vec![entry + 130..entry + 139];
    d.next = Some(entry + 160);
    d.view.highlight = Some(entry + 170..entry + 176);
    settle(&mut h, 60);
    let d = h.state_mut().doc_mut().unwrap();
    d.view.anchor = Some(entry + 25);
    d.view.cursor = entry + 60;
    settle(&mut h, 30);
    h
}

fn series(h: &mut H, name: &str, n: usize, every: usize) {
    for i in 0..n {
        picture(h, &format!("{name}-{i:02}"));
        (0..every).for_each(|_| h.step());
    }
}

#[test]
#[ignore = "only makes pictures"]
fn look_at_the_bytes() {
    for (n, size) in [("large", LARGE), ("small", SMALL)] {
        let mut h = furnished(size);
        picture(&mut h, &format!("bytes-{n}"));
        let ctx = h.ctx.clone();
        for (name, c) in [("shortcuts", Cmd::Shortcuts), ("themes", Cmd::Theme)] {
            h.state_mut().run(&ctx, c);
            (0..40).for_each(|_| h.step());
            picture(&mut h, &format!("{name}-{n}"));
            h.key_press(Key::Escape);
            (0..40).for_each(|_| h.step());
        }
    }
}

#[test]
#[ignore = "only makes pictures"]
fn look_at_what_happens() {
    let mut h = furnished([1600.0, 900.0]);
    let ctx = h.ctx.clone();
    let d = h.state_mut().doc_mut().unwrap();
    let (at, len) = (d.view.cursor, d.len());
    d.view.anchor = None;
    d.view.jump(at + 180..at + 181, false, len, ctx.input(|i| i.time));
    h.step();
    series(&mut h, "w-jump", 10, 2);
    moments::tell(&ctx, Moment::Save);
    h.step();
    series(&mut h, "w-save", 12, 5);
    for (name, what) in [("w-edit", Moment::Edit), ("w-fail", Moment::Fail), ("w-search", Moment::Search(1.0)), ("w-break", Moment::Break), ("w-learn", Moment::Learn)] {
        (0..150).for_each(|_| h.step());
        moments::tell(&ctx, what);
        h.step();
        series(&mut h, name, 8, 4);
    }
    h.state_mut().doc_mut().unwrap().view.target += 400.0;
    series(&mut h, "w-scroll", 8, 5);
    h.state_mut().add(Buffer::from_vec((0..200_000u32).map(|i| if i % 50_000 < 9000 { 0 } else { (i.wrapping_mul(2_654_435_761) >> 24) as u8 }).collect()));
    series(&mut h, "w-open", 10, 5);
    h.state_mut().run(&ctx, Cmd::Preferences);
    series(&mut h, "w-dialog", 8, 2);
}

#[test]
#[ignore = "only makes pictures"]
fn look_at_the_still_picture() {
    let mut h = at(SMALL, None);
    h.state_mut().settings.reduce_motion = true;
    settle(&mut h, 10);
    picture(&mut h, "still-start");
    h.state_mut().add(own());
    settle(&mut h, 10);
    picture(&mut h, "still-bytes");
}
