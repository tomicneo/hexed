//! Draper: glowing metal. Below 798 kelvin it is dark, above it glows: brightness is how recent something
//! is. Nothing travels; what was left behind cools where it is. Only errors are cold.
use super::{
    super::{
        anim::{List, Motion, Travel, reduced},
        moments::{self, Moment},
        stage::{Frame, Place, Scene, Wgsl},
        theme::*,
        widgets::glow,
    },
    Arrow, Caret, Corners, End, Here, Mark, Plate, Spec, State, Under, Wash, Weight, World,
    faces::{Faces, Own, jetbrains, windows},
    front, over_all, rounding, under,
};
use eframe::egui::{self, Align2, Color32, Context, Id, Mesh, Painter, Pos2, Rangef, Rect, Shape, Stroke, StrokeKind, Vec2, emath::easing, lerp, pos2, vec2};

pub struct Draper;

// ------------------------------------------------------------------ Heat

/// The colour of metal that is this hot, in kelvin. The accent runs from 1500 to 3400.
fn heat(kelvin: f32) -> Color32 {
    let t = ((kelvin - 1500.0) / 1900.0).max(0.0);
    let c = accent(t.min(1.0).powf(0.75));
    // Redder the colder, if the accent is a warm one.
    let warm = c.r() >= c.g() && c.g() >= c.b();
    if warm && kelvin < 1500.0 { Color32::from_rgb(c.r(), (c.g() as f32 * (0.25 + 0.75 * ((kelvin - 600.0) / 900.0).max(0.0))) as u8, c.b()) } else { c }
}

/// How bright that is, 1 from 2400 on.
fn shine(kelvin: f32) -> f32 {
    ((kelvin - 798.0) / 1602.0).clamp(0.0, 1.0).powi(2)
}

fn lit(kelvin: f32) -> Color32 {
    fade(heat(kelvin), shine(kelvin))
}

/// By radiation, which goes with the fourth power: fast at first, then for long.
fn cooled(kelvin: f32, secs: f32) -> f32 {
    kelvin * (1.0 + secs / 0.1167).powf(-1.0 / 3.0)
}

/// Seconds after which what glowed is taken to be dark.
const DARK: f32 = moments::LASTS as f32;

/// How hot the wire under the title bar is because of the program that is debugged, and how much of its
/// heat a crash took.
fn program(state: moments::State, secs: f32) -> (f32, f32) {
    use moments::State::*;
    match state {
        None => (0.0, 0.0),
        Running => (1800.0 - 1000.0 * (-secs / 0.25).exp(), 0.0),
        Stopped | Ended => (if secs < DARK { cooled(1800.0, secs) } else { 0.0 }, 0.0),
        Crashed => (0.0, (secs / 0.4).min(1.0)),
    }
}

/// A line of metal along `r`, hot as `at` says for shares of its length, with the light round it.
fn wire(p: &Painter, r: Rect, spill: f32, at: impl Fn(f32) -> Color32) {
    let (mut mesh, down) = (Mesh::default(), r.height() > r.width());
    const N: u32 = 40;
    let half = if down { r.width() } else { r.height() } / 2.0;
    let across = [(-half - spill, 0.0), (-half, 0.3), (-half, 1.0), (half, 1.0), (half, 0.3), (half + spill, 0.0)];
    for i in 0..=N {
        let t = i as f32 / N as f32;
        let c = at(t);
        for (off, share) in across {
            let q = if down { pos2(r.center().x + off, lerp(r.y_range(), t)) } else { pos2(lerp(r.x_range(), t), r.center().y + off) };
            mesh.colored_vertex(q, if share < 1.0 { fade(c, share * 0.8) } else { c });
        }
        if i > 0 {
            for k in [0, 2, 4] {
                let (a, b) = ((i - 1) * 6 + k, i * 6 + k);
                mesh.add_triangle(a, a + 1, b);
                mesh.add_triangle(b, b + 1, a + 1);
            }
        }
    }
    p.add(Shape::mesh(mesh));
}

/// Heated from below. Where the text stands it stays dark enough to be read.
fn heated(p: &Painter, r: Rect, kelvin: f32, share: f32) {
    let (c, most) = (heat(kelvin), shine(kelvin).powf(0.7) * share);
    let quiet = most.min(0.08);
    let mut mesh = Mesh::default();
    for (down, share) in [(0.0, quiet), (0.72, quiet), (0.88, most), (1.0, most)] {
        let y = lerp(r.y_range(), down);
        mesh.colored_vertex(pos2(r.left(), y), fade(c, share));
        mesh.colored_vertex(pos2(r.right(), y), fade(c, share));
    }
    for i in [0, 2, 4] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 2, i + 3, i + 1);
    }
    p.add(Shape::mesh(mesh));
}

/// Where one is: hottest in the middle, the ends lead the heat away.
fn held(t: f32) -> Color32 {
    heat(1400.0 + 2000.0 * (1.0 - (2.0 * t - 1.0).abs().powi(3)))
}

