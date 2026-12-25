//! Filings: magnetism on bright paper. Ink is you, red is intervention, blue is reference.
use super::{Arrow, Caret, Corners, End, Here, Mark, Plate, Spec, State as Mood, Under, Wash, Weight, World, faces::{Face, Faces, Own, windows}, hatch, over_all, rounding, under};
use crate::ui::{
    anim::{self, List, Motion, Travel},
    moments::{Moment, State},
    stage::{self, Frame, Place, Scene, Wgsl},
    theme::{ByteColors, Role::*, fade, mix, palette, rgb, role, wash, word},
};
use eframe::egui::{Align2, Color32, Context, Frame as Box, Id, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, emath::easing, pos2, vec2};
use std::{collections::VecDeque, f32::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, PI, TAU}, sync::Arc, time::Duration};

pub struct Filings;

/// What turns swings with this stiffness and loses this share of it.
const STIFF: f32 = 26.0;
const LOST: f32 = 0.42;

/// Of a needle that was let go `t` seconds ago: from 1 past 0 and back.
fn swing(t: f32) -> f32 {
    let t = t.max(0.0);
    (-LOST * STIFF * t).exp() * (STIFF * (1.0 - LOST * LOST).sqrt() * t).cos()
}

fn sliver(p: &Painter, at: Pos2, angle: f32, long: f32, stroke: Stroke) {
    let d = Vec2::angled(angle) * long / 2.0;
    p.line_segment([at - d, at + d], stroke);
}

/// Of a compass, round its middle. The half in `point` shows where it points.
fn needle(p: &Painter, at: Pos2, angle: f32, size: Vec2, tail: Color32, point: Color32) {
    let (d, side) = (Vec2::angled(angle) * size.x / 2.0, Vec2::angled(angle + FRAC_PI_2) * size.y / 2.0);
    for (end, c) in [(at - d, tail), (at + d, point)] {
        p.add(Shape::convex_polygon(vec![end, at + side, at - side], c, Stroke::NONE));
    }
}

fn triangle(p: &Painter, points: [Pos2; 3], c: Color32) {
    p.add(Shape::convex_polygon(points.to_vec(), c, Stroke::NONE));
}

fn frame(p: &Painter, r: Rect, width: f32, c: Color32) {
    p.rect_stroke(r, 0.0, Stroke::new(width, c), StrokeKind::Inside);
}

/// Along one side of a box.
fn left(p: &Painter, r: Rect, width: f32, c: Color32) {
    p.rect_filled(r.with_max_x(r.left() + width), 0.0, c);
}
fn top(p: &Painter, r: Rect, width: f32, c: Color32) {
    p.rect_filled(r.with_max_y(r.top() + width), 0.0, c);
}
fn bottom(p: &Painter, r: Rect, width: f32, c: Color32) {
    p.rect_filled(r.with_min_y(r.bottom() - width), 0.0, c);
}

