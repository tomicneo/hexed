//! Thin section: a slice of rock between crossed polarisers. A program has sections; here one sees them.
//! What light does in a crystal is worked out, not painted: `light` gives the colour for a thickness, and
//! background, logo and the flash of a jump all take theirs from it.
use super::{
    Arrow, Caret, Corners, End, Here, Mark, Plate, Spec, State, Under, Wash, Weight, World,
    corners::outline,
    faces::{Face, Faces, Own, windows},
    over_all, rounding, under,
};
use crate::ui::{
    anim::{List, Motion, Travel},
    moments::{self, Moment},
    stage::{Bake, Frame, Place, Scene, Wgsl},
    theme::{Role::*, corners, fade, mix, palette, rgb, role, wash, word},
};
use eframe::egui::{
    Align2, Color32, ColorImage, Context, Id, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
    emath::{Rot2, easing},
    lerp, pos2, vec2,
};
use std::sync::LazyLock;

pub struct Thin;

// -------------------------------------------------------------- Interference

/// Steps of the table, and nanometres from one to the next.
const STEPS: usize = 300;
const NM: f32 = 8.0;

/// What a crystal looks like between crossed polarisers in which one half of the light falls behind the
/// other by `g` nanometres: every wavelength passes by sin²(πg/λ). Linear, white is 1.
pub fn light(g: f32) -> [f32; 3] {
    // The eye, as the usual sums of lopsided bells (Wyman, Sloan and Shirley 2013).
    let bell = |x: f32, at: f32, below: f32, above: f32| (-0.5 * ((x - at) / if x < at { below } else { above }).powi(2)).exp();
    let (mut sum, mut white) = ([0.0; 3], 0.0);
    for l in (380..=780).step_by(2).map(|l| l as f32) {
        let eye = [
            1.056 * bell(l, 599.8, 37.9, 31.0) + 0.362 * bell(l, 442.0, 16.0, 26.7) - 0.065 * bell(l, 501.1, 20.4, 26.2),
            0.821 * bell(l, 568.8, 46.9, 40.5) + 0.286 * bell(l, 530.9, 16.3, 31.1),
            1.217 * bell(l, 437.0, 11.8, 36.0) + 0.681 * bell(l, 459.0, 26.0, 13.8),
        ];
        let passes = (std::f32::consts::PI * g / l).sin().powi(2);
        white += eye[1];
        (0..3).for_each(|i| sum[i] += eye[i] * passes);
    }
    let [x, y, z] = sum.map(|v| v / white);
    [3.2406 * x - 1.5372 * y - 0.4986 * z, -0.9689 * x + 1.8758 * y + 0.0415 * z, 0.0557 * x - 0.2040 * y + 1.0570 * z].map(|v: f32| v.clamp(0.0, 1.0))
}

pub fn shown(c: [f32; 3]) -> Color32 {
    let [r, g, b] = c.map(|v| (if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 } * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// The colours for 0 to 2392 nm, a fifth on the way to grey, as they are on a screen.
static TABLE: LazyLock<[Color32; STEPS]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let c = light(i as f32 * NM);
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        shown(c.map(|v| y + (v - y) * 0.8))
    })
});

fn color(g: f32) -> Color32 {
    TABLE[((g / NM) as usize).min(STEPS - 1)]
}

fn table() -> ColorImage {
    ColorImage::new([STEPS, 1], TABLE.to_vec())
}

// -------------------------------------------------------------------- Forms

/// Two lines of light and one of shade: what is cut from crystal catches the light from the upper left.
const RIM: Color32 = rgb(0x3E4A55);
/// What the user marked, which no role stands for.
const VIOLET: Color32 = rgb(0xB9A0FF);
/// Sideways for every point down, at 60 degrees.
const SLANT: f32 = 0.577;

fn rhombus(at: Pos2, size: Vec2, turn: f32) -> Vec<Pos2> {
    let r = Rot2::from_angle(turn.to_radians());
    [vec2(0.0, -size.y), vec2(size.x, 0.0), vec2(0.0, size.y), vec2(-size.x, 0.0)].map(|v| at + r * (v / 2.0)).to_vec()
}

fn fill(p: &Painter, points: Vec<Pos2>, c: Color32) {
    p.add(Shape::convex_polygon(points, c, Stroke::NONE));
}

fn line(p: &Painter, points: Vec<Pos2>, width: f32, c: Color32) {
    p.add(Shape::closed_line(points, Stroke::new(width, c)));
}

/// A bar standing at `x`, with ends cut at 60 degrees.
fn blade(p: &Painter, x: f32, top: f32, bottom: f32, wide: f32, c: Color32) {
    let s = (wide / SLANT).min((bottom - top) / 2.0);
    fill(p, vec![pos2(x, top), pos2(x + wide, top + s), pos2(x + wide, bottom), pos2(x, bottom - s)], c);
}

