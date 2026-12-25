//! What the bytes probably are: at the cursor, across the file, and hidden inside it.
use super::{common::*, types};
use crate::{
    core::jobs::Job,
    re::{
        call::{Form, Sig},
        disasm::Flow,
        image::Arch,
        scan,
        smart::{Insight, Probe, Suggestion},
        types::{Origin, Type, read},
    },
    ui::{
        anim,
        panes::View,
        doc::{Action, Doc},
        look::Look,
        offers,
        settings::Settings,
        panes,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{
    self, Align2, Id, Rect, Role, ScrollArea, Sense, Ui, WidgetInfo, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use std::{ops::Range, sync::Arc};

/// Cards shown before the rest are offered behind a link.
const FEW: usize = 4;
/// How long the cursor must rest before the set of cards may change.
const REST: f64 = 0.09;

/// An observation, whichever part of hexed made it.
struct Card {
    /// The same finding keeps its key while its details follow the cursor.
    key: String,
    title: String,
    detail: String,
    range: Option<Range<u64>>,
    /// `None` for what is stated rather than guessed.
    confidence: Option<f32>,
    /// Link label, what it does, and whether it is the main one.
    buttons: Vec<(String, Action, bool)>,
}

impl Card {
    fn insight(doc: &Doc, c: &Insight) -> Self {
        // What was taken up already, there is a breakpoint for.
        let waits = |va: u64| doc.image.as_ref().and_then(|i| i.va_to_offset(va)).is_some_and(|at| doc.points.iter().any(|p| p.at == at && p.on && p.watch.is_none()));
        let open = |a: &Action| !matches!(a, Action::Probe(Probe::RunPast(va)) | Action::Apply(Suggestion::Probe(Probe::LogBoth(va))) if waits(*va));
        let buttons = c.action.iter().map(|(label, s)| (label.clone(), Action::Apply(s.clone()), true)).chain(by_running(doc, c)).filter(|b| open(&b.1)).collect();
        Self { key: c.id.into(), title: c.title.clone(), detail: c.detail.clone(), range: c.range.clone(), confidence: Some(c.confidence), buttons }
    }

    fn differs(&self, o: &Card) -> bool {
        self.key != o.key || self.title != o.title || self.detail != o.detail || self.range != o.range || self.confidence != o.confidence || format!("{:?}", self.buttons) != format!("{:?}", o.buttons)
    }
}

/// What running the program would answer, beside what the file alone allows.
fn by_running(doc: &Doc, c: &Insight) -> Option<(String, Action, bool)> {
    let image = doc.image.as_ref().filter(|i| i.build.is_some() && matches!(i.arch, Arch::X86 | Arch::X64))?;
    match c.id {
        "survey.packer" | "survey.packed" => Some(("Run to new code".into(), Action::Probe(Probe::RunToNew), false)),
        // The loop could be undone here already, but the program knows better what it does with it.
        "code.xorloop" if !matches!(c.action, Some((_, Suggestion::Probe(_)))) => {
            let end = c.range.as_ref()?.end;
            doc.insn_at(end - 1).filter(|i| i.flow == Flow::Cond && i.offset + i.len == end)?;
            Some(("Run past it".into(), Action::Probe(Probe::RunPast(image.offset_to_va(end)?)), false))
        }
        _ => None,
    }
}

/// What a function was always called with, when nobody has said what it takes.
fn seen_sig(doc: &Doc) -> Option<Card> {
    let image = doc.image.as_ref()?;
    let at = doc.va(doc.view.cursor)?;
    let (&va, sig) = doc.know.sigs.range(..=at).next_back().filter(|(_, s)| s.origin == Origin::Seen)?;
    // Not once another function has begun, as far as anybody knows.
    let starts = &doc.know.starts;
    let next = starts.get(starts.partition_point(|s| *s <= va)).copied().into_iter().chain(image.named_from(va + 1).next()).min();
    if next.is_some_and(|n| n <= at) || !image.section_of(at).is_some_and(|s| s.exec) {
        return None;
    }
    let word = |f: &Form| match f {
        Form::Text => "text",
        Form::Wide => "wide text",
        Form::Handle => "a handle",
        Form::Number => "a small number",
        _ => "",
    };
    let args = sig.params.iter().map(|p| (p.name.clone(), word(&p.form))).chain([("result".to_string(), word(&sig.ret))]);
    let said: Vec<String> = args.filter(|a| !a.1.is_empty()).map(|(n, w)| capital(&format!("{n}: always {w} so far"))).collect();
    let start = image.va_to_offset(va)?;
    Some(Card {
        key: format!("seen {va:X}"),
        title: format!("What {} was called with", sig.name),
        detail: said.join("\n"),
        range: Some(start..start + 1),
        confidence: None,
        buttons: vec![("Keep".into(), Action::SetProto(va, prototype(sig)), true)],
    })
}

/// A signature as C, for the user to go on from. What nobody knows has the size of a pointer.
fn prototype(s: &Sig) -> String {
    let ty = |f: &Form| match f {
        Form::Text => "char *",
        Form::Wide => "wchar_t *",
        Form::Handle => "HANDLE ",
        Form::Number => "int ",
        _ => "uintptr_t ",
    };
    let name: String = s.name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '_' | ':' | '~') { c } else { '_' }).collect();
    let params: Vec<String> = s.params.iter().map(|p| format!("{}{}", ty(&p.form), p.name.replace(' ', ""))).collect();
    format!("{}{name}({})", ty(&s.ret), if params.is_empty() { "void".into() } else { params.join(", ") })
}

/// Everything there is to say about the cursor, best first: what is known, then
/// guesses about types and other observations by how sure they are.
fn gather(doc: &Doc) -> Vec<Card> {
    let at = doc.view.cursor;
    let mut out: Vec<Card> = doc.insights.iter().map(|c| Card::insight(doc, c)).collect();
    let around = doc.know.marks.at(at);
    let sure = around.last().filter(|m| m.origin > Origin::Guess);
    if sure.is_none() {
        for m in types::guesses(doc) {
            let name = read::name(&m.ty);
            // The same observation may have been made about the bytes and about the type.
            let short = name.to_lowercase();
            let twin = out.iter().position(|c| c.range.as_ref() == Some(&m.range) && c.title.to_lowercase().contains(&short));
            if let Some(i) = twin {
                out.remove(i);
            }
            let detail = if m.why.is_empty() { read::value(&doc.env(), &m.ty, m.range.start) } else { capital(&m.why) };
            out.push(Card {
                key: format!("type {name}"),
                title: name,
                detail,
                range: Some(m.range.clone()),
                confidence: Some(m.confidence),
                buttons: vec![("Keep".into(), types::keep(&m), true), ("Not this".into(), Action::ClearType(m.range.start), false)],
            });
        }
    }
    out.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap_or(std::cmp::Ordering::Equal));
    if let Some(m) = sure {
        let ty = read::name(&m.ty);
        // The number of a byte in a text or a table of plain values says nothing about it.
        let place = read::place(&doc.know.types, &m.ty, m.range.start, at).filter(|p| p.path.contains('.') || !p.path.is_empty() && !p.path.starts_with('['));
        let title = place.as_ref().map_or_else(|| types::title(m), |p| p.path.clone());
        let value = place.as_ref().map_or_else(|| read::value(&doc.env(), &m.ty, m.range.start), |p| read::value_in(&doc.env(), p));
        let detail = match (title == ty, value.is_empty()) {
            (true, _) => value,
            (false, true) => format!("In {ty}"),
            (false, false) => format!("In {ty}: {value}"),
        };
        let mut element = &m.ty;
        while let Type::Array(of, _) = element {
            element = of;
        }
        let fields = matches!(element, Type::Named(_)).then(|| ("Show all fields".into(), Action::Reveal(View::Types), false));
        // Bytes known only to be bytes are worth a card if there is nothing better to say.
        if title != ty || !ty.starts_with("hex8[") || out.is_empty() {
            out.insert(0, Card { key: "known".into(), title, detail, range: Some(place.map_or(m.range.clone(), |p| p.range)), confidence: None, buttons: fields.into_iter().collect() });
        }
    }
    out.extend(seen_sig(doc));
    out
}

