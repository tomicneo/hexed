//! Modal dialogs.
use super::{
    anim,
    commands::{self, Cmd, Def, Hands},
    doc::{Action, Doc},
    panels::common::{capital, link},
    panes::{self, Do, View},
    settings::{MICROSOFT, Names, Settings},
    stage,
    theme::{self, *},
    themes::pick,
    widgets::*,
};
use crate::{
    core::export,
    dbg::Breakpoint,
    presence::Status,
    re::{
        call,
        patch::{self, Op},
        sym::debug::usable,
    },
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, Frame, Id, Key, Layout, Modal, Modifiers, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, text::CCursorRange, vec2,
};
use rayon::prelude::*;

pub enum Dialog {
    Transform { op: Op, key: String },
    Preferences,
    Shortcuts,
    /// Unsaved changes in the tab at this index.
    ConfirmClose { tab: usize, name: String },
    /// Unsaved changes in one or more files while quitting.
    ConfirmQuit { count: usize },
    /// The file changed on disk and has unsaved edits here.
    ConfirmReload { name: String },
    /// Name the address `va`. `text` starts as the current name.
    Rename { va: u64, text: String },
    /// Remark on the file offset `at`.
    Note { at: u64, text: String },
    /// Before the first download: what is sent, and where. `Answer::Save` goes ahead.
    ConfirmDownload { pdb: String, server: String },
    /// Before watching more bytes than debug registers can. `Answer::Save` goes ahead. `narrow`: the
    /// program has 32 bits, where that is not possible.
    ConfirmTouch { points: Vec<Breakpoint>, len: u32, narrow: bool },
}

/// What the app should do about a confirmation.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Answer {
    Save,
    Discard,
}

enum Outcome {
    Stay,
    Close,
    Answer(Answer),
}

/// Holds the keyboard while a dialog without a text field is open.
fn anchor_id() -> Id {
    Id::unique("dialog-anchor")
}
fn key_id() -> Id {
    Id::unique("transform-key")
}
fn search_id() -> Id {
    Id::unique("shortcut-search")
}

