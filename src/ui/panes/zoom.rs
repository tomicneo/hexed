//! Zooming one pane, with text laid out at its real size.
//!
//! egui paints text for the pixels per point it is told. A zoomed pane gets a layer of its own, scaled, and
//! while it draws egui is told the pixels one of *its* points has. Glyphs then come out at the size they are
//! shown at, so scaling the layer only moves them, and everything egui does with layers (hits, drags, text
//! fields, scroll areas, clipping) goes on working. Views notice nothing: they have less or more room.
use eframe::egui::{
    AreaState, Context, Id, LayerId, Painter, Pos2, Rect, Shape, Ui, UiBuilder, Vec2,
    accesskit::Affine,
    containers::menu::MenuState,
    emath::{GuiRounding, TSTransform},
    layers::ShapeIdx,
    vec2,
};
use super::super::themes::corners;
use std::{collections::HashSet, ops::RangeInclusive, sync::Arc};

/// What one pane can be zoomed to.
pub const RANGE: RangeInclusive<f32> = 0.6..=3.0;
/// What everything together can be zoomed to.
pub const INTERFACE: RangeInclusive<f32> = 0.7..=2.0;

/// The nearest size that is used: whole percents, so that the glyphs of one size serve again and again,
/// and exactly 100 % when it is close to that.
pub fn snap(zoom: f32) -> f32 {
    let z = if zoom.is_finite() { zoom.clamp(*RANGE.start(), *RANGE.end()) } else { 1.0 };
    if (z - 1.0).abs() < 0.03 { 1.0 } else { (z * 100.0).round() / 100.0 }
}

/// Multiplying by this about `origin` keeps the pane's pixels on those of the screen.
fn about(origin: Pos2, zoom: f32, ppp: f32) -> TSTransform {
    TSTransform::new((origin.to_vec2() * (1.0 - zoom)).round_to_pixels(ppp), zoom)
}

/// Pixels per point of the window, also while a zoomed pane draws.
fn window_ppp(ctx: &Context) -> f32 {
    ctx.zoom_factor() * ctx.native_pixels_per_point().unwrap_or(1.0)
}

/// Let `add` draw into `rect` of the window at `zoom`. It is given the rectangle as it has to see it.
/// `shift` scrolls whatever is under the pointer by that many of the pane's points, as the wheel would.
pub fn show<R>(ui: &Ui, id: Id, rect: Rect, zoom: f32, shift: Vec2, add: impl FnOnce(&mut Ui, Rect) -> R) -> R {
    let ctx = ui.ctx().clone();
    let clip = rect.intersect(ui.clip_rect());
    if zoom == 1.0 {
        ctx.input_mut(|i| i.smooth_scroll_delta += shift);
        let mut u = Ui::new(ctx.clone(), id, UiBuilder::new().layer_id(ui.layer_id()).max_rect(rect));
        u.set_clip_rect(clip);
        u.set_opacity(ui.opacity());
        return add(&mut u, rect);
    }
    let layer = LayerId::new(ui.layer_id().order, id.with("zoomed"));
    let ppp = window_ppp(&ctx);
    let to_window = about(rect.min, zoom, ppp);
    let local = to_window.inverse() * rect;
    ctx.set_transform_layer(layer, to_window);
    // Without a known area the layer would not get the wheel.
    let area = AreaState { pivot_pos: Some(local.min), size: Some(local.size()), ..Default::default() };
    ctx.memory_mut(|m| m.areas_mut().set_state(layer, area));
    ctx.set_sublayer(ui.layer_id(), layer);
    // Clips come back from the layer with small errors.
    corners::zoomed(&ctx, clip.expand(0.1), zoom);

    let before = painted(&ctx);
    // The wheel moves things as far as it does in any other pane.
    let wheel = ctx.input_mut(|i| {
        i.pixels_per_point = ppp * zoom;
        let wheel = i.smooth_scroll_delta;
        i.smooth_scroll_delta = wheel / zoom + shift;
        wheel
    });
    let mut u = Ui::new(ctx.clone(), id, UiBuilder::new().layer_id(layer).max_rect(local));
    u.set_clip_rect(to_window.inverse() * clip);
    u.set_opacity(ui.opacity());
    // Assistive tech and tests are told places as well.
    tell_place(&ctx, id, to_window);
    let out = add(&mut u, local);
    ctx.input_mut(|i| {
        i.pixels_per_point = ppp;
        // What the pane took is gone for everyone.
        let left = i.smooth_scroll_delta;
        i.smooth_scroll_delta = vec2(if left.x == 0.0 { 0.0 } else { wheel.x }, if left.y == 0.0 { 0.0 } else { wheel.y });
    });
    let popups: Vec<_> = painted(&ctx).difference(&before).filter(|l| **l != layer).map(|l| (l.id, place_popup(&ctx, *l, zoom, ppp))).collect();
    for (popup, at) in &popups {
        // To assistive tech it is a part of what opened it: the pane, or for a submenu its menu.
        let menu = popups.iter().find(|(m, _)| MenuState::from_id(&ctx, *m, |s| s.open_item) == Some(*popup));
        tell_place(&ctx, *popup, menu.map_or(to_window, |m| m.1).inverse() * *at);
    }
    settle(&ctx, layer, ppp);
    out
}

