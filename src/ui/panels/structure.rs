//! What the file is: format, mitigations, headers and sections.
use super::{common::*, types};
use crate::{
    re::types::{Origin, read},
    ui::{
        anim,
        panes::View,
        doc::{Action, Doc},
        settings::Settings,
        panes,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{Align2, Rect, ScrollArea, Ui, pos2, vec2};
use std::{ops::Range, sync::Arc};

pub fn show(ui: &mut Ui, doc: &mut Doc, _settings: &mut Settings, actions: &mut Vec<Action>) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        match doc.image.clone() {
            Some(img) => {
                identity(ui, &img);
                let entry = img.entry.and_then(|va| Some((va, img.va_to_offset(va)?)));
                if let Some((va, offset)) = entry {
                    let (rect, resp) = named_row(ui, 26.0, doc.view.cursor == offset, "Entry point");
                    let y = rect.center().y;
                    text_at(ui, pos2(rect.left() + PAD, y), "Entry point", theme::ui(12.5), TEXT(), 120.0);
                    text_right(ui, pos2(rect.right() - PAD, y), &format!("{va:X}"), mono(11.5), LINK());
                    span(&resp, offset..offset + 1, &mut doc.view);
                    if resp.clicked() {
                        actions.push(Action::Goto(offset));
                    }
                }
                if !img.regions.is_empty() {
                    heading(ui, "Headers and extras", |_| {});
                    for r in &img.regions {
                        let (rect, resp) = named_row(ui, 25.0, r.range.contains(&doc.view.cursor), &r.name);
                        let y = rect.center().y;
                        let at = columns(ui, rect, y, r.range.start, r.range.end - r.range.start, r.range.contains(&doc.view.cursor));
                        text_at(ui, pos2(rect.left() + PAD, y), &r.name, theme::ui(12.5), TEXT(), at - rect.left() - PAD - 8.0);
                        span(&resp, r.range.clone(), &mut doc.view);
                        if resp.clicked() {
                            actions.push(Action::Select(r.range.clone()));
                        }
                    }
                }
                sections(ui, doc, &img, actions);
                structures(ui, doc, &img, actions);
            }
            None if doc.overview.buckets.is_empty() && !doc.is_empty() => {
                ui.add_space(4.0);
                note(ui, "Analysing…", FAINT());
            }
            None => unknown(ui, doc, actions),
        }
        ui.add_space(16.0);
    });
}

/// For what matters less, which must still be read on the ground of a row that is chosen.
fn faint(chosen: bool) -> eframe::egui::Color32 {
    if chosen { mix(FAINT(), DIM(), 0.6) } else { FAINT() }
}

/// Right-aligned offset and size columns; returns where they begin.
fn columns(ui: &Ui, rect: Rect, y: f32, start: u64, len: u64, chosen: bool) -> f32 {
    text_right(ui, pos2(rect.right() - PAD, y), &size(len), theme::ui(11.0), faint(chosen));
    text_right(ui, pos2(rect.right() - PAD - 58.0, y), &format!("{start:X}"), mono(11.0), DIM())
}

fn identity(ui: &mut Ui, img: &crate::re::image::Image) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), eframe::egui::Sense::hover());
    let y = rect.center().y;
    let x = text_at(ui, pos2(rect.left() + PAD, y), img.format, medium(17.0), TEXT(), 160.0);
    text_at(ui, pos2(x + 8.0, y + 1.0), img.arch.label(), theme::ui(14.0), DIM(), 80.0);
    fact(ui, "Image base", &format!("{:X}", img.base), true, false);
    for (k, v) in img.facts.iter().filter(|f| !f.1.is_empty()) {
        // A missing mitigation is worth noticing; being unsigned or unstripped is not.
        let weak = v == "no" && matches!(*k, "ASLR" | "DEP" | "NX" | "RELRO");
        // The end of a path says more than its beginning, and is what fits.
        let name = if *k == "PDB" { v.rsplit(['/', '\\']).next().unwrap_or(v) } else { v };
        let resp = fact(ui, k, name, matches!(*k, "PDB" | "Loader" | "Built"), weak);
        if name != v {
            resp.on_hover_text(v);
        }
    }
    ui.add_space(4.0);
}

