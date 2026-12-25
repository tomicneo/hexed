//! The theme Thin section. PNGs go to `shots/themes/thin-*.png`.
mod window;
use hexed::ui::{
    stage::{self, Frame},
    theme::{Role, contrast, rgb, with},
    themes::{
        World,
        skin::{self, Own},
        thin::{Thin, light, shown},
    },
};
use eframe::egui::{Color32, Rgba, Vec2};
use window::*;

/// The colours that a mineralogist knows by heart, among them those of the first order.
#[test]
fn crystals_have_the_colours_of_their_thickness() {
    for (nm, right) in [(259.0, 0xFFF9ED), (430.0, 0xF2A000), (551.0, 0x7000AE), (664.0, 0x00AAF8), (826.0, 0xF1FB78), (1050.0, 0xF625D6), (1258.0, 0x00DCA4)] {
        let (is, right) = (shown(light(nm)), rgb(right));
        assert!((0..3).all(|c| is[c].abs_diff(right[c]) <= 6), "{nm} nm is {is:?} and not {right:?}");
    }
    assert_eq!(shown(light(0.0)), Color32::BLACK);
}

fn picture(h: &mut H) -> image::RgbaImage {
    h.render().expect("render")
}

/// Crystals grow around what is written on the start screen, whatever the size of the window.
#[test]
fn the_start_screen_stands_in_the_melt() {
    for size in [[1280.0, 800.0], [820.0, 560.0], [560.0, 420.0], [420.0, 300.0], [380.0, 240.0]] {
        for recent in [false, true] {
            let mut h = Harness::builder().with_size(Vec2::from(size)).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
            if recent {
                h.state_mut().settings.recent = (0..5).map(|i| format!("C:/samples/quite-a-long-name-for-a-file-{i}.exe").into()).collect::<Vec<_>>().into();
            }
            let mut on = |background: Option<&str>| {
                let mut s = Settings::default();
                skin::change(&mut s, Own { base: "thin".into(), background: background.map(Into::into), ..Default::default() });
                (h.state_mut().settings.theme, h.state_mut().settings.themes) = (s.theme, s.themes);
                (0..60).for_each(|_| h.step());
                picture(&mut h)
            };
            let (bare, full) = (on(Some("none")), on(None));
            let written = |x: u32, y: u32| bare.get_pixel(x, y).0[..3].iter().any(|v| *v > 40);
            let mut worst = 21.0f32;
            for y in (48..bare.height() - 6).step_by(2) {
                for x in (60..bare.width() - 6).step_by(2) {
                    // Next to something written, but not on it.
                    if !written(x, y) && [(4, 0), (0, 4)].iter().any(|(i, j)| written(x + i, y + j) || written(x - i, y - j)) {
                        let p = full.get_pixel(x, y).0;
                        worst = worst.min(contrast(Thin.spec().roles[Role::DIM as usize], Color32::from_rgb(p[0], p[1], p[2])));
                    }
                }
            }
            println!("{size:?} {recent}: {worst:.1}");
            assert!(worst >= 4.5, "{size:?} with files {recent}: {worst:.2}");
        }
    }
}

/// A window that only shows the background.
struct Bare(Option<Frame>);
impl eframe::App for Bare {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if let Some(f) = &self.0 {
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(f.size[0], f.size[1]));
            stage::draw(ui.painter(), rect, &Thin, f.clone(), Id::unique("bare"));
        }
    }
}

const SIZE: [f32; 2] = [240.0, 160.0];

fn bare() -> Harness<'static, Bare> {
    Harness::builder().with_size(Vec2::from(SIZE)).wgpu().build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        stage::install(cc);
        Bare(None)
    })
}

/// The picture of a second and more, `set` to the seconds since something began.
fn film(h: &mut Harness<'static, Bare>, weight: f32, set: impl Fn(&mut Frame, f32)) -> Vec<image::RgbaImage> {
    let mut frame = |i: u32| {
        let t = i as f32 / 30.0;
        let mut f = Frame { size: SIZE, tau: 12.0 + t, ..Default::default() };
        with(&skin::find("thin", ""), || f.set_colors());
        f.rooms[0] = [0.0, 0.0, SIZE[0], SIZE[1]];
        (f.weights[0], f.dense[0]) = (weight, 0.35);
        set(&mut f, t);
        h.state_mut().0 = Some(f);
        h.step();
        h.render().expect("render")
    };
    (0..40).map(&mut frame).collect()
}

/// Every moment, seen where it is brightest.
fn moments() -> Vec<(&'static str, Box<dyn Fn(&mut Frame, f32)>)> {
    let (at, from) = ([80.0, 90.0], [180.0, 40.0]);
    let event = move |kind: f32| move |f: &mut Frame, t: f32| (f.events[0], f.energy) = ([at[0], at[1], from[0], from[1], kind, t, 1.0, 1.0], 1.0);
    let state = |state: f32| move |f: &mut Frame, t: f32| (f.state, f.since) = (state, t);
    vec![
        ("open", Box::new(event(1.0))),
        ("save", Box::new(event(3.0))),
        ("fail", Box::new(event(4.0))),
        ("run", Box::new(state(2.0))),
        ("exit", Box::new(state(3.0))),
        ("break", Box::new(move |f, t| (state(1.0)(f, t), event(10.0)(f, t)).0)),
        ("crash", Box::new(move |f, t| (state(4.0)(f, t), event(11.0)(f, t)).0)),
    ]
}

