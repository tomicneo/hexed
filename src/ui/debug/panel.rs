//! The run controls, the views of the program one by one, and the pieces they are made of.
use super::{Controls, Debugger, State, bar, kept, lists, names::Eyes, registers, stack, variables};
use crate::{
    dbg::{
        Memory, Status, View,
        moment::{Moment, When},
    },
    ui::{
        anim,
        commands::{Cmd, NEEDS},
        doc::{Action, Doc},
        look::Look,
        panes,
        stage,
        theme::{self, *},
        themes::Here,
        widgets::*,
    },
};
use eframe::egui::{
    Align, Align2, Color32, Context, EventFilter, FontId, Id, Key, Layout, Modifiers, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
    WidgetInfo, pos2, vec2,
};
use std::{ops::Range, sync::Arc};

pub(super) const PAD: f32 = 10.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Registers,
    Stack,
    Calls,
    Breakpoints,
    Threads,
    Modules,
    Memory,
    Log,
    Variables,
}

impl Tab {
    pub const ALL: [Tab; 9] = [Tab::Registers, Tab::Stack, Tab::Calls, Tab::Breakpoints, Tab::Threads, Tab::Modules, Tab::Memory, Tab::Log, Tab::Variables];
    pub fn label(self) -> &'static str {
        ["Registers", "Stack", "Calls", "Breakpoints", "Threads", "Modules", "Memory", "Log", "Variables"][self as usize]
    }
    pub fn icon(self) -> &'static str {
        [ph::CPU, ph::STACK, ph::LIST_NUMBERS, ph::RECORD, ph::ARROWS_SPLIT, ph::PACKAGE, ph::MAP_TRIFOLD, ph::SCROLL, ph::TREE_VIEW][self as usize]
    }
}

/// The view to describe in words. For the blink a step takes, the last stop still counts.
pub(super) fn calm(look: &Look, s: &State, ctx: &Context) -> Option<Arc<View>> {
    let view = look.now?.clone();
    if let (Some(since), Some(m)) = (s.running_since, look.moment) {
        let left = super::PATIENCE - (ctx.input(|i| i.time) - since);
        if left > 0.0 {
            ctx.request_repaint_after_secs(left as f32 + 0.01);
            return Some(m.view.clone());
        }
    }
    Some(view)
}

/// The run bar, and below it why the program could not start. `rect` is what `height` asked for.
/// `doc` is the memory document, whose `image` names every address. Called once per frame, before
/// any `area`. `front` is the document one works in, which is what the offers are about.
pub fn strip(ui: &mut Ui, rect: Rect, dbg: &mut Debugger, doc: Option<&Doc>, front: Option<&Doc>, actions: &mut Vec<Action>) {
    dbg.tell(doc);
    let (look, own) = dbg.split();
    kept::tick(&look, doc, own.kept);
    if rect.height() <= 0.0 || dbg.told.now.is_none() {
        return;
    }
    let (look, mut own) = dbg.split();
    let own = &mut own;
    // Both keep their full size and are revealed by the edge.
    ui.painter().rect_filled(rect, 0.0, BG());
    // Below everything, since the track of a recording lies on it.
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE()));
    let top = Rect::from_min_size(rect.min, vec2(rect.width(), super::BAR));
    let below = Rect::from_min_size(top.left_bottom(), vec2(rect.width(), super::WHY));
    let ev = doc.map(|d| look.on(d));
    let eyes = look.moment.map(|m| Eyes { view: &m.view, image: doc.and_then(|d| d.image.as_deref()), doc, moment: Some(m), ev: ev.as_ref(), memory: None, bytes: None, session: None, locked: "", missing: "" });
    if let Some(e) = &eyes {
        name_here(e, own.state);
    }
    let mut u = child(ui, top, rect, "debug-bar");
    bar::bar(&mut u, top, &look, own, eyes.as_ref(), front, actions);
    if let Some(Status::Failed(why)) = look.now.map(|v| &v.status) {
        failure(&mut child(ui, below, rect, "debug-failure"), below, own, why, actions);
    }
}

/// Keep the name of the instruction stopped at, which the bar cannot look up itself.
fn name_here(eyes: &Eyes, s: &mut State) {
    let Some(ip) = eyes.view.ip() else { return };
    if s.here.as_ref().is_none_or(|h| h.0 != ip) || eyes.doc.is_some_and(|d| s.lists.revision != d.revision) {
        s.here = Some((ip, eyes.name(ip).unwrap_or_default()));
        s.lists.revision = eyes.doc.map_or(0, |d| d.revision);
    }
}