/// The light on the upper left edges of a box with this radius.
fn bevel(p: &Painter, r: Rect, radius: f32, c: Color32) {
    if corners() == Corners::Cut && r.is_positive() {
        let r = r.shrink(0.5);
        let o = outline(r, [corners().radius(radius, r.size()), 0.0, 0.0, 0.0]);
        p.add(Shape::line(vec![r.left_bottom(), o[0], o[1], r.right_top()], Stroke::new(1.0, c)));
    }
}

/// 0 to 1 in three clicks.
fn clicks(t: f32) -> f32 {
    [0.5, 0.85, 1.0][((t * 3.0) as usize).min(2)]
}

// ------------------------------------------------------------------- Memory

/// What the stage has to remember from frame to frame, for each window.
#[derive(Clone, Copy, Default)]
struct Memory {
    time: f64,
    scroll: f32,
    /// Degrees by which scrolling and stepping have turned the stage.
    turn: f32,
    /// Age of the last step that was counted.
    step: f32,
    /// How far everything had melted.
    melt: f32,
    /// Where the program stopped, and where the last jump began and ended.
    at: [f32; 2],
    jump: [f32; 4],
    /// Nanometres of the colour in which both ends of it flash.
    flash: f32,
    /// Of the stage, for the logo.
    angle: f32,
}

fn memory(ctx: &Context) -> Option<Memory> {
    let id = memory_id(ctx);
    ctx.data(|d| d.get_temp(id))
}

fn memory_id(ctx: &Context) -> Id {
    Id::unique(("thin", ctx.viewport_id()))
}

/// Where the name stands, and in which pass it was written there.
fn name_id(ctx: &Context) -> Id {
    Id::unique(("thin-name", ctx.viewport_id()))
}

