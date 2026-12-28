//! Small painted controls shared by every panel.
use super::{
    anim, cut, stage,
    theme::*,
    themes::{Here, Plate, corners},
};
use crate::re::phrase::{self, Link, Word, plain};
use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, FontId, Galley, Id, Key, Layout, Mesh, ModalResponse, Painter, Pos2, Rangef, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui,
    Vec2, WidgetInfo, Role, pos2,
    style::ScrollAnimation,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use std::{ops::Range, sync::Arc};

pub use egui_phosphor::regular as ph;

/// A filled, antialiased rounded rectangle whose colour varies with position.
/// `radii` run clockwise from the top left.
pub fn gradient(rect: Rect, radii: [f32; 4], px: f32, color: impl Fn(Pos2) -> Color32) -> Shape {
    let mut mesh = Mesh::default();
    if !rect.is_positive() {
        return Shape::Noop;
    }
    let max = rect.width().min(rect.height()) / 2.0;
    let form = super::theme::corners();
    if form == corners::Corners::Cut && radii.iter().any(|r| *r >= 1.0) {
        // Few points, each with the colour of its place, between which the card mixes.
        let points = corners::outline(rect, radii.map(|r| form.radius(r, rect.size())));
        let mut mesh = Mesh::default();
        mesh.colored_vertex(rect.center(), color(rect.center()));
        points.iter().for_each(|p| mesh.colored_vertex(*p, color(*p)));
        let n = points.len() as u32;
        (0..n).for_each(|i| mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n));
        return Shape::mesh(mesh);
    }
    let radii = radii.map(|r| form.radius(r, rect.size()));
    let corners = [(rect.left_top(), 180.0), (rect.right_top(), 270.0), (rect.right_bottom(), 0.0), (rect.left_bottom(), 90.0f32)];
    let mut ring = vec![];
    for ((corner, from), r) in corners.into_iter().zip(radii) {
        let r = r.min(max);
        let c = pos2(
            if corner.x == rect.left() { corner.x + r } else { corner.x - r },
            if corner.y == rect.top() { corner.y + r } else { corner.y - r },
        );
        let steps = if r < 0.5 { 0 } else { (r as usize).clamp(3, 12) };
        for i in 0..=steps {
            let a = (from + if steps == 0 { 45.0 } else { 90.0 * i as f32 / steps as f32 }).to_radians();
            let n = vec2(a.cos(), a.sin());
            ring.push((c + n * r, n));
        }
    }
    mesh.colored_vertex(rect.center(), color(rect.center()));
    for &(p, n) in &ring {
        let c = color(p);
        mesh.colored_vertex(p - n * px * 0.5, c);
        mesh.colored_vertex(p + n * px * 0.5, Color32::TRANSPARENT);
    }
    let n = ring.len() as u32;
    for i in 0..n {
        let (a, b) = (1 + i * 2, 1 + (i + 1) % n * 2);
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(a + 1, b + 1, b);
    }
    Shape::mesh(mesh)
}

/// The accent gradient, violet on the left to pink on the right.
pub fn accent_rect(p: &Painter, rect: Rect, radius: f32, alpha: f32) {
    let px = 1.0 / p.pixels_per_point();
    p.add(gradient(rect, [radius; 4], px, |q| fade(accent((q.x - rect.left()) / rect.width()), alpha)));
}

/// An accent outline, drawn as a gradient with a hole filled by `inner`.
pub fn accent_outline(p: &Painter, rect: Rect, radius: f32, alpha: f32, inner: Color32) {
    accent_rect(p, rect, radius, alpha);
    p.rect_filled(rect.shrink(1.0), radius - 1.0, inner);
}

/// A soft bloom behind something important.
pub fn glow(p: &Painter, rect: Rect, color: Color32, blur: f32) {
    p.add(egui::epaint::RectShape::filled(rect, CornerRadius::same(6), color).with_blur_width(blur));
}

pub fn hline(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, LINE());
}