fn across(p: &Painter, r: Rect, from: Color32, to: Color32) {
    let mut mesh = Mesh::default();
    for (q, c) in [(r.left_top(), from), (r.right_top(), to), (r.right_bottom(), to), (r.left_bottom(), from)] {
        mesh.colored_vertex(q, c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
}

/// A row that is chosen: warm where it is held, at the left.
fn chosen(p: &Painter, r: Rect) {
    across(p, r, SELECT(), fade(SELECT(), 0.45));
    wire(p, Rect::from_min_size(r.min, vec2(2.0, r.height())), 5.0, held);
}

// ----------------------------------------------------------- What it remembers

fn remember<T: 'static + Clone + Send + Sync>(ctx: &Context, id: Id, v: T) {
    ctx.data_mut(|d| d.insert_temp(id, v));
}
fn recall<T: 'static + Clone + Send + Sync>(ctx: &Context, id: Id) -> Option<T> {
    ctx.data(|d| d.get_temp(id))
}
fn of_window(ctx: &Context, what: &str) -> Id {
    Id::unique(("draper", what, ctx.viewport_id()))
}
fn now(ctx: &Context) -> f64 {
    ctx.input(|i| i.time)
}

/// Seconds since something came up that says in every pass where it is.
#[derive(Clone, Copy)]
struct Since {
    rect: Rect,
    began: f64,
    pass: u64,
}

fn since(ctx: &Context, what: &str, rect: Rect) -> f32 {
    let (id, pass, now) = (of_window(ctx, what), ctx.cumulative_pass_nr(), now(ctx));
    let began = recall::<Since>(ctx, id).filter(|s| s.pass + 1 >= pass).map_or(now, |s| s.began);
    remember(ctx, id, Since { rect, began, pass });
    if reduced() { 1e3 } else { (now - began) as f32 }
}

/// The same for whoever comes later in the pass.
fn up(ctx: &Context, what: &str) -> Option<(Rect, f32)> {
    let s = recall::<Since>(ctx, of_window(ctx, what)).filter(|s| s.pass == ctx.cumulative_pass_nr())?;
    Some((s.rect, if reduced() { 1e3 } else { (now(ctx) - s.began) as f32 }))
}

/// Whether the background is this theme's own, bright enough for its wire to be the logo.
fn at_home(ctx: &Context) -> bool {
    change(ctx).is_some_and(|(_, to, _)| to.strength > 0.35 && [to.scene, Some(to.world)].iter().all(|w| w.is_some_and(|w| w.spec().key == "draper")))
}

/// How large the wire on the start screen is, and its middle, by where the small logo would be.
fn lamp(small: Rect) -> (Pos2, f32) {
    // As large as there is room for between the title bar and the name.
    let foot = small.center().y + 20.0;
    let r = ((foot - 62.0) / 2.0).clamp(24.0, 104.0);
    (pos2(small.center().x, foot - r), r)
}

// --------------------------------------------------------------- Painters

