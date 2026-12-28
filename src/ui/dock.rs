//! The right dock: data inspector above, disassembly below.
pub mod graph;

use super::{
    anim,
    app::App,
    card,
    cut,
    commands::{self, Cmd},
    debug,
    doc::{Action, Doc},
    look::{self, Look, Phase},
    menus::{self, Item, Table},
    moment,
    moments::{self, Moment},
    panels::{common::link, types as panel},
    panes::{self, View, zoom},
    parts::{self, Kind as Of},
    remark,
    settings::Settings,
    shape_ui, source, stage,
    theme::{self, *},
    themes::{self, Here, Mark, Wash},
    widgets::*,
};
use crate::{
    core::{
        ask::Mistake,
        export::Format,
        inspect::{self, Kind},
    },
    dbg::moment::When,
    re::{
        assemble,
        disasm::{self, Flow, Insn, Tok},
        eval::{self, Operand},
        evidence::Evidence,
        flow::Want,
        graph::{Failed, Graph, Ways},
        image::{Arch, Image, Symbol},
        phrase::{Tone, Word, plain},
        types::{self, read, win32},
    },
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, CursorIcon, Event, EventFilter, FontSelection, Id, Key, Layout, Popup, PopupCloseBehavior, Rect, RectAlign, Role, ScrollArea, Sense, Stroke,
    StrokeKind, TextEdit, Ui, UiBuilder, WidgetInfo, pos2, style::ScrollAnimation, text::{CCursorRange, LayoutJob, TextFormat, TextWrapping}, vec2,
};
use std::ops::Range;

/// Commands that belong to the listing.
pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    match cmd {
        Cmd::Rewrite => {}
        // Of the two that can show boxes the one that was used last.
        Cmd::Graph if app.source.pseudo.last && app.panes.is_open(View::Pseudo) => {
            app.settings.pseudo_graph = !app.settings.pseudo_graph;
            ctx.request_repaint();
            return true;
        }
        Cmd::Graph => {
            switch(app, ctx);
            return true;
        }
        _ => return false,
    }
    let at = app.active;
    let Some(d) = app.docs.get_mut(at) else { return true };
    let Some(i) = d.insn_at(d.focus().start) else { return true };
    let drawn = d.disasm.light.drawn;
    // Where this pane shows no listing, the one that follows does it.
    let pane = if drawn { None } else { Some(rewrite_id()) };
    d.rows.rewrite = Some(remark::Rewrite { at: i.offset, text: i.text(), told: false, pane, open: false });
    if drawn {
        // This is the pane's own, so the field opens in no other.
        d.disasm.scroll_to = Some(0);
    } else {
        app.act(ctx, Action::Reveal(View::Disassembly));
    }
    ctx.request_repaint();
    true
}

/// From the list to the graph and back. Where there is nothing to see of either, the graph comes up.
fn switch(app: &mut App, ctx: &Context) {
    let drawn = app.doc().is_some_and(|d| d.disasm.light.drawn);
    app.settings.graph = !(app.settings.graph && drawn);
    if app.settings.graph && let Some(d) = app.doc() {
        let why = match Graph::read(d.buffer.view(), d.image.as_ref(), d.mode(), d.code()) {
            Err(Failed::NoFunction) => Some("There is no function at the cursor, so the list stays until there is one".into()),
            Err(Failed::TooLarge(n)) => Some(format!("This function has {} blocks, which is too much for a graph", commas(n as u64))),
            Ok(g) if g.find(d.code()).is_none() => Some("No way through the function leads to the cursor, so the list stays until one does".into()),
            Ok(g) if !g.fits() => Some(format!("The {} blocks of this function lead to each other in too many ways for a graph", commas(g.blocks.len() as u64))),
            Ok(_) => None,
        };
        if let Some(why) = why {
            app.act(ctx, Action::Toast(why));
        }
    }
    if !drawn {
        app.act(ctx, Action::Reveal(View::Disassembly));
    }
    ctx.request_repaint();
}

/// The bytes that `text` stands for in place of an instruction. Called as it is typed.
pub fn rewritten(doc: &Doc, i: &Insn, text: &str) -> Result<Vec<u8>, Mistake> {
    let old = doc.buffer.view().slice(i.offset..i.offset + i.len);
    assemble::again(text, &old, i.va, doc.arch().0, doc.image.as_ref())
}

// ---------------------------------------------------------------- Meaning

/// Printable text at `offset`, quoted, if there plausibly is some.
fn string_at(doc: &Doc, offset: u64) -> Option<String> {
    let b = doc.buffer.view().slice(offset..offset + 96);
    let ok = |c: &u8| (0x20..0x7F).contains(c) || matches!(c, b'\n' | b'\t' | b'\r');
    let narrow: String = b.iter().take_while(|c| ok(c)).map(|&c| c as char).collect();
    let wide: String = b.chunks_exact(2).take_while(|c| c[1] == 0 && ok(&c[0])).map(|c| c[0] as char).collect();
    (narrow.len().max(wide.len()) >= 4).then(|| if wide.len() > narrow.len() { format!("L{wide:?}") } else { format!("{narrow:?}") })
}

/// What is at an address, in a few words, and where that is in the file.
fn whats_at(doc: &Doc, va: u64) -> Option<(String, u64)> {
    let img = doc.image.as_ref()?;
    let to = img.va_to_offset(va)?;
    let text = || {
        if let Some(n) = img.name_at(va) {
            return n.to_string();
        }
        let code = img.section_at(to).is_some_and(|s| s.exec);
        if let Some(t) = string_at(doc, to).filter(|_| !code) {
            return t;
        }
        if let Some(m) = doc.know.marks.at(to).last() {
            return field_path(doc, to).map_or_else(|| panel::title(m), |f| f.0);
        }
        // Far from the last name, the section says more.
        let near = img.locate(va).filter(|n| n.rsplit_once('+').is_none_or(|(_, d)| d.len() <= 3));
        near.unwrap_or_else(|| img.section_at(to).map_or(format!("{va:X}"), |s| format!("{}+{:X}", s.name, to - s.offset)))
    };
    Some((text(), to))
}

/// The field at `offset`, such as `IMAGE_FILE_HEADER.Machine`, and its bytes.
pub(super) fn field_path(doc: &Doc, offset: u64) -> Option<(String, Range<u64>)> {
    let around = doc.know.marks.at(offset);
    let m = around.last()?;
    // What the user called it beats what it is.
    let whole = if m.origin == types::Origin::User && !m.name.is_empty() { m.name.clone() } else { read::name(&m.ty) };
    let Some(p) = read::place(&doc.know.types, &m.ty, m.range.start, offset) else { return Some((if m.name.is_empty() { whole } else { m.name.clone() }, m.range.clone())) };
    // In an array the element's number already says it is one, and a text is read as a whole.
    let path = if p.path.is_empty() { whole } else if p.path.starts_with('[') { format!("{}{}", whole.rsplit_once('[').map_or(&*whole, |w| w.0), p.path) } else { format!("{whole}.{}", p.path) };
    Some((path, p.range))
}

/// The symbol exactly at `va`.
fn symbol_at(doc: &Doc, va: u64) -> Option<&Symbol> {
    // Only the assembled image is sure to list its symbols by address.
    let v = &doc.know.image.as_ref()?.symbols;
    v.get(v.partition_point(|s| s.va < va)).filter(|s| s.va == va)
}

/// `new` as it goes in place of the first of these instructions, filled up with ones that do nothing,
/// and how many it covers. `None` if it is longer than all of them.
fn fitted(insns: &[Insn], mut new: Vec<u8>) -> Option<(Vec<u8>, usize)> {
    let mut len = 0;
    let n = insns.iter().position(|i| {
        len += i.len as usize;
        len >= new.len()
    })?;
    new.resize(len, 0x90);
    Some((new, n + 1))
}

/// One quiet line for the position itself: the field it is in, and the name it is near.
/// Always takes the same room, so nothing below moves with the cursor.
fn here(ui: &mut Ui, doc: &mut Doc, at: u64, bytes: &[u8], hover: &mut Option<Range<u64>>, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let (l, r, y) = (rect.left() + 8.0, rect.right() - 6.0, rect.center().y - 1.0);
    let font = theme::ui(11.5);
    let guid = bytes.first_chunk::<16>().and_then(win32::guid).map(|g| (g.to_string(), at..at + 16));
    let field = guid.or_else(|| field_path(doc, at));
    let img = doc.image.as_ref();
    let near = img.and_then(|i| i.locate(i.offset_to_va(at)?));
    let near = near.or_else(|| Some(img?.section_at(at)?.name.clone())).unwrap_or_default();
    let Some((path, range)) = field else {
        text_at(ui, pos2(l, y), &near, font, FAINT(), r - l);
        return;
    };
    let g = galley(ui, &path, font.clone(), DIM(), r - l);
    let w = g.size().x;
    let hit = Rect::from_min_max(pos2(l - 4.0, rect.top()), pos2(l + w + 4.0, rect.bottom()));
    let resp = ui.interact(hit, panes::id("inspector-here"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("In {path}")));
    let t = anim::hover(ui.ctx(), resp.id, resp.hovered());
    ui.painter().galley_with_override_text_color(pos2(l, y - g.size().y / 2.0), g, theme::mix(theme::mix(DIM(), TEXT(), 0.35), TEXT(), t));
    if resp.hovered() {
        *hover = Some(range);
    }
    if resp.clicked() {
        panel::open(ui.ctx(), panel::View::Cursor);
        actions.push(Action::Reveal(View::Types));
    }
    resp.on_hover_text(format!("{path}\nClick to see every field"));
    let room = r - l - w - 16.0;
    if room > 40.0 {
        let g = galley(ui, &near, font, FAINT(), room);
        ui.painter().galley(pos2(r - g.size().x, y - g.size().y / 2.0), g, FAINT());
    }
}

// ---------------------------------------------------------------- Inspector

const COMMON: [Kind; 12] = [Kind::Bin, Kind::U8, Kind::I8, Kind::U16, Kind::I16, Kind::U32, Kind::I32, Kind::U64, Kind::I64, Kind::F32, Kind::F64, Kind::Utf8];
const NUMBERS: [Kind; 8] = [Kind::U8, Kind::I8, Kind::U16, Kind::I16, Kind::U32, Kind::I32, Kind::U64, Kind::I64];
const RARE: [Kind; 9] = [Kind::F16, Kind::Uleb, Kind::Sleb, Kind::Utf16, Kind::Guid, Kind::Time32, Kind::Time64, Kind::FileTime, Kind::DosTime];
const ROW: f32 = 21.0;
const LABEL_W: f32 = 74.0;
/// Width of a card at most.
const CARD: f32 = 460.0;

/// Its control in the title. Returns where that begins.
pub(super) fn inspector_tools(ui: &mut Ui, rect: Rect, doc: &mut Doc) -> f32 {
    let ends = rect.with_min_x(rect.right() - 84.0);
    let mut child = ui.new_child(UiBuilder::new().max_rect(ends).layout(Layout::left_to_right(Align::Center)));
    segmented(&mut child, "endian", &[(true, "LE"), (false, "BE")], &mut doc.little_endian);
    ends.left()
}

/// For code: what the instruction does, up to four operands and its bytes as numbers. For data: its
/// bytes as everything they may be. As high in both cases.
pub fn inspector(ui: &mut Ui, doc: &mut Doc, look: &Look, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut lit = None;
    let hover = &mut lit;
    let more_id = panes::id("inspector-more");
    let mut more = ui.data(|d| d.get_temp(more_id)).unwrap_or(false);
    let (at, _) = doc.newest();
    // What is being typed was meant for the bytes it was read from.
    let id = panes::id(("inspector-at", doc.id));
    if ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(id, at), at)) != at {
        doc.inspect_edit = None;
    }
    let bytes = doc.buffer.view().slice(at..at + 32).into_owned();
    let code = doc.image.as_ref().and_then(|i| i.section_at(at)).is_some_and(|s| s.exec);
    let insn = doc.insn_at(at).filter(|i| code && i.flow != Flow::Invalid);
    let innermost = look.moment.map(|m| m.innermost());
    let look = &Look { moment: innermost.as_ref(), ..*look };
    if !insn.as_ref().is_some_and(|i| sentence(ui, doc, look, i, actions)) {
        here(ui, doc, at, &bytes, hover, actions);
    }
    ui.add_space(2.0);

    ScrollArea::vertical().id_salt("inspector").auto_shrink(false).show(ui, |ui| {
        if let Some(i) = &insn {
            let all = card::slots(&look.on(doc), i);
            for n in 0..card::SLOTS {
                operand_row(ui, doc, look, i, n, all.get(n), actions);
            }
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let x = text_at(ui, pos2(rect.left() + 8.0, rect.center().y), "Bytes as numbers", theme::ui(11.0), FAINT(), rect.width() - 16.0);
            ui.painter().hline(x + 8.0..=rect.right() - 6.0, rect.center().y, Stroke::new(1.0, LINE()));
            for k in NUMBERS {
                value_row(ui, doc, k, at, &bytes, hover, actions);
            }
            return;
        }
        for k in COMMON {
            value_row(ui, doc, k, at, &bytes, hover, actions);
        }
        let (rect, resp) = row(ui, ROW, false);
        let t = anim::toggle(ui.ctx(), more_id.with("t"), more, 0.16);
        let c = if resp.hovered() { TEXT() } else { FAINT() };
        ui.painter().text(pos2(rect.left() + 8.0, rect.center().y), Align2::LEFT_CENTER, if more { ph::CARET_DOWN } else { ph::CARET_RIGHT }, theme::icon(11.0), c);
        text_at(ui, pos2(rect.left() + 24.0, rect.center().y), "Dates, GUID and variable length", theme::ui(12.0), c, rect.width() - 30.0);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, more, "More types"));
        if resp.clicked() {
            more = !more;
            ui.data_mut(|d| d.insert_temp(more_id, more));
        }
        if t > 0.0 {
            let full = ROW * RARE.len() as f32;
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), full * t), Sense::hover());
            let mut inner = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(area.min, vec2(area.width(), full))));
            inner.shrink_clip_rect(area);
            inner.multiply_opacity(t);
            for k in RARE {
                value_row(&mut inner, doc, k, at, &bytes, hover, actions);
            }
        }
    });
    if lit.is_some() {
        doc.view.highlight = lit;
    }
}

