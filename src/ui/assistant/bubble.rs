//! The question whether the assistant may do something. It springs up where the conversation is, or in the
//! corner if that is not to be seen, and never takes the keyboard.
use super::{Line, Verdict, answer};
use crate::{
    ai::{
        permit::{Area, Lasts},
        tools::Tool,
    },
    ui::{
        anim,
        app::App,
        commands::{Cmd, keys_for},
        panes::View,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{
    self, Align, Align2, Area as Floating, Context, Frame, Id, Key, Label, LayerId, Layout, Order, Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, Ui, UserAttentionType, Vec2, ViewportCommand,
    emath::TSTransform, pos2, vec2,
};

/// Nobody can have read it before that, so a click was meant for something else.
const GUARD: f64 = 0.4;
const WIDTH: f32 = 380.0;

#[derive(Clone)]
struct Shown {
    tool: &'static Tool,
    title: String,
    lines: Vec<Line>,
    why: String,
    behind: usize,
    item: usize,
}

#[derive(Default)]
pub struct Bubble {
    shown: Option<Shown>,
    /// When this question came up.
    since: f64,
    /// No button was held down since then that belongs to something before.
    free: bool,
    /// The other ways to answer.
    more: bool,
    instead: String,
    /// It was agreed to, for the way it leaves.
    agreed: bool,
    height: f32,
    /// Who had the keyboard before a click in here, and gets it back.
    had: Option<Id>,
}

pub fn instead_id() -> Id {
    Id::unique("assistant-instead")
}

impl Bubble {
    /// Whether an answer can be meant for this question.
    pub fn ready(&self, ctx: &Context) -> bool {
        self.shown.is_some() && self.free && ctx.input(|i| i.time) - self.since >= GUARD
    }
    /// How much room it wants above the place to write, which is less while it comes and goes.
    pub fn room(&self, ctx: &Context) -> f32 {
        (self.height + 14.0) * ctx.data(|d| d.get_temp::<f32>(Id::unique("bubble-open"))).unwrap_or_default()
    }
}

pub fn sign(a: Area) -> &'static str {
    match a {
        Area::Look => ph::EYE,
        Area::Show => ph::CURSOR_CLICK,
        Area::Note => ph::NOTE_PENCIL,
        Area::Points => ph::RECORD,
        Area::Run => ph::PLAY,
        Area::Change => ph::CPU,
        Area::Edit => ph::PENCIL_SIMPLE_LINE,
        Area::Start => ph::POWER,
        Area::Open => ph::FOLDER_OPEN,
    }
}

/// Past its goal and back.
fn spring(t: f32) -> f32 {
    let x = t - 1.0;
    1.0 + 2.4 * x * x * x + 1.4 * x * x
}

/// Draw the question over everything in the window that is in use.
pub fn show(app: &mut App, ctx: &Context, bottom: f32) {
    let now = ctx.input(|i| i.time);
    let asked = app.assistant.question().map(|q| Shown { tool: q.tool, title: q.deed.title.clone(), lines: q.deed.lines.clone(), why: q.why.clone(), behind: q.behind, item: q.item });
    let b = &mut app.assistant.ask;
    let open = asked.is_some();
    if let Some(q) = asked {
        let same = b.shown.as_ref().is_some_and(|s| s.item == q.item && s.title == q.title && s.lines == q.lines);
        if !same {
            (b.since, b.free, b.agreed) = (now, false, false);
            if b.shown.as_ref().is_none_or(|s| s.item != q.item) {
                b.more = false;
                b.instead.clear();
                anim::toggle(ctx, Id::unique("bubble"), false, 0.0);
            }
            if !ctx.input(|i| i.focused) {
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
            }
        }
        b.shown = Some(q);
    }
    let t = anim::toggle(ctx, Id::unique("bubble"), open, if open { 0.32 } else { 0.16 });
    ctx.data_mut(|d| d.insert_temp(Id::unique("bubble-open"), t));
    let Some(q) = b.shown.clone() else { return };
    if !open && t <= 0.0 {
        b.shown = None;
        ctx.memory_mut(|m| m.surrender_focus(instead_id()));
        return;
    }
    b.free |= ctx.input(|i| !i.pointer.any_down() && !i.key_down(Key::Y) && !i.key_down(Key::N));
    let ready = open && b.free && now - b.since >= GUARD;
    if open && !ready {
        ctx.request_repaint();
    }

    // Over the place to write, or in the corner if that cannot be seen from here.
    let screen = ctx.content_rect();
    let pane = app.panes.rect(View::Assistant.id()).filter(|(w, r)| *w == app.views.front && r.width() > 200.0);
    let (tip, width) = match (pane, app.assistant.pane.composer) {
        (Some((_, r)), Some(c)) => (pos2(r.left() + 34.0, c.top() - 4.0), (r.width() - 20.0).min(WIDTH + 80.0)),
        _ => (pos2(screen.right() - 40.0, bottom - 14.0), WIDTH.min(screen.width() - 30.0)),
    };
    let left = if pane.is_some() { tip.x - 24.0 } else { tip.x + 24.0 - width };
    let b = &mut app.assistant.ask;
    let area = Floating::new(Id::unique("assistant-bubble")).order(Order::Foreground).fixed_pos(pos2(left, tip.y - 9.0)).pivot(Align2::LEFT_BOTTOM).interactable(open).fade_in(false).constrain(false);
    let mut said = None;
    let r = area.show(ctx, |ui| {
        ui.set_opacity(if open { (t * 2.0).min(1.0) } else { t });
        let tail = ui.painter().add(Shape::Noop);
        let line = Stroke::new(1.0, mix(LINE_STRONG(), HERE(), 0.55));
        let shadow = egui::Shadow { offset: [0, 10], blur: 32, spread: 0, color: SHADOW() };
        let body = Frame::NONE.fill(RAISED()).stroke(line).corner_radius(14.0).shadow(shadow).inner_margin(14.0).show(ui, |ui| {
            ui.set_width(width - 28.0);
            ui.visuals_mut().panel_fill = RAISED();
            ui.spacing_mut().item_spacing.y = 0.0;
            said = question(ui, b, &q, ready, screen.height() * 0.35);
        });
        let r = body.response.rect;
        let x = tip.x.clamp(r.left() + 16.0, r.right() - 16.0);
        let y = r.bottom() - 0.5;
        // Drawn with an open top, so that it is one with the bubble.
        let points = vec![pos2(x - 8.0, y), pos2(x, y + 9.0), pos2(x + 8.0, y)];
        ui.painter().set(tail, Shape::Noop);
        ui.painter().add(Shape::convex_polygon(points.clone(), RAISED(), Stroke::NONE));
        ui.painter().add(Shape::line(points, line));
        ui.painter().hline(x - 7.0..=x + 7.0, y, Stroke::new(1.5, RAISED()));
        r
    });
    b.height = r.inner.height();
    let over = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| r.inner.contains(p));
    ctx.memory_mut(|m| match m.focused() {
        None if over => b.had.into_iter().for_each(|f| m.request_focus(f)),
        f if f != Some(instead_id()) => b.had = f,
        _ => {}
    });
    if t < 1.0 && !anim::reduced() {
        let size = if open { 0.55 + 0.45 * spring(t) } else if b.agreed { 1.0 - 0.45 * (1.0 - t) } else { 1.0 - 0.12 * (1.0 - t) };
        turn(ctx, r.response.layer_id, tip, size, if !open && !b.agreed { vec2(0.0, 14.0 * (1.0 - t)) } else { Vec2::ZERO });
    }
    if let Some(v) = said.filter(|_| ready) {
        b.agreed = matches!(v, Verdict::Yes { .. });
        answer(app, ctx, v);
    }
}