#[derive(Clone, Default)]
struct Shown {
    cards: Arc<Vec<Card>>,
    cursor: u64,
    moved_at: f64,
    all: bool,
}

pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    if doc.is_empty() {
        empty(ui, ph::SPARKLE, "No bytes to read", "This file is empty.");
        return;
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut chips = offers::now(&look.on(doc), look.story);
        chips.retain(|c| !(look.learn.on && matches!(c.act, Action::Probe(Probe::Learn))));
        if !chips.is_empty() {
            heading(ui, "At this stop", |_| {});
            // One below the other: they are sentences, and the panel is narrow.
            for c in chips {
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(PAD);
                    if chip(ui, &c.label, false, "").clicked() {
                        actions.push(c.act);
                    }
                });
            }
            ui.add_space(4.0);
        }
        live(ui, doc, actions);
        let model = doc.model.clone();
        heading(ui, "Whole file", |_| {});
        match &model {
            None => note(ui, "Surveying the file…", FAINT()),
            Some(m) if m.insights.is_empty() => note(ui, "Nothing unusual stands out.", FAINT()),
            Some(m) => {
                for (i, c) in m.insights.iter().enumerate() {
                    card(ui, &Card::insight(doc, c), panes::id(("file-card", doc.id, i)), doc, actions);
                }
            }
        }
        embedded(ui, doc, actions);
        if let Some(m) = model.filter(|m| !m.regions.is_empty()) {
            heading(ui, "Regions", |ui| {
                text_right(ui, ui.max_rect().right_center(), &commas(m.regions.len() as u64), theme::ui(11.0), FAINT());
            });
            regions(ui, &m.regions, &mut doc.view, actions);
        }
        ui.add_space(16.0);
    });
}