fn sections(ui: &mut Ui, doc: &mut Doc, img: &crate::re::image::Image, actions: &mut Vec<Action>) {
    // The PE header pseudo-section repeats what the headers above already show.
    let list: Vec<_> = img.sections.iter().filter(|s| s.name != "headers").collect();
    heading(ui, "Sections", |ui| {
        text_right(ui, ui.max_rect().right_center(), &commas(list.len() as u64), theme::ui(11.0), FAINT());
    });
    if list.is_empty() {
        note(ui, "This file has no sections.", FAINT());
    }
    for s in list {
        let on_disk = s.size > 0;
        let chosen = s.range().contains(&doc.view.cursor);
        let (rect, resp) = named_row(ui, 42.0, chosen, &s.name);
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let (a, b) = (rect.top() + 14.0, rect.top() + 29.0);
        let (l, r) = (rect.left() + PAD, rect.right() - PAD);
        let edge = text_right(ui, pos2(r, a), &size(if on_disk { s.size } else { s.vsize }), theme::ui(11.0), DIM());
        text_at(ui, pos2(l, a), &s.name, mono(12.5), if on_disk { TEXT() } else { DIM() }, edge - l - 10.0);
        let x = text_at(ui, pos2(l, b), &format!("{:X}", if s.va != 0 { s.va } else { s.offset }), mono(11.0), faint(chosen), 110.0);
        let mut x = x + 10.0;
        for (on, c) in [(s.read, "R"), (s.write, "W"), (s.exec, "X")] {
            ui.painter().text(pos2(x, b), Align2::LEFT_CENTER, if on { c } else { "·" }, mono(11.0), if on { DIM() } else { LINE_STRONG() });
            x += 8.0;
        }
        match mean_entropy(doc, s.range()).filter(|_| on_disk) {
            Some(e) => entropy_hint(ui, resp.id, pos2(r, b), e, chosen),
            None if doc.live.is_some() => {}
            None => _ = text_right(ui, pos2(r, b), "not in file", theme::ui(11.0), faint(chosen)),
        }
        if on_disk {
            span(&resp, s.range(), &mut doc.view);
            if resp.clicked() {
                actions.push(Action::Goto(s.offset));
            }
        }
        menu(&resp, |ui| {
            if on_disk && menu_item(ui, ph::SELECTION_ALL, "Select section", "") {
                actions.push(Action::Select(s.range()));
            }
            if menu_item(ui, ph::COPY, "Copy name", "") {
                actions.push(Action::CopyText(s.name.clone(), "Name copied"));
            }
            if menu_item(ui, ph::HASH, "Copy address", "") {
                actions.push(Action::CopyText(format!("{:X}", s.va), "Address copied"));
            }
        });
    }
}

