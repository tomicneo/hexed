//! Titlebar, icon rail, status bar, toasts and the welcome screen.
use super::{
    anim,
    commands::{Cmd, keys_for},
    doc::{Action, Doc, Pane},
    moments::{self, Moment},
    panels::{Panel, types},
    panes::View,
    settings::Settings,
    stage::{self, Place},
    theme::*,
    themes::{Here, Mark},
    trail,
    widgets::*,
};
use eframe::egui::{
    self, Align2, Area, Color32, Context, CursorIcon, Id, Order, PointerButton, Popup, Rect, ResizeDirection, Response, Role, Sense, Stroke, StrokeKind, Ui, ViewportCommand,
    WidgetInfo, pos2, vec2,
};

pub const TITLEBAR: f32 = 42.0;
pub const RAIL: f32 = 50.0;
pub const STATUS: f32 = 28.0;

/// We draw the window frame ourselves on Windows; elsewhere the system does.
pub const CUSTOM_FRAME: bool = cfg!(windows);

/// A click target painted by the caller, with a name for assistive tech and tests.
pub(super) fn hit(ui: &Ui, rect: Rect, id: Id, name: &str) -> (Response, f32) {
    let r = ui.interact(rect, id, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    focus_ring(ui, rect, 7.0, &r);
    let t = anim::hover(ui.ctx(), r.id, r.hovered());
    (r, t)
}

pub fn titlebar(ui: &mut Ui, rect: Rect, docs: &[Doc], active: usize, compare: Option<u64>, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    // Not a stop of the Tab key, which could do nothing here.
    let bg = ui.interact(rect, Id::unique("titlebar"), Sense::CLICK | Sense::DRAG);
    if CUSTOM_FRAME {
        if bg.drag_started_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
        }
    }
    let p = ui.painter_at(rect);
    p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE()));
    let mark = Rect::from_center_size(pos2(rect.left() + RAIL / 2.0, rect.center().y), vec2(18.0, 18.0));
    world().logo(ui.painter(), mark, 1.0);

    let mut right = rect.right();
    if CUSTOM_FRAME {
        right = window_buttons(ui, rect);
    }
    // Only its glyph where the files would find no room beside it.
    let whole = right - rect.left() > 400.0;
    let pill = Rect::from_min_max(pos2(right - if whole { 196.0 } else { 46.0 }, rect.top() + 8.0), pos2(right - 12.0, rect.bottom() - 8.0));
    let (r, t) = hit(ui, pill, Id::unique("palette-pill"), "Find anything");
    p.rect(pill, 8.0, fade(HOVER(), t), Stroke::new(1.0, mix(LINE(), LINE_STRONG(), t)), StrokeKind::Inside);
    p.text(pos2(pill.left() + 10.0, pill.center().y), Align2::LEFT_CENTER, ph::MAGNIFYING_GLASS, icon(13.0), mix(FAINT(), DIM(), t));
    if whole {
        p.text(pos2(pill.left() + 30.0, pill.center().y), Align2::LEFT_CENTER, "Find anything", super::theme::ui(12.0), mix(FAINT(), DIM(), t));
        p.text(pos2(pill.right() - 10.0, pill.center().y), Align2::RIGHT_CENTER, keys_for(Cmd::Palette), super::theme::ui(11.0), FAINT());
    }
    if r.clicked() {
        actions.push(Action::Run(Cmd::Palette));
    }

    tabs(ui, Rect::from_min_max(pos2(rect.left() + RAIL, rect.top()), pos2(pill.left() - 12.0, rect.bottom())), docs, active, compare, actions);
}