/// What the program was asked for last is still true of the last stop, but no longer of the program.
fn stale(ui: &mut Ui, look: &Look) {
    if look.phase == Phase::Running && look.moment.is_some() && !look.looks() {
        ui.multiply_opacity(0.6);
    }
}

/// What the instruction will do, if the program is there, or what it calls. In the room that the line
/// for the position has otherwise. Returns whether there was anything to say.
fn sentence(ui: &mut Ui, doc: &Doc, look: &Look, i: &Insn, actions: &mut Vec<Action>) -> bool {
    let ev = look.on(doc);
    let next = ev.moment.filter(|_| card::is_next(&ev, i));
    let read = next.and_then(|m| eval::read(&remark::bytes(&ev, i), i.va.wrapping_add(ev.slide), ev.bits(), m, &ev));
    let words = read.map(|r| r.sentence).filter(|s| !s.is_empty()).or_else(|| card::signature(&ev, i));
    let Some(words) = words else { return false };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let said = plain(&words);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &said));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect));
    stale(&mut ui, look);
    if let Some(l) = phrase(&ui, panes::id("inspector-says"), pos2(rect.left() + 8.0, rect.center().y - 1.0), &words, 11.5, rect.width() - 14.0) {
        actions.push(look::follow(l));
    }
    resp.on_hover_text(said);
    true
}

/// One operand, or one thing a call is given: its name, its value and what that is. Takes its room
/// also without one, so nothing below it moves.
fn operand_row(ui: &mut Ui, doc: &Doc, look: &Look, i: &Insn, n: usize, o: Option<&Operand>, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let Some(o) = o.filter(|_| ui.is_rect_visible(rect)) else { return };
    let ev = look.on(doc);
    let resp = ui.interact(rect, panes::id(("operand", n)), Sense::click());
    let y = rect.center().y;
    let right = rect.right() - 6.0;
    // Where it lies, or where it leads.
    let to = o.address.or(o.value.filter(|v| remark::leads(&ev, *v).is_some_and(|w| w.link.is_some())));
    if resp.hovered() {
        ui.painter().rect_filled(rect, 5.0, HOVER());
    }
    let name = card::called(o);
    let mut said = name.to_string();
    {
        let ui = &mut ui.new_child(UiBuilder::new().max_rect(rect));
        stale(ui, look);
        let left = rect.left() + 8.0;
        let color = if o.name.is_some() { LINK() } else { theme::mix(DIM(), TEXT(), 0.4) };
        let end = text_at(ui, pos2(left, y), name, mono(11.5), color, (rect.width() * 0.55).max(LABEL_W - 10.0));
        let mut x = (end + 10.0).max(rect.left() + LABEL_W);
        // The number that stands there anyway needs no second telling.
        let written = o.text.starts_with(|c: char| c.is_ascii_digit());
        if let Some(v) = o.value.filter(|_| !written) {
            let v = format!("{v:X}");
            x = text_at(ui, pos2(x, y), &v, mono(12.5), TEXT(), right - x) + 10.0;
            said += &format!(" = {v}");
        }
        let about = o.value.and_then(|v| remark::leads(&ev, v)).or_else(|| (o.span.is_empty() && o.value.is_none() && !o.text.starts_with("arg")).then(|| Word::new(&o.text, Tone::Quiet)));
        if let Some(w) = about.filter(|_| right - x > 24.0) {
            let code = w.tone != Tone::Quiet;
            text_at(ui, pos2(x, y), &w.text, if code { mono(11.0) } else { theme::ui(11.0) }, if w.tone == Tone::Name { LINK() } else { DIM() }, right - x);
            said += &format!(", {}", w.text);
        }
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &said));
    if resp.clicked() && let Some(to) = to {
        actions.push(Action::GotoAddress(to));
    }
    let resp = if to.is_some() { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    let mut lines = if near(&resp) { card::of(&ev, i, Some(n)) } else { vec![] };
    if look.phase == Phase::Running && !look.looks() && ev.moment.is_some() && let Some(l) = lines.first_mut() {
        l.push(Word::new(", a moment ago", Tone::Quiet));
    }
    beside(ui, &doc.rows.calm, &resp, &lines, actions);
    zoom::steady(ui.ctx(), || resp.context_menu(|ui| {
        if let Some(to) = to
            && menu_item(ui, ph::ARROW_ELBOW_DOWN_RIGHT, "Go there", "")
        {
            actions.push(Action::GotoAddress(to));
        }
        let register = i.tokens.iter().any(|t| t.0 == Tok::Register && t.1 == o.text).then(|| card::register(&o.text)).flatten();
        // Of a text that a call is given, who wrote it says more than who passed it on.
        let text = o.value.filter(|v| o.span.is_empty() && remark::leads(&ev, *v).is_some_and(|w| w.tone == Tone::Text));
        let want = o.address.filter(|_| o.size > 0).map(|a| Want::Memory(a..a + o.size as u64)).or(register.map(Want::Register)).or(text.map(|v| Want::Memory(v..v + 1)));
        if let Some(want) = want.filter(|_| ev.moment.is_some())
            && menu_item(ui, ph::ARROW_BEND_UP_LEFT, "Where this came from", "")
        {
            actions.push(Action::WhereFrom(want));
        }
        if let Some(v) = o.value
            && menu_item(ui, ph::COPY, "Copy value", "")
        {
            actions.push(Action::CopyText(format!("{v:X}"), "Value copied"));
        }
        if let Some(a) = o.address
            && menu_item(ui, ph::HASH, "Copy address", "")
        {
            actions.push(Action::CopyText(format!("{a:X}"), "Address copied"));
        }
    }));
}

/// So much at the end of a row with something cut in it brings out the rest.
const DOTS: f32 = 48.0;

/// Whether the card of this may be open: the pointer is on it, or on its way to a link on the card.
fn near(resp: &egui::Response) -> bool {
    resp.hovered() || resp.is_tooltip_open()
}

/// The card, to the left of what it is about. Code that moved under a resting pointer opens none.
fn beside(ui: &Ui, calm: &remark::Calm, resp: &egui::Response, lines: &[Vec<Word>], actions: &mut Vec<Action>) {
    let rests = calm.pointer.is_some() && ui.input(|i| i.pointer.latest_pos()) == calm.pointer;
    if lines.is_empty() || rests || resp.context_menu_opened() {
        return;
    }
    let mut tip = egui::Tooltip::for_enabled(resp);
    tip.popup = tip.popup.align(RectAlign::LEFT_START).align_alternatives(&[RectAlign::LEFT_END, RectAlign::BOTTOM_START, RectAlign::TOP_START]);
    tip.gap(12.0).width(CARD).show(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, line) in lines.iter().enumerate() {
            if let Some(l) = phrases(ui, resp.id.with(("card", n)), line, 11.5, CARD) {
                actions.push(look::follow(l));
            }
        }
    });
}

/// The same bytes read as signed say nothing new unless the sign bit is set.
fn redundant(k: Kind, value: &str, bytes: &[u8], le: bool) -> bool {
    let unsigned = match k {
        Kind::I8 => Kind::U8,
        Kind::I16 => Kind::U16,
        Kind::I32 => Kind::U32,
        Kind::I64 => Kind::U64,
        Kind::Sleb => Kind::Uleb,
        _ => return false,
    };
    inspect::decode(unsigned, bytes, le).is_some_and(|u| u.0 == value)
}

fn value_row(ui: &mut Ui, doc: &mut Doc, k: Kind, at: u64, bytes: &[u8], hover: &mut Option<Range<u64>>, actions: &mut Vec<Action>) {
    let decoded = inspect::decode(k, bytes, doc.little_endian);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let id = panes::id(("inspect", k.label()));
    let resp = ui.interact(rect, id, Sense::click());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let y = rect.center().y;
    let value_x = rect.left() + LABEL_W;
    let width = rect.right() - value_x - 6.0;
    let editing = doc.inspect_edit.as_ref().is_some_and(|e| e.0 == k);
    let over = resp.hovered() && decoded.is_some();
    if over && !editing {
        ui.painter().rect_filled(rect, 5.0, HOVER());
        let n = decoded.as_ref().map_or(1, |d| d.1) as u64;
        *hover = Some(at..at + n);
    }
    let label = if decoded.is_none() { theme::mix(FAINT(), BG(), 0.35) } else if over || editing { DIM() } else { FAINT() };
    text_at(ui, pos2(rect.left() + 8.0, y), k.label(), mono(11.5), label, LABEL_W - 10.0);

    if editing {
        edit(ui, doc, k, at, Rect::from_min_max(pos2(value_x - 6.0, rect.top()), pos2(rect.right(), rect.bottom())), actions);
        return;
    }
    let Some((mut value, len)) = decoded else {
        text_at(ui, pos2(value_x, y), "–", mono(12.5), theme::mix(FAINT(), BG(), 0.5), width);
        return;
    };
    // A character no font can draw is better named than shown as a box.
    if matches!(k, Kind::Utf8 | Kind::Utf16)
        && let Some(c) = value.chars().next()
        && !ui.fonts_mut(|f| f.has_glyph(&mono(12.5), c))
    {
        value = format!("U+{:04X}", c as u32);
    }
    let color = if redundant(k, &value, bytes, doc.little_endian) { FAINT() } else { TEXT() };
    // Long values shrink a little before they are cut.
    let natural = value.chars().count() as f32 * ui.fonts_mut(|f| f.glyph_width(&mono(12.5), '0'));
    let size = (12.5 * width / natural.max(1.0)).clamp(10.0, 12.5);
    let end = text_at(ui, pos2(value_x, y), &value, mono((size * 4.0).floor() / 4.0), color, width);
    meaning(ui, doc, k, &bytes[..len.min(bytes.len())], end + 10.0, rect, actions);
    let resp = if natural * size / 12.5 > width + 0.5 { resp.on_hover_text(egui::RichText::new(&value).font(mono(12.0)).color(TEXT())) } else { resp };
    let editable = k.editable();
    if over && editable {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
        ui.painter().hline(value_x..=end, rect.bottom() - 3.0, Stroke::new(1.0, LINE_STRONG()));
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}: {value}", k.label())));
    if resp.clicked() && editable {
        let text = match k {
            Kind::Utf8 | Kind::Utf16 => value.chars().next().filter(|_| !value.starts_with("U+")).map(String::from).unwrap_or_default(),
            _ => value.clone(),
        };
        doc.inspect_edit = Some((k, text.clone()));
        let field = panes::id("inspect-field");
        let mut st = TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::select_all_str(&text)));
        TextEdit::store_state(ui.ctx(), field, st);
        ui.memory_mut(|m| m.request_focus(field));
    }
    zoom::steady(ui.ctx(), || resp.context_menu(|ui| {
        ui.set_width(210.0);
        if menu_item(ui, ph::COPY, "Copy value", "") {
            actions.push(Action::CopyText(value.clone(), "Value copied"));
        }
        let raw = &bytes[..len.min(bytes.len())];
        if menu_item(ui, ph::COPY_SIMPLE, "Copy bytes", "") {
            actions.push(Action::CopyText(crate::core::export::format(raw, at, Format::Hex), "Bytes copied"));
        }
        if matches!(k, Kind::U8 | Kind::I8 | Kind::U16 | Kind::I16 | Kind::U32 | Kind::I32 | Kind::U64 | Kind::I64) && menu_item(ui, ph::HASH, "Copy as 0x number", "") {
            let digits: String = if doc.little_endian { raw.iter().rev().map(|b| format!("{b:02X}")).collect() } else { raw.iter().map(|b| format!("{b:02X}")).collect() };
            actions.push(Action::CopyText(format!("0x{digits}"), "Value copied"));
        }
        if menu_item(ui, ph::SELECTION, &format!("Select {}", plural(len as u64, "byte", "bytes")), "") {
            actions.push(Action::Select(at..at + len as u64));
        }
    }));
}