/// Draw the open dialog, clearing `dialog` when it closes. `map` is whether the file map is shown.
pub fn show(ctx: &Context, dialog: &mut Option<Dialog>, doc: Option<&mut Doc>, settings: &mut Settings, map: bool, discord: Status, actions: &mut Vec<Action>) -> Option<(Dialog, Answer)> {
    let id = Id::unique("dialog");
    let kind_of = |d: &Dialog| std::mem::discriminant(d);
    // Which dialog was drawn last, and whether it is on its way out.
    let mut state: Option<(std::mem::Discriminant<Dialog>, bool)> = ctx.data(|d| d.get_temp(id)).flatten();
    let open = dialog.as_ref().map(kind_of);
    let Some(kind) = open else {
        if state.is_some() {
            ctx.data_mut(|d| d.insert_temp::<Option<(std::mem::Discriminant<Dialog>, bool)>>(id, None));
        }
        // It was answered. Until now it kept everything behind it from having the keyboard.
        if ctx.data(|d| d.get_temp::<Option<Id>>(before_id()).is_some()) {
            release_focus(ctx);
        }
        anim::toggle(ctx, id.with("open"), false, 0.0);
        return None;
    };
    let fresh = state.is_none_or(|s| s.0 != kind);
    if fresh {
        state = Some((kind, false));
    }
    let closing = state.is_some_and(|s| s.1);
    let t = anim::open(ctx, id.with("open"), !closing, if closing { 0.09 } else { 0.13 });
    if closing && t <= 0.0 {
        *dialog = None;
        ctx.data_mut(|d| d.insert_temp::<Option<(std::mem::Discriminant<Dialog>, bool)>>(id, None));
        release_focus(ctx);
        return None;
    }

    let d = dialog.as_mut()?;
    let width: f32 = match d {
        Dialog::Shortcuts => 720.0,
        Dialog::Transform { .. } => 520.0,
        Dialog::Preferences => 440.0,
        _ => 420.0,
    };
    let focus = match d {
        Dialog::Transform { op, .. } if op.needs_key() => key_id(),
        Dialog::Shortcuts => search_id(),
        Dialog::Rename { .. } | Dialog::Note { .. } => key_id(),
        _ => anchor_id(),
    };
    // Claim the keyboard on opening, and whenever it is about to fall back to the grid.
    let held = ctx.memory(|m| m.focused());
    if fresh && ctx.data(|d| d.get_temp::<Option<Id>>(before_id()).is_none()) {
        ctx.data_mut(|d| d.insert_temp(before_id(), held));
    } else if !fresh {
        ctx.data_mut(|d| d.insert_temp(during_id(), held));
    }
    if fresh || held.is_none() {
        ctx.memory_mut(|m| m.request_focus(focus));
    }
    if fresh {
        ctx.data_mut(|d| d.remove::<String>(Id::unique("shortcut-query")));
        // The keystroke that opened the dialog is not input for it.
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_) | egui::Event::Key { .. })));
        // What is there already starts selected: type to replace it, or press an arrow to amend it.
        if let Dialog::Rename { text, .. } | Dialog::Note { text, .. } = &*d {
            let mut st = TextEdit::load_state(ctx, key_id()).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange::select_all_str(text)));
            TextEdit::store_state(ctx, key_id(), st);
        }
    }

    let area = Modal::default_area(id).anchor(Align2::CENTER_CENTER, vec2(0.0, 8.0 * (1.0 - t))).fade_in(false).interactable(!closing);
    let frame = Frame::NONE.inner_margin(22.0).fill(fade(RAISED(), t)).stroke(Stroke::new(1.0, fade(LINE_STRONG(), t))).corner_radius(14.0).shadow(egui::Shadow {
        offset: [0, 14],
        blur: 44,
        spread: 0,
        color: fade(SHADOW(), t),
    });
    let width = width.min(ctx.content_rect().width() - 80.0);
    stage::scrim(ctx, t);
    let r = Modal::new(id).area(area).frame(frame).backdrop_color(Color32::TRANSPARENT).show(ctx, |ui| {
        ui.multiply_opacity(t);
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 0.0;
        // Fields and buttons draw their inner fill from this.
        ui.visuals_mut().panel_fill = RAISED();
        let (a, _) = ui.allocate_exact_size(vec2(1.0, 0.0), Sense::hover());
        ui.interact(a, anchor_id(), Sense::focusable_noninteractive());
        match d {
            Dialog::Transform { op, key } => transform(ui, op, key, doc, actions),
            Dialog::Preferences => preferences(ui, settings, map, discord, actions),
            Dialog::Shortcuts => shortcuts(ui),
            Dialog::ConfirmClose { name, .. } => confirm(
                ui,
                &format!("Save changes to {name}?"),
                "If you close without saving, the edits you made are lost.",
                &[("Cancel", Outcome::Close), ("Discard changes", Outcome::Answer(Answer::Discard)), ("Save", Outcome::Answer(Answer::Save))],
            ),
            Dialog::ConfirmQuit { count } => confirm(
                ui,
                &if *count == 1 { "Save changes before quitting?".into() } else { format!("Save changes to {count} files before quitting?") },
                "If you quit without saving, the edits you made are lost.",
                &[("Cancel", Outcome::Close), ("Discard changes", Outcome::Answer(Answer::Discard)), (if *count == 1 { "Save" } else { "Save all" }, Outcome::Answer(Answer::Save))],
            ),
            Dialog::ConfirmReload { name } => confirm(
                ui,
                &format!("{name} changed on disk"),
                "Reloading replaces your unsaved edits with the version on disk.",
                &[("Discard changes and reload", Outcome::Answer(Answer::Discard)), ("Keep my edits", Outcome::Close)],
            ),
            Dialog::Rename { va, text } => rename(ui, *va, text, doc, actions),
            Dialog::Note { at, text } => remark(ui, *at, text, doc, actions),
            Dialog::ConfirmDownload { pdb, server } => download(ui, pdb, server, doc),
            Dialog::ConfirmTouch { len, narrow: true, .. } => confirm(
                ui,
                &format!("{} bytes are too many to stop at", commas(*len as u64)),
                "Debug registers watch at most 32 bytes at a time, and only as many as are free. More works in 64-bit programs only.",
                &[("Close", Outcome::Close)],
            ),
            Dialog::ConfirmTouch { len, .. } => confirm(
                ui,
                &format!("Stop at {} bytes?", commas(*len as u64)),
                "That is more than debug registers can watch, so the pages these bytes are on are protected instead. Calls into Windows that use this page may fail.",
                &[("Cancel", Outcome::Close), ("Stop at them", Outcome::Answer(Answer::Save))],
            ),
        }
    });
    sheet(ctx, &r, t);
    if closing {
        ctx.data_mut(|d| d.insert_temp(id, state));
        return None;
    }
    let out = match r.inner {
        Outcome::Stay if r.should_close() => Outcome::Close,
        o => o,
    };
    match out {
        Outcome::Stay => {}
        Outcome::Close => {
            state = Some((kind, true));
            ctx.request_repaint();
        }
        Outcome::Answer(a) => {
            ctx.data_mut(|d| d.insert_temp::<Option<(std::mem::Discriminant<Dialog>, bool)>>(id, None));
            own_focus().into_iter().for_each(|i| ctx.memory_mut(|m| m.surrender_focus(i)));
            return dialog.take().map(|d| (d, a));
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, state));
    None
}

/// A line under a field that is always there, so a hint never moves the buttons.
fn hint_line(ui: &mut Ui, text: &str, color: Color32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    text_at(ui, pos2(rect.left(), rect.center().y + 1.0), text, theme::ui(12.0), color, rect.width());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// Cancel and the main action. `extra` is a quiet third choice on the left.
fn finish(ui: &mut Ui, main: &str, extra: Option<&str>) -> Option<Choice> {
    let mut out = enter(ui, key_id()).then_some(Choice::Main);
    ui.add_space(14.0);
    buttons(ui, |ui| {
        if button(ui, main, Tone::Primary).clicked() {
            out = Some(Choice::Main);
        }
        if button(ui, "Cancel", Tone::Quiet).clicked() {
            out = Some(Choice::Cancel);
        }
        if let Some(label) = extra {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if button(ui, label, Tone::Quiet).clicked() {
                    out = Some(Choice::Extra);
                }
            });
        }
    });
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Main,
    Cancel,
    Extra,
}

/// Another address with this name. Looked up once per text, since there may be many names.
fn also_named(ui: &Ui, doc: &Doc, va: u64, text: &str) -> Option<u64> {
    if text.is_empty() {
        return None;
    }
    type Cache = (String, u64, u64, Option<u64>);
    let id = Id::unique("rename-taken");
    if let Some((t, v, r, hit)) = ui.data(|d| d.get_temp::<Cache>(id))
        && t == text
        && (v, r) == (va, doc.revision)
    {
        return hit;
    }
    let hit = doc.image.as_ref().and_then(|i| i.symbols.par_iter().find_first(|s| s.va != va && s.name == text).map(|s| s.va));
    ui.data_mut(|d| d.insert_temp::<Cache>(id, (text.into(), va, doc.revision, hit)));
    hit
}

