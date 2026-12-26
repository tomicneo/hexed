//! Find, replace and narrow down, the references to an address, and a type from how memory is used.
use super::{common::*, template, types};
use crate::{
    core::{
        export::{parse_hex, printable},
        narrow::{Keep, Left, Narrow, form, now as reads},
        search::{MATCH_LIMIT, Match, Mode, Pattern},
    },
    dbg::moment::When,
    re::{
        flow::{self, Came},
        phrase::Link,
        shape,
        types::{Env, read},
        xref::Xref,
    },
    ui::{
        commands::Cmd,
        doc::{Action, Doc},
        look::{self, Look},
        settings::Settings,
        panes, shape_ui,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{
    self, Key, Sense, TextEdit, Ui, pos2,
    text::{CCursor, CCursorRange},
    vec2,
};

/// Replacing matches of differing lengths one by one is quadratic; stop well before it hurts.
const UNEVEN_LIMIT: usize = 20_000;

pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    // Whoever asks for something else in this panel wants to see that.
    if doc.search.focus || doc.search.refs_job.is_some() {
        doc.narrow.page = false;
    }
    if doc.narrow.page {
        shape_ui::advance(ui.ctx(), doc, look, actions);
        return object(ui, doc, look, actions);
    }
    if doc.search.show_refs {
        return references(ui, doc, look, actions);
    }
    let now = ui.input(|i| i.time);
    let query_id = panes::id("search-query");
    if std::mem::take(&mut doc.search.focus) {
        ui.memory_mut(|m| m.request_focus(query_id));
        // Typing replaces the previous query, as in every other find box.
        let mut st = TextEdit::load_state(ui.ctx(), query_id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::two(CCursor::default(), CCursor::new(doc.search.query.chars().count()))));
        TextEdit::store_state(ui.ctx(), query_id, st);
    }

    // Matches belong to one version of the bytes; an edit makes them stale.
    let gen_key = panes::id(("search-generation", doc.id));
    let seen = ui.data(|d| d.get_temp::<u64>(gen_key));
    if seen != Some(doc.buffer.generation) {
        ui.data_mut(|d| d.insert_temp(gen_key, doc.buffer.generation));
        // A running program changes at every step; searching all of it each time would not help.
        if seen.is_some() && doc.live.is_none() && !doc.search.query.is_empty() {
            doc.search.dirty_at = Some(now);
        }
    }

    let s = &mut doc.search;
    let modes = Mode::ALL.map(|m| (m, m.label()));
    let mut changed = segmented(ui, "mode", &modes, &mut s.mode);
    // What to look for comes next. The click itself takes the focus from every field.
    s.focus |= changed;
    let mono_input = !matches!(s.mode, Mode::Text | Mode::Utf16);
    let bad = !s.error.is_empty() && !s.query.is_empty();
    let enter = ui.memory(|m| m.has_focus(query_id)) && ui.input(|i| i.key_pressed(Key::Enter));
    let back = ui.input(|i| i.modifiers.shift);
    changed |= field(ui, query_id, &mut s.query, s.mode.hint(), ph::MAGNIFYING_GLASS, mono_input, bad).changed();
    if enter {
        // Stay in the field so Enter can be pressed again for the next match.
        ui.memory_mut(|m| m.request_focus(query_id));
        actions.push(Action::Run(if back { Cmd::FindPrev } else { Cmd::FindNext }));
    }
    if changed {
        s.dirty_at = Some(now);
        ui.ctx().request_repaint();
    }

    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let mut left = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let (label, tip, usable) = match s.mode {
        Mode::Value => ("Any number", "As an integer, a float and a double at once", true),
        m => ("Ignore case", "", m != Mode::Hex),
    };
    if left.add_enabled_ui(usable, |ui| chip(ui, label, s.ignore_case && usable, tip)).inner.clicked() {
        s.ignore_case = !s.ignore_case;
        s.dirty_at = Some(now);
    }
    shape_ui::advance(ui.ctx(), doc, look, actions);
    let matches = doc.search.matches.clone();
    let at = doc.view.target_range(doc.buffer.len()).start;
    let s = &doc.search;
    let current = matches.binary_search_by_key(&at, |m| m.start).ok();
    let running = s.job.as_ref().map(|j| j.token.progress()).or(doc.narrow.job.as_ref().map(|j| j.token.progress()));
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Center)));
    right.spacing_mut().item_spacing.x = 0.0;
    right.add_enabled_ui(!matches.is_empty(), |ui| {
        if icon_button(ui, ph::CARET_DOWN, "Next match", 24.0).clicked() {
            actions.push(Action::Run(Cmd::FindNext));
        }
        if icon_button(ui, ph::CARET_UP, "Previous match", 24.0).clicked() {
            actions.push(Action::Run(Cmd::FindPrev));
        }
    });
    if s.ran || !matches.is_empty() {
        // More may be followed than can be shown in the bytes.
        let (n, more) = doc.narrow.left.as_ref().map_or((matches.len(), matches.len() >= MATCH_LIMIT), |l| (l.len(), l.cut()));
        let n = commas(n as u64) + if more { "+" } else { "" };
        let text = match current {
            Some(i) => format!("{} of {n}", commas(i as u64 + 1)),
            None if n == "0" => "No matches".into(),
            None => n,
        };
        text_right(ui, pos2(bar.right() - 54.0, bar.center().y), &text, theme::ui(12.0), DIM());
    }
    activity(ui, running);
    if bad {
        note(ui, &capital(&s.error), ERROR());
        // Words are often typed before it is seen that hex is expected.
        if s.mode == Mode::Hex {
            ui.horizontal(|ui| {
                ui.add_space(PAD);
                if link(ui, "Find it as text", true).clicked() {
                    (doc.search.mode, doc.search.dirty_at) = (Mode::Text, Some(now));
                    doc.search.focus = true;
                }
            });
        }
        return;
    }
    let titled = !doc.narrow.title.is_empty();
    if s.query.is_empty() && !titled {
        let how = match s.mode {
            Mode::Hex => "Write ? for any digit.",
            Mode::Text | Mode::Utf16 => "Letters of any case are found while Ignore case is on.",
            Mode::Regex => r"It runs over the bytes, so \x00 is a zero.",
            Mode::Value if s.ignore_case => "Found as integers and as floats.",
            Mode::Value => "Found as an integer, lowest byte first.",
        };
        empty(ui, ph::MAGNIFYING_GLASS, "Find bytes, text or values", &format!("{how} Press Enter for the next match."));
        return;
    }
    // A number found in several forms has no one form to write another in.
    let numbers = s.mode == Mode::Value;
    let forms = numbers && (s.ignore_case || shape_ui::followed(doc, look).is_some() && shape_ui::integer(doc).is_some());
    let plain = !forms && !titled && !doc.narrow.narrowed();
    if plain && (s.ran || !matches.is_empty()) {
        replace(ui, doc, &matches, now, actions);
    }
    if titled {
        let title = doc.narrow.title.clone();
        note(ui, &title, DIM());
    }
    if !titled && shape_ui::followed(doc, look).is_some() && (doc.narrow.left.is_some() || doc.narrow.narrowed()) {
        chips(ui, doc, look, numbers, actions);
    }
    if (numbers || titled)
        && let Some(n) = doc.narrow.left.clone()
    {
        return values(ui, doc, look, &n, current, actions);
    }
    results(ui, doc, &matches, current, actions);
}