/// What a number stands for, after it: where it points, or the constant it is.
fn meaning(ui: &mut Ui, doc: &Doc, k: Kind, raw: &[u8], x: f32, rect: Rect, actions: &mut Vec<Action>) {
    let n = match k {
        Kind::U16 => 2,
        Kind::U32 => 4,
        Kind::U64 => 8,
        _ => return,
    };
    let width = rect.right() - 6.0 - x;
    if raw.len() < n || width < 36.0 {
        return;
    }
    let add = |a: u64, b: &u8| a << 8 | *b as u64;
    let v = if doc.little_endian { raw.iter().rev().fold(0, add) } else { raw.iter().fold(0, add) };
    let y = rect.center().y;
    if n == doc.arch().0.ptr_size()
        && let Some((text, to)) = whats_at(doc, v)
    {
        let g = galley(ui, &format!("→ {text}"), mono(11.0), LINK(), width);
        let hit = Rect::from_min_max(pos2(x - 3.0, rect.top()), pos2(x + g.size().x + 3.0, rect.bottom()));
        let resp = ui.interact(hit, panes::id(("points-to", n)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("Points to {text}")));
        if resp.hovered() {
            ui.painter().hline(x..=x + g.size().x, rect.bottom() - 3.0, Stroke::new(1.0, fade(LINK(), 0.7)));
        }
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, LINK());
        if resp.clicked() {
            actions.push(Action::Goto(to));
        }
        resp.on_hover_ui(|ui| preview(ui, doc, v, to));
        return;
    }
    let all = win32::constants(v, n as u8);
    if let Some((_, name)) = all.first() {
        let g = galley(ui, name, mono(10.5), DIM(), width);
        let resp = ui.interact(Rect::from_min_max(pos2(x, rect.top()), pos2(x + g.size().x, rect.bottom())), panes::id(("constant", n)), Sense::hover());
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, DIM());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, *name));
        let list: Vec<String> = all.iter().take(8).map(|(kind, name)| format!("{name} ({kind})")).collect();
        resp.on_hover_text(list.join("\n"));
    }
}

/// A look at an address without going there.
fn preview(ui: &mut Ui, doc: &Doc, va: u64, to: u64) {
    ui.set_max_width(420.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    let line = |ui: &mut Ui, text: &str, font: egui::FontId, color: Color32| passage(ui, text, font, color, 410.0);
    let img = doc.image.as_ref();
    let name = img.and_then(|i| i.locate(va)).unwrap_or_else(|| format!("{va:X}"));
    line(ui, &name, mono(12.0), TEXT());
    let sec = img.and_then(|i| i.section_at(to));
    let mut about = format!("{va:X}");
    if let Some(s) = sec {
        about += &format!(" in {}", s.name);
    }
    if let Some(s) = symbol_at(doc, va).filter(|s| !s.detail.is_empty()) {
        about += &format!(", {}", s.detail);
    }
    line(ui, &about, theme::ui(11.5), DIM());
    ui.add_space(4.0);
    if sec.is_some_and(|s| s.exec) {
        for i in disasm::disassemble(doc.buffer.view(), img, doc.mode(), to, 6) {
            line(ui, &i.text(), mono(11.0), theme::mix(DIM(), TEXT(), 0.4));
            if i.flow == Flow::Ret {
                break;
            }
        }
        return;
    }
    if let Some(m) = doc.know.marks.at(to).last() {
        line(ui, &format!("{} {}", read::name(&m.ty), m.name), mono(11.0), theme::mix(DIM(), TEXT(), 0.4));
        let v = read::value(&doc.env(), &m.ty, m.range.start);
        if !v.is_empty() {
            line(ui, &v, mono(11.0), theme::mix(DIM(), TEXT(), 0.4));
        }
    } else if let Some(s) = string_at(doc, to) {
        line(ui, &s, mono(11.0), theme::mix(DIM(), TEXT(), 0.4));
    } else {
        let b = doc.buffer.view().slice(to..to + 16);
        line(ui, &crate::core::export::format(&b, to, Format::Hex), mono(11.0), theme::mix(DIM(), TEXT(), 0.4));
    }
}

fn edit(ui: &mut Ui, doc: &mut Doc, k: Kind, at: u64, rect: Rect, actions: &mut Vec<Action>) {
    let Some((_, text)) = &mut doc.inspect_edit else { return };
    let encoded = inspect::encode(k, text, doc.little_endian);
    let error = encoded.as_ref().err().filter(|_| !text.trim().is_empty());
    let p = ui.painter();
    if error.is_some() {
        p.rect_stroke(rect, 5.0, Stroke::new(1.0, ERROR()), StrokeKind::Inside);
    } else {
        accent_outline(p, rect, 5.0, 1.0, BG());
    }
    let mut right = rect.right() - 6.0;
    if let Some(e) = error {
        right = text_right(ui, pos2(right, rect.center().y), e, theme::ui(11.0), ERROR()) - 6.0;
    }
    let inner = Rect::from_min_max(pos2(rect.left() + 6.0, rect.top()), pos2(right.max(rect.left() + 40.0), rect.bottom()));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    let resp = child.add(
        TextEdit::singleline(text)
            .id(panes::id("inspect-field"))
            .font(FontSelection::FontId(mono(12.5)))
            .text_color(TEXT())
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    );
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        doc.inspect_edit = None;
    } else if submitted(ui, &resp) {
        match encoded {
            Ok(b) => {
                actions.push(Action::Write(at, b, "Value written"));
                doc.inspect_edit = None;
            }
            // Keep the field open on the mistake instead of throwing the input away.
            Err(_) => resp.request_focus(),
        }
    } else if resp.lost_focus() {
        doc.inspect_edit = None;
    }
}

// -------------------------------------------------------------- Disassembly

const LINE_H: f32 = 20.0;
const PAGE: usize = 400;
const MAX_LISTING: usize = 20_000;
/// Furthest back to look for a function start to decode from.
const SYNC: u64 = 0x1000;
const LANES: usize = 3;

/// Best place to start decoding so that `pos` falls on an instruction boundary.
fn sync_start(doc: &Doc, pos: u64) -> u64 {
    let Some(img) = &doc.image else { return pos };
    // The image takes a while to learn of memory that was laid out anew. Its addresses still hold.
    let layout = doc.live.as_ref().map(|l| &l.layout);
    let Some(va) = layout.map_or_else(|| img.offset_to_va(pos), |l| l.address(pos)) else { return pos };
    if img.name_at(va).is_some() || !img.va_to_offset(va).and_then(|o| img.section_at(o)).is_some_and(|s| s.exec) {
        return pos;
    }
    let start = remark::began(img, va).filter(|b| va - b <= SYNC);
    start.and_then(|b| layout.map_or_else(|| img.va_to_offset(b), |l| l.offset(b))).unwrap_or(pos)
}

fn in_listing(insns: &[Insn], pos: u64) -> Option<usize> {
    let i = insns.partition_point(|i| i.offset + i.len <= pos);
    insns.get(i).filter(|i| i.offset <= pos).map(|_| i)
}

/// Bring the cached listing up to date. Returns whether it was re-anchored.
fn update(doc: &mut Doc, exact: bool) -> bool {
    if exact {
        doc.disasm.light.release();
    }
    doc.disasm.light.drawn = true;
    let moved = doc.follow();
    let cursor = doc.code();
    let (arch, _) = doc.arch();
    // New names change the text of the listing, but only a first image changes what to decode.
    let names = if doc.image.is_some() { doc.revision.max(1) } else { 0 };
    let key = |anchor| Some((anchor, doc.buffer.generation, arch, doc.disasm.thumb, names));
    let context_changed = match (&doc.disasm.key, &key(0)) {
        (Some(a), Some(b)) => (a.2, a.3, a.4 == 0) != (b.2, b.3, b.4 == 0),
        _ => true,
    };
    let lost = in_listing(&doc.disasm.insns, cursor).is_none() && cursor < doc.len();
    // Names that come later, from the symbols, may tell what lies before the cursor.
    let told = doc.disasm.unsure && cursor == doc.disasm.anchor && doc.disasm.key.is_some_and(|k| k.4 != names) && sync_start(doc, cursor) != cursor;
    let re = exact || context_changed || (lost && moved) || told || doc.disasm.insns.is_empty();
    if re {
        doc.disasm.anchor = if exact { cursor } else { sync_start(doc, cursor) };
        doc.disasm.unsure = !exact && doc.disasm.anchor == cursor;
    }
    let k = key(doc.disasm.anchor);
    if re || doc.disasm.key != k {
        // After an edit, decode at least as far as the user had already scrolled.
        let count = if re { PAGE } else { doc.disasm.insns.len().max(PAGE) };
        let mut anchor = doc.disasm.anchor;
        let mut v = disasm::disassemble(doc.buffer.view(), doc.image.as_ref(), doc.mode(), anchor, count);
        if re && anchor != cursor && in_listing(&v, cursor).is_none() {
            anchor = cursor;
            v = disasm::disassemble(doc.buffer.view(), doc.image.as_ref(), doc.mode(), anchor, count);
        }
        doc.disasm.anchor = anchor;
        doc.disasm.insns = v;
        doc.disasm.key = Some((anchor, doc.buffer.generation, arch, doc.disasm.thumb, names));
    }
    if moved || re {
        doc.disasm.scroll_to = in_listing(&doc.disasm.insns, cursor);
    }
    re
}

/// Whether the listing shows the bytes of each instruction, and whether it is to start at the cursor
/// exactly the next time it is drawn.
fn bytes_id() -> Id {
    panes::id("disasm-bytes")
}
fn exact_id() -> Id {
    panes::id("disasm-exact")
}

/// Its controls in the title. Returns where they begin.
/// `written`: whether the pseudocode can be seen.
pub(super) fn disassembly_tools(ui: &mut Ui, rect: Rect, doc: &mut Doc, settings: &mut Settings, written: bool, actions: &mut Vec<Action>) -> f32 {
    let bytes_id = bytes_id();
    let mut show_bytes = ui.data(|d| d.get_temp(bytes_id)).unwrap_or(false);
    let mut tools = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
    tools.spacing_mut().item_spacing.x = 4.0;
    // Beside many tabs all of it is in one menu.
    if rect.width() < 170.0 {
        let more = icon_button(&mut tools, ph::SLIDERS_HORIZONTAL, "How the disassembly is shown", 26.0);
        let has_lines = source::lines(doc, doc.va(doc.code()).unwrap_or_default()).is_some();
        zoom::steady(ui.ctx(), || Popup::menu(&more).show(|ui| {
            let check = |on: bool| if on { ph::CHECK } else { "" };
            if menu_item(ui, check(settings.graph), "Show as a graph", "") {
                actions.push(Action::Run(Cmd::Graph));
            }
            if menu_item(ui, check(show_bytes), "Show instruction bytes", "") {
                ui.data_mut(|d| d.insert_temp(bytes_id, !show_bytes));
            }
            if has_lines && menu_item(ui, check(settings.source_lines), "Show source lines", "") {
                settings.source_lines ^= true;
            }
            if !settings.graph && menu_item(ui, ph::CROSSHAIR, "Disassemble from the cursor", "") {
                ui.data_mut(|d| d.insert_temp(exact_id(), true));
            }
            if menu_item(ui, check(written), "Show pseudocode", "") {
                actions.push(if written { Action::Toggle(View::Pseudo) } else { Action::Run(Cmd::Pseudocode) });
            }
            ui.separator();
            arch_items(ui, doc);
        }));
        return tools.min_rect().left();
    }
    if !settings.graph && icon_button(&mut tools, ph::CROSSHAIR, "Disassemble from the cursor", 26.0).clicked() {
        ui.data_mut(|d| d.insert_temp(exact_id(), true));
        // It may look the same afterwards.
        let to = doc.code_from_data();
        let same = doc.disasm.anchor == to.unwrap_or_else(|| doc.code()) && !doc.disasm.insns.is_empty();
        let place = to.map_or("the cursor".into(), |to| menus::called(doc, to));
        let why = if to.is_some() { ", where these bytes lead" } else { "" };
        actions.push(Action::Toast(format!("The disassembly starts at {place} {}{why}", if same { "already" } else { "now" })));
        ui.ctx().request_repaint();
    }
    if icon_button(&mut tools, if show_bytes { ph::EYE } else { ph::EYE_SLASH }, if show_bytes { "Hide instruction bytes" } else { "Show instruction bytes" }, 26.0).clicked() {
        show_bytes = !show_bytes;
        ui.data_mut(|d| d.insert_temp(bytes_id, show_bytes));
    }
    // Only where there are any.
    if source::lines(doc, doc.va(doc.code()).unwrap_or_default()).is_some() && icon_toggle(&mut tools, ph::FILE_CODE, if settings.source_lines { "Hide source lines" } else { "Show source lines" }, 26.0, settings.source_lines).clicked() {
        settings.source_lines ^= true;
        if !doc.disasm.insns.iter().any(|i| source::line_at(doc, i.va).is_some()) {
            actions.push(Action::Toast(if settings.source_lines { "Source lines are on, but none is known for the code shown here" } else { "Source lines are off" }.into()));
        }
    }
    // Without room the name of the pane and the processor come first: Space does the one, the toolbar has the other.
    let name = galley(&tools, "Disassembly", medium(13.0), Color32::PLACEHOLDER, f32::INFINITY).size().x;
    if tools.available_width() > name + 96.0 && icon_toggle(&mut tools, ph::GRAPH, if settings.graph { "Show as a list  Space" } else { "Show as a graph  Space" }, 26.0, settings.graph).clicked() {
        actions.push(Action::Run(Cmd::Graph));
    }
    // It has to stay where it was clicked to be clicked again, though the pane may have become narrower by that.
    if tools.available_width() > name + if written { 30.0 } else { 126.0 } && icon_toggle(&mut tools, ph::BRACKETS_CURLY, if written { "Hide pseudocode" } else { "Show pseudocode" }, 26.0, written).clicked() {
        actions.push(if written { Action::Toggle(View::Pseudo) } else { Action::Run(Cmd::Pseudocode) });
    }
    if !written || tools.available_width() > name + 60.0 {
        arch_chip(&mut tools, doc);
    }
    tools.min_rect().left()
}

