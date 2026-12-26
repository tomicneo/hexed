//! Hashes, entropy and the distribution of byte values.
use super::common::*;
use crate::{
    core::{export::printable, jobs::Job, stats},
    ui::{
        anim,
        doc::{Action, Doc},
        settings::Settings,
        panes,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{self, Align2, Mesh, Rect, Role, ScrollArea, Sense, Shape, Ui, WidgetInfo, pos2, vec2};
use std::ops::Range;

/// Ranges up to this size are computed without asking.
const AUTO_LIMIT: u64 = 64 << 20;

pub fn show(ui: &mut Ui, doc: &mut Doc, _settings: &mut Settings, actions: &mut Vec<Action>) {
    if doc.is_empty() {
        empty(ui, ph::CHART_BAR, "No bytes to measure", "This file is empty.");
        return;
    }
    let scope_key = panes::id(("stats-scope", doc.id));
    let mut selection: bool = ui.data(|d| d.get_temp(scope_key)).unwrap_or(false);
    if segmented(ui, "scope", &[(false, "Whole file"), (true, "Selection")], &mut selection) {
        ui.data_mut(|d| d.insert_temp(scope_key, selection));
    }
    let len = doc.len();
    let Some(range) = (if selection { doc.view.selection(len) } else { Some(0..len) }) else {
        activity(ui, None);
        empty(ui, ph::SELECTION, "Nothing selected", "Drag across some bytes to measure just those.");
        return;
    };

    // What the current numbers (or the running job) were asked for.
    let asked_key = panes::id(("stats-asked", doc.id));
    let want = (range.clone(), doc.buffer.generation);
    let asked: Option<(Range<u64>, u64)> = ui.data(|d| d.get_temp(asked_key));
    // Saving stops it, and then there is nothing to wait for.
    let current = asked.as_ref() == Some(&want) && (doc.digest_job.is_some() || doc.digests.is_some());
    let n = range.end - range.start;
    let mut go = !current && n <= AUTO_LIMIT && !ui.input(|i| i.pointer.primary_down());
    if !current && n > AUTO_LIMIT {
        ui.vertical_centered(|ui| {
            ui.add_space(8.0);
            go |= button(ui, &format!("Measure {}", size(n)), Tone::Quiet).clicked();
        });
    }
    if go {
        let snap = doc.buffer.snapshot();
        let r = range.clone();
        doc.digest_job = Some(Job::spawn(Doc::wake(ui.ctx()), move |t| stats::digests(&snap, r, t)));
        ui.data_mut(|d| d.insert_temp(asked_key, want));
    }
    activity(ui, doc.digest_job.as_ref().map(|j| j.token.progress()).filter(|_| n > 4 << 20));
    let Some(d) = &doc.digests else { return };
    let fresh = current && doc.digest_job.is_none();
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Old numbers stay in place, dimmed, until the new ones land.
        let t = anim::toggle(ui.ctx(), scope_key.with("fresh"), fresh, 0.15);
        ui.set_opacity(0.45 + 0.55 * t);
        entropy(ui, d);
        heading(ui, "Byte values", |_| {});
        histogram(ui, d);
        heading(ui, "Most common", |_| {});
        common(ui, d);
        heading(ui, "Hashes", |_| {});
        for (name, value) in &d.hashes {
            let (rect, resp) = named_row(ui, 38.0, false, name);
            let (l, r) = (rect.left() + PAD, rect.right() - PAD);
            text_at(ui, pos2(l, rect.top() + 12.0), name, theme::ui(12.0), DIM(), 80.0);
            if resp.hovered() {
                ui.painter().text(pos2(r, rect.top() + 12.0), Align2::RIGHT_CENTER, ph::COPY, icon(12.0), LINK());
            }
            text_at(ui, pos2(l, rect.top() + 27.0), value, mono(11.5), TEXT(), r - l);
            if resp.on_hover_text(value).clicked() {
                let label = match *name {
                    "CRC32" => "CRC32 copied",
                    "MD5" => "MD5 copied",
                    "SHA-1" => "SHA-1 copied",
                    _ => "SHA-256 copied",
                };
                actions.push(Action::CopyText(value.clone(), label));
            }
        }
        ui.add_space(16.0);
    });
}

fn reading(e: f32, n: u64) -> &'static str {
    match e {
        // A short range cannot reach 8 bits per byte however random it is.
        _ if n < 256 => "Too few bytes to judge",
        _ if e < 1.0 => "Nearly all one value",
        _ if e < 3.5 => "Sparse or highly repetitive",
        _ if e < 5.3 => "Text or structured data",
        _ if e < 6.8 => "Typical of machine code",
        _ if e < 7.5 => "Dense, perhaps partly compressed",
        _ if e < 7.95 => "Compressed or packed",
        _ => "Encrypted, random or tightly compressed",
    }
}

fn entropy(ui: &mut Ui, d: &stats::Digests) {
    ui.add_space(6.0);
    let n = d.range.end - d.range.start;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
    let l = rect.left() + PAD;
    let g = ui.painter().layout_no_wrap(format!("{:.2}", d.entropy), medium(34.0), TEXT());
    let w = g.size().x;
    ui.painter().galley(pos2(l, rect.top()), g, TEXT());
    text_at(ui, pos2(l + w + 8.0, rect.top() + 26.0), "bits per byte", theme::ui(12.0), DIM(), 100.0);
    text_right(ui, pos2(rect.right() - PAD, rect.top() + 26.0), &size(n), theme::ui(12.0), FAINT());
    text_at(ui, pos2(l, rect.top() + 50.0), reading(d.entropy, n), theme::ui(12.5), mix(DIM(), TEXT(), 0.5), rect.width() - 2.0 * PAD);
    // Where this falls between 0 and 8.
    let track = Rect::from_min_size(pos2(l, rect.top() + 66.0), vec2(rect.width() - 2.0 * PAD, 2.0));
    ui.painter().rect_filled(track, 1.0, LINE_STRONG());
    let x = anim::glide(ui.ctx(), ui.scope_id().with("entropy"), d.entropy / 8.0 * track.width(), 12.0);
    ui.painter().rect_filled(Rect::from_center_size(pos2(track.left() + x, track.center().y), vec2(3.0, 9.0)), 1.5, HERE());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("Entropy {:.2} bits per byte. {}", d.entropy, reading(d.entropy, n))));
}

