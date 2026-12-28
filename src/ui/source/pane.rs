//! The two kinds of pages, with what stands beside their lines and what the pointer does there.
use super::{
    find,
    follow::{Goal, Nothing, Offer, Page, Plain, Shape, Sheet, Shown, Stop},
    keys::{self, Stands},
    points,
    text::{self, Arrow, Beside, Dot, Eye, Value, Zone},
    values::{self, Card, Here, Tip},
};
use crate::{
    dbg::moment::When,
    re::{
        source::{Code, From, Place, Text},
        types::{Type, read},
    },
    ui::{
        anim,
        app::App,
        commands::Cmd,
        doc::{Action, Doc},
        look::Phase,
        menus::{self, Menu, Table},
        moment,
        panels::types,
        panes::{View, zoom},
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{self, Align, Align2, Color32, Id, Layout, Pos2, Rect, Response, Role, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use std::{ops::Range, sync::Arc};

pub(super) const GLOW: f64 = 0.7;

pub(super) fn show(app: &mut App, ui: &mut Ui, id: Id, s: &mut Shown, stop: Option<Stop>, actions: &mut Vec<Action>) {
    if let (Some(stop), Some(m)) = (&stop, &app.debug.told.moment)
        && m.when == When::Now
    {
        s.cells.stopped(stop.stop, ui.input(|i| i.time));
    }
    if let Some(text) = s.page.text().filter(|_| s.find.is_some() && !s.writing).cloned() {
        find::row(app, ui, id, &mut s.find, &mut s.eye, &text, "Find in this file");
    }
    match s.page.clone() {
        Page::Nothing(n) => nothing(ui, id, &n, actions),
        Page::Shape(_) if s.writing => {
            let area = ui.available_rect_before_wrap().shrink2(vec2(8.0, 4.0));
            let mut inner = ui.new_child(UiBuilder::new().max_rect(area));
            types::yours(&mut inner, &mut app.docs[app.active], actions);
        }
        Page::Shape(shape) => definition(app, ui, id, s, &shape, actions),
        Page::Sheet(sheet) => code(app, ui, id, s, &sheet, stop, actions),
        Page::Plain(p) => plain(app, ui, id, s, &p, actions),
    }
}

pub(super) fn nothing(ui: &mut Ui, id: Id, n: &Nothing, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    let resp = ui.interact(area, id, Sense::click());
    if resp.clicked() {
        resp.request_focus();
    }
    if n.title.is_empty() {
        return;
    }
    let mut ui = ui.new_child(UiBuilder::new().max_rect(area.shrink2(vec2(14.0, 0.0))));
    ui.add_space((area.height() * 0.28 - 20.0).clamp(4.0, 120.0));
    ui.vertical_centered(|ui| {
        if area.height() > 200.0 {
            ui.label(egui::RichText::new(ph::FILE_CODE).font(theme::icon(30.0)).color(LINE_STRONG()));
            ui.add_space(4.0);
        }
        ui.set_max_width(360.0);
        ui.label(egui::RichText::new(&n.title).font(medium(13.0)).color(DIM()));
        for (i, line) in n.body.lines().enumerate() {
            let path = i == 0 && n.body.contains('\n');
            ui.label(egui::RichText::new(line).font(if path { mono(11.0) } else { theme::ui(12.0) }).color(FAINT()));
        }
        for o in &n.offers {
            ui.add_space(6.0);
            let (label, act) = match o {
                Offer::Symbols => ("Load symbols…".to_string(), Action::Run(Cmd::LoadSymbols)),
                Offer::Find(file) => ("Find it…".into(), Action::FindSource(file.clone())),
                Offer::Caller(n, line) => (format!("Show the caller, {line}"), Action::PickCall(*n)),
            };
            if button(ui, &label, Tone::Quiet).clicked() {
                actions.push(act);
            }
        }
    });
}

/// A row above the text. What is drawn after it has the rest.
pub(super) fn strip(ui: &mut Ui) -> Ui {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, egui::Stroke::new(1.0, LINE()));
    ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(10.0, 0.0))).layout(Layout::left_to_right(Align::Center)))
}

fn changed(ui: &mut Ui) {
    said(ui, ph::WARNING, WARN(), mix(DIM(), WARN(), 0.4), "This file has changed since the program was built, lines may be off");
}

/// A line above the text.
fn said(ui: &mut Ui, glyph: &str, tint: Color32, color: Color32, text: &str) {
    let width = ui.available_width();
    let g = ui.painter().layout(text.into(), theme::ui(11.5), color, (width - 38.0).max(60.0));
    let (r, resp) = ui.allocate_exact_size(vec2(width, g.size().y + 10.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, glyph, icon(12.0), tint);
    ui.painter().galley(pos2(r.left() + 28.0, r.top() + 5.0), g, DIM());
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, egui::Stroke::new(1.0, LINE()));
}

