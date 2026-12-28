//! The themes beside each other and in places that a theme on its own does not think of: in the middle of
//! debugging, in windows of their own, in tiny panes, mixed, zoomed, and on a graphics card that is gone.
mod common;
mod desk;
mod window;
use eframe::{
    egui_wgpu::{RenderState, RendererOptions, ScreenDescriptor, WgpuSetup, WgpuSetupCreateNew},
    wgpu::{self, DeviceType},
};
use egui_kittest::wgpu::create_render_state;
use hexed::ui::{
    moments::{self, Moment},
    panes::Do,
    theme::{Role, contrast, role},
    themes::{ALL, skin::{self, Own}},
};
use image::{RgbaImage, imageops};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use window::*;

fn keys() -> impl Iterator<Item = &'static str> {
    ALL.into_iter().map(|w| w.spec().key)
}

/// The graphics card, if there is one: there are many pictures to draw.
fn card() -> WgpuSetup {
    let mut s = WgpuSetupCreateNew::without_display_handle();
    s.native_adapter_selector = Some(Arc::new(|all, _| {
        let rank = |t| [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu].iter().position(|k| *k == t).unwrap_or(2);
        all.iter().min_by_key(|a| rank(a.get_info().device_type)).cloned().ok_or("nothing to draw with".into())
    }));
    WgpuSetup::CreateNew(s)
}

fn window(key: &str, size: [f32; 2]) -> H {
    let key = key.to_owned();
    let mut h = Harness::builder().with_size(vec2(size[0], size[1])).with_step_dt(1.0 / 60.0).with_max_steps(1).allow_missing_glyphs().wgpu_setup(card()).build_eframe(move |cc| {
        let mut a = App::new(cc);
        a.settings.theme = key;
        a
    });
    h.run_steps(4);
    h
}

fn picture(h: &mut H) -> RgbaImage {
    let mut i = h.render().expect("render");
    i.pixels_mut().for_each(|p| p.0[3] = 255);
    i
}

fn save(i: &RgbaImage, name: &str) {
    std::fs::create_dir_all("shots/together").unwrap();
    i.save(format!("shots/together/{name}.png")).unwrap();
}

fn shot(h: &mut H, name: &str) {
    save(&picture(h), name);
}

fn command(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    h.run_steps(50);
}

/// Pictures of the whole window side by side, one every `apart` frames.
fn series(h: &mut H, name: &str, n: u32, apart: usize, mut each: impl FnMut(&mut H, u32)) {
    let mut sheet: Option<RgbaImage> = None;
    for i in 0..n {
        each(h, i);
        let p = picture(h);
        let small = imageops::resize(&p, p.width() / 2, p.height() / 2, imageops::FilterType::Triangle);
        let (w, t) = (small.width() + 4, small.height() + 4);
        let sheet = sheet.get_or_insert_with(|| RgbaImage::from_pixel(w * 3, t * n.div_ceil(3), image::Rgba([110, 110, 110, 255])));
        imageops::replace(sheet, &small, (i % 3 * w) as i64, (i / 3 * t) as i64);
        h.run_steps(apart);
    }
    save(&sheet.unwrap(), name);
}

fn own_theme(h: &mut H, own: Own) {
    let s = &mut h.state_mut().settings;
    skin::change(s, own);
}

// ------------------------------------------------------------- A real program