/// Where the listing is, or why it may be nonsense, for its title.
pub(super) fn whereabouts(doc: &Doc) -> String {
    let pos = doc.code();
    match (&doc.image, doc.image.as_ref().and_then(|i| i.section_at(pos))) {
        (Some(_), Some(s)) if !s.exec => format!("{} (not code)", s.name),
        (Some(_), None) => "outside any section".into(),
        (Some(i), Some(_)) => i.offset_to_va(pos).and_then(|va| i.locate(va)).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The headers of a program, which no listing can say anything sensible about, with its entry point. Only in the
/// listing that follows: whoever pins one to a place wants that place.
fn no_code(doc: &Doc) -> Option<(&Image, u64)> {
    let i = doc.image.as_deref().filter(|_| doc.live.is_none() && !doc.disasm.headers && listing_id() == Id::unique("disasm-keys"))?;
    let entry = i.va_to_offset(i.entry?)?;
    let at = doc.code();
    let headers = i.section_at(at).map_or_else(|| i.sections.iter().all(|s| s.size == 0 || at < s.offset), |s| s.name == "headers");
    headers.then_some((i, entry))
}

/// What stands there instead of a listing, with the ways to code. `down`: the keyboard goes to the first of them.
fn elsewhere(ui: &mut Ui, image: &Image, entry: u64, down: bool, actions: &mut Vec<Action>) -> bool {
    let mut anyway = false;
    // In a low pane the ways out matter more than the picture and the air above. No background moves here as in
    // other empty panes, as every program that is opened begins like this.
    let low = ui.available_height() < 210.0;
    let ways = |ui: &mut Ui| {
        if !low {
            ui.add_space((ui.available_height() * 0.28).min(120.0));
            ui.label(egui::RichText::new(ph::CODE).font(theme::icon(30.0)).color(LINE_STRONG()));
            ui.add_space(4.0);
        }
        ui.label(egui::RichText::new("No code here").font(medium(13.0)).color(DIM()));
        ui.label(egui::RichText::new("These are the headers of the file").font(theme::ui(12.0)).color(FAINT()));
        if !low {
            ui.add_space(10.0);
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        let main = source::main_at(image).and_then(|va| image.va_to_offset(va)).map(|at| ("Go to main", at));
        for (i, (name, at)) in main.into_iter().chain([("Go to the entry point", entry)]).enumerate() {
            let r = link(ui, name, true);
            if r.clicked() {
                actions.push(Action::Goto(at));
            }
            if down && i == 0 {
                r.request_focus();
            }
        }
        anyway = link(ui, "Show it as code anyway", false).clicked();
    };
    if low {
        ScrollArea::vertical().id_salt(panes::id("no-code")).auto_shrink(false).show(ui, |ui| ui.vertical_centered(ways));
    } else {
        ui.vertical_centered(ways);
    }
    anyway
}

/// What has the keyboard while the listing does. Different in each pinned pane.
pub(super) fn listing_id() -> Id {
    panes::id("disasm-keys")
}

/// The field in which an instruction is typed anew. Different in each pinned pane.
fn rewrite_id() -> Id {
    panes::id("rewrite-field")
}

/// Where the instruction `n` up from `at` begins, where no listing says it, but not before `start`.
fn above(doc: &Doc, start: u64, mut at: u64, mut n: usize) -> u64 {
    while n > 0 && at > start {
        let last = at - 1;
        // From wherever decoding begins, it falls into step after a few instructions.
        let far = at.saturating_sub(16 * n as u64 + 64).max(start);
        let from = Some(sync_start(doc, last)).filter(|s| *s < last).unwrap_or(far);
        let all = disasm::disassemble(doc.buffer.view(), doc.image.as_ref(), doc.mode(), from, (at - from) as usize);
        let k = all.partition_point(|i| i.offset < at);
        (at, n) = match k.checked_sub(1).map(|k| &all[k]) {
            Some(i) if i.offset + i.len == at && k >= n => return all[k - n].offset,
            Some(i) if i.offset + i.len == at => (from, n - k),
            _ => (last, n - 1),
        };
    }
    at
}

/// The function around an offset as far as names tell, or else its section, or the file.
fn function(doc: &Doc, at: u64) -> Range<u64> {
    let within = |i: &Image| {
        let (va, all) = (i.offset_to_va(at)?, i.section_at(at)?.range());
        let start = remark::began(i, va).and_then(|b| i.va_to_offset(b)).unwrap_or(all.start);
        let end = i.named_from(va + 1).next().and_then(|n| i.va_to_offset(n)).filter(|e| (at + 1..all.end).contains(e));
        Some(start..end.unwrap_or(all.end))
    };
    doc.image.as_deref().and_then(within).unwrap_or(0..doc.len())
}

/// Bring the position of the listing into sight again, wherever that was scrolled to.
pub(super) fn return_to(doc: &mut Doc) {
    doc.disasm.scroll_to = in_listing(&doc.disasm.insns, doc.code());
}

/// Go to an instruction in the listing, which is loaded around it if it is not there.
fn reach(doc: &mut Doc, at: u64) {
    doc.pick(at..at + 1);
    if in_listing(&doc.disasm.insns, at).is_none() {
        doc.disasm.insns.clear();
        update(doc, false);
    }
    doc.disasm.scroll_to = in_listing(&doc.disasm.insns, at);
}

/// Go up or down by instruction or by a `page` of them, or to the ends of the function.
fn travel(doc: &mut Doc, key: Key, page: usize) {
    if in_listing(&doc.disasm.insns, doc.code()).is_none() {
        doc.disasm.insns.clear();
        update(doc, false);
    }
    let insns = &doc.disasm.insns;
    let Some(now) = in_listing(insns, doc.code()) else { return };
    let at = insns[now].offset;
    let start = doc.image.as_ref().and_then(|i| i.section_at(at)).map_or(0, |s| s.offset);
    let up = |n: usize| if n <= now { insns[now - n].offset } else { above(doc, start, insns[0].offset, n - now) }.max(start);
    let down = |n: usize| insns[(now + n).min(insns.len() - 1)].offset;
    let to = match key {
        Key::ArrowUp => up(1),
        Key::ArrowDown => down(1),
        Key::PageUp => up(page),
        Key::PageDown => down(page),
        Key::Home => function(doc, at).start,
        Key::End => above(doc, start, function(doc, at).end, 1),
        _ => return,
    };
    reach(doc, to);
}

/// The keys of the listing. Letters are commands, as they are beside the bytes, and digits do nothing.
fn keyboard(ui: &Ui, doc: &mut Doc, drawn: bool, actions: &mut Vec<Action>) {
    ui.memory_mut(|m| m.set_focus_lock_filter(listing_id(), EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false }));
    let page = ((ui.available_height() / LINE_H) as usize).saturating_sub(2).max(1);
    for e in ui.input(|i| i.events.clone()) {
        match e {
            Event::Text(s) => actions.extend(s.chars().filter_map(commands::single).map(Action::Run)),
            Event::Copy => actions.extend(doc.insn_at(doc.code()).map(|i| Action::CopyText(i.text(), "Instruction copied"))),
            Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if modifiers.is_none() || modifiers.shift_only() => actions.push(if !modifiers.shift && source::has_pseudocode(doc) { Action::Run(Cmd::Pseudocode) } else { Action::Reveal(View::Bytes) }),
            Event::Key { key: Key::Space, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none() => actions.push(Action::Run(Cmd::Graph)),
            Event::Key { key, pressed: true, modifiers, .. } if modifiers.is_none() && drawn => {
                let to = doc.disasm.graph.as_ref().and_then(|g| g.as_ref().ok()).and_then(|s| graph::walk(s, s.graph.find(doc.code())?, key));
                if let Some(to) = to {
                    doc.pick(to..to + 1);
                    doc.disasm.scroll_to = Some(0);
                }
            }
            Event::Key { key: key @ (Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown | Key::Home | Key::End), pressed: true, modifiers, .. } if modifiers.is_none() => travel(doc, key, page),
            _ => {}
        }
    }
}

pub fn disassembly(ui: &mut Ui, doc: &mut Doc, look: &Look, settings: &Settings, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    if doc.is_empty() {
        empty(ui, ph::CODE, "Nothing to disassemble", "The file is empty.");
        return;
    }
    let (now, pointer) = ui.input(|i| (i.time, i.pointer.latest_pos()));
    doc.rows.calm.stopped(look.moment.map(|m| (m.when, m.view.stop)), now, pointer);
    // Behind the rows, which take what is meant for them.
    let all = ui.interact(ui.max_rect(), listing_id(), Sense::click());
    all.widget_info(|| WidgetInfo::labeled(Role::List, true, "Instructions"));
    if all.clicked() {
        all.request_focus();
    }
    if !ui.input(|i| i.pointer.any_down() || i.pointer.any_click()) {
        match all.has_focus() {
            true => doc.rows.keyed = Some(listing_id()),
            false => _ = doc.rows.keyed.take_if(|k| *k == listing_id()),
        }
    }
    // The field opens where it was asked for, however far that is from what is shown.
    let (asked, code) = (doc.disasm.scroll_to.is_some(), doc.code());
    if let Some(r) = doc.rows.rewrite.as_mut().filter(|r| !r.open && r.pane.map_or(asked, |p| p == rewrite_id())) {
        r.pane = Some(rewrite_id());
        let at = r.at;
        if code != at || in_listing(&doc.disasm.insns, at).is_none() {
            reach(doc, at);
        }
    }
    let show_bytes = ui.data(|d| d.get_temp(bytes_id())).unwrap_or(false);
    if !settings.graph {
        doc.disasm.graph = None;
    }
    let exact = ui.data_mut(|d| d.remove_temp::<bool>(exact_id())).is_some();
    // An address among data is no code itself, but may lead to some.
    if exact && let Some(to) = doc.code_from_data() {
        doc.read_at(to);
    }
    // The position in the code goes along with the cursor also where no listing is drawn.
    doc.disasm.light.drawn = true;
    doc.both();
    // Whoever asks for a listing from the cursor on, or types an instruction there, gets it.
    doc.disasm.headers |= (exact || doc.rows.rewrite.is_some()) && no_code(doc).is_some();
    if let Some((image, entry)) = no_code(doc) {
        let keys = all.has_focus();
        let anyway = elsewhere(ui, image, entry, keys && ui.input(|i| i.key_pressed(Key::ArrowDown)), actions);
        if keys {
            ui.memory_mut(|m| m.set_focus_lock_filter(listing_id(), EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false }));
            if ui.input(|i| i.key_pressed(Key::Tab)) {
                actions.push(Action::Reveal(View::Bytes));
            }
        }
        if anyway {
            doc.disasm.headers = true;
            ui.ctx().request_repaint();
        }
        return;
    }
    if all.has_focus() {
        let drawn = matches!(doc.disasm.graph, Some(Ok(_)));
        keyboard(ui, doc, drawn, actions);
    }
    let anchored = update(doc, exact);

    // Branches decoded out of data are noise.
    let sec = doc.image.as_ref().and_then(|i| i.section_at(doc.code()));
    let code = doc.image.is_none() || sec.is_some_and(|s| s.exec);
    let mut lit = None;
    if !code {
        // The keys would still go through the boxes that were there before.
        doc.disasm.graph = None;
    }
    if settings.graph && code && graph::ready(ui, doc, look, show_bytes, settings.source_lines).is_ok() {
        let led = graph::led(ui, doc);
        graph::show(ui, doc, look, show_bytes, led, &mut lit, actions);
        doc.view.highlight = lit.or(doc.view.highlight.take());
        return;
    }
    listing(ui, doc, look, show_bytes, settings.source_lines, code, anchored, &mut lit, actions);
    if lit.is_some() {
        doc.view.highlight = lit;
    }
}

fn arch_chip(ui: &mut Ui, doc: &mut Doc) {
    let (arch, guess) = doc.arch();
    let name = if arch == Arch::Arm && doc.disasm.thumb { "Thumb" } else { arch.label() };
    let label = if guess { format!("{name}?") } else { name.to_string() };
    let tip = if guess { "The file does not say which processor it is for, so this is a guess. Click to choose" } else { "Processor to disassemble for" };
    let resp = chip(ui, &label, false, tip);
    zoom::steady(ui.ctx(), || Popup::menu(&resp).close_behavior(PopupCloseBehavior::CloseOnClick).show(|ui| {
        ui.set_width(200.0);
        arch_items(ui, doc);
    }));
}

/// The processors to choose from.
fn arch_items(ui: &mut Ui, doc: &mut Doc) {
    let current = (doc.disasm.arch, doc.disasm.thumb);
    for (choice, thumb, label) in [
        (None, false, "Detect from file"),
        (Some(Arch::X64), false, "x64"),
        (Some(Arch::X86), false, "x86"),
        (Some(Arch::Arm64), false, "ARM64"),
        (Some(Arch::Arm), false, "ARM"),
        (Some(Arch::Arm), true, "ARM Thumb"),
    ] {
        let icon = if current == (choice, thumb) { ph::CHECK } else { "" };
        if menu_item(ui, icon, label, "") {
            (doc.disasm.arch, doc.disasm.thumb) = (choice, thumb);
        }
    }
}

#[derive(Clone, Copy)]
enum Line {
    Label(usize),
    /// The line of the source that this instruction and those behind it were made from.
    Source(usize),
    Insn(usize),
}

/// What was at the top of the listing last frame, to keep it there when labels come and go.
#[derive(Clone, Copy, PartialEq)]
struct Top {
    key: Option<(u64, u64, Arch, bool, u64)>,
    offset: u64,
    line: usize,
    scroll: f32,
}

struct Arrow {
    from: isize,
    /// The line before the first or behind the last one, if it leads out of the listing.
    to: isize,
    lane: usize,
    lit: bool,
    /// Of the jump the program is at: whether it will be taken.
    goes: Option<bool>,
}

/// Short jumps get the inner lanes; what does not fit is left out rather than overlapped. `next` is the
/// instruction the program is at, and whether it will jump. `way` is where a jump leads if not where it says.
fn arrows(insns: &[Insn], line_of: &[usize], visible: &Range<usize>, current: Option<usize>, next: Option<(usize, Option<bool>)>, way: impl Fn(u64) -> Option<u64>) -> Vec<Arrow> {
    let (top, bottom) = (visible.start as isize, visible.end as isize);
    let mut spans: Vec<(isize, isize, bool, Option<bool>)> = insns
        .iter()
        .enumerate()
        .filter(|(_, i)| matches!(i.flow, Flow::Jump | Flow::Cond))
        .filter_map(|(n, i)| {
            let off = way(i.offset).or(i.target)?.wrapping_sub(i.va).wrapping_add(i.offset) as i64;
            let t = insns.binary_search_by_key(&off, |i| i.offset as i64);
            let goes = next.filter(|x| x.0 == n).and_then(|x| x.1.or(Some(true).filter(|_| i.flow == Flow::Jump)));
            let b = match t {
                Ok(t) => line_of[t] as isize,
                // Which way the program goes is worth knowing even if the place is not here.
                Err(_) if goes.is_none() => return None,
                Err(0) => -1,
                Err(t) => line_of.get(t).map_or(line_of[insns.len() - 1] + 1, |l| *l) as isize,
            };
            let a = line_of[n] as isize;
            // Where the program is, only the way ahead counts, not all the ways that could have led there.
            let lit = current == Some(n) || t.is_ok_and(|t| current == Some(t) && next.is_none_or(|x| x.0 != t));
            (a.min(b) < bottom && a.max(b) >= top && a != b).then_some((a, b, lit, goes))
        })
        .collect();
    spans.sort_by_key(|s| (s.3.is_none(), !s.2, s.0.abs_diff(s.1)));
    let mut out: Vec<Arrow> = vec![];
    for (from, to, lit, goes) in spans {
        let (lo, hi) = (from.min(to), from.max(to));
        let free = (0..LANES).find(|&l| out.iter().filter(|a| a.lane == l).all(|a| hi < a.from.min(a.to) || lo > a.from.max(a.to)));
        if let Some(lane) = free {
            out.push(Arrow { from, to, lane, lit, goes });
        }
        if out.len() == 48 {
            break;
        }
    }
    out
}

/// `left` is the edge of the gutter that is `gutter` wide, `y_of` the middle of a line.
fn draw_arrow(ui: &Ui, a: &Arrow, left: f32, gutter: f32, y_of: impl Fn(isize) -> f32) {
    let p = ui.painter();
    let x = left + gutter - 4.0 - a.lane as f32 * 5.0;
    let end = left + gutter;
    // What is far away is not drawn, only the way there.
    let seen = ui.clip_rect().y_range();
    if seen.min > seen.max {
        return; // In a window that has just become too small for it.
    }
    let (y0, y1) = (y_of(a.from), y_of(a.to));
    let (from, to) = (seen.clamp(y0), seen.clamp(y1));
    let turn = 3.0f32.min((y1 - y0).abs() / 2.0) * (y1 - y0).signum();
    let mut path = if from == y0 { vec![pos2(end, y0), pos2(x + 2.0, y0), pos2(x, y0 + turn)] } else { vec![pos2(x, from)] };
    path.extend(if to == y1 { vec![pos2(x, y1 - turn), pos2(x + 2.0, y1), pos2(end, y1)] } else { vec![pos2(x, to)] });
    let right = vec2(1.0, 0.0);
    if a.goes == Some(false) {
        world().arrow(p, &themes::Arrow { path: &path, taken: a.goes, lit: false, head: None });
        // It goes on with the row below.
        let below = pos2(end - 1.0, y0 + LINE_H);
        world().arrow(p, &themes::Arrow { path: &[pos2(end - 1.0, y0 + 5.0), below], taken: Some(true), lit: true, head: Some((below, right)) });
        return;
    }
    let dir = vec2(0.0, (y1 - y0).signum());
    let head = if to == y1 { Some((pos2(end, y1), right)) } else { a.goes.map(|_| (pos2(x, to) - dir * 3.5, dir)) };
    world().arrow(p, &themes::Arrow { path: &path, taken: a.goes, lit: a.lit, head });
}

/// How many digits of an address are drawn: what the module around the listing needs, so that the text
/// begins at the same place wherever in it one is. The card and copies have all of them.
pub(super) fn digits(doc: &Doc, ev: &Evidence) -> usize {
    let need = |n: u64| format!("{:X}", n.max(1) - 1).len();
    let Some((image, va)) = doc.image.as_ref().and_then(|i| Some((i, i.offset_to_va(doc.disasm.anchor)?))) else { return need(doc.len()).max(5) };
    if let Some(m) = image.modules.iter().find(|m| m.range.contains(&va)) {
        return need(m.range.end - m.range.start).max(5);
    }
    if doc.live.is_none() {
        return need(image.span().map_or(1, |s| s.end.saturating_sub(image.base.min(s.start)))).max(5);
    }
    match ev.modules.iter().find(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size)) {
        Some(m) => need(m.size).max(5),
        None => need(image.section_of(va).map_or(1, |s| s.vsize)).max(6),
    }
}

/// Filler between functions, which should recede.
fn padding(i: &Insn) -> bool {
    matches!(i.tokens.as_slice(), [(Tok::Mnemonic, m)] if m == "int3" || m == "nop")
}

fn kind_of(t: Tok, flow: Flow) -> theme::Role {
    use theme::Role::*;
    match t {
        Tok::Mnemonic if flow == Flow::Invalid => FAINT,
        Tok::Mnemonic if flow != Flow::Next => FLOW,
        Tok::Mnemonic => TEXT,
        Tok::Register => REGISTER,
        Tok::Number => NUMBER,
        Tok::Name => NAME,
        Tok::Text => FAINT,
    }
}

/// Characters of the instruction text that spell out its target, for use as a link.
fn target_span(tokens: &[(Tok, String)], target: Option<u64>, name: Option<&str>) -> Option<Range<usize>> {
    let t = target?;
    let mut at = 0;
    let mut found = None;
    for (tok, s) in tokens {
        let n = s.chars().count();
        let hit = match tok {
            Tok::Name => name == Some(s.as_str()),
            Tok::Number => u64::from_str_radix(s.trim_start_matches("0x"), if s.starts_with("0x") { 16 } else { 10 }) == Ok(t),
            _ => false,
        };
        if hit {
            found = Some(at..at + n);
        }
        at += n;
    }
    found
}

/// What the lines of a run of instructions are, and on which each instruction is.
fn lines(doc: &Doc, insns: &[Insn], show_lines: bool) -> (Vec<Line>, Vec<usize>) {
    let mut lines = Vec::with_capacity(insns.len() + 16);
    let mut line_of = Vec::with_capacity(insns.len());
    let mut above = None;
    for (n, i) in insns.iter().enumerate() {
        if i.label.is_some() {
            lines.push(Line::Label(n));
        }
        if show_lines && let at @ Some(_) = source::line_at(doc, i.va) && at != above {
            lines.push(Line::Source(n));
            above = at;
        }
        line_of.push(lines.len());
        lines.push(Line::Insn(n));
    }
    (lines, line_of)
}

/// A row for an instruction and all that can be done with it, the same in the list and in the graph.
struct Rows<'a> {
    doc: &'a Doc,
    look: &'a Look<'a>,
    /// What the innermost call says, to which the next instruction belongs, whichever is selected.
    ev: Evidence<'a>,
    /// Values on the stack are those of the call that is selected.
    selected: Evidence<'a>,
    rows: remark::State,
    calm: remark::Calm,
    /// Where the cursor is.
    current: Option<u64>,
    /// The instruction of an earlier moment. What runs next only now is marked beside it.
    ip: Option<u64>,
    /// Where it takes a look at whether something ran, whatever did not can step back.
    round: bool,
    code: bool,
    /// The list has the keyboard.
    keys: bool,
    show_bytes: bool,
    /// How many bytes and digits there is room for.
    fit: usize,
    digits: usize,
    small: egui::FontId,
    /// The width of a letter, of a small one, and of what stands before the instruction.
    cw: f32,
    sw: f32,
    gutter: f32,
    addr_w: f32,
    bytes_w: f32,
    /// What a click has chosen, and whether all of the instruction.
    select: Option<(u64, bool)>,
    hot: Option<u64>,
    unlit: bool,
    /// What has no room in the row that the pointer is on: the row, where that text begins, and all of it.
    cut: Option<(Rect, f32, LayoutJob)>,
    hover: &'a mut Option<Range<u64>>,
    actions: &'a mut Vec<Action>,
}

