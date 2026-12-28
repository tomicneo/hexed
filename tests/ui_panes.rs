//! Movable views: zooming, the tree, dragging, windows. PNGs go to `shots/panes-*.png`.
use eframe::egui::{self, Color32, Event, Id, Key, Modifiers, MouseWheelUnit, Pos2, Rect, Role, ScrollArea, Stroke, StrokeKind, TouchPhase, Ui, Vec2, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use hexed::{
    core::buffer::Buffer,
    ui::{
        doc::Doc,
        hexview,
        panes::{
            fit::{self, Fit, Rules},
            tree::*,
            zoom, *,
        },
        settings::Settings,
        theme::{self, *},
        widgets::*,
    },
};

#[path = "../examples/panes.rs"]
mod demo;
use demo::Demo;
mod desk;
use egui_kittest::kittest::Queryable as _;

type Image = image::RgbaImage;

fn save(image: &Image, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    image.save(format!("shots/panes-{name}.png")).unwrap();
}

// ---------------------------------------------------------------- Zoom

/// The real grid beside everything else that is painted: text of all fonts, a field, a list, lines, icons.
struct Sample {
    doc: Doc,
    text: String,
    clicked: Option<usize>,
    pressed_at: Option<Pos2>,
    picked: Vec<&'static str>,
    offset: f32,
    rows: Vec<Rect>,
    list: Rect,
}

impl Sample {
    fn new() -> Self {
        let data: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2654435761) >> 22) as u8 * (i % 5 != 0) as u8).collect();
        Self { doc: Doc::new(1, Buffer::from_vec(data), 0.0), text: "a field".into(), clicked: None, pressed_at: None, picked: vec![], offset: 0.0, rows: vec![], list: Rect::ZERO }
    }

    fn draw(&mut self, ui: &mut Ui, rect: Rect) {
        ui.painter().rect_stroke(rect.shrink(4.0), 8.0, Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
        let (left, right) = rect.shrink(8.0).split_left_right_at_fraction(0.62);
        let s = Settings::default();
        let o = hexview::Opts { font_size: s.font_size, colors: s.colors, columns: 8, show_va: false, structures: None, against: None, id: Id::unique("sample-grid") };
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(left));
        u.shrink_clip_rect(left);
        hexview::show(&mut u, left, &mut self.doc, &hexed::ui::look::Look::empty(), &o, &mut vec![]);
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(right.shrink(6.0)));
        u.shrink_clip_rect(right);
        let ui = &mut u;
        field(ui, Id::unique("sample-field"), &mut self.text, "Filter", ph::FUNNEL_SIMPLE, false, false);
        ui.horizontal(|ui| {
            button(ui, "Open", Tone::Primary);
            button(ui, "Cancel", Tone::Quiet);
            chip(ui, "x64", true, "");
        });
        self.rows.clear();
        let out = ScrollArea::vertical().id_salt("sample-list").show(ui, |ui| {
            for i in 0..80 {
                let (r, resp) = row(ui, 22.0, i == 3);
                self.rows.push(r);
                text_at(ui, r.left_center() + vec2(8.0, 0.0), &format!("Row {i} of the list, .text"), theme::ui(12.5), TEXT(), r.width() - 80.0);
                text_right(ui, r.right_center() - vec2(8.0, 0.0), &format!("{:X}", 0x140001000u64 + i as u64), mono(11.5), LINK());
                if resp.clicked() {
                    (self.clicked, self.pressed_at) = (Some(i), resp.interact_pointer_pos().map(|p| p - r.min.to_vec2()));
                }
                let resp = resp.on_hover_text(format!("The hint of row {i}"));
                // Every other row has a menu of the usual size, as one with a menu inside needs it.
                let picked = &mut self.picked;
                let menu = |ui: &mut Ui| {
                    ui.set_width(230.0);
                    menu_item(ui, ph::COPY, "Copy value", "Ctrl C");
                    if menu_item(ui, ph::TRASH, "Remove", "") {
                        picked.push("Remove");
                    }
                    if i % 2 == 1 {
                        submenu(ui, ph::TABS, "More", |ui| {
                            if menu_item(ui, ph::TRASH, "Deeper", "") {
                                picked.push("Deeper");
                            }
                        });
                    }
                };
                if i % 2 == 1 {
                    zoom::steady(&resp.ctx.clone(), || resp.context_menu(menu));
                } else {
                    resp.context_menu(menu);
                }
            }
        });
        self.list = out.inner_rect;
        self.offset = out.state.clamped_offset().y;
    }
}

/// `scale` is the pixels per point of the window. `rect` is in pixels.
fn sample(scale: f32, zoom: f32, rect: Rect, size: Vec2) -> Harness<'static, Sample> {
    let mut first = true;
    let mut h = Harness::builder().with_size(size / scale).with_pixels_per_point(scale).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_ui_state(
        move |ui, s: &mut Sample| {
            if std::mem::take(&mut first) {
                theme::install(ui.ctx());
                return ui.ctx().request_repaint();
            }
            ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, Color32::BLACK);
            zoom::show(ui, Id::unique("sample"), rect / scale, zoom, Vec2::ZERO, |ui, r| s.draw(ui, r));
        },
        Sample::new(),
    );
    h.run_steps(30);
    h
}

/// How many pixels differ visibly, and the largest difference of one channel. A thin line that lies between
/// two pixels may be a little brighter, letters that are not the same differ by far more.
fn differing(a: &Image, b: &Image) -> (usize, u8) {
    assert_eq!(a.dimensions(), b.dimensions());
    let far = |(p, q): (&image::Rgba<u8>, &image::Rgba<u8>)| (0..3).map(|c| p.0[c].abs_diff(q.0[c])).max().unwrap();
    let all: Vec<u8> = a.pixels().zip(b.pixels()).map(far).collect();
    (all.iter().filter(|&&d| d > 32).count(), all.into_iter().max().unwrap())
}

fn crop(image: &Image, r: Rect) -> Image {
    image::imageops::crop_imm(image, r.left() as u32, r.top() as u32, r.width() as u32, r.height() as u32).to_image()
}

#[test]
fn zoomed_text_is_the_text_of_that_size() {
    let size = vec2(1200.0, 900.0);
    let rect = Rect::from_min_max(pos2(60.0, 40.0), pos2(1140.0, 860.0));
    for ppp in [1.0, 1.5] {
        for zoom in [0.6, 0.85, 1.25, 1.5, 2.0, 3.0] {
            let ours = crop(&sample(ppp, zoom, rect, size).render().unwrap(), rect);
            // egui rounds what it lays out to fractions of a point, so the same content needs the same coordinates.
            let min = rect.min - (rect.min.to_vec2() * (1.0 - zoom)).round();
            let same = Rect::from_min_size(min, rect.size());
            let native = crop(&sample(ppp * zoom, 1.0, same, same.max.to_vec2() + vec2(40.0, 40.0)).render().unwrap(), same);
            let (n, max) = differing(&ours, &native);
            if ppp == 1.0 && [0.6, 3.0].contains(&zoom) {
                save(&ours, &format!("zoom-{zoom}"));
                save(&native, &format!("zoom-{zoom}-native"));
            }
            // What is left are the edges of rounded corners, whose radius egui keeps in whole points.
            assert!(n * 500 < ours.pixels().len() && max < 100, "{ppp} x {zoom}: {n} pixels differ, by up to {max}");
        }
    }
}

fn wheel(h: &Harness<Sample>, y: f32, modifiers: Modifiers) {
    h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, y), phase: TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers });
}

#[test]
fn a_zoomed_pane_works_like_any_other() {
    let rect = Rect::from_min_max(pos2(60.0, 40.0), pos2(1140.0, 860.0));
    for zoom in [0.6, 1.0, 1.7, 3.0] {
        let mut h = sample(1.0, zoom, rect, vec2(1200.0, 900.0));
        // Where a point of the pane is in the window.
        let min = (rect.min.to_vec2() * (1.0 - zoom)).round();
        let at = |p: Pos2| (p.to_vec2() * zoom + min).to_pos2();
        let click = |h: &mut Harness<Sample>, p: Pos2, button| {
            h.hover_at(p);
            h.run_steps(2);
            for pressed in [true, false] {
                h.event(Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE });
                h.run_steps(2);
            }
        };
        let row = |h: &Harness<Sample>, i: usize| h.state().rows[i];
        let r = row(&h, 2);
        let p = r.min + vec2(20.0, 7.0);
        click(&mut h, at(p), egui::PointerButton::Primary);
        assert_eq!(h.state().clicked, Some(2), "at {zoom}");
        let got = h.state().pressed_at.unwrap();
        assert!(got.distance(pos2(20.0, 7.0)) < 0.05, "at {zoom}: {got}");

        // The wheel moves what is on screen equally far at every size.
        h.run_steps(60);
        let before = h.state().offset;
        wheel(&h, -90.0, Modifiers::NONE);
        h.run_steps(60);
        let moved = (h.state().offset - before) * zoom;
        assert!((moved - 90.0).abs() < 1.5, "at {zoom}: {moved}");
        assert!(h.state().rows.iter().all(|r| h.state().list.contains_rect(*r) || r.height() > 0.0));

        // A field takes the click between two letters, and typing.
        let f = h.ctx.read_response(Id::unique("sample-field")).unwrap().rect;
        click(&mut h, at(f.left_center() + vec2(1.0, 0.0)), egui::PointerButton::Primary);
        h.event(Event::Text("in ".into()));
        h.run_steps(3);
        assert_eq!(h.state().text, "in a field", "at {zoom}");

        // Hints and menus show up at the pointer, inside the window, and can be used.
        let first = h.state().rows.iter().position(|r| r.top() > h.state().list.top() + 2.0).unwrap();
        // Where they are said to be is where they are: a click there picks them.
        let window = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0));
        for (i, scale, through) in [(first.next_multiple_of(2), zoom, &["Remove"][..]), (first | 1, 1.0, &["More", "Deeper"])] {
            let p = at(row(&h, i).min + vec2(30.0, 8.0));
            h.hover_at(p + vec2(1.0, 1.0));
            h.run_steps(60);
            click(&mut h, p, egui::PointerButton::Secondary);
            h.run_steps(20);
            for label in through {
                let r = h.get_by_label(label).rect();
                assert!(window.expand(1.0).contains_rect(r) && (r.height() - 27.0 * scale).abs() < 1.5, "{label} is at {r:?} at {zoom}");
                if zoom == 1.7 && *label != "Deeper" {
                    save(&h.render().unwrap(), &format!("zoomed-menu-{}", label.to_lowercase()));
                }
                click(&mut h, r.center(), egui::PointerButton::Primary);
                h.run_steps(20);
            }
        }
        assert_eq!(h.state().picked, ["Remove", "Deeper"], "at {zoom}");
    }
}

// ---------------------------------------------------------------- The tree

/// Small and repeatable: a failing step can be run again.
struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n.max(1)
    }
    fn one<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
    fn span(&mut self, from: f32, to: f32) -> f32 {
        from + (to - from) * self.below(10_001) as f32 / 10_000.0
    }
}

fn hold(d: &mut Dice) -> Hold {
    let doc = DocRef { id: 0, path: Some(format!("C:/files/{}.bin", d.below(4)).into()) };
    match d.below(5) {
        0 => Hold::Leads,
        1 | 2 => Hold::File(doc),
        _ => Hold::Place(doc, d.below(100_000) as u64),
    }
}