fn is_changed(t: &Text) -> bool {
    matches!(t.from, From::File { changed: true, .. })
}

/// What a click in the text means, if it was one.
pub(super) fn clicked(resp: &Response, dragged: bool) -> bool {
    // Space counts as a click for egui, wherever the pointer is.
    resp.clicked_by(egui::PointerButton::Primary) && !dragged
}

/// The card of what the pointer rests on, or of what is at the caret where it was asked for by keyboard.
/// It stays while the pointer is on it, since there is more to open there. A click in the text puts it away
/// until the pointer goes elsewhere: it would cover the lines below, and take the next click for itself.
pub(super) fn card(ui: &Ui, resp: &Response, tip: &mut Option<Tip>, about: Option<Arc<Card>>, caret: Option<Rect>, actions: &mut Vec<Action>) {
    let ctx = ui.ctx();
    let (now, pointer) = ui.input(|i| (i.time, i.pointer.hover_pos()));
    let on_it = |t: &Tip| caret.is_none() && pointer.is_some_and(|p| t.rect.expand(6.0).contains(p));
    let clicked = resp.id.with("clicked");
    if resp.clicked() && let Some(p) = pointer {
        ctx.data_mut(|d| d.insert_temp(clicked, p));
        *tip = None;
    }
    let still = ctx.data(|d| d.get_temp::<Pos2>(clicked)).is_some_and(|at| pointer.is_some_and(|p| p.distance(at) < 4.0));
    if !still {
        ctx.data_mut(|d| d.remove::<Pos2>(clicked));
    }
    if !tip.as_ref().is_some_and(on_it) {
        let quiet = resp.is_pointer_button_down_on() || resp.context_menu_opened() || still && caret.is_none();
        let about = about.filter(|_| !quiet).zip(caret.or(pointer.map(|p| Rect::from_center_size(p, vec2(2.0, 16.0)))));
        match (about, &mut *tip) {
            (None, _) => *tip = None,
            (Some((c, _)), Some(t)) if Arc::ptr_eq(&c, &t.card) => {}
            // From one to the next nobody has to wait.
            (Some((c, at)), was) => {
                let at_once = caret.is_some() || was.as_ref().is_some_and(|t| t.rect.is_positive());
                *was = Some(Tip::new(c, at, if at_once { f64::MIN } else { now }));
            }
        }
    }
    let Some(tip) = tip else { return };
    let left = ctx.global_style().interaction.tooltip_delay as f64 - (now - tip.since);
    if left > 0.0 {
        return ctx.request_repaint_after_secs(left as f32 + 0.01);
    }
    let shown = zoom::steady(ctx, || egui::Tooltip::always_open(ctx.clone(), resp.layer_id, resp.id, tip.anchor).show(|ui| values::show(ui, tip)));
    if let Some(r) = shown {
        tip.rect = r.response.rect;
        actions.extend(r.inner);
    }
}

/// The menu of a text. Returns what was chosen of what only the caller knows.
pub(super) fn menu(ui: &Ui, resp: &Response, actions: &mut Vec<Action>, all: impl FnOnce(&Table) -> Menu) -> Option<usize> {
    zoom::steady(ui.ctx(), || egui::Popup::context_menu(resp).show(|ui| all(&Table::default()).show(ui, 270.0, actions))).and_then(|r| r.inner)
}

// ---------------------------------------------------------------- Definitions