/// What the results must have done since the last look, and for the last one what to do with it.
fn chips(ui: &mut Ui, doc: &Doc, look: &Look, numbers: bool, actions: &mut Vec<Action>) {
    const ALL: [(Keep, &str, &str); 4] = [
        (Keep::Same, "same", "Keep those with the value they had at the last look"),
        (Keep::Changed, "changed", "Keep those with another value than at the last look"),
        (Keep::Less, "less", "Keep those whose value went down since the last look"),
        (Keep::More, "more", "Keep those whose value went up since the last look"),
    ];
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
    row.spacing_mut().item_spacing.x = 6.0;
    if doc.narrow.stale() || doc.narrow.left.as_ref().is_none_or(|n| n.is_empty() || n.cut()) {
        row.disable();
    }
    for (keep, label, tip) in ALL.into_iter().take(if numbers { 4 } else { 2 }) {
        if chip(&mut row, label, false, tip).clicked() {
            actions.push(Action::Narrow(keep));
        }
    }
    let Some(n) = &doc.narrow.left else { return };
    if n.cut() {
        note(ui, "This is too common to follow, so only the first places are shown. Look for something rarer.", WARN());
    }
    let [l] = n.get(0..2)[..] else { return };
    let r = shape_ui::place(doc, &l, n.size(&l));
    links(ui, 26.0, |ui| {
        if let Some(a) = shape_ui::watch(look, &l, n.size(&l))
            && link(ui, "Stop when it is written", true).on_hover_text("Stop at the instruction that writes it next").clicked()
        {
            actions.push(a);
        }
        if link(ui, "Watch it", false).on_hover_text("Show its value at every stop").clicked() {
            actions.push(Action::Keep(shape_ui::expression(look, &l, n.size(&l))));
        }
        if let Some(r) = r
            && link(ui, "Make a type", false).on_hover_text("From how the object around it is used").clicked()
        {
            actions.push(Action::Select(r));
            actions.push(Action::Run(Cmd::TypeFromUse));
        }
    });
}

