//! The conversation, and the place to write.
use super::{Fate, Item, bubble, keep, open_setup, send, stop, text};
use crate::{
    ai::permit::{Preset, Rules},
    ui::{
        anim,
        app::App,
        commands::Cmd,
        doc::Action,
        panes::zoom,
        theme::{self, *},
        themes::Plate,
        widgets::*,
    },
};
use eframe::egui::{
    self, Align2, Id, Key, KeyboardShortcut, Label, Modifiers, Popup, Rect, RichText, ScrollArea, Sense, Shape, TextEdit, Ui, UiBuilder, pos2, util::hash, vec2,
};
use std::collections::HashSet;

/// What belongs to the pane alone.
#[derive(Default)]
pub struct Pane {
    /// Height of each item, and what that was measured with. What cannot be seen is not laid out.
    heights: Vec<(u64, f32)>,
    /// Calls and thoughts that are unfolded.
    open: HashSet<usize>,
    /// Where one writes, in its window.
    pub composer: Option<Rect>,
    /// Go to the end, wherever the list was scrolled to.
    down: bool,
    /// Take the keyboard as soon as there is something to write into.
    focus: bool,
}

impl Pane {
    pub fn follow(&mut self) {
        self.down = true;
    }
    pub fn reset(&mut self) {
        *self = Self { composer: self.composer, ..Default::default() };
    }
}

pub fn composer_id() -> Id {
    Id::unique("assistant-composer")
}

/// Give the keyboard to the place to write, now or as soon as it is there.
pub fn enter(app: &mut App) {
    app.assistant.pane.focus = true;
}

pub fn draw(app: &mut App, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
    let rect = rect.shrink2(vec2(10.0, 0.0));
    let ctx = ui.ctx().clone();
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 30.0));
    top(app, ui, bar);
    let write = compose(app, ui, rect);
    app.assistant.pane.composer = Some(write);
    let mut bottom = write.top() - 8.0;
    if app.panes.rect(crate::ui::panes::View::Assistant.id()).is_some_and(|r| r.0 == app.views.front) {
        bottom -= app.assistant.ask.room(&ctx);
    }
    let list = Rect::from_min_max(pos2(rect.left(), bar.bottom() + 4.0), pos2(rect.right(), bottom.max(bar.bottom() + 40.0)));
    let mut u = ui.new_child(UiBuilder::new().max_rect(list));
    u.set_clip_rect(list.expand2(vec2(6.0, 0.0)).intersect(ui.clip_rect()));
    if app.assistant.items.is_empty() { welcome(app, &mut u, actions) } else { items(app, &mut u, actions) }
}

// ---------------------------------------------------------------- Above