/// Structures found beyond the headers above, outermost only. Guesses are left to the cursor.
fn structures(ui: &mut Ui, doc: &mut Doc, img: &crate::re::image::Image, actions: &mut Vec<Action>) {
    let id = panes::id(("structures", doc.id));
    let know = doc.know.clone();
    let all = know.marks.all();
    let list = match ui.data(|d| d.get_temp::<(u64, Arc<Vec<u32>>)>(id)) {
        Some((r, l)) if r == doc.revision => l,
        _ => {
            let mut end = 0;
            let mut out = vec![];
            for (i, m) in all.iter().enumerate() {
                let outer = m.range.start >= end;
                end = end.max(m.range.end);
                if outer && m.origin > Origin::Guess && !img.regions.iter().any(|r| r.range == m.range) {
                    out.push(i as u32);
                }
            }
            let l = Arc::new(out);
            ui.data_mut(|d| d.insert_temp(id, (doc.revision, l.clone())));
            l
        }
    };
    if list.is_empty() {
        return;
    }
    heading(ui, "Known structures", |ui| {
        text_right(ui, ui.max_rect().right_center(), &commas(list.len() as u64), theme::ui(11.0), FAINT());
    });
    inline_rows(ui, "structures", 25.0, list.len(), |ui, i| {
        let Some(m) = all.get(list[i] as usize) else { return };
        let name = types::title(m);
        let chosen = m.range.contains(&doc.view.cursor);
        let (rect, resp) = named_row(ui, 25.0, chosen, &name);
        let y = rect.center().y;
        let at = columns(ui, rect, y, m.range.start, m.range.end - m.range.start, chosen);
        let x = text_at(ui, pos2(rect.left() + PAD, y), &name, theme::ui(12.5), TEXT(), at - rect.left() - PAD - 8.0);
        if !m.name.is_empty() && at - x > 40.0 {
            text_at(ui, pos2(x + 6.0, y), &read::name(&m.ty), theme::ui(11.0), faint(chosen), at - x - 14.0);
        }
        span(&resp, m.range.clone(), &mut doc.view);
        if resp.clicked() {
            actions.push(Action::Goto(m.range.start));
        }
        resp.on_hover_text(format!("{}\n{}", read::name(&m.ty), types::origin(m)));
    });
}

/// A short bar whose length is the entropy, with the number beside it.
fn entropy_hint(ui: &Ui, id: eframe::egui::Id, right: eframe::egui::Pos2, e: f32, chosen: bool) {
    let x = text_right(ui, right, &format!("{:.1}", e * 8.0), mono(11.0), faint(chosen));
    let track = Rect::from_min_size(pos2(x - 42.0, right.y - 1.0), vec2(36.0, 2.0));
    ui.painter().rect_filled(track, 1.0, LINE_STRONG());
    let t = anim::toggle(ui.ctx(), id.with("entropy"), true, 0.4);
    ui.painter().rect_filled(Rect::from_min_size(track.min, vec2(track.width() * e * t, 2.0)), 1.0, DIM());
}

/// Average normalised entropy of the overview buckets under `r`.
fn mean_entropy(doc: &Doc, r: Range<u64>) -> Option<f32> {
    let o = &doc.overview;
    if o.buckets.is_empty() || r.is_empty() {
        return None;
    }
    let at = |p: u64| (p as f64 / o.bucket_len) as usize;
    let a = at(r.start).min(o.buckets.len() - 1);
    let b = at(r.end - 1).clamp(a, o.buckets.len() - 1);
    Some(o.buckets[a..=b].iter().map(|b| b.entropy).sum::<f32>() / (b - a + 1) as f32)
}

fn unknown(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    let model = doc.model.clone().filter(|m| !m.regions.is_empty());
    if model.is_none() {
        ui.spacing_mut().item_spacing.y = 6.0;
        empty(ui, ph::FILE_DASHED, "No executable header", "PE, ELF and Mach-O are recognised. Other formats can be described in a few lines.");
    } else {
        ui.add_space(6.0);
        note(ui, "No executable header. Describe the layout in a few lines, or start from the regions below.", DIM());
    }
    ui.add_space(8.0);
    let mut describe = |ui: &mut Ui| {
        if button(ui, "Describe the layout", Tone::Quiet).clicked() {
            types::open(ui.ctx(), types::View::Script);
            actions.push(Action::Reveal(View::Types));
        }
    };
    // Below the text, wherever that is.
    if model.is_none() {
        ui.vertical_centered(describe);
    } else {
        ui.horizontal(|ui| {
            ui.add_space(PAD);
            describe(ui);
        });
    }
    if let Some(m) = model {
        heading(ui, "Regions", |_| {});
        regions(ui, &m.regions, &mut doc.view, actions);
    }
}
