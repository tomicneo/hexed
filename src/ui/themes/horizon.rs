//! Horizon: gravity, in black and white only. Every colour has as much red as green and blue.
//!
//! The background is a black hole. The rings of its disc are the open file from its beginning, outside, to
//! its end: bright where it is dense, dark where there is nothing but zeroes. Whatever moves falls or orbits.
use super::{Arrow, Caret, Corners, End, Here, Mark, Plate, Spec, State as Mood, Under, Wash, Weight, World, faces::{Faces, geist, jetbrains}, front, hatch, over_all, rounding, under};
use crate::ui::{
    anim::{self, List, Motion, Travel},
    moments::{self, Moment, State},
    stage::{self, Bake, Frame, Place, Scene, Wgsl},
    theme::{self, ByteColors, Role::{self, *}, fade, mix, palette, rgb, role, wash, word},
};
use eframe::egui::{
    self, Align2, Color32, Context, Id, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
    emath::{GuiRounding, Rot2, easing},
    epaint::{CornerRadiusF32, PathShape, PathStroke, RoundedRect, tessellator::path::rounded_rectangle},
    lerp, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use std::{
    f32::consts::{FRAC_PI_2, FRAC_PI_3, PI, TAU},
    fmt::Debug,
    hash::Hash,
};

pub struct Horizon;

/// What the start screen says about itself: in which pass, where the name stands, and how far it has come in.
#[derive(Clone, Copy)]
struct Start {
    pass: u64,
    name: Pos2,
    shown: f32,
}

/// What the background remembers from frame to frame, for every window.
#[derive(Clone, Default)]
struct Memory {
    time: f64,
    /// Where the hole was, and since when it is there.
    at: Pos2,
    placed: f64,
    /// How far the disc was turned by what went on, beyond its own time.
    turned: f32,
    /// Edits, by how far into the file they are.
    edits: Vec<f32>,
}

const RINGS: usize = 48;
const SATELLITES: usize = 24;

/// Something kept for a window. Never while the context is being written to, or both wait for ever.
fn put<T: Clone + Send + Sync + 'static>(ctx: &Context, what: impl Hash + Debug, v: T) {
    let id = Id::unique(("horizon", what, ctx.viewport_id()));
    ctx.data_mut(|d| d.insert_temp(id, v));
}
fn get<T: Clone + Send + Sync + 'static>(ctx: &Context, what: impl Hash + Debug) -> Option<T> {
    let id = Id::unique(("horizon", what, ctx.viewport_id()));
    ctx.data(|d| d.get_temp(id))
}

fn circle(at: Pos2, r: f32, from: f32, to: f32) -> Vec<Pos2> {
    let n = ((to - from).abs() * r.max(4.0) / 1.5).ceil().clamp(8.0, 96.0);
    (0..=n as usize).map(|i| at + r * Vec2::angled(lerp(from..=to, i as f32 / n))).collect()
}

/// The line round a box. As a path it keeps its form, where the corners of boxes are brought into that of the theme.
fn contour(r: Rect, radii: CornerRadiusF32) -> Vec<Pos2> {
    let mut path = vec![];
    rounded_rectangle(&mut path, RoundedRect::new(r, radii));
    path
}

/// Corners where a thing begins and where it ends, open in between.
fn brackets(p: &Painter, rows: &[Rect], leg: f32, s: Stroke) {
    if let [first, .., last] | [first @ last] = rows {
        let (a, b) = (first.shrink(0.5), last.shrink(0.5));
        for (at, x, y) in [(a.left_top(), leg, leg), (a.left_bottom(), leg, -leg), (b.right_top(), -leg, leg), (b.right_bottom(), -leg, -leg)] {
            p.line(vec![at + vec2(x, 0.0), at, at + vec2(0.0, y)], s);
        }
    }
}

/// How round `r` becomes, and no rounder than looks well round several rows.
fn round(r: Rect) -> f32 {
    theme::corners().radius(5.0, r.size()).min(9.0)
}

/// One line round boxes that stand on each other.
fn outline(p: &Painter, parts: &[Rect], s: Stroke) {
    let mut from = 0;
    while from < parts.len() {
        // Parts that do not touch have lines of their own.
        let touch = |a: &Rect, b: &Rect| (a.bottom() - b.top()).abs() < 1.0 && a.left() < b.right() && b.left() < a.right();
        let to = (from + 1..parts.len()).find(|&i| !touch(&parts[i - 1], &parts[i])).unwrap_or(parts.len());
        let group = &parts[from..to];
        let inset = s.width / 2.0;
        let mut corners: Vec<Pos2> = vec![];
        for (i, r) in group.iter().enumerate() {
            let next = group.get(i + 1).map_or(r.bottom() - inset, |n| if n.right() > r.right() { n.top() + inset } else { r.bottom() - inset });
            let top = if i == 0 { r.top() + inset } else { corners[corners.len() - 1].y };
            corners.extend([pos2(r.right() - inset, top), pos2(r.right() - inset, next)]);
        }
        for (i, r) in group.iter().enumerate().rev() {
            let next = if i == 0 { r.top() + inset } else if group[i - 1].left() < r.left() { group[i - 1].bottom() - inset } else { r.top() + inset };
            let bottom = if i + 1 == group.len() { r.bottom() - inset } else { corners[corners.len() - 1].y };
            corners.extend([pos2(r.left() + inset, bottom), pos2(r.left() + inset, next)]);
        }
        corners.dedup_by(|a, b| a.distance(*b) < 0.5);
        let most = round(group[0]);
        let n = corners.len();
        let mut path = vec![];
        for i in 0..n {
            let (a, c, b) = (corners[(i + n - 1) % n], corners[i], corners[(i + 1) % n]);
            let (to_a, to_b) = (a - c, b - c);
            let r = most.min(to_a.length() / 2.0).min(to_b.length() / 2.0);
            let (u, v) = (to_a.normalized() * r, to_b.normalized() * r);
            // A quarter of a circle, also where it turns the other way.
            path.extend((0..=6).map(|k| {
                let t = k as f32 / 6.0 * FRAC_PI_2;
                c + u * (1.0 - t.sin()) + v * (1.0 - t.cos())
            }));
        }
        p.add(Shape::closed_line(path, s));
        from = to;
    }
}

