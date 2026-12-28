//! Printable strings, ASCII and UTF-16.
use super::{common::*, symbols};
use crate::{
    dbg::{Trigger, What},
    re::strings::Hit,
    ui::{
        commands::{self, Cmd},
        doc::{Action, Doc},
        learn,
        look::Look,
        settings::Settings,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{Id, Rect, Sense, Ui, pos2, vec2};
use rayon::prelude::*;
use std::{collections::HashMap, sync::Arc};

/// How often each string was used, by its place in `StringsState::hits`.
type Used = HashMap<u32, u32>;

/// Count how often strings were read, or handed to a function that was logged. Counted again when
/// more was seen.
fn used(ui: &Ui, doc: &Doc, look: &Look) -> Arc<Used> {
    type Kept = ([u64; 6], f64, Arc<Used>);
    let last = look.journal.rows().next_back().map_or(0, |e| e.seq + 1);
    let key = [look.store.version(), last, look.journal.run as u64, doc.strings.generation.map_or(0, |g| g + 1), doc.strings.hits.len() as u64, doc.revision];
    if key[0] + key[1] == 0 || doc.strings.hits.is_empty() {
        return Default::default();
    }
    let (id, now) = (Id::unique(("strings-used", doc.id)), ui.input(|i| i.time));
    if let Some((of, at, u)) = ui.data(|d| d.get_temp::<Kept>(id)) {
        if of == key {
            return u;
        }
        if of[2..] == key[2..] && now - at < symbols::CALM {
            ui.ctx().request_repaint_after_secs((symbols::CALM - (now - at)) as f32);
            return u;
        }
    }
    let mut out = Used::new();
    if let Some(image) = &doc.image {
        let hits = &doc.strings.hits;
        let mut add = |from: u64, len: u64, n: u32| {
            let Some(at) = image.va_to_offset(from) else { return };
            let first = hits.partition_point(|h| h.offset + h.len <= at);
            for (i, _) in hits.iter().enumerate().skip(first).take_while(|(_, h)| h.offset < at + len) {
                let c = out.entry(i as u32).or_default();
                *c = c.saturating_add(n);
            }
        };
        let modules = look.now.map_or(&[][..], |v| &v.modules);
        for (b, base) in learn::builds(doc, modules) {
            look.store.used(b).for_each(|(r, n)| add(base.wrapping_add(r.start as u64), (r.end - r.start) as u64, n));
        }
        let ev = look.on(doc);
        for e in look.journal.rows().filter(|_| doc.live.is_some() || !ev.modules.is_empty()) {
            if let What::Call { args, texts, .. } = &e.what {
                texts.iter().filter_map(|(n, _)| args.get(*n as usize)).for_each(|va| add(va.wrapping_sub(ev.slide), 1, e.times));
            }
        }
    }
    let out = Arc::new(out);
    ui.data_mut(|d| d.insert_temp::<Kept>(id, (key, now, out.clone())));
    out
}

/// Where a string stops the program: when it is read.
fn stop(doc: &Doc, look: &Look, hits: &[Hit], i: usize) -> Option<symbols::Stop> {
    let h = hits.get(i)?;
    let va = doc.image.as_ref()?.offset_to_va(h.offset)?;
    Some((symbols::place(doc, look, va)?, Trigger::Touch { write: false, len: h.len.min(u32::MAX as u64) as u32 }, "Stop when it is read"))
}

/// The same for a row of the list.
pub(super) fn stop_at(doc: &Doc, look: &Look, row: usize) -> Option<symbols::Stop> {
    stop(doc, look, &doc.strings.hits, *doc.strings.shown.get(row)? as usize)
}

/// The chip that leaves only strings that were used, where any were. Whether it is on.
fn used_filter(ui: &mut Ui, doc: &Doc, used: &Used) -> bool {
    let id = Id::unique(("strings-only-used", doc.id));
    if used.is_empty() {
        return false;
    }
    let mut on: bool = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    ui.add_space(6.0);
    if chip(ui, &format!("Used {}", commas(used.len() as u64)), on, "Strings that were read, or handed to a function that was logged").clicked() {
        on = !on;
        ui.data_mut(|d| d.insert_temp(id, on));
    }
    on
}

pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    if doc.is_empty() {
        empty(ui, ph::QUOTES, "No strings", "This file is empty.");
        return;
    }
    if doc.strings.generation.is_none() && doc.strings.job.is_none() {
        doc.start_strings(ui.ctx());
    }
    let picked = symbols::keyboard(ui, "string-filter", doc.strings.shown.len());
    filter(ui, "string-filter", &mut doc.strings.filter, "Filter strings");
    let used = used(ui, doc, look);
    let only = used_filter(ui, doc, &used);

    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let min = doc.strings.min;
    let mut next = min;
    let y = bar.center().y;
    let x = text_at(ui, pos2(bar.left() + PAD, y), "Shortest", theme::ui(12.0), FAINT(), 80.0);
    let mut steps = ui.new_child(eframe::egui::UiBuilder::new().max_rect(bar.with_min_x(x + 6.0)).layout(eframe::egui::Layout::left_to_right(eframe::egui::Align::Center)));
    steps.spacing_mut().item_spacing.x = 2.0;
    if steps.add_enabled_ui(min > 3, |ui| icon_button(ui, ph::MINUS, "Allow shorter strings", 22.0)).inner.clicked() {
        next -= 1;
    }
    let (n, _) = steps.allocate_exact_size(vec2(20.0, 22.0), Sense::hover());
    steps.painter().text(n.center(), eframe::egui::Align2::CENTER_CENTER, min.to_string(), mono(12.0), TEXT());
    if steps.add_enabled_ui(min < 64, |ui| icon_button(ui, ph::PLUS, "Require longer strings", 22.0)).inner.clicked() {
        next += 1;
    }
    if next != min {
        doc.strings.min = next;
        doc.start_strings(ui.ctx());
    }

    // Whether only used ones are listed belongs to the filter, and which those are changes on its own.
    let of = only.then(|| used.clone());
    let last = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<Option<Arc<Used>>>(Id::unique(("strings-used-shown", doc.id))), of.clone()));
    if of.as_ref().map(Arc::as_ptr) != last.as_ref().map(Arc::as_ptr) {
        doc.strings.shown_for = None;
    }
    let s = &mut doc.strings;
    if s.shown_for.as_ref().is_none_or(|(f, n)| *f != s.filter || *n != s.hits.len()) {
        let q = s.filter.to_ascii_lowercase();
        s.shown = (0..s.hits.len() as u32).into_par_iter().filter(|i| !only || used.contains_key(i)).filter(|&i| contains(&s.hits[i as usize].text, &q)).collect();
        s.shown_for = Some((s.filter.clone(), s.hits.len()));
    }
    let running = s.job.as_ref().map(|j| j.token.progress());
    if running.is_none() {
        let mut count = plural(s.shown.len() as u64, "string", "strings");
        if s.hits.len() >= crate::re::strings::HIT_LIMIT && s.filter.is_empty() {
            count = format!("first {count}");
        }
        text_right(ui, pos2(bar.right() - PAD, y), &count, theme::ui(12.0), FAINT());
    }
    activity(ui, running);
    if running.is_none() && s.generation != Some(doc.buffer.generation) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        text_at(ui, pos2(r.left() + PAD, r.center().y), "The file has changed since.", theme::ui(12.0), DIM(), r.width() - 80.0);
        let mut right = ui.new_child(eframe::egui::UiBuilder::new().max_rect(r.shrink2(vec2(PAD, 0.0))).layout(eframe::egui::Layout::right_to_left(eframe::egui::Align::Center)));
        if link(&mut right, "Refresh", false).clicked() {
            doc.start_strings(ui.ctx());
        }
    }
    let s = &doc.strings;
    if s.shown.is_empty() {
        if running.is_none() {
            if s.hits.is_empty() {
                empty(ui, ph::QUOTES, "No strings", &format!("Nothing printable runs for {} characters or more.", s.min));
            } else {
                empty(ui, ph::FUNNEL_SIMPLE, "Nothing matches", &format!("No string contains “{}”.", s.filter));
            }
        }
        return;
    }
    let image = doc.image.clone();
    let hits = doc.strings.hits.clone();
    let digits = if doc.len() > u32::MAX as u64 { 12 } else { format!("{:X}", doc.len()).len().max(4) };
    let cw = ui.fonts_mut(|f| f.glyph_width(&mono(11.0), '0'));
    let shown = std::mem::take(&mut doc.strings.shown);
    list(ui, "strings", 24.0, shown.len(), picked.at, |ui, i| {
        let h = &hits[shown[i] as usize];
        let r = h.offset..h.offset + h.len;
        let here = r.contains(&doc.view.cursor);
        let (rect, resp) = named_row(ui, 24.0, here, &h.text);
        if picked.at == Some(i) {
            if !here {
                ui.painter().rect_filled(rect, 6.0, HOVER());
            }
            ui.painter().rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 5.0), vec2(2.0, 14.0)), 1.0, LINK());
            if picked.go {
                actions.push(Action::Goto(h.offset));
            }
        }
        let y = rect.center().y;
        text_at(ui, pos2(rect.left() + PAD, y), &format!("{:0digits$X}", h.offset), mono(11.0), FAINT(), 100.0);
        let mut right = rect.right() - PAD;
        let times = used.get(&shown[i]);
        if let Some(n) = times {
            right = text_right(ui, pos2(right, y), &format!("{}×", commas(*n as u64)), theme::ui(10.5), DIM()) - 6.0;
        }
        if h.wide {
            right = text_right(ui, pos2(right, y), "wide", theme::ui(10.5), FAINT()) - 6.0;
        }
        let x = rect.left() + PAD + digits as f32 * cw + 10.0;
        // Indentation inside a help text would push the words out of sight.
        text_at(ui, pos2(x, y), h.text.trim_start(), mono(12.0), TEXT(), right - x);
        span(&resp, r.clone(), &mut doc.view);
        if goes(&resp) {
            actions.push(Action::Select(r));
        }
        menu(&resp, |ui| {
            ui.set_width(230.0);
            let va = image.as_ref().and_then(|i| i.offset_to_va(h.offset));
            actions.extend(open_menu(ui, Action::Goto(h.offset)));
            ui.add_enabled_ui(va.is_some(), |ui| {
                if menu_item(ui, ph::GIT_BRANCH, "Find references", &commands::menu_keys(Cmd::Xrefs)) {
                    actions.extend(va.map(Action::FindRefs));
                }
            });
            symbols::stop_menu(ui, stop(doc, look, &hits, shown[i] as usize), actions);
            if menu_item(ui, ph::COPY, "Copy text", "") {
                actions.push(Action::CopyText(h.text.clone(), "Text copied"));
            }
            if menu_item(ui, ph::HASH, "Copy address", "") {
                actions.push(Action::CopyText(format!("{:X}", va.unwrap_or(h.offset)), "Address copied"));
            }
        });
        if let Some(n) = times {
            resp.on_hover_text(format!("Seen used {}", plural(*n as u64, "time", "times")));
        }
    });
    doc.strings.shown = shown;
}