impl World for Draper {
    fn spec(&self) -> &'static Spec {
        &SPEC
    }

    /// It is there at once. The bytes it has left cool down.
    fn caret(&self, p: &Painter, c: &Caret) {
        for (r, age) in c.left {
            heated(p, *r, cooled(2400.0, *age), 1.0);
        }
        let r = c.rect;
        if c.other {
            p.rect_stroke(r, 2.0, Stroke::new(1.0, fade(FLOW(), if c.focused { 0.6 } else { 0.3 })), StrokeKind::Inside);
            return;
        }
        let plate = mix(BG(), HERE(), if c.focused { 1.0 } else { 0.62 });
        if c.focused {
            glow(p, r, BLOOM(), 12.0);
        }
        if c.insert {
            p.rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, plate);
        } else {
            p.rect_filled(r, 2.0, plate);
        }
        if let Some(x) = c.digit.filter(|_| c.focused) {
            p.hline(x, r.bottom() - 2.5, Stroke::new(1.5, if c.insert { HERE() } else { ON_HERE() }));
        }
    }

    fn wash(&self, p: &Painter, w: Wash, parts: &[(Rect, [f32; 4])]) {
        for (r, radii) in parts {
            let fill = |c: Color32| {
                p.rect_filled(*r, rounding(*radii), c);
            };
            let frame = |c: Color32| {
                p.rect_stroke(*r, rounding(*radii), Stroke::new(1.0, c), StrokeKind::Inside);
            };
            match w {
                Wash::NextRow => across(p, *r, fade(PRESS(), 0.28), fade(PRESS(), 0.04)),
                Wash::Written(t) => heated(p, *r, 1500.0 + 900.0 * t, t),
                _ => fill(w.color()),
            }
            match w {
                Wash::Diff => frame(LOW()),
                Wash::Hit => drop(p.hline(r.x_range(), r.bottom() - 1.0, Stroke::new(1.0, LINK()))),
                Wash::Found => frame(HERE()),
                _ => {}
            }
        }
    }

    fn under(&self, p: &Painter, u: Under, r: Rect) {
        match u {
            Under::Moved { age, .. } if let Some(c) = moved(age) => {
                // Shorter the longer ago.
                let wide = [1.0, 0.67, 0.33, 0.15][age as usize] * r.width();
                p.hline(r.left()..=r.left() + wide, r.bottom() - 1.5, Stroke::new(2.0, c));
            }
            // Quenched: the glow is gone at once, and steam rises.
            Under::Saved(t) => {
                p.hline(r.x_range(), r.bottom() - 1.75, Stroke::new(1.5, fade(mix(LINK(), EDIT(), 2.0 * t - 1.0), 2.0 * t)));
                p.hline(r.x_range().shrink(4.0 * (1.0 - t)), r.bottom() - 2.0 - 14.0 * (1.0 - t), Stroke::new(1.0, fade(LINK(), 0.6 * t)));
            }
            _ => under(p, u, r),
        }
    }

    fn mark(&self, p: &Painter, at: Pos2, m: Mark) {
        let square = |size: f32| Rect::from_center_size(at, Vec2::splat(size));
        let frame = |r: Rect, c: Color32| {
            p.rect_stroke(r, 0.0, Stroke::new(1.0, c), StrokeKind::Inside);
        };
        let triangle = |s: Vec2| vec![at, at - vec2(s.x, s.y / 2.0), at - vec2(s.x, -s.y / 2.0)];
        match m {
            // A fuse: a plate with the slot of the wire in it.
            Mark::Breakpoint { on, logs, conditional } => {
                let r = Rect::from_center_size(at, vec2(8.0, if logs { 4.0 } else { 8.0 }));
                if !on {
                    return frame(r, STOP());
                }
                p.rect_filled(r, 0.0, STOP());
                let slots: &[f32] = if conditional { &[-1.75, 1.75] } else if logs { &[] } else { &[0.0] };
                for x in slots {
                    p.rect_filled(Rect::from_center_size(at + vec2(*x, 0.0), vec2(1.5, 5.0)), 0.0, BG());
                }
            }
            Mark::Offer => frame(square(8.0), fade(STOP(), 0.55)),
            Mark::Switch { lit, hovered, broken } => {
                if lit > 0.0 && !broken {
                    p.rect_filled(square(8.0), 0.0, fade(STOP(), lit));
                    p.rect_filled(Rect::from_center_size(at, vec2(1.5, 5.0)), 0.0, fade(BG(), lit));
                }
                frame(square(8.0), if broken { ERROR() } else { mix(FAINT(), STOP(), lit.max(hovered as u8 as f32 * 0.5)) });
                if broken {
                    p.line_segment([at - vec2(3.0, -3.0), at + vec2(3.0, -3.0)], Stroke::new(1.0, ERROR()));
                }
            }
            Mark::Next(size) => {
                glow(p, Rect::from_center_size(at - vec2(size.x / 2.0, 0.0), size), BLOOM(), 8.0);
                p.add(Shape::convex_polygon(triangle(size), NEXT(), Stroke::NONE));
            }
            Mark::Then(size) => drop(p.add(Shape::convex_polygon(triangle(size), Color32::TRANSPARENT, Stroke::new(1.0, NEXT())))),
            Mark::Bookmark => drop(p.rect_filled(square(4.0), 0.0, LINK())),
            Mark::Unsaved => {
                glow(p, square(6.0), BLOOM(), 8.0);
                p.rect_filled(square(6.0), 0.0, EDIT());
            }
            Mark::Saved(t) => {
                p.rect_filled(square(6.0), 0.0, fade(mix(LINK(), EDIT(), 2.0 * t - 1.0), 2.0 * t));
                p.hline(Rangef::point(at.x).expand(4.0 * t), at.y - 3.0 - 12.0 * (1.0 - t), Stroke::new(1.0, fade(LINK(), t)));
            }
            Mark::State(State::Stopped, age) => {
                let hot = if reduced() { 0.0 } else { shine(cooled(2400.0, age)) };
                p.rect_filled(square(7.0), 0.0, mix(STOP(), HERE(), hot));
                p.rect_filled(Rect::from_center_size(at, vec2(1.5, 7.0)), 0.0, BG());
            }
            Mark::State(State::Running, _) => {
                glow(p, square(7.0), BLOOM(), 10.0);
                p.rect_stroke(square(8.0), 0.0, Stroke::new(2.0, HERE()), StrokeKind::Inside);
            }
            Mark::State(State::Bad, _) => drop(p.rect_filled(square(7.0), 0.0, ERROR())),
            Mark::State(State::Quiet, _) => frame(square(7.0), FAINT()),
            Mark::Ran(true, high) => drop(p.rect_filled(Rect::from_center_size(at, vec2(2.0, high)), 0.0, LOW())),
            Mark::Ran(false, _) => {}
        }
    }

    fn here(&self, p: &Painter, h: Here, r: Rect, shown: f32) {
        match h {
            Here::Tab => title_wire(p, r),
            Here::PaneTab => wire(p, Rect::from_min_max(pos2(r.left(), r.bottom() - 1.5), r.max), 4.0, |t| fade(held(t), 0.8 * shown)),
            Here::Rail => wire(p, Rect::from_min_max(r.min, pos2(r.left() + 2.0, r.bottom())), 14.0, |t| fade(held(t), shown * (1.0 - (2.0 * t - 1.0).powi(6)))),
            Here::Segment => {
                let r = r.shrink(1.0);
                p.rect_filled(r, 0.0, fade(SELECT(), shown));
                wire(p, Rect::from_min_size(r.min, vec2(r.width(), 1.5)), 5.0, |t| fade(held(t), shown));
            }
            Here::Line | Here::Row | Here::Cell | Here::Item => chosen(p, r),
        }
    }

    fn plate(&self, p: &Painter, k: Plate, r: Rect, hover: f32, down: bool) -> Color32 {
        let foot = Rect::from_min_max(pos2(r.left(), r.bottom() - 1.5), r.max);
        match k {
            // The longer it is pointed at the hotter; pressed, it loses that.
            Plate::Primary { enabled } => {
                let hover = if enabled && !down { hover } else { 0.0 };
                if hover > 0.0 {
                    glow(p, r, fade(BLOOM(), 1.6 * hover), 22.0);
                }
                let c = mix(PRESS(), HERE(), 0.45 * hover);
                p.rect_filled(r, 2.0, if down { mix(c, BG(), 0.18) } else { c });
                p.hline(r.x_range().shrink(1.0), r.top() + 0.5, Stroke::new(1.0, fade(HERE(), 0.55)));
                ON_PRESS()
            }
            Plate::Quiet => {
                p.rect(r, 2.0, fade(HOVER(), if down { 1.6 * hover } else { hover }), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
                if hover > 0.0 && !down {
                    wire(p, foot, 5.0, |t| fade(held(t), hover));
                }
                TEXT()
            }
            Plate::Icon => {
                p.rect_filled(r, 2.0, fade(if down { SELECT() } else { HOVER() }, hover));
                mix(DIM(), TEXT(), hover)
            }
            Plate::Chip { on } => {
                p.rect(r, 2.0, mix(fade(HOVER(), hover), SELECT(), on), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
                if on > 0.0 {
                    wire(p, foot, 3.0, |t| fade(held(t), on));
                }
                mix(mix(DIM(), TEXT(), hover), TEXT(), on)
            }
            // A slide in its slot, which glows where the current flows.
            Plate::Switch { on } => {
                p.rect(r, 2.0, fade(SELECT(), on), Stroke::new(1.0, mix(LINE_STRONG(), FAINT(), hover)), StrokeKind::Inside);
                let slide = Rect::from_center_size(pos2(lerp(r.left() + 9.0..=r.right() - 9.0, on), r.center().y), vec2(12.0, r.height() - 6.0));
                if on > 0.0 {
                    glow(p, slide, fade(BLOOM(), on), 10.0);
                }
                p.rect_filled(slide, 0.0, mix(DIM(), MID(), on));
                p.vline(slide.center().x, slide.y_range().shrink(3.0), Stroke::new(1.0, BG()));
                TEXT()
            }
            Plate::Field { focus, error, .. } => {
                p.rect_stroke(r, 2.0, Stroke::new(1.0, if error { ERROR() } else { LINE_STRONG() }), StrokeKind::Inside);
                if !error && focus > 0.0 {
                    wire(p, foot, 5.0, |t| fade(held(t), focus));
                }
                TEXT()
            }
        }
    }

    fn note(&self, error: bool) -> (egui::Frame, Color32, Color32) {
        let (fill, line, sign, text) = if error { (ERROR(), ERROR(), ON_ERROR(), ON_ERROR()) } else { (RAISED(), LINE_STRONG(), PRESS(), TEXT()) };
        (egui::Frame::NONE.fill(fill).stroke(Stroke::new(1.0, line)).corner_radius(2), sign, text)
    }

    fn focus(&self, p: &Painter, r: Rect, large: bool) {
        p.rect_stroke(r, 0.0, Stroke::new(1.0, fade(FLOW(), if large { 0.6 } else { 0.4 })), StrokeKind::Inside);
        corners(p, r, 4.0, Stroke::new(1.5, HERE()));
    }

    /// The scale of an instrument.
    fn head(&self, p: &Painter, r: Rect) {
        for i in 0..=((r.width() - 16.0) / 8.0) as i32 {
            let x = r.left() + 8.0 + i as f32 * 8.0;
            let long = i % 5 == 0;
            p.vline(x, Rangef::new(r.top() - 5.0, r.top() - if long { 0.0 } else { 2.0 }), Stroke::new(1.0, if long { LINE_STRONG() } else { LINE() }));
        }
    }

    /// Cut out hot, its edge cools.
    fn sheet(&self, p: &Painter, r: Rect, t: f32) {
        let secs = since(p.ctx(), "sheet", r);
        if secs < DARK {
            let c = fade(lit(cooled(2600.0, secs)), t);
            for (out, share) in [(0.0, 1.0), (1.0, 0.35), (2.0, 0.15)] {
                p.rect_stroke(r.expand(out), 2.0, Stroke::new(1.0, fade(c, share)), StrokeKind::Outside);
            }
            p.ctx().request_repaint();
        }
        wire(p, r.with_max_y(r.top() + 1.5), 9.0, |x| fade(held(x), t));
    }

    fn seam(&self, p: &Painter, r: Rect, t: f32) {
        wire(p, r, 6.0, |x| fade(held(x), t));
    }

    /// Two wires, and beside them how recently each part of the file was looked at.
    fn view(&self, p: &Painter, r: Rect, map: Rect, t: f32) {
        let ctx = p.ctx();
        let now = now(ctx);
        opened(p, map, now);
        let id = Id::unique(("draper-view", map.left() as i32, map.top() as i32, ctx.viewport_id()));
        let mut seen = recall::<Seen>(ctx, id).unwrap_or(Seen { at: r.y_range(), moved: -1e3, left: vec![] });
        seen.left.retain(|l| now - l.1 < GLOWS as f64);
        if seen.at != r.y_range() {
            // Of what is still on screen it is not gone.
            let old = seen.at;
            if seen.left.last().is_none_or(|l| (l.0.min - old.min).abs() > 1.5) {
                seen.left.push((old, now));
                seen.left.drain(..seen.left.len().saturating_sub(48));
            }
            (seen.at, seen.moved) = (r.y_range(), now);
        }
        let since = if reduced() { 1e3 } else { (now - seen.moved) as f32 };
        if !reduced() {
            for (y, left) in &seen.left {
                let c = lit(cooled(2300.0, (now - left) as f32));
                p.rect_filled(Rect::from_x_y_ranges(map.right() - 6.0..=map.right() - 3.0, *y), 0.0, c);
            }
            if !seen.left.is_empty() || since < DARK {
                ctx.request_repaint();
            }
        }
        remember(ctx, id, seen);
        p.rect_filled(r, 0.0, fade(HERE(), 0.07 + 0.07 * t));
        let hot = 700.0 * (-since / 0.25).exp() + 500.0 * t;
        for y in [r.top(), r.bottom()] {
            wire(p, Rect::from_x_y_ranges(r.x_range(), Rangef::point(y).expand(0.75)), 4.0 + hot / 200.0, |x| mix(held(x), heat(1500.0 + 2.0 * hot), hot / 1200.0));
        }
    }

    fn arrow(&self, p: &Painter, a: &Arrow) {
        let hot = a.taken == Some(true) || a.lit;
        let c = if hot { FLOW() } else { LINE_STRONG() };
        if a.taken == Some(false) {
            p.extend(Shape::dashed_line(a.path, Stroke::new(1.0, c), 2.0, 3.0));
        } else {
            p.add(Shape::line(a.path.to_vec(), Stroke::new(if hot { 1.5 } else { 1.0 }, c)));
        }
        if let Some((at, dir)) = a.head {
            p.add(Shape::convex_polygon(vec![at + dir * 3.5, at + dir.rot90() * 2.5, at - dir.rot90() * 2.5], c, Stroke::NONE));
        }
    }

    /// A filament. On the start screen it is the wire of the background, and only the caret is drawn here.
    fn logo(&self, p: &Painter, rect: Rect, alpha: f32) {
        let ctx = p.ctx();
        if rect.width() > 40.0 && at_home(ctx) {
            since(ctx, "lamp", rect);
            return;
        }
        let (c, r) = (rect.center(), rect.width() / 2.0);
        let w = (rect.width() * 0.085).max(1.3);
        let points: Vec<Pos2> = (0..6).map(|i| c + Vec2::angled(std::f32::consts::FRAC_PI_3 * (i as f32 + 0.5)) * r).collect();
        for (wide, share) in [(w + 5.0, 0.10), (w + 2.5, 0.22), (w, 1.0)] {
            p.add(Shape::closed_line(points.clone(), Stroke::new(wide, fade(if share == 1.0 { HERE() } else { PRESS() }, share * alpha))));
        }
        p.rect_filled(Rect::from_center_size(c, vec2(w * 1.2, r * 0.8)), 0.0, fade(MID(), alpha));
    }

    fn word(&self, p: &Painter, at: Pos2, alpha: f32) {
        p.text(at, Align2::CENTER_CENTER, "hexed", word(44.0), fade(HERE(), alpha));
    }

    fn ring(&self, p: &Painter, r: Rect, m: Moment, t: f32) {
        match m {
            // The place it went to is hot.
            Moment::Jump => {
                let (kelvin, share) = (cooled(2400.0, 0.9 * (1.0 - t.sqrt())), (4.0 * t).min(1.0));
                heated(p, r, kelvin, share);
                p.rect_stroke(r, 2.0, Stroke::new(1.5, fade(lit(kelvin), share)), StrokeKind::Outside);
            }
            // The fuse blows.
            Moment::Break => {
                glow(p, r.expand(3.0), fade(HERE(), 0.8 * t), 24.0);
                p.rect_filled(Rect::from_center_size(r.center(), vec2(2.0, 8.0 + 8.0 * t)), 0.0, fade(LOUD(), (2.0 * t).min(1.0)));
            }
            // A cold front goes over everything.
            Moment::Crash => {
                let (p, far) = over_all(p, r.center());
                front(&p, r.center(), far * (1.0 - t), &[(-140.0, 0.0), (-1.0, 0.16), (-1.0, 1.0), (1.0, 1.0), (1.0, 0.25), (9.0, 0.0)], fade(ERROR(), (3.0 * t).min(1.0)));
            }
            _ => {}
        }
    }

    fn feed(&self, ctx: &Context, f: &Frame, places: &[(Place, Rect)], own: &mut [[f32; 4]; 32]) {
        feed(ctx, f, places, own);
    }
}

/// Seconds for which the map shows where one was.
const GLOWS: f32 = 2.6;

#[derive(Clone)]
struct Seen {
    at: Rangef,
    moved: f64,
    left: Vec<(Rangef, f64)>,
}

/// Four corners of a frame.
fn corners(p: &Painter, r: Rect, long: f32, s: Stroke) {
    for (q, x, y) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.right_bottom(), -1.0, -1.0), (r.left_bottom(), 1.0, -1.0)] {
        p.line(vec![q + vec2(x * long, 0.0), q, q + vec2(0.0, y * long)], s);
    }
}