impl World for Horizon {
    fn spec(&self) -> &'static Spec {
        &SPEC
    }

    fn caret(&self, p: &Painter, c: &Caret) {
        let r = c.rect;
        if c.other {
            p.rect_stroke(r, 7.0, Stroke::new(1.0, role(if c.focused { COMMENT } else { LEAD })), StrokeKind::Inside);
            return;
        }
        let light = mix(role(BG), role(HERE), if c.focused { 1.0 } else { 0.72 });
        if c.insert {
            p.vline(r.left(), r.top() + 2.0..=r.bottom(), Stroke::new(2.0, light));
            p.circle_filled(pos2(r.left(), r.top() + 1.0), 2.5, light);
        } else {
            p.rect_filled(r, 7.0, light);
        }
        if let Some(x) = c.digit.filter(|_| c.focused) {
            // Not lower, where the circle is narrower than two digits.
            p.hline(x.shrink(1.0), r.bottom() - 4.0, Stroke::new(1.5, role(if c.insert { HERE } else { ON_HERE })));
        }
    }

    fn wash(&self, p: &Painter, w: Wash, parts: &[(Rect, [f32; 4])]) {
        for (r, radii) in parts {
            let radii = rounding(*radii);
            let frame = |width: f32, c: Role| {
                p.rect_stroke(*r, radii, Stroke::new(width, role(c)), StrokeKind::Inside);
            };
            let fill = |c: Color32| {
                p.rect_filled(*r, radii, c);
            };
            match w {
                Wash::Select { .. } => {
                    let of = |v: u8| if v > 0 { round(*r) } else { 0.0 };
                    let path = contour(*r, CornerRadiusF32 { nw: of(radii.nw), ne: of(radii.ne), sw: of(radii.sw), se: of(radii.se) });
                    p.add(Shape::convex_polygon(path, w.color(), Stroke::NONE));
                }
                Wash::Diff => {
                    fill(w.color());
                    hatch(p, *r, 5.0, Stroke::new(1.0, role(LEAD)));
                }
                Wash::Hit => {
                    fill(w.color());
                    frame(1.0, DIM);
                }
                Wash::Found => {
                    fill(w.color());
                    frame(2.0, LINK);
                }
                Wash::Next | Wash::NextRow => {
                    fill(role(NEXT_ROW));
                    frame(1.0, NEXT);
                }
                Wash::Mark => {
                    fill(w.color());
                }
                Wash::Written(t) => fill(fade(role(EDIT), 0.35 * t)),
                _ => fill(w.color()),
            }
        }
        let parts: Vec<Rect> = parts.iter().map(|p| p.0).collect();
        match w {
            Wash::Select { strong, .. } => outline(p, &parts, Stroke::new(1.0, role(if strong { LINK } else { COMMENT }))),
            Wash::Mark => brackets(p, &parts, 4.0, Stroke::new(1.0, role(LINK))),
            _ => {}
        }
    }

    fn under(&self, p: &Painter, u: Under, r: Rect) {
        // What was edited is the trail of something small that circles it, and falls in when that is saved.
        let trail = |t: f32| {
            let (y, from, to) = (r.top() + 2.5, r.left(), r.right() + 2.0);
            let mut line = Mesh::default();
            for (x, a) in [(from, 0.25), (to, 1.0)] {
                line.colored_vertex(pos2(x, y - 0.5), fade(role(EDIT), a * t));
                line.colored_vertex(pos2(x, y + 0.5), fade(role(EDIT), a * t));
            }
            line.add_triangle(0, 1, 2);
            line.add_triangle(1, 2, 3);
            p.add(Shape::mesh(line));
            // Not at an even pace: slowly at first, then all at once.
            let (from, into) = (pos2(to, y), pos2(r.right() - 8.0, r.center().y));
            let way = from - into;
            let near = t.max(0.0).powf(0.25);
            p.circle_filled(into + near * (Rot2::from_angle((1.0 - near) * 9.0) * way), 2.0, role(EDIT));
        };
        match u {
            Under::Edited => trail(1.0),
            Under::Saved(t) => trail(t),
            Under::Moved { age: 0, .. } => {
                let y = r.bottom() - 1.5;
                p.extend(Shape::dotted_line(&[pos2(r.left() + 1.0, y), pos2(r.right(), y)], role(MOVED), 4.0, 0.9));
            }
            // Its corners are drawn with its ground.
            Under::Bookmark => {}
            Under::Leads => {
                p.hline(r.x_range(), (r.bottom() - 2.5).round_to_pixels(p.pixels_per_point()), Stroke::new(1.0, role(MEM_EXEC)));
            }
            Under::Pointed => {
                p.hline(r.x_range(), r.bottom() - 2.5, Stroke::new(1.5, role(LINK)));
            }
            _ => under(p, u, r),
        }
    }

    fn mark(&self, p: &Painter, at: Pos2, m: Mark) {
        let (stop, bg) = (role(STOP), role(BG));
        let ring = |r: f32, w: f32, c: Color32| {
            p.circle_stroke(at, r, Stroke::new(w, c));
        };
        let dot = |r: f32, c: Color32| {
            p.circle_filled(at, r, c);
        };
        // A small thing round a larger one, `t` still out.
        let pair = |t: f32| {
            dot(2.5, role(EDIT));
            let near = t.powf(0.25);
            p.circle_filled(at + 5.5 * near * Vec2::angled(-0.7 - 9.0 * (1.0 - near)), 1.2, role(EDIT));
        };
        match m {
            Mark::Breakpoint { on: false, .. } => ring(3.5, 1.2, stop),
            Mark::Breakpoint { logs: true, .. } => {
                ring(3.6, 1.0, stop);
                dot(1.5, stop);
            }
            Mark::Breakpoint { conditional: true, .. } => {
                p.add(Shape::line(circle(at, 3.0, 0.75, TAU - 0.75), Stroke::new(2.6, stop)));
            }
            Mark::Breakpoint { .. } => {
                dot(4.2, stop);
                dot(1.4, bg);
            }
            Mark::Offer => ring(3.0, 1.0, fade(stop, 0.4)),
            Mark::Switch { lit, hovered, broken } => {
                ring(4.5, 1.2, if broken { role(ERROR) } else { mix(role(FAINT), stop, lit.max(hovered as u8 as f32 * 0.5)) });
                if broken {
                    p.line_segment([at + vec2(-3.0, 3.0), at + vec2(3.0, -3.0)], Stroke::new(1.5, role(ERROR)));
                } else if lit > 0.0 {
                    dot(4.5 * lit, fade(stop, lit));
                    dot(1.5 * lit, bg);
                }
            }
            Mark::Next(s) | Mark::Then(s) => {
                let shape = vec![at, at - vec2(s.x, s.y / 2.0), at - vec2(s.x, -s.y / 2.0)];
                let (fill, line) = if let Mark::Next(_) = m { (role(NEXT), Stroke::NONE) } else { (Color32::TRANSPARENT, Stroke::new(1.0, role(NEXT))) };
                p.add(Shape::convex_polygon(shape, fill, line));
            }
            Mark::Bookmark => brackets(p, &[Rect::from_center_size(at, Vec2::splat(8.0))], 2.2, Stroke::new(1.2, role(LINK))),
            Mark::Unsaved => pair(1.0),
            Mark::Saved(t) => pair(t),
            // The point that went round meets the middle.
            Mark::State(Mood::Stopped, age) => {
                let t = if anim::reduced() { 1.0 } else { (age / 0.2).clamp(0.0, 1.0) };
                dot(3.6 * (0.4 + 0.6 * t), role(HERE));
            }
            Mark::State(Mood::Running, age) => {
                ring(3.4, 1.0, role(DIM));
                p.circle_filled(at + 3.4 * Vec2::angled(age / 1.6 * TAU * anim::amount()), 1.7, role(LINK));
                if stage::awake(p.ctx()) {
                    p.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                }
            }
            Mark::State(Mood::Bad, _) => {
                dot(3.8, role(ERROR));
                p.line_segment([at + vec2(-3.5, 3.5), at + vec2(3.5, -3.5)], Stroke::new(1.6, bg));
            }
            Mark::State(Mood::Quiet, _) => ring(3.0, 1.0, role(FAINT)),
            Mark::Ran(true, _) => dot(1.0, role(DIM)),
            Mark::Ran(false, _) => {}
        }
    }

    fn here(&self, p: &Painter, h: Here, r: Rect, shown: f32) {
        let pill = |r: Rect, c: Color32| {
            p.rect_filled(r, 8.0, fade(c, shown));
        };
        match h {
            Here::Tab => {
                let home = pos2(r.left() + 6.0, r.center().y);
                // Once round the name whenever the tab changes, to rest below it. Before the name it would read as not saved.
                let now = p.ctx().input(|i| i.time);
                // The picker has one too.
                let of = ("tab", p.layer_id());
                let (x, mut began) = get::<(f32, f64)>(p.ctx(), of).unwrap_or((r.left(), -1.0));
                if (x - r.left()).abs() > 0.5 && now - began > 0.6 {
                    began = now;
                }
                put(p.ctx(), of, (r.left(), began));
                let t = if anim::reduced() { 1.0 } else { ((now - began) as f32 / (0.6 * anim::amount())).clamp(0.0, 1.0) };
                let turn = FRAC_PI_2 + TAU * easing::cubic_out(t);
                if t < 1.0 {
                    p.ctx().request_repaint();
                }
                let half = vec2(r.width() / 2.0 - 6.0, 14.0);
                let on = |a: f32| pos2(home.x + half.x * (1.0 + a.cos()), home.y + half.y * a.sin());
                if t < 1.0 {
                    let tail: Vec<Pos2> = (0..=12).map(|i| on(turn - 1.1 * (1.0 - t) * i as f32 / 12.0)).collect();
                    p.add(Shape::line(tail, Stroke::new(1.0, fade(role(HERE), 0.6 * (1.0 - t)))));
                }
                p.circle_filled(on(turn), 2.5, fade(role(HERE), shown));
            }
            Here::PaneTab => {
                p.circle_filled(pos2(r.center().x, r.bottom() - 3.0), 1.5, fade(role(HERE), shown));
            }
            Here::Rail => {
                p.circle_filled(pos2(r.left() + 5.5, r.center().y), 1.75, fade(role(HERE), shown));
            }
            Here::Segment => pill(r.shrink(3.0), role(SELECT)),
            Here::Line => pill(r, mix(role(BG), role(SELECT), 0.72)),
            Here::Row | Here::Cell | Here::Item => pill(r, mix(role(BG), role(SELECT), 0.85)),
        }
    }

    fn plate(&self, p: &Painter, k: Plate, r: Rect, hover: f32, down: bool) -> Color32 {
        let inner = r.shrink(if down { 1.0 } else { 0.0 });
        match k {
            Plate::Primary { enabled } => {
                p.rect_filled(inner, 8.0, role(PRESS));
                // Something begins to circle it.
                if enabled && hover > 0.0 {
                    p.rect_stroke(r.expand(1.0 + 2.0 * hover), 8.0, Stroke::new(1.0, fade(role(LINK), 0.7 * hover)), StrokeKind::Inside);
                }
                role(ON_PRESS)
            }
            Plate::Quiet => {
                p.rect(inner, 8.0, fade(role(HOVER), hover), Stroke::new(1.0, mix(role(LINE_STRONG), role(LINK), hover)), StrokeKind::Inside);
                role(TEXT)
            }
            Plate::Icon => {
                p.rect_filled(r, 7.0, fade(role(HOVER), hover));
                mix(role(DIM), role(TEXT), hover)
            }
            Plate::Chip { on } => {
                let line = mix(mix(role(LINE_STRONG), role(FAINT), hover), role(LINK), on);
                p.rect(r, 6.0, mix(fade(role(HOVER), hover), role(SELECT), on), Stroke::new(1.0, line), StrokeKind::Inside);
                mix(mix(role(DIM), role(TEXT), hover), role(LINK), on)
            }
            // A dark disc that passes before a bright one.
            Plate::Switch { on } => {
                p.rect(r, 9.0, mix(role(BG), role(HERE), on), Stroke::new(1.0, mix(mix(role(LINE_STRONG), role(FAINT), hover), role(HERE), on)), StrokeKind::Inside);
                let at = pos2(lerp(r.left() + 9.0..=r.right() - 9.0, on), r.center().y);
                p.circle(at, 5.0, mix(role(BG), role(ON_HERE), on), Stroke::new(1.5, mix(role(DIM), role(ON_HERE), on)));
                role(TEXT)
            }
            Plate::Field { focus, error, .. } => {
                if error {
                    let r = r.shrink(0.75);
                    let mut path = contour(r, theme::corners().radius(8.0, r.size()).into());
                    path.push(path[0]);
                    p.extend(Shape::dashed_line(&path, Stroke::new(1.5, role(ERROR)), 4.0, 3.0));
                } else {
                    p.rect_stroke(r, 8.0, Stroke::new(1.0 + 0.5 * focus, mix(role(LINE_STRONG), role(LINK), focus)), StrokeKind::Inside);
                }
                role(TEXT)
            }
        }
    }

    fn note(&self, error: bool) -> (egui::Frame, Color32, Color32) {
        let (fill, line, ink) = if error { (role(ERROR), role(ERROR), role(ON_ERROR)) } else { (role(RAISED), role(LINE_STRONG), role(TEXT)) };
        (egui::Frame::NONE.fill(fill).stroke(Stroke::new(1.0, line)).corner_radius(10), ink, ink)
    }

    fn focus(&self, p: &Painter, r: Rect, large: bool) {
        let (r, w) = if large { (r.expand(1.0), 1.5) } else { (r, 1.0) };
        p.rect_stroke(r, 10.0, Stroke::new(w, role(LINK)), StrokeKind::Inside);
    }

    /// Light bends round what lies over everything, and more of it comes from the left.
    fn sheet(&self, p: &Painter, r: Rect, t: f32) {
        let mut path = contour(r.shrink(0.5), theme::corners().radius(12.0, r.size()).into());
        path.push(path[0]);
        // Long sides in short pieces, since a brightness belongs to a point.
        let fine = path.windows(2).flat_map(|w| {
            let n = (w[0].distance(w[1]) / 12.0).ceil().max(1.0) as usize;
            (0..n).map(move |i| w[0] + (w[1] - w[0]) * (i as f32 / n as f32))
        });
        let (points, light) = (fine.collect(), role(LINK));
        let stroke = PathStroke::new_uv(1.5, move |_, at| {
            let v = (at - r.center()) / r.size() * 2.0;
            // How far round from the left it is, 0 to 1.
            let round = v.y.atan2(-v.x).abs() / PI;
            fade(light, (0.95 - 0.8 * round) * ((t * 1.25 - round) * 6.0).clamp(0.0, 1.0))
        });
        p.add(PathShape { points, closed: true, fill: Color32::TRANSPARENT, stroke });
    }

    /// A lens: thick in the middle, nothing at its ends.
    fn seam(&self, p: &Painter, r: Rect, t: f32) {
        let (along, across) = if r.width() > r.height() { (vec2(r.width(), 0.0), Vec2::DOWN) } else { (vec2(0.0, r.height()), Vec2::RIGHT) };
        let side = |k: f32| (0..=32).map(move |i| i as f32 / 32.0).map(move |a| r.center() + along * (a - 0.5) * k + across * (k * 1.1 * (a * PI).sin()));
        p.add(Shape::convex_polygon(side(1.0).chain(side(-1.0)).collect(), fade(role(LINK), t), Stroke::NONE));
    }

    fn view(&self, p: &Painter, r: Rect, _map: Rect, t: f32) {
        p.rect(r, 7.0, fade(role(LINK), 0.10 + 0.06 * t), Stroke::new(1.0 + 0.5 * t, role(LINK)), StrokeKind::Inside);
    }

    /// An arc from one line to the other.
    fn arrow(&self, p: &Painter, a: &Arrow) {
        let strong = a.taken == Some(true) || a.lit;
        let c = if strong { role(LINK) } else { role(LEAD) };
        let path = match *a.path {
            [first, _, _, .., last] if first.x == last.x => {
                let (wide, high) = (first.x - a.path[2].x, last.y - first.y);
                // The taller, the more upright in the middle.
                let n = 2.0 + (high.abs() / 60.0).min(6.0);
                let steps = 40;
                (0..=steps)
                    .map(|i| {
                        // More points at the ends, where it bends.
                        let t = 0.5 - 0.5 * (i as f32 / steps as f32 * PI).cos();
                        pos2(first.x - wide * (1.0 - (1.0 - 2.0 * t).abs().powf(n)).max(0.0).powf(1.0 / n), first.y + high * t)
                    })
                    .collect()
            }
            // Only one of its ends is in view.
            [first, .., last] if a.path.len() == 4 => {
                let (near, far, turned) = if (first.x - last.x) > 0.0 { (first, last, false) } else { (last, first, true) };
                let (wide, high) = (near.x - far.x, far.y - near.y);
                let bend = high.abs().min(24.0) * high.signum();
                let mut out: Vec<Pos2> = (0..=12).map(|i| Vec2::angled(i as f32 / 12.0 * FRAC_PI_2)).map(|v| pos2(near.x - wide * v.y, near.y + bend * (1.0 - v.x))).chain([far]).collect();
                if turned {
                    out.reverse();
                }
                out
            }
            _ => a.path.to_vec(),
        };
        if a.taken == Some(false) {
            p.extend(Shape::dashed_line(&path, Stroke::new(1.0, role(FAINT)), 3.0, 3.0));
        } else {
            p.add(Shape::line(path, Stroke::new(if a.taken == Some(true) { 1.5 } else { 1.0 }, c)));
        }
        if let Some((at, dir)) = a.head {
            p.add(Shape::convex_polygon(vec![at + dir * 3.5, at + dir.rot90() * 2.5, at - dir.rot90() * 2.5], c, Stroke::NONE));
        }
    }

    fn logo(&self, p: &Painter, rect: Rect, alpha: f32) {
        if rect.width() > 30.0 && ours(p.ctx()) {
            // The hole itself stands in for it, above the name.
            let name = rect.center() + vec2(0.0, 58.0 - (1.0 - alpha) * 14.0);
            put(p.ctx(), "start", Start { pass: p.ctx().cumulative_pass_nr(), name, shown: alpha });
            return;
        }
        let (c, r) = (rect.center(), rect.width() / 2.0);
        let w = (rect.width() * 0.09).max(1.4);
        let hexagon = (0..6).map(|i| c + (r - w / 2.0) * Vec2::angled(FRAC_PI_3 * i as f32 - FRAC_PI_2)).collect();
        p.add(Shape::closed_line(hexagon, Stroke::new(w, fade(role(LINK), alpha))));
        // A small one: its ring, and the disc that passes before it.
        p.circle_stroke(c, r * 0.40, Stroke::new(w * 0.62, fade(role(LINK), alpha)));
    }

    fn word(&self, p: &Painter, at: Pos2, alpha: f32) {
        const SIZE: f32 = 40.0;
        const APART: f32 = 0.22 * SIZE;
        let mut job = LayoutJob::default();
        job.append("hexed", 0.0, TextFormat { extra_letter_spacing: APART, ..TextFormat::simple(word(SIZE), fade(role(LINK), alpha)) });
        let g = p.layout_job(job);
        // What comes after the last letter does not count.
        p.galley(Align2::CENTER_CENTER.anchor_size(at + vec2(APART / 2.0, 0.0), g.size()).min, g, role(LINK));
    }

    fn ring(&self, p: &Painter, r: Rect, m: Moment, t: f32) {
        let c = r.center();
        match m {
            Moment::Jump => {
                // `t` comes as a square, for a ring that slows down.
                let age = (1.0 - t.sqrt()) * (SPEC.shows)(m);
                let from = moments::alive(p.ctx()).iter().rev().find(|h| h.what == m).and_then(|h| get::<(f64, Pos2)>(p.ctx(), "jump").filter(|j| j.0 == h.began)).map(|j| j.1);
                if let Some(a) = from.filter(|a| a.distance(c) > 40.0 && age < FLIGHT + WAKE + 0.02) {
                    // Where the caret was, at a share of the time it takes.
                    let d = c - a;
                    let lift = vec2(0.0, -(0.12 * d.length()).min(6.0));
                    let on = |t: f32| a + d * easing::cubic_out(t) + lift * (t * PI).sin();
                    // The caret starts a frame later than it was sent, and is never behind its wake.
                    let at = |age: f32| ((age - 0.02) / FLIGHT).clamp(0.0, 1.0);
                    let (tail, head) = (at(age - WAKE), at(age));
                    let points: Vec<Pos2> = (0..=24).map(|i| on(lerp(tail..=head, i as f32 / 24.0))).collect();
                    let (light, first, long) = (role(LINK), points[0], points[24] - points[0]);
                    if long.length() > 2.0 {
                        let bright = move |_, at: Pos2| fade(light, ((at - first).dot(long) / long.length_sq()).clamp(0.0, 1.0));
                        p.add(PathShape { points, closed: false, fill: Color32::TRANSPARENT, stroke: PathStroke::new_uv(1.5, bright) });
                    }
                }
                if age >= FLIGHT {
                    let k = 1.0 - (age - FLIGHT) / RING;
                    p.rect_stroke(r.expand(14.0 * k * k), 7.0, Stroke::new(1.5, fade(role(HERE), (1.4 * k).min(1.0))), StrokeKind::Outside);
                }
            }
            Moment::Break => {
                p.circle_stroke(c, 18.0 - 13.0 * t, Stroke::new(1.0 + t, fade(role(STOP), t)));
            }
            // Rings fall in from the edges of the window, faster and faster, and one comes back out broken.
            Moment::Crash => {
                const FALLS: f32 = 0.7;
                let s = 1.0 - t;
                let (over, far) = over_all(p, c);
                for (i, light) in [1.0, 0.55, 0.3].into_iter().enumerate() {
                    let s = ((s - 0.07 * i as f32) / (FALLS - 0.14)).clamp(0.0, 1.0);
                    if s > 0.0 && s < 1.0 {
                        let c = fade(role(ERROR), light * (0.35 + 0.65 * s));
                        front(&over, r.center(), far * (1.0 - s * s * s), &[(-1.2, 0.0), (-0.5, 0.9), (0.5, 0.9), (2.0, 0.16), (6.0 + 90.0 * s, 0.0)], c);
                    }
                }
                let out = (s - FALLS) / (1.0 - FALLS);
                if out > 0.0 {
                    let gap = -FRAC_PI_3;
                    p.add(Shape::line(circle(c, 5.0 + 15.0 * out, gap + 0.35, gap + TAU - 0.35), Stroke::new(2.0 - out, fade(role(ERROR), 1.0 - out))));
                }
            }
            _ => {}
        }
    }

    fn feed(&self, ctx: &Context, f: &Frame, _: &[(Place, Rect)], own: &mut [[f32; 4]; 32]) {
        let window = f.size == <[f32; 2]>::from(ctx.content_rect().size());
        let mut m = Some(ctx).filter(|_| window).and_then(|c| get::<Memory>(c, "memory")).unwrap_or_default();
        let now = ctx.input(|i| i.time);
        let dt = (now - m.time).clamp(0.0, 0.05) as f32;
        m.time = now;
        // Seconds since the last of its kind.
        let since = |w: Moment| f.events.iter().filter(|e| e[4] == w.number() as f32).map(|e| e[5]).reduce(f32::min);

        // ---- Where it is
        let whole = Rect::from_min_size(Pos2::ZERO, f.size.into());
        let began = get::<Start>(ctx, "start").filter(|s| window && s.pass == ctx.cumulative_pass_nr());
        let rooms = f.rooms.iter().zip(f.weights).take_while(|r| r.1 >= 0.0).map(|(r, w)| (Rect::from_min_max(pos2(r[0], r[1]), pos2(r[2], r[3])), w));
        let (at, mass, light, limit, sky, text) = if let Some(s) = began {
            // As large as there is room for above the name, and no stars where there is writing.
            let room = rooms.map(|r| r.0).find(|r| r.contains(s.name)).unwrap_or(whole);
            let mass = ((s.name.y - room.top()) / 25.0).min(room.width() / 46.0).clamp(4.0, 26.0);
            let text = Rect::from_min_max(s.name - vec2(230.0, 26.0), pos2(s.name.x + 230.0, room.bottom()));
            (s.name - vec2(0.0, 12.3 * mass), mass, s.shown, 1.0, 45.0 * mass, text)
        } else if !window {
            // In the picker, beside the writing.
            (whole.lerp_inside(vec2(0.86, 0.5)), f.size[1] / 34.0, 1.0, 1.0, SKY, NOWHERE)
        } else {
            // In the largest room there is, away from what stands at its top.
            let fits = |(r, w): (Rect, f32)| Some((r, w, (r.width() / 46.0).min(r.height() / 60.0))).filter(|r| r.2 >= 2.4 && w > 0.0);
            match rooms.filter_map(fits).max_by(|a, b| a.2.total_cmp(&b.2)) {
                Some((r, w, mass)) => {
                    let mass = mass.min(9.0);
                    let dense = w < 0.5;
                    // Beside bytes it is dark enough for the names that are written there.
                    (pos2(r.center().x, r.bottom() - 14.0 * mass), mass, 1.0, if dense { 0.235 / w } else { 1.0 }, SKY, NOWHERE)
                }
                None => (pos2(-1e4, -1e4), 0.0, 0.0, 1.0, SKY, NOWHERE),
            }
        };
        let state = f.state as u8;
        // The program is gone, and with it what everything went round. The start screen is there for the next one.
        let mass = if state == State::Ended as u8 && began.is_none() { mass * (1.0 - easing::cubic_in_out((f.since / 0.6).min(1.0))) } else { mass };
        // In another room it comes in slowly, and does not jump there.
        if began.is_none() && window && m.at.distance(at) > 80.0 {
            m.placed = now;
        }
        m.at = at;
        let light = if f.still > 0.5 || !window { light } else { light * ((now - m.placed) as f32 / 0.4).min(1.0) };
        if light < 1.0 && mass > 0.0 {
            ctx.request_repaint();
        }
        // What was edited has to stand out from the disc.
        own[0] = [at.x, at.y, mass, light * if limit < 1.0 { 0.8 } else { 1.0 }];

        // ---- How it turns
        if f.still < 0.5 {
            // Beside bytes the background has no time of its own, but the mark of a running program asks for frames.
            let runs = if state == State::Running as u8 && limit < 1.0 { 14.0 } else { 0.0 };
            let speed = 0.12 * f.speed + runs + if state == State::Stopped as u8 { 14.0 * (-f.since / 0.25).exp() } else { 0.0 };
            let step = since(Moment::Step).map_or(0.0, |age| 12.0 * 5.0 * (-age / 0.2).exp());
            m.turned += (speed.min(40.0) + step) * dt * f.amount;
        }
        let coming = since(Moment::Open(1.0)).map_or(0.0, |age| 22.0 * (1.0 - easing::cubic_out((age / 0.7).min(1.0))));
        let empty = if state == State::Crashed as u8 { 16.0 * easing::cubic_in((f.since / 0.5).min(1.0)) } else { 0.0 };
        let hit = since(Moment::Break).map_or(0.0, |age| (age / 0.35 * PI).min(PI).sin());
        own[1] = [m.turned, coming.max(22.0 * (1.0 - light)), 6.0 + empty, light * (1.0 + 1.4 * hit)];

        // ---- What it is made of
        let known = f.file > 0.5 && f.strip.len() >= 4096;
        let (file, seen) = f.strip.as_chunks::<4>().0.split_at(f.strip.len() / 8);
        let ring = |j: usize| {
            if !known {
                // Nothing in particular: rings of every brightness, and a few gaps.
                let h = (j as f32 * 12.9898).sin() * 43758.547;
                let h = h - h.floor();
                return if h < 0.09 { 0.0 } else { 0.3 + 0.6 * h };
            }
            // From the outside in.
            let part = (RINGS - 1 - j) * file.len() / RINGS..(RINGS - j) * file.len() / RINGS;
            let mean = |of: &[[u8; 4]], c: usize| of[part.clone()].iter().map(|v| v[c] as f32 / 255.0).sum::<f32>() / part.len() as f32;
            let light = mean(file, 0) * (1.0 - mean(file, 1)).max(0.0).sqrt();
            let found = seen[part.clone()].iter().any(|v| v[2] > 0);
            light * if found { 1.6 } else { 1.0 } * (1.0 + 1.2 * mean(seen, 0))
        };
        for j in 0..RINGS {
            own[3 + j / 4][j % 4] = ring(j);
        }

        // ---- What was edited goes round in the ring of its place
        let edits: Vec<f32> = seen.chunk_by(|a, b| (a[1] == 128) == (b[1] == 128)).scan(0, |at, run| {
            *at += run.len();
            Some((run[0][1] == 128, (*at as f32 - run.len() as f32 / 2.0) / seen.len() as f32))
        }).filter(|r| known && r.0).map(|r| r.1).take(SATELLITES).collect();
        let saved = since(Moment::Save).filter(|age| *age < FALL);
        if !edits.is_empty() || saved.is_none() {
            m.edits = edits;
        }
        for (i, place) in m.edits.iter().enumerate() {
            let out = 20.0 - 14.0 * place;
            let back = since(Moment::Fail).map_or(0.0, |age| (age / 0.4 * PI).min(PI).sin());
            own[15 + i / 4][i % 4] = saved.map_or(out - 2.5 * back, |age| out * (1.0 - age / FALL).powf(0.25));
        }
        own[2] = [limit, 1.0, sky, m.edits.len() as f32];
        own[21] = [text.left(), text.top(), text.right(), text.bottom()];

        if window {
            // For the views, which draw the path of a jump over the bytes.
            if let Some(e) = f.events.iter().filter(|e| e[4] == Moment::Jump.number() as f32).reduce(|a, b| if b[5] < a[5] { b } else { a }) {
                let began = moments::alive(ctx).iter().rev().find(|h| h.what == Moment::Jump).map(|h| h.began);
                if let Some(t) = began {
                    put(ctx, "jump", (t, pos2(e[2], e[3])));
                }
            }
            put(ctx, "memory", m);
        }
    }
}