fn rename(ui: &mut Ui, va: u64, text: &mut String, doc: Option<&mut Doc>, actions: &mut Vec<Action>) -> Outcome {
    let Some(doc) = doc else { return Outcome::Close };
    heading(ui, "Rename");
    ui.add_space(4.0);
    let place = doc.image.as_ref().and_then(|i| Some(i.section_at(i.va_to_offset(va)?)?.name.clone())).map_or(String::new(), |s| format!(" in {s}"));
    body(ui, &format!("The address {va:X}{place}"));
    ui.add_space(14.0);
    field(ui, key_id(), text, "Name", "", true, false);
    let typed = text.trim();
    // A whole declaration says more than a name. What only looks like one may be a name, as in C++.
    let proto = typed.contains('(').then(|| call::parse(typed, &doc.know.types, doc.arch().0.ptr_size() as u32 * 8));
    let name = match &proto {
        Some(Ok(sig)) if !sig.name.is_empty() => sig.name.clone(),
        _ => typed.to_string(),
    };
    let name = name.as_str();
    let mine = doc.project.names.contains_key(&va) || doc.project.protos.contains_key(&va);
    match also_named(ui, doc, va, name) {
        _ if let Some(Err(e)) = &proto => hint_line(ui, &format!("This becomes the name as it is. {e}"), WARN()),
        Some(other) => hint_line(ui, &format!("Also the name of {other:X}. Both will keep it"), WARN()),
        None if name.is_empty() => hint_line(ui, "Leave it empty for the automatic name", FAINT()),
        None if proto.is_some() => hint_line(ui, "Calls of it show these arguments", FAINT()),
        None => hint_line(ui, "A name, or a whole prototype such as int check(char *key)", FAINT()),
    }
    match finish(ui, "Rename", mine.then_some("Use automatic name")) {
        Some(Choice::Main) => {
            let old = doc.image.as_ref().and_then(|i| i.name_at(va)).unwrap_or_default();
            // Accepting an automatic name unchanged does not make it the user's.
            if name != old {
                actions.push(Action::Rename(va, name.to_string()));
            }
            let was = doc.project.protos.get(&va).map_or("", |p| p);
            let said = if matches!(proto, Some(Ok(_))) { typed } else { "" };
            if said != was {
                actions.push(Action::SetProto(va, said.to_string()));
            }
            Outcome::Close
        }
        Some(Choice::Extra) => {
            if doc.project.protos.contains_key(&va) {
                actions.push(Action::SetProto(va, String::new()));
            }
            actions.push(Action::Rename(va, String::new()));
            Outcome::Close
        }
        Some(Choice::Cancel) => Outcome::Close,
        None => Outcome::Stay,
    }
}

fn remark(ui: &mut Ui, at: u64, text: &mut String, doc: Option<&mut Doc>, actions: &mut Vec<Action>) -> Outcome {
    let Some(doc) = doc else { return Outcome::Close };
    let old = doc.know.notes.get(&at).cloned().unwrap_or_default();
    heading(ui, if old.is_empty() { "Add note" } else { "Edit note" });
    ui.add_space(4.0);
    let place = doc.va(at).and_then(|va| doc.image.as_ref()?.locate(va)).map_or(String::new(), |n| format!(", {n}"));
    body(ui, &format!("At {at:X}{place}"));
    ui.add_space(14.0);
    field(ui, key_id(), text, "What is this for?", "", false, false);
    let mine = doc.project.notes.contains_key(&at);
    hint_line(ui, if mine && text.trim().is_empty() { "Leave it empty to remove the note" } else { "Shown beside the instruction or bytes" }, FAINT());
    match finish(ui, "Save note", mine.then_some("Remove note")) {
        Some(Choice::Main) => {
            if text.trim() != old {
                actions.push(Action::Note(at, text.trim().to_string()));
            }
            Outcome::Close
        }
        Some(Choice::Extra) => {
            actions.push(Action::Note(at, String::new()));
            Outcome::Close
        }
        Some(Choice::Cancel) => Outcome::Close,
        None => Outcome::Stay,
    }
}

/// Says exactly what leaves this computer, and where it goes.
fn download(ui: &mut Ui, pdb: &str, server: &str, doc: Option<&mut Doc>) -> Outcome {
    heading(ui, "Download symbols?");
    ui.add_space(8.0);
    body(ui, "This asks a symbol server for the PDB this file was built with. Only its name and ID are sent, never the file you opened.");
    ui.add_space(14.0);
    let id = doc.and_then(|d| d.missing_pdb().map(|i| i.key.clone())).unwrap_or_default();
    for (label, value) in [("Name", pdb), ("ID", &id), ("Server", server)] {
        if value.is_empty() {
            continue;
        }
        let g = ui.painter().layout(value.into(), mono(12.0), TEXT(), ui.available_width() - 64.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y + 8.0), Sense::hover());
        text_at(ui, pos2(rect.left(), rect.top() + 11.0), label, theme::ui(12.0), FAINT(), 60.0);
        ui.painter().galley(rect.min + vec2(64.0, 3.0), g, TEXT());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label}: {value}")));
    }
    ui.add_space(20.0);
    let mut out = if enter(ui, anchor_id()) { Outcome::Answer(Answer::Save) } else { Outcome::Stay };
    buttons(ui, |ui| {
        if button(ui, "Download", Tone::Primary).clicked() {
            out = Outcome::Answer(Answer::Save);
        }
        if button(ui, "Cancel", Tone::Quiet).clicked() {
            out = Outcome::Close;
        }
    });
    out
}