fn definition(app: &mut App, ui: &mut Ui, id: Id, s: &mut Shown, shape: &Shape, actions: &mut Vec<Action>) {
    if is_changed(&shape.def.text) {
        changed(ui);
    }
    let doc = &mut app.docs[app.active];
    let (def, text) = (&shape.def, &shape.def.text);
    // The field at the cursor, wherever that is.
    let cursor = doc.newest().0;
    let here = shape.at.filter(|at| (*at..*at + def.size.max(1) as u64).contains(&cursor)).and_then(|at| {
        let p = read::place(&doc.know.types, &Type::Named(shape.ty.as_str().into()), at, cursor)?;
        def.field(&p.path, (cursor - at) as u32).map(|m| m.at.clone())
    });
    let glow = anim::decay(ui.ctx(), s.cells.since(), GLOW);
    let show_values = app.settings.source_values;
    let cells = &mut s.cells;
    let beside = |_: &mut Ui, lines: Range<u32>| -> Vec<Beside> {
        lines.map(|n| {
            let fields = || def.on(n);
            let values = match shape.at {
                Some(_) if show_values => cells.fields(doc, shape, n, glow),
                Some(_) => vec![],
                // hexed writes the offsets into the text itself.
                None if text.from == From::Written => vec![],
                None => {
                    let mut all: Vec<u32> = fields().map(|m| m.offset).collect();
                    all.dedup();
                    all.into_iter().map(|at| Value { text: format!("{at:X}h"), ..Default::default() }).collect()
                }
            };
            Beside {
                here: here.as_ref().filter(|h| h.line == n).map(|h| h.cols.clone()),
                idle: def.idle.iter().filter(|i| i.line == n).map(|i| i.cols.clone()).collect(),
                values,
                ..Default::default()
            }
        }).collect()
    };
    let touch = text::show(ui, id, text, &mut s.eye, None, def.fields.iter().map(|m| m.at.line), beside);
    let resp = &touch.resp;
    if resp.has_focus() {
        let was = keys::member(shape, &s.eye);
        keyboard(ui, id, text, &mut s.eye, actions);
        // As with a click: the bytes of the field are marked.
        let now = keys::member(shape, &s.eye).filter(|m| was != Some(m));
        s.chosen = now.and_then(|m| values::span(shape, m));
    }
    let under = touch.at.and_then(|(zone, n, col)| match zone {
        Zone::Text => def.under(n, col),
        _ => def.on(n).next(),
    });
    let peeks = s.eye.peek && resp.has_focus();
    let about = if peeks { keys::member(shape, &s.eye) } else { under.filter(|_| resp.hovered()) };
    let says = about.and_then(|m| {
        doc.view.highlight = values::span(shape, m);
        let key = (shape.at.unwrap_or(0), format!("{}+{}", m.path, m.offset));
        s.cells.card(key, || Some(values::about(doc, shape, m)))
    });
    card(ui, resp, &mut s.cells.tip, says, touch.caret.filter(|_| peeks), actions);
    // First, since the click that opens the field would close it again.
    typing(ui, doc, s, shape, touch.value, id, actions);
    let typed = if std::mem::take(&mut s.open) { keys::member(shape, &s.eye) } else { under.filter(|_| resp.double_clicked() && matches!(touch.at, Some((Zone::Value, ..)))) };
    if let Some((m, at)) = typed.zip(shape.at)
        && let Some(t) = types::spell(doc, &(m.ty.clone(), m.bits), at + m.offset as u64)
    {
        types::begin(ui, id.with("value"), &t);
        s.eye.caret = (m.at.line, m.at.cols.start);
        s.edit = Some((m.offset, m.size, t));
    } else if clicked(resp, touch.dragged) {
        if ui.input(|i| i.modifiers.command) {
            if let Some((_, n, col)) = touch.at {
                s.eye.caret = (n, col.min(text.line(n).len() as u32));
                actions.push(Action::Run(Cmd::Follow));
            }
        } else if let Some(r) = under.and_then(|m| values::span(shape, m)) {
            s.chosen = Some(r);
        }
    }
    let picked = menu(ui, resp, actions, |t| {
        let mut m = Menu { go: vec![t.row(Cmd::Definition)], know: vec![menus::own(ph::INFO, "Show what it holds", "Space", 0)], copy: vec![t.row(Cmd::Copy), t.row(Cmd::CopyOffset)], ..Default::default() };
        let siblings = shape.row.map_or([false; 2], |r| [r.nth > 0, r.nth + 1 < r.count]);
        m.go.extend(siblings.into_iter().zip([(Cmd::PrevSibling, "Previous one"), (Cmd::NextSibling, "Next one")]).filter(|x| x.0).map(|(_, (cmd, label))| t.named(cmd, label)));
        m.change.push(if shape.at.is_some() { t.named(Cmd::Rename, "Change the value") } else { menus::own(ph::MAP_PIN, "Place it at the cursor", "", 1) });
        m
    });
    match picked {
        Some(0) => s.eye.peek = true,
        Some(_) => {
            let at = doc.focus().start;
            actions.push(Action::SetType(at, shape.ty.clone(), String::new()));
            s.instance(&shape.ty, at);
        }
        None => {}
    }
}

/// The field for a new value, where the old one stands.
fn typing(ui: &mut Ui, doc: &Doc, s: &mut Shown, shape: &Shape, slot: Option<Rect>, id: Id, actions: &mut Vec<Action>) {
    let Some((offset, size, text)) = &mut s.edit else { return };
    let field = shape.def.on(s.eye.caret.0).find(|m| (m.offset, m.size) == (*offset, *size));
    let (Some(m), Some(at), Some(slot)) = (field, shape.at, slot) else {
        s.edit = None;
        return;
    };
    ui.painter().rect_filled(slot, 5.0, BG());
    match types::edit_value(ui, id.with("value"), slot, text, &doc.know.types, &(m.ty.clone(), m.bits), doc.little_endian, true) {
        types::Edit::Open => return,
        types::Edit::Cancel => {}
        types::Edit::Write(b) => actions.push(Action::Write(at + m.offset as u64, b, "Value written")),
    }
    s.edit = None;
    ui.memory_mut(|m| m.request_focus(id));
}