/// One line of text, cut with an ellipsis at `width`.
pub fn galley(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.replace(['\n', '\r', '\t'], " "), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// Scroll until `r` can be seen, or stay if it can, wherever a scroll that is still under way was going.
/// For egui a distance begins where that will be in the next frame, so this names the edge to align to.
pub fn bring(ui: &Ui, r: Rect, slide: ScrollAnimation) {
    let clip = ui.clip_rect();
    let edge = |r: Rangef, c: Rangef| match r {
        r if r.min < c.min => r.min,
        r if r.max > c.max => r.min.min(r.max - c.span()),
        _ => c.min,
    };
    let at = pos2(edge(r.x_range(), clip.x_range()), edge(r.y_range(), clip.y_range())) + ui.spacing().item_spacing;
    ui.scroll_to_rect_animation(Rect::from_min_size(at, Vec2::ZERO), Some(Align::TOP), slide);
}

/// Paint one vertically centred line and return where it ended.
pub fn text_at(ui: &Ui, pos: Pos2, text: &str, font: FontId, color: Color32, width: f32) -> f32 {
    let g = galley(ui, text, font, color, width);
    let w = g.size().x;
    ui.painter().galley(pos2(pos.x, pos.y - g.size().y / 2.0), g, color);
    pos.x + w
}

/// One line of words from `left`, cut at `width`. Returns the link that was clicked, for `look::follow`.
pub fn phrase<'a>(ui: &Ui, id: Id, left: Pos2, words: &'a [Word], size: f32, width: f32) -> Option<&'a Link> {
    let line = Rect::from_min_size(left - vec2(0.0, size / 2.0), vec2(width.max(0.0), size));
    // As a whole, so that the words behind the cut come past as well.
    let moved = cut::passing(ui, line, plain(words), || phrase_width(ui, words, size));
    let clip = if moved.is_some() { ui.clip_rect().intersect(Rect::from_x_y_ranges(line.x_range(), ui.clip_rect().y_range())) } else { ui.clip_rect() };
    let mut x = left.x - moved.unwrap_or(0.0);
    let mut hit = None;
    for (i, w) in words.iter().enumerate() {
        let room = if moved.is_some() { f32::INFINITY } else { left.x + width - x };
        if room < size {
            break;
        }
        let (font, color) = ink(w.tone, size);
        let g = galley(ui, if moved.is_some() { w.whole() } else { &w.text }, font, color, room);
        let whole = Rect::from_min_size(pos2(x, left.y - g.size().y / 2.0), g.size());
        ui.painter().with_clip_rect(clip).galley(whole.min, g, color);
        let r = whole.intersect(clip);
        x = whole.right();
        if !r.is_positive() {
            continue;
        }
        if let Some(l) = &w.link {
            let resp = ui.interact(r, id.with(i), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &w.text));
            if resp.hovered() || resp.has_focus() {
                ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, color));
            }
            if resp.clicked() {
                hit = Some(l);
            }
        }
    }
    hit
}

/// The letters and the colour of a word.
pub fn ink(tone: phrase::Tone, size: f32) -> (FontId, Color32) {
    use phrase::Tone::*;
    let color = match tone {
        Plain | Text => mix(DIM(), TEXT(), 0.6),
        Quiet => DIM(),
        Name => LINK(),
        Number => NUMBER(),
        Bad => ERROR(),
    };
    (if matches!(tone, Name | Number | Text) { mono(size) } else { aside(size) }, color)
}

/// How wide `phrase` draws all of these words if nothing is in the way.
pub fn phrase_width(ui: &Ui, words: &[Word], size: f32) -> f32 {
    words.iter().map(|w| galley(ui, w.whole(), ink(w.tone, size).0, Color32::PLACEHOLDER, f32::INFINITY).size().x).sum()
}

