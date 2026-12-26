//! Describe a structure in a few lines and read the bytes through it. A part of the Types panel.
use super::{common::*, types};
use crate::{
    re::template::{self, PRESETS},
    ui::{
        anim,
        doc::{Action, Doc},
        panes,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{self, Id, Popup, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, pos2, text::CCursor, vec2};

pub fn show(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), "Template", medium(11.5), FAINT(), 80.0);
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    let presets = link(&mut right, "Start from an example", false);
    panes::zoom::steady(ui.ctx(), || Popup::menu(&presets).show(|ui| {
        ui.set_width(160.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (name, source) in PRESETS {
            if menu_item(ui, ph::SHAPES, name, "") {
                doc.start_template((*source).into());
            }
        }
    }));

    note(ui, if doc.live.is_some() { "Reads memory from one place, field by field" } else { "Reads the whole file from one place, field by field" }, FAINT());
    ui.add_space(4.0);
    let (line, _) = located(&doc.template.error);
    if editor(ui, panes::id(("template-source", doc.id)), &mut doc.template.source, "Template source", "", line, !doc.template.error.is_empty()).changed() {
        doc.keep_template();
    }

    // Evaluate only when something it depends on has changed.
    let base = if doc.template.follow { doc.view.cursor } else { doc.template.base };
    let t = &mut doc.template;
    t.base = base;
    let current = t.applied.as_ref().is_some_and(|a| a.0 == t.source && a.1 == base && a.2 == doc.buffer.generation && a.3 == doc.little_endian);
    if !current {
        let r = template::parse(&t.source).and_then(|p| template::apply(&p, doc.buffer.view(), base, !doc.little_endian));
        match r {
            Ok(n) => (t.nodes, t.error) = (n, String::new()),
            // Keep the last good tree while the source is mid-edit.
            Err(e) => t.error = e,
        }
        t.applied = Some((t.source.clone(), base, doc.buffer.generation, doc.little_endian));
    }

    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let y = bar.center().y;
    let x = text_at(ui, pos2(bar.left() + PAD, y), "At", theme::ui(12.0), FAINT(), 30.0);
    text_at(ui, pos2(x + 6.0, y), &format!("{base:X}"), mono(12.0), TEXT(), 120.0);
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if chip(&mut right, "Follow cursor", t.follow, "Read from wherever the cursor is").clicked() {
        t.follow = !t.follow;
    }
    if !t.follow && base != doc.view.cursor && link(&mut right, "Move here", false).on_hover_text("Read from the cursor").clicked() {
        t.base = doc.view.cursor;
    }
    if !t.error.is_empty() {
        note(ui, &capital(&t.error), ERROR());
    }
    hline(ui);

    let nodes = std::mem::take(&mut doc.template.nodes);
    let stale = !doc.template.error.is_empty();
    if nodes.is_empty() && !stale {
        empty(ui, ph::SHAPES, "Nothing to show yet", "Write a field such as “u32 size;” or start from an example.");
    }
    if stale {
        ui.multiply_opacity(0.45);
    }
    // While it follows the cursor, the first field is always the current one, which says nothing.
    let fixed = !doc.template.follow;
    let picked = types::tree(ui, doc, panes::id(("template-tree", doc.id)), &nodes, None, fixed, actions);
    doc.template.nodes = nodes;
    if picked {
        // Selecting a field moves the cursor; the template must not run after it.
        doc.template.follow = false;
        doc.template.base = base;
    }
}

/// Split `line N: message` into its parts.
pub(super) fn located(error: &str) -> (Option<usize>, &str) {
    let split = || {
        let (n, rest) = error.strip_prefix("line ")?.split_once(':')?;
        Some((n.trim().parse().ok()?, rest.trim()))
    };
    split().map_or((None, error), |(n, m)| (Some(n), m))
}

/// A small code editor with the line at fault marked.
pub(super) fn editor(ui: &mut Ui, id: Id, text: &mut String, label: &str, hint: &str, line: Option<usize>, error: bool) -> Response {
    // As tall as the source needs, leaving most of the panel to the results.
    let row = ui.fonts_mut(|f| f.row_height(&mono(12.0)));
    let lines = if text.is_empty() { hint } else { text.as_str() }.split('\n').count() as f32;
    let height = (lines * row + 20.0).min((ui.available_height() * 0.42).min(340.0)).max(84.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let focus = anim::toggle(ui.ctx(), id.with("focus"), ui.memory(|m| m.has_focus(id)), 0.15);
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, if error { fade(ERROR(), 0.7) } else { LINE_STRONG() }), StrokeKind::Inside);
    if !error && focus > 0.0 {
        accent_outline(ui.painter(), rect, 8.0, focus, BG());
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 2.0))));
    ScrollArea::vertical()
        .id_salt("source")
        .auto_shrink(false)
        .show(&mut child, |ui| {
            ui.add_space(8.0);
            let under = ui.painter().add(egui::Shape::Noop);
            let out = TextEdit::multiline(text)
                .id(id)
                .font(mono(12.0))
                .text_color(TEXT())
                .hint_text(egui::RichText::new(hint).font(mono(12.0)).color(mix(FAINT(), BG(), 0.25)))
                .lock_focus(true)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .desired_rows(1)
                .desired_width(f32::INFINITY)
                .show(ui);
            if let Some(n) = line.filter(|n| *n > 0) {
                let at: usize = text.split_inclusive('\n').take(n - 1).map(|l| l.chars().count()).sum();
                let y = out.galley_pos.y + out.galley.pos_from_cursor(CCursor::new(at)).top();
                let r = Rect::from_min_size(pos2(rect.left() + 3.0, y), vec2(rect.width() - 6.0, row));
                ui.painter().set(under, egui::Shape::rect_filled(r, 3.0, fade(ERROR(), 0.13)));
            }
            ui.ctx().accesskit_node_builder(id, |b| b.set_label(label));
            ui.add_space(8.0);
            out.response.response
        })
        .inner
}