fn tabs(ui: &mut Ui, rect: Rect, docs: &[Doc], active: usize, compare: Option<u64>, actions: &mut Vec<Action>) {
    let p = ui.painter_at(rect);
    let room = (rect.width() - 40.0).max(0.0);
    let widths: Vec<f32> = docs.iter().map(|d| galley(ui, &d.name, medium(12.5), TEXT(), 190.0).size().x + 48.0).collect();
    let scale = (room / widths.iter().sum::<f32>().max(1.0)).min(1.0);
    let saved = moments::shown(ui.ctx(), Moment::Save);
    let mut x = rect.left();
    for (i, d) in docs.iter().enumerate() {
        let w = (widths[i] * scale).floor();
        let tab = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
        let id = Id::unique(("tab", d.id));
        let (r, t) = hit(ui, tab, id, &format!("Tab {}", d.name));
        let on = anim::toggle(ui.ctx(), id.with("on"), i == active, 0.15);
        let color = mix(mix(FAINT(), DIM(), t), TEXT(), on);
        let mut tx = tab.left() + 14.0;
        if compare == Some(d.id) {
            p.text(pos2(tx, tab.center().y), Align2::LEFT_CENTER, ph::GIT_DIFF, icon(13.0), HERE());
            tx += 18.0;
        }
        text_at(ui, pos2(tx, tab.center().y), &d.name, medium(12.5), color, tab.right() - 30.0 - tx);

        // The close button takes the place of the unsaved dot on hover.
        let close = Rect::from_center_size(pos2(tab.right() - 16.0, tab.center().y), vec2(18.0, 18.0));
        let (c, ct) = hit(ui, close, id.with("close"), &format!("Close {}", d.name));
        let over = r.hovered() || c.hovered();
        if d.buffer.dirty() && !over {
            world().mark(&p, close.center(), Mark::Unsaved);
        } else if i == active && !over && saved > 0.0 {
            world().mark(&p, close.center(), Mark::Saved(saved));
        } else if over || i == active {
            p.rect_filled(close, 5.0, fade(LINE_STRONG(), ct));
            p.text(close.center(), Align2::CENTER_CENTER, ph::X, icon(11.0), mix(FAINT(), TEXT(), ct));
        }
        if c.clicked() || r.middle_clicked() {
            actions.push(Action::CloseTab(i));
        } else if r.clicked() {
            actions.push(Action::Activate(i));
        }
        if ui.interact(tab, id, Sense::click_and_drag()).drag_started_by(PointerButton::Primary) {
            actions.push(Action::PullOut(i));
        }
        if i != active {
            let path = d.buffer.path.clone();
            Popup::context_menu(&r).show(|ui| {
                if menu_item(ui, ph::GIT_DIFF, "Compare with current file", "") {
                    actions.push(Action::CompareWith(i));
                }
                tab_menu(ui, i, path, actions);
            });
        } else {
            let path = d.buffer.path.clone();
            Popup::context_menu(&r).show(|ui| tab_menu(ui, i, path, actions));
        }
        x += w;
    }
    if !docs.is_empty() {
        let left: f32 = widths[..active].iter().map(|w| (w * scale).floor()).sum();
        let gx = anim::glide(ui.ctx(), Id::unique("tab-x"), left, 22.0);
        let gw = anim::glide(ui.ctx(), Id::unique("tab-w"), (widths[active] * scale).floor(), 22.0);
        let tab = Rect::from_min_size(pos2(rect.left() + gx, rect.top()), vec2(gw, rect.height()));
        world().here(&p, Here::Tab, tab, 1.0);
        stage::place(ui, Place::Tab, Rect::from_center_size(pos2(tab.right() - 16.0, tab.center().y), vec2(18.0, 18.0)));
        let add = Rect::from_center_size(pos2(x + 18.0, rect.center().y), vec2(26.0, 26.0));
        let (r, t) = hit(ui, add, Id::unique("tab-add"), "Open file");
        p.rect_filled(add, 7.0, fade(HOVER(), t));
        p.text(add.center(), Align2::CENTER_CENTER, ph::PLUS, icon(14.0), mix(FAINT(), TEXT(), t));
        if r.on_hover_text(format!("Open file  {}", keys_for(Cmd::Open))).clicked() {
            actions.push(Action::Run(Cmd::Open));
        }
    }
}