impl<'a> Rows<'a> {
    #[expect(clippy::too_many_arguments)]
    fn new(ui: &Ui, doc: &'a Doc, mut rows: remark::State, look: &'a Look<'a>, innermost: &'a Look<'a>, show_bytes: bool, code: bool, wide: bool, gutter: f32, hover: &'a mut Option<Range<u64>>, actions: &'a mut Vec<Action>) -> Rows<'a> {
        let ev = innermost.on(doc);
        rows.keep(&ev, doc);
        let keys = ui.memory(|m| m.has_focus(listing_id()));
        if keys {
            rows.value = None;
        }
        let (font, small) = (mono(12.0), mono(11.0));
        let [cw, sw] = [&font, &small].map(|f| ui.fonts_mut(|fonts| fonts.glyph_width(f, '0')));
        let (digits, fit) = (digits(doc, &ev), if wide { 8 } else { 4 });
        Rows {
            calm: rows.calm,
            current: None,
            ip: look.moment.filter(|m| m.when != When::Now).and_then(|m| m.view.ip()),
            round: look.recording.is_some() && matches!(look.moment.map(|m| m.when), Some(When::Step(_))),
            keys,
            selected: look.on(doc),
            addr_w: digits as f32 * sw + 12.0,
            bytes_w: if show_bytes { fit as f32 * 2.0 * sw + 14.0 } else { 0.0 },
            select: None,
            hot: None,
            unlit: false,
            cut: None,
            doc,
            look,
            ev,
            rows,
            code,
            show_bytes,
            fit,
            digits,
            small,
            cw,
            sw,
            gutter,
            hover,
            actions,
        }
    }

    fn then(&self, i: &Insn) -> bool {
        self.ip == Some(i.va.wrapping_add(self.ev.slide))
    }

    /// The one instruction that has values.
    fn is_next(&self, i: &Insn) -> bool {
        if self.ip.is_some() { self.then(i) } else { self.doc.next == Some(i.offset) }
    }

    /// The name above an instruction.
    fn heading(&mut self, ui: &mut Ui, i: &Insn, rect: Rect) {
        let text_x = rect.left() + self.gutter + 7.0;
        let name = i.label.as_deref().unwrap_or_default();
        let g = galley(ui, name, medium(11.5), LINK(), rect.right() - text_x);
        if g.elided && ui.rect_contains_pointer(rect) {
            self.cut = Some((rect, text_x, LayoutJob::simple_singleline(name.into(), medium(11.5), LINK())));
        }
        let edge = text_x + g.size().x;
        ui.painter().galley(pos2(text_x, rect.center().y + 1.0 - g.size().y / 2.0), g, LINK());
        label(ui, self.doc, i, Rect::from_min_max(pos2(text_x - 4.0, rect.top()), pos2(edge + 4.0, rect.bottom())), &mut self.select, &mut self.hot, self.actions);
    }

    /// The line of the source above what was made from it.
    fn line(&mut self, ui: &mut Ui, i: &Insn, rect: Rect) {
        let (text_x, y, right) = (rect.left() + self.gutter + 7.0, rect.center().y, rect.right());
        let Some(l) = source::line_at(self.doc, i.va) else { return };
        let x = text_at(ui, pos2(text_x, y), &l.short(), self.small.clone(), LINE_STRONG(), right - text_x);
        let g = galley(ui, l.text.trim(), self.small.clone(), FAINT(), right - x - 10.0);
        let cut = g.elided;
        ui.painter().galley(pos2(x + 10.0, y - g.size().y / 2.0), g, FAINT());
        if cut && ui.rect_contains_pointer(rect) {
            let mut job = LayoutJob::simple_singleline(l.short() + "  ", self.small.clone(), DIM());
            job.append(l.text.trim(), 0.0, TextFormat::simple(self.small.clone(), DIM()));
            self.cut = Some((rect, text_x, job));
        }
        let resp = ui.interact(rect.with_min_x(text_x), panes::id(("insn-line", self.doc.id, i.offset)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, l.short()));
        if resp.hovered() {
            ui.painter().hline(text_x..=x, rect.bottom() - 3.5, Stroke::new(1.0, DIM()));
        }
        if resp.clicked() {
            self.actions.push(Action::Line { file: l.file.to_string(), line: l.line });
        }
    }

    fn insn(&mut self, ui: &mut Ui, i: &Insn, rect: Rect) {
        let (then, next) = (self.then(i), self.is_next(i));
        let Rows { doc, look, ev, selected, rows, calm, current, ip, round, code, keys, show_bytes, fit, digits, small, cw, sw, gutter, addr_w, bytes_w, select, hot, unlit, cut, hover, actions } = self;
        let around = |va: u64| doc.image.as_ref().and_then(|i| remark::began(i, va));
        let (y, right, text_x) = (rect.center().y, rect.right(), rect.left() + *gutter + 7.0);
        let id = panes::id(("insn", doc.id, i.offset));
        if doc.next == Some(i.offset) {
            world().wash(ui.painter(), Wash::NextRow, &[(rect, [5.0; 4])]);
        }
        if source::lit(doc, i.va) {
            world().wash(ui.painter(), Wash::Lit, &[(rect, [5.0; 4])]);
        }
        let resp = ui.interact(rect, id, Sense::click());
        let range = i.offset..i.offset + i.len;
        // Also while the pointer is on something in it.
        if resp.hovered() || resp.contains_pointer() || resp.context_menu_opened() {
            ui.painter().rect_filled(rect, 5.0, fade(TEXT(), 0.06));
            **hover = Some(range.clone());
        }
        let here = *current == Some(i.offset);
        let tint = moment::tint(look, doc, i.va);
        if let Some(ran) = tint.ran {
            world().mark(ui.painter(), pos2(text_x - 3.0, y), Mark::Ran(ran, LINE_H));
        }
        if *code && doc.can_break() {
            stop_mark(ui, doc, i, then, Rect::from_min_size(rect.min, vec2(*gutter, LINE_H)), select, actions);
        }
        let dim = |c| if *round && tint.ran == Some(false) { fade(c, 0.6) } else { c };
        let low = i.va & (u64::MAX >> (64 - 4 * (*digits).min(16)));
        ui.painter().text(pos2(text_x, y), Align2::LEFT_CENTER, format!("{low:0digits$X}", digits = *digits), small.clone(), dim(if here { LINK() } else { FAINT() }));
        let mut x = text_x + *addr_w;
        if *show_bytes {
            let b = doc.buffer.view().slice(i.offset..i.offset + i.len.min(*fit as u64));
            let mut s: String = b.iter().map(|b| format!("{b:02X}")).collect();
            if i.len > *fit as u64 {
                s.replace_range(*fit * 2 - 2.., "…");
            }
            ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, s, small.clone(), dim(FAINT()));
            x += *bytes_w;
        }

        let offset = |va: u64| match &doc.image {
            Some(img) => img.va_to_offset(va),
            None => (va < doc.len()).then_some(va),
        };
        let target = i.target.and_then(offset);
        let name = i.target.and_then(|t| doc.image.as_ref()?.name_at(t));
        if rows.rewrite.as_ref().is_some_and(|r| r.at == i.offset && r.pane == Some(rewrite_id())) {
            return;
        }
        // What can be clicked by itself. Targets come later and lie above.
        let all = rows.row(ev, i, next).parts.clone();
        let place = |span: &Range<usize>| Rect::from_min_max(pos2(x + span.start as f32 * *cw, rect.top() + 2.0), pos2((x + span.end as f32 * *cw).min(right - 4.0), rect.bottom() - 2.0));
        if let Some((_, same)) = rows.lit.as_ref().filter(|(within, _)| *code && *within == around(i.va)) {
            for p in all.iter().filter(|p| !matches!(p.kind, Of::Place(_)) || p.name.starts_with('[')).filter(|p| p.same() == *same && place(&p.span).is_positive()) {
                ui.painter().rect_filled(place(&p.span).expand2(vec2(1.5, 0.0)), 3.0, HIT());
            }
        }
        if here && *keys && *code && let Some((_, same)) = rows.lit.clone().filter(|l| l.0 == around(i.va)) {
            let found = all.iter().find(|p| p.same() == same).and_then(|p| Some((p, rows.find(selected, i, p)?))).filter(|f| f.1.now);
            let text = found.and_then(|(p, f)| match p.kind {
                Of::Register(_) => Some(p.name.clone()),
                _ if matches!(f.operand.size, 1 | 2 | 4 | 8) => Some(debug::expression(look, f.operand.address?, f.operand.size as u64)),
                _ => None,
            });
            rows.value = text.map(|t| (listing_id(), t));
        }
        // A place in a file that no program was made of is one in this file.
        let go = |va: u64| match offset(va.wrapping_sub(selected.slide)).filter(|_| selected.moment.is_none()) {
            Some(off) => Action::Goto(off),
            None => Action::GotoAddress(va),
        };
        let mut touched = None;
        for (n, p) in all.iter().enumerate().filter(|(_, p)| *code && place(&p.span).is_positive()) {
            let l = ui.interact(place(&p.span), id.with(("part", n)), Sense::click());
            if !near(&l) && !l.clicked() && !l.secondary_clicked() && !l.context_menu_opened() {
                continue;
            }
            if l.hovered() {
                **hover = Some(range.clone());
            }
            let found = rows.find(selected, i, p);
            // A register is all over the place, so a plain click only shows where.
            let goes = found.as_ref().and_then(|f| f.to(p.kind)).filter(|_| !matches!(p.kind, Of::Register(_)) || ui.input(|i| i.modifiers.command));
            if l.hovered() && goes.is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter().hline(place(&p.span).x_range(), rect.bottom() - 3.5, Stroke::new(1.0, LINK()));
            }
            if l.clicked() || l.secondary_clicked() {
                *select = Some((i.offset, l.secondary_clicked()));
                rows.lit = Some((around(i.va), p.same()));
            }
            if l.clicked() && let Some(to) = goes {
                actions.push(go(to));
            }
            // Another one whose card is still open makes way for the one under the pointer.
            if touched.is_none() || !near(&l) || l.hovered() {
                touched = Some((l, p, found));
            }
        }
        // The name of the target lies above the part that it is, and does and offers the same.
        let own = target.and_then(|off| Some((off, i.target?, target_span(&rows.row(ev, i, next).tokens, i.target, name)?)));
        let own = own.filter(|o| place(&o.2).is_positive()).map(|o| {
            let l = ui.interact(place(&o.2), id.with(("target", o.2.start)), Sense::click());
            let part = all.iter().rev().find(|p| *code && !matches!(p.kind, Of::Register(_)) && p.span.start <= o.2.start && o.2.end <= p.span.end);
            let part = part.filter(|_| near(&l) || l.clicked() || l.secondary_clicked() || l.context_menu_opened());
            let part = part.and_then(|p| Some((p, rows.find(selected, i, p)?)));
            (l, o, part)
        });
        let row = rows.row(ev, i, next);
        let mut job = LayoutJob::default();
        for (tok, s) in &row.tokens {
            let kind = if padding(i) { theme::Role::FAINT } else { kind_of(*tok, i.flow) };
            job.append(s, 0.0, TextFormat::simple(mono_in((world().spec().token)(kind), 12.0), dim(role(kind))));
        }
        let mut code_job = job.clone();
        job.wrap = TextWrapping::truncate_at_width(right - x - 4.0);
        let g = ui.painter().layout_job(job);
        let mut hidden = g.elided.then(|| (right - DOTS, x));
        let end = x + g.size().x;
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, TEXT());
        if tint.input {
            ui.painter().hline(x..=end, rect.bottom() - 2.5, Stroke::new(1.0, DIM()));
        }
        // A few letters of a remark say nothing, so there are only dots then.
        if let Some(r) = row.remark.as_ref().filter(|r| !r.words.is_empty()) {
            let (from, room) = (end + 10.0, right - end - 14.0);
            let chars = r.words.iter().map(|w| w.text.chars().count()).sum::<usize>().min(12);
            let over = ui.rect_contains_pointer(rect);
            if room >= chars as f32 * *sw {
                if let Some(l) = phrase(ui, id.with("remark"), pos2(from, y), &r.words, 11.0, room) {
                    actions.push(look::follow(l));
                }
                if over && phrase_width(ui, &r.words, 11.0) > room {
                    (hidden, code_job) = (Some((from, from)), cut::job(&r.words, 11.0));
                }
            } else {
                if room >= *sw {
                    ui.painter().text(pos2(from, y), Align2::LEFT_CENTER, "…", small.clone(), FAINT());
                }
                if over {
                    hidden = Some((from.min(right - DOTS), x));
                    code_job.append("  ", 0.0, TextFormat::simple(small.clone(), DIM()));
                    cut::join(&mut code_job, &cut::job(&r.words, 11.0));
                }
            }
        }
        // Whoever points at what is cut wants to read that, and no card comes over it.
        let rests = calm.pointer.is_some() && ui.input(|i| i.pointer.latest_pos()) == calm.pointer;
        let unfolds = hidden.filter(|h| !rests && !resp.context_menu_opened() && ui.rect_contains_pointer(rect.with_min_x(h.0)));
        if let Some((_, from)) = unfolds {
            *cut = Some((rect, from, code_job));
        }
        let unfolds = unfolds.is_some();

        let (mut follow, mut previewed) = (false, false);
        // Wherever in the row it is, the other button opens the menu.
        let mut both = resp.clone();
        let leads = row.leads.as_ref().and_then(|(span, va)| Some((offset(*va)?, *va, span.clone())));
        let seen = leads.iter().filter(|l| place(&l.2).is_positive()).map(|l| (ui.interact(place(&l.2), id.with(("target", l.2.start)), Sense::click()), l.clone(), None));
        for (l, (off, va, span), part) in own.into_iter().chain(seen).collect::<Vec<_>>() {
            let (link, off, va) = (place(&span), &off, &va);
            let l = l.on_hover_cursor(CursorIcon::PointingHand);
            l.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("Follow to {off:X}")));
            if l.hovered() {
                ui.painter().hline(link.x_range(), rect.bottom() - 3.5, Stroke::new(1.0, LINK()));
                **hover = Some(range.clone());
                stage::aim(ui.ctx(), doc.id, *off);
                *hot = Some(*va).filter(|_| doc.image.is_some());
            }
            let holds = part.as_ref().and_then(|(p, f)| f.holds.filter(|_| matches!(p.kind, Of::Name(_))));
            if l.clicked() {
                follow = true;
                // The way back leads to this row.
                *select = Some((i.offset, false));
                actions.push(holds.map_or(Action::Goto(*off), go));
            }
            match part {
                Some((p, f)) => {
                    if l.secondary_clicked() {
                        *select = Some((i.offset, true));
                    }
                    // What it holds is said by its card.
                    previewed = holds.is_none() && !unfolds;
                    let l = if previewed { l.on_hover_ui(|ui| preview(ui, doc, *va, *off)) } else { l };
                    touched = Some((l, p, Some(f)));
                }
                None if unfolds => both = both.union(l),
                None => both = both.union(l.on_hover_ui(|ui| preview(ui, doc, *va, *off))),
            }
        }
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, here, format!("{:X} {}", i.va, i.text())));
        // What stands beside it, or what it is about to do, is read out after its name.
        let more = [&row.sentence[..], row.remark.as_ref().map_or(&[], |r| &r.words[..])].map(plain).into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ");
        if !more.is_empty() {
            ui.ctx().accesskit_node_builder(resp.id, |n| n.set_description(more));
        }
        // Whoever listens hears the row that the keys have come to.
        if here && *keys {
            ui.ctx().accesskit_node_builder(listing_id(), |n| n.set_active_descendant(resp.id.accesskit_id()));
        }
        if resp.clicked() && !follow {
            *select = Some((i.offset, false));
            *unlit = true;
            // In a recording, a row is also the round nearest to the one shown.
            if let (Some(r), Some(When::Step(now))) = (look.recording, look.moment.map(|m| m.when))
                && let Some(step) = r.at(i.va.wrapping_add(ev.slide)).iter().min_by_key(|s| s.abs_diff(now))
            {
                actions.push(Action::Look(When::Step(*step)));
            }
        }
        let goes = leads.as_ref().map(|l| l.0).or(target);
        if resp.double_clicked() && let Some(off) = goes {
            actions.push(Action::Goto(off));
        }
        if both.secondary_clicked() {
            *select = Some((i.offset, true));
        }
        if both.middle_clicked() {
            actions.push(Action::InTab(goes.unwrap_or(i.offset)));
        }
        let menu = Menu { doc, look, i, target: goes, next: look.phase == Phase::Stopped && ip.is_none() && next, keep: row.remark.as_ref().and_then(|r| r.keep.as_ref()), code: *code };
        if let Some((l, p, found)) = &touched {
            let about = match found {
                _ if previewed || unfolds => vec![],
                Some(f) => card::held(selected, p, f),
                None => card::of(ev, i, None),
            };
            beside(ui, calm, l, &about, actions);
            if l.double_clicked() && let Some(off) = goes {
                actions.push(Action::Goto(off));
            }
            zoom::steady(ui.ctx(), || l.context_menu(|ui| match found {
                Some(f) => parts::menu(ui, look, doc, p, f, &go, actions, |ui, actions| insn_menu(ui, &menu, actions)),
                None => insn_menu(ui, &menu, actions),
            }));
        }
        let about = if near(&resp) && !unfolds { card::of(ev, i, None) } else { vec![] };
        beside(ui, calm, &resp, &about, actions);
        zoom::steady(ui.ctx(), || both.context_menu(|ui| insn_menu(ui, &menu, actions)));
    }

    /// Once all rows are there, since it lies over them.
    fn unfold(&mut self, ui: &Ui) {
        if let Some((row, from, job)) = self.cut.take() {
            cut::unfold(ui, ui.clip_rect(), row, from, job);
        }
    }

    fn done(self) -> Done {
        let mut rows = self.rows;
        if self.unlit {
            rows.lit = None;
        }
        Done { rows, hot: self.hot, select: self.select }
    }
}