/// The single letters and Tab, as in the listing and the pseudocode.
pub(super) fn letters(ui: &Ui, actions: &mut Vec<Action>) {
    for e in ui.input(|i| i.events.clone()) {
        match e {
            egui::Event::Text(t) if t != " " => actions.extend(t.chars().filter_map(crate::ui::commands::single).map(Action::Run)),
            egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers: egui::Modifiers::NONE, .. } => actions.push(Action::Run(Cmd::Pseudocode)),
            egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers: egui::Modifiers::SHIFT, .. } => actions.push(Action::Reveal(View::Bytes)),
            _ => {}
        }
    }
}

pub(super) fn keyboard(ui: &mut Ui, id: Id, text: &Text, eye: &mut Eye, actions: &mut Vec<Action>) {
    let keys = egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: eye.selection().is_some() || eye.peek };
    ui.memory_mut(|m| m.set_focus_lock_filter(id, keys));
    keys::moves(ui, text, eye, None, actions);
}

// ---------------------------------------------------------------- Code

fn code(app: &mut App, ui: &mut Ui, id: Id, s: &mut Shown, sheet: &Sheet, stop: Option<Stop>, actions: &mut Vec<Action>) {
    if matches!(sheet.file.place, Place::Changed(_)) {
        changed(ui);
    }
    if let Some((_, why)) = &sheet.caller {
        said(ui, ph::ARROW_BEND_UP_LEFT, FAINT(), DIM(), why);
    }
    if sheet.levels.len() > 1 {
        callers(ui, s, sheet);
    }
    let lit = app.lit().cloned();
    let i = app.active;
    // Whoever asked for a line is there, with all other views.
    if !s.busy() && std::mem::take(&mut s.lead) && let Some(at) = keys::entry(sheet, s.eye.caret.0).and_then(|va| app.docs[i].image.as_ref()?.va_to_offset(va)) {
        app.docs[i].read_at(at);
        s.along(&app.docs[i], true);
    }
    // The program has read the PDB for this document, whatever else needs that at the same time.
    let mut known = std::mem::take(&mut app.docs[i].lines);
    let doc = &app.docs[i];
    let look = app.debug.look();
    let slide = look.on(doc).slide;
    let (file, text) = (sheet.file.id, &sheet.text);

    // Where the program stands, if that is in this PDB.
    let mut arrows: Vec<(u32, Arrow)> = vec![];
    let mut standing = None;
    if let Some((va, _)) = sheet.caller {
        // The call that is chosen stays the one at the top, so nothing is read by this one.
        arrows.extend(known.line(va).map(|l| (l.line, Arrow::Then)).or(sheet.levels.get(sheet.level).map(|l| (l.line, Arrow::Then))));
    } else if let Some(stop) = &stop
        && let Some((n, l, rva)) = known.at(stop.va)
        && Arc::ptr_eq(&l.pdb.lines, &sheet.pdb.lines)
        && let Some(scene) = known.modules[n].open_mut().and_then(|l| l.scenes.get(&rva))
    {
        let level = stop.stands.level(&scene.at, scene.code.start);
        let now = stop.frame == 0 && stop.when == When::Now && look.phase == Phase::Stopped;
        for (k, l) in scene.at.levels.iter().enumerate().skip(level).filter(|(_, l)| l.file == file) {
            if arrows.iter().all(|a| a.0 != l.line) {
                arrows.push((l.line, if now && k == level { Arrow::Next } else { Arrow::Then }));
            }
        }
        standing = Some((scene, level, *stop));
    }
    let values = standing.as_ref().zip(look.moment).filter(|_| app.settings.source_values);
    match values {
        Some(((scene, level, stop), m)) => {
            let line = scene.at.levels[*level].line;
            let rva = stop.va.wrapping_sub(sheet.base) as u32;
            let here = Here { doc, m, base: sheet.base.wrapping_add(slide), slide, lines: &sheet.pdb.lines, scene, rva, level: *level };
            s.cells.code(&here, text, file, line, (stop.stop, stop.thread, stop.frame, stop.va as u32, *level, line, version_of(doc, &look)));
        }
        None => s.cells.clear_code(),
    }

    let line_of = |va: Option<u64>| va.and_then(|va| known.line(va)).filter(|l| *l.file == *sheet.file.source.path).map(|l| l.line);
    let pointed = line_of(lit.and_then(|r| doc.va(r.start)));
    // On the instruction that the program stands at it is the line with the arrow.
    let cursor = doc.va(doc.newest().0);
    let current = match &standing {
        Some((scene, level, stop)) if cursor == Some(stop.va) => Some(&scene.at.levels[*level]).filter(|l| l.file == file).map(|l| l.line),
        _ => line_of(cursor),
    };
    // Also those inside of a line, as they are set in the listing.
    let name = known.modules.iter().find(|m| m.base == sheet.base).map_or("", |m| &m.name);
    let marks: Vec<(u32, Option<u64>, Dot)> = points::on_lines(app, &sheet.file.source.path, sheet.file.path()).into_iter().map(|(n, place, dot)| match place {
        crate::dbg::Place::Module(m, rva) if m.eq_ignore_ascii_case(name) => (n, Some(sheet.base + rva), dot),
        _ => (n, None, dot),
    }).collect();
    // Until a new one has its line it goes by where it is.
    let new = doc.points.iter().filter(|p| p.watch.is_none()).filter_map(|p| Some((doc.va(p.at)?, Dot { count: 1, on: p.on, conditional: p.conditional, why: None })));
    let new: Vec<(u64, Dot)> = new.filter(|p| marks.iter().all(|m| m.1 != Some(p.0))).collect();
    let glow = anim::decay(ui.ctx(), s.cells.since(), GLOW);
    let module = known.modules.iter().position(|m| m.base == sheet.base);
    let mut codes = |n: u32| -> Option<Arc<Vec<Code>>> {
        sheet.file.coded.binary_search(&n).ok()?;
        known.modules[module?].open_mut()?.codes.get(&(file, n))
    };
    let (cells, words) = (&s.cells, s.find.as_ref().map(|f| f.text.clone()));
    let beside = |_: &mut Ui, lines: Range<u32>| -> Vec<Beside> {
        lines.map(|n| {
            let all = codes(n);
            let entries = || all.iter().flat_map(|c| c.iter()).flat_map(|c| &c.entries).map(|e| sheet.base + *e as u64);
            let there = marks.iter().filter(|m| m.0 == n).map(|m| &m.2).chain(new.iter().filter(|p| entries().any(|e| e == p.0)).map(|p| &p.1));
            let ran = entries().filter_map(|va| moment::tint(&look, doc, va).ran).reduce(|a, b| a || b);
            Beside {
                dot: there.cloned().reduce(Dot::and),
                code: sheet.file.coded.binary_search(&n).is_ok(),
                arrow: arrows.iter().find(|a| a.0 == n).map(|a| a.1),
                ran,
                lit: pointed == Some(n),
                here: (current == Some(n)).then_some(0..0),
                same: words.as_ref().map_or(vec![], |w| find::found(text, w, n)),
                values: cells.behind(n, glow),
                ..Default::default()
            }
        }).collect()
    };
    let runs = look.phase == Phase::Stopped && look_stopped(app) && sheet.away.is_none();
    let touch = text::show(ui, id, text, &mut s.eye, Some(runs), s.cells.valued().into_iter(), beside);
    let resp = &touch.resp;
    waits(ui, &touch, &marks);
    let at = touch.at.filter(|_| resp.hovered());
    // All instructions of the line light up, wherever the compiler has put them.
    if let Some(all) = at.filter(|a| !matches!(a.0, Zone::Margin)).and_then(|a| codes(a.1)) {
        known.pointed = all.iter().flat_map(|c| &c.ranges).map(|r| sheet.base + r.start as u64..sheet.base + r.end as u64).collect();
    }
    let entry = |codes: Option<Arc<Vec<Code>>>| Some(sheet.base + codes?.iter().flat_map(|c| &c.entries).min().copied()? as u64);
    let click = clicked(resp, touch.dragged);
    let to = touch.at.filter(|a| click && a.0 == Zone::Text).and_then(|a| entry(codes(a.1)));
    // The name that is asked about, and the function it stands in.
    let peeks = s.eye.peek && resp.has_focus();
    let about = if peeks { Some(s.eye.caret) } else { at.filter(|a| a.0 == Zone::Text).map(|a| (a.1, a.2)) };
    let name = about.and_then(|(n, col)| Some((n, text.name(n, col).or_else(|| text.name(n, col.checked_sub(1).filter(|_| peeks)?))?.1)));
    let coded = |n: u32| sheet.file.coded.get(sheet.file.coded.partition_point(|l| *l < n));
    let own = name.as_ref().map(|(n, _)| match coded(*n).zip(module.and_then(|m| known.modules[m].open_mut())) {
        Some((l, pdb)) => pdb.around(file, *n, *l),
        None => Some(None),
    });
    app.docs[i].lines = known;

    if resp.has_focus() {
        letters(ui, actions);
        if s.eye.selection().is_none() && !s.eye.peek && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            s.find = None;
        }
        let line = s.eye.caret.0;
        keyboard(ui, id, text, &mut s.eye, actions);
        let keys = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: s.eye.selection().is_some() || s.eye.peek || s.find.is_some() };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, keys));
        // The other views go along, as with a click.
        if s.eye.caret.0 != line && sheet.file.coded.binary_search(&s.eye.caret.0).is_ok() && let Some(va) = keys::entry(sheet, s.eye.caret.0) {
            keys::point(&mut app.docs[i], &mut s.place, va);
        }
    }
    // Until that function is known nobody can say what the name means there.
    let says = name.zip(own.flatten()).and_then(|((n, name), own)| {
        let doc = &app.docs[i];
        let key = (stop.map_or(0, |s| s.stop) << 32 | (n as u64), format!("{name} {:?} {}", stop.map(|s| (s.va, s.frame)), doc.revision));
        s.cells.card(key, || keys::card(app, doc, sheet, n, &name, own.as_ref()))
    });
    card(ui, resp, &mut s.cells.tip, says, touch.caret.filter(|_| peeks), actions);
    if let Some((zone, n, col)) = touch.at.filter(|_| click) {
        if zone == Zone::Margin {
            s.eye.put((n, 0), false);
            actions.push(Action::Run(Cmd::ToggleBreakpoint));
        } else if zone == Zone::Number {
            s.eye.put((n, 0), false);
            actions.push(Action::Run(Cmd::RunToCursor));
        } else if ui.input(|i| i.modifiers.command) {
            s.eye.caret = (n, col.min(text.line(n).len() as u32));
            // The way back leads here.
            if let Some(va) = to {
                keys::point(&mut app.docs[i], &mut s.place, va);
            }
            actions.push(Action::Run(Cmd::Follow));
        } else if let Some(va) = to {
            keys::point(&mut app.docs[i], &mut s.place, va);
        }
    } else if resp.middle_clicked() && let Some((Zone::Text, n, col)) = touch.at {
        s.eye.put((n, col.min(text.line(n).len() as u32)), false);
        actions.push(Action::Run(Cmd::FollowInTab));
    }
    let stopped = look_stopped(app);
    let calls = || if stopped { keys::callees(app, sheet, s.eye.caret.0) } else { vec![] };
    let mut into = vec![];
    let picked = menu(ui, resp, actions, |t| {
        let mut m = Menu { go: vec![t.row(Cmd::Definition), t.row(Cmd::FollowInTab), t.row(Cmd::FollowBeside), t.named(Cmd::Xrefs, "Find references"), menus::item(ph::CODE, "Show in the disassembly", Action::Reveal(View::Disassembly))], copy: vec![t.row(Cmd::Copy), t.row(Cmd::CopyOffset)], ..Default::default() };
        m.know = vec![t.named(Cmd::Rename, "Rename…"), t.row(Cmd::AddNote), t.bookmark(&app.docs[i]), t.row(Cmd::Explain), menus::own(ph::INFO, "Show what it holds", "Space", 0)];
        let set = marks.iter().any(|m| m.0 == s.eye.caret.0);
        m.stop.push(t.breakpoint(set, true));
        if stopped {
            m.stop.extend([t.named(Cmd::RunToCursor, "Run to this line"), t.row(Cmd::GoOnHere)]);
        }
        into = calls();
        if into.len() > 1 {
            m.stop.extend(into.iter().take(12).zip(1..).map(|((name, _), n)| menus::own(ph::ARROW_ELBOW_DOWN_RIGHT, &format!("Step into {name}"), "", n)));
        }
        m
    });
    match picked {
        Some(0) => s.eye.peek = true,
        Some(n) => keys::step_to(app, into[n - 1].1),
        None => {}
    }
    if let Some(line) = touch.moved {
        keys::go_on_here(app, ui.ctx(), sheet, line);
    }
}

