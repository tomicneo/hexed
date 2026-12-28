//! Filings in the real app: pictures to be looked at in `shots/filings/`, and what must hold of its field.
mod common;
mod window;
use eframe::{egui_wgpu::{WgpuSetup, WgpuSetupCreateNew}, wgpu::DeviceType};
use hexed::ui::{
    moments::{self, Moment},
    stage::{self, Frame},
    theme::{Role, contrast, role},
    themes::skin,
};
use window::*;

/// The graphics card, if there is one: there are many pictures to draw.
fn card() -> WgpuSetup {
    let mut s = WgpuSetupCreateNew::without_display_handle();
    s.native_adapter_selector = Some(Arc::new(|all, _| {
        let rank = |t| [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu].iter().position(|k| *k == t).unwrap_or(2);
        all.iter().min_by_key(|a| rank(a.get_info().device_type)).cloned().ok_or("nothing to draw with".into())
    }));
    WgpuSetup::CreateNew(s)
}

fn started(size: [f32; 2]) -> H {
    Harness::builder().with_size(vec2(size[0], size[1])).with_step_dt(1.0 / 60.0).with_max_steps(1).allow_missing_glyphs().wgpu_setup(card()).build_eframe(|cc| {
        let mut a = App::new(cc);
        a.settings.theme = "filings".into();
        a
    })
}

fn themed(size: [f32; 2], with_file: bool) -> H {
    let mut h = started(size);
    if with_file {
        h.state_mut().add(own());
        settle(&mut h, 40);
        decorate(&mut h);
        // What the edit sets off begins with the next frame.
        settle(&mut h, 2);
    }
    // Until the last of it is over: that analysis has ended is an event as well.
    (0..150).for_each(|_| h.step());
    h
}

/// A caret, a selection, a bookmark, an edit, a difference and the next instruction.
fn decorate(h: &mut H) {
    let d = doc_mut(h);
    let entry = d.image.as_ref().unwrap().resolve("entry").unwrap();
    let len = d.len();
    d.view.jump(entry..entry + 1, false, len, 0.0);
    d.view.anchor = Some(entry + 5);
    d.view.cursor = entry + 44;
    d.bookmarks.push(hexed::ui::doc::Bookmark { start: entry + 80, end: entry + 100, name: "check licence".into() });
    d.write(entry + 110, &[0x90; 6], false, 0.0);
    d.differs = vec![entry + 130..entry + 139];
    d.next = Some(entry + 160);
}

fn picture(h: &mut H) -> image::RgbaImage {
    let mut i = h.render().expect("render");
    i.pixels_mut().for_each(|p| p.0[3] = 255);
    i
}

fn save(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots/filings").unwrap();
    picture(h).save(format!("shots/filings/{name}.png")).unwrap();
}

/// Twelve pictures of a part of the window, a tenth of a second apart, on one sheet.
fn series(h: &mut H, name: &str, part: Rect, shrink: u32, mut each: impl FnMut(&mut H, usize)) {
    let (x, y, w, t) = (part.left() as u32, part.top() as u32, part.width() as u32, part.height() as u32);
    let (sw, sh) = (w / shrink, t / shrink);
    let mut sheet = image::RgbaImage::from_pixel(sw * 4 + 12, sh * 3 + 8, image::Rgba([255, 0, 255, 255]));
    for i in 0..12 {
        each(h, i);
        let cut = image::imageops::crop_imm(&picture(h), x, y, w, t).to_image();
        let small = if shrink == 1 { cut } else { image::imageops::resize(&cut, sw, sh, image::imageops::FilterType::Triangle) };
        image::imageops::replace(&mut sheet, &small, ((i as u32 % 4) * (sw + 4)) as i64, ((i as u32 / 4) * (sh + 4)) as i64);
        (0..6).for_each(|_| h.step());
    }
    std::fs::create_dir_all("shots/filings").unwrap();
    sheet.save(format!("shots/filings/{name}.png")).unwrap();
}