/// One view of the program. `doc` is the memory document, whose `image` names every address.
pub fn area(ui: &mut Ui, rect: Rect, tab: Tab, dbg: &mut Debugger, doc: Option<&Doc>, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let (look, mut own) = dbg.split();
    let own = &mut own;
    let Some(view) = look.now else {
        // What the last run told stays readable.
        if tab == Tab::Log {
            lists::log(&mut child(ui, rect, rect, "debug-log"), rect, &look, None, own.state, actions);
        }
        return;
    };
    let image = doc.and_then(|d| d.image.clone());
    // Values are those of the last stop. They stay while the program runs, only quieter.
    let shown = look.moment.map_or(view, |m| &m.view);
    // Of an earlier stop only what was kept is shown, and nothing explained with what is there now.
    let past = look.moment.filter(|m| m.when != When::Now);
    let ev = doc.map(|d| look.on(d));
    let eyes = Eyes {
        view: shown,
        image: image.as_deref(),
        doc,
        moment: look.moment,
        ev: ev.as_ref(),
        memory: look.moment.map(|m| m as &dyn Memory),
        bytes: doc.filter(|_| past.is_none()).map(|d| d.buffer.view()),
        session: own.session.filter(|_| past.is_none()),
        locked: if past.is_some() { "Back to now first" } else { "Pause the program first" },
        missing: if past.is_some() { "not kept" } else if view.alive() { "not readable" } else { "" },
    };
    // The memory of a program that has ended is gone. What was read of it stays.
    if let Some(d) = doc {
        own.state.revision = d.revision;
    }
    let revision = own.state.revision;
    own.state.names.keep((shown.pid, look.moment.map_or(When::Now, |m| m.when), shown.stop, shown.revision, revision));

    let stale = calm(&look, own.state, &ctx).is_some_and(|v| !v.stopped());
    let dim = 1.0 - 0.55 * anim::toggle(&ctx, Id::unique("debug-stale"), stale, 0.25);
    let on = view.stopped() && past.is_none();
    let mut u = child(ui, rect, rect, ("debug-area", tab as u8));
    content(&mut u, rect, tab, &eyes, &look, own, dim, on, doc, actions);
    if let Some(n) = dbg.state.pick.take()
        && let Some(m) = &mut dbg.told.moment
    {
        m.frame = n;
    }
}