/// Seconds that the caret flies, that its wake is seen, of the ring at the end, and until what was saved has
/// fallen in.
const FLIGHT: f32 = 0.13;
const WAKE: f32 = 0.09;
const RING: f32 = 0.26;
const FALL: f32 = 0.65;
/// Points for a radian of sky, where there is no other measure.
const SKY: f32 = 1000.0;

/// Where nothing is written. The shader could not do sums with `Rect::NOTHING`.
const NOWHERE: Rect = Rect { min: pos2(-1e4, -1e4), max: pos2(-1e4, -1e4) };

/// Whether the black hole is what is behind everything.
fn ours(ctx: &Context) -> bool {
    theme::change(ctx).is_some_and(|c| c.1.strength > 0.0 && c.1.scene.is_some_and(|w| w.spec().key == SPEC.key))
}

static SPEC: Spec = Spec {
    key: "horizon",
    name: "Horizon",
    roles: ROLES,
    faces: Faces {
        key: "horizon",
        ui: geist(350.0),
        small: geist(400.0),
        medium: geist(500.0),
        title: geist(300.0),
        note: geist(350.0),
        word: geist(200.0),
        mono: [jetbrains(300.0), jetbrains(400.0), jetbrains(600.0), jetbrains(800.0)],
    },
    corners: Corners::Capsule,
    motion: Motion { hover: [0.14, 0.14], open: Some([0.18, 0.12]), grow: 0.94, ease: easing::cubic_out, travel: Travel::Smooth, caret: Travel::Arc(FLIGHT), scroll: 16.0, pace: 1.0, list: List::FromMiddle(0.006, 0.09), glows: 0.0 },
    scene: Scene::Wgsl(Wgsl {
        source: include_str!("horizon.wgsl"),
        bake: Some(Bake::Fixed(1024)),
        picture: None,
        scale: 1.0,
        // While the program stands still, so does this.
        ambient: |s| match s {
            State::Running => 14.0,
            State::None => 6.0,
            _ => 0.0,
        },
        still: 40.0,
        rooms: [1.0, 0.7, 0.35, 0.0, 0.2, 0.25],
        dense: 0.35,
        lingers: 0.0,
        lasts: |m| match m {
            Moment::Save => 1.1,
            Moment::Open(_) => 0.75,
            Moment::Stop | Moment::Step => 0.8,
            Moment::Crash | Moment::Exit => 0.65,
            Moment::Jump | Moment::Break | Moment::Fail => 0.42,
            _ => 0.0,
        },
    }),
    solid: true,
    bars: [4.0, 6.0],
    weight: |b, how| match (how, b) {
        (_, 0) => Weight::Thin,
        (ByteColors::Value, 0xD0..) => Weight::Heavy,
        (ByteColors::Value, 0x90..) => Weight::Strong,
        (ByteColors::Value, 0x40..) => Weight::Normal,
        (ByteColors::Value, _) => Weight::Thin,
        (ByteColors::Class, 0x20..=0x7E) => Weight::Strong,
        (ByteColors::Class, 0xFF) => Weight::Heavy,
        (ByteColors::Class, 0x80..) => Weight::Thin,
        _ => Weight::Normal,
    },
    token: |t| match t {
        FLOW => Weight::Heavy,
        NAME => Weight::Strong,
        COMMENT => Weight::Thin,
        _ => Weight::Normal,
    },
    follows: &[(PRESS, End::First), (ON_PRESS, End::First), (LINK, End::First), (HERE, End::First), (ON_HERE, End::First), (NEXT, End::First), (FLOW, End::First)],
    moved: |age| (age == 0).then(|| role(MOVED)),
    shows: |m| match m {
        Moment::Jump => FLIGHT + RING,
        Moment::Save => FALL,
        Moment::Break => 0.35,
        Moment::Crash => 0.75,
        _ => 0.0,
    },
};