fn live(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    let key = panes::id(("live-insights", doc.id));
    let now = ui.input(|i| i.time);
    let mut s: Shown = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    if s.cursor != doc.view.cursor {
        (s.cursor, s.moved_at) = (doc.view.cursor, now);
    }
    let fresh = gather(doc);
    let same = s.cards.iter().map(|c| &c.key).eq(fresh.iter().map(|c| &c.key));
    let rested = now - s.moved_at >= REST;
    // The same findings may update freely. A different set waits for the cursor to rest,
    // so holding an arrow key does not make the panel flicker.
    if same || rested {
        if !same || s.cards.iter().zip(&fresh).any(|(a, b)| a.differs(b)) {
            s.cards = Arc::new(fresh);
        }
    } else {
        ui.ctx().request_repaint_after_secs(REST as f32);
    }

    let selected = doc.view.anchor.is_some();
    heading(ui, if selected { "In this selection" } else { "At the cursor" }, |_| {});
    // Measure the content, then let the space it takes glide to that height.
    let top = ui.cursor().min;
    let width = ui.available_width();
    let height = anim::smooth(ui.ctx(), key.with("height"), ui.data(|d| d.get_temp::<f32>(key.with("natural"))).unwrap_or(24.0), 22.0);
    let area = Rect::from_min_size(top, vec2(width, height));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("live").max_rect(Rect::from_min_size(top, vec2(width, f32::INFINITY))));
    child.shrink_clip_rect(area.expand2(vec2(4.0, 0.0)));
    if s.cards.is_empty() {
        note(&mut child, "Nothing stands out here.", FAINT());
    }
    let cards = s.cards.clone();
    let n = if s.all { cards.len() } else { cards.len().min(FEW) };
    for c in &cards[..n] {
        card(&mut child, c, key.with(&c.key), doc, actions);
    }
    if cards.len() > FEW {
        child.horizontal(|ui| {
            ui.add_space(PAD);
            let label = if s.all { "Show fewer".into() } else { format!("Show {} more", cards.len() - FEW) };
            if link(ui, &label, false).clicked() {
                s.all = !s.all;
            }
        });
    }
    let natural = child.min_rect().height();
    if (natural - ui.data(|d| d.get_temp::<f32>(key.with("natural"))).unwrap_or(0.0)).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key.with("natural"), natural));
        ui.ctx().request_repaint();
    }
    ui.allocate_rect(area, Sense::hover());
    ui.data_mut(|d| d.insert_temp(key, s));
}

/// A confidence in words, and as bars out of three.
pub fn sureness(c: f32) -> (&'static str, usize) {
    if c >= 0.85 {
        ("Very likely", 3)
    } else if c >= 0.6 {
        ("Likely", 2)
    } else {
        ("Possible", 1)
    }
}

/// Three rising bars, like signal strength, with their bottom right corner at `at`.
pub fn bars(p: &egui::Painter, at: egui::Pos2, lit: usize) {
    for i in 0..3 {
        let h = 4.0 + i as f32 * 3.0;
        let bar = Rect::from_min_size(pos2(at.x - 13.0 + i as f32 * 5.0, at.y - h), vec2(3.0, h));
        p.rect_filled(bar, 1.0, if i < lit { DIM() } else { LINE_STRONG() });
    }
}

