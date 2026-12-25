//! The form of every box. Radii stand all over the code, and egui draws boxes of its own, so they are
//! brought into form where all of them come by: in the finished shapes of a frame.
use super::super::theme;
use eframe::egui::{Color32, Context, CornerRadius, FullOutput, Plugin, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, epaint::RectShape, vec2};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Corners {
    /// As they are, but no rounder than this.
    Round(u8),
    Square,
    Capsule,
    /// The upper left and the lower right one are cut off.
    Cut,
}

impl Corners {
    /// The user's choice; `Round` without a limit is what stands in the code.
    pub const ALL: [(&'static str, Corners); 4] = [("round", Corners::Round(u8::MAX)), ("square", Corners::Square), ("capsule", Corners::Capsule), ("cut", Corners::Cut)];

    pub fn radius(self, r: f32, size: Vec2) -> f32 {
        // A box as wide as high whose radius is half its side is a dot.
        let dot = (size.x - size.y).abs() < 0.5 && r >= size.y / 2.0 - 0.5;
        match self {
            _ if r < 1.0 || dot => r,
            Corners::Round(max) => r.min(max as f32),
            Corners::Square => 0.0,
            Corners::Capsule if size.y <= 34.0 => size.y / 2.0,
            Corners::Capsule => 18.0,
            Corners::Cut => cut(r),
        }
    }

    /// `zoom` is that of the pane the box is in. It has grown with it already.
    fn shape(self, s: RectShape, zoom: f32) -> Shape {
        let c = s.corner_radius;
        let size = s.rect.size() / zoom;
        let real = |r: u8| r as f32 / zoom;
        let of = |r: u8| self.radius(real(r), size);
        let most = c.nw.max(c.ne).max(c.se).max(c.sw);
        if self != Corners::Cut || s.blur_width > 0.0 || of(most) == real(most) && real(most) < 1.0 || of(most) != cut(real(most)) {
            // Half circles must not come out of a corner that was square.
            let to = |r: u8| if r == 0 { 0 } else { (of(r) * zoom).round() as u8 };
            return RectShape { corner_radius: CornerRadius { nw: to(c.nw), ne: to(c.ne), se: to(c.se), sw: to(c.sw) }, ..s }.into();
        }
        let inset = match s.stroke_kind {
            StrokeKind::Inside => s.stroke.width / 2.0,
            StrokeKind::Middle => 0.0,
            StrokeKind::Outside => -s.stroke.width / 2.0,
        };
        let points = outline(s.rect.shrink(inset), [c.nw, c.ne, c.se, c.sw].map(|r| if r == 0 { 0.0 } else { cut(real(r)) * zoom }));
        if s.fill == Color32::TRANSPARENT && s.stroke.width == 0.0 { Shape::Noop } else { Shape::convex_polygon(points, s.fill, Stroke::from(s.stroke)) }
    }
}

fn cut(r: f32) -> f32 {
    if r <= 5.0 { 3.0 } else if r <= 9.0 { 6.0 } else { 12.0 }
}

/// Clockwise from the upper left, with the corners cut that `Cut` cuts.
pub fn outline(r: Rect, cuts: [f32; 4]) -> Vec<Pos2> {
    let most = r.width().min(r.height()) / 2.0;
    let (a, b) = (cuts[0].min(most), cuts[2].min(most));
    let mut out = if a > 0.0 { vec![r.left_top() + vec2(0.0, a), r.left_top() + vec2(a, 0.0)] } else { vec![r.left_top()] };
    out.push(r.right_top());
    out.extend(if b > 0.0 { vec![r.right_bottom() - vec2(0.0, b), r.right_bottom() - vec2(b, 0.0)] } else { vec![r.right_bottom()] });
    out.push(r.left_bottom());
    out
}

/// Boxes that were drawn in another theme than the running one, and come here in their form.
pub fn shaped(ctx: &Context, clip: Rect) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Rect>>(kept()).push(clip));
}
fn kept() -> eframe::egui::Id {
    eframe::egui::Id::unique("shapes-of-other-themes")
}

/// What is drawn in `clip` has been made larger by `zoom`.
pub fn zoomed(ctx: &Context, clip: Rect, zoom: f32) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<(Rect, f32)>>(grown()).push((clip, zoom)));
}
fn grown() -> eframe::egui::Id {
    eframe::egui::Id::unique("zoomed-shapes")
}

/// `shape` and all in it.
fn walk(shape: &mut Shape, form: Corners, zoom: f32) {
    match shape {
        Shape::Vec(all) => all.iter_mut().for_each(|s| walk(s, form, zoom)),
        Shape::Rect(r) if r.corner_radius != CornerRadius::ZERO => *shape = form.shape(r.clone(), zoom),
        _ => {}
    }
}

/// Brings shapes into the form of the running theme.
pub fn form(shapes: &mut [Shape]) {
    let form = theme::corners();
    if form != Corners::Round(u8::MAX) {
        shapes.iter_mut().for_each(|s| walk(s, form, 1.0));
    }
}

pub struct Cutter;

impl Plugin for Cutter {
    fn debug_name(&self) -> &'static str {
        "corners"
    }
    // Once for every window, since each has a pass of its own.
    fn output_hook(&mut self, ctx: &Context, out: &mut FullOutput) {
        let kept = ctx.data_mut(|d| d.remove_temp::<Vec<Rect>>(kept())).unwrap_or_default();
        let grown = ctx.data_mut(|d| d.remove_temp::<Vec<(Rect, f32)>>(grown())).unwrap_or_default();
        let form = theme::corners();
        if form == Corners::Round(u8::MAX) {
            return;
        }
        for s in &mut out.shapes {
            if !kept.iter().any(|k| k.contains_rect(s.clip_rect)) {
                let zoom = grown.iter().find(|g| g.0.contains_rect(s.clip_rect)).map_or(1.0, |g| g.1);
                walk(&mut s.shape, form, zoom);
            }
        }
    }
}