impl World for Thin {
    fn spec(&self) -> &'static Spec {
        &SPEC
    }

    fn caret(&self, p: &Painter, c: &Caret) {
        let r = c.rect;
        if c.other {
            p.rect_stroke(r, 5.0, Stroke::new(1.0, fade(role(A0), if c.focused { 0.7 } else { 0.35 })), StrokeKind::Inside);
            return;
        }
        let gold = mix(role(BG), role(HERE), if c.focused { 1.0 } else { 0.8 });
        if c.insert {
            blade(p, r.left(), r.top(), r.bottom(), 2.5, gold);
        } else {
            p.rect_filled(r, 5.0, gold);
            // The seam between two twins, between the digits.
            let x = r.center().x;
            let half = r.height() / 2.0 * SLANT;
            p.line_segment([pos2(x + half, r.top()), pos2(x - half, r.bottom())], Stroke::new(1.0, fade(role(ON_HERE), 0.25)));
        }
        if let Some(x) = c.digit.filter(|_| c.focused) {
            p.hline(x, r.bottom() - 2.5, Stroke::new(1.5, if c.insert { role(HERE) } else { role(ON_HERE) }));
        }
    }

    fn wash(&self, p: &Painter, w: Wash, parts: &[(Rect, [f32; 4])]) {
        for (r, radii) in parts {
            let ground = |c: Color32| {
                p.rect_filled(*r, rounding(*radii), c);
            };
            let frame = |width: f32, c: Color32| {
                p.rect_stroke(*r, rounding(*radii), Stroke::new(width, c), StrokeKind::Inside);
            };
            match w {
                Wash::Diff => {
                    // Two versions of one thing: a twin.
                    ground(role(DIFF));
                    let on = p.with_clip_rect(r.intersect(p.clip_rect()));
                    let (run, apart) = (r.height() * SLANT, 7.0);
                    for k in ((r.left() + r.top() * SLANT) / apart).ceil() as i64..=((r.right() + run + r.top() * SLANT) / apart) as i64 {
                        let x = k as f32 * apart - r.top() * SLANT;
                        on.line_segment([pos2(x, r.top()), pos2(x - run, r.bottom())], Stroke::new(1.0, fade(VIOLET, 0.3)));
                    }
                }
                Wash::Changed => {
                    ground(fade(role(MOVED), 0.16));
                    p.rect_filled(r.with_max_y(r.top() + 2.0), 0.0, role(MOVED));
                }
                Wash::Hit => {
                    ground(role(HIT));
                    frame(1.0, fade(role(A0), 0.5));
                }
                Wash::Found => {
                    ground(role(FOUND));
                    frame(1.5, role(A0));
                }
                Wash::Next => {
                    ground(fade(role(NEXT), 0.24));
                    frame(1.0, role(NEXT));
                }
                Wash::NextRow => {
                    ground(role(NEXT_ROW));
                    blade(p, r.left(), r.top(), r.bottom(), 3.0, role(NEXT));
                }
                _ => ground(w.color()),
            }
        }
    }

    fn under(&self, p: &Painter, u: Under, r: Rect) {
        // A corner that was chipped off, and closes when the edit is saved.
        let notch = |size: f32, c: Color32| {
            let corner = pos2(r.right() + 2.0, r.top() + 2.0);
            fill(p, vec![corner - vec2(size, 0.0), corner, corner + vec2(0.0, size)], c);
            p.hline(r.x_range(), r.bottom() - 2.0, Stroke::new(1.0, fade(c, 0.6)));
        };
        match u {
            Under::Edited => notch(5.0, role(EDIT)),
            Under::Saved(t) => notch(5.0 * clicks(t), mix(role(DIM), role(EDIT), t)),
            // Grown at the top, shrunk at the bottom.
            Under::Moved { age: 0, up } => {
                let (y, c) = if up == Some(false) { (r.bottom() - 2.0, role(WARN)) } else { (r.top(), role(MOVED)) };
                fill(p, vec![pos2(r.left() + 1.2, y), pos2(r.right() + 1.2, y), pos2(r.right(), y + 2.0), pos2(r.left(), y + 2.0)], c);
            }
            Under::Moved { .. } => {}
            Under::Bookmark => drop(p.hline(r.x_range().shrink(2.0), r.bottom() - 1.5, Stroke::new(1.5, fade(VIOLET, 0.75)))),
            Under::Leads | Under::Pointed => under(p, u, r),
        }
    }

    fn mark(&self, p: &Painter, at: Pos2, m: Mark) {
        let stop = role(STOP);
        let triangle = |s: Vec2| vec![at, at - vec2(s.x, s.y / 2.0), at - vec2(s.x, -s.y / 2.0)];
        let plain = |size: f32| rhombus(at, Vec2::splat(size), 0.0);
        match m {
            Mark::Breakpoint { on, logs, conditional } => {
                let shape = rhombus(at, vec2(9.5, if logs { 5.0 } else { 9.5 }), 0.0);
                if on {
                    fill(p, shape, stop);
                } else {
                    line(p, rhombus(at, vec2(8.5, if logs { 4.5 } else { 8.5 }), 0.0), 1.0, stop);
                }
                if conditional {
                    let v = vec2(SLANT, -1.0) * 5.0;
                    p.line_segment([at - v, at + v], Stroke::new(1.8, if on { role(BG) } else { stop }));
                }
            }
            Mark::Offer => fill(p, plain(8.0), fade(stop, 0.4)),
            Mark::Switch { lit, hovered, broken } => {
                line(p, plain(11.0), 1.2, if broken { role(ERROR) } else { mix(role(FAINT), stop, lit.max(hovered as u8 as f32 * 0.5)) });
                if lit > 0.0 && !broken {
                    fill(p, plain(11.0 * lit), stop);
                }
            }
            Mark::Next(size) => fill(p, triangle(size), role(NEXT)),
            Mark::Then(size) => line(p, triangle(size), 1.0, role(NEXT)),
            Mark::Bookmark => fill(p, plain(6.5), VIOLET),
            Mark::Unsaved => fill(p, plain(8.0), role(EDIT)),
            // It turns until it is seen from the side.
            Mark::Saved(t) => fill(p, rhombus(at, vec2(8.0 * clicks(t), 8.0), 0.0), role(EDIT)),
            Mark::State(State::Stopped, age) => fill(p, plain(9.0 * clicks(age / 0.084)), role(A0)),
            Mark::State(State::Running, age) => {
                // Twice a second it clicks on by 15 degrees.
                line(p, rhombus(at, vec2(9.0, 6.0), 15.0 * (age * 2.0).floor()), 1.5, role(NEXT));
                if moments::state(p.ctx()).0 == moments::State::Running && !crate::ui::anim::reduced() {
                    p.ctx().request_repaint_after_secs(0.5 - (age * 2.0).fract() / 2.0);
                }
            }
            Mark::State(State::Bad, _) => {
                // Cracked, and one half has slipped.
                let (up, off) = (vec2(1.2, -0.6), vec2(-1.2, 0.6));
                let c = plain(9.5);
                fill(p, vec![c[0] + up, c[1] + up, c[3] + up], role(ERROR));
                fill(p, vec![c[3] + off, c[1] + off, c[2] + off], role(ERROR));
            }
            Mark::State(State::Quiet, _) => line(p, plain(7.5), 1.0, role(FAINT)),
            Mark::Ran(true, high) => blade(p, at.x - 1.0, at.y - high / 2.0 + 2.0, at.y + high / 2.0 - 2.0, 2.0, fade(role(A0), 0.7)),
            Mark::Ran(false, _) => {}
        }
    }

    fn here(&self, p: &Painter, h: Here, r: Rect, shown: f32) {
        let gold = fade(role(A0), shown);
        let slate = fade(mix(role(HOVER), role(LINE_STRONG), 0.45), shown);
        // Under the middle of the name, like the mark on a scale.
        let tick = |wide: f32, high: f32| {
            let c = pos2(r.center().x, r.bottom());
            fill(p, vec![c + vec2(-wide / 2.0 + high * SLANT, -high), c + vec2(wide / 2.0 - high * SLANT, -high), c + vec2(wide / 2.0, 0.0), c + vec2(-wide / 2.0, 0.0)], gold);
        };
        match h {
            Here::Tab => tick(18.0, 4.0),
            Here::PaneTab => tick(14.0, 3.0),
            Here::Rail => {
                let y = r.center().y;
                fill(p, vec![pos2(r.left(), y - 6.0), pos2(r.left() + 6.5, y), pos2(r.left(), y + 6.0)], gold);
            }
            Here::Segment => {
                let r = r.shrink(3.0);
                let s = (r.height() * SLANT).min(r.width() / 3.0);
                fill(p, vec![pos2(r.left() + s, r.top()), r.right_top(), pos2(r.right() - s, r.bottom()), r.left_bottom()], slate);
                p.hline(r.left()..=r.right() - s, r.bottom() - 0.75, Stroke::new(1.5, gold));
            }
            Here::Line | Here::Row | Here::Cell | Here::Item => {
                p.rect_filled(r, if h == Here::Item { 8.0 } else { 5.0 }, slate);
                let inset = if h == Here::Item { 8.0 } else { 4.0 };
                blade(p, r.left(), r.top() + inset, r.bottom() - 2.0, 2.5, gold);
            }
        }
    }

    fn plate(&self, p: &Painter, k: Plate, r: Rect, hover: f32, down: bool) -> Color32 {
        match k {
            Plate::Primary { .. } => {
                let r = r.shrink(if down { 1.0 } else { 0.0 });
                let cut = corners() == Corners::Cut;
                let c = if cut { role(PRESS) } else { mix(role(PRESS), Color32::WHITE, 0.2 * hover) };
                p.rect_filled(r, 8.0, c);
                // The facet that faces the light, on what has some.
                let x = lerp(r.right() + r.height() * SLANT..=r.center().x, hover);
                if cut && hover > 0.0 && x < r.right() {
                    let end = (x - r.height() * SLANT).max(r.left());
                    fill(p, vec![pos2(x, r.top()), r.right_top(), r.right_bottom() - vec2(0.0, 6.0), r.right_bottom() - vec2(6.0, 0.0), pos2(end, r.bottom())], mix(c, Color32::WHITE, 0.35));
                }
                role(ON_PRESS)
            }
            Plate::Quiet => {
                let r = r.shrink(if down { 1.0 } else { 0.0 });
                p.rect(r, 8.0, fade(role(HOVER), hover), Stroke::new(1.0, mix(role(LINE_STRONG), role(FAINT), hover)), StrokeKind::Inside);
                bevel(p, r, 8.0, mix(RIM, role(DIM), hover));
                role(TEXT)
            }
            Plate::Icon => {
                p.rect_filled(r, 7.0, fade(role(HOVER), hover));
                mix(role(DIM), role(TEXT), hover)
            }
            Plate::Chip { on } => {
                p.rect(r, 5.0, mix(fade(role(HOVER), hover), fade(role(A0), 0.13), on), Stroke::new(1.0, mix(role(LINE_STRONG), fade(role(A0), 0.75), on)), StrokeKind::Inside);
                mix(mix(role(DIM), role(TEXT), hover), role(TEXT), on)
            }
            Plate::Switch { on } => {
                let y = r.center().y;
                let slot = Rect::from_center_size(r.center(), vec2(r.width(), 10.0));
                p.rect(slot, 5.0, fade(role(A0), 0.16 * on), Stroke::new(1.0, mix(mix(role(LINE_STRONG), role(FAINT), hover), fade(role(A0), 0.8), on)), StrokeKind::Inside);
                // It lies while off, and stands while on.
                let x = lerp(r.left() + 9.0..=r.right() - 9.0, on);
                let knob = rhombus(pos2(x, y), vec2(18.0, 9.0), 15.0 * (on * 6.0).round());
                fill(p, knob, mix(role(DIM), role(A0), on));
                role(TEXT)
            }
            Plate::Field { focus, error, .. } => {
                p.rect_stroke(r, 8.0, Stroke::new(1.0, if error { role(ERROR) } else { role(LINE_STRONG) }), StrokeKind::Inside);
                if !error && focus > 0.0 {
                    p.rect_stroke(r, 8.0, Stroke::new(1.5, fade(role(A0), focus)), StrokeKind::Inside);
                }
                role(TEXT)
            }
        }
    }

    fn note(&self, error: bool) -> (eframe::egui::Frame, Color32, Color32) {
        let frame = eframe::egui::Frame::NONE.corner_radius(8);
        if error {
            (frame.fill(role(ERROR)), role(ON_ERROR), role(ON_ERROR))
        } else {
            (frame.fill(role(RAISED)).stroke(Stroke::new(1.0, RIM)), role(NEXT), role(TEXT))
        }
    }

    fn focus(&self, p: &Painter, r: Rect, large: bool) {
        let (radius, width) = if large { (8.0, 1.5) } else { (5.0, 1.0) };
        p.rect_stroke(r, radius, Stroke::new(width, role(A0)), StrokeKind::Inside);
    }

    /// A dialog opens from a rhombus into its corners, and its cut corner takes the colours of a wedge.
    fn sheet(&self, p: &Painter, r: Rect, t: f32) {
        let cuts = corners().radius(12.0, r.size());
        let o = outline(r.shrink(0.5), [cuts, 0.0, 0.0, 0.0]);
        if t < 1.0 {
            let half = r.size() / 2.0 * (1.0 - t);
            let edge = Stroke::new(1.5, fade(role(A0), 1.0 - t));
            for (corner, v) in [(r.left_top(), vec2(1.0, 1.0)), (r.right_top(), vec2(-1.0, 1.0)), (r.right_bottom(), vec2(-1.0, -1.0)), (r.left_bottom(), vec2(1.0, -1.0))] {
                p.line_segment([corner + vec2(half.x * v.x, 0.0), corner + vec2(0.0, half.y * v.y)], edge);
            }
        }
        bevel(p, r, 12.0, fade(RIM, t));
        if corners() == Corners::Cut {
            let n = 24;
            for i in 0..n {
                let at = |i: usize| o[0] + (o[1] - o[0]) * (i as f32 / n as f32);
                p.line_segment([at(i), at(i + 1)], Stroke::new(2.0, fade(color(150.0 + 1000.0 * i as f32 / n as f32), t)));
            }
        }
    }

    fn seam(&self, p: &Painter, r: Rect, t: f32) {
        p.rect_filled(r, 0.0, fade(role(A0), t * 0.85));
    }

    fn view(&self, p: &Painter, r: Rect, _map: Rect, t: f32) {
        p.rect(r, 5.0, fade(role(TEXT), 0.06 + 0.08 * t), Stroke::new(1.0, fade(role(TEXT), 0.75 + 0.25 * t)), StrokeKind::Inside);
    }

    /// Straight, with ends that turn off at 60 degrees.
    fn arrow(&self, p: &Painter, a: &Arrow) {
        let c = if a.taken == Some(true) { role(NEXT) } else if a.lit { role(LINK) } else { role(LINE_STRONG) };
        let mut path = a.path.to_vec();
        if let &[from, .., to] = a.path && a.path.len() >= 3 && from.y != to.y {
            let x = a.path.iter().map(|q| q.x).fold(f32::MAX, f32::min);
            let down = ((from.x - x) / SLANT * 0.6).min((to.y - from.y).abs() / 2.0) * (to.y - from.y).signum();
            // One end may be out of sight, and then the path begins or ends in the lane.
            let turn = |end: Pos2, down: f32| if end.x > x { vec![end, pos2(x + down.abs() * SLANT, end.y), pos2(x, end.y + down)] } else { vec![end] };
            path = turn(from, down);
            path.extend(turn(to, -down).into_iter().rev());
        }
        if a.taken == Some(false) {
            p.extend(Shape::dashed_line(&path, Stroke::new(1.0, c), 3.0, 3.0));
        } else {
            p.add(Shape::line(path, Stroke::new(if a.taken == Some(true) { 1.5 } else { 1.0 }, c)));
        }
        if let Some((at, dir)) = a.head {
            fill(p, vec![at + dir * 3.5, at + dir.rot90() * 3.0, at - dir.rot90() * 3.0], c);
        }
    }

    /// Six grains of one crystal, each at its own angle to the polarisers, like those of the background.
    fn logo(&self, p: &Painter, rect: Rect, alpha: f32) {
        let (c, r) = (rect.center(), rect.width() / 2.0 + rect.width() * 0.05);
        let angle = memory(p.ctx()).map_or(12.0, |m| m.angle);
        for (i, g) in [200.0, 330.0, 505.0, 664.0, 910.0, 1258.0].into_iter().enumerate() {
            let at = |k: usize| (k as f32 * 60.0 - 90.0).to_radians();
            let (a, b) = (at(i), at(i + 1));
            let out = vec2(((a + b) / 2.0).cos(), ((a + b) / 2.0).sin()) * (rect.width() * 0.035).max(0.6);
            let point = |a: f32| c + out + vec2(a.cos(), a.sin()) * r;
            let light = (2.0 * (i as f32 * 60.0 + 57.0 - angle)).to_radians().sin().powi(2);
            let seen = mix(Color32::BLACK, color(g), (0.42 + 0.58 * light).powf(1.0 / 2.2));
            fill(p, vec![c + out, point(a), point(b)], fade(seen, alpha));
        }
    }

    /// Thin, with a hair of the eyepiece across the x.
    fn word(&self, p: &Painter, at: Pos2, alpha: f32) {
        let g = p.layout_no_wrap("hexed".into(), word(38.0), role(TEXT));
        let r = Align2::CENTER_CENTER.anchor_size(at, g.size());
        let x = g.rows[0].glyphs.get(2).map(|c| r.left() + c.pos.x + c.advance_width / 2.0);
        p.galley(r.min, g, fade(role(TEXT), alpha));
        if let Some(x) = x {
            let (y, v) = (r.center().y + 5.5, vec2(SLANT, -1.0) * 17.0);
            p.line_segment([pos2(x, y) - v, pos2(x, y) + v], Stroke::new(1.5, fade(role(A0), alpha)));
        }
        let ctx = p.ctx();
        let place = (ctx.cumulative_pass_nr(), [at.x, at.y - 82.0]);
        let id = name_id(ctx);
        ctx.data_mut(|d| d.insert_temp(id, place));
    }

    fn ring(&self, p: &Painter, r: Rect, m: Moment, t: f32) {
        match m {
            Moment::Jump => {
                // Decays come as squares, which would make the clicks uneven.
                let t = t.sqrt();
                let (jump, thick) = memory(p.ctx()).map_or(([0.0; 4], 330.0), |m| (m.jump, m.flash));
                let (from, to) = (pos2(jump[2], jump[3]), pos2(jump[0], jump[1]));
                let c = color(thick);
                if from != to && r.expand(40.0).contains(to) {
                    let knee = bend(from, to);
                    let line = Stroke::new(1.5, fade(c, (t * 1.6 - 0.6).max(0.0)));
                    // It is there leg by leg, and gone the same way.
                    p.line_segment([from, knee], line);
                    if t < 0.96 {
                        p.line_segment([knee, to], line);
                    }
                }
                let size = 1.0 + 8.0 * (1.0 - clicks(((1.0 - t) * 0.7 / 0.17).min(1.0)));
                p.rect_stroke(r.expand(size), 5.0, Stroke::new(1.5, fade(c, (t * 2.0).min(1.0))), StrokeKind::Outside);
            }
            Moment::Break => {
                let size = 9.0 + 11.0 * clicks((1.0 - t) * 0.5 / 0.084);
                line(p, rhombus(r.center(), Vec2::splat(size), 0.0), 1.5, fade(role(STOP), (t * 1.5).min(1.0)));
            }
            // The slide breaks: three cracks through the whole of it, and shorter ones off them.
            Moment::Crash => {
                let (over, all) = over_all(p, r.center());
                let light = (t * 1.8).min(1.0);
                let crack = |a: Pos2, way: f32, long: f32, wide: f32| {
                    let v = Vec2::angled(way.to_radians());
                    let side = v.rot90() * 1.2 * wide;
                    // Light breaks at its two faces, on one side into yellow and on the other into blue.
                    for (off, thick, share) in [(-side, 430.0, 0.55), (side, 664.0, 0.55)] {
                        over.line_segment([a + off, a + off + v * long], Stroke::new(wide, fade(color(thick), share * light)));
                    }
                    over.line_segment([a, a + v * long], Stroke::new(wide, fade(role(LOUD), 0.9 * light)));
                };
                let reach = all * clicks((1.0 - t) * 0.7 / 0.12);
                for i in 0..6 {
                    let way = 60.0 * i as f32 + 11.0;
                    crack(r.center(), way, reach, 1.0);
                    for (k, turn) in [(0.22, 60.0), (0.41, -60.0), (0.63, 60.0)] {
                        let k = k + 0.013 * i as f32;
                        crack(r.center() + Vec2::angled(way.to_radians()) * all * k, way + turn, (reach - all * k).clamp(0.0, 0.16 * all), 0.6);
                    }
                }
                let far = 26.0 * clicks((1.0 - t) * 0.5 / 0.084);
                for (i, share) in [1.0, 0.6, 0.85, 0.7, 1.0, 0.5].into_iter().enumerate() {
                    let v = Vec2::angled((i as f32 * 60.0 + 11.0).to_radians());
                    p.line_segment([r.center() + v * 6.0, r.center() + v * (6.0 + far * share)], Stroke::new(1.2, fade(role(ERROR), (t * 1.5).min(1.0))));
                }
            }
            _ => {}
        }
    }

    fn feed(&self, ctx: &Context, f: &Frame, places: &[(Place, Rect)], own: &mut [[f32; 4]; 32]) {
        for (to, r) in own[2..].iter_mut().zip([EDIT, STOP, ERROR, NEXT]) {
            *to = role(r).to_normalized_gamma_f32();
        }
        // A card of the picker has no past.
        let size: [f32; 2] = ctx.content_rect().size().into();
        if f.size != size {
            return;
        }
        let (now, pass) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
        let mut m = memory(ctx).unwrap_or(Memory { time: now, scroll: f.scroll, step: f32::MAX, ..Default::default() });
        let dt = (now - m.time).clamp(0.0, 0.1) as f32;
        m.time = now;

        // The stage turns by a degree for every four rows, forth and back.
        if f.scroll != m.scroll {
            m.turn += (f.scroll - m.scroll).signum() * f.speed * dt / 4.0;
        }
        m.scroll = f.scroll;
        // And by five for every step of the program.
        let event = |kind: f32| f.events.iter().rev().find(|e| e[4] == kind);
        let mut late = 0.0;
        if let Some(e) = event(9.0) {
            m.turn += if e[5] < m.step { 5.0 } else { 0.0 };
            m.step = e[5];
            late = 5.0 * (1.0 - clicks(e[5] / 0.084));
        } else {
            m.step = f32::MAX;
        }
        m.turn %= 360.0;
        // It is short while that a program runs from one step to the next, and nothing melts by then.
        if f.state == 2.0 {
            m.melt = ((f.since - 0.1) / 0.35).clamp(0.0, 1.0);
        }
        if let Some(e) = [8.0, 10.0, 11.0].into_iter().find_map(event) {
            m.at = [e[0], e[1]];
        } else if let Some(r) = places.iter().find(|p| p.0 == Place::Next) {
            m.at = ctx.content_rect().clamp(r.1.center()).into();
        }
        if let Some(e) = event(5.0) {
            m.jump = [e[0], e[1], e[2], e[3]];
            // Bright ones only, and another for another place.
            m.flash = [260.0, 330.0, 430.0, 664.0, 826.0, 910.0, 1050.0, 1258.0][(e[0] * 0.37 + e[1] * 0.73) as usize % 8];
        }
        m.angle = f.tau + m.turn - late;
        own[0] = [m.turn - late, m.melt, 0.0, 0.0];
        own[6] = [m.at[0], m.at[1], m.flash, 0.0];
        let (mine, name) = (memory_id(ctx), name_id(ctx));
        if let Some((_, [x, y])) = ctx.data(|d| d.get_temp::<(u64, [f32; 2])>(name)).filter(|n| n.0 + 1 >= pass) {
            own[1] = [x, y, 1.0, 0.0];
        }
        ctx.data_mut(|d| d.insert_temp(mine, m));
    }
}

