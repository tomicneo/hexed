//! What stands out, said in cards: about the cursor for Types, and about the whole file for Structure.
use super::common::*;
use crate::{
    core::jobs::Job,
    re::{
        call::{Form, Sig},
        disasm::Flow,
        image::Arch,
        scan,
        smart::{Insight, Probe, Suggestion},
        types::{Mark, Origin, read},
    },
    ui::{
        anim,
        doc::{Action, Doc},
        panes,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{
    self, Align2, Id, Rect, Role, ScrollArea, Sense, Ui, WidgetInfo, pos2,
    text::{Galley, LayoutJob, TextWrapping},
    vec2,
};
use std::{ops::Range, sync::Arc};

/// Cards shown before the rest are offered behind a link: where nothing else has something to say, and above
/// the fields of a type.
const FEW: usize = 4;
const BESIDE: usize = 2;
/// The height of the link to the others.
const MORE: f32 = 22.0;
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

/// Whether a text has a name in it as a word of its own, not as `int` is in `pointer`.
fn names(text: &str, name: &str) -> bool {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    text.match_indices(name).any(|(i, n)| !part(text[..i].chars().next_back()) && !part(text[i + n.len()..].chars().next()))
}

/// What there is to say about the cursor or the selection beside the types: what a function was called with,
/// then what stands out, by how sure that is.
fn gather(doc: &Doc) -> Vec<Card> {
    let known = doc.know.marks.at(doc.view.cursor);
    let around: Vec<&Mark> = known.iter().copied().chain(&doc.guesses).collect();
    // What was noticed about the type of these very bytes is said where that type is.
    let twin = |c: &Insight| around.iter().any(|m| c.range.as_ref() == Some(&m.range) && names(&c.title.to_lowercase(), &read::name(&m.ty).to_lowercase()));
    let mut out: Vec<Card> = doc.insights.iter().filter(|c| !twin(c)).map(|c| Card::insight(doc, c)).collect();
    out.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap_or(std::cmp::Ordering::Equal));
    seen_sig(doc).into_iter().chain(out).collect()
}

#[derive(Clone, Default)]
struct Shown {
    cards: Arc<Vec<Card>>,
    cursor: u64,
    moved_at: f64,
    all: bool,
}

/// The cards about the cursor. `keep` is the room that what comes below them needs, or nothing where they can
/// have all of it. Returns whether there are any.
pub fn noticed(ui: &mut Ui, doc: &mut Doc, keep: Option<f32>, actions: &mut Vec<Action>) -> bool {
    let key = panes::id(("noticed", doc.id));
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

    let cards = s.cards.clone();
    let width = ui.available_width();
    let room = keep.map_or(f32::INFINITY, |k| ui.available_height() - k);
    let some = match keep {
        None => cards.len().min(FEW),
        // Whole ones only, and with room for the link to the others.
        Some(_) => {
            let mut left = room - MORE;
            cards.iter().take(BESIDE).take_while(|c| { left -= Laid::new(ui, c, width).height; left >= 0.0 }).count()
        }
    };
    let n = if s.all { cards.len() } else { some };
    // Measure the content, then let the space it takes glide to that height.
    let top = ui.cursor().min;
    let natural = ui.data(|d| d.get_temp::<f32>(key.with("natural"))).unwrap_or(0.0);
    let height = anim::smooth(ui.ctx(), key.with("height"), natural, 22.0);
    let area = Rect::from_min_size(top, vec2(width, height));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("noticed").max_rect(Rect::from_min_size(top, vec2(width, f32::INFINITY))));
    child.shrink_clip_rect(area.expand2(vec2(4.0, 0.0)));
    let mut turned = false;
    child.spacing_mut().item_spacing.y = 0.0;
    let mut all = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for c in &cards[..n] {
            card(ui, c, key.with(&c.key), doc, actions);
        }
    };
    if s.all && keep.is_some() {
        // All of them can take some of the room of what is below, but never all of it.
        let most = room.max(ui.available_height() * 0.5) - MORE;
        ScrollArea::vertical().id_salt("noticed-all").max_height(most).auto_shrink([false, true]).show(&mut child, all);
    } else {
        all(&mut child);
    }
    // Below what scrolls, where the way back is always at hand.
    if cards.len() > some {
        child.horizontal(|ui| {
            ui.add_space(PAD);
            ui.set_height(MORE);
            let label = if s.all { "Show fewer".into() } else { format!("Show {} more", cards.len() - n) };
            turned = link(ui, &label, false).clicked();
        });
    }
    let wanted = if cards.is_empty() { 0.0 } else { child.min_rect().height() };
    if (wanted - natural).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key.with("natural"), wanted));
        ui.ctx().request_repaint();
    }
    ui.allocate_rect(area, Sense::hover());
    s.all ^= turned;
    ui.data_mut(|d| d.insert_temp(key, s));
    !cards.is_empty()
}