/// Says why a line does not stop, at the ring in its margin.
fn waits(ui: &Ui, touch: &text::Touch, marks: &[(u32, Option<u64>, Dot)]) {
    let Some((Zone::Margin, n, _)) = touch.at.filter(|_| touch.resp.hovered()) else { return };
    if let Some(why) = marks.iter().filter(|m| m.0 == n).map(|m| m.2.clone()).reduce(Dot::and).and_then(|d| d.why) {
        zoom::steady(ui.ctx(), || touch.resp.clone().on_hover_text_at_pointer(&*why));
    }
}

// ---------------------------------------------------------------- Texts without a program

fn plain(app: &mut App, ui: &mut Ui, id: Id, s: &mut Shown, p: &Plain, actions: &mut Vec<Action>) {
    if let Some(why) = p.why {
        said(ui, ph::INFO, FAINT(), DIM(), why);
    }
    let marks: Vec<(u32, Option<u64>, Dot)> = points::on_lines(app, &p.path.to_string_lossy(), Some(&p.path)).into_iter().map(|(n, _, d)| (n, None, d)).collect();
    let doc = &app.docs[app.active];
    let here = p.line(doc.newest().0);
    let beside = |_: &mut Ui, lines: Range<u32>| -> Vec<Beside> {
        lines.map(|n| Beside {
            dot: marks.iter().filter(|m| m.0 == n).map(|m| m.2.clone()).reduce(Dot::and),
            code: !p.text.line(n).trim().is_empty(),
            here: (here == Some(n)).then_some(0..0),
            ..Default::default()
        }).collect()
    };
    let touch = text::show(ui, id, &p.text, &mut s.eye, Some(false), std::iter::empty(), beside);
    let resp = &touch.resp;
    waits(ui, &touch, &marks);
    let was = s.eye.caret.0;
    if resp.has_focus() {
        keyboard(ui, id, &p.text, &mut s.eye, actions);
    }
    let click = touch.at.filter(|_| clicked(resp, touch.dragged));
    if let Some((zone, n, col)) = click {
        if zone == Zone::Margin {
            s.eye.put((n, 0), false);
            actions.push(Action::Run(Cmd::ToggleBreakpoint));
        } else if ui.input(|i| i.modifiers.command) {
            s.eye.caret = (n, col.min(p.text.line(n).len() as u32));
            actions.push(Action::Run(Cmd::Follow));
        }
    }
    // The bytes of the line are marked where the file itself is open.
    let line = s.eye.caret.0;
    if let Some((starts, _)) = p.starts.as_ref().filter(|_| line != was || click.is_some_and(|c| c.0 != Zone::Margin)) {
        let at = |n: u32| starts.get(n as usize).copied().unwrap_or(doc.len());
        s.chosen = Some(at(line - 1)..at(line)).filter(|r| !r.is_empty());
    }
    menu(ui, resp, actions, |t| Menu { go: vec![t.row(Cmd::Definition)], stop: vec![t.row(Cmd::ToggleBreakpoint)], copy: vec![t.row(Cmd::Copy)], ..Default::default() });
}