/// Results with their value, and what they are part of.
fn values(ui: &mut Ui, doc: &mut Doc, look: &Look, n: &Narrow, current: Option<usize>, actions: &mut Vec<Action>) {
    let memory = look.moment.map(|m| m.memory.clone());
    let mut shown: Vec<Left> = vec![];
    // Of objects that were looked for as such, only where they are.
    let whole = !doc.narrow.title.is_empty();
    let height = if whole { 28.0 } else { 40.0 };
    list(ui, "values", height, n.len(), current, |ui, i| {
        let Some(l) = n.get(i..i + 1).pop() else { return };
        shown.push(l);
        let size = n.size(&l);
        let place = shape_ui::place(doc, &l, size);
        let (rect, resp) = named_row(ui, height, current == Some(i), &format!("{} at {:X}", if whole { "Object" } else { "Value" }, l.va));
        let (left, right) = (rect.left() + PAD, rect.right() - PAD);
        let (a, b) = if whole { (rect.center().y, rect.center().y) } else { (rect.top() + 13.0, rect.top() + 28.0) };
        let edge = text_right(ui, pos2(right, a), &format!("{:X}", l.va), mono(11.0), FAINT());
        let text = |v: u64| if size > 8 { "changed".into() } else { form::text(l.form, v) };
        let new = memory.as_ref().and_then(|m| reads(&**m, l.va, size));
        let changed = new.is_some_and(|v| v != l.value);
        let mut edge = edge - 10.0;
        if !whole {
            let color = if changed { EDIT() } else if new.is_some() { TEXT() } else { FAINT() };
            let x = text_at(ui, pos2(left, a), &new.map_or("cannot be read".into(), text), mono(12.5), color, edge - left);
            if changed && size <= 8 {
                text_at(ui, pos2(x + 8.0, a), &format!("was {}", text(l.value)), theme::ui(11.5), FAINT(), edge - x - 8.0);
            }
            let kind = form::name(l.form);
            edge = if kind.is_empty() || kind == "integer" { right } else { text_right(ui, pos2(right, b), kind, theme::ui(11.0), FAINT()) - 10.0 };
        }
        text_at(ui, pos2(left, b), shape_ui::known(doc, l.va), theme::ui(11.5), DIM(), edge - left);
        if let Some(r) = &place {
            span(&resp, r.clone(), &mut doc.view);
            if resp.clicked() {
                actions.push(Action::Select(r.clone()));
            }
        }
        menu(&resp, |ui| {
            ui.set_width(230.0);
            if menu_item(ui, ph::PENCIL_SIMPLE_LINE, "Stop when it is written", "")
                && let Some(a) = shape_ui::watch(look, &l, size)
            {
                actions.push(a);
            }
            if let Some(r) = &place
                && menu_item(ui, ph::SHAPES, "Make a type from its use", "")
            {
                actions.push(Action::Select(r.clone()));
                actions.push(Action::Run(Cmd::TypeFromUse));
            }
            if menu_item(ui, ph::BINOCULARS, "Watch this value", "") {
                actions.push(Action::Keep(shape_ui::expression(look, &l, size)));
            }
            if menu_item(ui, ph::HASH, "Copy address", "") {
                actions.push(Action::CopyText(format!("{:X}", l.va), "Address copied"));
            }
        });
    });
    shape_ui::about(ui.ctx(), doc, look, &shown);
}