fn tab_menu(ui: &mut Ui, i: usize, path: Option<std::path::PathBuf>, actions: &mut Vec<Action>) {
    if let Some(path) = path
        && menu_item(ui, ph::COPY, "Copy path", "")
    {
        actions.push(Action::CopyText(path.display().to_string(), "Path copied"));
    }
    if menu_item(ui, ph::X, "Close file", &keys_for(Cmd::Close)) {
        actions.push(Action::CloseTab(i));
    }
}

/// Minimise, maximise, close. Returns the left edge.
fn window_buttons(ui: &mut Ui, bar: Rect) -> f32 {
    let ctx = ui.ctx().clone();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let w = 46.0;
    let items = [
        (ph::X, "Close window", ViewportCommand::Close),
        (if maximized { ph::CORNERS_IN } else { ph::SQUARE }, if maximized { "Restore window" } else { "Maximise window" }, ViewportCommand::Maximized(!maximized)),
        (ph::MINUS, "Minimise window", ViewportCommand::Minimized(true)),
    ];
    for (i, (glyph, name, cmd)) in items.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(bar.right() - w * (i + 1) as f32, bar.top()), vec2(w, bar.height() - 1.0));
        let (resp, t) = hit(ui, r, Id::unique(("window", i)), name);
        let hover = if i == 0 { CLOSE() } else { LINE() };
        ui.painter().rect_filled(r, 0.0, fade(hover, t));
        ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon(13.0), mix(DIM(), TEXT(), t));
        if resp.clicked() {
            ctx.send_viewport_cmd(cmd);
        }
    }
    bar.right() - w * 3.0
}