pub(super) fn look_stopped(app: &App) -> bool {
    app.debug.view().is_some_and(|v| v.stopped())
}

/// The functions that are inlined at the instruction, from the innermost to the real one around them.
/// These two and the one shown are always there, and what has no room between them is behind a button.
fn callers(ui: &mut Ui, s: &mut Shown, sheet: &Sheet) {
    const BETWEEN: f32 = 17.0;
    const MORE: f32 = 50.0;
    let mut ui = strip(ui);
    ui.spacing_mut().item_spacing.x = 4.0;
    let count = sheet.levels.len();
    let short = |i: usize| sheet.levels[i].function.rsplit("::").next().unwrap_or_default();
    let room = ui.available_width() + BETWEEN;
    let longest = ((room - 2.0 * (MORE + BETWEEN)) / 3.0 - BETWEEN - 6.0).clamp(24.0, 200.0);
    let names: Vec<_> = (0..count).map(|i| galley(&ui, short(i), medium(11.5), if i == sheet.level { TEXT() } else { DIM() }, longest)).collect();
    let width = |i: usize| names[i].size().x + 6.0 + BETWEEN;
    let mut there: Vec<bool> = (0..count).map(|i| i == 0 || i == sheet.level || i + 1 == count).collect();
    if (0..count).map(width).sum::<f32>() <= room {
        there.fill(true);
    } else {
        let mut left = room - 2.0 * (MORE + BETWEEN) - (0..count).filter(|i| there[*i]).map(width).sum::<f32>();
        for i in 0..count {
            if !there[i] {
                left -= width(i);
                there[i] = left >= 0.0;
            }
        }
    }
    let mut to = None;
    let button = |ui: &mut Ui, g: Arc<egui::Galley>| {
        let (r, resp) = ui.allocate_exact_size(g.size() + vec2(6.0, 4.0), Sense::click());
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, 4.0, HOVER());
        }
        ui.painter().galley(r.min + vec2(3.0, 2.0), g, TEXT());
        resp
    };
    let mut i = 0;
    while i < count {
        if i > 0 {
            ui.label(egui::RichText::new(ph::CARET_LEFT).font(icon(9.0)).color(FAINT()));
        }
        if there[i] {
            let (on, at) = (i == sheet.level, keys::level_name(sheet, i));
            let resp = button(&mut ui, names[i].clone());
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, format!("{} at {at}", sheet.levels[i].function)));
            if resp.clicked() {
                to = Some(i);
            }
            resp.on_hover_text(if i == 0 { at } else { format!("{} is inlined here, {at}", sheet.levels[i - 1].function) });
            i += 1;
            continue;
        }
        let end = (i..count).find(|k| there[*k]).unwrap_or(count);
        let text = format!("{} more", end - i);
        let g = galley(&ui, &text, theme::ui(11.5), FAINT(), MORE);
        let resp = button(&mut ui, g);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{text} callers")));
        zoom::steady(ui.ctx(), || egui::Popup::menu(&resp).show(|ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                for k in i..end {
                    if menu_item(ui, ph::FUNCTION, &format!("{} · {}", keys::level_name(sheet, k), short(k)), "") {
                        to = Some(k);
                    }
                }
            });
        }));
        i = end;
    }
    if let Some((i, rva)) = to.zip(sheet.rva) {
        s.turn(Goal::Level(sheet.base + rva as u64, Stands::At(count - i)));
    }
}