/// What is left when the rows are drawn, for the document that they have read from until then.
struct Done {
    rows: remark::State,
    hot: Option<u64>,
    select: Option<(u64, bool)>,
}

impl Done {
    /// `len`: how long the instruction at an offset is.
    fn give(self, ui: &Ui, doc: &mut Doc, len: impl Fn(u64) -> Option<u64>) {
        doc.rows = self.rows;
        if self.hot.is_some() {
            doc.view.hot_name = self.hot;
        }
        if let Some((at, whole)) = self.select {
            doc.pick(at..at + len(at).filter(|_| whole).unwrap_or(1));
            ui.ctx().request_repaint();
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn listing(ui: &mut Ui, doc: &mut Doc, look: &Look, show_bytes: bool, show_lines: bool, code: bool, anchored: bool, hover: &mut Option<Range<u64>>, actions: &mut Vec<Action>) {
    let mut insns = std::mem::take(&mut doc.disasm.insns);
    let (lines, line_of) = lines(doc, &insns, show_lines);
    let current = in_listing(&insns, doc.code());
    let want = doc.disasm.scroll_to.take().and_then(|i| line_of.get(i).copied());
    let mut area = ScrollArea::vertical().id_salt("disasm").auto_shrink(false).animated(!anim::reduced());
    let area_h = ui.available_height();
    let top_id = panes::id(("disasm-top", doc.id));
    // It may have been loaded somewhere else before it came here, for a key or a command.
    let was = ui.data(|d| d.get_temp::<Top>(top_id)).filter(|t| t.key != doc.disasm.key);
    let anchored = anchored || was.is_some_and(|t| in_listing(&insns, t.offset).is_none());
    if anchored {
        // A fresh listing appears in place; sliding across unrelated code means nothing.
        let y = want.map_or(0.0, |l| l as f32 * LINE_H - area_h * 0.3).max(0.0);
        area = area.vertical_scroll_offset(y);
    }
    if let Some(t) = was.filter(|_| !anchored)
        && let Some(l) = in_listing(&insns, t.offset).map(|i| line_of[i])
        && l != t.line
    {
        area = area.vertical_scroll_offset((t.scroll + (l as f32 - t.line as f32) * LINE_H).max(0.0));
    }
    let gutter = 8.0 + LANES as f32 * 5.0;
    let anchor = doc.disasm.anchor;
    // Nothing in the rows changes the document, so all of them read from one place.
    let taken = std::mem::take(&mut doc.rows);
    let innermost = look.moment.map(|m| m.innermost());
    let innermost = Look { moment: innermost.as_ref(), ..*look };
    let mut rows = Rows::new(ui, doc, taken, look, &innermost, show_bytes, code, ui.available_width() >= 420.0, gutter, hover, actions);
    rows.current = current.map(|c| insns[c].offset);
    let calm = rows.calm;
    let next = insns.iter().position(|i| rows.is_next(i));
    let next = next.map(|n| (n, rows.rows.row(&rows.ev, &insns[n], true).goes));
    let mut first = 0;
    let mut reached_end = false;

    let out = area.show_rows(ui, LINE_H, lines.len(), |ui, visible| {
        cut::still(ui, ui.clip_rect());
        first = visible.start;
        reached_end = visible.end + 20 >= lines.len();
        let left = ui.max_rect().left();
        let right = ui.max_rect().right();
        let top = ui.max_rect().top() - visible.start as f32 * LINE_H;
        let line_rect = |line: f32| Rect::from_min_size(pos2(left, top + line * LINE_H), vec2(right - left, LINE_H));

        if !anchored && let Some(l) = want {
            let r = line_rect(l as f32);
            let seen = ui.clip_rect().shrink2(vec2(0.0, LINE_H)).contains_rect(r.shrink(1.0));
            let slide = if calm.quick { ScrollAnimation::none() } else { ui.style().scroll_animation };
            bring(ui, if seen { ui.clip_rect() } else { r.expand2(vec2(0.0, LINE_H * 3.0)) }, slide);
        }
        // The marker slides between rows. A new listing gets a new marker, so it never flies in.
        if let Some(c) = current {
            let (id, y) = (panes::id(("disasm-marker", doc.id, anchor)), line_of[c] as f32 * LINE_H);
            if calm.quick {
                anim::jump(ui.ctx(), id, y);
            }
            let l = anim::glide(ui.ctx(), id, y, 32.0) / LINE_H;
            world().here(ui.painter(), Here::Line, line_rect(l), 1.0);
        }

        if code {
            // Where a jump was seen to go is known once its row is worked out.
            for i in lines[visible.clone()].iter().filter_map(|l| if let Line::Insn(i) = l { Some(&insns[*i]) } else { None }).filter(|i| i.flow == Flow::Jump) {
                let next = rows.is_next(i);
                rows.rows.row(&rows.ev, i, next);
            }
            for a in arrows(&insns, &line_of, &visible, current, next, |at| rows.rows.way(at)) {
                draw_arrow(ui, &a, left, gutter, |line| top + line as f32 * LINE_H + LINE_H / 2.0);
            }
        }

        for (n, line) in lines[visible.clone()].iter().enumerate() {
            let rect = line_rect((visible.start + n) as f32);
            match *line {
                Line::Label(i) => rows.heading(ui, &insns[i], rect),
                Line::Source(i) => rows.line(ui, &insns[i], rect),
                Line::Insn(i) => rows.insn(ui, &insns[i], rect),
            }
        }
        rows.unfold(ui);
        // Also where it is scrolled out of sight, so that it keeps the text and the keyboard.
        if rows.rows.rewrite.as_ref().is_some_and(|r| r.pane == Some(rewrite_id())) {
            let x = left + gutter + 1.0 + rows.addr_w + rows.bytes_w;
            rewrite(ui, doc, &mut rows.rows, &insns, |n| line_rect(line_of[n] as f32).with_min_x(x), rows.actions);
        }
    });
    let at = lines.get(first).map(|&l| match l {
        Line::Label(i) | Line::Source(i) | Line::Insn(i) => i,
    });
    if let Some(i) = at {
        let top = Top { key: doc.disasm.key, offset: insns[i].offset, line: line_of[i], scroll: out.state.clamped_offset().y };
        ui.data_mut(|d| d.insert_temp(top_id, top));
    }

    rows.done().give(ui, doc, |at| in_listing(&insns, at).map(|n| insns[n].len));
    if reached_end && let Some(l) = insns.last() {
        let next = l.offset + l.len;
        if next < doc.len() {
            insns.extend(disasm::disassemble(doc.buffer.view(), doc.image.as_ref(), doc.mode(), next, PAGE));
            if insns.len() > MAX_LISTING {
                // The beginning makes way. `Top` keeps what is on screen in place.
                insns.drain(..insns.len() / 2);
                doc.disasm.anchor = insns[0].offset;
                doc.disasm.key.iter_mut().for_each(|k| k.0 = doc.disasm.anchor);
            }
            ui.ctx().request_repaint();
        }
    }
    doc.disasm.insns = insns;
}

/// The field in which an instruction is typed anew, over its row, and below it what is to be known
/// before it is written.
fn rewrite(ui: &mut Ui, doc: &Doc, rows: &mut remark::State, insns: &[Insn], rect: impl Fn(usize) -> Rect, actions: &mut Vec<Action>) {
    let Some(r) = &mut rows.rewrite else { return };
    let Ok(at) = insns.binary_search_by_key(&r.at, |i| i.offset) else {
        rows.rewrite = None;
        return;
    };
    let (field, rect) = (rewrite_id(), rect(at));
    if !std::mem::replace(&mut r.open, true) {
        let mut st = TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::select_all_str(&r.text)));
        TextEdit::store_state(ui.ctx(), field, st);
        ui.memory_mut(|m| m.request_focus(field));
    }
    ui.painter().rect_filled(rect, 5.0, BG());
    accent_outline(ui.painter(), rect, 5.0, 1.0, BG());
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 0.0)).translate(vec2(0.0, -1.5))).layout(Layout::left_to_right(Align::Center)));
    let edit = TextEdit::singleline(&mut r.text).id(field).font(FontSelection::FontId(mono(12.0))).text_color(TEXT()).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).align(Align2::LEFT_CENTER);
    let resp = child.add(edit.desired_width(rect.width() - 12.0));
    r.told &= !resp.changed();
    if resp.changed() && !ui.clip_rect().contains_rect(rect) {
        ui.scroll_to_rect(rect.expand2(vec2(0.0, LINE_H * 3.0)), None);
    }
    let new = rewritten(doc, &insns[at], &r.text).map_err(|e| e.text).and_then(|b| fitted(&insns[at..], b).ok_or("There is no room for it".into()));
    let note = match &new {
        Err(e) => Some((e.clone(), ERROR())),
        Ok((_, n)) if *n > 1 => Some((format!("Covers {n} instructions. Enter {} to write", if r.told { "again" } else { "twice" }), WARN())),
        Ok(_) => None,
    };
    // The text that was there is no mistake, whatever becomes of it.
    if let Some((text, c)) = note.filter(|_| r.text != insns[at].text() || r.told) {
        let g = cut::lines(ui, LayoutJob::simple_singleline(text, theme::ui(11.0), c), rect.width() - 12.0);
        let hint = Rect::from_min_size(rect.left_bottom(), g.size() + vec2(12.0, 6.0));
        ui.painter().rect_filled(hint, 5.0, HOVER());
        ui.painter().galley(pos2(hint.left() + 6.0, hint.center().y - g.size().y / 2.0), g, c);
    }
    let entered = submitted(ui, &resp);
    match new {
        Ok((_, n)) if entered && n > 1 && !r.told => {
            r.told = true;
            resp.request_focus();
        }
        Ok((bytes, _)) if entered => {
            actions.push(Action::Write(r.at, bytes, "Instruction rewritten"));
            rows.rewrite = None;
        }
        // Stays open on the mistake instead of throwing the text away.
        Err(_) if entered => resp.request_focus(),
        _ if !resp.has_focus() => rows.rewrite = None,
        _ => {}
    }
}