/// Draw something at the size of the window, though the pane is zoomed. For menus, which would not fit
/// on the screen at 300 %. Without it they are as large as the pane they belong to. A menu with another
/// one inside needs it: egui looks for the pointer over a submenu's row without regard to a layer's scale.
pub fn steady<R>(ctx: &Context, add: impl FnOnce() -> R) -> R {
    let was = ctx.input_mut(|i| i.pixels_per_point);
    let ppp = window_ppp(ctx);
    ctx.input_mut(|i| i.pixels_per_point = ppp);
    let out = add();
    ctx.input_mut(|i| i.pixels_per_point = was);
    out
}

/// Layers with something on them.
fn painted(ctx: &Context) -> HashSet<LayerId> {
    let layers = ctx.memory(|m| m.areas().visible_layer_ids());
    ctx.graphics(|g| layers.into_iter().filter(|l| g.get(*l).is_some_and(|p| !p.is_empty())).collect())
}

/// Tooltips and menus have layers of their own, which know nothing of the zoom. Grow them from the corner
/// they hang on, and keep them in the window.
fn place_popup(ctx: &Context, layer: LayerId, zoom: f32, ppp: f32) -> TSTransform {
    let laid_out = ctx.graphics(|g| g.get(layer).and_then(|p| p.all_entries().find_map(|s| text_scale(&s.shape))));
    if laid_out.is_none_or(|p| p == ppp) {
        ctx.set_transform_layer(layer, TSTransform::IDENTITY);
        return TSTransform::IDENTITY;
    }
    let Some(area) = AreaState::load(ctx, layer.id) else { return TSTransform::IDENTITY };
    let mut to_window = about(area.pivot_pos.unwrap_or(area.left_top_pos()), zoom, ppp);
    let (r, room) = (to_window * area.rect(), ctx.content_rect());
    let inside = |min: f32, max: f32, from: f32, to: f32| (to - max).min(0.0).max(from - min);
    let back = vec2(inside(r.left(), r.right(), room.left(), room.right()), inside(r.top(), r.bottom(), room.top(), room.bottom()));
    to_window.translation = (to_window.translation + back).round_to_pixels(ppp);
    ctx.set_transform_layer(layer, to_window);
    settle(ctx, layer, ppp);
    to_window
}

/// Tell assistive tech where the contents of a [`Ui`] are, as seen from what it belongs to.
fn tell_place(ctx: &Context, id: Id, t: TSTransform) {
    let (scale, d) = (t.scaling as f64, t.translation);
    ctx.accesskit_node_builder(id, |n| n.set_transform(Affine::new([scale, 0.0, 0.0, scale, d.x as f64, d.y as f64])));
}

fn text_scale(s: &Shape) -> Option<f32> {
    match s {
        Shape::Text(t) => Some(t.galley.pixels_per_point),
        Shape::Vec(v) => v.iter().find_map(text_scale),
        _ => None,
    }
}

/// Tell the layer's text which scale it ends up at, or egui warns about every piece of it.
/// egui copies text to scale it anyway, so this costs nothing extra.
fn settle(ctx: &Context, layer: LayerId, ppp: f32) {
    fn fix(s: &mut Shape, ppp: f32) {
        match s {
            Shape::Text(t) if t.galley.pixels_per_point != ppp => Arc::make_mut(&mut t.galley).pixels_per_point = ppp,
            Shape::Vec(v) => v.iter_mut().for_each(|s| fix(s, ppp)),
            _ => {}
        }
    }
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for i in 0..list.next_idx().0 {
            list.mutate_shape(ShapeIdx(i), |s| fix(&mut s.shape, ppp));
        }
    });
}

/// A painter over everything in the window, for what belongs to no pane.
pub(super) fn above(ctx: &Context, id: Id) -> Painter {
    ctx.layer_painter(LayerId::new(eframe::egui::Order::Foreground, id))
}