/// Give the keyboard to a view: to the first of what it shows, or where it was last.
pub fn enter(ctx: &Context, dbg: &Debugger, tab: Tab) {
    let id = match tab {
        Tab::Registers => dbg.told.moment.as_ref().and_then(|m| registers::first(&m.view)),
        Tab::Stack => dbg.told.moment.as_ref().and_then(|m| m.view.sp()).map(stack::slot),
        t => Some(row_id(ctx, &t.label().to_lowercase())),
    };
    if let Some(id) = id {
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

/// Which moment it is, if not now.
pub fn ago(m: &Moment) -> String {
    match m.when {
        When::Step(n) => format!("step {}", commas(n as u64 + 1)),
        _ => format!("{} back", plural(m.back as u64, "stop", "stops")),
    }
}

/// How many there are to list, where the title says so.
pub fn count(dbg: &Debugger, tab: Tab) -> usize {
    match (tab, &dbg.told.now) {
        (Tab::Breakpoints, Some(v)) => v.breakpoints.len(),
        (Tab::Threads, Some(v)) => v.threads.len(),
        _ => 0,
    }
}

/// `eyes.view` is the moment looked at, `look.now` the present.
#[expect(clippy::too_many_arguments)]
fn content(ui: &mut Ui, rect: Rect, tab: Tab, eyes: &Eyes, look: &Look, own: &mut Controls, dim: f32, on: bool, doc: Option<&Doc>, actions: &mut Vec<Action>) {
    let now: &View = look.now.map_or(eyes.view, |v| v);
    let s = &mut *own.state;
    let never = eyes.view.registers.is_empty();
    if matches!(tab, Tab::Registers | Tab::Stack | Tab::Calls | Tab::Variables) {
        if never {
            let body = match now.status {
                // Not a matter of pausing: there is nobody who could read them.
                _ if now.looks && now.alive() => NEEDS,
                Status::Starting => "The program is starting",
                Status::Running => "Pause the program to look",
                Status::Detached => "The program runs on by itself",
                _ => "The program has ended",
            };
            // None are on their way either.
            quiet(ui, rect, &format!("No {}{}", tab.label().to_lowercase(), if now.looks { "" } else { " yet" }), body);
            return;
        }
        ui.multiply_opacity(dim);
    }
    // While it runs an engine may list nothing; the last known state beats an empty list.
    let list = |empty: bool| if empty { eyes.view } else { now };
    match tab {
        Tab::Registers => registers::show(ui, rect, eyes, look, s, own.kept, dim, on, actions),
        Tab::Stack => stack::show(ui, rect, eyes, look, s, on, actions),
        Tab::Calls => lists::calls(ui, rect, eyes, look.moment.map_or(0, |m| m.frame), s, on, actions),
        Tab::Breakpoints if now.looks => lists::waiting(ui, rect, now, own.waiting),
        Tab::Breakpoints => lists::breakpoints(ui, rect, now, eyes, s, picked(doc), actions),
        Tab::Threads => lists::threads(ui, rect, list(now.threads.is_empty()), eyes, actions),
        Tab::Modules => lists::modules(ui, rect, list(now.modules.is_empty()), s, actions),
        Tab::Memory => lists::memory(ui, rect, list(now.regions.is_empty()), s, actions),
        Tab::Log => lists::log(ui, rect, look, Some(eyes), s, actions),
        Tab::Variables => variables::show(ui, rect, eyes, look, s, own.kept, on, actions),
    }
}

/// Addresses selected in the memory document.
fn picked(doc: Option<&Doc>) -> Option<Range<u64>> {
    let d = doc?;
    let r = d.focus();
    let va = d.va(r.start)?;
    Some(va..va + (r.end - r.start))
}

/// Why it could not start, as the bar above says, where the program's state would have been.
fn failure(ui: &mut Ui, rect: Rect, own: &mut Controls, why: &str, actions: &mut Vec<Action>) {
    let inner = rect.shrink2(vec2(24.0, 12.0));
    let width = inner.width().min(560.0);
    let left = rect.center().x - width / 2.0;
    let text = ui.painter().layout(why.into(), theme::ui(13.0), TEXT(), width - 22.0);
    let top = (rect.center().y - (text.size().y + 16.0 + 30.0) / 2.0).max(rect.top() + 8.0);
    let x = left + icon_text(ui, pos2(left, top + 8.0), ph::WARNING_CIRCLE, ERROR());
    ui.painter().galley(pos2(x, top), text.clone(), TEXT());
    let row = Rect::from_min_size(pos2(x, top + text.size().y + 16.0), vec2(width - 22.0, 30.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)));
    if let Some(again) = own.state.again()
        && button(&mut u, "Try again", Tone::Primary).clicked()
    {
        actions.push(again);
    }
    match own.state.origin.clone() {
        Some(super::Origin::Launch(l)) => {
            if button(&mut u, "Change how it starts", Tone::Quiet).clicked() {
                *own.start = Some(super::Start::Launch(l));
            }
        }
        _ => {
            if button(&mut u, "Pick another program", Tone::Quiet).clicked() {
                *own.start = Some(super::Start::Attach { filter: String::new() });
            }
        }
    }
    if button(&mut u, "Close", Tone::Quiet).clicked() {
        actions.push(Action::Run(Cmd::DebugStop));
    }
}

// ---------------------------------------------------------------- Pieces

fn icon_text(ui: &Ui, pos: eframe::egui::Pos2, glyph: &str, color: Color32) -> f32 {
    ui.painter().text(pos, Align2::LEFT_CENTER, glyph, icon(16.0), color);
    22.0
}

pub(in crate::ui) fn child(ui: &Ui, rect: Rect, clip: Rect, id: impl std::hash::Hash) -> Ui {
    let mut u = Ui::new(ui.ctx().clone(), panes::id(("debug-child", eframe::egui::util::hash(id))), UiBuilder::new().layer_id(ui.layer_id()).max_rect(rect));
    u.set_clip_rect(clip.intersect(ui.clip_rect()));
    u.set_opacity(ui.opacity());
    u.spacing_mut().item_spacing.y = 0.0;
    u
}

/// Centred explanation of an area with nothing in it.
pub(in crate::ui) fn quiet(ui: &Ui, rect: Rect, title: &str, body: &str) {
    let c = rect.center();
    stage::room(ui, rect, stage::Room::Empty);
    let text = ui.painter().text(c - vec2(0.0, 9.0), Align2::CENTER_CENTER, title, medium(12.5), DIM());
    let g = ui.painter().layout(body.into(), aside(12.0), FAINT(), rect.width() - 2.0 * PAD);
    let at = pos2(c.x - g.size().x / 2.0, c.y + 3.0);
    stage::quiet(ui, text | Rect::from_min_size(at, g.size()));
    ui.painter().galley(at, g, FAINT());
}

pub(in crate::ui) fn ring(ui: &Ui, rect: Rect, resp: &Response) {
    if resp.has_focus() {
        world().focus(ui.painter(), rect, false);
    }
}

/// A clickable row or cell. Clicking also gives it the keyboard, so Enter can follow.
pub(in crate::ui) fn cell(ui: &Ui, rect: Rect, id: Id, selected: bool, name: impl Into<String>) -> Response {
    let resp = ui.interact(rect, id, Sense::click());
    if selected {
        world().here(ui.painter(), Here::Cell, rect.shrink2(vec2(3.0, 0.0)), 1.0);
    } else if resp.contains_pointer() || resp.context_menu_opened() {
        // Also while the pointer is on something inside of the row.
        ui.painter().rect_filled(rect.shrink2(vec2(3.0, 0.0)), 5.0, HOVER());
    }
    ring(ui, rect.shrink2(vec2(3.0, 0.0)), &resp);
    let name = name.into();
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, &name));
    if resp.clicked() {
        resp.request_focus();
    }
    resp
}