/// Words to click beside each other.
fn links(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui)) {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(PAD, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    row.spacing_mut().item_spacing.x = 16.0;
    add(&mut row);
}

/// The bar above what is shown in place of the search. Returns where the title begins.
fn back(ui: &mut Ui, leave: &mut bool) -> egui::Rect {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let mut left = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
    if icon_button(&mut left, ph::ARROW_LEFT, "Back to search", 26.0).clicked() {
        *leave = true;
    }
    bar.with_min_x(bar.left() + 32.0)
}

/// A type made from how an object is used, to be looked over and changed before it is kept.
fn object(ui: &mut Ui, doc: &mut Doc, look: &Look, actions: &mut Vec<Action>) {
    let mut leave = false;
    let bar = back(ui, &mut leave);
    doc.narrow.page &= !leave;
    text_at(ui, pos2(bar.left(), bar.center().y), "Type from use", theme::ui(12.5), DIM(), bar.width());
    let busy = doc.narrow.learning.is_some() || shape_ui::keeping(doc);
    activity(ui, busy.then_some(None));
    let Some(mut o) = doc.narrow.object.take() else {
        if !busy {
            empty(ui, ph::SHAPES, "Nothing here is used as a structure", "Put the cursor on an instruction that reaches an object, on the start of a function that gets one, or on the object itself.");
        }
        return;
    };
    note(ui, &o.from(), FAINT());
    let before = doc.know.clone();
    let (known, name) = o.read(&before.types);
    let error = name.as_ref().err().cloned().unwrap_or_default();
    let (line, message) = template::located(&error);
    template::editor(ui, panes::id(("type-from-use", doc.id)), &mut o.text, "Type from use", "", line, !error.is_empty());
    if !error.is_empty() {
        note(ui, &line.map_or_else(|| capital(message), |n| format!("Line {n}: {message}")), ERROR());
    }
    let taken = name.as_ref().is_ok_and(|n| before.types.get(n).is_some()) && !shape_ui::keeping(doc);
    if taken {
        note(ui, "There is a type of this name. Choose another.", WARN());
    }
    let ready = name.is_ok() && !taken && !busy;
    let (mut keep, mut kin) = (false, false);
    links(ui, 28.0, |ui| {
        keep = ui.add_enabled_ui(ready, |ui| link(ui, "Keep this type", true).on_hover_text("Add it to your types, and name its fields in the code")).inner.clicked();
        kin = shape_ui::has_kin(&o, look) && link(ui, "Others like this", false).on_hover_text("Find objects with the same table of functions, or blocks of the same size").clicked();
    });
    for text in o.unsure.iter().take(3) {
        note(ui, text, FAINT());
    }
    if o.unsure.len() > 3 {
        let rest = &o.unsure[3..];
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        text_at(ui, pos2(rect.left() + PAD, rect.center().y), &format!("{} more it is not sure about", rest.len()), theme::ui(12.0), FAINT(), rect.width());
        resp.on_hover_text(rest.join("\n"));
    }
    if let Some(m) = name.as_ref().ok().and_then(|n| o.mark(doc, n, &known)) {
        ui.add_space(4.0);
        hline(ui);
        ui.add_space(4.0);
        let env = Env { snap: doc.buffer.view(), types: &known, image: doc.image.as_deref(), big_endian: false };
        let root = read::node(&env, "", &m.ty, m.range.start);
        types::tree(ui, doc, panes::id(("type-from-use-tree", doc.id)), &root.children, Some(&m), false, actions);
    }
    doc.narrow.object = Some(o);
    if let (true, Ok(name)) = (keep, &name) {
        actions.extend(shape_ui::keep(doc, name));
        ui.ctx().request_repaint();
    }
    if kin {
        shape_ui::alike(ui.ctx(), doc, look);
        ui.ctx().request_repaint();
    }
}

fn results(ui: &mut Ui, doc: &mut Doc, matches: &[Match], current: Option<usize>, actions: &mut Vec<Action>) {
    let snap = doc.buffer.snapshot();
    let as_text = matches!(doc.search.mode, Mode::Text | Mode::Utf16 | Mode::Regex);
    let digits = format!("{:X}", doc.len()).len().max(4);
    let cw = ui.fonts_mut(|f| f.glyph_width(&mono(11.0), '0'));
    list(ui, "matches", 24.0, matches.len(), current, |ui, i| {
        let m = matches[i];
        let (rect, resp) = named_row(ui, 24.0, current == Some(i), &format!("Match at {:X}", m.start));
        let y = rect.center().y;
        text_at(ui, pos2(rect.left() + PAD, y), &format!("{:0digits$X}", m.start), mono(11.0), FAINT(), 100.0);
        let mut x = rect.left() + PAD + digits as f32 * cw + 10.0;
        let right = rect.right() - PAD;
        // Context stays quiet so the matched bytes stand out.
        let lead = if as_text { m.start.saturating_sub(6)..m.start } else { m.start..m.start };
        let parts = [(lead, FAINT()), (m.start..m.end().min(m.start + 64), TEXT()), (m.end()..m.end() + 24, FAINT())];
        for (r, c) in parts {
            let b = snap.slice(r);
            let t: String = if as_text {
                b.iter().filter(|&&b| b != 0).map(|&b| printable(b)).collect()
            } else {
                b.iter().map(|b| format!("{b:02X} ")).collect()
            };
            if !t.is_empty() && x < right {
                x = text_at(ui, pos2(x, y), &t, mono(12.0), c, right - x);
            }
        }
        span(&resp, m.start..m.end(), &mut doc.view);
        if resp.clicked() {
            actions.push(Action::Select(m.start..m.end()));
        }
        menu(&resp, |ui| {
            if menu_item(ui, ph::HASH, "Copy address", "") {
                actions.push(Action::CopyText(format!("{:X}", m.start), "Address copied"));
            }
        });
    });
}

/// The bytes typed into the replacement field, read the same way as the query.
fn replacement(mode: Mode, s: &str) -> Result<Vec<u8>, String> {
    match mode {
        _ if s.is_empty() => Ok(vec![]),
        Mode::Hex => parse_hex(s).ok_or("Write the replacement as hex, without wildcards".into()),
        Mode::Text | Mode::Regex => Ok(s.as_bytes().to_vec()),
        Mode::Utf16 => Ok(s.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        Mode::Value => match Pattern::parse(mode, s, false)? {
            Pattern::Bytes(b) => Ok(b.iter().map(|m| m.value).collect()),
            _ => unreachable!("values are always literal bytes"),
        },
    }
}

fn replace(ui: &mut Ui, doc: &mut Doc, matches: &[Match], now: f64, actions: &mut Vec<Action>) {
    let mode = doc.search.mode;
    let bytes = replacement(mode, &doc.search.replace);
    let mono_input = !matches!(mode, Mode::Text | Mode::Utf16);
    let id = panes::id("search-replace");
    // While a search is pending the offsets may describe older bytes.
    let fresh = !matches.is_empty() && doc.search.dirty_at.is_none() && doc.search.job.is_none() && !doc.narrow.stale();
    let label = if doc.search.replace.is_empty() { "Delete all" } else { "Replace all" };
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let split = bar.right() - 98.0;
    let mut a = ui.new_child(egui::UiBuilder::new().max_rect(bar.with_max_x(split - 6.0)));
    field(&mut a, id, &mut doc.search.replace, "Replace with", "", mono_input, bytes.is_err());
    let mut b = ui.new_child(egui::UiBuilder::new().max_rect(bar.with_min_x(split)).layout(egui::Layout::right_to_left(egui::Align::Center)));
    let go = b.add_enabled_ui(fresh && bytes.is_ok(), |ui| button(ui, label, Tone::Quiet)).inner.clicked();
    let bytes = match bytes {
        Ok(b) => b,
        Err(e) => return note(ui, &e, ERROR()),
    };
    let even = matches.iter().all(|m| m.len == matches[0].len);
    let delta = matches.iter().map(|m| bytes.len() as i64 - m.len as i64).sum::<i64>();
    if delta != 0 && !(doc.search.replace.is_empty() && !ui.memory(|m| m.has_focus(id))) {
        let n = plural(delta.unsigned_abs(), "byte", "bytes");
        let how = if delta > 0 { "grows" } else { "shrinks" };
        note(ui, &format!("The file {how} by {n}, so later offsets will move."), WARN());
    }
    if !go {
        return;
    }
    if !even && matches.len() > UNEVEN_LIMIT {
        actions.push(Action::Error(format!("Matches of different lengths can be replaced {} at a time. Narrow the search first", commas(UNEVEN_LIMIT as u64))));
        return;
    }
    if even {
        let starts: Vec<u64> = matches.iter().map(|m| m.start).collect();
        doc.buffer.replace_many(&starts, matches[0].len, &bytes);
    } else {
        // Back to front, so earlier offsets stay valid.
        for (i, m) in matches.iter().rev().enumerate() {
            doc.buffer.replace(m.start, m.len, &bytes, i > 0);
        }
    }
    let len = doc.len();
    doc.view.anchor = None;
    doc.view.low_nibble = false;
    doc.view.cursor = doc.view.cursor.min(len);
    // Flash what is on screen; positions shift by a constant amount per earlier match.
    let top = (doc.view.scroll as u64) * doc.view.cols;
    let end = top + (doc.view.rows_visible as u64 + 1) * doc.view.cols;
    let mut shift = 0i64;
    let mut flashed = 0;
    for m in matches {
        let at = (m.start as i64 + shift) as u64;
        shift += bytes.len() as i64 - m.len as i64;
        if at >= end || flashed == 40 {
            break;
        }
        if at + bytes.len() as u64 >= top {
            doc.touched(at..at + (bytes.len() as u64).max(1), now);
            flashed += 1;
        }
    }
    if flashed == 0 {
        doc.touched(0..0, now);
    }
    let verb = if bytes.is_empty() { "Deleted" } else { "Replaced" };
    actions.push(Action::Toast(format!("{verb} {}", plural(matches.len() as u64, "match", "matches"))));
}

/// One row of the references.
enum Row {
    Came(usize),
    /// How to learn more than that.
    Record,
    /// Above what refers to an address, when something else stands before it.
    Title,
    /// What can be done with all of these.
    All,
    Refers(usize),
}

/// Who refers to an address, as found in the code and seen while it ran, and where a value came from.
fn references(ui: &mut Ui, doc: &mut Doc, look: &Look, actions: &mut Vec<Action>) {
    let pending = doc.search.refs_job.as_ref().map(|(va, j)| (*va, j.token.progress()));
    let refs = if pending.is_some() { None } else { doc.search.refs.take() };
    let va = pending.map(|p| p.0).or(refs.as_ref().map(|r| r.0));
    let (chain, exact) = &look.past.chain;
    let mut leave = false;
    let bar = back(ui, &mut leave);
    if leave {
        doc.search.show_refs = false;
    }
    let y = bar.center().y;
    let name = va.map(|va| doc.image.as_ref().and_then(|i| i.name_at(va).map(str::to_string)).unwrap_or(format!("{va:X}")));
    let title = |ui: &Ui, x: f32, y: f32, right: f32| {
        let Some(name) = &name else { return };
        let edge = refs.as_ref().map_or(right, |(_, r)| text_right(ui, pos2(right, y), &commas(r.len() as u64), theme::ui(12.0), FAINT()));
        let x = text_at(ui, pos2(x, y), "References to", theme::ui(12.5), DIM(), 100.0);
        text_at(ui, pos2(x + 6.0, y), name, mono(12.0), TEXT(), edge - x - 14.0);
    };
    if chain.is_empty() {
        title(ui, bar.left(), y, bar.right() - PAD);
    } else {
        let edge = text_right(ui, pos2(bar.right() - PAD, y), if *exact { "exact" } else { "worked out" }, theme::ui(12.0), FAINT());
        text_at(ui, pos2(bar.left(), y), "Where this came from", theme::ui(12.5), DIM(), edge - bar.left() - 10.0);
    }
    activity(ui, pending.map(|p| p.1));
    let found: &[Xref] = refs.as_ref().map_or(&[], |r| &r.1);
    let mut rows: Vec<Row> = (0..chain.len()).map(Row::Came).collect();
    if !chain.is_empty() && !*exact && look.recording.is_none() {
        rows.push(Row::Record);
    }
    if !chain.is_empty() && va.is_some() {
        rows.push(Row::Title);
    }
    if found.iter().any(|x| x.code) {
        rows.push(Row::All);
    }
    rows.extend((0..found.len()).map(Row::Refers));
    let path = flow::path(chain);
    if let Some(p) = path {
        links(ui, 26.0, |ui| {
            let bits = look.on(doc).bits();
            if link(ui, "Watch it", true).on_hover_text(format!("Show {p} at every stop")).clicked() {
                actions.push(Action::Keep(p.clone()));
            }
            if link(ui, "Stop when it is written", true).on_hover_text(format!("Stop when {p} is written")).clicked() {
                actions.push(shape_ui::watch_path(p, bits));
            }
        });
    }
    if rows.is_empty() && pending.is_none() {
        match va {
            None => empty(ui, ph::GIT_BRANCH, "No address chosen", "Put the cursor on a function, string or variable and find references to it."),
            Some(_) => empty(ui, ph::GIT_BRANCH, "No references found", "Nothing in this file calls, branches to or points at this address directly."),
        }
    }
    let cursor = doc.view.cursor;
    let here = rows.iter().position(|r| match r {
        Row::Refers(i) => (found[*i].offset..found[*i].offset + found[*i].len).contains(&cursor),
        // In a recording a place can have several rows, and the moment tells which.
        Row::Came(i) => chain[*i].step.is_some_and(|s| look.past.when == When::Step(s)),
        Row::Record | Row::Title | Row::All => false,
    });
    list(ui, "refs", 40.0, rows.len(), here, |ui, i| match rows[i] {
        Row::Came(k) => came(ui, doc, look, &chain[k], here == Some(i), actions),
        Row::Refers(k) => refers(ui, doc, &found[k], here == Some(i), actions),
        // From the code alone it ends where somebody else has written the value.
        Row::Record => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            text_at(ui, pos2(rect.left() + PAD + 18.0, rect.top() + 13.0), "Record the function to see more", theme::ui(12.0), FAINT(), rect.width() - 2.0 * PAD - 18.0);
        }
        Row::Title => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            ui.painter().hline(rect.x_range(), rect.top() + 7.0, egui::Stroke::new(1.0, LINE()));
            title(ui, rect.left() + PAD, rect.top() + 25.0, rect.right() - PAD);
        }
        Row::All => links(ui, 40.0, |ui| {
            if link(ui, "Stop at all of these", false).on_hover_text("Set a breakpoint at each instruction").clicked() {
                actions.push(Action::Run(Cmd::StopAtAll));
            }
            if link(ui, "Log all of these", false).on_hover_text("Log each time one is reached, without stopping").clicked() {
                actions.push(Action::Run(Cmd::LogAll));
            }
        }),
    });
    if pending.is_none() {
        doc.search.refs = refs;
    }
}