/// The line under the title bar: hot under the open tab, all along while a program runs, as far as a
/// search has come, and cold after a crash.
fn title_wire(p: &Painter, tab: Rect) {
    let ctx = p.ctx();
    let bar = tab.top() < 1.0;
    let all = if bar { ctx.content_rect() } else { p.clip_rect() };
    // The line goes on beyond the tabs, the open one ends where they are cut off.
    let tab = tab.intersect(p.clip_rect());
    let mut p = p.clone();
    p.set_clip_rect(all);
    let (state, began) = moments::state(ctx);
    let secs = if reduced() { 1e3 } else { (now(ctx) - began) as f32 };
    let (run, cold) = if bar { program(state, secs) } else { (0.0, 0.0) };
    let found = moments::alive(ctx).into_iter().rev().find_map(|h| if let Moment::Search(done) = h.what { Some(done) } else { None }).filter(|d| bar && *d < 1.0);
    let quenched = if bar { moments::shown(ctx, Moment::Save) } else { 0.0 };
    if secs < DARK {
        ctx.request_repaint();
    }
    if bar {
        since(ctx, "tab", tab);
    }
    let line = Rect::from_min_max(pos2(all.left(), tab.bottom() - 2.0), pos2(all.right(), tab.bottom()));
    let part = |x: f32| (x - all.left()) / all.width();
    // Where the heat of the tab has gone after a while; the rest of the line shows only what is hot.
    let away = 90.0 / all.width();
    let (a, b) = (part(tab.left()), part(tab.right()));
    let at = |x: f32| {
        let off = (a - x).max(x - b).max(0.0);
        let here = if off > 0.0 { 1500.0 - 760.0 * (off / away).min(1.0) } else { 1500.0 + 1500.0 * (1.0 - (2.0 * (x - a) / (b - a) - 1.0).abs().powi(3)) };
        let hot = here.max(run).max(if found.is_some_and(|d| x < d) { 1600.0 } else { 0.0 }) * (1.0 - 0.6 * quenched);
        let c = if off == 0.0 { mix(LINE_STRONG(), heat(hot), (hot - 900.0) / 500.0) } else { lit(hot) };
        mix(c, if off == 0.0 { ERROR() } else { Color32::TRANSPARENT }, cold)
    };
    // In pieces, so that the tab has enough of them.
    let ends = [0.0, (a - away).max(0.0), a, b, (b + away).min(1.0), 1.0];
    for w in ends.windows(2).filter(|w| w[1] > w[0]) {
        let piece = Rect::from_x_y_ranges(lerp(line.x_range(), w[0])..=lerp(line.x_range(), w[1]), line.y_range());
        wire(&p, piece, 7.0, |t| at(lerp(w[0]..=w[1], t)));
    }
}

