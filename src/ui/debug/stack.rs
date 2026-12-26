//! The stack around the stack pointer. Rows are tied to addresses, so a push or a pop
//! moves the marker and not the rows.
use super::{
    State, Target,
    names::{self, Eyes, Hint},
    panel::*,
    registers::{digits, hint_color},
};
use crate::{
    dbg::{Breakpoint, Command, Frame, View},
    re::{flow::Want, image::Arch},
    ui::{
        anim, classes,
        commands::{Cmd, keys_for, shortcut_for},
        doc::Action,
        look::Look,
        panes,
        theme::{self, *},
        themes::Under,
        widgets::*,
    },
};
use eframe::egui::{Align2, EventFilter, Id, Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::collections::HashMap;

const ROW: f32 = 18.0;
const SIZE: f32 = 11.5;
/// Room for the names of the registers that point into the stack.
const GUTTER: f32 = 34.0;

#[derive(Clone)]
struct Slot {
    value: Option<u64>,
    hint: Option<Hint>,
    /// The function it belongs to, with its place there.
    home: Option<(u64, i32)>,
    /// Name and type of the variable that lies there.
    named: Option<(String, String)>,
}

#[derive(Default)]
pub struct Stack {
    /// First row on screen, as an address in units of one slot.
    top: f64,
    target: f64,
    /// Which program, stop, thread and frame the position was chosen for.
    placed: Option<(u32, u64, u32, usize)>,
    /// What the slots were read for: the above, the view and the names.
    key: Option<(u32, u64, u32, u64, u64)>,
    slots: HashMap<u64, Slot>,
    /// Values at the previous stop of this thread.
    before: HashMap<u64, u64>,
}

impl Stack {
    /// Read everything again, and compare it with nothing.
    pub(super) fn forget(&mut self) {
        self.key = None;
    }
}

/// The frame an address belongs to. Frames are sorted by stack pointer, innermost first.
pub(super) fn frame_at(frames: &[Frame], va: u64) -> Option<usize> {
    frames.partition_point(|f| f.sp <= va).checked_sub(1)
}

/// Whether `value`, stored at `va`, is where a call returns to.
fn returns(frames: &[Frame], va: u64, value: u64) -> bool {
    let Some(i) = frame_at(frames, va) else { return false };
    // The slot between two frames belongs to the caller or the callee depending on who counts.
    value != 0 && (frames[i].ret == value || va == frames[i].sp && i > 0 && frames[i - 1].ret == value)
}

/// Lets the program run until a call returns. The place alone would not do: a function that calls
/// itself returns there many times, and other threads do too.
pub(super) fn until_returned(v: &View, frame: usize) -> [Action; 2] {
    let f = &v.frames[frame];
    let condition = format!("{} > 0x{:X} && thread == 0x{:X}", if v.arch == Arch::X64 { "rsp" } else { "esp" }, f.sp, v.thread);
    let there = Breakpoint { once: true, condition, ..Breakpoint::at(v.place(f.ret)) };
    [Command::AddBreakpoint(there), Command::Continue].map(Action::Debug)
}

/// What was typed for a variable, like in C: `count`, `int count` or `char *name`. Nothing takes the
/// name back.
pub fn declared(text: &str) -> Result<(String, String), &'static str> {
    let text = text.trim().trim_end_matches(';').trim_end();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let at = text.rfind(|c| !word(c)).map_or(0, |i| i + text[i..].chars().next().map_or(0, char::len_utf8));
    let (ty, name) = (text[..at].trim_end(), &text[at..]);
    if text.is_empty() || name.starts_with(|c: char| !c.is_numeric()) { Ok((name.into(), ty.into())) } else { Err("A name such as count, or with a type such as int count") }
}

pub(super) fn slot(va: u64) -> Id {
    panes::id(("debug-slot", va))
}

