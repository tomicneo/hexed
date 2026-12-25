//! Every theme in the real app: what can be read, what is drawn when, changing from one to another, and
//! the user's own. A new theme is covered by being in `themes::ALL`.
mod window;
use eframe::egui::{Color32, Context};
use hexed::ui::{
    anim, moments::{self, Moment}, stage::{self, Frame, Scene}, theme::{ByteColors, Role::{self, *}, contrast, mix, role},
    themes::{ALL, Caret, Mark, Under, Wash, Weight, World, skin::{self, Own}},
};
use window::*;

type Roles = [Color32; theme::ROLES];

fn keys() -> impl Iterator<Item = &'static str> {
    ALL.into_iter().map(|w| w.spec().key)
}

fn on(ground: Color32, wash: Color32) -> Color32 {
    ground.blend(wash)
}

/// The app in a theme, with a file and somebody in front of it.
fn themed(key: &str, with_file: bool) -> H {
    let mut h = blank([1280.0, 800.0]);
    h.state_mut().settings.theme = key.into();
    if with_file {
        h.state_mut().add(own());
    }
    settle(&mut h, 40);
    h
}

fn save(h: &mut H, name: &str) -> image::RgbaImage {
    std::fs::create_dir_all("shots/themes").unwrap();
    let i = h.render().expect("render");
    i.save(format!("shots/themes/{name}.png")).unwrap();
    i
}

fn command(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    h.step();
}

fn key(h: &mut H, k: Key) {
    h.key_press(k);
    h.step();
}

// ------------------------------------------------------------------ Colours

/// What cannot be read, in a theme of these colours.
fn unreadable(name: &str, all: &Roles, solid: bool) -> Vec<String> {
    let of = |r: Role| all[r as usize];
    let mut bad = vec![];
    let mut need = |what: String, a: Color32, b: Color32, least: f32| {
        let is = contrast(a, b);
        if is < least - 0.005 {
            bad.push(format!("{name}: {what} {is:.2} instead of {least}"));
        }
    };
    let bytes = [ASCII, CONTROL, HIGH, FF, PLAIN, LOW, MID, TOP];
    let words = [FLOW, REGISTER, NUMBER, NAME, QUOTE];
    for g in [BG, RAISED, HOVER, LIMIT] {
        for r in [TEXT, DIM, LINK, WARN, ERROR, EDIT, MOVED].into_iter().chain(bytes).chain(words) {
            need(format!("{r:?} on {g:?}"), of(r), of(g), 4.5);
        }
        for r in [FAINT, ZERO, SIGN, COMMENT] {
            need(format!("{r:?} on {g:?}"), of(r), of(g), 3.0);
        }
    }
    for w in [SELECT, DIFF, HIT, FOUND, MARK, NEAR, NEXT_ROW] {
        let ground = on(of(BG), of(w));
        let lit = |r: Role, t: f32| if w == SELECT { mix(of(r), of(LOUD), t) } else { of(r) };
        need(format!("TEXT on {w:?}"), of(TEXT), ground, 4.5);
        need(format!("EDIT on {w:?}"), lit(EDIT, 0.45), ground, 4.5);
        for r in words {
            need(format!("{r:?} on {w:?}"), of(r), ground, if matches!(w, SELECT | FOUND) { 3.0 } else { 4.5 });
        }
        for r in bytes {
            need(format!("{r:?} on {w:?}"), lit(r, 0.75), ground, if w == FOUND { 3.0 } else { 4.5 });
        }
        for r in [ZERO, FAINT] {
            need(format!("{r:?} on {w:?}"), mix(of(r), of(LOUD), if w == SELECT { 0.75 } else { 0.35 }), ground, 3.0);
        }
    }
    let caret = if solid { of(HERE) } else { mix(of(BG), mix(of(A0), of(A1), 0.5), 0.38) };
    for (a, plate) in [(ON_PRESS, of(PRESS)), (ON_HERE, caret), (ON_ERROR, of(ERROR)), (ON_WARN, of(WARN))] {
        need(format!("{a:?}"), of(a), plate, 4.5);
    }
    for (r, least) in [(STOP, 3.0), (NEXT, 3.0), (HERE, 3.0), (CLOSE, 1.3), (LINE_STRONG, 1.3)] {
        need(format!("the shape {r:?}"), of(r), of(BG), least);
    }
    bad
}