fn own_focus() -> [Id; 4] {
    [anchor_id(), key_id(), search_id(), server_id()]
}
fn server_id() -> Id {
    Id::unique("symbol-server")
}
fn before_id() -> Id {
    Id::unique("dialog-focus-before")
}
fn during_id() -> Id {
    Id::unique("dialog-focus-during")
}

/// The keyboard goes back to where it was when the dialog opened, unless the answer took it elsewhere.
fn release_focus(ctx: &Context) {
    let [before, during] = [before_id(), during_id()].map(|i| ctx.data_mut(|d| d.remove_temp::<Option<Id>>(i)).flatten());
    ctx.memory_mut(|m| {
        own_focus().into_iter().for_each(|id| m.surrender_focus(id));
        if let Some(id) = before.filter(|_| m.focused().is_none_or(|f| Some(f) == during)) {
            m.request_focus(id);
        }
    });
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(title(16.0)).color(TEXT()));
}

fn body(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::ui(13.0)).color(DIM()));
}

/// A right-aligned row that is only as tall as its buttons.
fn buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), add);
}

/// Enter, unless a button has the keyboard and will take it as a click.
fn enter(ui: &Ui, field: Id) -> bool {
    let free = ui.memory(|m| m.focused().is_none_or(|f| f == anchor_id() || f == field));
    free && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
}

/// The last choice is the safe one: it is primary and answers to Enter.
fn confirm(ui: &mut Ui, title: &str, text: &str, choices: &[(&str, Outcome)]) -> Outcome {
    heading(ui, title);
    ui.add_space(8.0);
    body(ui, text);
    ui.add_space(22.0);
    let mut hit = None;
    buttons(ui, |ui| {
        for (i, (label, _)) in choices.iter().enumerate().rev() {
            let tone = if i + 1 == choices.len() { Tone::Primary } else { Tone::Quiet };
            if button(ui, label, tone).clicked() {
                hit = Some(i);
            }
        }
    });
    if enter(ui, anchor_id()) {
        hit = Some(choices.len() - 1);
    }
    match hit.map(|i| &choices[i].1) {
        Some(Outcome::Answer(a)) => Outcome::Answer(*a),
        Some(_) => Outcome::Close,
        None => Outcome::Stay,
    }
}

// ---------------------------------------------------------------- Transform

/// Hex pairs, or text in quotes.
fn parse_key(s: &str) -> Result<Vec<u8>, &'static str> {
    let t = s.trim();
    if t.is_empty() {
        return Err("");
    }
    for q in ['"', '\''] {
        if let Some(rest) = t.strip_prefix(q) {
            return match rest.strip_suffix(q) {
                Some("") => Err("The quotes are empty"),
                Some(inner) => Ok(inner.as_bytes().to_vec()),
                None => Err("Add a closing quote"),
            };
        }
    }
    export::parse_hex(t).ok_or("Use hex pairs such as 5A C3, or text in quotes")
}

fn hint(op: Op) -> &'static str {
    match op {
        Op::Rol => "Bits to rotate, 01 to 07",
        Op::Fill => "Bytes to repeat: 90, or \"text\"",
        _ => "Key: 5A C3, or \"text\"",
    }
}

const PREVIEW: usize = 16;

fn transform(ui: &mut Ui, op: &mut Op, key: &mut String, doc: Option<&mut Doc>, actions: &mut Vec<Action>) -> Outcome {
    let Some(doc) = doc else { return Outcome::Close };
    let range = doc.selected();
    let n = range.end - range.start;
    heading(ui, "Transform selection");
    ui.add_space(4.0);
    body(ui, &if n == 0 { "There are no bytes here to change".into() } else { format!("{} at {:X}", plural(n, "byte", "bytes"), range.start) });
    ui.add_space(16.0);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for o in Op::ALL {
            if chip(ui, o.label(), *op == o, "").clicked() {
                *op = o;
                if o.needs_key() {
                    ui.memory_mut(|m| m.request_focus(key_id()));
                }
            }
        }
    });
    ui.add_space(14.0);

    // The row keeps its height so choosing an operation never moves the preview.
    let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    let parsed = if op.needs_key() { parse_key(key) } else { Ok(vec![]) };
    let error = parsed.as_ref().err().filter(|e| !e.is_empty());
    let mut child = ui.new_child(UiBuilder::new().max_rect(slot));
    if op.needs_key() {
        field(&mut child, key_id(), key, hint(*op), ph::KEY, true, error.is_some());
        let note = match (&parsed, *op) {
            (Err(e), _) => e.to_string(),
            (Ok(k), _) if k.len() > 1 => format!("{}-byte key, repeated across the selection", k.len()),
            _ => String::new(),
        };
        text_at(ui, pos2(slot.left() + 2.0, slot.top() + 44.0), &note, theme::ui(11.5), if error.is_some() { ERROR() } else { FAINT() }, slot.width());
    } else {
        let width = match op {
            Op::Swap16 => 2,
            Op::Swap32 => 4,
            _ => 1,
        };
        let odd = n % width;
        let note = if odd > 0 { format!("The last {} will stay as they are", plural(odd, "byte", "bytes")) } else { "No key needed".into() };
        text_at(ui, pos2(slot.left() + 2.0, slot.top() + 16.0), &note, theme::ui(12.5), if odd > 0 { WARN() } else { FAINT() }, slot.width());
    }

    let ready = parsed.is_ok() && n > 0;
    let before = doc.buffer.view().slice(range.start..range.end.min(range.start + PREVIEW as u64)).into_owned();
    // Reversing depends on the far end, so the preview takes the tail from there.
    let mut after = match op {
        Op::Reverse => doc.buffer.view().slice(range.end.saturating_sub(before.len() as u64)..range.end).into_owned(),
        _ => before.clone(),
    };
    if let Ok(k) = &parsed {
        patch::apply(&mut after, *op, k);
    }
    ui.add_space(6.0);
    let more = n > PREVIEW as u64;
    preview(ui, "Before", &before, &before, more, true);
    ui.add_space(2.0);
    preview(ui, "After", &after, &before, more, ready);
    ui.add_space(22.0);

    let mut out = Outcome::Stay;
    let mut apply = ready && enter(ui, key_id());
    buttons(ui, |ui| {
        ui.add_enabled_ui(ready, |ui| apply |= button(ui, "Apply", Tone::Primary).clicked());
        if button(ui, "Cancel", Tone::Quiet).clicked() {
            out = Outcome::Close;
        }
    });
    if apply && let Ok(k) = parsed {
        let mut data = doc.buffer.view().slice(range.clone()).into_owned();
        patch::apply(&mut data, *op, &k);
        actions.push(Action::Write(range.start, data, "Transformed"));
        out = Outcome::Close;
    }
    out
}