/// How many stops ago the value at `id` changed, up to three. `stops` is `None` for what an outer call or
/// an earlier stop had, of which only `changed` can be told.
pub(super) fn age(ctx: &Context, id: Id, changed: bool, stops: Option<u64>) -> Option<u32> {
    let Some(stops) = stops else { return changed.then_some(0) };
    if changed {
        ctx.data_mut(|d| d.insert_temp(id, stops));
        return Some(0);
    }
    ctx.data(|d| d.get_temp::<u64>(id)).and_then(|at| stops.checked_sub(at)).filter(|n| *n < 4).map(|n| n as u32)
}

/// Whether `id` has the keyboard and this key was pressed for it. Takes the key.
pub(in crate::ui) fn takes(ui: &Ui, id: Id, key: Key) -> bool {
    ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, key))
}

pub(super) fn list_id(id: &str) -> Id {
    panes::id(("debug-list", id))
}
/// The row that had the keyboard last.
fn row_id(ctx: &Context, id: &str) -> Id {
    let key = list_id(id);
    let (at, ..): (usize, f32, f32) = ctx.data(|d| d.get_temp(key)).unwrap_or_default();
    key.with(at)
}

/// Puts a row of a list into view with its next frame, if it is not in it.
pub(super) fn bring_row(ctx: &Context, id: &'static str, row: usize) {
    ctx.data_mut(|d| d.insert_temp(list_id(id).with("bring"), row));
}

/// Rows of one height, building only the visible ones. Arrow keys walk through all of them.
pub(super) fn list(ui: &mut Ui, id: &'static str, height: f32, n: usize, tail: bool, mut f: impl FnMut(&mut Ui, Rect, Id, usize)) {
    let key = list_id(id);
    let (at, top, seen): (usize, f32, f32) = ui.data(|d| d.get_temp(key)).unwrap_or((0, 0.0, 0.0));
    let mut area = ScrollArea::vertical().id_salt(id).auto_shrink(false).stick_to_bottom(tail);
    if at < n && ui.memory(|m| m.has_focus(key.with(at))) {
        ui.memory_mut(|m| m.set_focus_lock_filter(key.with(at), EventFilter { vertical_arrows: true, ..Default::default() }));
        let page = ((seen / height) as usize).max(2) - 1;
        let to = ui.input_mut(|i| {
            let mut on = |k| i.consume_key(Modifiers::NONE, k);
            if on(Key::ArrowDown) {
                at + 1
            } else if on(Key::ArrowUp) {
                at.saturating_sub(1)
            } else if on(Key::PageDown) {
                at + page
            } else if on(Key::PageUp) {
                at.saturating_sub(page)
            } else if on(Key::Home) {
                0
            } else if on(Key::End) {
                n
            } else {
                at
            }
        });
        let to = to.min(n - 1);
        if to != at {
            ui.memory_mut(|m| m.request_focus(key.with(to)));
            let y = to as f32 * height;
            if y < top {
                area = area.vertical_scroll_offset(y);
            } else if y + height > top + seen {
                area = area.vertical_scroll_offset(y + height - seen);
            }
        }
    }
    let wanted = ui.data_mut(|d| d.remove_temp::<usize>(key.with("bring")));
    if let Some(y) = wanted.filter(|i| *i < n).map(|i| i as f32 * height)
        && (y < top || y + height > top + seen)
    {
        area = area.vertical_scroll_offset((y - (seen - height) / 2.0).max(0.0));
    }
    let mut focused = at;
    let out = area.show_rows(ui, height, n, |ui, range| {
        for i in range {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            if ui.memory(|m| m.has_focus(key.with(i))) {
                focused = i;
            }
            f(ui, rect, key.with(i), i);
        }
    });
    ui.data_mut(|d| d.insert_temp(key, (focused, out.state.clamped_offset().y, out.inner_rect.height())));
}