/// Where a way from one place to another turns: level first, then at 60 degrees.
fn bend(a: Pos2, b: Pos2) -> Pos2 {
    pos2(b.x - (b.x - a.x + 0.01).signum() * (b.y - a.y).abs() * SLANT, a.y)
}

static SPEC: Spec = Spec {
    key: "thin",
    name: "Thin section",
    roles: ROLES,
    faces: Faces {
        key: "thin",
        ui: windows(SEGOE, &[(b"wght", 400.0), (b"opsz", 10.5)], 1.0, Own::Geist(400.0)),
        small: windows(SEGOE, &[(b"wght", 450.0), (b"opsz", 8.0)], 1.0, Own::Geist(450.0)),
        medium: windows(SEGOE, &[(b"wght", 600.0), (b"opsz", 10.5)], 1.0, Own::Geist(560.0)),
        title: windows(SEGOE, &[(b"wght", 650.0), (b"opsz", 14.0)], 1.0, Own::Geist(600.0)),
        note: windows(SEGOE, &[(b"wght", 400.0), (b"opsz", 10.5)], 1.0, Own::Geist(400.0)),
        word: windows(SEGOE, &[(b"wght", 300.0), (b"opsz", 36.0)], 1.0, Own::Geist(300.0)),
        mono: [cascadia(350.0), cascadia(400.0), cascadia(600.0), cascadia(700.0)],
    },
    corners: Corners::Cut,
    motion: Motion { hover: [0.0, 0.09], open: Some([0.14, 0.08]), grow: 1.0, ease: easing::quadratic_out, travel: Travel::Steps([0.5, 0.85, 1.0], 0.028), caret: Travel::Steps([0.5, 0.85, 1.0], 0.028), scroll: 26.0, pace: 1.0, list: List::Down(0.008, 0.08), glows: 0.0 },
    scene: Scene::Wgsl(Wgsl {
        source: include_str!("thin.wgsl"),
        bake: Some(Bake::Window),
        picture: Some(table),
        scale: 1.0,
        ambient: |s| match s {
            moments::State::Running => 3.0,
            moments::State::Ended | moments::State::Crashed => 0.0,
            _ => 2.0,
        },
        still: 12.0,
        rooms: [1.0, 0.5, 0.2, 0.3, 0.12, 0.1],
        dense: 0.35,
        lingers: 0.0,
        lasts: |_| 1.2,
    }),
    solid: true,
    bars: [4.0, 6.0],
    weight: |b, _| match b {
        0 => Weight::Thin,
        0xFF => Weight::Strong,
        _ => Weight::Normal,
    },
    token: |t| match t {
        FLOW => Weight::Strong,
        NUMBER => Weight::Thin,
        _ => Weight::Normal,
    },
    follows: &[(PRESS, End::First), (ON_PRESS, End::First), (HERE, End::First), (ON_HERE, End::First), (FLOW, End::First), (LINK, End::Second), (NAME, End::Second)],
    moved: |age| (age == 0).then(|| role(MOVED)),
    shows: |m| match m {
        Moment::Jump => 0.7,
        Moment::Save => 0.3,
        Moment::Break => 0.5,
        Moment::Crash => 0.7,
        _ => 0.0,
    },
};