/// Invisible grips around a frameless window.
pub fn resize_edges(ctx: &Context) {
    use ResizeDirection::*;
    if !CUSTOM_FRAME || ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(p) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let r = ctx.content_rect();
    let near = |d: f32| (0.0..5.0).contains(&d);
    let (l, t, rt, b) = (near(p.x - r.left()), near(p.y - r.top()), near(r.right() - p.x), near(r.bottom() - p.y));
    let dir = match (l, t, rt, b) {
        (true, true, ..) => NorthWest,
        (_, true, true, _) => NorthEast,
        (true, _, _, true) => SouthWest,
        (_, _, true, true) => SouthEast,
        (true, ..) => West,
        (_, true, ..) => North,
        (_, _, true, _) => East,
        (.., true) => South,
        _ => return,
    };
    ctx.set_cursor_icon(match dir {
        North | South => CursorIcon::ResizeVertical,
        East | West => CursorIcon::ResizeHorizontal,
        NorthWest | SouthEast => CursorIcon::ResizeNwSe,
        NorthEast | SouthWest => CursorIcon::ResizeNeSw,
    });
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

/// `open` says which views can be seen, wherever they are.
pub fn rail(ui: &mut Ui, rect: Rect, open: impl Fn(View) -> bool, has_doc: bool, actions: &mut Vec<Action>) {
    let p = ui.painter_at(rect);
    p.vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, LINE()));
    // Classes is no panel of the side, so a part of a place is left free above it.
    const APART: f32 = 0.3;
    // They move together before those at the top meet the three at the bottom.
    let high = ((rect.height() - 16.0) / (Panel::ALL.len() as f32 + APART + 4.0)).clamp(14.0, 42.0);
    // Their commands bring them up, whatever else that takes. Here a second click puts them away.
    let press = |view: View, cmd: Cmd| if open(view) { Action::Toggle(view) } else { Action::Run(cmd) };
    // A pane that slid out over the others leaves as soon as the button goes down here, so the click must not bring it back.
    let left = |r: &Response, view: View| {
        let was = r.id.with("was");
        if r.is_pointer_button_down_on() && r.ctx.input(|i| i.pointer.any_pressed()) {
            r.ctx.data_mut(|d| d.insert_temp(was, open(view)));
        }
        r.ctx.data(|d| d.get_temp(was)).unwrap_or(false) && !open(view)
    };
    let cell = |i: f32| Rect::from_min_size(rect.min + vec2(0.0, 8.0 + i * high), vec2(rect.width(), high));
    if has_doc {
        // One marker, which stays with its panel when a second one opens.
        let last = ui.data(|d| d.get_temp::<Panel>(Id::unique("rail-last")));
        let now = last.filter(|p| open((*p).into())).or_else(|| Panel::ALL.into_iter().find(|p| open((*p).into())));
        let shown = anim::toggle(ui.ctx(), Id::unique("rail-on"), now.is_some(), 0.18);
        let at = now.or(last).unwrap_or(Panel::Structure);
        ui.data_mut(|d| d.insert_temp(Id::unique("rail-last"), at));
        let y = anim::glide(ui.ctx(), Id::unique("rail-y"), cell(at as u8 as f32).top(), 24.0);
        world().here(&p, Here::Rail, Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), high)), shown);
        for (i, panel) in Panel::ALL.into_iter().enumerate() {
            let (r, t) = hit(ui, cell(i as f32), Id::unique(("rail", i)), panel.label());
            let on = anim::toggle(ui.ctx(), r.id.with("on"), open(panel.into()), 0.15);
            p.text(cell(i as f32).center(), Align2::CENTER_CENTER, panel.icon(), icon(high.min(19.0)), mix(mix(FAINT(), DIM(), t), TEXT(), on));
            let left = left(&r, panel.into());
            if r.on_hover_text(format!("{}  {}", panel.about(), keys_for(Cmd::Show(panel)))).clicked() && !left {
                actions.push(Action::Run(Cmd::Show(panel)));
            }
        }
        // It lights up without the marker, since it can be open beside a panel.
        let at = cell(Panel::ALL.len() as f32 + APART);
        let (r, t) = hit(ui, at, Id::unique("rail-classes"), "Classes");
        let on = anim::toggle(ui.ctx(), r.id.with("on"), open(View::Classes), 0.15);
        p.text(at.center(), Align2::CENTER_CENTER, ph::CUBE, icon(high.min(19.0)), mix(mix(FAINT(), DIM(), t), TEXT(), on));
        let left = left(&r, View::Classes);
        if r.on_hover_text(format!("Classes  {}", keys_for(Cmd::Classes))).clicked() && !left {
            actions.push(press(View::Classes, Cmd::Classes));
        }
    }
    let foot = |i: f32| Rect::from_min_size(pos2(rect.left(), rect.bottom() - 8.0 - high * (i + 1.0)), vec2(rect.width(), high));
    for (i, (glyph, cmd, name)) in [(ph::SLIDERS_HORIZONTAL, Cmd::Preferences, "Preferences"), (ph::KEYBOARD, Cmd::Shortcuts, "Keyboard shortcuts"), (ph::SPARKLE, Cmd::Assistant, "Assistant")].into_iter().enumerate() {
        let (r, t) = hit(ui, foot(i as f32), Id::unique(("rail-foot", i)), name);
        let on = cmd == Cmd::Assistant && has_doc && open(View::Assistant);
        let on = anim::toggle(ui.ctx(), r.id.with("on"), on, 0.15);
        p.text(foot(i as f32).center(), Align2::CENTER_CENTER, glyph, icon(high.min(18.0)), mix(FAINT(), TEXT(), t.max(on)));
        let left = cmd == Cmd::Assistant && left(&r, View::Assistant);
        if r.on_hover_text(format!("{name}  {}", keys_for(cmd))).clicked() && !left {
            actions.push(if cmd == Cmd::Assistant && has_doc { press(View::Assistant, cmd) } else { Action::Run(cmd) });
        }
    }
}