#[rustfmt::skip]
const ROLES: [Color32; crate::ui::theme::ROLES] = palette(&[
    (BG, rgb(0x000000)), (RAISED, rgb(0x0B0B0B)), (HOVER, rgb(0x171717)), (LINE, rgb(0x1C1C1C)), (LINE_STRONG, rgb(0x3A3A3A)), (TEXT, rgb(0xF2F2F2)), (DIM, rgb(0xA6A6A6)), (FAINT, rgb(0x7A7A7A)), (LOUD, rgb(0xFFFFFF)),
    (A0, rgb(0xFFFFFF)), (A1, rgb(0xFFFFFF)), (PRESS, rgb(0xF2F2F2)), (ON_PRESS, rgb(0x000000)), (LINK, rgb(0xFFFFFF)), (WARN, rgb(0xF2F2F2)), (ON_WARN, rgb(0x000000)), (ERROR, rgb(0xFFFFFF)), (ON_ERROR, rgb(0x000000)), (HERE, rgb(0xF2F2F2)), (ON_HERE, rgb(0x000000)),
    (EDIT, rgb(0xFFFFFF)), (MOVED, rgb(0xFFFFFF)), (STOP, rgb(0xFFFFFF)), (NEXT, rgb(0xFFFFFF)), (YOURS, rgb(0xFFFFFF)), (CLOSE, rgb(0x3A3A3A)), (LIMIT, rgb(0x141414)),
    (SELECT, rgb(0x303030)), (DIFF, rgb(0x1E1E1E)), (HIT, rgb(0x141414)), (FOUND, rgb(0x262626)), (MARK, rgb(0x0C0C0C)), (NEAR, rgb(0x121212)), (NEXT_ROW, rgb(0x101010)),
    (FLOW, rgb(0xFFFFFF)), (REGISTER, rgb(0xD0D0D0)), (NUMBER, rgb(0xB0B0B0)), (NAME, rgb(0xF2F2F2)), (QUOTE, rgb(0xD6D6D6)), (COMMENT, rgb(0x8C8C8C)), (SIGN, rgb(0x7A7A7A)), (LEAD, rgb(0x4A4A4A)),
    (ZERO, rgb(0x6B6B6B)), (CONTROL, rgb(0x8E8E8E)), (ASCII, rgb(0xFFFFFF)), (HIGH, rgb(0xBEBEBE)), (FF, rgb(0xFFFFFF)), (PLAIN, rgb(0xD6D6D6)), (LOW, rgb(0x868686)), (MID, rgb(0xB8B8B8)), (TOP, rgb(0xFFFFFF)),
    (MAP_ZERO, rgb(0x141414)), (MAP_LOW, rgb(0x4A4A4A)), (MAP_TEXT, rgb(0xE0E0E0)), (MAP_HIGH, rgb(0x8C8C8C)), (MEM_EXEC, rgb(0x6E6E6E)), (MEM_WRITE, rgb(0x3A3A3A)), (MEM_BOTH, rgb(0xC8C8C8)), (MEM_READ, rgb(0x222222)),
    (SCRIM, wash(0, 0.72)), (SHADOW, wash(0, 0.78)), (BLOOM, Color32::TRANSPARENT),
]);