impl World for Filings {
    fn spec(&self) -> &'static Spec {
        &SPEC
    }

    fn caret(&self, p: &Painter, c: &Caret) {
        let (r, ink) = (c.rect, fade(role(HERE), if c.focused { 1.0 } else { 0.55 }));
        if c.other {
            return frame(p, r, 1.0, ink);
        }
        let flag = |at: Pos2, size: f32| triangle(p, [at, at + vec2(size, 0.0), at + vec2(0.0, size)], role(EDIT));
        if c.insert {
            left(p, r, 2.5, ink);
            flag(r.min + vec2(2.5, 0.0), 5.0);
        } else {
            p.rect_filled(r, 0.0, mix(role(BG), role(HERE), if c.focused { 1.0 } else { 0.8 }));
            flag(r.min, 5.0);
        }
        if let Some(x) = c.digit.filter(|_| c.focused) {
            // Under the digit that the next key replaces.
            p.hline(x, r.bottom() - 2.5, Stroke::new(1.5, role(if c.insert { HERE } else { ON_HERE })));
        }
    }

    fn wash(&self, p: &Painter, w: Wash, parts: &[(Rect, [f32; 4])]) {
        for (r, radii) in parts {
            p.rect_filled(*r, rounding(*radii), if w == Wash::Next { role(NEXT_ROW) } else { w.color() });
            match w {
                Wash::Select { .. } => left(p, *r, 1.5, role(LINK)),
                Wash::Diff => hatch(p, *r, 5.0, Stroke::new(1.0, fade(role(EDIT), 0.4))),
                Wash::Changed => bottom(p, *r, 1.5, role(EDIT)),
                Wash::Hit => frame(p, *r, 1.0, role(LINE_STRONG)),
                Wash::Found => frame(p, *r, 1.5, role(TEXT)),
                Wash::Next | Wash::NextRow => left(p, *r, 2.0, role(NEXT)),
                _ => {}
            }
        }
    }

    fn under(&self, p: &Painter, u: Under, r: Rect) {
        let red = Stroke::new(1.5, role(EDIT));
        match u {
            // A filing under the value, tipped the way it went.
            Under::Moved { age: 0, up } => {
                let tip = up.map_or(0.0, |up| if up { 1.5 } else { -1.5 });
                p.line_segment([pos2(r.left(), r.bottom() - 2.0 + tip), pos2(r.right(), r.bottom() - 2.0 - tip)], red);
            }
            Under::Bookmark => bottom(p, r, 1.0, fade(role(LINK), 0.7)),
            Under::Leads => bottom(p, r.translate(vec2(0.0, -2.0)), 1.0, fade(role(LINK), 0.5)),
            Under::Pointed => bottom(p, r.translate(vec2(0.0, -1.5)), 1.5, role(LINK)),
            _ => under(p, u, r),
        }
    }

    fn mark(&self, p: &Painter, at: Pos2, m: Mark) {
        let (stop, ink) = (role(STOP), role(NEXT));
        let long = |s: Vec2| vec2(if s.x < 6.0 { 9.0 } else { 12.0 }, 5.0);
        match m {
            Mark::Breakpoint { on, logs: true, .. } => {
                let shape = [vec2(0.0, -4.5), vec2(4.5, 0.0), vec2(0.0, 4.5), vec2(-4.5, 0.0)].map(|v| at + v).to_vec();
                p.add(Shape::convex_polygon(shape, if on { stop } else { Color32::TRANSPARENT }, Stroke::new(1.2, stop)));
            }
            Mark::Breakpoint { on, conditional, .. } => {
                if on {
                    p.circle_filled(at, 4.5, stop);
                }
                if on && conditional {
                    // One half is left white.
                    let arc = (0..=12).map(|i| at + Vec2::angled(-FRAC_PI_2 + PI * i as f32 / 12.0) * 3.3).collect();
                    p.add(Shape::convex_polygon(arc, role(BG), Stroke::NONE));
                }
                p.circle_stroke(at, 3.75, Stroke::new(1.5, stop));
            }
            Mark::Offer => drop(p.circle_stroke(at, 3.75, Stroke::new(1.5, fade(stop, 0.4)))),
            Mark::Switch { lit, hovered, broken } => {
                let line = if broken { role(ERROR) } else { mix(role(FAINT), stop, lit.max(hovered as u8 as f32 * 0.5)) };
                p.circle_stroke(at, 4.25, Stroke::new(1.5, line));
                if broken {
                    sliver(p, at, -FRAC_PI_4, 9.0, Stroke::new(1.5, line));
                } else {
                    p.circle_filled(at, 4.5 * lit, stop);
                }
            }
            Mark::Next(s) => {
                let s = long(s);
                let c = at - vec2(s.x / 2.0, 0.0);
                // Its point is as red as a breakpoint that it lies on.
                needle(p, c, 0.0, s + vec2(5.0, 3.0), role(BG), role(BG));
                needle(p, c, 0.0, s, ink, stop);
            }
            Mark::Then(s) => {
                let s = long(s);
                let c = at - vec2(s.x / 2.0, 0.0);
                let shape = [vec2(s.x, 0.0), vec2(0.0, s.y), vec2(-s.x, 0.0), vec2(0.0, -s.y)].map(|v| c + v / 2.0).to_vec();
                p.add(Shape::closed_line(shape, Stroke::new(1.0, ink)));
            }
            Mark::Bookmark => triangle(p, [at + vec2(3.5, 0.0), at + vec2(-3.0, 4.0), at + vec2(-3.0, -4.0)], role(LINK)),
            Mark::Unsaved => {
                p.circle_stroke(at, 4.0, Stroke::new(1.2, role(TEXT)));
                p.circle_filled(at, 2.0, role(EDIT));
            }
            // The red goes out, then the ring closes.
            Mark::Saved(t) => {
                p.circle_stroke(at, 4.0 * t.min(0.5) * 2.0, Stroke::new(1.2, fade(role(TEXT), t * 2.0)));
                p.circle_filled(at, 4.0 * (t - 0.5).max(0.0), role(EDIT));
            }
            Mark::State(mood, age) => state(p, at, mood, age),
            // A filing: it lies where the program came by, and stands where it did not.
            Mark::Ran(true, _) => sliver(p, at, 0.0, 6.0, Stroke::new(1.5, role(TEXT))),
            Mark::Ran(false, _) => sliver(p, at, -FRAC_PI_3, 7.0, Stroke::new(1.0, fade(role(FAINT), 0.7))),
        }
    }

    fn here(&self, p: &Painter, h: Here, r: Rect, shown: f32) {
        let ink = fade(role(HERE), shown);
        match h {
            Here::Tab => top(p, r.shrink2(vec2(6.0, 0.0)), 3.0, ink),
            Here::PaneTab => top(p, r, 2.0, ink),
            Here::Rail => {
                // It dips on the way to another panel, as it does when a compass is carried.
                let id = Id::unique(("needle-of-the-rail", p.ctx().viewport_id()));
                let last = p.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(r.top());
                p.ctx().data_mut(|d| d.insert_temp(id, r.top()));
                let dip = ((r.top() - last) * 0.09).clamp(-1.0, 1.0);
                needle(p, pos2(r.left() + 8.0, r.top() + 21.0), dip, vec2(13.0, 5.0), ink, fade(role(EDIT), shown));
            }
            Here::Segment => bottom(p, r.shrink2(vec2(1.0, 0.0)), 2.5, ink),
            // Ruled above and below, so that it cannot be taken for the next instruction.
            Here::Line => {
                p.rect_filled(r, 0.0, fade(role(NEAR), shown));
                top(p, r, 1.0, ink);
                bottom(p, r, 1.0, ink);
            }
            Here::Row | Here::Cell | Here::Item => {
                p.rect_filled(r, 0.0, fade(role(HOVER), shown));
                left(p, r, 3.0, ink);
            }
        }
    }

    fn plate(&self, p: &Painter, k: Plate, r: Rect, hover: f32, down: bool) -> Color32 {
        match k {
            Plate::Primary { .. } => {
                let r = if down { r.translate(vec2(1.0, 1.0)) } else { r };
                p.rect_filled(r, 0.0, role(PRESS));
                bottom(p, r, 3.0 * hover, role(EDIT));
                role(ON_PRESS)
            }
            Plate::Quiet => {
                let r = if down { r.translate(vec2(1.0, 1.0)) } else { r };
                p.rect_filled(r, 0.0, fade(role(HOVER), hover));
                frame(p, r, 1.0, mix(role(FAINT), role(TEXT), hover));
                role(TEXT)
            }
            Plate::Icon => {
                p.rect_filled(r, 0.0, fade(role(HOVER), hover));
                mix(role(DIM), role(TEXT), hover)
            }
            Plate::Chip { on } => {
                p.rect_filled(r, 0.0, fade(role(HOVER), hover.max(on)));
                frame(p, r, 1.0, mix(role(LINE_STRONG), role(TEXT), on));
                bottom(p, r, 2.5 * on, role(TEXT));
                mix(mix(role(DIM), role(TEXT), hover), role(TEXT), on)
            }
            // A magnet that turns over: only on is it one.
            Plate::Switch { on } => {
                let turned = -(PI * on).cos();
                let bar = Rect::from_center_size(r.center(), vec2((r.width() * turned.abs()).max(3.0), 12.0));
                let c = bar.center().x;
                let (red, grey) = if turned > 0.0 { (bar.with_min_x(c), bar.with_max_x(c)) } else { (bar.with_max_x(c), bar.with_min_x(c)) };
                p.rect_filled(grey, 0.0, mix(role(HOVER), role(TEXT), on));
                p.rect_filled(red, 0.0, mix(role(LINE_STRONG), role(STOP), on));
                frame(p, bar, 1.0, mix(mix(role(FAINT), role(TEXT), hover), role(TEXT), on));
                role(TEXT)
            }
            Plate::Field { focus, error, .. } => {
                frame(p, r, 1.0, if error { role(ERROR) } else { mix(role(LINE_STRONG), role(TEXT), focus) });
                if error {
                    left(p, r, 4.0, role(ERROR));
                }
                bottom(p, r, 2.0 * focus, role(if error { ERROR } else { TEXT }));
                role(TEXT)
            }
        }
    }

    /// An error is always a red plate, since red writing means changed.
    fn note(&self, error: bool) -> (Box, Color32, Color32) {
        if error {
            (Box::NONE.fill(role(ERROR)).stroke(Stroke::new(1.0, role(ERROR))), role(ON_ERROR), role(ON_ERROR))
        } else {
            (Box::NONE.fill(role(RAISED)).stroke(Stroke::new(1.0, role(TEXT))), role(LINK), role(TEXT))
        }
    }

    fn focus(&self, p: &Painter, r: Rect, large: bool) {
        p.rect_stroke(r, 0.0, Stroke::new(2.0, role(TEXT)), if large { StrokeKind::Outside } else { StrokeKind::Inside });
    }

    fn head(&self, p: &Painter, r: Rect) {
        p.hline(r.x_range().shrink(12.0), r.top() - 3.0, Stroke::new(1.0, role(TEXT)));
    }

    fn sheet(&self, p: &Painter, r: Rect, t: f32) {
        frame(p, r, 1.0, fade(role(TEXT), t));
        p.rect_stroke(r.expand(3.0), 0.0, Stroke::new(1.0, fade(role(LINE_STRONG), t)), StrokeKind::Outside);
    }

    fn seam(&self, p: &Painter, r: Rect, t: f32) {
        p.rect_filled(r, 0.0, fade(role(TEXT), t));
    }

    fn view(&self, p: &Painter, r: Rect, _map: Rect, t: f32) {
        p.rect_filled(r, 0.0, fade(role(TEXT), 0.08 + 0.07 * t));
        let leg = 5.0;
        for (x, dir) in [(r.left(), 1.0), (r.right(), -1.0)] {
            let path = [pos2(x + dir * leg, r.top()), pos2(x, r.top()), pos2(x, r.bottom()), pos2(x + dir * leg, r.bottom())];
            p.line(path.to_vec(), Stroke::new(1.5 + 0.5 * t, role(TEXT)));
        }
    }

    /// A line of the field: out of one instruction in a wide arc and into another.
    fn arrow(&self, p: &Painter, a: &Arrow) {
        let c = if a.taken == Some(true) { role(FLOW) } else if a.lit { role(LINK) } else { mix(role(LINE_STRONG), role(FAINT), 0.4) };
        let stroke = Stroke::new(if a.taken == Some(true) || a.lit { 1.5 } else { 1.0 }, c);
        let (Some(&from), Some(&to)) = (a.path.first(), a.path.last()) else { return };
        let lane = a.path.iter().map(|q| q.x).fold(f32::MAX, f32::min);
        let round = |end: Pos2, other: Pos2| {
            if end.x == lane {
                return vec![end];
            }
            // In the gutter there is room to bend only downwards.
            let high = ((other.y - end.y).abs() / 2.0).min(13.0) * (other.y - end.y).signum();
            (0..=8).map(|i| FRAC_PI_2 * i as f32 / 8.0).map(|t| pos2(end.x + (lane - end.x) * t.sin(), end.y + high * (1.0 - t.cos()))).collect()
        };
        let mut path = round(from, to);
        path.extend(round(to, from).into_iter().rev());
        if a.taken == Some(false) {
            p.extend(Shape::dashed_line(&path, stroke, 1.5, 3.0));
        } else {
            p.line(path, stroke);
        }
        if let Some((at, dir)) = a.head {
            triangle(p, [at + dir * 4.0, at - dir * 2.0 + dir.rot90() * 3.5, at - dir * 2.0 - dir.rot90() * 3.5], c);
        }
    }

    fn logo(&self, p: &Painter, rect: Rect, alpha: f32) {
        let (c, r) = (rect.center(), rect.width() / 2.0);
        let w = (rect.width() * 0.085).max(1.6);
        let hexagon = (0..6).map(|i| c + Vec2::angled(FRAC_PI_3 * i as f32 - FRAC_PI_2) * r).collect();
        p.add(Shape::closed_line(hexagon, Stroke::new(w, fade(role(TEXT), alpha))));
        p.rect_filled(Rect::from_center_size(c, vec2(w * 1.25, r * 0.8)), 0.0, fade(role(EDIT), alpha));
    }

    fn word(&self, p: &Painter, at: Pos2, alpha: f32) {
        p.text(at, Align2::CENTER_CENTER, "hexed", word(38.0), fade(role(TEXT), alpha));
    }

    /// Filings that something attracts, repels or throws about.
    fn ring(&self, p: &Painter, r: Rect, m: Moment, t: f32) {
        let (n, c) = (12, r.center());
        // The magnet is gone all at once: filings fly over the whole sheet, and tumble as they do.
        if m == Moment::Crash {
            let (p, far) = over_all(p, c);
            let part = |i: usize, by: f32| (i as f32 * by).fract();
            for i in 0..420 {
                let (a, fast) = (TAU * part(i, 0.618_034), 0.08 + 0.92 * part(i, 0.754_878));
                let at = c + Vec2::angled(a) * far * fast * (1.0 - t * t * t);
                let s = Stroke::new(1.0 + part(i, 0.569_84), fade(role(if i % 9 == 0 { ERROR } else { TEXT }), (1.6 * t).min(0.85)));
                sliver(&p, at, a + 9.0 * (part(i, 0.414_21) - 0.5) * (1.0 - t), 6.0 + 7.0 * part(i, 0.324_717), s);
            }
        }
        for i in 0..n {
            let a = TAU * (i as f32 + 0.5) / n as f32;
            let out = Vec2::angled(a);
            // From the edge of the box, whatever its form.
            let edge = (r.width() / 2.0 / out.x.abs().max(1e-3)).min(r.height() / 2.0 / out.y.abs().max(1e-3));
            match m {
                // They fly in and lie down round the target.
                Moment::Jump => sliver(p, c + out * (edge + 3.0 + 16.0 * t * t), a + FRAC_PI_2 * (1.0 - swing(0.6 * (1.0 - t))), 7.0, Stroke::new(1.4, fade(role(TEXT), t * 3.0))),
                Moment::Break => sliver(p, c + out * (9.0 + 11.0 * (1.0 - t * t)), a, 4.0, Stroke::new(1.5, fade(role(STOP), t * 2.0))),
                Moment::Crash => sliver(p, c + out * (7.0 + 13.0 * (1.0 - t * t)), a + 2.4 * i as f32 * (1.0 - t), 5.0, Stroke::new(1.5, fade(role(ERROR), t * 2.0))),
                _ => {}
            }
        }
    }

    fn feed(&self, ctx: &Context, f: &Frame, places: &[(Place, Rect)], own: &mut [[f32; 4]; 32]) {
        feed(ctx, f, places, own);
    }
}