/// The map of a file that was opened is written white hot from the top and cools behind that.
fn opened(p: &Painter, map: Rect, now: f64) {
    let Some(secs) = moments::alive(p.ctx()).into_iter().rev().find(|h| matches!(h.what, Moment::Open(_))).map(|h| (now - h.began) as f32) else { return };
    let map = Rect::from_x_y_ranges(map.left() + 12.0..=map.right() - 10.0, map.y_range());
    let row = map.height() / 60.0;
    for i in 0..60 {
        let y = i as f32 / 60.0;
        let age = secs - 0.6 * y;
        if age > 0.0 {
            let c = fade(lit(cooled(3000.0, age)), 0.45 * (1.0 - secs / DARK));
            p.rect_filled(Rect::from_min_size(pos2(map.left(), map.top() + y * map.height()), vec2(map.width(), row)), 0.0, c.additive());
        }
    }
    if secs < 0.6 {
        let y = map.top() + secs / 0.6 * map.height();
        wire(p, Rect::from_x_y_ranges(map.x_range(), y - 1.0..=y + 0.5), 8.0, held);
    }
    p.ctx().request_repaint();
}

/// How hot the hexagon is in the still picture.
const REST: f32 = 2700.0;

/// The hexagon of wire: how hot, and where the caret in it glows and cools like one that blinks. Both come
/// to rest with the time of the scene, at the still picture.
fn feed(ctx: &Context, f: &Frame, places: &[(Place, Rect)], own: &mut [[f32; 4]; 32]) {
    let size: [f32; 2] = ctx.content_rect().size().into();
    let card = f.size != size;
    let id = of_window(ctx, "tau");
    let now = now(ctx);
    let lively = if card {
        1.0 - f.still
    } else {
        let (tau, time) = recall::<(f32, f64)>(ctx, id).unwrap_or((f.tau, now));
        remember(ctx, id, (f.tau, now));
        if now > time { ((f.tau - tau) / (now - time) as f32).clamp(0.0, 1.0) } else { 0.0 }
    };
    let wave = |secs: f32| (std::f32::consts::TAU * f.tau / secs).sin();
    let blink = f.tau.rem_euclid(2.8);
    let off = if blink < 1.5 { (-blink / 0.10).exp() } else { 1.0 - (-(blink - 1.5) / 0.35).exp() };
    let (hot, caret) = (REST + 60.0 * lively * (wave(7.0) + wave(11.0)), 2500.0 - 900.0 * lively * off);
    own[1] = [caret, 1e4, 0.0, 0.0];
    if card {
        own[0] = [0.85 * f.size[0], 0.5 * f.size[1], 0.26 * f.size[1], hot - REST];
        return;
    }

    if let Some((small, secs)) = up(ctx, "lamp") {
        let (at, r) = lamp(small);
        // Switched on, it goes from red to white.
        let warms = secs < DARK && ctx.input(|i| i.focused);
        let on = if warms { 1.0 - (-secs / 0.2).exp() } else { 1.0 };
        own[0] = [at.x, at.y, r, hot * on - REST];
        own[1] = [caret * on, at.y + r + 6.0, 210.0, 0.0];
        if warms {
            ctx.request_repaint();
        }
    } else if places.iter().any(|p| p.0 == Place::Mark) {
        // Nothing is open, and the small logo is shown, as by another theme: then it goes round everything
        // that stands there, and has no caret.
        let (y, r) = (0.5 * (size[1] + 42.0), 0.36 * size[1]);
        own[0] = [0.5 * (size[0] + 50.0), y, r, hot - REST];
        own[1] = [0.0, y - 0.65 * r, 210.0, 0.0];
    } else {
        own[3][2] = 1.0;
    }
    let (run, cold) = program(moments::state(ctx).0, f.since);
    own[1][3] = run;
    if let Some((r, secs)) = up(ctx, "sheet") {
        own[2] = [r.center().x, r.center().y, r.width() / 2.0, r.height() / 2.0];
        own[3][0] = 1700.0 + 900.0 * (-secs / 0.25).exp();
    }
    own[3][1] = cold;
    if let Some((tab, _)) = up(ctx, "tab") {
        own[3][3] = tab.bottom();
    }
}

