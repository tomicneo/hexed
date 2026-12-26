//! What the file is: format, mitigations, headers and sections, what stands out in it and what is hidden inside.
//! In the memory of a running program the same of the module at the cursor.
use super::{cards, common::*, types};
use crate::{
    dbg::{Module, RegionKind, View, live::Layout},
    re::{
        image::{Image, Section},
        types::{Origin, read},
    },
    ui::{
        anim,
        doc::{Action, Doc},
        look::Look,
        panes::{self, View as Pane},
        settings::Settings,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{Align2, Rect, Role, ScrollArea, Sense, Ui, WidgetInfo, pos2, vec2};
use std::{ops::Range, sync::Arc};

/// More of them would be all that one sees of the panel, so they begin folded.
const MANY: usize = 200;

/// The program that is described: that of the file, or in the memory of a running one a module of it, whose
/// file says what it consists of.
struct About {
    image: Arc<Image>,
    loaded: Option<Loaded>,
}

struct Loaded {
    module: Module,
    layout: Arc<Layout>,
}

impl About {
    /// Where an address of the image is now.
    fn va(&self, va: u64) -> u64 {
        self.loaded.as_ref().map_or(va, |l| va.wrapping_sub(self.image.base).wrapping_add(l.module.base))
    }

    /// Where bytes at an address of the image are in the document, if they are.
    fn span(&self, va: u64, len: u64) -> Option<Range<u64>> {
        let l = self.loaded.as_ref()?;
        let start = l.layout.offset(self.va(va))?;
        let last = l.layout.offset(self.va(va).checked_add(len.max(1) - 1)?).filter(|e| *e >= start);
        Some(start..last.unwrap_or(start) + 1)
    }

    /// Where a range of its file is in the document. Not all of a file is loaded.
    fn place(&self, r: &Range<u64>) -> Option<Range<u64>> {
        if self.loaded.is_none() { Some(r.clone()) } else { self.span(self.image.offset_to_va(r.start)?, r.end - r.start) }
    }

    fn section(&self, s: &Section) -> Option<Range<u64>> {
        if self.loaded.is_none() { (s.size > 0).then(|| s.range()) } else { self.span(s.va, s.vsize) }
    }
}

pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    if let Some(live) = &doc.live {
        let layout = live.layout.clone();
        // The newest view knows what is loaded, whatever moment is shown.
        let Some(view) = look.now else { return note(ui, "The program is gone.", FAINT()) };
        return running(ui, doc, view, &layout, actions);
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        match doc.image.clone() {
            Some(image) => {
                identity(ui, &image, None);
                program(ui, doc, &About { image, loaded: None }, actions);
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

/// The module at the cursor, or the program itself where the cursor is in none.
fn running(ui: &mut Ui, doc: &mut Doc, view: &View, layout: &Arc<Layout>, actions: &mut Vec<Action>) {
    let here = layout.address(doc.view.cursor).and_then(|va| view.module_at(va));
    let module = here.or(view.main()).cloned();
    let image = module.as_ref().and_then(|m| doc.live.as_ref()?.files(view).find(|f| f.0.base == m.base).map(|f| f.1.image.clone()));
    // Each module keeps its place in the list: a step into another one and back is what happens all the time.
    ScrollArea::vertical().id_salt(("module", module.as_ref().map(|m| m.base))).auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if here.is_none()
            && let Some(r) = layout.region(doc.view.cursor)
        {
            let what = match r.kind {
                RegionKind::Stack => "In the stack",
                RegionKind::Heap => "In the heap",
                RegionKind::Mapped => "In a mapped file",
                _ => "In memory of the program",
            };
            note(ui, &format!("{what}, {:X} to {:X}", r.range.start, r.range.end), DIM());
            ui.add_space(6.0);
        }
        let Some(module) = module else {
            note(ui, "No module is loaded yet.", FAINT());
            all_memory(ui, view, actions);
            return cards::embedded(ui, doc, actions);
        };
        match image {
            Some(image) => {
                identity(ui, &image, Some(&module));
                program(ui, doc, &About { image, loaded: Some(Loaded { module, layout: layout.clone() }) }, actions);
            }
            None => {
                name(ui, &module.name, "");
                fact(ui, "Loaded at", &format!("{:X}", module.base), true, false);
                fact(ui, "Size", &size(module.size), false, false);
                ui.add_space(4.0);
                let reading = doc.live.as_ref().is_some_and(|l| l.learning());
                note(ui, if reading { "Reading its file…" } else { "Its file cannot be read, so its parts are not known." }, FAINT());
                all_memory(ui, view, actions);
                cards::embedded(ui, doc, actions);
            }
        }
        ui.add_space(16.0);
    });
}

fn all_memory(ui: &mut Ui, view: &View, actions: &mut Vec<Action>) {
    heading(ui, "Memory", |ui| memory_link(ui, view.regions.len(), actions));
}

fn memory_link(ui: &mut Ui, regions: usize, actions: &mut Vec<Action>) {
    if link(ui, &format!("All memory, {}", plural(regions as u64, "region", "regions")), false).on_hover_text("Every region of the program, in Memory").clicked() {
        actions.push(Action::Reveal(Pane::Memory));
    }
}

/// Everything below the name of a program: what stands out first, what there is most of last.
fn program(ui: &mut Ui, doc: &mut Doc, about: &About, actions: &mut Vec<Action>) {
    let img = &about.image;
    if let Some(entry) = img.entry {
        let at = if about.loaded.is_some() { about.span(entry, 1).map(|r| r.start) } else { img.va_to_offset(entry) };
        if let Some(offset) = at {
            let (rect, resp) = named_row(ui, 26.0, doc.view.cursor == offset, "Entry point");
            let y = rect.center().y;
            text_at(ui, pos2(rect.left() + PAD, y), "Entry point", theme::ui(12.5), TEXT(), 120.0);
            text_right(ui, pos2(rect.right() - PAD, y), &format!("{:X}", about.va(entry)), mono(11.5), LINK());
            span(&resp, offset..offset + 1, &mut doc.view);
            if resp.clicked() {
                actions.push(Action::Goto(offset));
            }
        }
    }
    cards::findings(ui, doc, actions);
    if !img.regions.is_empty() {
        heading(ui, "Headers and extras", |_| {});
        for r in &img.regions {
            let place = about.place(&r.range);
            let chosen = place.as_ref().is_some_and(|p| p.contains(&doc.view.cursor));
            let (rect, resp) = named_row(ui, 25.0, chosen, &r.name);
            let y = rect.center().y;
            let start = if about.loaded.is_some() { img.offset_to_va(r.range.start).map(|va| about.va(va)) } else { Some(r.range.start) };
            let at = columns(ui, rect, y, start.filter(|_| place.is_some()), r.range.end - r.range.start, chosen);
            text_at(ui, pos2(rect.left() + PAD, y), &r.name, theme::ui(12.5), if place.is_some() { TEXT() } else { faint(false) }, at - rect.left() - PAD - 8.0);
            match place {
                Some(place) => {
                    span(&resp, place.clone(), &mut doc.view);
                    if resp.clicked() {
                        actions.push(Action::Select(place));
                    }
                }
                None => _ = resp.on_hover_text("Only in the file, not in memory"),
            }
        }
    }
    sections(ui, doc, about, actions);
    cards::embedded(ui, doc, actions);
    if let Some(m) = doc.model.clone().filter(|m| !m.regions.is_empty())
        && folding(ui, "Regions", m.regions.len(), false)
    {
        regions(ui, &m.regions, &mut doc.view, actions);
    }
    structures(ui, doc, about, actions);
}

/// For what matters less, which must still be read on the ground of a row that is chosen.
fn faint(chosen: bool) -> eframe::egui::Color32 {
    if chosen { mix(FAINT(), DIM(), 0.6) } else { FAINT() }
}

/// Right-aligned offset and size columns; returns where they begin.
fn columns(ui: &Ui, rect: Rect, y: f32, start: Option<u64>, len: u64, chosen: bool) -> f32 {
    text_right(ui, pos2(rect.right() - PAD, y), &size(len), theme::ui(11.0), faint(chosen));
    let right = pos2(rect.right() - PAD - 58.0, y);
    start.map_or(right.x, |s| text_right(ui, right, &format!("{s:X}"), mono(11.0), DIM()))
}

/// The line that says what all of this is.
fn name(ui: &mut Ui, name: &str, kind: &str) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let y = rect.center().y;
    let right = if kind.is_empty() { rect.right() - PAD } else { text_right(ui, pos2(rect.right() - PAD, y + 1.0), kind, theme::ui(12.0), DIM()) - 10.0 };
    let g = galley(ui, name, medium(17.0), TEXT(), right - rect.left() - PAD);
    ui.painter().galley(pos2(rect.left() + PAD, y - g.size().y / 2.0), g, TEXT());
    resp.widget_info(|| WidgetInfo::labeled(Role::Heading, true, name));
}

/// `loaded` when it is a module of a running program.
fn identity(ui: &mut Ui, img: &Image, loaded: Option<&Module>) {
    match loaded {
        Some(m) => {
            name(ui, &m.name, &format!("{} {}", img.format, img.arch.label()));
            fact(ui, "Loaded at", &format!("{:X}", m.base), true, false);
        }
        None => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let y = rect.center().y;
            let x = text_at(ui, pos2(rect.left() + PAD, y), img.format, medium(17.0), TEXT(), 160.0);
            text_at(ui, pos2(x + 8.0, y + 1.0), img.arch.label(), theme::ui(14.0), DIM(), 80.0);
        }
    }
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

fn sections(ui: &mut Ui, doc: &mut Doc, about: &About, actions: &mut Vec<Action>) {
    // The PE header pseudo-section repeats what the headers above already show.
    let list: Vec<_> = about.image.sections.iter().filter(|s| s.name != "headers").collect();
    heading(ui, "Sections", |ui| match &about.loaded {
        // Beside the title, as there can be a lot below.
        Some(l) => memory_link(ui, l.layout.parts().len(), actions),
        None => _ = text_right(ui, ui.max_rect().right_center(), &commas(list.len() as u64), theme::ui(11.0), FAINT()),
    });
    if list.is_empty() {
        note(ui, "This file has no sections.", FAINT());
    }
    for s in list {
        let place = about.section(s);
        let there = place.is_some();
        let chosen = place.as_ref().is_some_and(|p| p.contains(&doc.view.cursor));
        let (rect, resp) = named_row(ui, 42.0, chosen, &s.name);
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let (a, b) = (rect.top() + 14.0, rect.top() + 29.0);
        let (l, r) = (rect.left() + PAD, rect.right() - PAD);
        let edge = text_right(ui, pos2(r, a), &size(if there && about.loaded.is_none() { s.size } else { s.vsize }), theme::ui(11.0), DIM());
        text_at(ui, pos2(l, a), &s.name, mono(12.5), if there { TEXT() } else { DIM() }, edge - l - 10.0);
        let x = text_at(ui, pos2(l, b), &format!("{:X}", if s.va != 0 { about.va(s.va) } else { s.offset }), mono(11.0), faint(chosen), 110.0);
        let mut x = x + 10.0;
        for (on, c) in [(s.read, "R"), (s.write, "W"), (s.exec, "X")] {
            ui.painter().text(pos2(x, b), Align2::LEFT_CENTER, if on { c } else { "·" }, mono(11.0), if on { DIM() } else { LINE_STRONG() });
            x += 8.0;
        }
        match place.clone().and_then(|p| mean_entropy(doc, p)) {
            Some(e) => entropy_hint(ui, resp.id, pos2(r, b), e, chosen),
            None if there => {}
            None => _ = text_right(ui, pos2(r, b), if about.loaded.is_some() { "cannot be read" } else { "not in file" }, theme::ui(11.0), faint(chosen)),
        }
        if let Some(p) = &place {
            span(&resp, p.clone(), &mut doc.view);
            if resp.clicked() {
                actions.push(Action::Goto(p.start));
            }
        }
        menu(&resp, |ui| {
            if let Some(p) = &place
                && menu_item(ui, ph::SELECTION_ALL, "Select section", "")
            {
                actions.push(Action::Select(p.clone()));
            }
            if menu_item(ui, ph::COPY, "Copy name", "") {
                actions.push(Action::CopyText(s.name.clone(), "Name copied"));
            }
            if menu_item(ui, ph::HASH, "Copy address", "") {
                actions.push(Action::CopyText(format!("{:X}", about.va(s.va)), "Address copied"));
            }
        });
    }
}

/// Structures found beyond the headers above, outermost only. Guesses are left to the cursor.
fn structures(ui: &mut Ui, doc: &mut Doc, about: &About, actions: &mut Vec<Action>) {
    let id = panes::id(("structures", doc.id));
    let know = doc.know.clone();
    let all = know.marks.all();
    // In memory only those of the module, which lies in one piece there.
    let within = about.loaded.as_ref().map(|l| {
        let from = |va: u64| l.layout.parts().iter().find(|p| p.1.range.start >= va).map_or(doc.len(), |p| p.0);
        from(l.module.base)..from(l.module.base.saturating_add(l.module.size))
    });
    let key = (doc.revision, within.clone());
    let list = match ui.data(|d| d.get_temp::<((u64, Option<Range<u64>>), Arc<Vec<u32>>)>(id)) {
        Some((k, l)) if k == key => l,
        _ => {
            let above: Vec<Range<u64>> = about.image.regions.iter().filter_map(|r| about.place(&r.range)).collect();
            let from = within.as_ref().map_or(0, |w| all.partition_point(|m| m.range.start < w.start));
            let mut end = 0;
            let mut out = vec![];
            for (i, m) in all.iter().enumerate().skip(from).take_while(|(_, m)| within.as_ref().is_none_or(|w| m.range.start < w.end)) {
                let outer = m.range.start >= end;
                end = end.max(m.range.end);
                if outer && m.origin > Origin::Guess && !above.contains(&m.range) {
                    out.push(i as u32);
                }
            }
            let l = Arc::new(out);
            ui.data_mut(|d| d.insert_temp(id, (key, l.clone())));
            l
        }
    };
    if list.is_empty() || !folding(ui, "Known structures", list.len(), list.len() <= MANY) {
        return;
    }
    inline_rows(ui, "structures", 25.0, list.len(), |ui, i| {
        let Some(m) = all.get(list[i] as usize) else { return };
        let name = types::title(m);
        let chosen = m.range.contains(&doc.view.cursor);
        let (rect, resp) = named_row(ui, 25.0, chosen, &name);
        let y = rect.center().y;
        // In memory everything goes by address.
        let start = doc.va(m.range.start).filter(|_| about.loaded.is_some()).unwrap_or(m.range.start);
        let at = columns(ui, rect, y, Some(start), m.range.end - m.range.start, chosen);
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
    let model = doc.model.clone().filter(|m| !m.regions.is_empty() || !m.insights.is_empty());
    if model.is_none() {
        ui.spacing_mut().item_spacing.y = 6.0;
        empty(ui, ph::FILE_DASHED, "No executable header", "PE, ELF and Mach-O are recognised. Other formats can be described in a few lines.");
    } else {
        ui.add_space(6.0);
        note(ui, "No executable header. Describe the format in a few lines, or start from the regions below.", DIM());
    }
    ui.add_space(8.0);
    let mut describe = |ui: &mut Ui| {
        if button(ui, "Describe the format with a template", Tone::Quiet).clicked() {
            types::open(ui.ctx(), types::View::Template);
            actions.push(Action::Reveal(Pane::Types));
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
    ui.spacing_mut().item_spacing.y = 0.0;
    cards::findings(ui, doc, actions);
    if let Some(m) = model.filter(|m| !m.regions.is_empty()) {
        // They are all there is to go by, so they come before what one has to ask for.
        if folding(ui, "Regions", m.regions.len(), true) {
            regions(ui, &m.regions, &mut doc.view, actions);
        }
    }
    if !doc.is_empty() {
        cards::embedded(ui, doc, actions);
    }
}