/// Hex digits with the leading zeros receding, so that the size of a number shows.
pub(in crate::ui) fn hex(ui: &Ui, x: f32, y: f32, value: u128, digits: usize, font: &FontId, color: Color32) -> f32 {
    let text = format!("{value:0digits$X}");
    let zeros = text.bytes().take_while(|b| *b == b'0').count().min(text.len() - 1);
    let x = if zeros > 0 { text_at(ui, pos2(x, y), &text[..zeros], font.clone(), mix(FAINT(), BG(), 0.55), f32::INFINITY) } else { x };
    text_at(ui, pos2(x, y), &text[zeros..], font.clone(), if value == 0 { mix(color, FAINT(), 0.8) } else { color }, f32::INFINITY)
}

/// Start typing over a value, with the old one selected.
pub(super) fn begin(ui: &Ui, s: &mut State, what: super::Target, text: String) {
    over(ui, &text);
    s.edit = Some(super::Edit { what, text });
}

/// The field of `edit` has the keyboard next, with all of this text selected.
pub fn over(ui: &Ui, text: &str) {
    use eframe::egui::text::CCursorRange;
    let id = super::field_id();
    let mut st = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::select_all_str(text)));
    TextEdit::store_state(ui.ctx(), id, st);
    ui.memory_mut(|m| m.request_focus(id));
}

#[derive(PartialEq)]
pub enum Typed {
    More,
    Cancel,
    Enter,
}

/// The field for a value being typed over in place. A mistake is explained and keeps it open.
pub fn edit(ui: &mut Ui, rect: Rect, text: &mut String, size: f32, error: Option<&str>, name: &str) -> Typed {
    let id = super::field_id();
    if error.is_some() {
        ui.painter().rect(rect, 5.0, BG(), Stroke::new(1.0, ERROR()), StrokeKind::Inside);
    } else {
        accent_outline(ui.painter(), rect, 5.0, 1.0, BG());
    }
    let inner = rect.shrink2(vec2(5.0, 0.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    // Rows are lower than a field usually is.
    u.spacing_mut().interact_size.y = 0.0;
    let resp = u.add(
        TextEdit::singleline(text)
            .id(id)
            .font(mono(size))
            .text_color(TEXT())
            .frame(eframe::egui::Frame::NONE)
            .margin(eframe::egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    );
    resp.clone().on_hover_text(name);
    if let Some(e) = error {
        resp.show_tooltip_text(eframe::egui::RichText::new(e).color(ERROR()));
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        return Typed::Cancel;
    }
    if submitted(ui, &resp) {
        if error.is_some() {
            resp.request_focus();
            return Typed::More;
        }
        return Typed::Enter;
    }
    if resp.lost_focus() { Typed::Cancel } else { Typed::More }
}

/// Context menu of a row.
pub(in crate::ui) fn menu(resp: &Response, items: impl FnOnce(&mut Ui)) {
    panes::zoom::steady(&resp.ctx, || {
        resp.context_menu(|ui| {
            ui.set_width(230.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            items(ui);
        })
    });
}

/// A line between the groups of a menu.
pub(in crate::ui) fn gap(ui: &mut Ui) {
    ui.add_space(3.0);
    hline(ui);
    ui.add_space(3.0);
}

/// A menu item that says why it is not available.
pub(in crate::ui) fn item(ui: &mut Ui, glyph: &str, label: &str, keys: &str, no: Option<&str>) -> bool {
    let r = ui.add_enabled_ui(no.is_none(), |ui| menu_item(ui, glyph, label, keys));
    if let Some(why) = no {
        r.response.on_hover_text(why);
        return false;
    }
    r.inner
}