#[test]
fn everything_can_be_read_in_every_theme() {
    let bad: Vec<String> = ALL.iter().flat_map(|w| unreadable(w.spec().key, &w.spec().roles, w.spec().solid)).collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Whatever accents somebody picks.
#[test]
fn everything_can_be_read_with_any_accent() {
    for key in keys() {
        for accent in [0x000000, 0xFFFFFF, 0xFF0000, 0x0000FF, 0x00FF00, 0x808080].map(theme::rgb) {
            let mut s = Settings::default();
            skin::change(&mut s, Own { base: key.into(), accent: Some(accent), second: Some(accent), ..Default::default() });
            let skin = skin::find(&s.theme, &s.themes);
            let of = |r: Role| skin.roles[r as usize];
            let plain = skin::find(key, "");
            for (r, _) in skin.world.spec().follows.iter().filter(|f| matches!(f.0, LINK | EDIT | MOVED | FLOW | NAME | NUMBER | YOURS)) {
                for g in [BG, RAISED, HOVER] {
                    assert!(contrast(of(*r), of(g)) >= 4.49, "{key} {accent:?} {r:?} on {g:?}: {}", contrast(of(*r), of(g)));
                }
            }
            for r in [STOP, HERE, NEXT] {
                assert!(contrast(of(r), of(BG)) >= 2.99, "{key} {accent:?} {r:?}");
            }
            assert!(contrast(of(ON_PRESS), of(PRESS)) >= 4.49, "{key} {accent:?} main button");
            let caret = if skin.world.spec().solid { of(HERE) } else { mix(of(BG), mix(of(A0), of(A1), 0.5), 0.38) };
            assert!(contrast(of(ON_HERE), caret) >= 4.49, "{key} {accent:?} caret {}", contrast(of(ON_HERE), caret));
            assert_eq!((of(BG), of(TEXT)), (plain.roles[0], plain.roles[TEXT as usize]));
        }
    }
}

#[test]
fn horizon_has_no_hue() {
    let w = hexed::ui::themes::find("horizon").unwrap();
    assert!(w.spec().roles.iter().all(|c| c.r() == c.g() && c.g() == c.b()));
    for with_file in [false, true] {
        let mut h = themed("horizon", with_file);
        let i = save(&mut h, if with_file { "horizon-bytes" } else { "horizon-start" });
        let hued = i.pixels().filter(|p| p.0[0].abs_diff(p.0[1]).max(p.0[1].abs_diff(p.0[2])) > 1).count();
        // The mark of the program has its own colours nowhere but in the icon of the window.
        assert_eq!(hued, 0, "with a file: {with_file}");
    }
}

/// What colour says is also said by form or brightness. Everything a byte or a line can be is drawn at the
/// same place and compared in grey.
#[test]
fn every_state_can_be_told_without_colour() {
    let on = Mark::Breakpoint { on: true, logs: false, conditional: false };
    let cell = |p: &egui::Painter, r: Rect, i: usize| {
        let w = theme::world();
        let mut text = theme::TEXT();
        let caret = |insert, other| Caret { rect: r, other, insert, digit: None, focused: true, trail: egui::Vec2::ZERO, left: &[] };
        let wash = |k| w.wash(p, k, &[(r, [4.0; 4])]);
        match i {
            1 => {
                w.caret(p, &caret(false, false));
                text = theme::ON_HERE();
            }
            2 => w.caret(p, &caret(true, false)),
            3 => wash(Wash::Select { strong: true, over: Some(r.y_range()) }),
            4 => {
                w.under(p, Under::Edited, r);
                text = theme::EDIT();
            }
            5 => {
                wash(Wash::Changed);
                w.under(p, Under::Moved { age: 0, up: None }, r);
                text = theme::MOVED();
            }
            6 => wash(Wash::Diff),
            7 => wash(Wash::Hit),
            8 => wash(Wash::Found),
            9 => {
                wash(Wash::Mark);
                w.under(p, Under::Bookmark, r);
            }
            _ => {}
        }
        p.text(r.center(), egui::Align2::CENTER_CENTER, "4D", theme::mono(13.5), text);
    };
    let mark = |p: &egui::Painter, r: Rect, i: usize| {
        let at = r.center();
        let w = theme::world();
        let _ = match i {
            1 => w.mark(p, at, on),
            2 => w.mark(p, at, Mark::Breakpoint { on: false, logs: false, conditional: false }),
            3 => w.mark(p, at, Mark::Breakpoint { on: true, logs: false, conditional: true }),
            4 => w.mark(p, at, Mark::Breakpoint { on: true, logs: true, conditional: false }),
            5 => w.mark(p, at + vec2(4.0, 0.0), Mark::Next(vec2(8.0, 9.0))),
            6 => w.mark(p, at + vec2(4.0, 0.0), Mark::Then(vec2(8.0, 9.0))),
            _ => {}
        };
    };
    let names = [["plain", "caret", "inserting", "selected", "edited", "changed", "differs", "match", "the match", "bookmark"].as_slice(), &["nothing", "breakpoint", "off", "conditional", "logs", "next", "then"]];
    let mut bad = vec![];
    for key in keys() {
        let skin = skin::find(key, "");
        let mut h = Harness::builder().with_size(vec2(400.0, 80.0)).with_pixels_per_point(1.5).allow_missing_glyphs().wgpu().build_ui(move |ui| {
            theme::install(ui.ctx());
            theme::with(&skin, || {
                ui.painter().rect_filled(ui.ctx().content_rect(), 0, theme::BG());
                for i in 0..10 {
                    cell(ui.painter(), Rect::from_min_size(pos2(8.0 + 40.0 * i as f32, 8.0), vec2(24.0, 24.0)), i);
                    mark(ui.painter(), Rect::from_min_size(pos2(8.0 + 40.0 * i as f32, 48.0), vec2(24.0, 24.0)), i);
                }
            });
        });
        h.step();
        let picture = h.render().unwrap();
        std::fs::create_dir_all("shots/themes").unwrap();
        picture.save(format!("shots/themes/{key}-states.png")).unwrap();
        let grey = |x: u32, y: u32| {
            let p = picture.get_pixel(x, y).0;
            0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32
        };
        for (row, names) in names.iter().enumerate() {
            for a in 0..names.len() {
                for b in 0..a {
                    let differ = (0..60 * 54).filter(|i| {
                        let (x, y) = (i % 60, i / 60 + row as u32 * 60);
                        (grey(a as u32 * 60 + x, y) - grey(b as u32 * 60 + x, y)).abs() >= 32.0
                    });
                    let n = differ.count();
                    // The first theme looks as it always has, where four washes differ by their colour.
                    let washes = ["selected", "differs", "match", "the match"];
                    if n < 8 && !(key == "hexed" && washes.contains(&names[a]) && washes.contains(&names[b])) {
                        bad.push(format!("{key}: {} and {} differ in {n} pixels", names[a], names[b]));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

// --------------------------------------------------------------- Background

/// A window that only shows a scene.
struct Bare(Option<(&'static dyn World, Frame)>);
impl eframe::App for Bare {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if let Some((w, f)) = &self.0 {
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(f.size[0], f.size[1]));
            stage::draw(ui.painter(), rect, *w, f.clone(), Id::unique("bare"));
        }
    }
}

/// The picture of a scene on its own ground.
fn drawn(w: &'static dyn World, size: [f32; 2], set: impl FnOnce(&mut Frame)) -> image::RgbaImage {
    let mut h = Harness::builder().with_size(vec2(size[0].max(8.0), size[1].max(8.0))).wgpu().build_eframe(|cc| {
        theme::install(&cc.egui_ctx);
        stage::install(cc);
        Bare(None)
    });
    let mut f = Frame { size, ..Default::default() };
    theme::with(&skin::find(w.spec().key, ""), || f.set_colors());
    f.rooms[0] = [0.0, 0.0, size[0], size[1]];
    set(&mut f);
    h.state_mut().0 = Some((w, f));
    h.step();
    h.render().expect("render")
}

fn scene(w: &'static dyn World) -> Option<&'static stage::Wgsl> {
    if let Scene::Wgsl(s) = &w.spec().scene { Some(s) } else { None }
}

#[test]
fn every_background_draws_at_any_size() {
    for w in ALL {
        let Some(s) = scene(w) else { continue };
        for size in [[1.0, 1.0], [320.0, 200.0], [1440.0, 900.0]] {
            for events in [0, 16] {
                let start = Instant::now();
                let i = drawn(w, size, |f| {
                    f.weights[0] = 1.0;
                    f.tau = s.still;
                    all_events(f, events, size);
                });
                println!("{} {size:?} {events} events: {:?}, window and all", w.spec().key, start.elapsed());
                let first = *i.get_pixel(0, 0);
                if size[0] > 1000.0 {
                    let different = i.pixels().filter(|p| **p != first).count();
                    assert!(different > 2000, "{} is one flat colour", w.spec().key);
                }
            }
        }
    }
}

fn all_events(f: &mut Frame, n: usize, size: [f32; 2]) {
    for (i, e) in f.events.iter_mut().enumerate().take(n) {
        let at = |s: f32, k: usize| (s * (i * k % 16) as f32 / 16.0).floor();
        *e = [at(size[0], 5), at(size[1], 7), at(size[0], 3), at(size[1], 11), (i % 13 + 1) as f32, 0.02 * i as f32, 1.0, 1.0];
        f.energy = 1.5;
    }
}

/// Behind dense text nothing is brighter than the limit, on paper nothing darker, whatever happens.
#[test]
fn no_background_goes_beyond_its_limit_behind_text() {
    for w in ALL {
        let limit = w.spec().roles[LIMIT as usize];
        let light = theme::is_light(&w.spec().roles);
        for state in 0..5 {
            let i = drawn(w, [640.0, 400.0], |f| {
                (f.weights[0], f.dense[0], f.state, f.since) = (0.0, 1.0, state as f32, 0.2);
                all_events(f, 16, [640.0, 400.0]);
            });
            let beyond = i.pixels().filter(|p| (0..3).any(|c| if light { p.0[c] + 1 < limit[c] } else { p.0[c] > limit[c] + 1 })).count();
            assert_eq!(beyond, 0, "{} in state {state}, limit {limit:?}", w.spec().key);
        }
    }
}

// -------------------------------------------------------- When it is drawn

/// How long somebody would wait for the next frame.
fn wait(h: &H) -> Duration {
    h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

/// Frames that are asked for in this many seconds, as a window would draw them: one that is wanted later
/// comes later.
fn frames(h: &mut H, secs: f32) -> usize {
    let (mut n, mut left) = (0, secs);
    while left > 0.0 {
        let next = wait(h).as_secs_f32();
        if next >= left {
            break;
        }
        let dt = next.max(1.0 / 60.0);
        h.input_mut().time = Some(h.ctx.input(|i| i.time) + dt as f64);
        h.step();
        h.input_mut().time = None;
        left -= dt;
        n += 1;
    }
    n
}

fn touch(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.step();
}

#[test]
fn it_settles_and_then_draws_nothing() {
    for key in keys() {
        let mut h = themed(key, false);
        touch(&mut h, pos2(400.0, 300.0));
        let lively = frames(&mut h, 25.0);
        assert_eq!(frames(&mut h, 60.0), 0, "{key}: the start screen, after {lively} frames");
        // Thirty a second at most, and those of the pointer's light.
        assert!(lively < 25 * 34, "{key}: {lively} frames");
        // Somebody comes back.
        touch(&mut h, pos2(500.0, 300.0));
        assert!(frames(&mut h, 2.0) > 0, "{key}");

        let mut h = themed(key, true);
        touch(&mut h, pos2(400.0, 300.0));
        let few = frames(&mut h, 3.0);
        assert_eq!(frames(&mut h, 60.0), 0, "{key}: a working screen, after {few} frames");
    }
}

/// The look of the first theme costs nothing on a working screen: what happens there is shown without the
/// background, and soon over.
#[test]
fn the_first_theme_draws_no_frame_for_its_background_while_one_works() {
    let mut h = themed("hexed", true);
    touch(&mut h, pos2(400.0, 300.0));
    frames(&mut h, 3.0);
    let ctx = h.ctx.clone();
    // Lines and dots show a save for a quarter of a second, and nothing shows a step.
    for (what, most) in [(Moment::Save, 18), (Moment::Step, 2)] {
        moments::tell(&ctx, what);
        h.step();
        let n = frames(&mut h, 1.0);
        assert!(n <= most, "{what:?}: {n} frames");
        assert_eq!(frames(&mut h, 60.0), 0, "{what:?}");
    }
}

#[test]
fn without_focus_nothing_moves() {
    for key in keys() {
        let mut h = themed(key, false);
        touch(&mut h, pos2(400.0, 300.0));
        h.input_mut().focused = false;
        h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap().focused = Some(false);
        h.event(Event::WindowFocused(false));
        h.step();
        assert!(frames(&mut h, 30.0) < 12, "{key}");
    }
}

#[test]
fn reduced_motion_is_a_picture() {
    for key in keys() {
        let mut h = themed(key, false);
        h.state_mut().settings.reduce_motion = true;
        for _ in 0..4 {
            h.step();
        }
        assert_eq!(frames(&mut h, 30.0), 0, "{key}");
        let a = h.render().unwrap();
        for _ in 0..60 {
            h.step();
        }
        assert!(a == h.render().unwrap(), "{key} moved");
        // It is no empty one.
        let first = *a.get_pixel(a.width() / 2, 4);
        assert!(a.pixels().filter(|p| **p != first).count() > 4000, "{key}");
        let ctx = h.ctx.clone();
        moments::tell(&ctx, Moment::Save);
        assert!(moments::alive(&ctx).is_empty());
        assert!(anim::reduced());
    }
}

/// Somebody holds F10 down: nothing on screen may go bright and dark more than three times a second.
#[test]
fn nothing_flashes() {
    for key in keys() {
        let mut h = themed(key, false);
        let ctx = h.ctx.clone();
        let mut light = vec![];
        for i in 0..60 {
            moments::tell(&ctx, if i % 7 == 6 { Moment::Break } else { Moment::Step });
            h.step();
            h.step();
            if i % 2 == 0 {
                let i = h.render().unwrap();
                light.push(i.pixels().map(|p| p.0[..3].iter().map(|v| *v as f64).sum::<f64>()).sum::<f64>() / i.pixels().len() as f64 / 3.0);
            }
        }
        let (mut turns, mut last, mut up) = (0, light[0], None);
        for l in light {
            if (l - last).abs() > last.max(1.0) * 0.1 {
                if up.is_some_and(|u| u != (l > last)) {
                    turns += 1;
                }
                (up, last) = (Some(l > last), l);
            }
        }
        assert!(turns <= 6, "{key} turned {turns} times in two seconds");
    }
}

// ----------------------------------------------------------- Every state

#[test]
fn every_state_draws_in_every_theme() {
    for key in keys() {
        let mut h = themed(key, false);
        save(&mut h, &format!("{key}-start"));
        h.state_mut().add(own());
        settle(&mut h, 30);
        {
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
        }
        for colors in ByteColors::ALL {
            h.state_mut().settings.colors = colors;
            settle(&mut h, 4);
        }
        h.state_mut().settings.colors = ByteColors::Class;
        settle(&mut h, 30);
        save(&mut h, &format!("{key}-bytes"));
        // Everything that can happen, one after the other, in the middle of what came before.
        let ctx = h.ctx.clone();
        for m in Moment::ALL {
            moments::tell(&ctx, m);
            for _ in 0..3 {
                h.step();
            }
        }
        save(&mut h, &format!("{key}-moments"));
        for (name, cmd) in [("palette", Cmd::Palette), ("preferences", Cmd::Preferences), ("shortcuts", Cmd::Shortcuts)] {
            command(&mut h, cmd);
            for _ in 0..30 {
                h.step();
            }
            save(&mut h, &format!("{key}-{name}"));
            key_out(&mut h);
        }
        for panel in Panel::ALL {
            bring(&mut h, panel);
            settle(&mut h, 3);
        }
        for insert in [true, false] {
            h.state_mut().doc_mut().unwrap().view.insert = insert;
            settle(&mut h, 2);
        }
        for size in [[320.0, 240.0], [1920.0, 1080.0]] {
            h.set_size(vec2(size[0], size[1]));
            settle(&mut h, 4);
        }
    }
}

fn key_out(h: &mut H) {
    key(h, Key::Escape);
    for _ in 0..20 {
        h.step();
    }
}

/// Things stay where they are while the background does something, so a click meets what it was meant for.
#[test]
fn nothing_moves_away_from_the_pointer() {
    for key in keys() {
        let mut h = themed(key, true);
        let ctx = h.ctx.clone();
        let mut before = None;
        for m in [None].into_iter().chain(Moment::ALL.map(Some)) {
            if let Some(m) = m {
                moments::tell(&ctx, m);
            }
            for _ in 0..3 {
                h.step();
            }
            let now: Vec<_> = ["Open file", "Command palette", "Preferences", "Hex view"].iter().filter_map(|n| h.query_by_label(n)).map(|n| n.rect()).collect();
            assert!(now.len() >= 2);
            assert_eq!(*before.get_or_insert(now.clone()), now, "{key} {m:?}");
        }
        h.get_by_label("Preferences").click();
        settle(&mut h, 2);
        assert!(matches!(h.state().dialog, Some(Dialog::Preferences)), "{key}");
    }
}

// ------------------------------------------------------------------- Type

#[test]
fn all_weights_are_as_wide_as_each_other() {
    for key in keys() {
        let h = themed(key, false);
        theme::with(&skin::find(key, ""), || {
            let wide = [Weight::Thin, Weight::Normal, Weight::Strong, Weight::Heavy].map(|w| h.ctx.fonts_mut(|f| f.glyph_width(&theme::mono_in(w, 13.5), '0')));
            assert!(wide.iter().all(|x| (x - wide[0]).abs() < 0.02), "{key} {wide:?}");
            for font in [theme::ui(13.0), theme::ui(11.0), theme::aside(13.0), theme::mono(12.5)] {
                let size = font.size;
                let g = h.ctx.fonts_mut(|f| f.layout_no_wrap("one\ntwo".into(), font, Color32::WHITE));
                let apart = g.rows[1].pos.y - g.rows[0].pos.y;
                assert!(apart >= 1.19 * size, "{key}: rows {apart} apart at {size}");
            }
        });
    }
}

/// In some faces a 0 is as small as an o, and 0x10 no number any more.
#[test]
fn digits_are_as_high_as_each_other() {
    for key in keys() {
        let h = themed(key, false);
        theme::with(&skin::find(key, ""), || {
            for font in [theme::ui(13.0), theme::ui(11.0), theme::medium(13.0), theme::title(20.0), theme::aside(13.0)] {
                let high = |c: char| h.ctx.fonts_mut(|f| f.layout_no_wrap(c.into(), egui::FontId::new(80.0, font.family.clone()), Color32::WHITE)).mesh_bounds.height();
                let all: Vec<f32> = "0123456789".chars().map(high).collect();
                assert!(all.iter().all(|x| (x - all[0]).abs() < 6.0), "{key} {font:?}: {all:?}");
            }
        });
    }
}

/// Columns are laid out by the width of one digit, so a line of them has to be as long as they say.
#[test]
fn digits_are_as_wide_as_their_columns() {
    use hexed::ui::themes::Weight;
    for key in keys() {
        let h = themed(key, false);
        theme::with(&skin::find(key, ""), || {
            for font in [Weight::Thin, Weight::Normal, Weight::Strong, Weight::Heavy].map(|w| theme::mono_in(w, 13.5)) {
                let (one, all) = h.ctx.fonts_mut(|f| (f.glyph_width(&font, '0'), f.layout_no_wrap("0".repeat(16), font.clone(), Color32::WHITE).size().x));
                assert!((16.0 * one - all).abs() < 1.0, "{key} {font:?}: {one} and {all}");
            }
        });
    }
}

/// On a computer without the fonts of Windows.
#[test]
fn without_other_fonts_it_is_written_in_ours() {
    use hexed::ui::themes::faces;
    let ctx = Context::default();
    theme::install(&ctx);
    let nowhere = std::path::Path::new("C:/there/are/no/fonts/here");
    ctx.set_fonts(faces::definitions(Some(nowhere)));
    for key in keys() {
        ctx.run_ui(Default::default(), |ui| {
            theme::with(&skin::find(key, ""), || {
                for font in [theme::ui(13.0), theme::medium(12.0), theme::title(20.0), theme::aside(12.0), theme::word(34.0), theme::mono(13.0)] {
                    assert!(ui.fonts_mut(|f| f.has_glyphs(&font, "hexed 0F")), "{key}");
                }
            });
        })
        .drop_without_applying_deltas();
    }
}

// ---------------------------------------------------------------- Changing

#[test]
fn from_every_theme_to_every_other_also_when_interrupted() {
    let mut h = themed("hexed", true);
    let all: Vec<_> = keys().collect();
    for from in &all {
        for to in &all {
            for third in [None, Some(all[(all.iter().position(|k| k == to).unwrap() + 2) % all.len()])] {
                h.state_mut().settings.theme = from.to_string();
                for _ in 0..30 {
                    h.step();
                }
                h.state_mut().settings.theme = to.to_string();
                let legible = |h: &mut H, n: usize| {
                    for i in 0..n {
                        h.step();
                        let c = contrast(theme::TEXT(), theme::BG());
                        assert!(c >= 3.0, "{from} to {to}, then {third:?}, frame {i}: {c}");
                    }
                };
                legible(&mut h, 11);
                if let Some(t) = third {
                    h.state_mut().settings.theme = t.into();
                }
                legible(&mut h, 30);
                let end = skin::find(third.unwrap_or(to), "");
                assert_eq!(Role::ALL.map(role), end.roles, "{from} to {to}, then {third:?}");
                assert_eq!(theme::world().spec().key, end.world.spec().key);
            }
        }
    }
    // With reduced motion there is nothing in between.
    h.state_mut().settings.reduce_motion = true;
    h.state_mut().settings.theme = "filings".into();
    h.step();
    assert_eq!(theme::BG(), skin::find("filings", "").roles[0]);
    let _ = frames(&mut h, 3.0);
    assert_eq!(frames(&mut h, 30.0), 0);
}

#[test]
fn the_palette_shows_a_theme_before_it_is_kept() {
    let mut h = themed("horizon", true);
    let pass = |h: &mut H| (0..45).for_each(|_| h.step());
    command(&mut h, Cmd::Theme);
    pass(&mut h);
    assert_eq!(theme::world().spec().key, "horizon");
    key(&mut h, Key::ArrowDown);
    pass(&mut h);
    assert_eq!((theme::world().spec().key, h.state().settings.theme.as_str()), ("hexed", "horizon"));
    save(&mut h, "choosing");
    key(&mut h, Key::ArrowDown);
    pass(&mut h);
    assert_eq!(theme::BG(), skin::find("filings", "").roles[0]);
    key(&mut h, Key::Escape);
    pass(&mut h);
    assert_eq!((theme::world().spec().key, h.state().settings.theme.as_str()), ("horizon", "horizon"));

    command(&mut h, Cmd::Theme);
    pass(&mut h);
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::Enter);
    pass(&mut h);
    assert_eq!((theme::world().spec().key, h.state().settings.theme.as_str()), ("hexed", "hexed"));
    command(&mut h, Cmd::NextTheme);
    pass(&mut h);
    assert_eq!(h.state().settings.theme, "filings");
    let names: Vec<_> = hexed::ui::commands::all().into_iter().map(|d| d.name).collect();
    assert!((1..names.len()).all(|i| !names[..i].contains(&names[i])));
}

// ------------------------------------------------------------- Own themes

#[test]
fn own_themes_come_back_the_same() {
    let mut s = Settings::default();
    let own = Own {
        name: String::new(),
        base: "horizon".into(),
        accent: Some(theme::rgb(0x57C7FF)),
        second: Some(theme::rgb(0x3DDC97)),
        background: Some("filings".into()),
        strength: Some(0.5),
        motion: Some(0.25),
        face: Some("draper".into()),
        corners: Some(hexed::ui::themes::corners::Corners::Cut),
    };
    skin::change(&mut s, own.clone());
    assert_eq!((s.theme.as_str(), skin::running(&s)), ("", own.clone()));
    assert_eq!(skin::find(&s.theme, &s.themes).name, "Horizon, changed");
    skin::save_as(&mut s, "  Mine ");
    assert_eq!((s.theme.as_str(), skin::running(&s)), ("Mine", Own { name: "Mine".into(), ..own }));
    let k = skin::find("Mine", &s.themes);
    assert_eq!((k.world.spec().key, k.scene.unwrap().spec().key, k.faces.key, k.strength, k.motion), ("horizon", "filings", "draper", 0.5, 0.25));
    skin::save_as(&mut s, "mine");
    assert_eq!(s.theme, "mine 2");
    skin::save_as(&mut s, "Horizon");
    assert_eq!(s.theme, "Horizon 2");
    skin::back(&mut s);
    assert_eq!((s.theme.as_str(), skin::read(&s.themes).len()), ("horizon", 2));
}

#[test]
fn damaged_themes_cost_only_what_is_damaged() {
    for bad in ["", "{", "null", "7", "{\"name\":\"x\"}", "[7,null,[]]", "[[[["] {
        assert!(skin::read(bad).is_empty(), "{bad}");
        assert_eq!(skin::find("gone", bad).world.spec().key, "horizon");
    }
    let all = skin::read(
        r##"[{"name":"a","base":"nothing","accent":"#12","second":"red","background":"moon","strength":"much","motion":7,"type":"x","corners":"odd"},
            {"name":"a","base":"draper","accent":"#FF0000","strength":-3,"motion":0.5,"background":"none","corners":"cut"},
            {"name":"hexed","base":"thin"}, {"base":"thin"}, {"base":"filings"}, 5, {"name":"\u0000b\n"}]"##,
    );
    let names: Vec<_> = all.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["a", "a 2", "hexed 2", "", "b"]);
    assert_eq!(all[0], Own { name: "a".into(), base: "hexed".into(), motion: Some(1.0), ..Default::default() });
    let b = &all[1];
    assert_eq!((b.accent, b.strength, b.motion, b.background.as_deref()), (Some(Color32::RED), Some(0.0), Some(0.5), Some("none")));
    assert_eq!(all[3].base, "thin");
    let many = format!("[{}]", vec![r#"{"name":"n","base":"thin"}"#; 200].join(","));
    assert_eq!(skin::read(&many).len(), 64);
    // Settings from before there were themes.
    let s: Settings = Settings::default();
    assert_eq!((s.theme.as_str(), s.themes.as_str()), ("horizon", ""));
}

/// Every background goes with every palette, and none may leave its limit there either.
#[test]
fn any_background_with_any_palette() {
    let mut h = blank([900.0, 600.0]);
    for base in keys() {
        for background in keys().chain(["none"]) {
            let mut s = Settings::default();
            skin::change(&mut s, Own { base: base.into(), background: Some(background.into()).filter(|b| b != base), ..Default::default() });
            (h.state_mut().settings.theme, h.state_mut().settings.themes) = (s.theme, s.themes);
            for _ in 0..30 {
                h.step();
            }
            let i = h.render().unwrap();
            if base == "horizon" {
                let hued = i.pixels().filter(|p| p.0[0].abs_diff(p.0[1]).max(p.0[1].abs_diff(p.0[2])) > 1).count();
                assert_eq!(hued, 0, "with the background of {background}");
            }
            if base != background {
                i.save(format!("shots/themes/{base}-with-{background}.png")).ok();
            }
        }
    }
}

#[test]
fn a_theme_is_changed_in_preferences() {
    let mut h = themed("hexed", false);
    command(&mut h, Cmd::Preferences);
    settle(&mut h, 20);
    h.get_by_label("Horizon").click();
    settle(&mut h, 40);
    assert_eq!(h.state().settings.theme, "horizon");
    h.get_by_label("Accent #57C7FF").scroll_to_me();
    settle(&mut h, 30);
    h.get_by_label("Accent #57C7FF").click();
    settle(&mut h, 40);
    let s = &h.state().settings;
    assert_eq!((s.theme.as_str(), skin::running(s).accent), ("", Some(theme::rgb(0x57C7FF))));
    assert_eq!(theme::A0(), theme::rgb(0x57C7FF));
    save(&mut h, "own-preferences");
    h.get_by_label("Back to Horizon").scroll_to_me();
    settle(&mut h, 30);
    h.get_by_label("Back to Horizon").click();
    settle(&mut h, 4);
    assert_eq!((h.state().settings.theme.as_str(), h.state().settings.themes.as_str()), ("horizon", ""));
}

// ------------------------------------------------------------------- Cost

/// The middle one of `n` runs, in milliseconds.
fn median(n: usize, mut run: impl FnMut()) -> f32 {
    let mut all: Vec<f32> = (0..n)
        .map(|_| {
            let t = Instant::now();
            run();
            t.elapsed().as_secs_f32() * 1000.0
        })
        .collect();
    all.sort_by(f32::total_cmp);
    all[n / 2]
}

/// Prints what the backgrounds cost, on the graphics card if there is one:
/// `cargo test --test ui_themes what_it_costs -- --ignored --nocapture`
#[test]
#[ignore = "measures time, so it wants the machine for itself"]
fn what_it_costs() {
    use eframe::{egui_wgpu::{WgpuSetup, WgpuSetupCreateNew}, wgpu::DeviceType};
    let on_card = || {
        let mut s = WgpuSetupCreateNew::without_display_handle();
        s.native_adapter_selector = Some(Arc::new(|all, _| {
            let rank = |t| [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu].iter().position(|k| *k == t).unwrap_or(2);
            all.iter().min_by_key(|a| rank(a.get_info().device_type)).cloned().inspect(|a| println!("{}", a.get_info().name)).ok_or("no graphics card".into())
        }));
        let mut h = Harness::builder().with_size(vec2(2560.0, 1440.0)).with_step_dt(1.0 / 60.0).allow_missing_glyphs().wgpu_setup(WgpuSetup::CreateNew(s)).build_eframe(|cc| App::new(cc));
        h.step();
        h
    };
    let mut h = on_card();
    println!("milliseconds at 2560 by 1440: working out a frame, and drawing and fetching it");
    for with_file in [false, true] {
        if with_file {
            h.state_mut().add(own());
            settle(&mut h, 40);
        }
        for key in keys() {
            for background in [None, Some("none".to_owned())] {
                let mut s = Settings::default();
                skin::change(&mut s, Own { base: key.into(), background: background.clone(), ..Default::default() });
                (h.state_mut().settings.theme, h.state_mut().settings.themes) = (s.theme, s.themes);
                (0..40).for_each(|_| h.step());
                let ctx = h.ctx.clone();
                moments::tell(&ctx, Moment::Save);
                let mut x = 0.0;
                let mut both = [vec![], vec![]];
                for _ in 0..30 {
                    x += 7.0;
                    h.event(Event::PointerMoved(pos2(300.0 + x, 200.0)));
                    both[0].push(median(1, || h.step()));
                    both[1].push(median(1, || drop(h.render())));
                }
                both.iter_mut().for_each(|b| b.sort_by(f32::total_cmp));
                println!("{} {key:9} background {:4}: {:5.2} {:6.2}", if with_file { "bytes" } else { "start" }, background.as_deref().unwrap_or("own"), both[0][15], both[1][15]);
            }
        }
    }
    println!("start, to the first picture: {:.0} ms", median(5, || drop(blank([1440.0, 900.0]).render())));
}

/// Wherever the mouse is, in every theme, its pointer can be told from what is really on the screen there.
#[test]
fn the_pointer_is_seen_everywhere() {
    let one = |key: &'static str| {
        // Without the pointer that tests draw into their pictures.
        let mut h: H = Harness::builder().with_size(vec2(1280.0, 800.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).with_render_cursor(false).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().settings.theme = key.into();
        // The beginning of a program is enough, and is read in no time.
        let mut start = vec![0; 1 << 18];
        std::io::Read::read_exact(&mut std::fs::File::open(std::env::current_exe().unwrap()).unwrap(), &mut start).unwrap();
        h.state_mut().add(Buffer::from_vec(start));
        settle(&mut h, 40);
        let before = h.render().expect("render");
        let scale = before.width() as f32 / h.ctx.content_rect().width();
        let (mut lost, mut blacks, mut whites) = (vec![], 0, 0);
        for n in 0..96 {
            let p = pos2(24.0 + (n % 12) as f32 * 111.0, 10.0 + (n / 12) as f32 * 103.0);
            h.hover_at(p);
            h.run_steps(2);
            // Fields and edges have the usual ones.
            let Some(i) = h.output().platform_output.cursor_image.clone() else { continue };
            let at = (i.hotspot[1] as usize + i.size[1] as usize / 3) * i.size[0] as usize + i.hotspot[0] as usize + i.size[0] as usize / 3;
            let own = Color32::from_gray(i.rgba[at * 4]);
            if own == Color32::BLACK { blacks += 1 } else { whites += 1 }
            let ground = |picture: &image::RgbaImage| {
                let mut sum = [0u32; 3];
                for (dx, dy) in (0..8).flat_map(|x| (0..8).map(move |y| (x, y))) {
                    let q = picture.get_pixel(((p.x + 4.0 + dx as f32) * scale) as u32 % picture.width(), ((p.y + 4.0 + dy as f32) * scale) as u32 % picture.height()).0;
                    (0..3).for_each(|c| sum[c] += q[c] as u32);
                }
                Color32::from_rgb((sum[0] / 64) as u8, (sum[1] / 64) as u8, (sum[2] / 64) as u8)
            };
            // What it points at can change its colour, and then only a new picture tells.
            if contrast(own, ground(&before)) < 2.0 {
                let picture = save(&mut h, &format!("pointer-{key}"));
                let now = ground(&picture);
                if contrast(own, now) < 2.0 {
                    lost.push(format!("{own:?} on {now:?} at {p:?}"));
                }
            }
        }
        (key, lost, blacks, whites)
    };
    // Two at a time: each is a whole app.
    let all: Vec<_> = keys().collect::<Vec<_>>().chunks(2).flat_map(|two| std::thread::scope(|s| two.iter().map(|k| s.spawn(move || one(k))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect::<Vec<_>>())).collect();
    println!("{all:#?}");
    assert!(all.iter().all(|a| a.1.is_empty()));
    let of = |key: &str| all.iter().find(|a| a.0 == key).unwrap();
    assert!(of("hexed").2 == 0 && of("hexed").3 > 60, "white on black");
    assert!(of("filings").2 > 60, "black on paper");
}

/// The triangle where one points, the usual ones where one types, and none of it if the user says so.
#[test]
fn a_pointer_of_its_own() {
    let mut h = themed("hexed", true);
    let own = |h: &H| h.output().platform_output.cursor_image.is_some();
    h.hover_at(pos2(640.0, 400.0));
    h.run_steps(3);
    assert!(own(&h), "over the bytes");
    command(&mut h, Cmd::Palette);
    h.run_steps(30);
    let field = h.get_by_role(eframe::egui::accesskit::Role::TextInput).rect().center();
    h.hover_at(field);
    h.run_steps(3);
    assert!(!own(&h), "over a field");
    key(&mut h, Key::Escape);
    h.state_mut().settings.own_pointer = false;
    h.hover_at(pos2(640.0, 420.0));
    h.run_steps(3);
    assert!(!own(&h), "the user does not want it");
}