fn command(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    (0..50).for_each(|_| h.step());
}

fn whole(size: [f32; 2]) -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(size[0], size[1]))
}

const SIZES: [[f32; 2]; 2] = [[1920.0, 1080.0], [1280.0, 800.0]];

#[test]
fn every_screen_has_its_picture() {
    for size in SIZES {
        let w = size[0];
        let mut h = themed(size, false);
        save(&mut h, &format!("start-{w}"));
        h.state_mut().settings.recent = ["C:/work/crackme.exe", "C:/work/firmware/router-2.4.bin", "D:/samples/packed.dll"].map(Into::into).into();
        h.event(Event::PointerMoved(pos2(w * 0.3, 260.0)));
        (0..120).for_each(|_| h.step());
        save(&mut h, &format!("recent-{w}"));
        h.state_mut().settings.reduce_motion = true;
        (0..4).for_each(|_| h.step());
        save(&mut h, &format!("still-{w}"));

        let mut h = themed(size, true);
        save(&mut h, &format!("bytes-{w}"));
        for (name, cmd) in [("palette", Cmd::Palette), ("picker", Cmd::Preferences), ("goto", Cmd::Goto)] {
            command(&mut h, cmd);
            save(&mut h, &format!("{name}-{w}"));
            h.key_press(Key::Escape);
            (0..30).for_each(|_| h.step());
        }
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Open("C:/there/is/no/such/file.exe".into()));
        command(&mut h, Cmd::Copy);
        (0..30).for_each(|_| h.step());
        save(&mut h, &format!("notes-{w}"));
    }
}

#[test]
fn every_moment_has_its_series() {
    let size = SIZES[1];
    let mut h = themed(size, true);
    for (m, name) in [(Moment::Save, "save"), (Moment::Fail, "fail"), (Moment::Edit, "edit"), (Moment::Jump, "jump"), (Moment::Break, "break"), (Moment::Step, "step"), (Moment::Crash, "crash"), (Moment::Open(0.0), "open"), (Moment::Open(1.0), "read"), (Moment::Exit, "exit"), (Moment::Search(0.5), "search")] {
        let ctx = h.ctx.clone();
        series(&mut h, &format!("moment-{name}"), Rect::from_min_max(pos2(344.0, 230.0), pos2(934.0, 600.0)), 1, |h, i| {
            match m {
                Moment::Search(_) if i < 9 => moments::tell(&ctx, Moment::Search(i as f32 / 8.0)),
                Moment::Jump if i == 0 => {
                    let d = doc_mut(h);
                    let (len, at) = (d.len(), d.view.cursor);
                    d.view.jump(at + 0x91..at + 0x92, false, len, 0.0);
                }
                _ if i == 0 => moments::tell(&ctx, m),
                _ => {}
            }
            if i == 0 {
                h.step();
                h.step();
            }
        });
        (0..90).for_each(|_| h.step());
    }
}

#[test]
fn the_start_screen_has_its_series() {
    let size = SIZES[1];
    let mut h = started(size);
    series(&mut h, "start-arrives", whole(size), 2, |_, _| {});
    series(&mut h, "start-pointer", whole(size), 2, |h, i| {
        if i < 6 {
            h.event(Event::PointerMoved(pos2(300.0 + 130.0 * i as f32, 200.0 + 60.0 * i as f32)));
        }
    });
}

/// The worst that a text in this colour gets behind it, next to where it is written.
fn worst(h: &mut H, text: Role, around: &[Rect]) -> f32 {
    let i = picture(h);
    let mut least = f32::MAX;
    for r in around {
        for (x, y) in (r.top() as u32..r.bottom() as u32).flat_map(|y| (r.left() as u32..r.right() as u32).map(move |x| (x, y))) {
            let [red, green, blue, _] = i.get_pixel(x, y).0;
            least = least.min(contrast(role(text), egui::Color32::from_rgb(red, green, blue)));
        }
    }
    least
}