/// All of the words, broken into lines where they reach `width`. Takes the room it needs, and returns the link that
/// was clicked.
pub fn phrases<'a>(ui: &mut Ui, id: Id, words: &'a [Word], size: f32, width: f32) -> Option<&'a Link> {
    let g = cut::lines(ui, cut::job(words, size), width);
    let (rect, _) = ui.allocate_exact_size(vec2(g.size().x, g.size().y + 4.0), Sense::hover());
    let from = rect.min + vec2(0.0, 2.0);
    let mut hit = None;
    let mut at = 0;
    for (i, w) in words.iter().enumerate() {
        let span = at..at + w.whole().chars().count();
        at = span.end;
        let Some(l) = &w.link else { continue };
        // One piece in every line that it is on.
        let mut nth = 0;
        for (n, row) in g.rows.iter().enumerate() {
            let own = row.glyphs.iter().enumerate().filter(|(k, _)| span.contains(&(nth + k))).map(|(_, g)| g.pos.x..g.pos.x + g.advance_width).reduce(|a, b| a.start..b.end);
            nth += row.glyphs.len();
            let Some(x) = own else { continue };
            let r = Rect::from_min_max(from + row.pos.to_vec2() + vec2(x.start, 0.0), from + row.pos.to_vec2() + vec2(x.end, row.size.y));
            let resp = ui.interact(r, id.with((i, n)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, w.whole()));
            if resp.hovered() || resp.has_focus() {
                ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, ink(w.tone, size).1));
            }
            if resp.clicked() {
                hit = Some(l);
            }
        }
    }
    ui.painter().galley(from, g, TEXT());
    hit
}

/// A text of a card, which has the room for all of it, in as many lines as that takes.
pub fn passage(ui: &mut Ui, text: &str, font: FontId, color: Color32, width: f32) {
    let g = cut::lines(ui, LayoutJob::simple_singleline(text.replace(['\n', '\r', '\t'], " "), font, color), width);
    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, color);
}

/// What a theme does with a dialog or the palette while it opens, and over it.
pub fn sheet<T>(ctx: &Context, r: &ModalResponse<T>, t: f32) {
    let (layer, rect) = (r.response.layer_id, r.response.rect);
    anim::grow(ctx, layer, rect, t);
    world().sheet(&ctx.layer_painter(layer), rect, t);
}

/// Right-aligned variant; returns the left edge.
pub fn text_right(ui: &Ui, pos: Pos2, text: &str, font: FontId, color: Color32) -> f32 {
    ui.painter().text(pos, Align2::RIGHT_CENTER, text, font, color).left()
}

/// Around what the Tab key has reached: unlike under the pointer, nothing else shows where that is.
pub fn focus_ring(ui: &Ui, rect: Rect, radius: f32, resp: &Response) {
    if resp.has_focus() {
        world().focus(ui.painter(), rect, radius > 8.0);
    }
}

pub fn icon_button(ui: &mut Ui, icon: &str, name: &str, size: f32) -> Response {
    icon_toggle(ui, icon, name, size, false)
}

/// The same for something that is on or off.
pub fn icon_toggle(ui: &mut Ui, icon: &str, name: &str, size: f32, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let t = anim::hover(ui.ctx(), resp.id, resp.hovered());
    let color = world().plate(ui.painter(), Plate::Icon, rect, t, resp.is_pointer_button_down_on());
    let color = mix(color, LINK(), anim::toggle(ui.ctx(), resp.id.with("on"), on, 0.15));
    let press = if resp.is_pointer_button_down_on() { 0.92 } else { 1.0 };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, super::theme::icon(size * 0.58 * press), color);
    focus_ring(ui, rect, 7.0, &resp);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    resp.on_hover_text(name)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Primary,
    Quiet,
}

pub fn button(ui: &mut Ui, label: &str, tone: Tone) -> Response {
    let enabled = ui.is_enabled();
    let g = ui.painter().layout_no_wrap(label.into(), medium(12.5), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(26.0, 13.0), Sense::click());
    let t = anim::hover(ui.ctx(), resp.id, resp.hovered());
    let p = ui.painter();
    let kind = if tone == Tone::Primary { Plate::Primary { enabled } } else { Plate::Quiet };
    let color = world().plate(p, kind, rect, t, resp.is_pointer_button_down_on());
    p.galley(rect.center() - g.size() / 2.0, g, color);
    focus_ring(ui, rect.expand(3.0), 10.0, &resp);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    resp
}

/// A compact toggle or status chip.
pub fn chip(ui: &mut Ui, label: &str, on: bool, tip: &str) -> Response {
    chip_within(ui, label, on, tip, f32::INFINITY)
}