const SEGOE: &[&str] = &["SegUIVar.ttf"];
const fn cascadia(weight: f32) -> Face {
    let axes: &'static [(&'static [u8; 4], f32)] = match weight {
        350.0 => &[(b"wght", 350.0)],
        400.0 => &[(b"wght", 400.0)],
        600.0 => &[(b"wght", 600.0)],
        _ => &[(b"wght", 700.0)],
    };
    windows(&["CascadiaMono.ttf"], axes, 1.0, Own::Mono(weight))
}

#[rustfmt::skip]
const ROLES: [Color32; crate::ui::theme::ROLES] = palette(&[
    (BG, rgb(0x000000)), (RAISED, rgb(0x0A0D10)), (HOVER, rgb(0x12171C)), (LINE, rgb(0x1A2026)), (LINE_STRONG, rgb(0x303A43)), (TEXT, rgb(0xE9EEF2)), (DIM, rgb(0x9AA6B0)), (FAINT, rgb(0x6A7580)), (LOUD, rgb(0xFFFFFF)),
    (A0, rgb(0xFFD75E)), (A1, rgb(0xFFD75E)), (PRESS, rgb(0xFFD75E)), (ON_PRESS, rgb(0x0A0D10)), (LINK, rgb(0x7FB2FF)), (WARN, rgb(0xFF9A3D)), (ON_WARN, rgb(0x0A0D10)), (ERROR, rgb(0xFF5A52)), (ON_ERROR, rgb(0x0A0D10)), (HERE, rgb(0xFFD75E)), (ON_HERE, rgb(0x0A0D10)),
    (EDIT, rgb(0x57C7FF)), (MOVED, rgb(0x57C7FF)), (STOP, rgb(0xFF5E9C)), (NEXT, rgb(0x5FE0A0)), (YOURS, rgb(0x57C7FF)), (CLOSE, rgb(0xD92D3A)), (LIMIT, rgb(0x101418)),
    (SELECT, rgb(0x17324A)), (DIFF, rgb(0x2A1C3C)), (HIT, rgb(0x2C2A10)), (FOUND, rgb(0x4A4210)), (MARK, rgb(0x1C1830)), (NEAR, rgb(0x0E1216)), (NEXT_ROW, rgb(0x0F241A)),
    (FLOW, rgb(0xFFD75E)), (REGISTER, rgb(0x8CE0B4)), (NUMBER, rgb(0xD9B45A)), (NAME, rgb(0x7FB2FF)), (QUOTE, rgb(0xFF7AA8)), (COMMENT, rgb(0x9AA6B0)), (SIGN, rgb(0x7C8791)), (LEAD, rgb(0x38424B)),
    (ZERO, rgb(0x606B75)), (CONTROL, rgb(0xC9A95A)), (ASCII, rgb(0xE9EEF2)), (HIGH, rgb(0x7FB2FF)), (FF, rgb(0xFF7AA8)), (PLAIN, rgb(0xD5DCE2)), (LOW, rgb(0x9FB0B8)), (MID, rgb(0xE8A04A)), (TOP, rgb(0x6FD0F0)),
    (MAP_ZERO, rgb(0x0E1114)), (MAP_LOW, rgb(0x4A545C)), (MAP_TEXT, rgb(0xD8DEE2)), (MAP_HIGH, rgb(0x5C86C4)), (MEM_EXEC, rgb(0x235066)), (MEM_WRITE, rgb(0x453B1B)), (MEM_BOTH, rgb(0xB23F39)), (MEM_READ, rgb(0x1A2026)),
    (SCRIM, wash(0, 0.65)), (SHADOW, wash(0, 0.78)), (BLOOM, Color32::TRANSPARENT),
]);