/// Every rule of an arrangement. `pinned` are the pinned panes there have to be.
fn check(l: &Layout, pinned: &std::collections::BTreeSet<u64>) {
    fn shape(n: &Node) {
        match n {
            Node::Group(g) => assert!(!g.panes.is_empty() && g.open < g.panes.len(), "{g:?}"),
            Node::Split { down, parts } => {
                assert!(parts.len() > 1);
                for p in parts {
                    assert!((20.0..=10_000.0).contains(&p.size), "{}", p.size);
                    assert!(!matches!(&p.node, Node::Split { down: d, .. } if d == down), "a split in a split of the same kind");
                    shape(&p.node);
                }
            }
        }
    }
    shape(&l.main);
    l.windows.iter().for_each(|w| shape(&w.node));
    let main: Vec<&Pane> = l.main.groups().iter().flat_map(|g| &g.panes).collect();
    let out: Vec<&Pane> = l.windows.iter().flat_map(|w| w.node.groups()).flat_map(|g| &g.panes).collect();
    assert!(out.iter().all(|p| p.stay == Stay::Here && p.id != View::Bytes.id()));
    let mut ids: Vec<u64> = l.groups().map(|(_, g)| g.id).chain(l.windows.iter().map(|w| w.id)).collect();
    assert!(main.iter().chain(&out).all(|p| p.id < l.next) && ids.iter().all(|i| *i < l.next));
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(n, ids.len(), "two groups with one id");
    for v in View::ALL {
        let here: Vec<_> = main.iter().filter(|p| p.id == v.id()).collect();
        assert_eq!(here.len(), 1, "{v:?} has {} places", here.len());
        assert!(here[0].hold == Hold::Follow && here[0].view == v);
        assert_eq!(out.iter().filter(|p| p.id == v.id()).count(), (here[0].stay == Stay::Out) as usize, "{v:?}");
    }
    assert_eq!(l.follower(View::Bytes).unwrap().stay, Stay::Here);
    let mut found = std::collections::BTreeSet::new();
    for p in main.iter().filter(|p| p.stay != Stay::Out).chain(&out).filter(|p| p.id >= 1000) {
        assert!(p.hold != Hold::Follow && p.stay == Stay::Here && found.insert(p.id), "{p:?}");
    }
    assert_eq!(&found, pinned);
    for p in main.iter().filter(|p| p.stay == Stay::Out) {
        assert!(out.iter().any(|o| o.id == p.id));
    }
}

fn least(v: View) -> Vec2 {
    match v.kind() {
        Kind::Bytes if v == View::Map => vec2(40.0, 80.0),
        Kind::Bytes => vec2(360.0, 120.0),
        Kind::Debug => vec2(220.0, 90.0),
        _ => vec2(240.0, 110.0),
    }
}

fn check_fit(node: &Node, room: Rect, ppp: f32, ready: &dyn Fn(&Pane) -> bool) -> Fit {
    let shown = |g: &Group| g.front(ready).is_some();
    let least = |g: &Group| g.front(ready).map_or(Vec2::ZERO, |p| least(p.view)) + vec2(0.0, HEAD);
    let f = fit::fit(node, room, &Rules { ppp, shown: &shown, least: &least });
    let groups: Vec<&Group> = node.groups().into_iter().filter(|g| shown(g)).collect();
    let mut all: Vec<u64> = f.groups.iter().map(|g| g.0).chain(f.folded.iter().map(|g| g.1)).collect();
    all.sort();
    let mut want: Vec<u64> = groups.iter().map(|g| g.id).collect();
    want.sort();
    assert_eq!(all, want, "each group is on screen or folded, once");
    let area = |r: &Rect| r.width() as f64 * r.height() as f64;
    let rects: Vec<Rect> = f.groups.iter().map(|g| g.1).chain(f.strips.iter().map(|s| s.1)).collect();
    if !groups.is_empty() {
        assert!(!f.groups.is_empty(), "nothing is left in the window");
        assert_eq!(rects.iter().map(area).sum::<f64>(), area(&room), "{room:?} {f:?}");
    }
    for (i, a) in rects.iter().enumerate() {
        assert!(room.contains_rect(*a) && a.min.x.fract() == 0.0 && a.max.x.fract() == 0.0 && a.min.y.fract() == 0.0 && a.max.y.fract() == 0.0);
        assert!(rects[..i].iter().all(|b| a.intersect(*b).width() <= 0.0 || a.intersect(*b).height() <= 0.0), "{a:?} overlaps");
    }
    if f.groups.len() > 1 {
        for s in &f.splits {
            assert!(s.parts.iter().all(|p| p.1 >= p.2), "{s:?}");
        }
    }
    if node.has_bytes() {
        assert!(f.groups.iter().any(|(id, _)| groups.iter().any(|g| g.id == *id && g.has_bytes())), "the bytes are gone");
    }
    f
}

fn edits(seed: u64, steps: usize) {
    let d = &mut Dice(seed * 0x9E37_79B9 + 1);
    let mut l = d.one(&Preset::ALL).layout();
    let mut pinned = std::collections::BTreeSet::new();
    let mut program = false;
    let mut size = vec2(1440.0, 900.0);
    for step in 0..steps {
        let before = l.clone();
        let panes: Vec<Pane> = l.groups().flat_map(|(_, g)| g.here().cloned()).collect();
        let groups: Vec<(u64, u64, usize)> = l.groups().map(|(w, g)| (w, g.id, g.panes.len())).collect();
        let windows: Vec<u64> = [0].into_iter().chain(l.windows.iter().map(|w| w.id)).collect();
        let pane = d.one(&panes);
        let group = d.one(&groups);
        let side = d.one(&Side::ALL);
        let what_happened = d.below(20);
        match what_happened {
            0..=6 => {
                let what = match d.below(12) {
                    0 | 1 => What::Group(group.1),
                    2 if pinned.len() < 12 => What::New(d.one(&View::ALL), hold(d)),
                    _ => What::Pane(pane.id),
                };
                let g = d.one(&groups);
                let to = match d.below(10) {
                    0..=3 => Target::Split { group: g.1, side },
                    4..=6 => Target::Tab { group: g.1, at: d.below(g.2 + 2) },
                    7 => Target::Edge { window: d.one(&windows), side },
                    _ => Target::Window { at: Some(pos2(d.span(-3000.0, 3000.0), 0.0)), size: vec2(500.0, 400.0) },
                };
                let (new, old) = fit::halves(d.span(50.0, 1500.0), 200.0);
                let next = l.next;
                let moved = l.place(&what, &to, new, old);
                if let (What::New(..), Some(id)) = (&what, moved) {
                    assert!(id >= next);
                    pinned.insert(id);
                }
                if let Some(id) = moved {
                    let (w, g) = l.find(id).unwrap();
                    assert_eq!(g.front(|_| true).unwrap().id, id, "what was moved is in front");
                    match to {
                        Target::Edge { window, .. } => assert_eq!(w, window),
                        Target::Window { .. } => assert!(!windows.contains(&w)),
                        Target::Tab { group, .. } => assert_eq!(g.id, group),
                        _ => {}
                    }
                }
                // Out and back is exact.
                if let (Target::Window { .. }, What::Pane(id)) = (&to, &what)
                    && moved.is_some()
                    && before.find(*id).unwrap().0 == 0
                {
                    let mut back = l.clone();
                    back.put_back(*id);
                    assert_eq!(back.main, before.main, "the way back");
                    assert_eq!(back.windows, before.windows);
                }
            }
            7 => {
                l.put_back(pane.id);
            }
            8 => {
                l.close_window(d.one(&windows));
            }
            9 | 10 => {
                if l.close(pane.id) {
                    pinned.remove(&pane.id);
                }
            }
            11 | 12 => {
                let v = d.one(&View::ALL);
                l.show(v);
                assert_eq!(l.find(v.id()).unwrap().1.front(|_| true).unwrap().view, v);
            }
            13 if pinned.len() < 12 => {
                if let Some(id) = l.pin(pane.id, hold(d)) {
                    pinned.insert(id);
                }
            }
            14 => {
                if l.unpin(pane.id).is_some() {
                    pinned.remove(&pane.id);
                }
            }
            15 => l.group_mut(group.1).unwrap().hides ^= true,
            16 => program = !program,
            17 => size = vec2(d.span(200.0, 3800.0), d.span(150.0, 2100.0)).round(),
            18 => {
                let text = Arrangements { normal: l.clone(), debugging: None, named: vec![("mine".into(), l.clone())] }.save();
                let back = Arrangements::load(&text);
                assert_eq!(back.normal, l, "saved and loaded");
                assert_eq!(back.named[0].1, l);
            }
            _ if d.below(4) == 0 => {
                let gone = Hold::File(DocRef { id: 0, path: Some("C:/files/1.bin".into()) });
                pinned.retain(|id| l.pane(*id).unwrap().hold != gone);
                l.forget(|h| *h == gone);
            }
            _ => l.raise(pane.id),
        }
        check(&l, &pinned);

        let ready = |p: &Pane| program || p.view.kind() != Kind::Debug;
        let ppp = d.one(&[1.0, 1.25, 1.5, 2.0]);
        let which = d.one(&[0].into_iter().chain(l.windows.iter().map(|w| w.id)).collect::<Vec<_>>());
        let room = Rect::from_min_size(pos2(50.0, 42.0), size);
        let f = check_fit(l.node(which).unwrap(), room, ppp, &ready);
        if step % 3 == 0 && !f.splits.is_empty() {
            let s = d.one(&f.splits);
            let at = d.below(s.parts.len() - 1);
            let by = d.span(-600.0, 600.0).round();
            let node = l.node_mut(which).unwrap();
            if d.below(8) == 0 {
                fit::even(node, &s, ppp);
            } else {
                fit::drag(node, &s, at, by, ppp);
            }
            check(&l, &pinned);
            let after = check_fit(l.node(which).unwrap(), room, ppp, &ready);
            assert_eq!(after.folded, f.folded, "a seam folds nothing");
            // Only the two beside the seam changed, by as much as was asked for or possible.
            if let Some(t) = after.splits.iter().find(|t| t.path == s.path) {
                assert_eq!(t.parts.iter().map(|p| p.1).sum::<f32>(), s.parts.iter().map(|p| p.1).sum::<f32>());
            }
        }
    }
}

#[test]
fn any_series_of_edits_keeps_the_arrangement_whole() {
    std::thread::scope(|s| {
        for seed in 1..=20 {
            s.spawn(move || edits(seed, 40_000));
        }
    });
}

#[test]
fn a_smaller_window_folds_in_a_fixed_order() {
    for preset in Preset::ALL {
        for program in [false, true] {
            let node = preset.layout().main;
            let ready = |p: &Pane| program || p.view.kind() != Kind::Debug;
            let mut last: Vec<u64> = vec![];
            for w in (240..=2400).rev().step_by(7) {
                let f = check_fit(&node, Rect::from_min_size(Pos2::ZERO, vec2(w as f32, 900.0)), 1.0, &ready);
                let now: Vec<u64> = f.folded.iter().map(|f| f.1).collect();
                assert!(last.iter().all(|g| now.contains(g)), "{preset:?}: at {w} something came back: {last:?} {now:?}");
                last = now;
            }
            // The bytes and nothing else are left.
            assert_eq!(check_fit(&node, Rect::from_min_size(Pos2::ZERO, vec2(300.0, 200.0)), 1.0, &ready).groups.len(), 1);
        }
    }
}

