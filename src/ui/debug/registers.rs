//! Registers of the selected thread. Every one keeps its place; only values change.
use super::{
    State, Target, kept,
    names::{self, Eyes, Hint, Kind},
    panel::*,
};
use crate::{
    core::ask::{Scope, Value},
    dbg::{Command, Group, Register, View},
    re::flow::Want,
    ui::{
        anim, classes,
        doc::Action,
        look::{Look, Phase},
        panes,
        theme::{self, *},
        themes::Under,
        widgets::*,
    },
};
use eframe::egui::{Align2, Color32, Id, Key, Rect, Role, ScrollArea, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};

const ROW: f32 = 18.0;
const SIZE: f32 = 11.5;
const NAME: f32 = 30.0;

pub(super) fn hint_color(h: &Hint) -> Color32 {
    match h.kind {
        Kind::Name => mix(DIM(), TEXT(), 0.35),
        Kind::Text => mix(DIM(), TEXT(), 0.65),
        Kind::Pointee => DIM(),
        Kind::Number => FAINT(),
    }
}

/// Addresses have twelve digits at most. Only values that are none take up all sixteen, and
/// those have no description that would want the room.
pub(super) fn digits(value: u64, size: u8) -> usize {
    if size == 8 && value >> 48 == 0 { 12 } else { size.max(1) as usize * 2 }
}

fn flag(name: &str) -> (String, &'static str) {
    let c = name.chars().next().unwrap_or('?').to_ascii_uppercase();
    let long = match c {
        'C' => "Carry",
        'P' => "Parity",
        'A' => "Adjust",
        'Z' => "Zero",
        'S' => "Sign",
        'T' => "Trap",
        'I' => "Interrupt",
        'D' => "Direction",
        'O' => "Overflow",
        _ => "",
    };
    (c.to_string(), long)
}

/// A register as the chosen call had it, and whether that is certain. Its callees may have changed it.
fn had(eyes: &Eyes, r: &Register) -> (Register, bool) {
    let Some(m) = eyes.moment.filter(|m| m.frame > 0) else { return (r.clone(), true) };
    match Scope::name(m, r.name) {
        Some(Value::Number { v, .. }) => (Register { value: v, changed: false, ..r.clone() }, true),
        _ => (Register { changed: false, ..r.clone() }, false),
    }
}

