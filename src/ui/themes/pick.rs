//! Choosing a theme and changing it, in Preferences. Every card is drawn by the theme it stands for.
use super::{
    ALL, Caret, Here, Mark, Under, Wash,
    corners::{self, Corners},
    faces,
    skin::{self, NONE, Skin},
};
use crate::ui::{
    anim,
    dialogs::{setting, stepper},
    settings::Settings,
    stage,
    theme::{self, *},
    widgets::*,
};
use eframe::egui::{self, Align2, Id, Popup, Rangef, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, layers::ShapeIdx, pos2, vec2};
use std::time::Duration;

const HIGH: f32 = 110.0;
const GAP: f32 = 10.0;
/// The accents to choose from without typing.
const SWATCHES: [u32; 8] = [0x8B5CF6, 0xFF5CAA, 0xFF5A4F, 0xFFB454, 0x3DDC97, 0x57C7FF, 0x5B7CFF, 0xE8E8E8];

pub fn themes(ui: &mut Ui, s: &mut Settings) {
    faces::load_all(ui.ctx());
    let names = skin::names(&s.themes);
    let wide = (ui.available_width() - GAP) / 2.0;
    let rows = names.len().div_ceil(2) as f32;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), rows * (HIGH + GAP)), Sense::hover());
    for (i, (key, _)) in names.iter().enumerate() {
        let at = area.min + vec2((i % 2) as f32 * (wide + GAP), (i / 2) as f32 * (HIGH + GAP));
        let rect = Rect::from_min_size(at, vec2(wide, HIGH));
        if ui.is_rect_visible(rect) && card(ui, rect, &skin::find(key, &s.themes), *key == s.theme).clicked() {
            s.theme = key.clone();
        }
    }
    ui.add_space(4.0);
    controls(ui, s);
}

fn card(ui: &Ui, rect: Rect, skin: &Skin, running: bool) -> Response {
    let ctx = ui.ctx();
    let id = Id::unique(("theme-card", &skin.name));
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, running, &skin.name));
    // The running one and the one that is pointed at live, the others are pictures.
    let lively = (running || resp.hovered() || resp.has_focus()) && skin.motion > 0.0 && stage::awake(ctx);
    let speed = anim::toggle(ctx, id.with("lives"), lively, 1.0);
    let now = ctx.input(|i| i.time);
    let (mut tau, last) = ctx.data(|d| d.get_temp::<(f32, f64)>(id)).unwrap_or((0.0, now));
    if speed > 0.0 {
        tau += (now - last).min(0.1) as f32 * speed;
        ctx.data_mut(|d| d.insert_temp(id, (tau, now)));
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    let first = ctx.graphics_mut(|g| g.entry(ui.layer_id()).next_idx().0);
    theme::with(skin, || {
        miniature(ui, rect, skin, id, tau);
        // These boxes have to come out in the form of their own theme, not in that of the running one.
        ctx.graphics_mut(|g| {
            let all = g.entry(ui.layer_id());
            (first..all.next_idx().0).for_each(|i| all.mutate_shape(ShapeIdx(i), |s| corners::form(std::slice::from_mut(&mut s.shape))));
        });
    });
    corners::shaped(ctx, rect);

    let hover = anim::hover(ctx, id, resp.hovered());
    let line = if running { Stroke::new(1.5, LINK()) } else { Stroke::new(1.0, mix(LINE_STRONG(), FAINT(), hover)) };
    ui.painter().rect_stroke(rect, 0.0, line, StrokeKind::Outside);
    if resp.has_focus() {
        world().focus(ui.painter(), rect.expand(4.0), true);
    }
    resp
}