#[test]
fn nonsense_that_was_saved_is_repaired() {
    use serde_json::{Value, json};
    let load = |v: Value| Arrangements::load(&json!({ "normal": v }).to_string()).normal;
    let none = Default::default();
    for text in ["", "null", "[]", "{", "{\"normal\": 3}", "{\"normal\": {\"main\": {\"Split\": {\"parts\": []}}}}", "{\"named\": [1, [2], [\"a\"]]}"] {
        check(&Arrangements::load(text).normal, &none);
    }
    // An unknown view goes, and what was in front stays there.
    let l = load(json!({ "main": { "Group": { "id": 7, "open": 2, "panes": [{ "view": "Hologram" }, { "view": "Strings" }, { "view": "Bytes" }, { "view": "Bytes" }] } } }));
    check(&l, &none);
    assert_eq!(l.main.groups()[0].front(|_| true).unwrap().view, View::Bytes);
    // Sizes, and the bytes in a window of their own.
    let l = load(json!({
        "main": { "Split": { "down": false, "parts": [
            { "size": -5.0, "node": { "Group": { "panes": [{ "view": "Inspector", "zoom": 1e30 }] } } },
            { "size": null, "node": { "Group": { "panes": [] } } },
            { "node": { "Group": { "panes": [{ "view": "Log", "stay": "Out" }] } } } ] } },
        "windows": [
            { "id": 3, "at": [1e20, 0.0], "size": [1.0, 1e9], "node": { "Group": { "panes": [{ "view": "Bytes" }, { "view": "Stack" }] } } },
            { "id": 3, "node": { "Group": { "panes": [{ "view": "Stack" }] } } } ] }));
    check(&l, &none);
    assert_eq!((l.windows.len(), l.windows[0].at, l.windows[0].size), (1, None, vec2(280.0, 10_000.0)));
    assert_eq!(l.follower(View::Inspector).unwrap().zoom, 3.0);

    // Anything at all: take a good one and break random values in it.
    let d = &mut Dice(99);
    for _ in 0..20_000 {
        let mut l = d.one(&Preset::ALL).layout();
        for _ in 0..4 {
            let v = d.one(&View::ALL);
            l.place(&What::Pane(v.id()), &Target::Window { at: None, size: vec2(300.0, 300.0) }, 0.0, 0.0);
            l.pin(d.one(&View::ALL).id(), hold(d));
        }
        let mut text = json!({ "normal": l }).to_string();
        for _ in 0..1 + d.below(6) {
            // Swap one token for another, so that most of it still parses.
            let numbers: Vec<_> = text.match_indices(|c: char| c.is_ascii_digit()).map(|m| m.0).collect();
            let at = d.one(&numbers);
            text.replace_range(at..at + 1, d.one(&["7", "0", "1", "99999999999999999999", "null", "-3"]));
            let (a, b) = (d.one(&["Here", "Shut", "Out", "Stack", "Bytes", "Log", "Group"]), d.one(&["Here", "Shut", "Out", "Stack", "Bytes", "Nothing", "Split"]));
            text = text.replacen(a, b, 1 + d.below(3));
        }
        let l = Arrangements::load(&text).normal;
        let pinned = l.groups().flat_map(|(_, g)| g.here()).filter(|p| p.id >= 1000).map(|p| p.id).collect();
        check(&l, &pinned);
    }
}

#[test]
fn a_window_on_a_missing_monitor_comes_to_the_nearest() {
    let two = [Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)), Rect::from_min_size(pos2(1920.0, 200.0), vec2(2560.0, 1440.0))];
    let size = vec2(600.0, 400.0);
    for at in [pos2(100.0, 100.0), pos2(2500.0, 900.0), pos2(1500.0, 300.0), pos2(-450.0, 10.0)] {
        assert_eq!(bring_into(at, size, &two), at, "it can be reached where it is");
    }
    assert_eq!(bring_into(pos2(2500.0, 900.0), size, &two[..1]), pos2(1320.0, 680.0));
    assert_eq!(bring_into(pos2(-3000.0, -900.0), size, &two), pos2(0.0, 0.0));
    assert_eq!(bring_into(pos2(5000.0, 900.0), size, &two), pos2(3880.0, 900.0));
    assert_eq!(bring_into(pos2(5000.0, 900.0), size, &[]), pos2(5000.0, 900.0));
}

// ---------------------------------------------------------------- On screen

type H = Harness<'static, Demo>;

fn app(size: [f32; 2]) -> H {
    let mut first = true;
    let data = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let mut h = Harness::builder().with_size(size).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(600).allow_missing_glyphs().wgpu().build_ui_state(
        move |ui, d: &mut Demo| {
            if std::mem::take(&mut first) {
                theme::install(ui.ctx());
                return ui.ctx().request_repaint();
            }
            d.ui(ui);
        },
        Demo::new(Buffer::from_vec(data)),
    );
    settle(&mut h);
    h
}

/// Until nothing moves any more and no work is left.
fn settle(h: &mut H) {
    let start = std::time::Instant::now();
    h.run_steps(20);
    while h.state().busy() {
        assert!(start.elapsed().as_secs() < 60, "background work never finished");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    h.run_steps(20);
}

fn shot(h: &mut H, name: &str) {
    save(&h.render().unwrap(), name);
}

#[test]
fn it_looks_as_before() {
    let mut h = app([1440.0, 900.0]);
    shot(&mut h, "default");
    h.state_mut().views.program = true;
    settle(&mut h);
    shot(&mut h, "debugging");
}

fn button_at(h: &mut H, p: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.step();
}

fn click(h: &mut H, p: Pos2) {
    h.hover_at(p);
    h.run_steps(2);
    button_at(h, p, true);
    button_at(h, p, false);
    h.run_steps(2);
}

/// Take something and hold it over a place.
fn carry(h: &mut H, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(2);
    button_at(h, from, true);
    for i in 1..=6 {
        h.hover_at(from + (to - from) * i as f32 / 6.0);
        h.step();
    }
    h.run_steps(40);
}

fn drop_at(h: &mut H, p: Pos2) {
    button_at(h, p, false);
    h.run_steps(30);
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(30);
}

fn rect_of(h: &H, v: View) -> Rect {
    h.state().views.drawn[&v.id()]
}

/// The title of a view, left enough to miss its buttons.
fn title(h: &H, v: View) -> Pos2 {
    let r = rect_of(h, v);
    pos2(r.left() + 40.0, r.top() - 15.0)
}

fn seen(h: &H, v: View) -> bool {
    h.state().views.drawn.contains_key(&v.id())
}

#[test]
fn a_title_can_be_dragged_to_every_kind_of_place() {
    let mut h = app([1440.0, 900.0]);
    let before = h.state().panes.layout().clone();
    let bytes = rect_of(&h, View::Bytes);
    let from = title(&h, View::Structure);

    // A few points are a click, not a move.
    carry(&mut h, from, from + vec2(4.0, 2.0));
    assert!(!h.state().panes.is_lifted());
    drop_at(&mut h, from);

    let c = bytes.center();
    let places = [
        ("left", pos2(bytes.left() + 60.0, c.y)),
        ("right", pos2(bytes.right() - 60.0, c.y)),
        ("top", pos2(c.x, bytes.top() + 90.0)),
        ("bottom", pos2(c.x, bytes.bottom() - 90.0)),
        ("middle", c),
        ("edge-right", pos2(1434.0, c.y)),
        ("edge-bottom", pos2(c.x, 866.0)),
    ];
    for (name, to) in places {
        let from = title(&h, View::Structure);
        carry(&mut h, from, to);
        assert!(h.state().panes.is_lifted());
        shot(&mut h, &format!("drag-{name}"));
        assert_eq!(h.state().panes.layout(), &before, "nothing changes before it is let go");
        // Escape puts it back, and letting go after that does nothing.
        press(&mut h, Modifiers::NONE, Key::Escape);
        assert!(!h.state().panes.is_lifted());
        drop_at(&mut h, to);
        assert_eq!(h.state().panes.layout(), &before);

        carry(&mut h, from, to);
        drop_at(&mut h, to);
        let (r, b) = (rect_of(&h, View::Structure), h.state().views.drawn.get(&View::Bytes.id()).copied());
        match name {
            "left" => assert!(r.right() <= b.unwrap().left() + 0.1 && b.unwrap().right() > 1000.0, "{r}"),
            "right" => assert!(r.left() >= b.unwrap().right() - 0.1 && r.right() < 1040.0, "{r}"),
            "top" => assert!(r.bottom() <= b.unwrap().top() + 0.1, "{r}"),
            "bottom" => assert!(r.top() >= b.unwrap().bottom() - 0.1, "{r}"),
            "middle" => assert!(b.is_none() && r.left() == 50.0, "{r}"),
            "edge-right" => assert!(r.right() == 1440.0 && r.height() > 780.0, "{r}"),
            _ => assert!(r.width() == 1390.0 && r.bottom() == 872.0, "{r}"),
        }
        assert_eq!(h.state().panes.focused().unwrap().view, View::Structure, "it has the keyboard now");
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Do::Undo);
        h.run_steps(30);
        assert_eq!(h.state().panes.layout().main, before.main, "undone");
    }
}

#[test]
fn tabs_can_be_ordered_and_taken_apart() {
    let mut h = app([1440.0, 900.0]);
    h.state_mut().views.program = true;
    settle(&mut h);
    let l = |h: &H| h.state().panes.layout().find(View::Calls.id()).unwrap().1.panes.iter().map(|p| p.view).collect::<Vec<_>>();
    assert_eq!(l(&h)[..3], [View::Calls, View::Breakpoints, View::Threads]);
    // The first tab behind the third.
    let r = rect_of(&h, View::Calls);
    let tab = |h: &H, name: &str| h.get_by_role_and_label(Role::Tab, name).rect().center();
    let third = tab(&h, "Threads") + vec2(9.0, 0.0);
    let from = tab(&h, "Calls");
    carry(&mut h, from, third);
    shot(&mut h, "drag-tab");
    drop_at(&mut h, third);
    assert_eq!(l(&h)[..3], [View::Breakpoints, View::Threads, View::Calls]);
    assert_eq!(rect_of(&h, View::Calls), r, "and it stays in front");
    // Another tab comes to the front by a click, and out of the group by a drag.
    let at = tab(&h, "Log");
    click(&mut h, at);
    h.run_steps(20);
    assert!(seen(&h, View::Log) && !seen(&h, View::Calls));
    let to = rect_of(&h, View::Registers).center();
    let from = tab(&h, "Log");
    carry(&mut h, from, to);
    drop_at(&mut h, to);
    assert_eq!(h.state().panes.layout().find(View::Log.id()).unwrap().1.panes.len(), 3);
    shot(&mut h, "tabs");
    // The empty part of the tabs takes the whole group.
    let r = rect_of(&h, View::Log);
    let edge = pos2(700.0, 866.0);
    carry(&mut h, pos2(r.right() - 90.0, r.top() - 15.0), edge);
    drop_at(&mut h, edge);
    let g = h.state().panes.layout().find(View::Log.id()).unwrap().1.clone();
    assert_eq!(g.panes.iter().map(|p| p.view).collect::<Vec<_>>(), [View::Registers, View::Variables, View::Log]);
    assert_eq!(rect_of(&h, View::Log).width(), 1390.0);
}

#[test]
fn seams_move_alone_and_together() {
    let mut h = app([1440.0, 900.0]);
    h.state_mut().views.program = true;
    settle(&mut h);
    let before = h.state().panes.layout().clone();
    let r = rect_of(&h, View::Structure);
    // One seam, and back again without leaving a trace.
    let seam = pos2(r.right(), 300.0);
    carry(&mut h, seam, seam + vec2(70.0, 0.0));
    assert_eq!(rect_of(&h, View::Structure).width(), r.width() + 70.0);
    shot(&mut h, "seam");
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(h.state().panes.layout(), &before);
    drop_at(&mut h, seam);
    // As far as both sides allow.
    carry(&mut h, seam, pos2(60.0, 300.0));
    assert_eq!(rect_of(&h, View::Structure).width(), 240.0);
    carry(&mut h, seam, pos2(1400.0, 300.0));
    assert_eq!(rect_of(&h, View::Bytes).width(), 360.0);
    drop_at(&mut h, pos2(1400.0, 300.0));
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Do::Undo);
    h.run_steps(30);
    assert_eq!(h.state().panes.layout().main, before.main);
    // Where the inspector's seam meets the debugger's, both go.
    let (reg, insp) = (rect_of(&h, View::Registers), rect_of(&h, View::Inspector));
    let meet = pos2(insp.left(), reg.top() - 30.0);
    carry(&mut h, meet, meet + vec2(-50.0, -40.0));
    drop_at(&mut h, meet + vec2(-50.0, -40.0));
    assert_eq!(rect_of(&h, View::Inspector).left(), insp.left() - 50.0);
    assert_eq!(rect_of(&h, View::Registers).top(), reg.top() - 40.0);
    // Twice on a seam: the same for both.
    let r = rect_of(&h, View::Disassembly);
    let seam = pos2(r.center().x, r.top() - 30.0);
    click(&mut h, seam);
    click(&mut h, seam);
    h.run_steps(30);
    assert!((rect_of(&h, View::Inspector).height() - rect_of(&h, View::Disassembly).height()).abs() <= 1.0);
}