fn describe(b: u8) -> String {
    match b {
        0x20 => "space".into(),
        0x21..=0x7E => (b as char).to_string(),
        0x00 => "zero".into(),
        0x09 => "tab".into(),
        0x0A => "line feed".into(),
        0x0D => "return".into(),
        0xCC => "int3".into(),
        0x90 => "no-op".into(),
        0xFF => "all ones".into(),
        _ => String::new(),
    }
}

fn percent(c: u64, total: u64) -> String {
    let p = c as f64 / total.max(1) as f64 * 100.0;
    if c > 0 && p < 0.01 { "<0.01%".into() } else { format!("{p:.2}%") }
}

/// One series, one hue. A square-root scale keeps rare values visible beside the zeroes
/// that dominate most binaries, and the caption says so.
fn histogram(ui: &mut Ui, d: &stats::Digests) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
    let plot = Rect::from_min_max(pos2(rect.left() + PAD, rect.top() + 4.0), pos2(rect.right() - PAD, rect.bottom() - 20.0));
    let total: u64 = d.histogram.iter().sum();
    let max = (d.histogram.iter().copied().max().unwrap_or(1) as f32).sqrt().max(1.0);
    let w = plot.width() / 256.0;
    let hovered = resp.hover_pos().filter(|p| p.y <= plot.bottom() + 6.0).map(|p| (((p.x - plot.left()) / w).clamp(0.0, 255.0)) as usize);
    let grown = anim::toggle(ui.ctx(), resp.id.with("in"), true, 0.45);
    let mut mesh = Mesh::default();
    for (i, &c) in d.histogram.iter().enumerate().filter(|b| *b.1 > 0) {
        let h = ((c as f32).sqrt() / max * plot.height() * grown).max(1.0);
        let x = plot.left() + i as f32 * w;
        let color = if hovered == Some(i) { TEXT() } else { fade(LINK(), if hovered.is_some() { 0.5 } else { 0.8 }) };
        mesh.add_colored_rect(Rect::from_min_max(pos2(x, plot.bottom() - h), pos2(x + w, plot.bottom())), color);
    }
    let p = ui.painter();
    p.add(Shape::mesh(mesh));
    p.hline(plot.x_range(), plot.bottom() + 0.5, egui::Stroke::new(1.0, LINE_STRONG()));
    let y = plot.bottom() + 11.0;
    if let Some(i) = hovered {
        // The readout takes the axis row, so nothing covers the plot.
        let x = plot.left() + (i as f32 + 0.5) * w;
        p.vline(x, plot.top()..=plot.bottom(), egui::Stroke::new(1.0, fade(TEXT(), 0.25)));
        let c = d.histogram[i];
        let x = text_at(ui, pos2(plot.left(), y), &format!("{i:02X}"), mono(11.5), TEXT(), 30.0);
        text_at(ui, pos2(x + 8.0, y), &describe(i as u8), theme::ui(11.5), DIM(), 110.0);
        text_right(ui, pos2(plot.right(), y), &format!("{}, {}", commas(c), percent(c, total)), theme::ui(11.5), DIM());
    } else {
        for (v, a) in [(0usize, Align2::LEFT_CENTER), (0x40, Align2::CENTER_CENTER), (0x80, Align2::CENTER_CENTER), (0xC0, Align2::CENTER_CENTER), (0xFF, Align2::RIGHT_CENTER)] {
            p.text(pos2(plot.left() + (v as f32 / 255.0) * plot.width(), y), a, format!("{v:02X}"), mono(10.5), FAINT());
        }
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Histogram of byte values, square-root scale"));
    note(ui, "Heights use a square-root scale.", FAINT());
}

fn common(ui: &mut Ui, d: &stats::Digests) {
    let total: u64 = d.histogram.iter().sum();
    let mut order: Vec<usize> = (0..256).filter(|&i| d.histogram[i] > 0).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(d.histogram[i]));
    let top = order.first().map_or(1, |&i| d.histogram[i]) as f32;
    for &i in order.iter().take(6) {
        let c = d.histogram[i];
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
        let (l, r, y) = (rect.left() + PAD, rect.right() - PAD, rect.center().y);
        text_at(ui, pos2(l, y), &format!("{i:02X}"), mono(12.0), TEXT(), 30.0);
        text_at(ui, pos2(l + 26.0, y), &describe(i as u8), theme::ui(12.0), FAINT(), 74.0);
        text_right(ui, pos2(r, y), &percent(c, total), mono(11.0), DIM());
        let track = Rect::from_min_max(pos2(l + 104.0, y - 1.5), pos2(r - 54.0, y + 1.5));
        ui.painter().rect_filled(Rect::from_min_size(track.min, vec2((track.width() * c as f32 / top).max(2.0), 3.0)), 1.5, fade(LINK(), 0.8));
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{i:02X} {} {}", printable(i as u8), percent(c, total))));
    }
}