/// A title, a tab, some bytes with caret, selection and an edit, and a line of code.
fn miniature(ui: &Ui, rect: Rect, skin: &Skin, id: Id, tau: f32) {
    let p = &ui.painter_at(rect);
    p.rect_filled(rect, 0.0, BG());
    stage::sample(p, rect, skin, id, tau);
    let x = rect.left() + 14.0;
    let name = p.text(pos2(x, rect.top() + 14.0), Align2::LEFT_CENTER, &skin.name, medium(12.0), TEXT());
    world().here(p, Here::Tab, Rect::from_min_max(rect.min, pos2(name.right() + 14.0, rect.top() + 27.0)), 1.0);

    const BYTES: [[u8; 8]; 3] = [[0x4D, 0x5A, 0x90, 0x00, 0x03, 0x00, 0x00, 0x04], [0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x00, 0xFF, 0xE8], [0x00, 0x10, 0x8B, 0xC4, 0x74, 0x69, 0x6D, 0x65]];
    let cw = ui.fonts_mut(|f| f.glyph_width(&mono(9.5), '0'));
    let (step, high) = (cw * 2.9, 15.0);
    let cell = |row: usize, col: usize| Rect::from_min_size(pos2(x + col as f32 * step, rect.top() + 35.0 + row as f32 * high), vec2(2.0 * cw, high));
    let pad = vec2((step - 2.0 * cw) / 2.0, 0.0);
    let picked = cell(1, 0).union(cell(1, 4)).expand2(pad);
    world().wash(p, Wash::Select { strong: true, over: Some(rect.y_range()) }, &[(picked, [4.0; 4])]);
    let caret = cell(1, 6).expand2(pad);
    world().caret(p, &Caret { rect: caret, other: false, insert: false, digit: Some(Rangef::new(caret.left() + pad.x, caret.center().x)), focused: true, trail: Vec2::ZERO, left: &[] });
    for (r, line) in BYTES.iter().enumerate() {
        for (c, &b) in line.iter().enumerate() {
            let at = cell(r, c);
            let color = match (r, c) {
                (0, 3) => {
                    world().under(p, Under::Edited, at);
                    EDIT()
                }
                (1, 6) if world().spec().solid => ON_HERE(),
                (1, 0..=4) => mix(byte_color(b, ByteColors::Class), LOUD(), 0.75),
                _ => byte_color(b, ByteColors::Class),
            };
            p.text(at.center(), Align2::CENTER_CENTER, format!("{b:02X}"), mono_in((world().spec().weight)(b, ByteColors::Class), 9.5), color);
        }
    }

    let y = rect.top() + 94.0;
    world().mark(p, pos2(x + 3.0, y), Mark::Breakpoint { on: true, logs: false, conditional: false });
    let mut at = x + 14.0;
    for (text, kind) in [("mov", Role::TEXT), (" eax", Role::REGISTER), (", ", Role::SIGN), ("5", Role::NUMBER), ("  jne", Role::FLOW), (" check", Role::NAME)] {
        at = p.text(pos2(at, y), Align2::LEFT_CENTER, text, mono_in((world().spec().token)(kind), 10.0), role(kind)).right();
    }
}