#[test]
fn a_pane_can_fill_the_window() {
    let mut h = app([1440.0, 900.0]);
    let r = rect_of(&h, View::Disassembly);
    let at = title(&h, View::Disassembly);
    click(&mut h, at);
    click(&mut h, at);
    h.run_steps(30);
    assert_eq!(rect_of(&h, View::Disassembly).width(), 1390.0);
    assert!(!seen(&h, View::Bytes));
    shot(&mut h, "filled");
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(rect_of(&h, View::Disassembly), r);
    press(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::Enter);
    assert_eq!(rect_of(&h, View::Disassembly).width(), 1390.0);
    press(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::Enter);
    assert_eq!(rect_of(&h, View::Disassembly), r);
}

fn does(h: &mut H, what: Do) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, what);
    h.run_steps(30);
}

/// Through what a person sees: the button, after the pointer came into the pane.
fn press_button(h: &mut H, name: &str) {
    let p = h.get_by_label(name).rect().center();
    click(h, p);
    h.run_steps(30);
}

fn turn(h: &mut H, p: Pos2, y: f32, modifiers: Modifiers) {
    h.hover_at(p);
    h.step();
    h.event_modifiers(
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, y), phase: TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers },
        modifiers,
    );
    h.run_steps(60);
}

#[test]
fn a_pinned_pane_keeps_its_place_and_another_can_be_opened() {
    let mut h = app([1440.0, 900.0]);
    let r = rect_of(&h, View::Structure);
    press_button(&mut h, "Pin Structure");
    let l = h.state().panes.layout().clone();
    let p = l.groups().flat_map(|(_, g)| g.here()).find(|p| p.view == View::Structure).unwrap().clone();
    assert!(p.id >= 1000 && matches!(p.hold, Hold::File(_)));
    // It has a title of its own, and the same place.
    assert_eq!(h.state().views.drawn[&p.id], r);
    h.get_by_label("Unpin Structure: untitled");
    assert!(!h.state().panes.is_open(View::Structure));
    // The key of the view opens a second one.
    press_button(&mut h, "Structure");
    assert!(seen(&h, View::Structure));
    let from = h.get_by_role_and_label(Role::Tab, "Structure").rect().center();
    let bottom = pos2(600.0, 800.0);
    carry(&mut h, from, bottom);
    drop_at(&mut h, bottom);
    assert!(h.state().views.drawn.contains_key(&p.id) && seen(&h, View::Structure), "two structures side by side");

    // The same for the bytes, each with a cursor of its own.
    let bytes = rect_of(&h, View::Bytes);
    h.hover_at(bytes.center());
    h.run_steps(20);
    press_button(&mut h, "Pin Bytes");
    let pinned = h.state().panes.focused().unwrap().clone();
    assert!(pinned.view == View::Bytes && pinned.hold != Hold::Follow);
    let from = h.get_by_role_and_label(Role::Tab, "Bytes").rect().center();
    let side = pos2(bytes.right() - 40.0, bytes.center().y);
    carry(&mut h, from, side);
    drop_at(&mut h, side);
    let (a, b) = (h.state().views.drawn[&pinned.id], rect_of(&h, View::Bytes));
    assert!(a.right() <= b.left() + 0.1);
    h.run_steps(20);
    let before = h.state().views.own[&pinned.id].cursor;
    h.state_mut().views.doc.view.cursor = 0x40;
    turn(&mut h, a.center(), -300.0, Modifiers::NONE);
    assert_eq!(h.state().views.own[&pinned.id].cursor, before);
    assert!(h.state().views.own[&pinned.id].scroll > 1.0 && h.state().views.doc.view.scroll == 0.0, "only the one under the pointer scrolled");
    shot(&mut h, "pinned");
    // And back to following: one of the two goes.
    press_button(&mut h, "Unpin Bytes: 0, untitled");
    assert!(!h.state().views.drawn.contains_key(&pinned.id) && seen(&h, View::Bytes));
}

#[test]
fn a_folded_group_slides_over_when_touched_or_called() {
    let mut h = app([1440.0, 900.0]);
    let at = title(&h, View::Inspector);
    click(&mut h, at);
    does(&mut h, Do::Hide);
    assert!(!seen(&h, View::Inspector) && seen(&h, View::Disassembly));
    let bytes = rect_of(&h, View::Bytes);
    shot(&mut h, "folded");
    // Touched: it comes, and goes when the pointer does.
    let icon = h.get_by_label("Show Inspector").rect().center();
    h.hover_at(icon);
    h.run_steps(8);
    assert!(!seen(&h, View::Inspector), "passing by is not enough");
    h.run_steps(40);
    assert!(seen(&h, View::Inspector));
    assert_eq!(rect_of(&h, View::Bytes), bytes, "nothing moves for it");
    shot(&mut h, "slid-over");
    let r = rect_of(&h, View::Inspector);
    h.hover_at(r.center());
    h.run_steps(40);
    assert!(seen(&h, View::Inspector));
    h.hover_at(bytes.center());
    h.run_steps(60);
    assert!(!seen(&h, View::Inspector));
    // Used: it stays until something else is.
    h.hover_at(icon);
    h.run_steps(40);
    click(&mut h, r.center());
    h.hover_at(bytes.center());
    h.run_steps(60);
    assert!(seen(&h, View::Inspector));
    click(&mut h, bytes.center());
    h.run_steps(30);
    assert!(!seen(&h, View::Inspector));
    // Called by its key, and sent away by Escape or the same key.
    for esc in [true, false] {
        h.state_mut().panes.toggle(View::Inspector);
        h.run_steps(40);
        assert!(seen(&h, View::Inspector));
        assert_eq!(h.state().panes.focused().unwrap().view, View::Inspector);
        if esc {
            press(&mut h, Modifiers::NONE, Key::Escape)
        } else {
            h.state_mut().panes.toggle(View::Inspector)
        }
        h.run_steps(30);
        assert!(!seen(&h, View::Inspector));
    }
    // From its menu, for good.
    click(&mut h, icon);
    h.run_steps(30);
    does(&mut h, Do::Hide);
    assert!(seen(&h, View::Inspector) && h.query_by_label("Show Inspector").is_none());
}

#[test]
fn the_wheel_zooms_the_pane_under_the_pointer() {
    let mut h = app([1440.0, 900.0]);
    let bytes = rect_of(&h, View::Bytes);
    let p = bytes.min + vec2(200.0, 400.0);
    let zoom = |h: &H, v: View| h.state().panes.layout().follower(v).unwrap().zoom;
    // Which byte row is under the pointer, from the scroll position in rows.
    let row = |h: &H| {
        let r = rect_of(h, View::Bytes);
        let z = zoom(h, View::Bytes);
        let rows = h.state().views.doc.view.rows_visible;
        h.state().views.doc.view.scroll + rows * ((p.y - bytes.top()) / z - 30.0) as f64 / (r.height() - 30.0) as f64
    };
    // Another number of columns would number the rows anew.
    h.state_mut().views.settings.columns = 4;
    h.step();
    h.state_mut().views.doc.view.target = 500.0;
    h.state_mut().views.doc.view.scroll = 500.0;
    h.run_steps(60);
    let at = row(&h);
    for (notches, name) in [(100.0, "large"), (100.0, ""), (-150.0, ""), (-400.0, "small")] {
        turn(&mut h, p, notches, Modifiers::CTRL);
        let z = zoom(&h, View::Bytes);
        assert!((0.6..=3.0).contains(&z) && zoom(&h, View::Structure) == 1.0 && h.state().panes.layout().follower(View::Map).unwrap().zoom == 1.0);
        assert!((row(&h) - at).abs() < 0.6, "at {z}: row {} is where {at} was", row(&h));
        if !name.is_empty() {
            assert!(if name == "large" { z > 1.5 } else { z == 0.6 }, "{z}");
            shot(&mut h, &format!("zoomed-{name}"));
        }
    }
    // The keys are for the pane with the keyboard.
    let at = title(&h, View::Structure);
    click(&mut h, at);
    press(&mut h, Modifiers::CTRL, Key::Plus);
    press(&mut h, Modifiers::CTRL, Key::Equals);
    assert_eq!(zoom(&h, View::Structure), 1.2);
    assert!(h.state().panes.layout().follower(View::Bytes).unwrap().zoom == 0.6);
    press(&mut h, Modifiers::CTRL, Key::Minus);
    assert_eq!(zoom(&h, View::Structure), 1.1);
    press(&mut h, Modifiers::CTRL, Key::Num0);
    assert_eq!(zoom(&h, View::Structure), 1.0);
    // A click lands where it is seen.
    let r = rect_of(&h, View::Structure);
    turn(&mut h, r.center(), 120.0, Modifiers::CTRL);
    assert!(zoom(&h, View::Structure) > 1.5);
    let section = h.get_by_label_contains("NT headers").rect().center();
    assert!(r.contains(section));
    click(&mut h, section);
    h.run_steps(30);
    let v = &h.state().views.doc;
    assert_eq!(v.selected().start, u32::from_le_bytes(v.buffer.view().slice(0x3C..0x40).as_ref().try_into().unwrap()) as u64);
    // Wider than its room now: Shift and the wheel go sideways.
    let left = rect_of(&h, View::Structure).left();
    turn(&mut h, r.center(), -80.0, Modifiers::SHIFT);
    assert!(rect_of(&h, View::Structure).left() < left - 20.0);
    shot(&mut h, "sideways");
    // Everything at once.
    turn(&mut h, r.center(), 60.0, Modifiers::CTRL | Modifiers::SHIFT);
    assert!(h.ctx.zoom_factor() > 1.2, "{}", h.ctx.zoom_factor());
    shot(&mut h, "interface");
}

#[test]
fn a_narrow_window_folds_the_outer_panes() {
    let mut h = app([760.0, 480.0]);
    // The side panel fits, as it does today, and what is on the other side does not.
    assert!(seen(&h, View::Bytes) && seen(&h, View::Structure) && !seen(&h, View::Inspector));
    shot(&mut h, "narrow");
    let icon = h.get_by_label("Show Inspector").rect().center();
    click(&mut h, icon);
    h.run_steps(30);
    assert!(seen(&h, View::Inspector));
    shot(&mut h, "narrow-over");
}

#[test]
fn everything_works_from_the_keyboard() {
    let mut h = app([1440.0, 900.0]);
    let focus = |h: &H| h.state().panes.focused().unwrap().view;
    assert_eq!(focus(&h), View::Bytes);
    let mut round = vec![];
    for _ in 0..5 {
        press(&mut h, Modifiers::CTRL, Key::F6);
        round.push(focus(&h));
    }
    assert_eq!(round, [View::Map, View::Inspector, View::Disassembly, View::Structure, View::Bytes]);
    press(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::F6);
    assert_eq!(focus(&h), View::Structure);
    // Up with it, over the bytes to their right half, and down.
    let before = h.state().panes.layout().main.clone();
    press(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::F7);
    assert!(h.state().panes.is_lifted());
    for _ in 0..4 {
        press(&mut h, Modifiers::NONE, Key::ArrowRight);
    }
    shot(&mut h, "lifted");
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(h.state().panes.layout().main, before);
    press(&mut h, Modifiers::CTRL | Modifiers::SHIFT, Key::F7);
    for _ in 0..4 {
        press(&mut h, Modifiers::NONE, Key::ArrowRight);
    }
    press(&mut h, Modifiers::NONE, Key::Enter);
    let (s, b) = (rect_of(&h, View::Structure), rect_of(&h, View::Bytes));
    assert!(s.left() >= b.right() - 0.1 && s.right() <= rect_of(&h, View::Map).left() + 0.1, "{s} {b}");
    // The same without lifting.
    does(&mut h, Do::Move(Side::Left));
    assert!(rect_of(&h, View::Structure).right() <= rect_of(&h, View::Bytes).left() + 0.1);
    does(&mut h, Do::Move(Side::Bottom));
    assert!(rect_of(&h, View::Structure).bottom() == 872.0 && rect_of(&h, View::Structure).width() == 1390.0);
}