/// `dim` is how much quieter the last values are while the program runs. Kept values are not: they
/// are read again.
#[expect(clippy::too_many_arguments)]
pub(super) fn show(ui: &mut Ui, rect: Rect, eyes: &Eyes, look: &Look, s: &mut State, kept: &mut kept::State, dim: f32, on: bool, actions: &mut Vec<Action>) {
    let regs = &eyes.view.registers;
    let outer = eyes.moment.is_some_and(|m| m.frame > 0);
    let all = eyes;
    // What an outer call will find in a register is up to those it called.
    let (on, eyes) = (on && !outer, &Eyes { locked: if on && outer { "Only the innermost call has registers that can be changed" } else { eyes.locked }, ..*eyes });
    let of = |g: Group| regs.iter().filter(move |r| r.group == g);
    let is_ip = |r: &&Register| matches!(r.name, "rip" | "eip");
    let cw = ui.fonts_mut(|f| f.glyph_width(&mono(SIZE), '0'));
    let ptr = eyes.view.arch.ptr_size();
    let general: Vec<&Register> = of(Group::General).filter(|r| !is_ip(r)).collect();
    // How many fit side by side with nothing but their digits.
    let least = PAD + NAME + if ptr == 8 { 16.0 } else { 8.0 } * cw + 8.0;
    let cols = if general.len() > 10 && rect.width() >= 2.0 * least { 2 } else { 1 };
    ScrollArea::vertical().id_salt("debug-registers").auto_shrink(false).show(ui, |ui| {
        let slot = |ui: &mut Ui| ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover()).0;
        if let Some(ip) = regs.iter().find(is_ip) {
            let r = slot(ui);
            register(ui, r, ip, eyes, look, s, on, actions);
        }
        let rows = general.len().div_ceil(cols);
        for i in 0..rows {
            let r = slot(ui);
            for c in 0..cols {
                if let Some(reg) = general.get(c * rows + i) {
                    let w = (r.width() / cols as f32).floor();
                    register(ui, Rect::from_min_size(pos2(r.left() + w * c as f32, r.top()), vec2(w, ROW)), reg, eyes, look, s, on, actions);
                }
            }
        }
        let r = slot(ui);
        flags(ui, r, of(Group::Flags), eyes, on, actions);

        ui.scope(|ui| {
            if look.phase == Phase::Running {
                ui.set_opacity(ui.opacity() / dim);
            }
            kept::show(ui, all, look, s, kept, actions);
        });

        // The rest is rarely wanted, so it waits behind one row of titles.
        let r = slot(ui).translate(vec2(0.0, 3.0));
        ui.add_space(4.0);
        let mut x = r.left() + PAD - 2.0;
        let groups = [(Group::Segment, "Segment"), (Group::Float, "Float"), (Group::Vector, "Vector"), (Group::Debug, "Debug")];
        for (i, (g, label)) in groups.into_iter().enumerate() {
            if of(g).next().is_none() {
                continue;
            }
            let bit = 1u8 << i;
            let open = s.unfolded & bit != 0;
            let w = ui.painter().layout_no_wrap(label.into(), medium(11.0), TEXT()).size().x + 24.0;
            let b = Rect::from_min_size(pos2(x, r.top()), vec2(w, ROW));
            let resp = ui.interact(b, panes::id(("debug-group", i)), Sense::click());
            let c = mix(FAINT(), TEXT(), anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.has_focus()).max(open as u8 as f32 * 0.5));
            ui.painter().text(pos2(x + 2.0, r.center().y), Align2::LEFT_CENTER, if open { ph::CARET_DOWN } else { ph::CARET_RIGHT }, icon(9.0), c);
            text_at(ui, pos2(x + 14.0, r.center().y), label, medium(11.0), c, w);
            ring(ui, b, &resp);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, format!("{label} registers")));
            if resp.clicked() {
                s.unfolded ^= bit;
            }
            x += w;
        }
        // At the same end of the row at any width, whatever is folded.
        let b = Rect::from_center_size(pos2(r.right() - PAD - 6.0, r.center().y), vec2(20.0, ROW));
        if x < b.left() && !kept.stands_elsewhere(ui.ctx()) {
            let resp = ui.interact(b, panes::id("debug-keep"), Sense::click());
            ui.painter().text(b.center(), Align2::CENTER_CENTER, ph::PLUS, icon(11.0), mix(FAINT(), TEXT(), anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.has_focus())));
            ring(ui, b, &resp);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Watch a value"));
            if resp.on_hover_text("Watch a value here, such as [game.exe+12340]").clicked() {
                kept::add(ui, s, kept);
            }
        }
        for (i, (g, _)) in groups.into_iter().enumerate() {
            if s.unfolded & (1 << i) == 0 {
                continue;
            }
            let list: Vec<&Register> = of(g).collect();
            let digits = list.iter().map(|r| r.size.max(1) as usize * 2).max().unwrap_or(1);
            let cols = ((r.width() / (PAD + NAME + 8.0 + digits as f32 * cw + 10.0)) as usize).clamp(1, 4);
            for line in list.chunks(cols) {
                let r = slot(ui);
                let w = (r.width() / cols as f32).floor();
                for (c, reg) in line.iter().enumerate() {
                    register(ui, Rect::from_min_size(pos2(r.left() + w * c as f32, r.top()), vec2(w, ROW)), reg, eyes, look, s, on, actions);
                }
            }
            ui.add_space(6.0);
        }
    });
}

fn id_of(name: &str) -> Id {
    panes::id(("debug-register", name))
}
/// The one at the top.
pub(super) fn first(v: &View) -> Option<Id> {
    v.registers.iter().find(|r| matches!(r.name, "rip" | "eip")).or(v.registers.first()).map(|r| id_of(r.name))
}

/// By the number iced and the unwinder use.
fn number(name: &str) -> Option<u8> {
    const ALL: [&str; 16] = ["ax", "cx", "dx", "bx", "sp", "bp", "si", "di", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];
    ALL.iter().position(|n| *n == name || name.len() == 3 && name[1..] == **n).map(|i| i as u8)
}