/// `past`: what the bytes are when an earlier moment is shown.
pub fn status(ui: &mut Ui, rect: Rect, doc: &mut Doc, settings: &mut Settings, past: Option<&str>, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    ui.painter().hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, LINE()));
    let y = rect.center().y;
    let len = doc.len();
    let at = doc.view.cursor;
    let small = super::theme::ui(11.5);

    let live = doc.live.is_some();
    // The right side is the same everywhere, laid out from the edge inwards.
    let mut x = rect.right() - 14.0;
    let mut toggle = |ui: &Ui, key: &str, text: &str, tip: String, cmd: Option<Cmd>, strong: bool, actions: &mut Vec<Action>| {
        let g = ui.painter().layout_no_wrap(text.into(), small.clone(), DIM());
        let r = Rect::from_min_size(pos2(x - g.size().x - 6.0, rect.top() + 3.0), vec2(g.size().x + 12.0, rect.height() - 5.0));
        let mut color = if strong { HERE() } else { FAINT() };
        if let Some(cmd) = cmd {
            let (resp, t) = hit(ui, r, Id::unique(("status-right", key)), &tip);
            ui.painter().rect_filled(r, 5.0, fade(HOVER(), t));
            color = if strong { HERE() } else { mix(DIM(), TEXT(), t) };
            if resp.on_hover_text(format!("{tip}  {}", keys_for(cmd))).clicked() {
                actions.push(Action::Run(cmd));
            }
        }
        ui.painter().galley_with_override_text_color(pos2(r.left() + 6.0, y - g.size().y / 2.0), g, color);
        x = r.left() - 8.0;
    };
    let v = &doc.view;
    let (mode, tip) = if v.insert { ("Insert", "Switch to overwrite mode") } else { ("Overwrite", "Switch to insert mode") };
    toggle(ui, "size", &size(len), String::new(), None, false, actions);
    toggle(ui, "endian", if doc.little_endian { "LE" } else { "BE" }, "Toggle endianness".into(), Some(Cmd::ToggleEndian), false, actions);
    if !live {
        toggle(ui, "gutter", if settings.show_va { "Address" } else { "Offset" }, "Toggle offsets or virtual addresses".into(), Some(Cmd::ToggleGutter), false, actions);
    }
    toggle(ui, "mode", mode, tip.into(), Some(Cmd::ToggleInsert), v.insert, actions);
    if v.pane == Pane::Text {
        toggle(ui, "pane", "Typing text", String::new(), None, false, actions);
    }
    let mut right_end = x;

    if let Some((label, p)) = doc.activity() {
        let g = ui.painter().layout_no_wrap(label.into(), small.clone(), DIM());
        right_end -= g.size().x + 12.0;
        ui.painter().galley(pos2(right_end, y - g.size().y / 2.0), g, DIM());
        progress(ui, Rect::from_min_size(rect.min, vec2(rect.width(), 2.0)), p);
    }

    // How much is selected matters more than the name of the place, which is cut to what is left.
    let picked = doc.view.selection(len).map(|s| s.end - s.start).map(|n| {
        // Below ten both ways to write it are the same.
        let hex = if n < 10 { String::new() } else { format!(" (0x{n:X})") };
        ui.painter().layout_no_wrap(format!("{} selected{hex}", plural(n, "byte", "bytes")), small.clone(), TEXT())
    });
    let mut x = rect.left() + 16.0;
    let limit = right_end - 14.0 - picked.as_ref().map_or(0.0, |g| g.size().x + 18.0);
    let mut item = |ui: &Ui, key: &str, text: String, font: egui::FontId, color, tip: &str, copy: Option<String>, actions: &mut Vec<Action>| {
        let g = galley(ui, &text, font, color, (limit - x).min(MOST));
        // Part of an address says nothing, nor do a few letters of a name.
        if g.elided && (copy.is_some() || limit - x < 60.0) {
            return;
        }
        let r = Rect::from_min_size(pos2(x - 6.0, rect.top() + 3.0), vec2(g.size().x + 12.0, rect.height() - 5.0));
        if let Some(c) = copy {
            let (resp, t) = hit(ui, r, Id::unique(("status", key)), tip);
            ui.painter().rect_filled(r, 5.0, fade(HOVER(), t));
            if resp.on_hover_text(tip).clicked() {
                actions.push(Action::CopyText(c, if key == "offset" { "Offset copied" } else { "Address copied" }));
            }
        }
        x += g.size().x + 18.0;
        ui.painter().galley(pos2(r.left() + 6.0, y - g.size().y / 2.0), g, color);
    };
    if !live {
        item(ui, "offset", format!("{at:X}"), mono(12.0), LINK(), "Copy offset", Some(format!("{at:X}")), actions);
    }
    if let Some(img) = doc.image.clone() {
        if let Some(va) = img.offset_to_va(at) {
            item(ui, "va", format!("{va:X}"), mono(12.0), if live { LINK() } else { DIM() }, "Copy virtual address", Some(format!("{va:X}")), actions);
            if let Some(n) = img.locate(va) {
                item(ui, "name", n, small.clone(), DIM(), "", None, actions);
            }
        }
        if let Some(s) = img.section_at(at).filter(|s| s.name != "headers") {
            item(ui, "section", s.name.clone(), small.clone(), FAINT(), "", None, actions);
        }
    }
    if let Some(b) = trail::base(doc) {
        item(ui, "base", b, small.clone(), FAINT(), "", None, actions);
    }
    if let Some(g) = picked {
        let at = pos2(x, y - g.size().y / 2.0);
        x += g.size().x + 18.0;
        ui.painter().galley(at, g, TEXT());
    }
    let left_end = x;

    let room = right_end - left_end - 30.0;
    if let Some(past) = past {
        let g = galley(ui, past, small.clone(), WARN(), room);
        let at = pos2(right_end - g.size().x - 12.0, y - g.size().y / 2.0);
        ui.allocate_rect(Rect::from_min_size(at, g.size()), Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, past));
        ui.painter().galley(at, g, WARN());
        return;
    }
    // The strongest thing the heuristics have to say about the cursor.
    let best = doc.insights.first().filter(|i| i.confidence >= 0.6 && i.id != "code.function");
    let shown = anim::toggle(&ctx, Id::unique("insight-pill"), best.is_some() && room > 140.0, 0.18);
    if let Some(i) = best.filter(|_| shown > 0.0) {
        let g = galley(ui, &i.title, small.clone(), TEXT(), room - 40.0);
        let r = Rect::from_min_size(pos2(right_end - g.size().x - 42.0, rect.top() + 4.0), vec2(g.size().x + 34.0, rect.height() - 7.0));
        let (resp, t) = hit(ui, r, Id::unique("insight"), "Show what this may be");
        ui.painter().rect(r, 6.0, fade(HOVER(), t * shown), Stroke::new(1.0, fade(mix(LINE_STRONG(), A0(), t), shown)), StrokeKind::Inside);
        ui.painter().text(pos2(r.left() + 9.0, y), Align2::LEFT_CENTER, ph::LIGHTBULB, icon(12.0), fade(LINK(), shown));
        ui.painter().galley_with_override_text_color(pos2(r.left() + 26.0, y - g.size().y / 2.0), g, fade(mix(DIM(), TEXT(), t), shown));
        if resp.on_hover_text(&i.detail).clicked() {
            types::open(&ctx, types::View::Cursor);
            actions.push(Action::Reveal(View::Types));
        }
    }
}