/// The margin beside an instruction: its breakpoint, and whether the program goes on here or, as
/// `then` says, stood here at the moment looked at. One that only logs is no place to stop at, and
/// looks it.
fn stop_mark(ui: &mut Ui, doc: &Doc, i: &Insn, then: bool, rect: Rect, select: &mut Option<(u64, bool)>, actions: &mut Vec<Action>) {
    let resp = ui.interact(rect, panes::id(("insn-stop", doc.id, i.offset)), Sense::click());
    let set = doc.points.iter().find(|p| p.at == i.offset && p.watch.is_none());
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, set.is_some(), format!("Breakpoint {:X}", i.va)));
    let y = rect.center().y;
    let dot = pos2(rect.left() + 7.0, y);
    match set {
        Some(p) => {
            world().mark(ui.painter(), dot, Mark::Breakpoint { on: p.on, logs: p.logs, conditional: p.conditional });
            let around = Rect::from_center_size(dot, vec2(9.0, 9.0));
            stage::place(ui, stage::Place::Breakpoint, around);
            let hit = moments::shown(ui.ctx(), Moment::Break);
            if hit > 0.0 && doc.next == Some(i.offset) {
                world().ring(ui.painter(), around, Moment::Break, hit);
            }
        }
        None if resp.hovered() => world().mark(ui.painter(), dot, Mark::Offer),
        None => {}
    }
    if doc.next == Some(i.offset) || then {
        let (tip, size) = (pos2(rect.right() + 2.0, y), vec2(6.0, 8.0));
        world().mark(ui.painter(), tip, if doc.next == Some(i.offset) { Mark::Next(size) } else { Mark::Then(size) });
        if doc.next == Some(i.offset) {
            stage::place(ui, stage::Place::Next, Rect::from_center_size(tip, size));
        }
    }
    if resp.clicked() {
        *select = Some((i.offset, false));
        actions.push(Action::Run(Cmd::ToggleBreakpoint));
    }
    resp.on_hover_text(format!("{} breakpoint ({})", if set.is_some() { "Remove" } else { "Set" }, commands::keys_for(Cmd::ToggleBreakpoint)));
}