#[test]
fn menus_and_layouts() {
    let mut h = app([1440.0, 900.0]);
    let start = h.state().panes.layout().main.clone();
    press_button(&mut h, "Menu of Structure");
    shot(&mut h, "menu");
    press_button(&mut h, "Move right");
    assert!(rect_of(&h, View::Structure).left() >= rect_of(&h, View::Bytes).right() - 0.1);
    // Join the inspector.
    press_button(&mut h, "Menu of Structure");
    press_button(&mut h, "Join with…");
    // The names in the submenu are those of the titles.
    let all: Vec<Rect> = h.query_all_by_label("Inspector").map(|n| n.rect()).collect();
    let at = all.iter().find(|r| r.height() < 28.0 && r.width() > 200.0 && r.top() > 80.0).unwrap().center();
    click(&mut h, at);
    h.run_steps(30);
    assert_eq!(h.state().panes.layout().find(View::Structure.id()).unwrap().1.id, h.state().panes.layout().find(View::Inspector.id()).unwrap().1.id);
    let mine = h.state().panes.layout().main.clone();
    // Saved under a name, and back.
    does(&mut h, Do::SaveAs);
    h.event(Event::Text("Mine".into()));
    h.run_steps(3);
    shot(&mut h, "save-as");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().panes.saved().collect::<Vec<_>>(), ["Mine"]);
    for p in [Preset::Code, Preset::Debugging, Preset::Default] {
        does(&mut h, Do::Apply(p));
        shot(&mut h, &format!("layout-{p:?}").to_lowercase());
    }
    let places = |n: &Node| n.groups().iter().map(|g| (g.panes.clone(), g.open)).collect::<Vec<_>>();
    assert_eq!(places(&h.state().panes.layout().main), places(&start));
    h.state_mut().panes.apply_saved("Mine");
    h.run_steps(30);
    assert_eq!(places(&h.state().panes.layout().main), places(&mine));
    does(&mut h, Do::Undo);
    assert_eq!(places(&h.state().panes.layout().main), places(&start));
    // Debugging has an arrangement of its own.
    h.state_mut().views.program = true;
    settle(&mut h);
    does(&mut h, Do::Apply(Preset::Debugging));
    shot(&mut h, "layout-debugging-program");
    h.state_mut().views.program = false;
    settle(&mut h);
    assert_eq!(places(&h.state().panes.layout().main), places(&start));
    let text = h.state().panes.arrangements.save();
    assert_eq!(Panes::new(&text).arrangements, h.state().panes.arrangements);
}

#[test]
fn four_ways_and_at_rest() {
    let mut h = app([1440.0, 900.0]);
    for v in [View::Map, View::Structure] {
        h.state_mut().panes.edit(|l| l.close(v.id()));
    }
    settle(&mut h);
    // Three neighbours around the bytes, moved by hand.
    let c = rect_of(&h, View::Bytes).center();
    let from = title(&h, View::Inspector);
    carry(&mut h, from, pos2(c.x, 830.0));
    drop_at(&mut h, pos2(c.x, 830.0));
    let r = rect_of(&h, View::Inspector);
    h.state_mut().panes.toggle(View::Strings);
    h.run_steps(30);
    let from = title(&h, View::Strings);
    let to = pos2(r.right() - 30.0, r.center().y);
    carry(&mut h, from, to);
    drop_at(&mut h, to);
    let (d, b) = (title(&h, View::Disassembly), rect_of(&h, View::Bytes));
    carry(&mut h, d, pos2(b.right() - 40.0, b.center().y));
    drop_at(&mut h, pos2(b.right() - 40.0, b.center().y));
    h.hover_at(pos2(720.0, 20.0));
    settle(&mut h);
    shot(&mut h, "four");
    for v in [View::Bytes, View::Inspector, View::Strings, View::Disassembly] {
        assert!(seen(&h, v), "{v:?}");
    }
    // Nothing is drawn while nothing happens. The hex view blinks no caret without the keyboard.
    h.run_steps(200);
    assert!(!h.ctx.has_requested_repaint(), "{:?}", h.ctx.repaint_causes());
}

// ---------------------------------------------------------------- Several windows

type Two = desk::Two<Demo>;

impl Two {
    fn new() -> Self {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut two = Self::over(ctx, Demo::new(Buffer::from_vec(vec![7; 20_000])), Demo::ui);
        two.demo.panes.monitors = vec![Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)), Rect::from_min_size(pos2(1920.0, 0.0), vec2(2880.0, 1620.0))];
        two.step(5);
        two
    }

    fn drawn(&self, v: View) -> Rect {
        self.demo.views.drawn[&v.id()]
    }
    fn title(&self, v: View) -> Pos2 {
        let r = self.drawn(v);
        pos2(r.left() + 40.0, r.top() - 15.0)
    }
}

#[test]
fn panes_go_to_windows_of_their_own_and_back() {
    let mut t = Two::new();
    let start = t.demo.panes.layout().clone();

    // Out of the main window, over the desktop, on to the other monitor.
    let from = t.on(0, t.title(View::Structure));
    let out = pos2(2500.0, 400.0);
    t.drag(0, from, out);
    assert_eq!(t.others(), [9999], "a label follows the pointer outside of every window");
    assert!(t.win(9999).at.distance(out) < 40.0, "{:?}", t.win(9999));
    t.mouse(0, out, false);
    t.step(20);
    let a = t.demo.panes.layout().windows[0].id;
    assert_eq!(t.others(), [a]);
    let w = t.win(a);
    assert!(w.scale == 1.5 && Rect::from_min_size(w.at, w.size).contains(out), "under the pointer: {w:?}");
    assert!(w.at.distance(out - vec2(60.0, 16.0)) < 3.0, "{w:?}");
    assert_eq!(t.desk.borrow().log.iter().filter(|l| l.1 == "made").count(), 2, "it and the label, once each");
    assert_eq!(t.demo.panes.front(), a, "it has the keyboard");
    let l = t.demo.panes.layout().clone();
    assert_eq!((l.windows[0].at.unwrap().distance(w.at) < 1.0, l.windows[0].size), (true, w.size / 1.5));

    // Shortcuts work there, and for that window only.
    t.key(a, Modifiers::CTRL, Key::Plus);
    assert_eq!(t.demo.panes.layout().follower(View::Structure).unwrap().zoom, 1.1);
    assert_eq!(t.demo.panes.layout().follower(View::Bytes).unwrap().zoom, 1.0);
    let bytes = t.on(0, t.drawn(View::Bytes).center());
    t.click(0, bytes);
    t.key(0, Modifiers::CTRL, Key::Plus);
    assert_eq!(t.demo.panes.layout().follower(View::Bytes).unwrap().zoom, 1.1);
    t.key(0, Modifiers::CTRL, Key::Num0);

    t.click(a, w.at + vec2(300.0, 200.0));
    t.key(a, Modifiers::CTRL, Key::Num0);
    // From the main window into the other one, where a point is larger.
    let r = t.drawn(View::Structure);
    let from = t.on(0, t.title(View::Inspector));
    let to = t.on(a, pos2(r.center().x, r.bottom() - 20.0));
    t.drag(0, from, to);
    assert_eq!(t.others(), [a], "no label of its own over a window");
    t.mouse(0, to, false);
    t.step(20);
    assert_eq!(t.demo.panes.layout().find(View::Inspector.id()).unwrap().0, a);
    assert!((t.drawn(View::Inspector).top() - 30.0 - t.drawn(View::Structure).bottom()).abs() < 1.0);

    // And from there back into the main one, where the pointer still belongs to the small window.
    let from = t.on(a, t.title(View::Inspector));
    let d = t.drawn(View::Disassembly);
    let to = t.on(0, pos2(d.center().x, d.bottom() - 20.0));
    t.drag(a, from, to);
    t.mouse(a, to, false);
    t.step(20);
    assert_eq!(t.demo.panes.layout().find(View::Inspector.id()).unwrap().0, 0);
    assert!((t.drawn(View::Inspector).top() - 30.0 - t.drawn(View::Disassembly).bottom()).abs() < 1.0);

    // Closed by the system: the pane is where it was.
    t.desk.borrow_mut().windows.get_mut(&a).unwrap().close = true;
    t.step(20);
    assert!(t.others().is_empty() && t.demo.panes.layout().windows.is_empty());
    assert!(t.drawn(View::Structure).left() == 50.0);
    assert_eq!(t.demo.panes.layout().find(View::Structure.id()).unwrap().1.panes, start.find(View::Structure.id()).unwrap().1.panes);
}

#[test]
fn a_window_can_be_moved_kept_on_top_and_undone() {
    let mut t = Two::new();
    let at = t.on(0, t.title(View::Disassembly));
    t.click(0, at);
    let ctx = t.ctx.clone();
    t.demo.run(&ctx, Do::Out);
    t.step(20);
    let a = t.others()[0];
    let bar = |t: &Two, from_right: f32| t.on(a, pos2(t.win(a).size.x / t.win(a).scale - from_right, 17.0));

    // Its bar moves it, and edges resize it, by the system.
    let p = t.on(a, pos2(200.0, 17.0));
    t.drag(a, p, p + vec2(20.0, 0.0));
    t.mouse(a, p, false);
    let edge = t.on(a, pos2(2.0, 100.0));
    t.click(a, edge);
    let log: Vec<String> = t.desk.borrow().log.iter().filter(|l| l.0 == a).map(|l| l.1.clone()).collect();
    assert!(log.contains(&"StartDrag".to_string()) && log.contains(&"BeginResize(West)".to_string()), "{log:?}");

    // With room for it a single pane has its title in the bar, where the name lifts it and the rest moves the window.
    assert_eq!(t.drawn(View::Disassembly).top(), 64.0);
    let size = t.win(a).size;
    t.desk.borrow_mut().windows.get_mut(&a).unwrap().size.x = 700.0;
    t.step(3);
    assert_eq!(t.drawn(View::Disassembly).top(), 34.0);
    let p = t.on(a, pos2(300.0, 17.0));
    t.drag(a, p, p + vec2(20.0, 0.0));
    t.mouse(a, p, false);
    assert_eq!(t.desk.borrow().log.iter().filter(|l| l.0 == a && l.1 == "StartDrag").count(), 2);
    assert_eq!(t.demo.panes.rect(View::Disassembly.id()).unwrap().1.top(), 0.0);
    let name = t.on(a, pos2(60.0, 17.0));
    t.drag(a, name, name + vec2(0.0, 100.0));
    assert!(t.demo.panes.is_lifted());
    t.key(a, Modifiers::NONE, Key::Escape);
    t.mouse(a, name, false);
    t.desk.borrow_mut().windows.get_mut(&a).unwrap().size = size;
    t.step(3);

    // On top.
    let pin = bar(&t, 38.0 * 2.5);
    t.click(a, pin);
    assert!(t.demo.panes.layout().windows[0].on_top);
    assert!(t.desk.borrow().log.iter().any(|l| l.0 == a && l.1 == "on top"));

    // Moved by the system: remembered. Undo of an edit after that brings it back to where it was then.
    t.desk.borrow_mut().windows.get_mut(&a).unwrap().at = pos2(700.0, 300.0);
    t.step(3);
    assert_eq!(t.demo.panes.layout().windows[0].at, Some(pos2(700.0, 300.0)));
    t.demo.panes.edit(|l| {
        l.show(View::Strings);
        true
    });
    t.desk.borrow_mut().windows.get_mut(&a).unwrap().at = pos2(10.0, 10.0);
    t.step(3);
    t.demo.run(&ctx, Do::Undo);
    t.step(3);
    assert_eq!(t.win(a).at, pos2(700.0, 300.0));

    // Without a file nothing is drawn for a while. Then it is back where it was last.
    t.desk.borrow_mut().windows.get_mut(&a).unwrap().at = pos2(800.0, 350.0);
    t.step(3);
    for _ in 0..3 {
        let input = {
            let mut d = t.desk.borrow_mut();
            d.time += 1.0 / 60.0;
            d.windows.retain(|w, _| *w == 0);
            d.input(0, 1.0)
        };
        t.ctx.run_ui(input, |_| {}).drop_without_applying_deltas();
    }
    t.step(5);
    assert_eq!((t.others(), t.win(a).at), (vec![a], pos2(800.0, 350.0)));

    // Saved, and opened again with one monitor less.
    let mut l = t.demo.panes.arrangements.clone();
    l.normal.windows[0].at = Some(pos2(3000.0, 500.0));
    let text = l.save();
    let mut u = Two::new();
    let monitors = u.demo.panes.monitors[..1].to_vec();
    u.demo.panes = Panes::new(&text);
    u.demo.panes.monitors = monitors;
    u.step(10);
    let w = u.win(u.others()[0]);
    assert!(w.at.x + w.size.x <= 1920.0 && w.at.x > 1000.0, "{w:?}");

    // Put back.
    let mut t = u;
    let a = t.others()[0];
    let back = t.on(a, pos2(t.win(a).size.x / t.win(a).scale - 38.0 * 1.5, 17.0));
    t.click(a, back);
    assert!(t.others().is_empty() && t.drawn(View::Disassembly).right() == 1400.0);
}