fn preview(ui: &mut Ui, label: &str, data: &[u8], old: &[u8], more: bool, on: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let y = rect.center().y;
    text_at(ui, pos2(rect.left(), y), label, theme::ui(12.0), FAINT(), 50.0);
    let font = mono(12.0);
    let cw = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let x = rect.left() + 56.0;
    // As many bytes as fit beside their text.
    let fit = (((rect.right() - x - 24.0) / (cw * 3.6)) as usize).min(PREVIEW);
    let shown = &data[..data.len().min(fit)];
    let text_x = x + fit as f32 * cw * 2.6 + 12.0;
    for (i, &b) in shown.iter().enumerate() {
        let changed = old.get(i) != Some(&b);
        let c = if !on { mix(FAINT(), BG(), 0.4) } else if changed { EDIT() } else { byte_color(b, ByteColors::Class) };
        ui.painter().text(pos2(x + i as f32 * cw * 2.6, y), Align2::LEFT_CENTER, format!("{b:02X}"), font.clone(), c);
        ui.painter().text(pos2(text_x + i as f32 * cw, y), Align2::LEFT_CENTER, export::printable(b), font.clone(), c);
    }
    if more || data.len() > fit {
        ui.painter().text(pos2(text_x + shown.len() as f32 * cw + 3.0, y), Align2::LEFT_CENTER, "…", font, FAINT());
    }
}

// -------------------------------------------------------------- Preferences

pub(super) fn setting<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    text_at(ui, rect.left_center(), label, theme::ui(13.0), TEXT(), 130.0);
    let slot = Rect::from_min_max(pos2(rect.left() + 136.0, rect.top()), rect.max);
    let mut child = ui.new_child(UiBuilder::new().max_rect(slot).layout(Layout::left_to_right(Align::Center)));
    add(&mut child)
}

/// A value with a button on each side that takes it one step down or up.
pub(super) fn stepper(ui: &mut Ui, value: &mut f32, (least, most, by): (f32, f32, f32), (less, more): (&str, &str), text: impl Fn(f32) -> String) {
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.add_enabled_ui(*value > least + 0.001, |ui| {
        if icon_button(ui, ph::MINUS, less, 26.0).clicked() {
            *value = (*value - by).max(least);
        }
    });
    let (r, _) = ui.allocate_exact_size(vec2(44.0, 26.0), Sense::hover());
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text(*value), mono(13.0), TEXT());
    ui.add_enabled_ui(*value < most - 0.001, |ui| {
        if icon_button(ui, ph::PLUS, more, 26.0).clicked() {
            *value = (*value + by).min(most);
        }
    });
}

/// The parts of Preferences.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Part {
    #[default]
    Appearance,
    Bytes,
    Programs,
    General,
}

/// How high the part below the switch is, unless the window is lower. All are the same, so that the switch stays
/// under the pointer.
const PART: f32 = 470.0;

/// Preferences open at this part. The last one is known as long as hexed runs.
pub fn turn_to(ctx: &Context, part: Part) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("preferences-part"), part));
}

fn preferences(ui: &mut Ui, s: &mut Settings, map: bool, discord: Status, actions: &mut Vec<Action>) -> Outcome {
    let id = Id::unique("preferences-part");
    let mut part: Part = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    heading(ui, "Preferences");
    ui.add_space(14.0);
    if segmented(ui, "preferences", &[(Part::Appearance, "Appearance"), (Part::Bytes, "Bytes and code"), (Part::Programs, "Programs"), (Part::General, "General")], &mut part) {
        turn_to(ui.ctx(), part);
    }
    ui.add_space(14.0);
    // Scrolls where the window is too low for all of it, with the bar beside the switches.
    ui.spacing_mut().scroll.floating_allocated_width = 12.0;
    let height = PART.min(ui.ctx().content_rect().height() - 170.0);
    ScrollArea::vertical().id_salt(("preferences", part as u8)).max_height(height).min_scrolled_height(height).auto_shrink(false).show(ui, |ui| match part {
        Part::Appearance => appearance(ui, s),
        Part::Bytes => bytes_and_code(ui, s, map, actions),
        Part::Programs => programs(ui, s, actions),
        Part::General => general(ui, s, discord, actions),
    });
    Outcome::Stay
}