/// What stands out in the whole file, if anything does.
pub fn findings(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    let Some(m) = doc.model.clone().filter(|m| !m.insights.is_empty()) else { return };
    heading(ui, "Findings", |_| {});
    for (i, c) in m.insights.iter().enumerate() {
        card(ui, &Card::insight(doc, c), panes::id(("file-card", doc.id, i)), doc, actions);
    }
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

/// The texts of a card at some width, and how high it is with them.
struct Laid {
    title: Arc<Galley>,
    detail: Arc<Galley>,
    height: f32,
}

impl Laid {
    fn new(ui: &Ui, c: &Card, width: f32) -> Self {
        let width = width - 2.0 * PAD;
        let title = galley(ui, &c.title, medium(12.5), TEXT(), width - 34.0);
        let mut job = LayoutJob::simple(c.detail.clone(), theme::ui(12.0), DIM(), width);
        job.wrap = TextWrapping { max_width: width, max_rows: 3, ..Default::default() };
        let detail = ui.painter().layout_job(job);
        let links = if c.buttons.is_empty() { 0.0 } else { 24.0 };
        let body = if c.detail.is_empty() { 0.0 } else { detail.size().y + 2.0 };
        let height = 8.0 + title.size().y + body + links + 8.0;
        Self { title, detail, height }
    }
}

fn card(ui: &mut Ui, c: &Card, id: Id, doc: &mut Doc, actions: &mut Vec<Action>) {
    let Laid { title, detail, height } = Laid::new(ui, c, ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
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

/// Files inside this one and tables of ciphers, once somebody asks for them.
pub fn embedded(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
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
            let inside = if doc.live.is_some() { "in the memory of the program" } else { "inside this one" };
            note(ui, &format!("Look for files {inside}, and tables used by AES, SHA, CRC32 and others."), FAINT());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(PAD);
                start |= button(ui, if doc.live.is_some() { "Scan memory" } else { "Scan file" }, Tone::Quiet).clicked();
            });
        }
        None => note(ui, "Scanning…", FAINT()),
        Some(f) if f.is_empty() => note(ui, "No embedded files or known constants found.", FAINT()),
        Some(f) => {
            let places: Vec<u64> = f.iter().map(|x| doc.va(x.offset).filter(|_| doc.live.is_some()).unwrap_or(x.offset)).collect();
            let view = &mut doc.view;
            inline_rows(ui, "findings", 26.0, f.len(), |ui, i| {
                let x = &f[i];
                let r = x.offset..x.offset + x.len;
                let (rect, resp) = named_row(ui, 26.0, r.contains(&view.cursor), x.name);
                let y = rect.center().y;
                ui.painter().text(pos2(rect.left() + PAD, y), Align2::LEFT_CENTER, if x.crypto { ph::KEY } else { ph::FILE }, icon(14.0), FAINT());
                let edge = text_right(ui, pos2(rect.right() - PAD, y), &format!("{:X}", places[i]), mono(11.0), DIM());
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