/// The same, with its label cut at `width`.
pub fn chip_within(ui: &mut Ui, label: &str, on: bool, tip: &str, width: f32) -> Response {
    let g = galley(ui, label, ui_font_small(), DIM(), width);
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(14.0, 7.0), Sense::click());
    let h = anim::hover(ui.ctx(), resp.id, resp.hovered());
    let o = anim::toggle(ui.ctx(), resp.id.with("on"), on, 0.15);
    let p = ui.painter();
    let color = world().plate(p, Plate::Chip { on: o }, rect, h, resp.is_pointer_button_down_on());
    p.galley_with_override_text_color(rect.center() - g.size() / 2.0, g, color);
    focus_ring(ui, rect, 6.0, &resp);
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

fn ui_font_small() -> FontId {
    medium(11.0)
}

/// Equal segments with a pill that slides to the active one.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, id: impl std::hash::Hash, items: &[(T, &str)], value: &mut T) -> bool {
    let id = ui.scope_id().with(("seg", egui::util::hash(id)));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
    let w = rect.width() / items.len() as f32;
    let seg = |i: f32| Rect::from_min_size(rect.min + vec2(w * i, 0.0), vec2(w, rect.height()));
    let active = items.iter().position(|i| i.0 == *value).unwrap_or(0);
    let x = anim::glide(ui.ctx(), id, w * active as f32, 26.0);
    world().here(ui.painter(), Here::Segment, Rect::from_min_size(rect.min + vec2(x, 0.0), vec2(w, rect.height())), 1.0);
    let mut changed = false;
    for (i, (v, label)) in items.iter().enumerate() {
        let resp = ui.interact(seg(i as f32), id.with(i), Sense::click());
        let h = anim::hover(ui.ctx(), resp.id, resp.hovered());
        let on = anim::toggle(ui.ctx(), resp.id.with("on"), i == active, 0.15);
        ui.painter().text(seg(i as f32).center(), Align2::CENTER_CENTER, label, medium(11.5), mix(mix(DIM(), TEXT(), h), TEXT(), on));
        focus_ring(ui, seg(i as f32).shrink(3.0), 5.0, &resp);
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, i == active, *label));
        if resp.clicked() && i != active {
            *value = *v;
            changed = true;
        }
    }
    changed
}

/// Single-line input with an accent outline while focused.
pub fn field(ui: &mut Ui, id: Id, text: &mut String, hint: &str, icon: &str, monospace: bool, error: bool) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let focus = anim::toggle(ui.ctx(), id.with("focus"), ui.memory(|m| m.has_focus(id)), 0.15);
    let p = ui.painter();
    world().plate(p, Plate::Field { focus, error, ground: ui.visuals().panel_fill }, rect, 0.0, false);
    let mut x = rect.left() + 10.0;
    if !icon.is_empty() {
        p.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, icon, super::theme::icon(15.0), mix(FAINT(), LINK(), focus));
        x += 23.0;
    }
    let inner = Rect::from_min_max(pos2(x, rect.top()), pos2(rect.right() - 8.0, rect.bottom()));
    let font = if monospace { mono(12.5) } else { super::theme::ui(13.0) };
    let hint = egui::RichText::new(hint).color(FAINT()).font(font.clone());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    child.add(
        TextEdit::singleline(text)
            .id(id)
            .font(font)
            .text_color(TEXT())
            .hint_text(hint)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    )
}

/// Pressing Enter in a field drops focus; this is how that is detected.
/// Whether somebody wants to go where a row leads. The middle button counts as well: whoever carries it out opens the
/// place in a tab then.
pub fn goes(r: &Response) -> bool {
    r.clicked() || r.middle_clicked()
}

pub fn submitted(ui: &Ui, r: &Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// Full-width interactive list row with hover and selection washes.
pub fn row(ui: &mut Ui, height: f32, selected: bool) -> (Rect, Response) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if ui.is_rect_visible(rect) {
        let h = if resp.hovered() { 1.0 } else { 0.0 };
        if selected {
            world().here(ui.painter(), Here::Row, rect, 1.0);
        } else if h > 0.0 {
            ui.painter().rect_filled(rect, 6.0, HOVER());
        }
        focus_ring(ui, rect, 6.0, &resp);
    }
    (rect, resp)
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(title).font(medium(11.5)).color(FAINT()));
    });
}