fn parted(ui: &mut Ui) {
    ui.add_space(8.0);
    hline(ui);
    ui.add_space(8.0);
}

fn appearance(ui: &mut Ui, s: &mut Settings) {
    // Room for the outline of a theme.
    ui.add_space(2.0);
    pick::themes(ui, s);
    parted(ui);
    setting(ui, "Font size", |ui| stepper(ui, &mut s.font_size, (9.0, 24.0, 0.5), ("Smaller text", "Larger text"), |v| format!("{v:.1}")));
    let whole = panes::zoom::INTERFACE;
    setting(ui, "Interface size", |ui| {
        stepper(ui, &mut s.interface, (*whole.start(), *whole.end(), 0.05), ("Smaller interface", "Larger interface"), |v| format!("{:.0} %", v * 100.0))
    });
    switch(ui, "Reduce motion", &mut s.reduce_motion);
    // Without any motion there is none of these either.
    if !s.reduce_motion {
        switch(ui, "Animations while debugging", &mut s.debug_motion);
    }
    switch(ui, "Mouse pointer of hexed", &mut s.own_pointer);
}

fn bytes_and_code(ui: &mut Ui, s: &mut Settings, map: bool, actions: &mut Vec<Action>) {
    setting(ui, "Keys", |ui| segmented(ui, "hands", &[(Hands::Hexed, "hexed"), (Hands::X64dbg, "x64dbg")], &mut s.hands));
    parted(ui);
    setting(ui, "Columns", |ui| segmented(ui, "columns", &[(0, "Fit"), (8, "8"), (16, "16"), (24, "24"), (32, "32")], &mut s.columns));
    setting(ui, "Addresses", |ui| segmented(ui, "addresses", &[(false, "File offset"), (true, "Virtual address")], &mut s.show_va));
    setting(ui, "Byte colours", |ui| segmented(ui, "colors", &ByteColors::ALL.map(|c| (c, c.label())), &mut s.colors));

    // The choice, shown on bytes of every class.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let font = mono(12.5);
    let cw = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    for (i, b) in [0x00, 0x04, 0x1B, 0x48, 0x65, 0x78, 0x80, 0x9C, 0xC7, 0xE8, 0xFF, 0x00].into_iter().enumerate() {
        ui.painter().text(pos2(rect.left() + 140.0 + i as f32 * cw * 2.9, rect.center().y), Align2::LEFT_CENTER, format!("{b:02X}"), font.clone(), byte_color(b, s.colors));
    }
    ui.add_space(2.0);
    parted(ui);
    switch(ui, "Mark where structures begin and end", &mut s.structures);
    if s.structures {
        setting(ui, "Their names", |ui| segmented(ui, "structure-names", &[(Names::Inside, "Inside the bytes"), (Names::Beside, "Beside them")], &mut s.structure_names));
    }
    let mut shown = map;
    switch(ui, "Show the file map", &mut shown);
    if shown != map {
        actions.push(Action::Shown(View::Map, shown));
    }
    switch(ui, "Show the toolbar", &mut s.toolbar);
}

/// Where the names and lines of programs come from.
fn programs(ui: &mut Ui, s: &mut Settings, actions: &mut Vec<Action>) {
    let title = |ui: &mut Ui, text: &str| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        text_at(ui, pos2(r.left(), r.center().y - 2.0), text, theme::ui(13.0), TEXT(), r.width());
    };
    title(ui, "Symbol server");
    ui.scope(|ui| {
        // Room for the outline of the field.
        ui.set_width(ui.available_width() - 2.0);
        // Nothing is asked for here: only "Download" goes to the server, and it says first what it sends.
        let wrong = usable(&s.symbol_server).err().filter(|_| !s.symbol_server.trim().is_empty());
        field(ui, server_id(), &mut s.symbol_server, "https://", ph::GLOBE, true, wrong.is_some());
        let (text, color) = match wrong {
            Some(why) => (why, ERROR()),
            None if s.symbol_server.trim().is_empty() => ("Without one, nothing can be downloaded", FAINT()),
            None => ("Asked for the PDB of a program, and only when you say so", FAINT()),
        };
        hint_line(ui, text, color);
    });
    if s.symbol_server.trim() != MICROSOFT {
        ui.add_space(4.0);
        if button(ui, "Use Microsoft's", Tone::Quiet).clicked() {
            s.symbol_server = MICROSOFT.into();
        }
        ui.add_space(4.0);
    }
    parted(ui);
    title(ui, "Symbol folders");
    if s.symbol_folders.is_empty() {
        hint_line(ui, "PDBs are looked for beside the program and where it was built", FAINT());
    }
    for (i, f) in s.symbol_folders.iter().enumerate() {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let path = f.display().to_string();
        text_at(ui, r.left_center(), &path, mono(12.0), DIM(), r.width() - 40.0);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &path));
        resp.on_hover_text(&path);
        let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(r.right() - 32.0, r.top() + 2.0), r.max)));
        if icon_button(&mut u, ph::TRASH, "Do not look in this folder any more", 26.0).clicked() {
            actions.push(Action::SymbolFolders(Some(i)));
        }
    }
    ui.add_space(6.0);
    if button(ui, "Add folder…", Tone::Quiet).clicked() {
        actions.push(Action::SymbolFolders(None));
    }
}