/// Left and right of a text, close to it.
fn beside(r: Rect) -> [Rect; 2] {
    [r.translate(vec2(-r.width() - 1.0, 0.0)), r.translate(vec2(r.width() + 1.0, 0.0))].map(|b| b.intersect(r.expand(9.0)))
}

#[test]
fn filings_leave_room_for_what_is_written() {
    let mut h = themed(SIZES[1], false);
    h.event(Event::PointerMoved(pos2(520.0, 470.0)));
    (0..120).for_each(|_| h.step());
    let button = h.get_by_label("Open file").rect();
    assert!(worst(&mut h, Role::FAINT, &beside(button)) > 4.0, "the start screen");

    let mut h = themed(SIZES[1], true);
    bring(&mut h, Panel::Search);
    settle(&mut h, 60);
    let title = h.get_by_label("Find bytes, text or values").rect();
    let clean = contrast(role(Role::FAINT), role(Role::BG));
    let least = worst(&mut h, Role::FAINT, &beside(title));
    assert!((3.0..clean - 0.01).contains(&least), "in an empty panel: {least}, {clean} on clean paper");
}

/// The field beside the bytes, where nothing else is drawn.
fn field(h: &mut H) -> image::RgbaImage {
    image::imageops::crop_imm(&picture(h), 730, 90, 120, 390).to_image()
}

fn apart(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    a.pixels().zip(b.pixels()).filter(|(a, b)| a.0[0].abs_diff(b.0[0]) > 8).count()
}

#[test]
fn the_still_picture_is_the_field_at_rest() {
    let mut h = themed(SIZES[1], true);
    let rest = field(&mut h);
    let inked = rest.pixels().filter(|p| p.0[0] < 0xE0).count();
    assert!(inked > 1000, "there is a field: {inked}");
    h.state_mut().settings.reduce_motion = true;
    (0..4).for_each(|_| h.step());
    assert_eq!(apart(&rest, &field(&mut h)), 0);
}

#[test]
fn the_field_stays_while_something_else_is_typed_into() {
    let mut h = themed(SIZES[1], true);
    let before = field(&mut h);
    command(&mut h, Cmd::Find);
    (0..120).for_each(|_| h.step());
    assert_eq!(apart(&before, &field(&mut h)), 0);
}

/// Somebody works in a file already when it has been read.
#[test]
fn filings_are_strewn_for_a_new_file_only() {
    let mut h = themed(SIZES[1], true);
    let inked = |i: image::RgbaImage| i.pixels().filter(|p| p.0[0] < 0xE0).count();
    let rest = inked(field(&mut h));
    for (what, strewn) in [(Moment::Open(1.0), false), (Moment::Open(0.0), true)] {
        moments::tell(&h.ctx, what);
        (0..3).for_each(|_| h.step());
        let now = inked(field(&mut h));
        assert_eq!(now < rest / 2, strewn, "{now} of {rest} for {what:?}");
        (0..150).for_each(|_| h.step());
    }
}