/// So wide is each thing that the bar at the bottom says about the place, so that none pushes the others away.
const MOST: f32 = 250.0;

/// Something a message has to offer.
#[derive(Clone)]
pub struct Offer {
    pub label: &'static str,
    pub actions: Vec<Action>,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: f64,
    pub id: u64,
    pub offer: Option<Offer>,
    /// The offer was clicked. `App::poll` carries it out.
    pub taken: bool,
}

impl Toast {
    fn life(&self) -> f64 {
        // Long messages stay up long enough to read.
        (if self.offer.is_some() { 6.0 } else if self.error { 3.5 } else { 1.8 }) + self.text.len() as f64 * 0.03
    }
}

pub fn toasts(ctx: &Context, list: &mut Vec<Toast>, bottom: f32, center: f32) {
    let (now, here) = ctx.input(|i| (i.time, i.focused));
    if !here {
        // An offer waits for whoever is in the program right now.
        list.iter_mut().filter(|t| t.offer.is_some()).for_each(|t| t.at = now);
    }
    list.retain(|t| now - t.at < t.life() + 0.25);
    let mut y = bottom - 14.0;
    for t in list.iter_mut().rev() {
        let alive = now - t.at < t.life();
        let id = Id::unique(("toast", t.id));
        let a = anim::toggle(ctx, id, alive, if alive { 0.22 } else { 0.2 });
        let slot = anim::glide(ctx, id.with("y"), y, 18.0);
        let mut h = 0.0;
        Area::new(id.with("area")).order(Order::Tooltip).interactable(alive && t.offer.is_some()).fixed_pos(pos2(center, slot + (1.0 - a) * 12.0)).pivot(Align2::CENTER_BOTTOM).fade_in(false).show(ctx, |ui| {
            ui.set_opacity(a);
            let (frame, sign, text) = world().note(t.error);
            frame.inner_margin(egui::Margin::symmetric(14, 9)).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.horizontal(|ui| {
                    let glyph = if t.error { ph::WARNING_CIRCLE } else { ph::CHECK_CIRCLE };
                    ui.label(egui::RichText::new(glyph).font(icon(15.0)).color(sign));
                    ui.label(egui::RichText::new(&t.text).font(super::theme::ui(12.5)).color(text));
                    if let Some(o) = &t.offer {
                        ui.add_space(4.0);
                        t.taken |= answer(ui, o.label, text).clicked() && alive;
                    }
                });
            });
            h = ui.min_rect().height();
        });
        y -= (h + 8.0) * a;
        if here || t.offer.is_none() {
            ctx.request_repaint_after_secs(if alive { (t.life() - (now - t.at)).max(0.01) as f32 } else { 0.0 });
        }
    }
}