/// One step on the way of a value, which leads to its place and, in a recording, to its moment.
fn came(ui: &mut Ui, doc: &mut Doc, look: &Look, c: &Came, current: bool, actions: &mut Vec<Action>) {
    let place = doc.image.as_ref().and_then(|m| m.locate(c.at)).unwrap_or(format!("{:X}", c.at));
    let (rect, resp) = named_row(ui, 40.0, current, &format!("Came from {place}: {}", crate::re::phrase::plain(&c.text)));
    let (l, r) = (rect.left() + PAD, rect.right() - PAD);
    let (a, b) = (rect.top() + 13.0, rect.top() + 28.0);
    ui.painter().text(pos2(l, a), egui::Align2::LEFT_CENTER, ph::ARROW_LEFT, icon(11.0), if current { HERE() } else { FAINT() });
    let l = l + 18.0;
    let word = phrase(ui, resp.id.with("words"), pos2(l, a), &c.text, 12.0, r - l);
    let edge = c.step.map_or(r, |s| text_right(ui, pos2(r, b), &format!("step {}", commas(s as u64 + 1)), theme::ui(11.0), FAINT()) - 10.0);
    if !c.text.iter().any(|w| w.text == place) {
        text_at(ui, pos2(l, b), &place, mono(11.0), FAINT(), edge - l);
    }
    if let Some(at) = doc.image.as_ref().and_then(|i| i.va_to_offset(c.at)) {
        span(&resp, at..at + 1, &mut doc.view);
    }
    if let Some(w) = word {
        actions.push(look::follow(w));
    } else if resp.clicked() {
        actions.push(look::follow(&Link::Spot(look.journal.spot(c.at), c.step)));
    }
}