fn begin(h: &mut H, stop: Option<&str>, arguments: &str) {
    use common::{WIDE, launch};
    if h.state().docs.is_empty() {
        h.state_mut().add(Buffer::open(&WIDE.path).unwrap());
        settle(h, 40);
    }
    if let Some(name) = stop {
        let image = doc(h).image.clone().unwrap();
        let at = image.va_to_offset(image.base + WIDE.exports[name]).unwrap();
        go(h, at..at + 1);
        h.key_press(Key::F9);
        h.run_steps(3);
    }
    let path = doc(h).buffer.path.clone().unwrap();
    h.state_mut().settings.launches.insert(path, launch(&WIDE, arguments));
    h.key_press(Key::F5);
    settle(h, 40);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn until(h: &mut H, done: impl Fn(&hexed::dbg::View) -> bool) {
    let since = Instant::now();
    while !h.state().debug.view().is_some_and(|v| done(&v)) {
        assert!(since.elapsed() < common::LIMIT, "{:?}", h.state().messages());
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
}

fn end(h: &mut H) {
    command(h, Cmd::DebugStop);
    settle(h, 40);
}

// -------------------------------------------------------------- To be looked at

const RECENT: [&str; 4] = ["C:/work/firmware/router-2.4.1.bin", "C:/Windows/System32/ntdll.dll", "D:/samples/packed/loader.exe", "D:/samples/save.dat"];

fn sizes() -> Vec<([f32; 2], &'static str)> {
    vec![([1920.0, 1080.0], ""), ([1280.0, 800.0], "-small")]
}

/// `cargo test --test ui_themes_together look -- --ignored` writes what a person has to look at.
#[test]
#[ignore = "only makes pictures"]
fn look_at_every_screen() {
    for key in keys() {
        for (size, at) in sizes() {
            let mut h = window(key, size);
            h.run_steps(200);
            shot(&mut h, &format!("{key}-start{at}"));
            h.state_mut().settings.recent = RECENT.map(Into::into).into();
            h.run_steps(60);
            shot(&mut h, &format!("{key}-recent{at}"));

            h.state_mut().add(own());
            settle(&mut h, 40);
            let d = doc_mut(&mut h);
            let entry = d.image.as_ref().unwrap().resolve("entry").unwrap();
            let len = d.len();
            d.view.jump(entry..entry + 1, false, len, 0.0);
            d.view.anchor = Some(entry + 5);
            d.view.cursor = entry + 44;
            d.bookmarks.push(hexed::ui::doc::Bookmark { start: entry + 80, end: entry + 100, name: "check licence".into() });
            d.write(entry + 110, &[0x90; 6], false, 0.0);
            d.differs = vec![entry + 130..entry + 139];
            settle(&mut h, 120);
            shot(&mut h, &format!("{key}-bytes{at}"));
            for (name, cmd) in [("palette", Cmd::Palette), ("preferences", Cmd::Preferences), ("goto", Cmd::Goto), ("shortcuts", Cmd::Shortcuts)] {
                command(&mut h, cmd);
                shot(&mut h, &format!("{key}-{name}{at}"));
                h.key_press(Key::Escape);
                h.run_steps(30);
            }
            let ctx = h.ctx.clone();
            h.state_mut().act(&ctx, Action::Open("C:/there/is/no/such/file.exe".into()));
            bring(&mut h, Panel::Search);
            settle(&mut h, 40);
            shot(&mut h, &format!("{key}-message{at}"));
        }
    }
}

#[test]
#[ignore = "only makes pictures"]
#[cfg(all(windows, target_arch = "x86_64"))]
fn look_at_every_program() {
    for key in keys() {
        for (size, at) in sizes() {
            let mut h = window(key, size);
            begin(&mut h, Some("counted"), "calls");
            until(&mut h, |v| v.stopped());
            settle(&mut h, 120);
            shot(&mut h, &format!("{key}-stopped{at}"));
            end(&mut h);
            h.state_mut().debug.breakpoints.clear();
            begin(&mut h, None, "wait");
            until(&mut h, |v| v.status == hexed::dbg::Status::Running);
            h.run_steps(100);
            shot(&mut h, &format!("{key}-running{at}"));
            end(&mut h);
            begin(&mut h, None, "crash");
            until(&mut h, |v| v.stopped());
            series(&mut h, &format!("{key}-t-crash{at}"), 9, 6, |_, _| {});
            h.run_steps(60);
            shot(&mut h, &format!("{key}-crashed{at}"));
            end(&mut h);
        }
    }
}

/// What happens behind the bytes, through time.
#[test]
#[ignore = "only makes pictures"]
fn look_at_every_moment() {
    for key in keys() {
        let mut h = window(key, [1280.0, 800.0]);
        series(&mut h, &format!("{key}-t-launch"), 9, 4, |_, _| {});
        h.run_steps(60);
        h.state_mut().add(own());
        series(&mut h, &format!("{key}-t-open"), 9, 6, |_, _| {});
        settle(&mut h, 90);
        let ctx = h.ctx.clone();
        for (name, m) in [("save", Moment::Save), ("break", Moment::Break), ("jump", Moment::Jump)] {
            series(&mut h, &format!("{key}-t-{name}"), 9, 5, |h, i| {
                if i == 0 && m == Moment::Jump {
                    let d = doc_mut(h);
                    let (len, at) = (d.len(), d.view.cursor);
                    d.view.jump(at + 0x151..at + 0x152, false, len, 0.0);
                } else if i == 0 {
                    moments::tell(&ctx, m);
                }
                h.step();
            });
            h.run_steps(90);
        }
    }
}

// ----------------------------------------------------------------- Debugging

/// Somebody tries the themes while a program is debugged: it goes on, and nothing of the old one stays.
#[test]
#[cfg(all(windows, target_arch = "x86_64"))]
fn themes_change_in_the_middle_of_debugging() {
    let mut h = window("hexed", [1280.0, 800.0]);
    begin(&mut h, Some("counted"), "calls");
    until(&mut h, |v| v.stopped());
    settle(&mut h, 30);
    let mut stop = h.state().debug.view().unwrap().stop;
    for key in keys().chain(["horizon", "thin", "hexed"]) {
        h.state_mut().settings.theme = key.into();
        // Steps go through while the colours are still changing.
        for _ in 0..3 {
            command(&mut h, Cmd::StepInto);
            until(&mut h, |v| v.stop > stop && v.stopped());
            stop = h.state().debug.view().unwrap().stop;
        }
        h.run_steps(100);
        assert_eq!(theme::world().spec().key, key);
        assert_eq!(Role::ALL.map(role), skin::find(key, "").roles, "{key}");
    }
    // One that crashed is seen as crashed by a theme that was not there when it happened.
    end(&mut h);
    h.state_mut().debug.breakpoints.clear();
    // The controls are put away as well, since F5 would run it again as it was.
    end(&mut h);
    begin(&mut h, None, "crash");
    until(&mut h, |v| v.stopped());
    h.run_steps(60);
    for key in keys() {
        h.state_mut().settings.theme = key.into();
        h.run_steps(100);
        assert_eq!(moments::state(&h.ctx).0, moments::State::Crashed);
        shot(&mut h, &format!("{key}-came-later"));
    }
    end(&mut h);
}

/// Whoever does not want the animations while debugging sees none in any theme, from the start to the end, and all
/// others are still there.
#[test]
#[cfg(all(windows, target_arch = "x86_64"))]
fn debugging_can_go_without_animations() {
    let mut h = window("hexed", [1280.0, 800.0]);
    command(&mut h, Cmd::Preferences);
    settle(&mut h, 30);
    h.get_by_label("Animations while debugging").scroll_to_me();
    settle(&mut h, 20);
    h.get_by_label("Animations while debugging").click();
    settle(&mut h, 20);
    assert!(!h.state().settings.debug_motion);
    h.key_press(Key::Escape);
    settle(&mut h, 30);
    h.state_mut().add(Buffer::open(&common::WIDE.path).unwrap());
    settle(&mut h, 120);

    // Every frame from here on.
    let still = |h: &mut H, done: &dyn Fn(&hexed::dbg::View) -> bool| {
        let since = Instant::now();
        // To set the breakpoint one has gone somewhere, which is still shown.
        let before: Vec<_> = moments::alive(&h.ctx).into_iter().filter(|m| m.what == Moment::Jump).map(|m| m.number).collect();
        let mut after = 0;
        while after < 60 {
            h.step();
            let seen: Vec<_> = moments::alive(&h.ctx).into_iter().filter(|m| !before.contains(&m.number)).map(|m| m.what).collect();
            assert!(seen.is_empty(), "{seen:?}");
            assert_eq!(moments::state(&h.ctx).0, moments::State::None);
            match h.state().debug.view().is_some_and(|v| done(&v)) {
                true => after += 1,
                false => std::thread::sleep(Duration::from_millis(2)),
            }
            assert!(since.elapsed() < common::LIMIT, "{:?}", h.state().messages());
        }
    };
    begin(&mut h, Some("counted"), "calls");
    still(&mut h, &|v| v.stopped());
    for key in keys() {
        h.state_mut().settings.theme = key.into();
        h.run_steps(60);
        let stop = h.state().debug.view().unwrap().stop;
        command(&mut h, Cmd::StepInto);
        still(&mut h, &|v| v.stop > stop && v.stopped());
    }
    // What else happens is shown as before, and so is debugging once it is wanted again.
    let ctx = h.ctx.clone();
    moments::tell(&ctx, Moment::Save);
    assert_eq!(moments::alive(&ctx).len(), 1);
    h.state_mut().settings.debug_motion = true;
    h.run_steps(100);
    assert_eq!(moments::state(&h.ctx).0, moments::State::Stopped);
    let stop = h.state().debug.view().unwrap().stop;
    command(&mut h, Cmd::StepInto);
    until(&mut h, |v| v.stop > stop && v.stopped());
    h.step();
    assert!(moments::alive(&h.ctx).iter().any(|m| m.what == Moment::Step));
    end(&mut h);
}

// ------------------------------------------------------------------ Switching

/// What the interface looks like does not depend on what was there before.
#[test]
fn a_hundred_changes_leave_nothing_behind() {
    let mut h = window("hexed", [1000.0, 640.0]);
    h.state_mut().settings.reduce_motion = true;
    h.state_mut().add(own());
    settle(&mut h, 40);
    let all: Vec<_> = keys().collect();
    let mut first = vec![];
    for key in &all {
        h.state_mut().settings.theme = key.to_string();
        h.run_steps(8);
        first.push(picture(&mut h));
    }
    h.state_mut().settings.reduce_motion = false;
    for i in 0..100 {
        h.state_mut().settings.theme = all[i * 7 % 5].into();
        // Some are cut short, some come to an end.
        h.run_steps(1 + i * 5 % 27);
    }
    h.state_mut().settings.reduce_motion = true;
    for (key, first) in all.iter().zip(&first) {
        h.state_mut().settings.theme = key.to_string();
        h.run_steps(8);
        let now = picture(&mut h);
        let differ = now.pixels().zip(first.pixels()).filter(|(a, b)| (0..3).any(|c| a.0[c].abs_diff(b.0[c]) > 2)).count();
        if differ > 0 {
            save(first, &format!("{key}-before-100"));
            save(&now, &format!("{key}-after-100"));
        }
        assert_eq!(differ, 0, "{key}");
    }
}

// -------------------------------------------------------------- Small and large

/// From the least window up, and from the smallest letters to the largest, everything is drawn and nothing
/// goes beyond what is asked of a theme.
#[test]
fn every_theme_at_every_size() {
    for key in keys() {
        let mut h = window(key, [1280.0, 800.0]);
        h.state_mut().add(own());
        settle(&mut h, 40);
        for (zoom, name) in [(0.6, "60"), (3.0, "300")] {
            h.state_mut().panes.zoom_to(View::Bytes.id(), zoom);
            h.state_mut().panes.zoom_to(View::Disassembly.id(), zoom);
            h.run_steps(90);
            shot(&mut h, &format!("{key}-zoom-{name}"));
        }
        h.state_mut().panes.zoom_to(View::Bytes.id(), 1.0);
        h.state_mut().panes.zoom_to(View::Disassembly.id(), 1.0);
        for (large, name) in [(0.7, "70"), (2.0, "200")] {
            h.state_mut().settings.interface = large;
            h.run_steps(60);
            shot(&mut h, &format!("{key}-interface-{name}"));
        }
        h.state_mut().settings.interface = 1.0;
        for size in [[700.0, 440.0], [380.0, 240.0], [200.0, 120.0], [40.0, 30.0], [2560.0, 400.0]] {
            h.set_size(vec2(size[0], size[1]));
            h.run_steps(60);
            for m in Moment::ALL {
                moments::tell(&h.ctx, m);
                h.step();
            }
            shot(&mut h, &format!("{key}-{}x{}", size[0], size[1]));
            // In the smallest window of the program with everything twice as large, a file still has its tab.
            if size[0] >= 380.0 {
                let id = eframe::egui::Id::unique(("tab", h.state().docs[0].id));
                let tab = h.ctx.viewport(|v| v.prev_pass.widgets.get(id).unwrap().rect);
                assert!(tab.width() > 60.0, "{key} at {size:?}: the tab is {tab:?}");
            }
        }
        let mut h = window(key, [420.0, 300.0]);
        for size in [[420.0, 300.0], [260.0, 200.0], [1920.0, 260.0], [300.0, 1080.0]] {
            h.set_size(vec2(size[0], size[1]));
            h.run_steps(60);
            shot(&mut h, &format!("{key}-start-{}x{}", size[0], size[1]));
        }
    }
}

// ----------------------------------------------------------------- Mixtures

/// Somebody's own: palettes, backgrounds, type and corners that were not made for each other.
#[test]
fn own_mixtures_can_be_read() {
    use hexed::ui::themes::corners::Corners;
    let own = |base: &str, background: &str, face: &str, corners, accent, second| Own { base: base.into(), background: Some(background.into()), face: Some(face.into()), corners: Some(corners), accent: Some(theme::rgb(accent)), second: Some(theme::rgb(second)), ..Default::default() };
    let all = [
        ("night", own("hexed", "horizon", "draper", Corners::Cut, 0x3DDC97, 0x57C7FF)),
        ("letter", own("filings", "thin", "horizon", Corners::Capsule, 0x7A1FA2, 0x00695C)),
        ("forge", own("horizon", "draper", "filings", Corners::Square, 0xFF3B30, 0xFFD60A)),
        ("lake", own("thin", "filings", "hexed", Corners::Round(u8::MAX), 0x0050FF, 0x00E5FF)),
        ("ghost", own("draper", "hexed", "thin", Corners::Capsule, 0x202020, 0xF0F0F0)),
    ];
    for (name, own) in all {
        let mut h = window(&own.base.clone(), [1280.0, 800.0]);
        own_theme(&mut h, own);
        h.run_steps(150);
        shot(&mut h, &format!("mix-{name}-start"));
        h.state_mut().add(window::own());
        settle(&mut h, 120);
        shot(&mut h, &format!("mix-{name}"));
        for r in [Role::TEXT, Role::LINK, Role::EDIT, Role::FLOW] {
            assert!(contrast(role(r), theme::BG()) >= 4.49, "{name} {r:?}");
        }
    }
}

// ----------------------------------------------------------- Several windows

type Two = desk::Two<App>;

/// A desktop whose windows can be looked at.
struct Screens {
    two: Two,
    card: RenderState,
    /// What each window showed last.
    shown: Rc<RefCell<BTreeMap<u64, egui::FullOutput>>>,
}

impl Screens {
    fn new(key: &str) -> Self {
        let ctx = egui::Context::default();
        let card = create_render_state(card(), RendererOptions::PREDICTABLE);
        let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
        cc.wgpu_render_state = Some(card.clone());
        let mut app = App::new(&cc);
        app.settings.theme = key.into();
        let two = Two::over(ctx, app, |app, ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest()));
        let shown: Rc<RefCell<BTreeMap<u64, egui::FullOutput>>> = Rc::default();
        let (keep, on) = (shown.clone(), card.clone());
        two.desk.borrow_mut().see = Some(Box::new(move |w, mut out| {
            let mut r = on.renderer.write();
            for (id, images) in out.textures_delta.set.drain() {
                images.iter().for_each(|i| r.update_texture(&on.device, &on.queue, id, i));
            }
            out.textures_delta.free.drain().for_each(|id| r.free_texture(&id));
            if let Some(old) = keep.borrow_mut().insert(w, out) {
                old.drop_without_applying_deltas();
            }
        }));
        Self { two, card, shown }
    }

    fn rest(&mut self) {
        let start = Instant::now();
        self.two.step(40);
        while self.two.demo.busy() {
            assert!(start.elapsed().as_secs() < 60, "background work never finished");
            std::thread::sleep(Duration::from_millis(2));
            self.two.step(1);
        }
        self.two.step(60);
    }

    /// The backgrounds of the main window on their way to the card, without waiting for what comes back.
    /// Letters and lines are drawn by egui, which does not get over a lost card.
    fn send(&self) {
        let RenderState { device, queue, .. } = &self.card;
        let mut shapes = self.two.ctx.tessellate(self.shown.borrow()[&0].shapes.clone(), 1.0);
        shapes.retain(|s| matches!(s.primitive, egui::epaint::Primitive::Callback(_)));
        assert!(!shapes.is_empty());
        let screen = ScreenDescriptor { size_in_pixels: [1400, 900], pixels_per_point: 1.0 };
        let mut encoder = device.create_command_encoder(&Default::default());
        let before = self.card.renderer.write().update_buffers(device, queue, &mut encoder, &shapes, &screen);
        queue.submit(before.into_iter().chain([encoder.finish()]));
    }

    fn picture(&self, w: u64) -> RgbaImage {
        let (RenderState { device, queue, target_format, .. }, win) = (&self.card, self.two.win(w));
        let (ppp, [width, height]) = (win.scale * self.two.ctx.zoom_factor(), [win.size.x as u32, win.size.y as u32]);
        let screen = ScreenDescriptor { size_in_pixels: [width, height], pixels_per_point: ppp };
        let shapes = self.two.ctx.tessellate(self.shown.borrow()[&w].shapes.clone(), ppp);
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let to = device.create_texture(&wgpu::TextureDescriptor { label: None, size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: *target_format, usage, view_formats: &[] });
        let row = (width * 4).next_multiple_of(256);
        let out = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * height) as u64, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut r = self.card.renderer.write();
        let before = r.update_buffers(device, queue, &mut encoder, &shapes, &screen);
        let view = to.create_view(&Default::default());
        let ops = wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, ops, depth_slice: None })], ..Default::default() }).forget_lifetime();
        r.render(&mut pass, &shapes, &screen);
        drop(pass);
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
        encoder.copy_texture_to_buffer(to.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &out, layout }, size);
        queue.submit(before.into_iter().chain([encoder.finish()]));
        out.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = out.slice(..).get_mapped_range().unwrap().to_vec();
        RgbaImage::from_fn(width, height, |x, y| {
            let at = (y * row + x * 4) as usize;
            image::Rgba([bytes[at], bytes[at + 1], bytes[at + 2], 255])
        })
    }
}