/// A real program: stopped, running, stepping and crashed.
#[test]
#[cfg(all(windows, target_arch = "x86_64"))]
fn a_debugged_program_has_its_pictures() {
    use common::{WIDE, launch};
    for size in SIZES {
        let w = size[0];
        let mut h = started(size);
        h.state_mut().add(Buffer::open(&WIDE.path).unwrap());
        settle(&mut h, 40);
        let image = doc(&h).image.clone().unwrap();
        let start = |h: &mut H, stop: Option<&str>, arguments: &str| {
            if let Some(name) = stop {
                let at = image.va_to_offset(image.base + WIDE.exports[name]).unwrap();
                go(h, at..at + 1);
                h.key_press(Key::F9);
                h.run_steps(3);
            }
            let path = doc(h).buffer.path.clone().unwrap();
            h.state_mut().settings.launches.insert(path, launch(&WIDE, arguments));
            // The controls of the last run are put away, since F5 would do that one again.
            if h.state().debug.view().is_some() {
                command(h, Cmd::DebugStop);
                settle(h, 10);
            }
            h.key_press(Key::F5);
            settle(h, 40);
            h.key_press(Key::Enter);
            h.run_steps(3);
        };
        let until = |h: &mut H, done: &dyn Fn(&hexed::dbg::View) -> bool| {
            let since = std::time::Instant::now();
            while !h.state().debug.view().is_some_and(|v| done(&v)) {
                assert!(since.elapsed() < common::LIMIT, "{:?}", h.state().messages());
                std::thread::sleep(std::time::Duration::from_millis(2));
                h.step();
            }
        };
        start(&mut h, Some("counted"), "calls");
        until(&mut h, &|v| v.stopped());
        settle(&mut h, 90);
        save(&mut h, &format!("stopped-{w}"));
        if w < 1300.0 {
            series(&mut h, "real-steps", whole(size), 2, |h, i| {
                if i % 3 == 0 {
                    let ctx = h.ctx.clone();
                    h.state_mut().run(&ctx, Cmd::StepInto);
                }
            });
        }
        command(&mut h, Cmd::DebugStop);
        settle(&mut h, 40);
        start(&mut h, None, "crash");
        until(&mut h, &|v| v.stopped());
        series(&mut h, &format!("real-crash-{w}"), whole(size), 2, |_, _| {});
        save(&mut h, &format!("crashed-{w}"));
        command(&mut h, Cmd::DebugStop);
        settle(&mut h, 40);
        h.state_mut().debug.breakpoints.clear();
        start(&mut h, None, "wait");
        until(&mut h, &|v| v.alive());
        series(&mut h, &format!("real-run-{w}"), whole(size), 2, |h, i| h.event(Event::PointerMoved(pos2(600.0 + i as f32, 300.0))));
        save(&mut h, &format!("running-{w}"));
        command(&mut h, Cmd::DebugStop);
        settle(&mut h, 40);
    }
}

/// Nothing but the background, a few times over each other.
struct Layers(usize, f32);

impl eframe::App for Layers {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let (rect, world) = (ui.ctx().content_rect(), skin::find("filings", "").world);
        self.1 += 0.01;
        for i in 0..self.0 {
            // While a program runs and everything happens at once there is most to work out.
            let mut f = Frame { size: rect.size().into(), tau: self.1, state: 2.0, energy: 1.0, ..Default::default() };
            f.set_colors();
            for k in 0..6 {
                f.rooms[k] = [0.0, 0.0, rect.width(), rect.height()];
                f.weights[k] = 1.0;
                f.events[k] = [900.0, 700.0, 300.0, 200.0, (k + 1) as f32, 0.2, 1.0, 1.0];
            }
            stage::draw(ui.painter(), rect, world, f, Id::unique(("layer", i)));
        }
    }
}

/// What one more background costs: that leaves out what fetching the picture takes, and the window.
/// `cargo test --test ui_theme_filings what_the_field_costs -- --ignored --nocapture`
#[test]
#[ignore = "measures time, so it wants the machine for itself"]
fn what_the_field_costs() {
    let mut h = Harness::builder().with_size(vec2(2560.0, 1440.0)).with_step_dt(1.0 / 60.0).with_max_steps(1).wgpu_setup(card()).build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        stage::install(cc);
        Layers(1, 0.0)
    });
    let (few, many) = (1, 13);
    let mut least = [f32::MAX; 2];
    for _ in 0..25 {
        for (n, least) in [few, many].into_iter().zip(&mut least) {
            h.state_mut().0 = n;
            h.step();
            let t = Instant::now();
            h.render().unwrap();
            *least = least.min(t.elapsed().as_secs_f32() * 1000.0);
        }
    }
    println!("{few}: {:.2} ms, {many}: {:.2} ms, so one is {:.2} ms", least[0], least[1], (least[1] - least[0]) / (many - few) as f32);
}