/// What is known about a reference beside its place, such as `seen 40 times, writes 4 bytes`.
fn seen(doc: &Doc, x: &Xref) -> String {
    let mut out = match x.seen {
        0 if x.ran => "ran".into(),
        0 => String::new(),
        n => format!("seen {}", if n == 1 { "once".into() } else { plural(n as u64, "time", "times") }),
    };
    if let Some(write) = x.write.filter(|_| !out.is_empty()) {
        out += if write { ", writes" } else { ", reads" };
        if let Some(n) = doc.image.as_ref().and_then(|i| shape::width(doc.buffer.view(), i, x.va)) {
            out += &format!(" {}", plural(n, "byte", "bytes"));
        }
    }
    out
}

fn refers(ui: &mut Ui, doc: &mut Doc, x: &Xref, current: bool, actions: &mut Vec<Action>) {
    let known = seen(doc, x);
    let label = format!("Reference at {:X}", x.va);
    let (rect, resp) = named_row(ui, 40.0, current, &if known.is_empty() { label } else { format!("{label}, {known}") });
    let (l, r) = (rect.left() + PAD, rect.right() - PAD);
    let (a, b) = (rect.top() + 13.0, rect.top() + 28.0);
    text_at(ui, pos2(l, a), if x.text == "pointer" { "Pointer in data" } else { &x.text }, if x.code { mono(12.0) } else { theme::ui(12.0) }, if x.code { TEXT() } else { DIM() }, r - l);
    let image = doc.image.as_ref();
    let from = image.and_then(|m| m.locate(x.va)).unwrap_or(format!("{:X}", x.va));
    let sec = image.and_then(|m| m.section_at(x.offset)).map_or("", |s| &s.name);
    let edge = if known.is_empty() { text_right(ui, pos2(r, b), sec, mono(11.0), FAINT()) } else { text_right(ui, pos2(r, b), &known, theme::ui(11.0), DIM()) };
    text_at(ui, pos2(l, b), &from, mono(11.0), FAINT(), edge - l - 10.0);
    let range = x.offset..x.offset + x.len;
    span(&resp, range.clone(), &mut doc.view);
    if resp.clicked() {
        actions.push(Action::Select(range));
    }
    menu(&resp, |ui| {
        if menu_item(ui, ph::HASH, "Copy address", "") {
            actions.push(Action::CopyText(format!("{:X}", x.va), "Address copied"));
        }
        if menu_item(ui, ph::COPY, "Copy instruction", "") {
            actions.push(Action::CopyText(x.text.clone(), "Instruction copied"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_follows_the_query_mode() {
        assert_eq!(replacement(Mode::Hex, "90 90").unwrap(), [0x90; 2]);
        assert!(replacement(Mode::Hex, "9? 90").is_err());
        assert_eq!(replacement(Mode::Utf16, "a").unwrap(), [b'a', 0]);
        assert_eq!(replacement(Mode::Value, "0x1234").unwrap(), [0x34, 0x12]);
        assert!(replacement(Mode::Hex, "").unwrap().is_empty());
    }
}