/// The button of a message. A message has a background of its own, so its button has the colour of its text.
fn answer(ui: &mut Ui, label: &str, ink: Color32) -> Response {
    let g = ui.painter().layout_no_wrap(label.into(), medium(11.5), ink);
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(18.0, 8.0), Sense::click());
    let h = anim::hover(ui.ctx(), resp.id, resp.hovered());
    let radius = super::theme::corners().radius(6.0, rect.size());
    ui.painter().rect(rect, radius, fade(ink, 0.05 + 0.1 * h), Stroke::new(1.0, fade(ink, 0.45 + 0.4 * h)), egui::StrokeKind::Inside);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, ink);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), radius, Stroke::new(1.0, ink), egui::StrokeKind::Outside);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    resp
}

/// What there is to do with a file, for who has not opened one yet.
const ABILITIES: [(&str, &str, &str); 4] = [
    (ph::TREE_STRUCTURE, "Read", "Structures, strings and offsets, each a click away"),
    (ph::PENCIL_SIMPLE, "Change", "Bytes or instructions, with undo and compare"),
    (ph::PLAY, "Debug", "Run it with source, registers and memory in view"),
    (ph::CUBE, "Shape", "Give memory a form with classes and types"),
];

/// The ways in, on the background of the theme.
pub fn welcome(ui: &mut Ui, rect: Rect, settings: &Settings, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let a = {
        let seen = ctx.data(|d| d.get_temp::<bool>(Id::unique("welcome-seen"))).is_some();
        ctx.data_mut(|d| d.insert_temp(Id::unique("welcome-seen"), true));
        anim::toggle(&ctx, Id::unique("welcome-in"), seen, 0.5)
    };
    if a < 1.0 {
        ctx.request_repaint();
    }
    let recent: Vec<_> = settings.recent.iter().take(6).collect();
    let h = 190.0 + if recent.is_empty() { 34.0 + ABILITIES.len() as f32 * 26.0 } else { 34.0 + recent.len() as f32 * 34.0 };
    let top = (rect.center().y - h / 2.0).max(rect.top() + 20.0) + (1.0 - a) * 14.0;
    let c = rect.center().x;
    let mark = Rect::from_center_size(pos2(c, top + 24.0), vec2(48.0, 48.0));
    world().logo(ui.painter(), mark, a);
    stage::place(ui, Place::Mark, mark);
    world().word(ui.painter(), pos2(c, top + 82.0), a);

    let col = Rect::from_center_size(pos2(c, top + 150.0 + rect.height() / 2.0), vec2(420.0_f32.min(rect.width() - 40.0), rect.height()));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(col.left(), top + 116.0), pos2(col.right(), rect.bottom()))).layout(egui::Layout::top_down(egui::Align::Center)));
    ui.set_opacity(a);
    let ways = [("Open file", Tone::Primary, Cmd::Open), ("Open a running program", Tone::Quiet, Cmd::DebugAttach)];
    // To be in the middle together, the width of both has to be known: that of the text and what `button` puts around it.
    let wide = ways.iter().map(|w| galley(&ui, w.0, medium(12.5), TEXT(), f32::INFINITY).size().x + 26.0).sum::<f32>() + ui.spacing().item_spacing.x;
    ui.allocate_ui_with_layout(vec2(wide, 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        for (label, tone, cmd) in ways {
            if button(ui, label, tone).clicked() {
                actions.push(Action::Run(cmd));
            }
        }
    });
    ui.add_space(6.0);
    ui.label(egui::RichText::new("or drop a file anywhere in this window").font(super::theme::ui(12.0)).color(FAINT()));
    ui.add_space(22.0);
    if recent.is_empty() {
        for (glyph, name, what) in ABILITIES {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let at = r.left_center() + vec2((r.width() - 372.0).max(0.0) / 2.0, 0.0);
            ui.painter().text(at, Align2::LEFT_CENTER, glyph, icon(15.0), mix(FAINT(), LINK(), 0.5));
            text_at(&ui, at + vec2(28.0, 0.0), name, medium(12.5), mix(DIM(), TEXT(), 0.5), 60.0);
            text_at(&ui, at + vec2(88.0, 0.0), what, super::theme::ui(12.0), DIM(), r.right() - at.x - 88.0);
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {what}")));
        }
    } else {
        for p in recent {
            let (r, resp) = row(&mut ui, 32.0, false);
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
            let x = text_at(&ui, r.left_center() + vec2(12.0, 0.0), &name, medium(13.0), if resp.hovered() { TEXT() } else { mix(DIM(), TEXT(), 0.5) }, r.width() * 0.55);
            let g = galley(&ui, &dir, super::theme::ui(11.5), FAINT(), r.right() - x - 28.0);
            ui.painter().galley(pos2(r.right() - 12.0 - g.size().x, r.center().y - g.size().y / 2.0), g, FAINT());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Open {name}")));
            if resp.on_hover_text(p.display().to_string()).clicked() {
                actions.push(Action::Open(p.clone()));
            }
        }
    }
}

pub fn drop_overlay(ctx: &Context) {
    let over = ctx.input(|i| !i.raw.hovered_files.is_empty());
    let t = anim::toggle(ctx, Id::unique("drop"), over, 0.15);
    if t <= 0.0 {
        return;
    }
    let p = ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::unique("drop-layer")));
    let r = ctx.content_rect();
    p.rect_filled(r, 0.0, fade(SCRIM(), t));
    let inner = r.shrink(18.0 + (1.0 - t) * 10.0);
    accent_outline(&p, inner, 16.0, t, fade(RAISED(), 0.98 * t));
    p.text(inner.center() - vec2(0.0, 22.0), Align2::CENTER_CENTER, ph::DOWNLOAD_SIMPLE, icon(36.0), fade(HERE(), t));
    p.text(inner.center() + vec2(0.0, 20.0), Align2::CENTER_CENTER, "Drop to open", medium(16.0), fade(TEXT(), t));
}

/// The window icon: the black hole of Horizon, whatever theme is running.
pub fn window_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-128.png")).unwrap_or_default()
}