pub(super) fn show(ui: &mut Ui, rect: Rect, eyes: &Eyes, look: &Look, s: &mut State, on: bool, actions: &mut Vec<Action>) {
    let v = eyes.view;
    let ctx = ui.ctx().clone();
    let ptr = v.arch.ptr_size() as u64;
    let Some((sp, region)) = v.sp().and_then(|sp| Some((sp, names::region_at(v, sp)?))) else {
        quiet(ui, rect, "No stack here", "The stack pointer does not point into readable memory");
        return;
    };
    let frame = look.moment.map_or(0, |m| m.frame).min(v.frames.len().saturating_sub(1));
    // Slots line up with the stack pointer even when it is misaligned.
    let phase = sp % ptr;
    let row_of = |va: u64| ((va - phase) / ptr) as f64;
    let seen = (rect.height() / ROW) as f64;
    let (first, last) = ((region.range.start.next_multiple_of(ptr)) as f64 / ptr as f64, (region.range.end / ptr) as f64);

    let st = &mut s.stack;
    let key = (v.pid, v.stop, v.thread, v.revision, s.revision);
    if st.key != Some(key) {
        let old = st.key.replace(key);
        if old.is_none_or(|o| (o.0, o.2) != (key.0, key.2)) {
            st.before.clear();
        } else if old.is_some_and(|o| o.1 != key.1) {
            st.before = st.slots.iter().filter_map(|(a, s)| Some((*a, s.value?))).collect();
        }
        st.slots.clear();
    }
    let placed = (v.pid, v.stop, v.thread, frame);
    if st.placed != Some(placed) {
        let old = st.placed.replace(placed);
        let focus = v.frames.get(frame).filter(|_| frame > 0).map_or(sp, |f| f.sp.max(phase));
        let at = row_of(focus);
        let same = old.is_some_and(|o| (o.0, o.2) == (placed.0, placed.2));
        // Leave the rows alone while the place of interest is comfortably in sight.
        if !same || at < st.target + 1.0 || at > st.target + (seen * 0.6).max(2.0) {
            st.target = at - 2.0;
        }
        if !same || (st.target - st.top).abs() > seen * 3.0 {
            st.top = st.target;
        }
    }

    // ---- Input ----
    let back = ui.interact(rect, panes::id("debug-stack"), Sense::hover());
    if back.contains_pointer() {
        let d = (ctx.input(|i| i.smooth_scroll_delta().y) / ROW) as f64;
        if d != 0.0 {
            st.target -= d;
            st.top -= d;
        }
    }
    let id_of = slot;
    let focused = ctx.memory(|m| m.focused());
    let held = st.slots.keys().copied().find(|va| Some(id_of(*va)) == focused);
    if let Some(va) = held {
        ctx.memory_mut(|m| m.set_focus_lock_filter(id_of(va), EventFilter { vertical_arrows: true, ..Default::default() }));
        let page = (seen as i64 - 1).max(1);
        let step = ui.input_mut(|i| [(Key::ArrowDown, 1), (Key::ArrowUp, -1), (Key::PageDown, page), (Key::PageUp, -page)].into_iter().find(|(k, _)| i.consume_key(Modifiers::NONE, *k)).map(|k| k.1));
        if let Some(n) = step {
            let to = va.saturating_add_signed(n * ptr as i64);
            if region.range.contains(&to) {
                ctx.memory_mut(|m| m.request_focus(id_of(to)));
                let at = row_of(to);
                st.target = st.target.clamp(at - seen + 1.0, at);
                st.top = st.target;
            }
        }
    }
    let end = (last - seen * 0.5).max(first);
    st.target = st.target.clamp(first, end);
    st.top = st.top.clamp(first, end);
    if anim::scroll(&mut st.top, st.target, anim::dt(&ctx), 0.004) {
        ctx.request_repaint();
    }

    // ---- Rows ----
    let cw = ui.fonts_mut(|f| f.glyph_width(&mono(SIZE), '0'));
    // Addresses give way to distances from the stack pointer when space is short.
    let full = rect.width() >= GUTTER + 2.0 * if ptr == 8 { 12.0 } else { 8.0 } * cw + 140.0;
    let address = |va: u64| {
        if full {
            format!("{va:0w$X}", w = if ptr == 8 { 12 } else { 8 })
        } else {
            let d = va.wrapping_sub(sp) as i64;
            if d < 0 { format!("-{:X}", -d) } else { format!("+{d:X}") }
        }
    };
    let bp = v.register(if ptr == 8 { "rbp" } else { "ebp" });
    let (top, base) = (st.top, st.top.floor());
    let selected = v.frames.get(frame).map(|f| f.sp..v.frames.get(frame + 1).map_or(region.range.end, |n| n.sp));
    let changed_glow = anim::decay(&ctx, s.stopped_at, 0.7);
    for i in 0..seen as u64 + 2 {
        let row = base as u64 + i;
        let va = row * ptr + phase;
        let y0 = rect.top() + ((row as f64 - top) * ROW as f64) as f32;
        let r = Rect::from_min_size(pos2(rect.left(), y0), vec2(rect.width(), ROW));
        if !region.range.contains(&va) || y0 > rect.bottom() {
            continue;
        }
        let slot = match s.stack.slots.get(&va) {
            Some(x) => x.clone(),
            None => {
                let value = eyes.pointer(va);
                let home = eyes.home(va);
                let x = Slot { value, hint: value.and_then(|x| s.names.hint(eyes, x)), home, named: home.and_then(|h| eyes.slot(h)) };
                s.stack.slots.insert(va, x.clone());
                x
            }
        };
        let y = r.center().y;
        let mine = selected.as_ref().is_some_and(|f| f.contains(&va));
        // Where one call's part of the stack ends and its caller's begins.
        if v.frames.len() > 1 && v.frames.binary_search_by_key(&va, |f| f.sp).is_ok() && va != sp {
            ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, LINE()));
        }
        if mine {
            let bar = Rect::from_min_size(pos2(r.left() + 1.0, r.top()), vec2(1.5, ROW));
            ui.painter().rect_filled(bar, 0.0, fade(A0(), 0.8));
        }
        let (mark, c) = if va == sp { (if ptr == 8 { "rsp" } else { "esp" }, HERE()) } else if Some(va) == bp { (if ptr == 8 { "rbp" } else { "ebp" }, LINK()) } else { ("", FAINT()) };
        let x = r.left() + 7.0;
        let x_address = r.left() + GUTTER;
        let x_value = x_address + address(region.range.end - 1).chars().count().max(if full { 0 } else { 5 }) as f32 * cw + 10.0;

        if s.edit.as_ref().is_some_and(|e| e.what == Target::Stack(va)) {
            text_at(ui, pos2(x_address, y), &address(va), mono(SIZE), DIM(), 200.0);
            let field = Rect::from_min_max(pos2(x_value - 6.0, r.top()), pos2(r.right() - 4.0, r.bottom()));
            let text = &mut s.edit.as_mut().unwrap().text;
            let parsed = names::parse(text, ptr as u8, v);
            let error = parsed.as_ref().err().map(String::as_str).filter(|_| !text.trim().is_empty());
            match edit(ui, field, text, SIZE, error, "Hex, #decimal or the name of a register") {
                Typed::More => {}
                Typed::Cancel => s.edit = None,
                Typed::Enter => {
                    if let Ok(n) = parsed {
                        actions.push(Action::Debug(Command::Write(va, n.to_le_bytes()[..ptr as usize].to_vec())));
                    }
                    s.edit = None;
                    ctx.memory_mut(|m| m.request_focus(id_of(va)));
                }
            }
            continue;
        }

        if let Some((function, at)) = slot.home.filter(|_| s.edit.as_ref().is_some_and(|e| e.what == Target::Slot(va))) {
            text_at(ui, pos2(x_address, y), &address(va), mono(SIZE), DIM(), 200.0);
            let field = Rect::from_min_max(pos2(x_value - 6.0, r.top()), pos2(r.right() - 4.0, r.bottom()));
            let text = &mut s.edit.as_mut().unwrap().text;
            let parsed = declared(text);
            match edit(ui, field, text, SIZE, parsed.as_ref().err().copied(), "A name for this variable, such as count or int count") {
                Typed::More => {}
                Typed::Cancel => s.edit = None,
                Typed::Enter => {
                    if let Ok((name, ty)) = parsed {
                        actions.push(Action::SetSlot { function, at, name, ty });
                    }
                    s.edit = None;
                    ctx.memory_mut(|m| m.request_focus(id_of(va)));
                }
            }
            continue;
        }

        let watch = va.checked_sub(sp).map(|d| {
            // What has a name in its function keeps it.
            let name = slot.named.as_ref().filter(|n| !n.0.is_empty()).map_or(String::new(), |n| format!(" as {}", n.0));
            format!("[{}+{d:X}]{name}", if ptr == 8 { "rsp" } else { "esp" })
        });
        s.has_keys(ui, id_of(va), || watch.clone());
        let enter = on && takes(ui, id_of(va), Key::Enter);
        let has_keys = ctx.memory(|m| m.has_focus(id_of(va)));
        let mut rename = has_keys && slot.home.is_some() && shortcut_for(Cmd::Rename).is_some_and(|k| ui.input_mut(|i| i.consume_shortcut(&k)));
        let source = Action::WhereFrom(Want::Memory(va..va + ptr));
        if takes(ui, id_of(va), Key::W) {
            actions.push(source.clone());
        }
        let is_return = slot.value.is_some_and(|x| returns(&v.frames, va, x));
        let what = slot.value.map_or(eyes.missing.into(), |x| format!("{x:X}"));
        let called = slot.named.as_ref().map_or(String::new(), |n| format!(" {}", n.0));
        let resp = cell(ui, r, id_of(va), false, format!("Stack {va:X} {what}{called}"));
        text_at(ui, pos2(x, y), mark, mono(10.0), c, GUTTER);
        text_at(ui, pos2(x_address, y), &address(va), mono(SIZE), if va < sp { mix(FAINT(), BG(), 0.4) } else { FAINT() }, 200.0);
        let Some(value) = slot.value else {
            // Below the stack pointer nobody expects anything.
            if va >= sp {
                text_at(ui, pos2(x_value, y), eyes.missing, theme::ui(11.0), FAINT(), r.right() - x_value);
            }
            continue;
        };
        let changed = s.stack.before.get(&va).is_some_and(|b| *b != value);
        if changed && changed_glow > 0.0 {
            accent_rect(ui.painter(), r.shrink2(vec2(3.0, 1.0)), 4.0, 0.3 * changed_glow);
        }
        let age = age(&ctx, id_of(va).with("age"), changed, Some(s.stops).filter(|_| eyes.now()));
        let color = match (age.and_then(moved), va < sp) {
            (Some(c), _) => c,
            // Below the stack pointer is what calls left behind.
            (_, true) => FAINT(),
            _ => mix(DIM(), TEXT(), 0.75),
        };
        let mut end = hex(ui, x_value, y, value as u128, digits(value, ptr as u8), &mono(SIZE), color);
        if let Some(age) = age {
            let up = s.stack.before.get(&va).filter(|b| **b != value).map(|b| *b < value);
            world().under(ui.painter(), Under::Moved { age, up }, Rect::from_x_y_ranges(x_value..=end, r.y_range()));
        }
        end += 10.0;
        if is_return {
            ui.painter().text(pos2(end, y), Align2::LEFT_CENTER, ph::ARROW_BEND_UP_LEFT, icon(12.0), LINK());
            end += 17.0;
        }
        let mut cut = false;
        if let Some((name, ty)) = &slot.named {
            let room = r.right() - end - 6.0;
            end = text_at(ui, pos2(end, y), if name.is_empty() { ty } else { name }, mono(11.0), LINK(), room * 0.6) + 10.0;
        }
        if let Some(h) = &slot.hint {
            let g = galley(ui, &h.text, mono(11.0), if is_return { TEXT() } else { hint_color(h) }, (r.right() - end - 6.0).max(0.0));
            cut = g.elided;
            if r.right() - end > 24.0 {
                ui.painter().galley(pos2(end, y - g.size().y / 2.0), g, DIM());
            }
        }
        let known = names::region_at(v, value).is_some();
        let resp = resp.on_hover_ui(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let d = va.wrapping_sub(sp) as i64;
            let name = if ptr == 8 { "rsp" } else { "esp" };
            let place = if d < 0 { format!("{va:X}   {name}-{:X}", -d) } else { format!("{va:X}   {name}+{d:X}") };
            ui.label(eframe::egui::RichText::new(place).font(mono(11.5)).color(TEXT()));
            if let Some((name, ty)) = &slot.named {
                let of = slot.home.and_then(|h| eyes.name(h.0)).map_or(String::new(), |f| format!(" in {f}"));
                ui.label(eframe::egui::RichText::new(format!("{ty} {name}{of}").trim_start()).font(mono(11.5)).color(LINK()));
            }
            if let Some(name) = eyes.handle(value) {
                ui.label(eframe::egui::RichText::new(name).font(mono(11.5)).color(TEXT()));
            }
            if let Some(h) = slot.hint.as_ref().filter(|_| cut) {
                ui.label(eframe::egui::RichText::new(&h.text).font(mono(11.5)).color(TEXT()));
            }
            let mut say = vec![];
            if is_return {
                say.push("A call returns here.");
            } else if va < sp {
                say.push("Left over from earlier calls.");
            }
            if known {
                say.push("Click to go where it points.");
            }
            say.push(if on { "Double-click to change it" } else { eyes.locked });
            ui.label(eframe::egui::RichText::new(say.join(" ")).font(theme::ui(11.5)).color(DIM()));
        });
        if on && (enter || resp.double_clicked()) {
            begin(ui, s, Target::Stack(va), format!("{value:X}"));
        } else if resp.clicked() {
            actions.push(Action::GotoAddress(if known { value } else { va }));
        }
        menu(&resp, |ui| {
            let running = (!on).then_some(eyes.locked);
            if item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go where it points", "", (!known).then_some("This value is not an address in the program")) {
                actions.push(Action::GotoAddress(value));
            }
            classes::offer(ui, look, eyes.doc, classes::To { va: value, stored: Some(va), ..Default::default() }, actions);
            if item(ui, ph::CROSSHAIR_SIMPLE, "Go to this slot", "", None) {
                actions.push(Action::GotoAddress(va));
            }
            let called = frame_at(&v.frames, va).map(|i| if v.frames[i].ret == value { i } else { i.saturating_sub(1) });
            if let Some(n) = called.filter(|_| is_return)
                && item(ui, ph::ARROW_LINE_RIGHT, "Run until it returns here", "", running)
            {
                actions.extend(until_returned(v, n));
            }
            if item(ui, ph::ARROW_BEND_UP_LEFT, "Where this came from", "W", None) {
                actions.push(source);
            }
            if item(ui, ph::PENCIL_SIMPLE, "Change value", "Enter", running) {
                begin(ui, s, Target::Stack(va), format!("{value:X}"));
            }
            rename |= slot.home.is_some() && item(ui, ph::TEXT_T, "Name this variable", &keys_for(Cmd::Rename), None);
            if let Some(text) = &watch
                && item(ui, ph::BINOCULARS, "Watch this value", "", None)
            {
                actions.push(Action::Keep(text.clone()));
            }
            if item(ui, ph::COPY, "Copy value", "", None) {
                actions.push(Action::CopyText(format!("{value:X}"), "Value copied"));
            }
            if item(ui, ph::HASH, "Copy address", "", None) {
                actions.push(Action::CopyText(format!("{va:X}"), "Address copied"));
            }
        });
        if rename {
            let (name, ty) = slot.named.clone().unwrap_or_default();
            let gap = if ty.is_empty() || ty.ends_with('*') { "" } else { " " };
            begin(ui, s, Target::Slot(va), format!("{ty}{gap}{name}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_are_declared_like_in_c() {
        let of = |t| declared(t).map(|(n, t)| format!("{t}|{n}"));
        assert_eq!(["count", " int count; ", "char *name", "unsigned int n", ""].map(|t| of(t).unwrap()), ["|count", "int|count", "char *|name", "unsigned int|n", "|"]);
        assert!([of("int 5"), of("char *"), of("a b[4]")].iter().all(Result::is_err));
    }

    #[test]
    fn a_return_is_waited_for_by_thread_and_depth() {
        let v = View { thread: 0x1EA4, frames: vec![Frame { ip: 1, sp: 0x100, ret: 0x2000, ..Default::default() }], ..Default::default() };
        let [Action::Debug(Command::AddBreakpoint(b)), Action::Debug(Command::Continue)] = until_returned(&v, 0) else { panic!() };
        assert_eq!((b.place, b.once, &*b.condition), (crate::dbg::Place::Address(0x2000), true, "rsp > 0x100 && thread == 0x1EA4"));
        assert!(crate::core::ask::Ask::parse(&b.condition, 64).is_ok());
    }

    #[test]
    fn return_addresses_belong_to_frames() {
        let f = |ip, sp, ret| Frame { ip, sp, ret, ..Default::default() };
        let frames = [f(0x1000, 0x100, 0x2000), f(0x2000, 0x140, 0x3000), f(0x3000, 0x180, 0)];
        assert_eq!(frame_at(&frames, 0xF8), None);
        assert_eq!(frame_at(&frames, 0x100), Some(0));
        assert_eq!(frame_at(&frames, 0x138), Some(0));
        assert_eq!(frame_at(&frames, 0x500), Some(2));
        assert!(returns(&frames, 0x138, 0x2000));
        assert!(returns(&frames, 0x140, 0x2000), "counted from the caller's side");
        assert!(!returns(&frames, 0x178, 0x2000), "a stale copy further up is only a pointer");
        assert!(!returns(&frames, 0x188, 0));
        assert!(!returns(&frames, 0x80, 0x2000));
    }
}