fn top(app: &mut App, ui: &mut Ui, rect: Rect) {
    let mut u = ui.new_child(UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    u.spacing_mut().item_spacing.x = 6.0;
    let c = &app.assistant.config;
    let who = c.service().map_or("No service".into(), |s| if s.model.is_empty() { s.name.clone() } else { s.model.clone() });
    let room = rect.width() - 170.0;
    let who = short(&u, &format!("{who}  {}", ph::CARET_DOWN), room);
    let resp = chip(&mut u, &who, false, "Who answers");
    let mut set = false;
    zoom::steady(u.ctx(), || {
        Popup::menu(&resp).show(|ui| {
            ui.set_width(260.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            let c = &mut app.assistant.config;
            for i in 0..c.services.len() {
                let s = &c.services[i];
                if menu_item(ui, if i == c.pick { ph::CHECK } else { "" }, &s.name, &s.model) {
                    c.pick = i;
                    set = true;
                }
            }
            if menu_item(ui, ph::SLIDERS_HORIZONTAL, "Set up…", "") {
                open_setup(app);
            }
        })
    });
    let rules = &app.assistant.config.rules;
    let label = rules.preset().map_or("Own rules", Preset::label);
    let resp = chip(&mut u, &format!("{}  {label}", ph::SHIELD_CHECK), false, "What it may do");
    zoom::steady(u.ctx(), || {
        Popup::menu(&resp).show(|ui| {
            ui.set_width(270.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            for p in Preset::ALL {
                let on = app.assistant.config.rules.preset() == Some(p);
                let (r, resp) = row(ui, 48.0, false);
                let text = if resp.hovered() || on { TEXT() } else { mix(DIM(), TEXT(), 0.6) };
                ui.painter().text(r.left_top() + vec2(9.0, 13.0), Align2::LEFT_CENTER, if on { ph::CHECK } else { "" }, icon(13.0), LINK());
                text_at(ui, r.left_top() + vec2(30.0, 13.0), p.label(), medium(12.5), text, 200.0);
                let g = ui.painter().layout(p.about().into(), theme::ui(11.0), FAINT(), r.width() - 38.0);
                ui.painter().with_clip_rect(r).galley(r.left_top() + vec2(30.0, 21.0), g, FAINT());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, p.label()));
                if resp.on_hover_text(p.about()).clicked() {
                    app.assistant.config.rules = Rules::from(p);
                    set = true;
                    ui.close();
                }
            }
            if menu_item(ui, ph::SLIDERS_HORIZONTAL, "Every rule…", "") {
                open_setup(app);
                app.assistant.setup.as_mut().unwrap().rules = true;
            }
        })
    });
    if set {
        keep(app);
    }
    let mut right = ui.new_child(UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
    right.spacing_mut().item_spacing.x = 2.0;
    if icon_button(&mut right, ph::PLUS, "New conversation", 26.0).clicked() {
        super::anew(app);
        enter(app);
    }
}

fn short(ui: &Ui, text: &str, width: f32) -> String {
    let fits = |t: &str| galley(ui, t, medium(11.0), TEXT(), f32::INFINITY).size().x <= width.max(60.0);
    if fits(text) {
        return text.into();
    }
    let mut n = text.chars().count();
    while n > 4 {
        n -= 1;
        let t: String = text.chars().take(n).chain(['…']).collect();
        if fits(&t) {
            return t;
        }
    }
    "…".into()
}

// ---------------------------------------------------------------- Below

fn compose(app: &mut App, ui: &mut Ui, rect: Rect) -> Rect {
    let (id, ctx) = (composer_id(), ui.ctx().clone());
    let busy = app.assistant.busy();
    let font = theme::ui(13.0);
    let wide = rect.width() - 24.0 - 34.0;
    let text = galley_of(ui, &app.assistant.draft, font.clone(), wide);
    let high = anim::smooth(&ctx, id.with("height"), text.clamp(20.0, 160.0) + 18.0, 24.0);
    let foot = 20.0;
    let r = Rect::from_min_max(pos2(rect.left(), rect.bottom() - high - foot - 4.0), pos2(rect.right(), rect.bottom() - foot - 4.0));
    // A click anywhere else takes the keyboard away in the same frame.
    if app.assistant.pane.focus && !ctx.input(|i| i.pointer.any_click()) {
        app.assistant.pane.focus = false;
        ctx.memory_mut(|m| m.request_focus(id));
    }
    let focused = ctx.memory(|m| m.has_focus(id));
    let focus = anim::toggle(&ctx, id.with("focus"), focused, 0.15);
    world().plate(ui.painter(), Plate::Field { focus, error: false, ground: ui.visuals().panel_fill }, r, 0.0, false);
    // Enter sends. Whoever writes with an input method presses it for that first.
    let go = focused && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if focused && busy && app.assistant.question().is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        stop(app);
    }
    let inner = Rect::from_min_max(r.min + vec2(11.0, 9.0), pos2(r.right() - 38.0, r.bottom() - 7.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(inner));
    u.set_clip_rect(inner.expand(2.0).intersect(ui.clip_rect()));
    let hint = if busy { "Write what comes next" } else { "Ask about this program" };
    let resp = ScrollArea::vertical().id_salt(id.with("scroll")).max_height(inner.height()).show(&mut u, |ui| {
        ui.add(
            TextEdit::multiline(&mut app.assistant.draft)
                .id(id)
                .font(font.clone())
                .text_color(TEXT())
                .hint_text(RichText::new(hint).font(font).color(FAINT()))
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .desired_rows(1)
                .desired_width(inner.width())
                .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)),
        )
    });
    resp.inner.widget_info(|| egui::WidgetInfo::text_edit(true, "", &app.assistant.draft, "Message to the assistant"));

    let b = Rect::from_min_size(pos2(r.right() - 33.0, r.bottom() - 32.0), vec2(27.0, 27.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(b));
    let empty = app.assistant.draft.trim().is_empty();
    if busy && empty {
        if icon_button(&mut u, ph::STOP, "Stop the assistant", 27.0).clicked() {
            stop(app);
            enter(app);
        }
    } else if icon_toggle(&mut u, ph::PAPER_PLANE_RIGHT, "Send", 27.0, !empty).clicked() || go {
        let text = std::mem::take(&mut app.assistant.draft);
        send(app, &ctx, text, "");
        enter(app);
    }

    // What it cost so far, and what it is doing.
    let a = &app.assistant;
    let y = rect.bottom() - foot / 2.0 - 2.0;
    let left = if a.question().is_some() {
        "Waits for your answer".into()
    } else if let Some(t) = a.since {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        format!("Working, {} s", t.elapsed().as_secs())
    } else if let Some(n) = &a.next {
        format!("Next: {}", n.lines().next().unwrap_or_default())
    } else {
        "Enter sends, Shift Enter makes a new line".into()
    };
    let u = &a.used;
    let mut cost = if u.input + u.output == 0 { String::new() } else { format!("{} in, {} out", thousands(u.input), thousands(u.output)) };
    if u.cost > 0.0 {
        cost += &if u.cost < 0.01 { ", under $0.01".into() } else { format!(", ${:.2}", u.cost) };
    }
    let end = if cost.is_empty() { rect.right() } else { text_right(ui, pos2(rect.right() - 2.0, y), &cost, theme::ui(11.0), FAINT()) };
    text_at(ui, pos2(rect.left() + 2.0, y), &left, theme::ui(11.0), FAINT(), end - rect.left() - 12.0);
    r
}

fn thousands(n: u64) -> String {
    if n < 1000 { n.to_string() } else { format!("{:.1}k", n as f64 / 1000.0) }
}

/// Height of a text that is wrapped.
fn galley_of(ui: &Ui, text: &str, font: egui::FontId, width: f32) -> f32 {
    ui.painter().layout(if text.is_empty() { " ".into() } else { text.into() }, font, TEXT(), width).size().y
}

// ---------------------------------------------------------------- The conversation

/// Before anything was said.
fn welcome(app: &mut App, ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.add_space((ui.available_height() * 0.12).min(60.0));
    let wide = ui.available_width();
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(ph::SPARKLE).font(icon(30.0)).color(mix(LINE_STRONG(), HERE(), 0.6)));
        ui.add_space(2.0);
        ui.label(RichText::new("Explains and debugs with you").font(medium(13.5)).color(TEXT()));
        let text = if app.assistant.config.services.is_empty() { "It needs a service that answers: any with an API like that of OpenAI, or Claude Code on this computer" } else { "It sees what is open here, and asks before it changes anything unless you allow it" };
        ui.set_max_width(wide.min(290.0));
        ui.add(Label::new(RichText::new(text).font(theme::ui(12.0)).color(DIM())).wrap());
        ui.add_space(10.0);
        if app.assistant.config.services.is_empty() {
            if button(ui, "Set up a service", Tone::Primary).clicked() {
                open_setup(app);
            }
            return;
        }
        let stopped = app.debug.view().is_some_and(|v| v.stopped());
        let file = app.doc().is_some();
        let running = app.debug.view().is_some_and(|v| v.alive());
        let debugged = app.debug.debugged();
        let ways = [
            (stopped, "Why did it stop here?", Some(Cmd::WhyStopped), ""),
            (file, "Explain what is at the cursor", Some(Cmd::Explain), ""),
            (file, "What does this program do?", None, "What does this program do? Give me an overview: its purpose, how it is built, and the most interesting functions."),
            (file && !running, "Run it to main and look around", None, "Start the program, stop at main or its entry point, and tell me what it is about to do."),
            (debugged, "Find who changes a value", None, "I want to find out which code changes a value in memory. Ask me which one, then find it."),
        ];
        for (_, label, cmd, text) in ways.into_iter().filter(|w| w.0) {
            if chip(ui, label, false, "").clicked() {
                match cmd {
                    Some(c) => actions.push(Action::Run(c)),
                    None => send(app, &ui.ctx().clone(), text.into(), ""),
                }
            }
        }
    });
}