fn controls(ui: &mut Ui, s: &mut Settings) {
    let mut own = skin::running(s);
    let before = own.clone();
    let base = super::find(&own.base).unwrap_or(ALL[0]).spec();
    let of = |r: Role| base.roles[r as usize];
    setting(ui, "Accent", |ui| color(ui, "Accent", &mut own.accent, of(Role::A0)));
    setting(ui, "Second accent", |ui| color(ui, "Second accent", &mut own.second, of(Role::A1)));

    let mut all: Vec<(&str, &str)> = ALL.iter().map(|w| (w.spec().key, w.spec().name)).collect();
    setting(ui, "Type", |ui| choice(ui, "Type", &all, &mut own.face, base.key));
    all.push((NONE, "None"));
    setting(ui, "Background", |ui| choice(ui, "Background", &all, &mut own.background, base.key));
    let share = |ui: &mut Ui, label: &str, v: &mut Option<f32>| {
        let mut now = v.unwrap_or(1.0);
        setting(ui, label, |ui| stepper(ui, &mut now, (0.0, 1.0, 0.1), (&format!("Less {}", label.to_lowercase()), &format!("More {}", label.to_lowercase())), |v| format!("{:.0} %", v * 100.0)));
        if now != v.unwrap_or(1.0) {
            *v = Some(now).filter(|n| *n < 0.999);
        }
    };
    share(ui, "Strength", &mut own.strength);
    share(ui, "Motion", &mut own.motion);
    if theme::background() == Some(super::lantern::KEY) {
        switch(ui, "Full light while working", &mut s.full_light);
    }
    let mut corners = own.corners.unwrap_or(base.corners);
    let names = ["Round", "Square", "Capsule", "Cut"];
    let items: Vec<(Corners, &str)> = Corners::ALL.iter().zip(names).map(|((_, c), n)| (*c, n)).collect();
    if setting(ui, "Corners", |ui| segmented(ui, "corners", &items, &mut corners)) {
        own.corners = Some(corners).filter(|c| *c != base.corners);
    }
    if own != before {
        skin::change(s, own.clone());
    }

    // ---- What becomes of it
    let id = Id::unique("theme-name");
    let mut name: Option<String> = ui.data(|d| d.get_temp(id));
    ui.add_space(6.0);
    let is_own = super::find(&s.theme).is_none();
    ui.horizontal(|ui| {
        if button(ui, "Save as…", Tone::Quiet).clicked() {
            name = if name.is_some() { None } else { Some(String::new()) };
            ui.memory_mut(|m| m.request_focus(id));
        }
        if is_own && own.name.is_empty() && button(ui, &format!("Back to {}", base.name), Tone::Quiet).clicked() || is_own && !own.name.is_empty() && button(ui, "Delete", Tone::Quiet).clicked() {
            skin::back(s);
        }
    });
    if let Some(text) = &mut name {
        let r = field(ui, id, text, "Name of your theme", "", false, false);
        if submitted(ui, &r) && !text.trim().is_empty() {
            skin::save_as(s, text);
            name = None;
        }
    }
    keep(ui, id, name);
}

/// What is being typed, until it is not any more.
fn keep(ui: &Ui, id: Id, text: Option<String>) {
    ui.data_mut(|d| match text {
        Some(t) => drop(d.insert_temp(id, t)),
        None => drop(d.remove_temp::<String>(id)),
    });
}

/// Eight colours and a field for any other. The one that is chosen gives way to the theme's own again.
fn color(ui: &mut Ui, label: &str, value: &mut Option<egui::Color32>, own: egui::Color32) {
    ui.spacing_mut().item_spacing.x = 5.0;
    for c in SWATCHES.map(rgb) {
        let (rect, resp) = ui.allocate_exact_size(vec2(17.0, 26.0), Sense::click());
        let on = value.unwrap_or(own) == c;
        let h = anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.has_focus());
        ui.painter().circle_filled(rect.center(), 6.0 + h, c);
        if on {
            ui.painter().circle_stroke(rect.center(), 8.0, Stroke::new(1.0, TEXT()));
        }
        resp.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("{label} {}", skin::hex(c))));
        if resp.clicked() {
            *value = if *value == Some(c) { None } else { Some(c) };
        }
    }
    let id = Id::unique(("theme-color", label));
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| skin::hex(value.unwrap_or(own)));
    let typed = skin::parse_hex(&text);
    let r = field(ui, id, &mut text, "#RRGGBB", "", true, typed.is_none());
    if r.changed() && let Some(c) = skin::parse_hex(&text) {
        *value = Some(c).filter(|c| *c != own);
    }
    keep(ui, id, Some(text).filter(|_| r.has_focus()));
}

/// One of several, in a menu. What the theme itself has is not written down.
fn choice(ui: &mut Ui, label: &str, all: &[(&str, &str)], value: &mut Option<String>, own: &str) {
    let now = value.clone().unwrap_or_else(|| own.into());
    let shown = all.iter().find(|a| a.0 == now).map_or("", |a| a.1);
    let resp = chip(ui, &format!("{shown}  {}", ph::CARET_DOWN), false, "");
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, format!("{label}: {shown}")));
    Popup::menu(&resp).show(|ui| {
        for (key, name) in all {
            if menu_item(ui, if *key == now { ph::CHECK } else { "" }, name, "") {
                *value = Some(key.to_string()).filter(|k| k != own);
            }
        }
    });
}