static SPEC: Spec = {
    use Role::*;
    Spec {
        key: "draper",
        name: "Draper",
        roles: COLORS,
        faces: Faces {
            key: "draper",
            ui: windows(BAHN, &[(b"wght", 400.0), (b"wdth", 100.0)], 1.0, Own::Geist(400.0)),
            small: windows(BAHN, &[(b"wght", 450.0), (b"wdth", 100.0)], 1.0, Own::Geist(450.0)),
            medium: windows(BAHN, &[(b"wght", 600.0), (b"wdth", 87.0)], 1.0, Own::Geist(560.0)),
            title: windows(BAHN, &[(b"wght", 600.0), (b"wdth", 87.0)], 1.0, Own::Geist(560.0)),
            note: windows(BAHN, &[(b"wght", 300.0), (b"wdth", 100.0)], 1.0, Own::Geist(350.0)),
            word: windows(BAHN, &[(b"wght", 300.0), (b"wdth", 75.0)], 1.0, Own::Geist(300.0)),
            mono: [jetbrains(450.0), jetbrains(450.0), jetbrains(600.0), jetbrains(800.0)],
        },
        corners: Corners::Round(2),
        motion: Motion { hover: [0.0, 0.26], open: Some([0.0, 0.22]), grow: 1.0, ease: easing::quadratic_out, travel: Travel::Now, caret: Travel::Now, scroll: 34.0, pace: 1.0, list: List::Now, glows: 2.1 },
        scene: Scene::Wgsl(Wgsl {
            source: include_str!("draper.wgsl"),
            bake: None,
            picture: None,
            scale: 1.0,
            ambient: |_| 1.0,
            still: 0.0,
            rooms: [1.0, 0.6, 0.45, 0.0, 0.5, 0.25],
            dense: 0.0,
            lingers: 0.0,
            lasts: |m| if matches!(m, Moment::Run | Moment::Stop | Moment::Crash | Moment::Exit) { DARK } else { 0.0 },
        }),
        solid: true,
        bars: [4.0, 6.0],
        weight: |b, _| if b == 0xFF { Weight::Strong } else { Weight::Normal },
        token: |t| if t == FLOW { Weight::Strong } else { Weight::Normal },
        follows: &[(PRESS, End::First), (ON_PRESS, End::First), (HERE, End::Second), (ON_HERE, End::Second), (EDIT, End::First), (STOP, End::First), (YOURS, End::First), (FLOW, End::Second), (BLOOM, End::First), (SELECT, End::First), (DIFF, End::First), (NEXT_ROW, End::First)],
        moved: |age| [0xFFE9CF, 0xFFB26B, 0xFF7A2E, 0xF0632C].get(age as usize).map(|c| rgb(*c)),
        shows: |m| match m {
            Moment::Jump => 0.9,
            Moment::Save => 0.26,
            Moment::Break | Moment::Crash => 0.4,
            _ => 0.0,
        },
    }
};