/// Let what was drawn into a layer grow out of a point.
fn turn(ctx: &Context, layer: LayerId, from: Pos2, size: f32, by: Vec2) {
    ctx.transform_layer_shapes(layer, TSTransform::new(from.to_vec2() * (1.0 - size) + by, size));
}

fn question(ui: &mut Ui, b: &mut Bubble, q: &Shown, ready: bool, most: f32) -> Option<Verdict> {
    let mut said = None;
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 12.0, fade(HERE(), 0.16));
        ui.painter().text(r.center(), Align2::CENTER_CENTER, sign(q.tool.area), icon(14.0), HERE());
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.add_space(3.0);
            ui.add(Label::new(RichText::new(format!("{}?", q.title)).font(medium(13.5)).color(TEXT())).wrap());
        });
    });
    if !q.lines.is_empty() {
        ui.add_space(8.0);
        ScrollArea::vertical().id_salt("bubble-lines").max_height(most.max(80.0)).show(ui, |ui| q.lines.iter().for_each(|l| line(ui, l)));
    }
    if !q.why.is_empty() {
        ui.add_space(8.0);
        // Its words, and marked as such: they are no promise.
        ui.add(Label::new(RichText::new(format!("It says: “{}”", q.why)).font(theme::aside(12.0)).color(DIM())).wrap());
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.multiply_opacity(0.45 + 0.55 * anim::toggle(ui.ctx(), Id::unique("bubble-ready"), ready, 0.12));
        if button(ui, "Allow", Tone::Primary).on_hover_text(format!("Once ({})", keys_for(Cmd::AllowOnce))).clicked() {
            said = Some(Verdict::Yes { lasts: Lasts::Once, whole: false });
        }
        if button(ui, "Deny", Tone::Quiet).on_hover_text(keys_for(Cmd::Deny)).clicked() {
            said = Some(Verdict::No(b.instead.clone()));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, if b.more { ph::CARET_UP } else { ph::CARET_DOWN }, if b.more { "Fewer answers" } else { "More answers" }, 26.0).clicked() {
                b.more = !b.more;
            }
            if q.behind > 0 {
                ui.label(RichText::new(format!("{} more waiting", q.behind)).font(theme::ui(11.5)).color(FAINT()));
            }
        });
    });
    let t = anim::toggle(ui.ctx(), Id::unique("bubble-more"), b.more, 0.18);
    if t > 0.0 {
        let whole = 4.0 * 28.0 + 32.0 + 22.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), whole * t), Sense::hover());
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(rect.min, vec2(rect.width(), whole))));
        u.set_clip_rect(rect.expand2(vec2(4.0, 0.0)).intersect(ui.clip_rect()));
        u.multiply_opacity(t);
        u.spacing_mut().item_spacing.y = 0.0;
        u.add_space(8.0);
        let one = q.tool.label;
        let all = q.tool.area.all();
        for (sign, text, lasts, whole) in [
            (ph::CHAT_CIRCLE, format!("Allow in this chat: {one}"), Lasts::Chat, false),
            (ph::CHATS_CIRCLE, format!("Allow in this chat: {all}"), Lasts::Chat, true),
            (ph::CHECK, format!("Always allow: {one}"), Lasts::Always, false),
            (ph::CHECKS, format!("Always allow: {all}"), Lasts::Always, true),
        ] {
            let (r, resp) = row(&mut u, 28.0, false);
            u.painter().text(r.left_center() + vec2(9.0, 0.0), Align2::LEFT_CENTER, sign, icon(14.0), if resp.hovered() { LINK() } else { FAINT() });
            text_at(&u, r.left_center() + vec2(32.0, 0.0), &text, theme::ui(12.5), if resp.hovered() { TEXT() } else { mix(DIM(), TEXT(), 0.6) }, r.width() - 40.0);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
            if resp.clicked() {
                said = Some(Verdict::Yes { lasts, whole });
            }
        }
        u.add_space(8.0);
        let r = field(&mut u, instead_id(), &mut b.instead, "No, and tell it what to do instead", ph::ARROW_BEND_DOWN_RIGHT, false, false);
        u.ctx().accesskit_node_builder(instead_id(), |n| n.set_label("What it should do instead"));
        if submitted(&u, &r) {
            said = Some(Verdict::No(b.instead.clone()));
        }
    }
    said
}

/// What goes is struck out, what comes stands after it.
pub fn line(ui: &mut Ui, l: &Line) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (r, _) = ui.allocate_exact_size(vec2(66.0, 19.0), Sense::hover());
        text_at(ui, r.left_center() + vec2(2.0, 0.0), l.label, theme::ui(11.5), FAINT(), 62.0);
        ui.vertical(|ui| {
            ui.add_space(2.0);
            if let Some(was) = l.was.as_ref().filter(|w| !w.is_empty()) {
                ui.add(Label::new(RichText::new(was).font(mono(12.0)).color(FAINT()).strikethrough()).wrap());
            }
            ui.add(Label::new(RichText::new(if l.text.is_empty() { "nothing" } else { &l.text }).font(mono(12.0)).color(TEXT())).wrap());
            ui.add_space(2.0);
        });
    });
}