#[expect(clippy::too_many_arguments)]
fn register(ui: &mut Ui, rect: Rect, r: &Register, eyes: &Eyes, look: &Look, s: &mut State, on: bool, actions: &mut Vec<Action>) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let (r, sure) = &had(eyes, r);
    let sure = *sure;
    let y = rect.center().y;
    let id = id_of(r.name);
    let digits = if r.group == Group::General { digits(r.value as u64, r.size) } else { r.size.max(1) as usize * 2 };
    let font = mono(SIZE);
    let wide = !matches!(r.group, Group::General | Group::Segment);
    let x = rect.left() + PAD + NAME + if wide { 8.0 } else { 0.0 };
    let value = r.value as u64;
    if s.edit.as_ref().is_some_and(|e| e.what == Target::Register(r.name)) {
        text_at(ui, pos2(rect.left() + PAD, y), r.name, font.clone(), DIM(), NAME);
        let field = Rect::from_min_max(pos2(x - 6.0, rect.top()), pos2(rect.right() - 4.0, rect.bottom()));
        let text = &mut s.edit.as_mut().unwrap().text;
        let parsed = names::parse(text, r.size, eyes.view);
        let error = parsed.as_ref().err().map(String::as_str).filter(|_| !text.trim().is_empty());
        match edit(ui, field, text, SIZE, error, "Hex, #decimal or the name of a register") {
            Typed::More => {}
            Typed::Cancel => s.edit = None,
            Typed::Enter => {
                if let Ok(v) = parsed {
                    actions.push(Action::Debug(Command::SetRegister(r.name.into(), v)));
                }
                s.edit = None;
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        return;
    }

    s.has_keys(ui, id, || Some(r.name.to_string()).filter(|_| r.group == Group::General));
    let enter = on && takes(ui, id, Key::Enter);
    // Asking is worth it only for what is known.
    let source = number(r.name).filter(|_| sure && r.group == Group::General).map(|n| Action::WhereFrom(Want::Register(n)));
    let resp = cell(ui, rect, id, false, format!("{} {:X}{}", r.name, r.value, if sure { "" } else { ", may have changed" }));
    if source.is_some() && takes(ui, id, Key::W) {
        actions.extend(source.clone());
    }
    let glow = if r.changed { anim::decay(ui.ctx(), s.stopped_at, 0.7) } else { 0.0 };
    if glow > 0.0 {
        accent_rect(ui.painter(), rect.shrink2(vec2(3.0, 1.0)), 4.0, 0.3 * glow);
    }
    let age = age(ui.ctx(), id.with("age"), r.changed, Some(s.stops).filter(|_| eyes.now() && eyes.moment.is_none_or(|m| m.frame == 0))).filter(|_| sure);
    let lit = age.and_then(moved);
    text_at(ui, pos2(rect.left() + PAD, y), r.name, font.clone(), lit.map_or(FAINT(), |c| mix(DIM(), c, 0.35)), NAME + 8.0);
    let end = hex(ui, x, y, r.value, digits, &font, lit.unwrap_or_else(|| if sure { mix(DIM(), TEXT(), 0.75) } else { mix(FAINT(), BG(), 0.2) }));
    if let Some(age) = age {
        world().under(ui.painter(), Under::Moved { age, up: None }, Rect::from_x_y_ranges(x..=end, rect.y_range()));
    }
    // Selectors and vectors are not addresses.
    let hint = match r.group {
        _ if !sure => Some(Hint { text: "may have changed".into(), kind: Kind::Number }),
        Group::General => s.names.hint(eyes, value),
        _ => None,
    };
    let room = rect.right() - end - 16.0;
    let mut cut = false;
    if let Some(h) = &hint {
        if room >= 34.0 {
            let g = galley(ui, &h.text, mono(11.0), hint_color(h), room);
            cut = g.elided;
            ui.painter().galley(pos2(end + 10.0, y - g.size().y / 2.0), g, DIM());
        } else {
            cut = true;
        }
    }
    let known = r.group == Group::General && names::region_at(eyes.view, value).is_some();
    if resp.hovered() && known {
        ui.painter().hline(x..=end, rect.bottom() - 2.5, Stroke::new(1.0, LINE_STRONG()));
    }
    let resp = resp.on_hover_ui(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        if !sure {
            let say = "This is what it holds now. The calls made since may have changed it";
            ui.label(eframe::egui::RichText::new(say).font(theme::ui(11.5)).color(TEXT()));
        } else if let Some(h) = hint.as_ref().filter(|_| cut) {
            ui.label(eframe::egui::RichText::new(&h.text).font(mono(11.5)).color(TEXT()));
        }
        if r.group == Group::Vector {
            for line in lanes(r.value) {
                ui.label(eframe::egui::RichText::new(line).font(mono(11.5)).color(TEXT()));
            }
        }
        if let Some(name) = eyes.handle(value).filter(|_| r.group == Group::General) {
            ui.label(eframe::egui::RichText::new(name).font(mono(11.5)).color(TEXT()));
        }
        let go = if known { "Click to go there. " } else { "" };
        let tip = if on { "Double-click to change it" } else { eyes.locked };
        ui.label(eframe::egui::RichText::new(format!("{go}{tip}")).font(theme::ui(11.5)).color(DIM()));
    });
    if on && (enter || resp.double_clicked()) {
        begin(ui, s, Target::Register(r.name), format!("{:X}", r.value));
    } else if resp.clicked() && known {
        actions.push(Action::GotoAddress(value));
    }
    menu(&resp, |ui| {
        let running = (!on).then_some(eyes.locked);
        if item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go where it points", "", (!known).then_some("This value is not an address in the program")) {
            actions.push(Action::GotoAddress(value));
        }
        classes::offer(ui, look, eyes.doc, classes::To { va: value, ..Default::default() }, actions);
        if let Some(p) = known.then(|| eyes.pointer(value)).flatten()
            && item(ui, ph::ARROW_ELBOW_DOWN_RIGHT, "Follow the pointer stored there", "", names::region_at(eyes.view, p).is_none().then_some("What is stored there is not an address"))
        {
            actions.push(Action::GotoAddress(p));
        }
        if let Some(from) = source
            && item(ui, ph::ARROW_BEND_UP_LEFT, "Where this came from", "W", None)
        {
            actions.push(from);
        }
        if item(ui, ph::PENCIL_SIMPLE, "Change value", "Enter", running) {
            begin(ui, s, Target::Register(r.name), format!("{:X}", r.value));
        }
        if item(ui, ph::NUMBER_ZERO, "Set to zero", "", running) {
            actions.push(Action::Debug(Command::SetRegister(r.name.into(), 0)));
        }
        if known && item(ui, ph::BINOCULARS, "Watch the value it points to", "", None) {
            actions.push(Action::Keep(format!("[{}]", r.name)));
        }
        if item(ui, ph::COPY, "Copy value", "", None) {
            actions.push(Action::CopyText(format!("{:X}", r.value), "Value copied"));
        }
        if let Some(h) = hint.as_ref().filter(|_| sure)
            && item(ui, ph::COPY_SIMPLE, "Copy description", "", None)
        {
            actions.push(Action::CopyText(h.text.clone(), "Description copied"));
        }
    });
}