fn items(app: &mut App, ui: &mut Ui, actions: &mut Vec<Action>) {
    let n = app.assistant.items.len();
    let down = std::mem::take(&mut app.assistant.pane.down);
    let mut heights = std::mem::take(&mut app.assistant.pane.heights);
    heights.resize(n, (0, 0.0));
    let mut clicked = None;
    let wide = ui.available_width();
    ScrollArea::vertical().id_salt("assistant-items").auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(wide - 4.0);
        for (i, seen) in heights.iter_mut().enumerate() {
            let item = &app.assistant.items[i];
            let open = app.assistant.pane.open.contains(&i);
            let last = i + 1 == n;
            let key = key(item, open, wide, last && app.assistant.busy());
            let at = Rect::from_min_size(ui.cursor().min, vec2(wide - 4.0, seen.1));
            if seen.0 == key && !ui.is_rect_visible(at.expand(40.0)) {
                ui.allocate_space(at.size());
                continue;
            }
            // Something new comes up from below.
            let t = anim::toggle(ui.ctx(), Id::unique(("assistant-item", i)), true, 0.18);
            let r = ui.scope(|ui| {
                ui.multiply_opacity(t);
                ui.add_space(if i == 0 { 2.0 } else { gap(&app.assistant.items[i - 1], item) });
                one(ui, i, item, open, last && app.assistant.busy())
            });
            *seen = (key, r.response.rect.height());
            match r.inner {
                Some(Hit::Address(va)) => clicked = Some(va),
                Some(Hit::Fold) => {
                    if !app.assistant.pane.open.remove(&i) {
                        app.assistant.pane.open.insert(i);
                    }
                }
                None => {}
            }
        }
        if app.assistant.busy() && app.assistant.question().is_none() {
            ui.add_space(10.0);
            let (r, _) = ui.allocate_exact_size(vec2(wide - 4.0, 14.0), Sense::hover());
            dots(ui, r);
        }
        ui.add_space(8.0);
        if down {
            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
        }
    });
    app.assistant.pane.heights = heights;
    if let Some(va) = clicked {
        actions.push(Action::GotoAddress(va));
    }
}