fn card(ui: &mut Ui, c: &Card, id: Id, doc: &mut Doc, actions: &mut Vec<Action>) {
    let width = ui.available_width() - 2.0 * PAD;
    let title = galley(ui, &c.title, medium(12.5), TEXT(), width - 34.0);
    let mut job = LayoutJob::simple(c.detail.clone(), theme::ui(12.0), DIM(), width);
    job.wrap = TextWrapping { max_width: width, max_rows: 3, ..Default::default() };
    let detail = ui.painter().layout_job(job);
    let action_height = if c.buttons.is_empty() { 0.0 } else { 24.0 };
    let body = if c.detail.is_empty() { 0.0 } else { detail.size().y + 2.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0 + title.size().y + body + action_height + 8.0), Sense::click());
    let (word, lit) = c.confidence.map_or(("Known", 0), sureness);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}. {word}", c.title)));

    let seen = anim::toggle(ui.ctx(), id.with("in"), true, 0.18);
    let h = anim::hover(ui.ctx(), id, ui.rect_contains_pointer(rect));
    let fg = ui.painter().clone();
    let mut p = fg.clone();
    p.multiply_opacity(seen);
    p.rect_filled(rect, 6.0, fade(HOVER(), h));
    let (l, r) = (rect.left() + PAD, rect.right() - PAD);
    let mut y = rect.top() + 8.0;
    // The word behind the bars is there on hover.
    if c.confidence.is_some() {
        bars(&p, pos2(r, y + 12.0), lit);
    }
    p.galley(pos2(l, y), title.clone(), TEXT());
    y += title.size().y + 2.0;
    if !c.detail.is_empty() {
        p.galley(pos2(l, y), detail.clone(), DIM());
        y += detail.size().y;
    }
    if !c.buttons.is_empty() {
        let slot = Rect::from_min_size(pos2(l, y + 2.0), vec2(r - l, 22.0));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(slot).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.multiply_opacity(seen);
        child.spacing_mut().item_spacing.x = 16.0;
        for (label, action, main) in &c.buttons {
            if link(&mut child, label, *main).clicked() {
                actions.push(action.clone());
            }
        }
    }
    if let Some(range) = &c.range {
        if ui.rect_contains_pointer(rect) {
            doc.view.highlight = Some(range.clone());
        }
        if resp.clicked() {
            actions.push(Action::Select(range.clone()));
        }
    }
    if let Some(sure) = c.confidence {
        resp.on_hover_text(format!("{word}, {:.0}% sure", sure * 100.0));
    }
}

fn embedded(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    let running = doc.scan_job.as_ref().map(|j| j.token.progress());
    let has = doc.findings.is_some();
    let mut start = false;
    heading(ui, "Embedded files and cryptography", |ui| {
        if has && running.is_none() && link(ui, "Scan again", false).clicked() {
            start = true;
        }
    });
    if running.is_some() {
        activity(ui, running);
    }
    match &doc.findings {
        None if running.is_none() => {
            note(ui, "Look for files inside this one, and tables used by AES, SHA, CRC32 and others.", FAINT());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(PAD);
                start |= button(ui, "Scan file", Tone::Quiet).clicked();
            });
        }
        None => note(ui, "Scanning…", FAINT()),
        Some(f) if f.is_empty() => note(ui, "No embedded files or known constants found.", FAINT()),
        Some(f) => {
            let view = &mut doc.view;
            inline_rows(ui, "findings", 26.0, f.len(), |ui, i| {
                let x = &f[i];
                let r = x.offset..x.offset + x.len;
                let (rect, resp) = named_row(ui, 26.0, r.contains(&view.cursor), x.name);
                let y = rect.center().y;
                ui.painter().text(pos2(rect.left() + PAD, y), Align2::LEFT_CENTER, if x.crypto { ph::KEY } else { ph::FILE }, icon(14.0), FAINT());
                let edge = text_right(ui, pos2(rect.right() - PAD, y), &format!("{:X}", x.offset), mono(11.0), DIM());
                text_at(ui, pos2(rect.left() + PAD + 22.0, y), x.name, theme::ui(12.5), TEXT(), edge - rect.left() - PAD - 30.0);
                span(&resp, r.clone(), view);
                if resp.clicked() {
                    actions.push(Action::Select(r));
                }
            });
        }
    }
    if start {
        let snap = doc.buffer.snapshot();
        doc.scan_job = Some(Job::spawn(Doc::wake(ui.ctx()), move |t| scan::scan(&snap, t)));
    }
}