/// The needle in the debugger's bar. While the program runs it turns, for as long as somebody is there.
fn state(p: &Painter, at: Pos2, mood: Mood, age: f32) {
    let (ctx, size) = (p.ctx(), vec2(12.0, 5.0));
    let (ink, red) = (role(TEXT), role(STOP));
    let calm = anim::reduced();
    match mood {
        Mood::Running => {
            let id = Id::unique(("needle-of-the-bar", ctx.viewport_id()));
            let speed = anim::toggle(ctx, id, stage::awake(ctx), 1.5);
            let now = ctx.input(|i| i.time);
            let (mut turn, last) = ctx.data(|d| d.get_temp::<(f32, f64)>(id)).unwrap_or((0.0, now));
            if speed > 0.0 {
                turn = (turn + 0.5 * speed * (now - last).min(0.1) as f32).fract();
                ctx.request_repaint_after(Duration::from_millis(33));
            }
            ctx.data_mut(|d| d.insert_temp(id, (turn, now)));
            needle(p, at, turn * TAU - FRAC_PI_4, size, ink, red);
        }
        // It comes to rest on what is written beside it.
        Mood::Stopped => {
            if age < 0.7 && !calm {
                ctx.request_repaint();
            }
            needle(p, at, if calm { 0.0 } else { -1.9 * swing(age) }, size, ink, red);
        }
        // Broken.
        Mood::Bad => {
            sliver(p, at + vec2(-2.5, 1.0), 0.9, 7.0, Stroke::new(2.0, role(ERROR)));
            sliver(p, at + vec2(2.5, -1.0), -0.5, 7.0, Stroke::new(2.0, role(ERROR)));
        }
        Mood::Quiet => needle(p, at, 0.0, size, fade(role(FAINT), 0.6), role(FAINT)),
    }
}