const BAHN: &[&str] = &["bahnschrift.ttf"];

#[rustfmt::skip]
const COLORS: [Color32; ROLES] = {
use Role::*;
palette(&[
    (BG, rgb(0x000000)), (RAISED, rgb(0x0C0907)), (HOVER, rgb(0x17110D)), (LINE, rgb(0x1D1612)), (LINE_STRONG, rgb(0x3A2C23)), (TEXT, rgb(0xF4ECE4)), (DIM, rgb(0xA89C90)), (FAINT, rgb(0x80736A)), (LOUD, rgb(0xFFF6EC)),
    (A0, rgb(0xFF6A00)), (A1, rgb(0xFFC586)), (PRESS, rgb(0xFF7A2E)), (ON_PRESS, rgb(0x140A04)), (LINK, rgb(0xD9B98C)), (WARN, rgb(0xEBD35A)), (ON_WARN, rgb(0x140A04)), (ERROR, rgb(0x9CC8FF)), (ON_ERROR, rgb(0x06121E)), (HERE, rgb(0xFFE3BC)), (ON_HERE, rgb(0x140A04)),
    (EDIT, rgb(0xFF8A3D)), (MOVED, rgb(0xFFE9CF)), (STOP, rgb(0xFF7A2E)), (NEXT, rgb(0xFFE9CF)), (YOURS, rgb(0xFF8A3D)), (CLOSE, rgb(0xB8431A)), (LIMIT, rgb(0x1A0E06)),
    (SELECT, wash(0xFF6A00, 0.28)), (DIFF, wash(0xFF6A00, 0.21)), (HIT, rgb(0x241A10)), (FOUND, rgb(0x4A3418)), (MARK, rgb(0x1A130C)), (NEAR, rgb(0x120C08)), (NEXT_ROW, wash(0xFF6A00, 0.17)),
    (FLOW, rgb(0xFFB26B)), (REGISTER, rgb(0xD8CABB)), (NUMBER, rgb(0xC9A27A)), (NAME, rgb(0xD9B98C)), (QUOTE, rgb(0xE8C9A0)), (COMMENT, rgb(0xA89C90)), (SIGN, rgb(0x80736A)), (LEAD, rgb(0x453830)),
    (ZERO, rgb(0x70635A)), (CONTROL, rgb(0x978774)), (ASCII, rgb(0xF4ECE4)), (HIGH, rgb(0xC9A27A)), (FF, rgb(0xB9854E)), (PLAIN, rgb(0xDDD3C9)), (LOW, rgb(0xF0632C)), (MID, rgb(0xFF982F)), (TOP, rgb(0xFFF3E6)),
    (MAP_ZERO, rgb(0x14100C)), (MAP_LOW, rgb(0x4A3E35)), (MAP_TEXT, rgb(0xEDE2D6)), (MAP_HIGH, rgb(0xA08C78)), (MEM_EXEC, rgb(0x7A3A10)), (MEM_WRITE, rgb(0x3A2C1C)), (MEM_BOTH, rgb(0x4A6A8A)), (MEM_READ, rgb(0x1D1612)),
    (SCRIM, wash(0, 0.65)), (SHADOW, wash(0, 0.78)), (BLOOM, wash(0xFF7A2E, 0.35)),
])};