// ---------------------------------------------------------------- The title

/// The function of the line that is shown, or what else the text is of.
pub(super) fn function(s: &Shown) -> Option<String> {
    match &s.page {
        Page::Sheet(sheet) => Some(sheet.levels.get(sheet.level).map_or_else(|| sheet.text.name.clone(), |l| l.function.clone())),
        Page::Shape(shape) => Some(shape.def.name.clone()),
        Page::Plain(p) => Some(p.text.name.clone()),
        Page::Nothing(_) => None,
    }
}

pub(super) fn title(app: &App, doc: &Doc, s: &Shown) -> String {
    match &s.page {
        Page::Nothing(_) => String::new(),
        Page::Plain(p) => p.text.name.clone(),
        Page::Sheet(sheet) => {
            let name = &sheet.text.name;
            match sheet.levels.get(sheet.level) {
                Some(l) => format!("{name} · {}", l.function),
                None => name.clone(),
            }
        }
        Page::Shape(shape) => {
            let def = &shape.def;
            let mut out = match def.text.from {
                From::File { .. } => format!("{} · {}", def.text.name, def.name),
                From::Yours => format!("Your types · {}", def.name),
                From::Written => format!("{} · as hexed knows it", def.name),
            };
            if let Some(at) = shape.at {
                // Behind another tab nobody has told it yet that the memory is laid out anew.
                out += &format!(" · {}", place(app, doc, s.now(doc, at)));
            }
            if let Some(r) = shape.row {
                out += &format!(" · [{}] of {}", r.nth, r.count);
            }
            out
        }
    }
}