/// Three dots that breathe while it thinks.
fn dots(ui: &Ui, r: Rect) {
    let time = ui.input(|i| i.time) as f32;
    for i in 0..3 {
        let a = if anim::reduced() { 0.6 } else { 0.3 + 0.7 * ((time * 5.0 - i as f32 * 0.9).sin() * 0.5 + 0.5) };
        ui.painter().circle_filled(r.left_center() + vec2(6.0 + i as f32 * 10.0, 0.0), 2.6, fade(HERE(), a));
    }
    if !anim::reduced() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// Two calls in a row belong together.
fn gap(before: &Item, item: &Item) -> f32 {
    match (before, item) {
        (Item::Did { .. } | Item::Thought(_), Item::Did { .. } | Item::Thought(_)) => 2.0,
        (_, Item::User { .. }) => 18.0,
        _ => 10.0,
    }
}

/// What the height of an item hangs on.
fn key(item: &Item, open: bool, wide: f32, last: bool) -> u64 {
    let what = match item {
        Item::User { text, about } => (0, text.len(), about.len(), 0),
        Item::Said(t) => (1, t.len(), 0, 0),
        Item::Thought(t) => (2, t.len(), 0, 0),
        Item::Did { title, why, lines, fate, answer } => (3 + *fate as usize, title.len() + why.len(), lines.len(), answer.len()),
        Item::Note { text, .. } => (20, text.len(), 0, 0),
    };
    hash((what, open, wide.to_bits(), last, theme::version()))
}

enum Hit {
    Address(u64),
    Fold,
}

fn one(ui: &mut Ui, i: usize, item: &Item, open: bool, live: bool) -> Option<Hit> {
    let id = Id::unique(("assistant-text", i));
    match item {
        Item::User { text, about } => {
            let under = ui.painter().add(Shape::Noop);
            let r = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(12, 9)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(RichText::new(text).font(theme::ui(13.0)).color(TEXT())).wrap().selectable(true));
                if !about.is_empty() {
                    ui.add_space(3.0);
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                    text_at(ui, r.left_center(), &format!("With {about}"), theme::ui(11.0), FAINT(), r.width());
                }
            });
            ui.painter().set(under, Shape::rect_filled(r.response.rect, 10.0, mix(HOVER(), fade(HERE(), 0.14), 0.5)));
            None
        }
        Item::Said(t) => text::show(ui, id, t, mix(DIM(), TEXT(), 0.85)).map(Hit::Address),
        Item::Thought(t) => {
            let hit = fold(ui, ph::BRAIN, FAINT(), if live { "Thinking" } else { "Thought about it" }, "", open);
            if open {
                ui.indent(id, |ui| ui.add(Label::new(RichText::new(t.trim()).font(theme::aside(12.0)).color(DIM())).wrap().selectable(true)));
            }
            hit
        }
        Item::Did { title, why, lines, fate, answer } => {
            let (sign, color) = match fate {
                Fate::Waits => (ph::HOURGLASS, FAINT()),
                Fate::Asks => (ph::QUESTION, HERE()),
                Fate::Runs => (ph::CIRCLE_NOTCH, HERE()),
                Fate::Done => (ph::CHECK, DIM()),
                Fate::Failed => (ph::WARNING_CIRCLE, WARN()),
                Fate::Refused => (ph::PROHIBIT, ERROR()),
                Fate::Stopped => (ph::STOP_CIRCLE, FAINT()),
            };
            let state = match fate {
                Fate::Asks => "asks",
                Fate::Refused => "not allowed",
                Fate::Stopped => "stopped",
                _ => "",
            };
            let hit = fold(ui, sign, color, title, state, open);
            if !open {
                return hit;
            }
            let mut address = None;
            ui.indent(id, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if !why.is_empty() {
                    ui.add(Label::new(RichText::new(why).font(theme::aside(12.0)).color(DIM())).wrap());
                    ui.add_space(4.0);
                }
                lines.iter().for_each(|l| bubble::line(ui, l));
                if !answer.is_empty() {
                    ui.add_space(4.0);
                    // The assistant has all of it. For a look the beginning is enough.
                    let mut end = answer.len().min(4000);
                    while !answer.is_char_boundary(end) {
                        end -= 1;
                    }
                    let cut = if end < answer.len() { format!("{}\n…", &answer[..end]) } else { answer.clone() };
                    address = text::code(ui, id.with("answer"), cut.trim_end(), 12.0);
                }
                ui.add_space(4.0);
            });
            address.map(Hit::Address).or(hit)
        }
        Item::Note { text, error } => {
            let c = if *error { ERROR() } else { FAINT() };
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(if *error { ph::WARNING_CIRCLE } else { ph::INFO }).font(icon(14.0)).color(c));
                ui.add(Label::new(RichText::new(text).font(theme::ui(12.0)).color(if *error { mix(TEXT(), ERROR(), 0.5) } else { DIM() })).wrap().selectable(true));
            });
            None
        }
    }
}

/// A line that has more to show.
fn fold(ui: &mut Ui, sign: &str, color: egui::Color32, title: &str, state: &str, open: bool) -> Option<Hit> {
    let (r, resp) = row(ui, 24.0, false);
    ui.painter().text(r.left_center() + vec2(12.0, 0.0), Align2::CENTER_CENTER, sign, icon(13.0), color);
    let mut right = r.right() - 20.0;
    let caret = if open { ph::CARET_DOWN } else { ph::CARET_RIGHT };
    ui.painter().text(pos2(r.right() - 10.0, r.center().y), Align2::CENTER_CENTER, caret, icon(10.0), if resp.hovered() { DIM() } else { fade(FAINT(), 0.6) });
    if !state.is_empty() {
        right = text_right(ui, pos2(right, r.center().y), state, theme::ui(11.0), color) - 6.0;
    }
    text_at(ui, r.left_center() + vec2(24.0, 0.0), title, theme::ui(12.5), if resp.hovered() { TEXT() } else { DIM() }, right - r.left() - 26.0);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, title));
    resp.clicked().then_some(Hit::Fold)
}