/// A vector register as numbers, lowest lane first.
fn lanes(v: u128) -> [String; 2] {
    let b = v.to_le_bytes();
    let f = |x: f64| if x == 0.0 || (1e-4..1e7).contains(&x.abs()) { format!("{x:.4}").trim_end_matches('0').trim_end_matches('.').to_string() } else { format!("{x:.3e}") };
    let singles: Vec<String> = b.chunks_exact(4).map(|c| f(f32::from_le_bytes(c.try_into().unwrap()) as f64)).collect();
    let doubles: Vec<String> = b.chunks_exact(8).map(|c| f(f64::from_le_bytes(c.try_into().unwrap()))).collect();
    [format!("f32  {}", singles.join("  ")), format!("f64  {}", doubles.join("  "))]
}

/// Single letters that toggle, then the register they live in.
fn flags<'a>(ui: &mut Ui, rect: Rect, all: impl Iterator<Item = &'a Register>, eyes: &Eyes, on: bool, actions: &mut Vec<Action>) {
    let y = rect.center().y;
    let mut x = rect.left() + PAD - 5.0;
    let mut whole = vec![];
    for r in all {
        let (r, sure) = had(eyes, r);
        if r.size > 0 {
            whole.push(r);
            continue;
        }
        let set = r.value != 0;
        let (letter, long) = flag(r.name);
        let b = Rect::from_min_size(pos2(x, rect.top() + 1.0), vec2(17.0, rect.height() - 2.0));
        let resp = ui.interact(b, panes::id(("debug-flag", r.name)), Sense::click());
        let h = anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.has_focus());
        ui.painter().rect_filled(b, 4.0, fade(LINE_STRONG(), h * 0.7));
        let c = if r.changed { MOVED() } else if !sure { mix(FAINT(), BG(), 0.35 + 0.3 * !set as u8 as f32) } else if set { TEXT() } else { mix(FAINT(), BG(), 0.35) };
        ui.painter().text(b.center(), Align2::CENTER_CENTER, &letter, mono(SIZE), mix(c, TEXT(), h * 0.3));
        if set {
            // Shape says it too, not only brightness.
            ui.painter().hline(b.center().x - 3.0..=b.center().x + 3.0, b.bottom() - 1.0, Stroke::new(1.0, fade(c, 0.6)));
        }
        resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, on, set, format!("{} flag", if long.is_empty() { r.name } else { long })));
        let state = if set { "set" } else { "clear" };
        let state = if sure { state.into() } else { format!("{state} now and may have been otherwise in this call") };
        let resp = resp.on_hover_text(format!("{} is {state}. {}", if long.is_empty() { r.name } else { long }, if on { "Click to flip it" } else { eyes.locked }));
        if resp.clicked() && on {
            actions.push(Action::Debug(Command::SetRegister(r.name.into(), !set as u128)));
        }
        x += 17.0;
    }
    for r in whole {
        if x + 90.0 < rect.right() {
            x = text_at(ui, pos2(x + 8.0, y), &format!("{} {:X}", r.name, r.value), mono(11.0), FAINT(), 120.0);
        }
    }
}