/// The heading above a named address. F2 or a double-click corrects it.
fn label(ui: &mut Ui, doc: &Doc, i: &Insn, rect: Rect, select: &mut Option<(u64, bool)>, hot: &mut Option<u64>, actions: &mut Vec<Action>) {
    let name = i.label.as_deref().unwrap_or_default();
    let resp = ui.interact(rect, panes::id(("insn-label", doc.id, i.offset)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Label {name}")));
    if resp.hovered() {
        ui.painter().hline(rect.shrink2(vec2(4.0, 0.0)).x_range(), rect.bottom() - 2.5, Stroke::new(1.0, fade(LINK(), 0.5)));
        *hot = Some(i.va);
    }
    if resp.double_clicked() {
        actions.push(Action::AskName(i.va));
    } else if resp.clicked() {
        *select = Some((i.offset, false));
    }
    zoom::steady(ui.ctx(), || resp.context_menu(|ui| {
        ui.set_width(230.0);
        if menu_item(ui, ph::GIT_BRANCH, "Find references", &commands::keys_for(Cmd::Xrefs)) {
            actions.push(Action::FindRefs(i.va));
        }
        if menu_item(ui, ph::PENCIL_SIMPLE, "Rename…", &commands::keys_for(Cmd::Rename)) {
            actions.push(Action::AskName(i.va));
        }
        if menu_item(ui, ph::COPY, "Copy name", "") {
            actions.push(Action::CopyText(name.to_string(), "Name copied"));
        }
    }));
    if !resp.context_menu_opened() {
        let about = symbol_at(doc, i.va).map(|s| if s.detail.is_empty() { s.source.label().to_string() } else { format!("{}, {}", s.source.label(), s.detail) });
        resp.on_hover_text(format!("{name}\n{}", about.unwrap_or_else(|| format!("{:X}", i.va))));
    }
}

/// What the menu of a row is about.
struct Menu<'a> {
    doc: &'a Doc,
    look: &'a Look<'a>,
    i: &'a Insn,
    /// Offset that following it leads to.
    target: Option<u64>,
    /// The program goes on here.
    next: bool,
    keep: Option<&'a String>,
    code: bool,
}

/// What can be done with an instruction, at most 12 rows. What does not apply is not there.
fn insn_menu(ui: &mut Ui, m: &Menu, actions: &mut Vec<Action>) {
    let (t, doc, i) = (Table::default(), m.doc, m.i);
    let whom = doc.whom(i);
    let stopped = m.look.phase == Phase::Stopped;
    let runs = m.look.now.is_some_and(|v| v.alive());
    let mut to = menus::Menu::default();

    if let Some(off) = m.target {
        to.go.push(t.act(Cmd::Follow, "Follow target", Action::Goto(off)));
    }
    to.go.push(t.act(Cmd::FollowInTab, if m.target.is_some() { "Open target in a new tab" } else { "Open in a new tab" }, Action::InTab(m.target.unwrap_or(i.offset))));
    let (refs, other) = t.references(doc, whom, i.va);
    to.go.push(refs);
    if m.code && doc.image.is_some() {
        to.go.push(t.row(Cmd::Pseudocode));
    }
    if doc.image.is_some() && runs {
        to.go.push(t.named(Cmd::SamePlace, commands::same_place(doc.live.is_some())));
    }

    if doc.image.is_some() {
        to.know.push(t.rename(doc, whom, i.va));
    }
    to.know.push(t.row(Cmd::AddNote));
    if !m.code {
        to.know.push(t.row(Cmd::InterpretAs));
        to.know.extend(t.untype(doc));
    }
    to.know.push(t.bookmark(doc));
    let explain = to.know.len();
    if let Some(k) = m.keep {
        to.know.push(menus::item(ph::CHECK, "Keep as note", Action::KeepNote(i.va, k.clone())));
    }

    if m.code && doc.can_break() {
        to.stop.push(t.breakpoint(doc.points.iter().any(|p| p.at == i.offset && p.watch.is_none()), true));
        let here = t.named(Cmd::RunToCursor, "Run to here");
        if stopped {
            to.stop.push(menus::sub(ph::PLAY, "Run", vec![here, t.row(Cmd::GoOnHere), t.row(Cmd::Record)]));
        } else if runs {
            to.stop.push(here);
        }
    }
    if m.next {
        to.stop.push(t.row(if i.flow == Flow::Cond { Cmd::FlipBranch } else { Cmd::Skip }));
    }

    // Where the menu would get too long for these two, their keys are still there.
    if to.go.len() + to.know.len() + to.stop.len() < 11 {
        to.know.insert(explain, t.row(Cmd::Explain));
    } else {
        to.more.push(t.row(Cmd::Explain));
    }
    if m.look.moment.is_some() {
        let all = to.go.len() + to.know.len() + to.stop.len();
        if all < 11 { &mut to.know } else { &mut to.more }.push(t.row(Cmd::WhereFrom));
    }
    to.more.push(t.row(Cmd::Definition));
    to.more.extend(other);
    if let Some(v) = i.target.filter(|v| *v != whom) {
        to.more.push(menus::item(ph::GIT_BRANCH, "Find references to target", Action::FindRefs(v)));
    }
    if doc.image.is_some() {
        let (va, label) = if whom != i.va { (Some(i.va), "Name this address…") } else { (i.target, "Rename target…") };
        to.more.extend(va.map(|va| menus::item(ph::PENCIL_SIMPLE, label, Action::AskName(va))));
    }
    to.more.extend(shape_ui::unsay(doc, i.va).map(|(label, unsay)| menus::item(ph::X, &label, unsay)));
    to.more.extend([Item::Line, t.row(Cmd::Rewrite), t.row(Cmd::Nop)]);
    if i.flow == Flow::Cond {
        to.more.extend([t.row(Cmd::InvertBranch), t.row(Cmd::ForceBranch)]);
    }
    if doc.buffer.view().patched_mask(i.offset..i.offset + i.len).contains(&true) {
        to.more.push(t.row(Cmd::Revert));
    }
    to.more.extend([Item::Line, menus::item(ph::COPY, "Copy text", Action::CopyText(i.text(), "Instruction copied")), t.named(Cmd::CopyAs(Format::Hex), "Copy bytes"), t.row(Cmd::CopyOffset)]);
    to.show(ui, 270.0, actions);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::buffer::Buffer;

    fn doc(b: &[u8]) -> Doc {
        Doc::new(0, Buffer::from_vec(b.to_vec()), 0.0)
    }

    #[test]
    fn anchor_holds_until_the_cursor_leaves() {
        let mut code = vec![0x48, 0x89, 0xE5, 0xE8, 0, 0, 0, 0];
        code.extend([0x90; 2000]);
        let mut d = doc(&code);
        update(&mut d, false);
        assert_eq!(d.disasm.anchor, 0);
        d.view.cursor = 5; // inside the call
        update(&mut d, false);
        assert_eq!((d.disasm.anchor, d.disasm.scroll_to), (0, Some(1)));
        update(&mut d, true);
        assert_eq!(d.disasm.anchor, 5);
        d.view.cursor = 0;
        update(&mut d, false);
        assert_eq!(d.disasm.anchor, 0, "left the listing, so it follows");
    }

    /// The program has got memory below its code, and the image does not know that yet.
    #[test]
    fn a_function_begins_where_it_did_when_memory_moves() {
        use crate::{dbg::{Memory, Region, RegionKind, View}, re::image::Section};
        struct Nops;
        impl Memory for Nops {
            fn read(&self, _: u64, out: &mut [u8]) -> usize {
                out.fill(0x90);
                out.len()
            }
        }
        let region = |start, exec| Region { range: start..start + 0x1000, kind: RegionKind::Private, read: true, write: false, exec, guard: false };
        let view = View { regions: vec![region(0x4000, false), region(0x20000, true)].into(), ..Default::default() };
        let mut d = super::super::live::open(1, &view, std::sync::Arc::new(Nops), Default::default(), None, &Context::default()).unwrap();
        let section = Section { size: 0x1000, va: 0x20000, vsize: 0x1000, read: true, exec: true, ..Default::default() };
        let function = Symbol { va: 0x20100, name: "function".into(), ..Default::default() };
        d.image = Some(std::sync::Arc::new(Image::live(Arch::X64, 0, None, vec![section], vec![function])));
        d.view.cursor = 0x1110;
        update(&mut d, false);
        assert_eq!((d.disasm.anchor, d.disasm.scroll_to), (0x1100, Some(16)));
    }

    #[test]
    fn edits_refresh_the_listing_in_place() {
        let mut d = doc(&[0x90; 100]);
        update(&mut d, false);
        d.view.cursor = 10;
        d.buffer.overwrite(10, &[0xC3], false);
        update(&mut d, false);
        assert_eq!((d.disasm.anchor, d.disasm.insns[10].flow), (0, Flow::Ret));
    }

    #[test]
    fn arrows_do_not_share_a_lane_when_they_overlap() {
        // jmp +4; je +0; nops
        let mut d = doc(&[0xEB, 0x04, 0x74, 0x01, 0x90, 0x90, 0x90, 0x90]);
        update(&mut d, false);
        let lines: Vec<usize> = (0..d.disasm.insns.len()).collect();
        let a = arrows(&d.disasm.insns, &lines, &(0..lines.len()), Some(0), None, |_| None);
        assert_eq!(a.len(), 2);
        assert_ne!(a[0].lane, a[1].lane);
        assert!(a[0].lit && !a[1].lit);
        // The branch the program is at comes first and says where it goes. What merely leads there is not lit.
        let a = arrows(&d.disasm.insns, &lines, &(0..lines.len()), Some(1), Some((1, Some(false))), |_| None);
        assert_eq!((a[0].from, a[0].goes, a[1].goes), (1, Some(false), None));
        let a = arrows(&d.disasm.insns, &lines, &(0..lines.len()), Some(4), Some((4, None)), |_| None);
        assert!(a.iter().all(|a| !a.lit));
    }

    #[test]
    fn a_new_instruction_covers_whole_ones() {
        // mov ebp,esp; ret; nop
        let mut d = doc(&[0x48, 0x89, 0xE5, 0xC3, 0x90]);
        update(&mut d, false);
        let all = &d.disasm.insns;
        assert_eq!(fitted(all, vec![0x31, 0xC0]), Some((vec![0x31, 0xC0, 0x90], 1)), "what is left does nothing");
        assert_eq!(fitted(all, vec![0xB8, 1, 0, 0, 0]), Some((vec![0xB8, 1, 0, 0, 0], 3)));
        assert_eq!(fitted(&all[..2], vec![0xB8, 1, 0, 0, 0]), None);
    }

    #[test]
    fn target_text_is_found() {
        let mut d = doc(&[0xE8, 0x40, 0, 0, 0, 0x90]);
        update(&mut d, false);
        let i = &d.disasm.insns[0];
        let s = target_span(&i.tokens, i.target, None).unwrap();
        assert_eq!(&i.text()[s], "0x45");
    }
}