/// Centred explanation for a panel with nothing to show.
pub fn empty(ui: &mut Ui, icon: &str, title: &str, body: &str) {
    stage::room(ui, ui.available_rect_before_wrap(), stage::Room::Empty);
    ui.add_space((ui.available_height() * 0.28).min(120.0));
    ui.vertical_centered(|ui| {
        let mut text = ui.label(egui::RichText::new(icon).font(super::theme::icon(30.0)).color(LINE_STRONG())).rect;
        ui.add_space(4.0);
        text |= ui.label(egui::RichText::new(title).font(medium(13.0)).color(DIM())).rect;
        if !body.is_empty() {
            ui.set_max_width(220.0);
            text |= ui.label(egui::RichText::new(body).font(super::theme::ui(12.0)).color(FAINT())).rect;
        }
        stage::quiet(ui, text);
    });
}

/// A thin bar: determinate when `progress` is known, a sliding glint otherwise.
pub fn progress(ui: &Ui, rect: Rect, progress: Option<f32>) {
    let p = ui.painter_at(rect);
    let bar = match progress {
        Some(t) => {
            let w = anim::glide(ui.ctx(), ui.scope_id().with(("progress", rect.top() as i32)), rect.width() * t, 14.0);
            Rect::from_min_size(rect.min, vec2(w, rect.height()))
        }
        None => {
            let t = (ui.input(|i| i.time) * 0.9).fract() as f32;
            let w = rect.width() * 0.35;
            Rect::from_min_size(rect.min + vec2((rect.width() + w) * t - w, 0.0), vec2(w, rect.height()))
        }
    };
    accent_rect(&p, bar, rect.height() / 2.0, 1.0);
    ui.ctx().request_repaint();
}

/// Smooth on/off switch with a label, filling the row.
pub fn switch(ui: &mut Ui, label: &str, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = anim::toggle(ui.ctx(), resp.id, *on, 0.16);
    let h = anim::hover(ui.ctx(), resp.id, resp.hovered());
    text_at(ui, rect.left_center(), label, super::theme::ui(13.0), mix(DIM(), TEXT(), h.max(t)), rect.width() - 50.0);
    let track = Rect::from_min_size(pos2(rect.right() - 34.0, rect.center().y - 9.0), vec2(34.0, 18.0));
    world().plate(ui.painter(), Plate::Switch { on: t }, track, h, false);
    focus_ring(ui, track.expand(3.0), 12.0, &resp);
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
    resp.clicked()
}

pub fn menu_item(ui: &mut Ui, icon: &str, label: &str, keys: &str) -> bool {
    let clicked = menu_row(ui, icon, label, keys).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A menu row that opens a nested menu.
pub fn submenu(ui: &mut Ui, icon: &str, label: &str, add: impl FnOnce(&mut Ui)) {
    let resp = menu_row(ui, icon, label, "");
    ui.painter().text(resp.rect.right_center() - vec2(9.0, 0.0), Align2::RIGHT_CENTER, ph::CARET_RIGHT, super::theme::icon(11.0), FAINT());
    egui::containers::menu::SubMenu::default().show(ui, &resp, add);
}

fn menu_row(ui: &mut Ui, icon: &str, label: &str, keys: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(230.0), 27.0), Sense::click());
    let on = ui.is_enabled();
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, LINE());
    }
    let y = rect.center().y;
    let c = if !on { FAINT() } else if resp.hovered() { TEXT() } else { mix(DIM(), TEXT(), 0.6) };
    ui.painter().text(pos2(rect.left() + 9.0, y), Align2::LEFT_CENTER, icon, super::theme::icon(14.0), if resp.hovered() { LINK() } else { FAINT() });
    let end = if keys.is_empty() { rect.right() } else { text_right(ui, pos2(rect.right() - 9.0, y), keys, super::theme::ui(11.0), FAINT()) - 4.0 };
    text_at(ui, pos2(rect.left() + 32.0, y), label, super::theme::ui(12.5), c, end - rect.left() - 40.0);
    focus_ring(ui, rect, 6.0, &resp);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, label));
    resp
}

/// `1234567` to `1,234,567`.
pub fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", commas(n), if n == 1 { one } else { many })
}

pub fn size(n: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < 4 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} B") } else { format!("{v:.1} {}", units[u]) }
}

pub fn overlaps(a: &Range<u64>, b: &Range<u64>) -> bool {
    a.start < b.end && b.start < a.end
}