// ---------------------------------------------------------------- The field

/// Something that swings to where it belongs.
#[derive(Clone, Copy, PartialEq)]
struct Swinging {
    at: f32,
    speed: f32,
}

impl Swinging {
    fn rest(at: f32) -> Self {
        Self { at, speed: 0.0 }
    }

    /// Solved, so that it is the same at any frame rate.
    fn step(&mut self, to: f32, stiff: f32, dt: f32) {
        let (loss, turn) = (LOST * stiff, stiff * (1.0 - LOST * LOST).sqrt());
        let off = self.at - to;
        let k = (self.speed + loss * off) / turn;
        let ((sin, cos), fall) = ((turn * dt).sin_cos(), (-loss * dt).exp());
        let next = fall * (off * cos + k * sin);
        *self = Self { at: to + next, speed: fall * turn * (k * cos - off * sin) - loss * next };
        if next.abs() < 1e-3 && self.speed.abs() < 0.05 {
            *self = Self::rest(to);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Of {
    /// The first pole: the caret, or the pointer on the start screen.
    Mover,
    Seen(Place),
}

#[derive(Clone)]
struct Pole {
    of: Of,
    x: Swinging,
    y: Swinging,
    charge: Swinging,
}

/// The poles of a window as they are, which is not yet where they belong.
#[derive(Clone)]
struct Field {
    poles: Vec<Pole>,
    /// Where the first pole belongs.
    first: Pos2,
    /// Where it was, and when; newest last.
    past: VecDeque<(f64, Pos2)>,
    /// Where the program crashed, and how much is left of that.
    crash: (Pos2, Swinging),
    run: Swinging,
    /// How visible the far pole of the start screen is.
    lone: Swinging,
    /// When the filings were strewn for a file that was not read yet.
    strewn: f64,
    time: f64,
    resting: bool,
}

/// Places in what the shader gets.
const POLES: usize = 8;
const MOST: usize = 12;
/// Lines come from a pole whole only if its charge is one of 28 parts.
const PART: f32 = 1.0 / 28.0;

/// What pulls, and how much. The first pole comes first; `last` is where it was before.
fn wanted(f: &Frame, places: &[(Place, Rect)], last: Option<Pos2>) -> Vec<(Of, Pos2, f32)> {
    let window = Rect::from_min_size(Pos2::ZERO, f.size.into());
    let centers = |k: Place| places.iter().filter(move |p| p.0 == k).map(move |p| window.clamp(p.1.center()));
    let ages = |what: Moment| f.events.iter().filter(move |e| e[4] == what.number() as f32).map(|e| (e[5], pos2(e[2], e[3])));
    let mut out = vec![];
    if let Some(mark) = centers(Place::Mark).next() {
        let far = pos2(window.width() * 0.70, window.height() * 0.27);
        out.push((Of::Mover, if f.pointer[0] >= 0.0 { f.pointer.into() } else { far }, -1.0));
        out.push((Of::Seen(Place::Mark), mark, 1.0));
    } else {
        // While something else is typed into, the caret stays where it was.
        let caret = centers(Place::Caret).last().or(last).unwrap_or(window.center());
        // The field is gone for a moment when the program is.
        let whole = ages(Moment::Exit).last().map_or(1.0, |(age, _)| 1.0 - smooth(age / 0.5) + smooth((age - 0.7) / 0.4));
        out.push((Of::Mover, caret, whole));
        out.extend(centers(Place::Target).next().map(|at| (Of::Seen(Place::Target), at, -whole)));
        let next = centers(Place::Next).next();
        out.extend(next.map(|at| (Of::Seen(Place::Next), at, -22.0 * PART * whole)));
        let hit = ages(Moment::Break).last().map_or(0.0, |(age, _)| (PI * (age / 0.5).min(1.0)).sin());
        let mut points: Vec<Pos2> = centers(Place::Breakpoint).collect();
        points.sort_by(|a, b| a.distance(caret).total_cmp(&b.distance(caret)));
        out.extend(points.into_iter().take(4).map(|at| {
            let here = next.is_some_and(|n| (n.y - at.y).abs() < 12.0);
            (Of::Seen(Place::Breakpoint), at, 0.5 * whole * if here { 1.0 + 3.0 * hit } else { 1.0 })
        }));
        out.extend(centers(Place::Match).take(4).map(|at| (Of::Seen(Place::Match), at, 4.0 * PART)));
        // Something stays for a moment where a jump came from.
        out.extend(ages(Moment::Jump).last().filter(|(age, _)| *age < 0.9).map(|(age, from)| (Of::Seen(Place::Tab), from, -0.5 * (1.0 - smooth(age / 0.9)))));
    }
    out.truncate(MOST);
    out
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Field {
    fn new(wanted: &[(Of, Pos2, f32)], now: f64) -> Self {
        let poles = wanted.iter().map(|&(of, at, charge)| Pole { of, x: Swinging::rest(at.x), y: Swinging::rest(at.y), charge: Swinging::rest(charge) }).collect();
        let first = wanted[0].1;
        Self { poles, first, past: [(now, first)].into(), crash: (first, Swinging::rest(0.0)), run: Swinging::rest(0.0), lone: Swinging::rest(1.0), strewn: now, time: now, resting: true }
    }

    /// Everything swings on for `dt`.
    fn step(&mut self, f: &Frame, wanted: &[(Of, Pos2, f32)], now: f64) {
        let before = (self.now(), self.resting);
        self.first = wanted[0].1;
        // After a rest the time that went by was not spent swinging.
        let dt = ((now - self.time) as f32).clamp(0.0, if self.resting { 1.0 / 60.0 } else { 0.1 });
        if before.1 {
            self.past.push_back((now - dt as f64, before.0));
        }
        self.time = now;
        let stiff = STIFF / f.amount.max(0.01);
        let mut left = std::mem::take(&mut self.poles);
        for &(of, at, charge) in wanted {
            // Of breakpoints and matches the nearest is the same one as before, unless it is far away.
            let same = |p: &Pole| p.of == of && (!matches!(of, Of::Seen(Place::Breakpoint | Place::Match)) || pos2(p.x.at, p.y.at).distance(at) < 60.0);
            let old = left.iter().position(same).map(|i| left.swap_remove(i));
            let mut p = old.unwrap_or(Pole { of, x: Swinging::rest(at.x), y: Swinging::rest(at.y), charge: Swinging::rest(0.0) });
            p.x.step(at.x, stiff, dt);
            p.y.step(at.y, stiff, dt);
            p.charge.step(charge, stiff, dt);
            self.poles.push(p);
        }
        // What is no longer there lets go.
        for mut p in left {
            p.charge.step(0.0, stiff, dt);
            if p.charge != Swinging::rest(0.0) && self.poles.len() < MOST {
                self.poles.push(p);
            }
        }
        if let Some(e) = f.events.iter().find(|e| e[4] == Moment::Open(0.0).number() as f32 && e[7] == 0.0) {
            self.strewn = now - e[5] as f64;
        }
        let crashed = f.state == State::Crashed as u8 as f32;
        if crashed && self.crash.1.at < 0.01 {
            self.crash.0 = wanted.iter().find(|w| w.0 == Of::Seen(Place::Next)).unwrap_or(&wanted[0]).1;
        }
        self.crash.1.step(crashed as u8 as f32, stiff, dt);
        self.run.step((f.state == State::Running as u8 as f32) as u8 as f32, stiff, dt);
        self.lone.step((wanted[0].2 < 0.0 && f.pointer[0] < 0.0) as u8 as f32, stiff, dt);

        self.past.push_back((now, self.now()));
        while self.past.len() > 2 && self.past[1].0 < now - 0.6 {
            self.past.pop_front();
        }
        let still = |p: &Pole| [p.x, p.y, p.charge].iter().all(|s| s.speed == 0.0);
        self.resting = self.poles.iter().all(still) && [self.crash.1, self.run, self.lone].iter().all(|s| s.speed == 0.0) && now - self.strewn > 1.4 && self.past.iter().all(|p| p.1 == self.now());
    }

    fn now(&self) -> Pos2 {
        pos2(self.poles[0].x.at, self.poles[0].y.at)
    }

    /// Where the first pole was at `time`.
    fn then(&self, time: f64) -> Pos2 {
        let i = self.past.partition_point(|p| p.0 <= time);
        match (i.checked_sub(1).and_then(|i| self.past.get(i)), self.past.get(i)) {
            (Some(a), Some(b)) => a.1.lerp(b.1, ((time - a.0) / (b.0 - a.0).max(1e-6)) as f32),
            (Some(a), None) => a.1,
            (None, b) => b.map_or(self.now(), |b| b.1),
        }
    }
}

fn feed(ctx: &Context, f: &Frame, places: &[(Place, Rect)], own: &mut [[f32; 4]; 32]) {
    let now = ctx.input(|i| i.time);
    // A card of the picker shows a field of its own, thinner because it is written on.
    let card = Vec2::from(f.size) != ctx.content_rect().size();
    let id = Id::unique(("field", ctx.viewport_id()));
    let old = ctx.data(|d| d.get_temp::<Arc<Field>>(id)).filter(|_| !card);
    let wanted = if card {
        let at = |x: f32, y: f32| pos2(x * f.size[0], y * f.size[1]);
        vec![(Of::Mover, at(0.82, 0.28), -1.0), (Of::Seen(Place::Mark), at(0.5, 0.86), 1.0)]
    } else {
        wanted(f, places, old.as_ref().map(|o| o.first))
    };
    let calm = f.still > 0.0 || !ctx.input(|i| i.focused);
    let mut field = old.map_or_else(|| Field::new(&wanted, now), Arc::unwrap_or_clone);
    if card || calm {
        // At rest, and nothing is on its way.
        let crash = if f.state == State::Crashed as u8 as f32 { 1.0 } else { 0.0 };
        field = Field { strewn: now - 1e3, crash: (if crash > 0.0 { field.crash.0 } else { wanted[0].1 }, Swinging::rest(crash)), run: Swinging::rest((f.state == State::Running as u8 as f32) as u8 as f32), lone: Swinging::rest((wanted[0].2 < 0.0 && f.pointer[0] < 0.0) as u8 as f32), ..Field::new(&wanted, now) };
    } else {
        field.step(f, &wanted, now);
        if !field.resting {
            ctx.request_repaint();
        }
    }

    for i in 0..16 {
        let at = field.then(now - i as f64 / 30.0);
        own[i / 2][i % 2 * 2..][..2].copy_from_slice(&[at.x, at.y]);
    }
    for (to, p) in own[POLES..].iter_mut().zip(&field.poles) {
        *to = [p.x.at, p.y.at, p.charge.at, if p.of == Of::Mover && p.charge.at < 0.0 { 9.0 } else { 0.0 }];
    }

    // ---- What happens
    let event = |what: Moment| f.events.iter().rev().find(|e| e[4] == what.number() as f32);
    // Behind text it comes and goes with what caused it. Steps follow one another too fast for that.
    let seen = [(Moment::Save, 1.0), (Moment::Fail, 1.0), (Moment::Jump, 0.9), (Moment::Crash, 1.0), (Moment::Break, 0.8), (Moment::Stop, 0.8), (Moment::Run, 0.5), (Moment::Exit, 0.6), (Moment::Open(0.0), 0.7)];
    let behind = seen.iter().filter_map(|(m, most)| event(*m).filter(|e| *m != Moment::Open(0.0) || e[7] == 0.0).map(|e| most * smooth(e[5] / 0.08) * (1.0 - smooth((e[5] - 0.6) / 0.5)))).fold(0.0, f32::max);
    let strewn = (now - field.strewn) as f32;
    own[20] = [field.poles.len() as f32, if card { 0.2 } else { 0.62 }, strewn, behind];
    if let Some((e, flat)) = event(Moment::Save).map(|e| (e, 1.0)).or(event(Moment::Fail).map(|e| (e, 0.5))) {
        own[21] = [e[0], e[1], e[5], flat];
    }
    if let Some(e) = event(Moment::Edit) {
        own[22] = [e[0], e[1], e[5], 1.0];
    }
    let (at, left) = field.crash;
    own[23] = [at.x, at.y, if f.since >= 1.15 || calm { 1e5 } else { f.since * 1200.0 }, left.at.clamp(0.0, 1.2)];
    if let Some((e, much)) = [(Moment::Jump, 0.9), (Moment::Break, 0.8), (Moment::Stop, 0.7), (Moment::Step, 0.35), (Moment::Open(1.0), 0.5)].iter().find_map(|(m, much)| Some((event(*m)?, much))) {
        own[24] = [e[0], e[1], e[5], *much];
    }
    if let (false, Some(mark)) = (card, field.poles.iter().find(|p| p.of == Of::Seen(Place::Mark))) {
        own[25] = [mark.x.at, mark.y.at, 1.0, 0.0];
    }
    let search = event(Moment::Search(0.0)).map_or([0.0; 2], |e| [e[7], 17.0 * PART * (1.0 - smooth((e[5] - 0.9) / 0.3))]);
    own[26] = [field.run.at, search[0], search[1], 0.0];
    let first = field.now();
    own[27] = [first.x, first.y, 7.0, if card { 0.0 } else { field.lone.at.clamp(0.0, 1.0) }];
    if !card {
        ctx.data_mut(|d| d.insert_temp(id, Arc::new(field)));
    }
}

static SPEC: Spec = Spec {
    key: "filings",
    name: "Filings",
    roles: ROLES,
    faces: Faces {
        key: "filings",
        ui: windows(SITKA, &[(b"opsz", 11.0), (b"wght", 400.0)], 1.0, Own::Geist(400.0)),
        small: windows(SITKA, &[(b"opsz", 7.0), (b"wght", 400.0)], 1.0, Own::Geist(400.0)),
        medium: windows(SITKA, &[(b"opsz", 11.0), (b"wght", 600.0)], 1.0, Own::Geist(560.0)),
        title: windows(SITKA, &[(b"opsz", 20.0), (b"wght", 600.0)], 1.0, Own::Geist(560.0)),
        note: windows(&["SitkaVF-Italic.ttf", "georgiai.ttf"], &[(b"opsz", 11.0), (b"wght", 400.0)], 1.0, Own::Geist(400.0)),
        word: windows(SITKA, &[(b"opsz", 28.0), (b"wght", 400.0)], 1.0, Own::Geist(400.0)),
        mono: [CONSOLAS, CONSOLAS, CONSOLAS_BOLD, CONSOLAS_BOLD],
    },
    corners: Corners::Square,
    motion: Motion { hover: [0.06, 0.06], open: Some([0.07, 0.06]), grow: 1.0, ease: easing::cubic_out, travel: Travel::Spring(38.0, 0.72), caret: Travel::Spring(38.0, 0.72), scroll: 30.0, pace: 1.0, list: List::Scattered(0.12), glows: 0.0 },
    scene: Scene::Wgsl(Wgsl {
        source: include_str!("filings.wgsl"),
        bake: None,
        picture: None,
        scale: 1.0,
        ambient: |s| if s == State::Running { 0.25 } else { 0.0 },
        still: 0.0,
        rooms: [1.0, 0.7, 0.3, 0.0, 0.0, 0.08],
        dense: 0.35,
        lingers: 1.2,
        lasts: |_| 1.2,
    }),
    solid: true,
    bars: [3.0, 7.0],
    weight: |b, how| if how == ByteColors::Class && matches!(b, 0x20..=0x7E | 0xFF) { Weight::Strong } else { Weight::Normal },
    token: |t| if matches!(t, TEXT | FLOW) { Weight::Strong } else { Weight::Normal },
    follows: &[(PRESS, End::First), (ON_PRESS, End::First), (HERE, End::First), (ON_HERE, End::First), (EDIT, End::Second), (STOP, End::Second), (YOURS, End::Second), (FLOW, End::Second)],
    moved: |age| (age == 0).then(|| role(MOVED)),
    shows: |m| match m {
        Moment::Jump | Moment::Save => 0.6,
        Moment::Break => 0.5,
        Moment::Crash => 0.7,
        _ => 0.0,
    },
};

const SITKA: &[&str] = &["SitkaVF.ttf", "georgia.ttf"];
const CONSOLAS: Face = windows(&["consola.ttf"], &[], 1.07, Own::Mono(400.0));
const CONSOLAS_BOLD: Face = windows(&["consolab.ttf"], &[], 1.07, Own::Mono(700.0));

#[rustfmt::skip]
const ROLES: [Color32; crate::ui::theme::ROLES] = palette(&[
    (BG, rgb(0xF4F1E9)), (RAISED, rgb(0xFBF9F4)), (HOVER, rgb(0xE7E3D8)), (LINE, rgb(0xD9D4C7)), (LINE_STRONG, rgb(0xA8A294)), (TEXT, rgb(0x15171A)), (DIM, rgb(0x55585D)), (FAINT, rgb(0x72757A)), (LOUD, rgb(0x000000)),
    (A0, rgb(0x15171A)), (A1, rgb(0x15171A)), (PRESS, rgb(0x15171A)), (ON_PRESS, rgb(0xFBF9F4)), (LINK, rgb(0x1D4B9E)), (WARN, rgb(0x754B00)), (ON_WARN, rgb(0xFBF9F4)), (ERROR, rgb(0xA8201A)), (ON_ERROR, rgb(0xFFFFFF)), (HERE, rgb(0x15171A)), (ON_HERE, rgb(0xF4F1E9)),
    (EDIT, rgb(0xB3261A)), (MOVED, rgb(0x15171A)), (STOP, rgb(0xB3261A)), (NEXT, rgb(0x15171A)), (YOURS, rgb(0xB3261A)), (CLOSE, rgb(0xB3261A)), (LIMIT, rgb(0xE0DCD2)),
    (SELECT, rgb(0xCBD8EE)), (DIFF, rgb(0xF3D3CB)), (HIT, rgb(0xF7E6A8)), (FOUND, rgb(0xF0D672)), (MARK, rgb(0xDCE5EC)), (NEAR, rgb(0xECE8DC)), (NEXT_ROW, rgb(0xE0DCD2)),
    (FLOW, rgb(0xB3261A)), (REGISTER, rgb(0x3D4045)), (NUMBER, rgb(0x1D4B9E)), (NAME, rgb(0x1D4B9E)), (QUOTE, rgb(0x754B00)), (COMMENT, rgb(0x5A5D62)), (SIGN, rgb(0x72757A)), (LEAD, rgb(0xB5B0A4)),
    (ZERO, rgb(0x797C80)), (CONTROL, rgb(0x5A5D62)), (ASCII, rgb(0x15171A)), (HIGH, rgb(0x1D4B9E)), (FF, rgb(0xB3261A)), (PLAIN, rgb(0x15171A)), (LOW, rgb(0x1D4B9E)), (MID, rgb(0x15171A)), (TOP, rgb(0xB3261A)),
    (MAP_ZERO, rgb(0xE7E3D8)), (MAP_LOW, rgb(0xB9B4A6)), (MAP_TEXT, rgb(0x3D4045)), (MAP_HIGH, rgb(0x6E8FC4)), (MEM_EXEC, rgb(0x8FA6CB)), (MEM_WRITE, rgb(0xD3C2A3)), (MEM_BOTH, rgb(0xCF7D74)), (MEM_READ, rgb(0xDDD8CB)),
    (SCRIM, wash(0xF4F1E9, 0.70)), (SHADOW, Color32::TRANSPARENT), (BLOOM, Color32::TRANSPARENT),
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swings_the_same_at_any_frame_rate() {
        let after = |frames: usize| {
            let mut s = Swinging::rest(0.0);
            (0..frames).for_each(|_| s.step(100.0, STIFF, 0.2 / frames as f32));
            s
        };
        let (few, many) = (after(6), after(48));
        assert!((few.at - many.at).abs() < 0.1 && few.at > 100.0, "{} {}", few.at, many.at);
        let mut s = few;
        (0..120).for_each(|_| s.step(100.0, STIFF, 1.0 / 60.0));
        assert!(s == Swinging::rest(100.0), "it comes to rest");
    }
}