#[test]
fn the_bytes_stay_and_a_second_view_of_them_goes() {
    let mut t = Two::new();
    let r = t.drawn(View::Bytes);
    let from = t.on(0, r.min + vec2(300.0, 12.0));
    let out = pos2(1700.0, 1000.0);
    t.drag(0, from, out);
    t.mouse(0, out, false);
    t.step(20);
    let l = t.demo.panes.layout().clone();
    let second = l.windows[0].node.groups()[0].panes[0].clone();
    assert!(second.view == View::Bytes && second.hold != Hold::Follow);
    assert_eq!(t.drawn(View::Bytes), r);
    // A file dragged out of the title bar beside the bytes.
    let from = t.on(0, pos2(80.0, 20.0));
    let to = t.on(0, pos2(r.right() - 30.0, r.center().y));
    t.drag(0, from, to);
    t.mouse(0, to, false);
    t.step(20);
    let n = t.demo.panes.layout().main.groups().iter().flat_map(|g| g.here()).filter(|p| p.view == View::Bytes).count();
    assert_eq!(n, 2);
    // A drag that ends in Escape leaves nothing behind, also outside.
    let before = t.demo.panes.layout().clone();
    let from = t.on(0, t.title(View::Structure));
    t.drag(0, from, out + vec2(0.0, 60.0));
    t.key(0, Modifiers::NONE, Key::Escape);
    t.mouse(0, out, false);
    t.step(5);
    assert_eq!(t.demo.panes.layout().main, before.main);
    assert_eq!(t.others().len(), 1);
}