fn general(ui: &mut Ui, s: &mut Settings, discord: Status, actions: &mut Vec<Action>) {
    switch(ui, "Keep the original as .bak on first save", &mut s.backup);
    activity(ui, s, discord);
    parted(ui);
    setting(ui, "Assistant", |ui| {
        if button(ui, "Services and permissions…", Tone::Quiet).clicked() {
            actions.push(Action::Run(Cmd::AssistantSetup));
        }
    });
    parted(ui);
    hint_line(ui, "Pseudocode is made with the decompiler of Ghidra", FAINT());
    ui.horizontal(|ui| {
        if link(ui, "Copy its licence", false).on_hover_text("The Apache License 2.0").clicked() {
            actions.push(Action::CopyText(format!("{}\n{}", crate::re::decompile::NOTICE, crate::re::decompile::LICENSE), "Licence copied"));
        }
    });
}

/// What Discord may show, and how that is going.
fn activity(ui: &mut Ui, s: &mut Settings, status: Status) {
    switch(ui, "Show activity in Discord", &mut s.discord);
    let id = Id::unique("discord-id");
    let t = anim::toggle(ui.ctx(), id.with("open"), s.discord, 0.16);
    if t > 0.0 {
        let height = 30.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height * t), Sense::hover());
        let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(rect.min, vec2(rect.width(), height))));
        // Room for the focus outline at the sides.
        u.set_clip_rect(rect.expand2(vec2(4.0, 0.0)).intersect(ui.clip_rect()));
        u.multiply_opacity(t);
        switch(&mut u, "Show file names", &mut s.discord_names);
    }
    let (text, color) = match status {
        _ if !s.discord => ("Off. Nothing is sent to Discord", FAINT()),
        Status::Off | Status::Connecting => ("Connecting", DIM()),
        Status::Connected => ("Connected", DIM()),
        Status::Missing => ("Discord is not running", DIM()),
        Status::Silent => ("Discord is not answering", DIM()),
        Status::Refused => ("Discord did not accept hexed", WARN()),
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    text_at(ui, rect.left_center(), text, theme::ui(12.0), color, rect.width());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

// ---------------------------------------------------------------- Shortcuts

const GROUPS: [&str; 6] = ["File", "Edit", "Navigate", "Analyze", "View", "Debug"];

fn group(c: Cmd) -> usize {
    use Cmd::*;
    match c {
        Open | Save | SaveAs | Reload | Close | NextTab | PrevTab => 0,
        Undo | Redo | Copy | CopyAs(_) | CopyOffset | Paste | SelectAll | SaveSelection | Transform | Rewrite | Nop | InvertBranch | ForceBranch | Revert | ExportPatches | ToggleInsert => 1,
        Palette | Ask | Goto | GotoSymbol | Back | Forward | Follow | FollowInTab | FollowBeside | Definition | Pseudocode | Graph | CountFromHere | NextSibling | PrevSibling | Find | FindNext | FindPrev | NextDiff | PrevDiff => 2,
        DebugRun | DebugAttach | DebugPause | DebugStop | DebugDetach | DebugRestart | StepInto | StepOver | StepOut | RunToCursor | ToggleBreakpoint | ShowNext | ToggleDebugPanel | FocusDebugPanel | LogHere | Condition | LookBack | LookAhead | Record | RunUntil
        | WhereFrom | ThisIsInput | GoOnHere | RunOut | RunToNew | FlipBranch | Skip | Hold | KeepValue | Learn | NewRound | Forget | SamePlace | CompareModule | ModuleAsFile | BreakOnWrite
        | BreakOnUse | StopAtThrow | StopAtLoad | StopAtThread | StopAtText | StopAtAll | LogAll => 5,
        Explain | WhyStopped | Assistant | AllowOnce | Deny | Rename | InterpretAs | Untype | TypeFromUse | AddNote | LoadSymbols | DownloadSymbols | Xrefs | Bookmark | Signature | UniqueSignature | Compare | EndCompare | ToggleEndian | ClassHere | NewClass | ImportClasses | ExportClasses | WhoWrites | WhoUses | WorkOutFields => 3,
        Show(_) | AssistantSetup | Classes | ToggleLeft | ToggleRight | ToggleToolbar | ToggleGutter | ToggleStructures | StructureNames | Columns(_) | Preferences | Theme | NextTheme | FullLight | Shortcuts => 4,
    }
}

/// Keys the grid handles itself, which are not commands with a shortcut of their own.
const GRID: &[(&str, &str)] = &[
    ("Move", "Arrows"),
    ("Move 8 bytes", "Ctrl Left / Right"),
    ("Start or end of row", "Home / End"),
    ("Start or end of file", "Ctrl Home / End"),
    ("Extend the selection", "Shift + any move"),
    ("Switch between hex and text", "Tab"),
    ("From the disassembly to its pseudocode and back", "Tab"),
    ("From there to the bytes", "Shift Tab"),
    ("Disassembly as a graph, and back", "Space"),
    ("Pseudocode as a graph, and back", "Shift Space"),
    ("Clear the selection", "Escape"),
    ("Select like bytes", "Double-click"),
    ("Select a row", "Triple-click"),
    ("Delete, in insert mode", "Delete"),
];

/// What the wheel and the mouse do in every pane.
const PANES: &[(&str, &str)] = &[
    ("Zoom a pane", "Ctrl + scroll"),
    ("Zoom everything", "Ctrl Shift + scroll"),
    ("Move sideways", "Shift + scroll"),
    ("Move a pane", "Drag its title"),
    ("Move it to a window of its own", "Drag it out"),
    ("Fill the window, or go back", "Double-click its title"),
    ("Resize panes", "Drag between them"),
];

/// The name of a command as it stands below the title of its group.
fn plain(name: &str) -> String {
    capital(name.strip_prefix("Debug: ").unwrap_or(name).trim_end_matches('…'))
}

fn shortcuts(ui: &mut Ui) -> Outcome {
    let qid = Id::unique("shortcut-query");
    let mut query: String = ui.data(|d| d.get_temp(qid)).unwrap_or_default();
    ui.horizontal(|ui| {
        heading(ui, if commands::hands() == Hands::X64dbg { "Keyboard shortcuts, as in x64dbg" } else { "Keyboard shortcuts" });
        let w = 240.0f32.min(ui.available_width());
        ui.add_space(ui.available_width() - w);
        field(ui, search_id(), &mut query, "Filter", ph::MAGNIFYING_GLASS, false, false);
    });
    ui.add_space(14.0);

    let q = query.trim().to_lowercase();
    let defs: Vec<Def> = commands::all();
    let hit = |name: &str, keys: &str| q.is_empty() || name.to_lowercase().contains(&q) || keys.to_lowercase().contains(&q);
    let mut groups: Vec<(&str, Vec<(String, String)>)> = vec![];
    for (g, title) in GROUPS.iter().enumerate() {
        let panels = |d: &&Def| matches!(d.cmd, Cmd::Show(_));
        let mut rows: Vec<(String, String)> = defs.iter().filter(|d| d.shortcut().is_some() && group(d.cmd) == g && !panels(d)).map(|d| (plain(&d.name), d.keys())).collect();
        // That many near-identical rows say less than one.
        let many: Vec<&Def> = defs.iter().filter(|d| group(d.cmd) == g && panels(d)).collect();
        if let (Some(a), Some(b)) = (many.first(), many.last()) {
            if q.is_empty() {
                rows.insert(0, ("Show a side panel".into(), format!("{} to {}", a.keys(), b.keys().trim_start_matches("Ctrl "))));
            } else {
                rows.extend(many.iter().map(|d| (d.name.clone(), d.keys())));
            }
        }
        groups.push((title, rows));
    }
    let own = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
    let mut rows: Vec<(String, String)> = Do::ALL.iter().filter_map(|d| Some((d.label().to_string(), commands::keys(&d.keys()?)))).collect();
    rows.extend(own(PANES));
    groups.push(("Panes", rows));
    groups.push(("In the grid", own(GRID)));
    groups.push(("Single keys in bytes and code", commands::singles()));
    groups.push(("In Classes", super::classes::keys::listed()));
    groups.push(("In Find anything", own(super::palette::PREFIXES)));
    for g in &mut groups {
        let all = q.len() > 2 && g.0.to_lowercase().starts_with(&q);
        g.1.retain(|(a, b)| all || hit(a, b));
    }
    groups.retain(|g| !g.1.is_empty());

    let height = (ui.ctx().content_rect().height() - 200.0).clamp(160.0, 540.0);
    if groups.is_empty() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, "No shortcut matches", medium(13.0), DIM());
    } else {
        ScrollArea::vertical().id_salt("shortcuts").max_height(height).min_scrolled_height(height).auto_shrink(false).show(ui, |ui| {
            let size = |g: &(&str, Vec<(String, String)>)| g.1.len() + 2;
            let half = groups.iter().map(size).sum::<usize>().div_ceil(2);
            // Fill the left column first, keeping reading order.
            let mut used = 0;
            let split = groups.iter().take_while(|g| {
                let fits = used == 0 || used + size(g) / 2 <= half;
                used += size(g);
                fits
            });
            let split = split.count();
            ui.spacing_mut().item_spacing.x = 34.0;
            ui.columns(2, |cols| {
                for (c, part) in cols.iter_mut().zip([&groups[..split], &groups[split..]]) {
                    for (title, rows) in part {
                        c.label(egui::RichText::new(*title).font(medium(12.0)).color(LINK()));
                        c.add_space(4.0);
                        for (name, keys) in rows {
                            let (r, _) = c.allocate_exact_size(vec2(c.available_width(), 23.0), Sense::hover());
                            let edge = text_right(c, r.right_center() - vec2(8.0, 0.0), keys, theme::ui(12.0), DIM());
                            text_at(c, r.left_center(), name, theme::ui(12.5), TEXT(), edge - r.left() - 12.0);
                        }
                        c.add_space(16.0);
                    }
                }
            });
        });
    }
    ui.data_mut(|d| d.insert_temp(qid, query));
    Outcome::Stay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_as_hex_or_text() {
        assert_eq!(parse_key("5A c3"), Ok(vec![0x5A, 0xC3]));
        assert_eq!(parse_key("\"ab\""), Ok(b"ab".to_vec()));
        assert_eq!(parse_key("'k'"), Ok(b"k".to_vec()));
        assert_eq!(parse_key("\"ab"), Err("Add a closing quote"));
        assert_eq!(parse_key("\""), Err("Add a closing quote"));
        assert!(parse_key("5").is_err());
        assert_eq!(parse_key("  "), Err(""));
    }
}