/// Such as `kernel32+A8580`.
fn place(app: &App, doc: &Doc, at: u64) -> String {
    let stem = |n: &str| n.rsplit_once('.').map_or(n, |x| x.0).to_string();
    let Some(va) = doc.va(at) else { return format!("{at:X}") };
    if doc.live.is_some() {
        return match app.debug.told.moment.as_ref().and_then(|m| m.view.module_at(va)) {
            Some(m) => format!("{}+{:X}", stem(&m.name), va - m.base),
            None => format!("{va:X}"),
        };
    }
    let base = doc.image.as_ref().map_or(0, |i| i.base);
    format!("{}+{:X}", stem(&doc.name), va.wrapping_sub(base))
}

pub(super) fn tools(app: &mut App, ui: &mut Ui, rect: Rect, s: &mut Shown) -> f32 {
    let mut tools = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
    tools.spacing_mut().item_spacing.x = 4.0;
    if app.doc().is_some_and(|d| !super::files(d).is_empty()) && icon_button(&mut tools, ph::FILE_MAGNIFYING_GLASS, "Open a source file", 26.0).clicked() {
        app.palette.files();
    }
    if matches!(s.page, Page::Nothing(_)) {
        return tools.min_rect().left();
    }
    let on = app.settings.source_values;
    if icon_button(&mut tools, if on { ph::EYE } else { ph::EYE_SLASH }, if on { "Hide values beside the text" } else { "Show values beside the text" }, 26.0).clicked() {
        app.settings.source_values = !on;
    }
    if let Page::Shape(shape) = s.page.clone() {
        if shape.def.text.from == From::Yours && icon_button(&mut tools, if s.writing { ph::CHECK } else { ph::PENCIL_SIMPLE }, if s.writing { "Show the definition" } else { "Change your types" }, 26.0).clicked() {
            s.writing = !s.writing;
        }
        if shape.at.is_none()
            && icon_button(&mut tools, ph::MAP_PIN, "Place it at the cursor", 26.0).clicked()
            && let Some(d) = app.doc()
        {
            let (at, ty) = (d.focus().start, shape.ty.clone());
            s.instance(&ty, at);
            app.act(&ui.ctx().clone(), Action::SetType(at, ty, String::new()));
        }
        if let Some(r) = shape.row {
            for (cmd, glyph, tip, can) in [(Cmd::NextSibling, ph::ARROW_DOWN, "Next one", r.nth + 1 < r.count), (Cmd::PrevSibling, ph::ARROW_UP, "Previous one", r.nth > 0)] {
                if tools.add_enabled_ui(can, |ui| icon_button(ui, glyph, tip, 26.0)).inner.clicked() {
                    keys::does(app, &ui.ctx().clone(), s, cmd);
                }
            }
        }
    }
    if !s.back.is_empty() && icon_button(&mut tools, ph::ARROW_LEFT, "Back to the text before", 26.0).clicked() {
        keys::does(app, &ui.ctx().clone(), s, Cmd::Back);
    }
    tools.min_rect().left()
}

/// Goes up with what is known of a file, and with every change that the user makes to the program that stands.
pub(super) fn version_of(doc: &Doc, look: &crate::ui::look::Look) -> u64 {
    egui::util::hash((doc.revision, look.moment.map(|m| m.view.revision)))
}