#[test]
fn several_windows_rest_as_well() {
    let mut t = Two::new();
    let from = t.on(0, t.title(View::Structure));
    let out = pos2(2500.0, 400.0);
    t.drag(0, from, out);
    t.mouse(0, out, false);
    t.step(60);
    let a = t.others()[0];
    let still = |t: &mut Two, what: &str| {
        let ids = [ViewportId::ROOT, ViewportId(Id::unique(("panes-window", a)))];
        // What is found out in the background arrives when it is ready, and moves things once more.
        for _ in 0..5 {
            t.step(200);
            if !ids.iter().any(|id| t.ctx.has_requested_repaint_for(id)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("{what}: {:?}", t.ctx.repaint_causes());
    };
    still(&mut t, "opened");
    let p = t.on(a, pos2(150.0, 200.0));
    t.tell(a, p, Event::PointerMoved);
    still(&mut t, "touched");
    t.key(a, Modifiers::CTRL, Key::Plus);
    still(&mut t, "zoomed");
}

#[test]
fn moves_glide_and_can_be_interrupted() {
    let mut h = app([1440.0, 900.0]);
    let at = title(&h, View::Inspector);
    click(&mut h, at);
    let ctx = h.ctx.clone();
    let left = |h: &H| rect_of(h, View::Inspector).left();
    let start = left(&h);
    h.state_mut().run(&ctx, Do::Move(Side::Left));
    let mut way = vec![start];
    for _ in 0..5 {
        h.step();
        way.push(left(&h));
    }
    shot(&mut h, "gliding");
    assert!(way.windows(2).all(|w| w[1] <= w[0]) && way[5] < start - 50.0, "{way:?}");
    // Changed its mind half way: it turns around where it is.
    h.state_mut().run(&ctx, Do::Undo);
    h.step();
    let turned = left(&h);
    assert!((turned - way[5]).abs() < 80.0 && turned < start, "{turned} after {way:?}");
    h.run_steps(14);
    assert_eq!(left(&h), start);
    // 0.18 seconds are 11 frames.
    h.state_mut().run(&ctx, Do::Move(Side::Left));
    h.run_steps(13);
    let end = left(&h);
    h.run_steps(30);
    assert_eq!(left(&h), end);
}

// ---------------------------------------------------------------- Where things went wrong once

/// Nothing is marked as being elsewhere without being there, and the bytes are in place.
fn whole(l: &Layout) {
    let pinned = l.groups().flat_map(|(_, g)| g.here()).filter(|p| p.id >= 1000).map(|p| p.id).collect();
    check(l, &pinned);
}

const AWAY: Pos2 = pos2(2500.0, 400.0);

impl Two {
    fn program(&mut self, on: bool) {
        self.demo.views.program = on;
        self.step(20);
    }
    /// Drag a view into a window of its own, which is returned.
    fn pull_out(&mut self, v: View) -> u64 {
        let before = self.others();
        let from = self.on(0, self.title(v));
        self.drag(0, from, AWAY);
        self.mouse(0, AWAY, false);
        self.step(20);
        *self.others().iter().find(|w| !before.contains(w)).unwrap()
    }
    fn close(&mut self, w: u64) {
        self.desk.borrow_mut().windows.get_mut(&w).unwrap().close = true;
        self.step(30);
    }
    /// Keys, seams and drags do what they always do.
    fn works(&mut self) {
        let at = self.on(0, self.drawn(View::Bytes).center());
        self.click(0, at);
        let zoom = |t: &Self| t.demo.panes.layout().follower(View::Bytes).unwrap().zoom;
        let before = zoom(self);
        self.key(0, Modifiers::CTRL, Key::Plus);
        assert!(zoom(self) > before, "the keys are dead");
        let r = self.drawn(View::Inspector);
        let p = self.on(0, pos2(r.left(), r.center().y));
        self.drag(0, p, p - vec2(50.0, 0.0));
        self.mouse(0, p - vec2(50.0, 0.0), false);
        self.step(20);
        assert_eq!(self.drawn(View::Inspector).width(), r.width() + 50.0, "the seams are dead");
        let from = self.on(0, self.title(View::Inspector));
        self.drag(0, from, at);
        assert!(self.demo.panes.is_lifted(), "titles are dead");
        self.key(0, Modifiers::NONE, Key::Escape);
        assert!(!self.demo.panes.is_lifted());
        self.mouse(0, at, false);
    }
}

#[test]
fn a_program_that_comes_or_goes_while_a_seam_is_held() {
    for starts in [false, true] {
        let mut t = Two::new();
        let ctx = t.ctx.clone();
        // Both arrangements exist, and only the everyday one has a pinned pane and a window.
        t.program(true);
        t.program(false);
        let at = t.on(0, t.title(View::Structure));
        t.click(0, at);
        t.demo.run(&ctx, Do::Pin);
        t.step(20);
        let pinned = t.demo.panes.focused().unwrap().id;
        t.pull_out(View::Disassembly);
        t.program(!starts);
        let everyday = t.demo.panes.arrangements.normal.clone();
        let debugging = t.demo.panes.arrangements.debugging.clone().unwrap();

        let r = t.drawn(View::Inspector);
        let p = t.on(0, pos2(r.left(), r.center().y));
        t.drag(0, p, p - vec2(60.0, 0.0));
        t.program(starts);
        t.tell(0, p - vec2(90.0, 0.0), Event::PointerMoved);
        t.mouse(0, p - vec2(90.0, 0.0), false);
        t.step(20);
        let a = &t.demo.panes.arrangements;
        whole(&a.normal);
        whole(a.debugging.as_ref().unwrap());
        assert!(a.normal.pane(pinned).is_some(), "the pinned pane is lost");
        assert_eq!(a.normal.windows.len(), everyday.windows.len());
        // The size that was reached stays where it was made, and can be undone there.
        let (now, was) = if starts { (a.normal.clone(), everyday) } else { (a.debugging.clone().unwrap(), debugging) };
        assert!(now != was, "the pull did nothing");
        t.program(!starts);
        t.demo.run(&ctx, Do::Undo);
        assert_eq!(t.demo.panes.layout().main, was.main);
    }
}

#[test]
fn whatever_is_held_ends_with_its_window() {
    let two = |t: &mut Two| {
        let a = t.pull_out(View::Structure);
        let r = t.drawn(View::Structure);
        let from = t.on(0, t.title(View::Disassembly));
        let to = t.on(a, pos2(r.center().x, r.bottom() - 20.0));
        t.drag(0, from, to);
        t.mouse(0, to, false);
        t.step(20);
        a
    };
    // A title.
    let mut t = Two::new();
    let a = two(&mut t);
    let from = t.on(a, t.title(View::Structure));
    let to = t.on(0, t.drawn(View::Bytes).center());
    t.drag(a, from, to);
    assert!(t.demo.panes.is_lifted());
    t.close(a);
    assert!(!t.demo.panes.is_lifted());
    t.works();
    // A seam.
    let mut t = Two::new();
    let a = two(&mut t);
    let r = t.drawn(View::Structure);
    let p = t.on(a, pos2(r.center().x, r.bottom()));
    t.drag(a, p, p + vec2(0.0, 30.0));
    t.close(a);
    t.works();
    // The question for a name.
    let mut t = Two::new();
    let a = two(&mut t);
    let ctx = t.ctx.clone();
    t.demo.run(&ctx, Do::SaveAs);
    t.step(20);
    t.close(a);
    // The first click elsewhere is for the question.
    let at = t.on(0, t.drawn(View::Bytes).center());
    t.click(0, at);
    t.works();
    // While it is asked in one window, the keys of the others are free.
    let a = two(&mut t);
    t.demo.run(&ctx, Do::SaveAs);
    t.step(20);
    assert!(t.others().contains(&a));
    let at = t.on(0, t.drawn(View::Bytes).center());
    t.click(0, at);
    let zoom = |t: &Two| t.demo.panes.layout().follower(View::Bytes).unwrap().zoom;
    let before = zoom(&t);
    t.key(0, Modifiers::CTRL, Key::Plus);
    assert!(zoom(&t) > before);
}

#[test]
fn a_drag_ends_when_the_program_does() {
    let mut h = app([1440.0, 900.0]);
    let start = h.state().panes.layout().clone();
    h.state_mut().views.program = true;
    settle(&mut h);
    let from = title(&h, View::Registers);
    let c = rect_of(&h, View::Bytes).center();
    carry(&mut h, from, c);
    h.state_mut().views.program = false;
    h.run_steps(20);
    assert!(!h.state().panes.is_lifted());
    drop_at(&mut h, c);
    assert_eq!(h.state().panes.layout(), &start);
}

#[test]
fn a_window_with_nothing_to_show_is_not_there() {
    let mut l = Layout::default();
    l.place(&What::Pane(View::Registers.id()), &Target::Window { at: Some(pos2(300.0, 300.0)), size: vec2(400.0, 300.0) }, 0.0, 0.0);
    let mut t = Two::new();
    t.demo.panes = Panes::new(&Arrangements { normal: l.clone(), debugging: Some(l), named: vec![] }.save());
    t.step(20);
    assert!(t.others().is_empty(), "an empty window");
    t.program(true);
    assert_eq!(t.others().len(), 1);
    assert_eq!(t.win(t.others()[0]).at, pos2(300.0, 300.0));
    t.program(false);
    assert!(t.others().is_empty() && t.demo.panes.front() == 0);
}

#[test]
fn what_is_called_can_be_seen_while_another_pane_fills() {
    let mut h = app([1440.0, 900.0]);
    let c = rect_of(&h, View::Bytes).center();
    click(&mut h, c);
    does(&mut h, Do::Fill);
    assert!(!seen(&h, View::Structure) && !h.state().panes.is_open(View::Structure));
    h.state_mut().panes.reveal(View::Search);
    h.run_steps(30);
    assert!(seen(&h, View::Search) && seen(&h, View::Bytes));
    // The button of a view that is there, but covered.
    does(&mut h, Do::Fill);
    assert!(!seen(&h, View::Bytes));
    h.state_mut().panes.toggle(View::Inspector);
    h.run_steps(30);
    assert!(seen(&h, View::Inspector) && seen(&h, View::Bytes));
    // Closed while it fills, it does not come back filling.
    let at = title(&h, View::Inspector);
    click(&mut h, at);
    does(&mut h, Do::Fill);
    does(&mut h, Do::Close);
    assert!(seen(&h, View::Bytes));
    h.state_mut().panes.toggle(View::Inspector);
    h.run_steps(30);
    assert!(seen(&h, View::Inspector) && seen(&h, View::Bytes));
    // Pinned while it fills, it goes on filling.
    does(&mut h, Do::Fill);
    does(&mut h, Do::Pin);
    let id = h.state().panes.focused().unwrap().id;
    assert!(id >= 1000 && h.state().views.drawn[&id].width() == 1390.0);
}

#[test]
fn the_keyboard_is_where_it_can_be_seen() {
    let mut h = app([1440.0, 900.0]);
    let focus = |h: &H| h.state().panes.focused().unwrap().view;
    let at = title(&h, View::Structure);
    click(&mut h, at);
    does(&mut h, Do::Close);
    assert_eq!(focus(&h), View::Bytes);
    // Keys do nothing to what is closed.
    press(&mut h, Modifiers::CTRL, Key::Plus);
    assert_eq!(h.state().panes.layout().follower(View::Structure).unwrap().zoom, 1.0);
    // Nor to what went with the program, or went behind another tab.
    h.state_mut().views.program = true;
    settle(&mut h);
    let at = title(&h, View::Stack);
    click(&mut h, at);
    assert_eq!(focus(&h), View::Stack);
    h.state_mut().views.program = false;
    settle(&mut h);
    assert_eq!(focus(&h), View::Bytes);
    let at = title(&h, View::Inspector);
    click(&mut h, at);
    h.state_mut().panes.edit(|l| {
        let g = l.find(View::Inspector.id()).unwrap().1.id;
        l.place(&What::Pane(View::Disassembly.id()), &Target::Tab { group: g, at: 0 }, 0.0, 0.0).is_some()
    });
    h.run_steps(30);
    assert!(!seen(&h, View::Inspector));
    assert!(seen(&h, focus(&h)), "the keyboard is in {:?}, which is not on screen", focus(&h));
}

#[test]
fn undo_is_for_the_arrangement_on_screen() {
    let mut h = app([1440.0, 900.0]);
    h.state_mut().panes.edit(|l| l.close(View::Map.id()));
    h.state_mut().views.program = true;
    settle(&mut h);
    h.state_mut().panes.edit(|l| l.close(View::Structure.id()));
    h.state_mut().views.program = false;
    settle(&mut h);
    h.state_mut().views.program = true;
    settle(&mut h);
    let normal = h.state().panes.arrangements.normal.clone();
    does(&mut h, Do::Undo);
    assert!(seen(&h, View::Structure));
    // There is nothing more to undo here, and what is not on screen stays as it is.
    does(&mut h, Do::Undo);
    assert_eq!(h.state().panes.arrangements.normal, normal);
    h.state_mut().views.program = false;
    settle(&mut h);
    assert!(!seen(&h, View::Map));
    does(&mut h, Do::Undo);
    assert!(seen(&h, View::Map));
}

#[test]
fn escape_does_one_thing() {
    let mut h = app([1440.0, 900.0]);
    let c = rect_of(&h, View::Bytes).center();
    let r = rect_of(&h, View::Structure);
    let seam = pos2(r.right(), 300.0);
    for (from, to) in [(title(&h, View::Structure), c), (seam, seam + vec2(50.0, 0.0))] {
        click(&mut h, c);
        (h.state_mut().views.doc.view.anchor, h.state_mut().views.doc.view.cursor) = (Some(0x20), 0x40);
        carry(&mut h, from, to);
        // Even if the grid has the keyboard at that moment.
        h.ctx.memory_mut(|m| m.request_focus(Id::unique("demo-hex")));
        press(&mut h, Modifiers::NONE, Key::Escape);
        assert_eq!(h.state().views.doc.view.anchor, Some(0x20), "the selection went with the drag");
        assert!(!h.state().panes.is_lifted() && rect_of(&h, View::Structure) == r);
        drop_at(&mut h, to);
        assert_eq!(rect_of(&h, View::Structure), r);
    }
    click(&mut h, c);
    h.state_mut().views.doc.view.anchor = Some(0x20);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(h.state().views.doc.view.anchor, None);
}

#[test]
fn the_button_of_a_view_puts_away_what_is_on_screen() {
    // In front of it is one that has nothing to show without a program.
    let mut h = app([1440.0, 900.0]);
    let g = h.state().panes.layout().find(View::Structure.id()).unwrap().1.id;
    h.state_mut().panes.edit(|l| l.place(&What::Pane(View::Registers.id()), &Target::Tab { group: g, at: 0 }, 0.0, 0.0).is_some());
    h.run_steps(30);
    assert!(seen(&h, View::Structure) && h.state().panes.is_open(View::Structure) && !h.state().panes.is_open(View::Registers));
    h.state_mut().panes.toggle(View::Structure);
    h.run_steps(30);
    assert!(!seen(&h, View::Structure));
}

#[test]
fn undo_brings_a_window_to_a_monitor_that_is_there() {
    let mut t = Two::new();
    let a = t.pull_out(View::Structure);
    let ctx = t.ctx.clone();
    t.demo.panes.edit(|l| l.close(View::Map.id()));
    t.step(3);
    // It comes to the left, and the monitor on the right is unplugged.
    {
        let mut d = t.desk.borrow_mut();
        let w = d.windows.get_mut(&a).unwrap();
        (w.at, w.scale) = (pos2(300.0, 300.0), 1.0);
    }
    t.step(3);
    t.demo.panes.monitors.truncate(1);
    t.demo.run(&ctx, Do::Undo);
    t.step(5);
    let w = t.win(a);
    assert!(w.at.x > 1000.0 && w.at.x + 100.0 <= 1920.0, "{w:?}");
}

#[test]
fn pinned_panes_are_there_while_debugging_too() {
    let mut h = app([1440.0, 900.0]);
    let program = |h: &mut H, on: bool| {
        h.state_mut().views.program = on;
        settle(h);
    };
    program(&mut h, true);
    program(&mut h, false);
    let at = title(&h, View::Structure);
    click(&mut h, at);
    does(&mut h, Do::Pin);
    let id = h.state().panes.focused().unwrap().id;
    program(&mut h, true);
    let there = |h: &H| h.state().panes.layout().pane(id).is_some_and(|p| p.stay == Stay::Here);
    assert!(there(&h), "it was pinned to stay");
    whole(h.state().panes.layout());
    // Closed there, it is gone, and does not come back with the everyday arrangement.
    h.state_mut().panes.edit(|l| {
        l.raise(id);
        true
    });
    h.run_steps(30);
    let r = h.state().views.drawn[&id];
    click(&mut h, pos2(r.center().x, r.top() + 60.0));
    assert_eq!(h.state().panes.focused().unwrap().id, id);
    does(&mut h, Do::Close);
    program(&mut h, false);
    assert!(!there(&h));
    program(&mut h, true);
    assert!(!there(&h));
}

#[test]
fn a_pin_without_a_file_on_disk_is_not_kept() {
    let mut l = Layout::default();
    let nameless = l.pin(View::Structure.id(), Hold::File(DocRef { id: 3, path: None })).unwrap();
    let named = l.pin(View::Inspector.id(), Hold::Place(DocRef { id: 4, path: Some("C:/files/a.bin".into()) }, 16)).unwrap();
    l.place(&What::New(View::Strings, Hold::File(DocRef::default())), &Target::Window { at: None, size: vec2(300.0, 300.0) }, 0.0, 0.0).unwrap();
    let back = Arrangements::load(&Arrangements { normal: l, debugging: None, named: vec![] }.save()).normal;
    whole(&back);
    assert!(back.pane(nameless).is_none() && back.pane(named).is_some() && back.windows.is_empty());
}

#[test]
fn splits_within_splits_can_always_be_read_again() {
    let mut l = Layout::default();
    let hold = Hold::File(DocRef { id: 0, path: Some("C:/files/a.bin".into()) });
    let mut group = l.find(View::Bytes.id()).unwrap().1.id;
    for i in 0..60 {
        if let Some(id) = l.place(&What::New(View::Strings, hold.clone()), &Target::Split { group, side: Side::ALL[i % 4 / 2 + i % 2 * 2] }, 300.0, 300.0) {
            group = l.find(id).unwrap().1.id;
        }
    }
    for i in 0..60 {
        l.place(&What::New(View::Strings, hold.clone()), &Target::Edge { window: 0, side: Side::ALL[i % 2 * 2] }, 300.0, 300.0);
    }
    let all = Arrangements { normal: l, debugging: None, named: vec![] };
    assert!(Arrangements::load(&all.save()) == all, "what was saved cannot be read");
}

#[test]
fn tabs_at_the_top_of_the_window_can_be_ordered() {
    for dy in [0.0, 4.0, -4.0, -12.0] {
        let mut h = app([1440.0, 900.0]);
        let from = title(&h, View::Inspector);
        let to = rect_of(&h, View::Structure).center();
        carry(&mut h, from, to);
        drop_at(&mut h, to);
        let tab = |h: &H, n: &str| h.get_by_role_and_label(Role::Tab, n).rect();
        let order = |h: &H| h.state().panes.layout().find(View::Structure.id()).unwrap().1.here().map(|p| p.view).collect::<Vec<_>>();
        assert_eq!(order(&h), [View::Structure, View::Inspector]);
        let from = tab(&h, "Structure").center() + vec2(0.0, dy);
        let to = pos2(tab(&h, "Inspector").right() - 3.0, from.y);
        carry(&mut h, from, to);
        drop_at(&mut h, to);
        assert_eq!(order(&h), [View::Inspector, View::Structure], "{dy} from the middle of the tabs");
    }
}

#[test]
fn any_view_of_a_folded_group_can_be_called() {
    let mut h = app([1440.0, 900.0]);
    // Two tabs, folded.
    let from = title(&h, View::Disassembly);
    let to = rect_of(&h, View::Inspector).center();
    carry(&mut h, from, to);
    drop_at(&mut h, to);
    does(&mut h, Do::Hide);
    assert!(!seen(&h, View::Inspector) && !seen(&h, View::Disassembly));
    let front = h.state().panes.layout().find(View::Inspector.id()).unwrap().1.front(|_| true).unwrap().view;
    let other = if front == View::Inspector { View::Disassembly } else { View::Inspector };
    let c = rect_of(&h, View::Bytes).center();
    for v in [other, front, other] {
        for reveal in [false, true] {
            assert!(!h.state().panes.is_open(v), "{v:?} is folded away");
            if reveal {
                h.state_mut().panes.reveal(v)
            } else {
                h.state_mut().panes.toggle(v)
            }
            h.run_steps(40);
            assert!(seen(&h, v) && h.state().panes.is_open(v), "{v:?} was called");
            assert_eq!(h.state().panes.focused().unwrap().view, v);
            click(&mut h, c);
            h.run_steps(40);
            assert!(!seen(&h, v));
        }
    }
}

#[test]
fn the_first_row_is_under_the_pointer_at_every_size() {
    for z in [0.6, 0.7, 0.8, 0.9, 1.0] {
        let mut h = app([1440.0, 900.0]);
        let r = rect_of(&h, View::Bytes);
        h.state_mut().panes.zoom_to(View::Bytes.id(), z);
        h.run_steps(60);
        h.state_mut().views.doc.view.cursor = 0x999;
        // The header is 30 high at 100 %, and the first row is right below it.
        click(&mut h, pos2(r.left() + 150.0 * z, r.top() + (30.0 * z).ceil() + 2.0));
        let cursor = h.state().views.doc.view.cursor;
        assert!(cursor < 32, "at {z} the click went to {cursor:X}");
    }
}

/// How bright a part of a picture is, from 0 to 255.
fn light(image: &Image, r: Rect) -> f32 {
    let i = crop(image, r);
    let n = i.pixels().len() as f32;
    i.pixels().map(|p| p.0[..3].iter().map(|v| *v as f32).sum::<f32>() / 3.0).sum::<f32>() / n
}

#[test]
fn nothing_goes_dark_while_a_pane_starts_or_stops_filling() {
    let mut h = app([1440.0, 900.0]);
    let at = title(&h, View::Disassembly);
    click(&mut h, at);
    // The first rows of the bytes, far from where the disassembly is.
    let b = rect_of(&h, View::Bytes);
    let part = Rect::from_min_size(b.min * 1.5, vec2(600.0, 200.0));
    let before = light(&h.render().unwrap(), part);
    let ctx = h.ctx.clone();
    for name in ["filling", "unfilling"] {
        h.state_mut().run(&ctx, Do::Fill);
        for i in 0..11 {
            h.step();
            let picture = h.render().unwrap();
            if i == 0 || i == 3 {
                save(&picture, &format!("{name}-{i}"));
            }
            let now = light(&picture, part);
            // It may be covered already by what grows, which has fewer words on it, but it is never empty.
            assert!(now > before * 0.2, "{name}, frame {i}: {now} where there was {before}");
        }
        h.run_steps(20);
    }
}

#[test]
fn a_trembling_hand_does_not_change_the_target() {
    let mut h = app([1440.0, 900.0]);
    let r = rect_of(&h, View::Bytes);
    let from = title(&h, View::Structure);
    carry(&mut h, from, r.center());
    let target = |h: &H| h.state().panes.target().map(|t| t.0.clone());
    for (a, b) in [(pos2(r.left() + 5.0, 450.0), pos2(1435.0, 450.0)), (pos2(690.0, 45.0), pos2(690.0, 868.0)), (pos2(r.left() + 5.0, 130.0), pos2(r.left() + 300.0, 130.0))] {
        let d = (b - a).normalized();
        let mut last = None;
        let mut borders = 0;
        for i in 0..(b - a).length() as i32 {
            let p = a + d * i as f32;
            h.hover_at(p);
            h.step();
            let now = target(&h);
            if i > 0 && now != last {
                borders += 1;
                for f in 0..12 {
                    h.hover_at(if f % 2 == 0 { p - d } else { p });
                    h.step();
                    assert_eq!(target(&h), now, "trembling at {p}");
                }
            }
            last = now;
        }
        assert!(borders >= 1, "{borders} borders between {a} and {b}");
    }
}

#[test]
fn the_outline_is_the_place_it_gets() {
    use View::*;
    for (what, onto, at) in [
        (Structure, Bytes, vec2(0.5, 0.1)),
        (Structure, Bytes, vec2(0.9, 0.5)),
        (Structure, Disassembly, vec2(0.5, 0.5)),
        (Inspector, Structure, vec2(0.9, 0.5)),
        (Inspector, Disassembly, vec2(0.1, 0.5)),
        (Disassembly, Inspector, vec2(0.5, 0.05)),
        (Map, Inspector, vec2(0.5, 0.9)),
        (Inspector, Bytes, vec2(0.5, 1.0)),
    ] {
        let mut h = app([1440.0, 900.0]);
        let r = rect_of(&h, onto);
        let from = if what == Map { rect_of(&h, Map).min + vec2(20.0, 4.0) } else { title(&h, what) };
        let to = r.min + r.size() * at - vec2(0.0, if at.y == 1.0 { 4.0 } else { 0.0 });
        carry(&mut h, from, to);
        let lit = h.state().panes.target().unwrap().1;
        drop_at(&mut h, to);
        let id = h.state().panes.layout().find(what.id()).unwrap().1;
        let title = if id.here().count() == 1 && what == Map { 0.0 } else { 30.0 };
        let got = rect_of(&h, what);
        let got = got.with_min_y(got.top() - title);
        assert!(lit.min.distance(got.min) < 1.0 && lit.max.distance(got.max) < 1.0, "{what:?} onto {onto:?} at {at}: lit {lit}, got {got}");
    }
}

#[test]
fn the_menu_fits_into_a_small_window() {
    for size in [[360.0, 240.0], [520.0, 420.0]] {
        let mut h = app(size);
        h.hover_at(pos2(size[0] / 2.0, size[1] / 2.0));
        h.run_steps(20);
        press_button(&mut h, "Menu of Bytes");
        shot(&mut h, &format!("menu-{}", size[0]));
        let p = h.get_by_label("Pin to what it shows").rect().center();
        let window = Rect::from_min_size(Pos2::ZERO, size.into());
        assert!(window.contains(p));
        // Everything in it can be brought into the window.
        for _ in 0..3 {
            turn(&mut h, p, -200.0, Modifiers::NONE);
        }
        let last = h.get_by_label("Layout").rect();
        assert!(window.contains_rect(last), "{size:?}: the last one is at {last}");
        // It opens under the pointer already, and over it where there is no room beside.
        h.hover_at(last.center());
        h.run_steps(40);
        shot(&mut h, &format!("menu-layout-{}", size[0]));
        // The same for what opens beside it.
        let p = h.get_by_label("Default").rect().center();
        for _ in 0..3 {
            turn(&mut h, p, -200.0, Modifiers::NONE);
        }
        let undo = h.get_by_label("Undo layout change").rect();
        assert!(window.contains(undo.left_center()), "{undo}");
    }
}

#[test]
fn the_buttons_stay_while_their_menu_is_open() {
    let mut h = app([1440.0, 900.0]);
    press_button(&mut h, "Menu of Inspector");
    let dots = h.get_by_label("Menu of Inspector").rect() * 1.5;
    let part = Rect::from_center_size(dots.center(), vec2(24.0, 12.0));
    // Into the menu, which hangs over the pane below or beside.
    let item = h.get_by_label("Open in its own window").rect().center();
    h.hover_at(item);
    h.run_steps(30);
    let picture = h.render().unwrap();
    save(&picture, "menu-open");
    assert!(light(&picture, part) > 2.0, "the button is gone: {}", light(&picture, part));
}

#[test]
fn a_title_says_that_it_can_be_moved() {
    let mut h = app([1440.0, 900.0]);
    let cursor = |h: &mut H, p: Pos2| {
        h.hover_at(p);
        h.run_steps(5);
        h.output().platform_output.cursor_icon
    };
    let at = title(&h, View::Structure);
    assert_eq!(cursor(&mut h, at), egui::CursorIcon::Grab);
    let map = rect_of(&h, View::Map);
    assert_eq!(cursor(&mut h, map.min + vec2(20.0, 4.0)), egui::CursorIcon::Grab);
    // The file map is too narrow for buttons: a right click anywhere on it has the menu.
    let p = map.center();
    h.hover_at(p);
    h.run_steps(5);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(20);
    press_button(&mut h, "Close pane");
    assert!(!seen(&h, View::Map));
}

#[test]
fn a_click_beside_the_question_for_a_name_ends_it() {
    let mut h = app([1440.0, 900.0]);
    let r = rect_of(&h, View::Bytes);
    does(&mut h, Do::SaveAs);
    let before = h.state().views.doc.view.cursor;
    click(&mut h, r.min + vec2(200.0, 400.0));
    h.run_steps(20);
    assert!(h.query_by_label("Save this layout as").is_none());
    assert_eq!(h.state().views.doc.view.cursor, before, "the click went on to the bytes");
    assert_eq!(h.state().panes.saved().count(), 0);
    click(&mut h, r.min + vec2(200.0, 400.0));
    assert_ne!(h.state().views.doc.view.cursor, before);
}

#[test]
fn a_saved_layout_can_be_replaced_and_removed() {
    let mut h = app([1440.0, 900.0]);
    let name = |h: &mut H, text: &str| {
        does(h, Do::SaveAs);
        h.event(Event::Text(text.into()));
        h.run_steps(5);
    };
    name(&mut h, "Mine");
    assert!(h.query_by_label("Replaces the saved layout").is_none());
    let empty = light(&h.render().unwrap(), NOTE);
    press(&mut h, Modifiers::NONE, Key::Enter);
    name(&mut h, "Mine");
    shot(&mut h, "save-as-taken");
    assert!(light(&h.render().unwrap(), NOTE) > empty + 1.0, "nothing says that the old one goes");
    press(&mut h, Modifiers::NONE, Key::Enter);
    name(&mut h, "Other");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().panes.saved().collect::<Vec<_>>(), ["Mine", "Other"]);
    for name in ["Menu of Structure", "Layout", "Remove a saved layout"] {
        press_button(&mut h, name);
    }
    shot(&mut h, "remove-saved");
    // The name is in the menu before it as well, where it is applied.
    let at = h.query_all_by_label("Mine").map(|n| n.rect()).max_by(|a, b| a.left().total_cmp(&b.left())).unwrap().center();
    click(&mut h, at);
    h.run_steps(20);
    assert_eq!(h.state().panes.saved().collect::<Vec<_>>(), ["Other"]);
}

/// Where the question for a name says what happens, in pixels.
const NOTE: Rect = Rect::from_min_max(pos2(856.0, 302.0), pos2(1080.0, 324.0));

#[test]
fn tabs_folded_panes_and_sizes_have_commands() {
    let mut h = app([1440.0, 900.0]);
    h.state_mut().views.program = true;
    settle(&mut h);
    let focus = |h: &H| h.state().panes.focused().unwrap().view;
    let at = title(&h, View::Calls) - vec2(28.0, 0.0);
    click(&mut h, at);
    assert_eq!(focus(&h), View::Calls);
    does(&mut h, Do::NextTab);
    assert!(focus(&h) == View::Breakpoints && seen(&h, View::Breakpoints) && !seen(&h, View::Calls));
    does(&mut h, Do::PreviousTab);
    does(&mut h, Do::PreviousTab);
    assert!(focus(&h) == View::Log && seen(&h, View::Log), "around the end");

    // The seam beside it, whichever side that is on.
    for (v, more, less) in [
        (View::Structure, Do::Wider, Do::Narrower),
        (View::Bytes, Do::Wider, Do::Narrower),
        (View::Inspector, Do::Wider, Do::Narrower),
        (View::Disassembly, Do::Taller, Do::Shorter),
        (View::Registers, Do::Taller, Do::Shorter),
    ] {
        h.state_mut().panes.reveal(v);
        h.run_steps(30);
        let along = |h: &H| if more == Do::Wider { rect_of(h, v).width() } else { rect_of(h, v).height() };
        let before = along(&h);
        does(&mut h, more.clone());
        assert_eq!(along(&h), before + 40.0, "{v:?}");
        does(&mut h, less);
        assert_eq!(along(&h), before, "{v:?}");
    }
    // At the end of its way it changes nothing, and there is nothing to undo.
    h.state_mut().panes.reveal(View::Structure);
    for _ in 0..8 {
        does(&mut h, Do::Narrower);
    }
    assert_eq!(rect_of(&h, View::Structure).width(), 240.0);
    does(&mut h, Do::Undo);
    assert!(rect_of(&h, View::Structure).width() > 240.0);

    // Folded ones are on the way round, and come out.
    let mut h = app([1440.0, 900.0]);
    let at = title(&h, View::Inspector);
    click(&mut h, at);
    does(&mut h, Do::Hide);
    assert!(!seen(&h, View::Inspector));
    let mut round = vec![];
    for _ in 0..6 {
        press(&mut h, Modifiers::CTRL, Key::F6);
        let v = focus(&h);
        assert!(seen(&h, v), "{v:?} has the keyboard and cannot be seen");
        round.push(v);
    }
    let i = round.iter().position(|v| *v == View::Inspector).expect("the folded one was left out");
    assert!(round.iter().filter(|v| **v == View::Inspector).count() == 1 || i == 0, "{round:?}");
    assert_eq!(round.iter().collect::<std::collections::HashSet<_>>().len(), 5, "{round:?}");
}

#[test]
fn a_window_is_kept_on_top_by_command() {
    let mut t = Two::new();
    let a = t.pull_out(View::Structure);
    let ctx = t.ctx.clone();
    assert_eq!(t.demo.panes.front(), a);
    t.demo.run(&ctx, Do::OnTop);
    t.step(3);
    assert!(t.demo.panes.layout().windows[0].on_top && t.desk.borrow().log.contains(&(a, "on top".into())));
    t.demo.run(&ctx, Do::OnTop);
    assert!(!t.demo.panes.layout().windows[0].on_top);
}