/// How often this goes from dark to bright and back by a tenth of white or more.
fn flashes(light: impl Iterator<Item = f32>) -> u32 {
    let (mut turns, mut low, mut high, mut up) = (0, f32::MAX, f32::MIN, None);
    for l in light {
        (low, high) = (low.min(l), high.max(l));
        if up != Some(true) && l > low + 0.1 {
            (up, high, turns) = (Some(true), l, turns + 1);
        } else if up != Some(false) && l < high - 0.1 {
            (up, low, turns) = (Some(false), l, turns + 1);
        }
    }
    turns / 2
}

#[test]
fn no_crystal_flickers() {
    let mut h = bare();
    for (name, set) in moments() {
        let film = film(&mut h, 1.0, set);
        let light = |x: u32, y: u32| film.iter().map(move |i| Rgba::from(Color32::from_rgb(i[(x, y)][0], i[(x, y)][1], i[(x, y)][2])).intensity());
        let all: Vec<_> = (0..SIZE[1] as u32).step_by(4).flat_map(|y| (0..SIZE[0] as u32).step_by(4).map(move |x| (x, y))).collect();
        let most = all.iter().map(|&(x, y)| flashes(light(x, y))).max().unwrap();
        println!("{name}: {most}");
        assert!(most <= 3, "{name} flashes {most} times");
    }
}

/// Crystals that have melted behind a program that runs grow again where it stops, and nothing is left of
/// them once it has ended but a trace.
#[test]
fn a_program_melts_and_freezes_the_section() {
    let mut h = bare();
    let sum = |i: &image::RgbaImage| i.pixels().map(|p| p.0[..3].iter().map(|v| *v as u64).sum::<u64>()).sum::<u64>();
    let run = film(&mut h, 1.0, |f, t| (f.state, f.since) = (2.0, t));
    assert!(sum(&run[39]) * 10 < sum(&run[0]), "{} of {}", sum(&run[39]), sum(&run[0]));
    let end = film(&mut h, 1.0, |f, t| (f.state, f.since) = (3.0, t));
    assert!((2..12).contains(&(sum(&end[0]) / sum(&end[39]))), "{} of {}", sum(&end[39]), sum(&end[0]));
    // What has crashed is grey.
    let crash = film(&mut h, 1.0, |f, t| (f.state, f.since) = (4.0, t));
    assert!(crash[39].pixels().all(|p| p.0[0].abs_diff(p.0[2]) < 40));
}

/// A window that draws the background this often in every frame.
struct Often(Frame, usize);
impl eframe::App for Often {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(self.0.size[0], self.0.size[1]));
        for _ in 0..self.1 {
            // Another angle, or it would be the picture that is there already.
            self.0.tau += 0.1;
            stage::draw(ui.painter(), rect, &Thin, self.0.clone(), Id::unique("often"));
        }
    }
}

/// Prints how long the graphics card takes for the background alone:
/// `cargo test --test ui_theme_thin what_it_costs -- --ignored --nocapture`
#[test]
#[ignore = "measures time, so it wants the machine for itself"]
fn what_it_costs() {
    use eframe::{egui_wgpu::{WgpuSetup, WgpuSetupCreateNew}, wgpu::DeviceType};
    let size = [2560.0, 1440.0];
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.native_adapter_selector = Some(Arc::new(|all, _| all.iter().find(|a| a.get_info().device_type == DeviceType::DiscreteGpu).or(all.first()).cloned().ok_or("no graphics card".into())));
    let mut h = Harness::builder().with_size(Vec2::from(size)).wgpu_setup(WgpuSetup::CreateNew(setup)).build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        stage::install(cc);
        let mut f = Frame { size, tau: 12.0, ..Default::default() };
        with(&skin::find("thin", ""), || f.set_colors());
        f.rooms[0] = [0.0, 0.0, size[0], size[1]];
        (f.weights[0], f.dense[0]) = (1.0, 0.35);
        Often(f, 1)
    });
    for (name, state, kind) in [("at rest", 0.0, 0.0), ("running", 2.0, 0.0), ("opened", 0.0, 1.0), ("breakpoint", 1.0, 10.0), ("crashed", 4.0, 11.0)] {
        let f = &mut h.state_mut().0;
        (f.state, f.since) = (state, 0.3);
        f.events[0] = [900.0, 700.0, 300.0, 200.0, kind, 0.3, 1.0, 1.0];
        let mut time = |n: usize| {
            h.state_mut().1 = n;
            // The shortest, since all that disturbs makes it longer.
            (0..15).map(|_| {
                h.step();
                let start = Instant::now();
                h.render().unwrap();
                start.elapsed().as_secs_f32() * 1000.0
            }).fold(f32::MAX, f32::min)
        };
        let (one, many) = (time(1), time(61));
        println!("{name}: {:.2} ms, at most {:.2}", (many - one) / 60.0, many / 61.0);
    }
}