/// Each window has its own background, and the theme changes in all of them.
#[test]
fn a_window_of_its_own_is_of_the_same_world() {
    for key in keys() {
        let mut s = Screens::new(key);
        s.two.demo.add(own());
        s.rest();
        let ctx = s.two.ctx.clone();
        for v in [View::Bytes, View::Strings] {
            s.two.demo.act(&ctx, Action::Reveal(v));
            s.two.step(20);
            s.two.demo.act(&ctx, Action::Panes(Do::Out));
            s.two.step(60);
        }
        s.rest();
        let others = s.two.others();
        assert_eq!(others.len(), 2, "{key}");
        for (w, name) in [(0, "main"), (others[0], "bytes"), (others[1], "strings")] {
            save(&s.picture(w), &format!("{key}-window-{name}"));
        }
        // It changes everywhere at once.
        let other = if key == "filings" { "horizon" } else { "filings" };
        s.two.demo.settings.theme = other.into();
        s.two.step(60);
        let ground = skin::find(other, "").roles[Role::BG as usize];
        for w in others {
            let i = s.picture(w);
            let most = i.pixels().filter(|p| (0..3).all(|c| p.0[c].abs_diff(ground[c]) < 28)).count();
            assert!(most * 2 > i.pixels().len(), "{key} to {other}: {most} of {}", i.pixels().len());
        }
    }
}

// ------------------------------------------------------------------ The card

/// A driver that is updated takes the graphics card away. What draws the background must live with that.
#[test]
fn a_lost_card_is_no_crash() {
    for key in keys() {
        let mut s = Screens::new(key);
        s.two.step(20);
        s.picture(0);
        s.card.device.destroy();
        for next in keys() {
            s.two.demo.settings.theme = next.into();
            for _ in 0..30 {
                s.two.step(1);
                s.send();
            }
        }
    }
}
