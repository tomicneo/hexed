//! Pieces the side panels share.
use crate::{
    re::smart::{Region, RegionKind},
    ui::{
        anim,
        doc::{Action, View},
        panes,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{self, Rect, Response, Role, ScrollArea, Sense, Ui, WidgetInfo, pos2, vec2};
use std::ops::Range;

/// Horizontal inset of text inside a row.
pub const PAD: f32 = 8.0;

/// Virtualised rows filling the rest of the panel. When `reveal` changes to a row
/// that is out of sight, the list scrolls to it.
pub fn list(ui: &mut Ui, id: &str, height: f32, n: usize, reveal: Option<usize>, mut f: impl FnMut(&mut Ui, usize)) {
    let key = ui.scope_id().with(("list", id));
    let (last, top, view): (Option<usize>, f32, f32) = ui.data(|d| d.get_temp(key)).unwrap_or((None, 0.0, 0.0));
    let mut area = ScrollArea::vertical().id_salt(id).auto_shrink(false);
    if let Some(r) = reveal.filter(|_| reveal != last && view > 0.0) {
        let y = r as f32 * height;
        if y < top || y + height > top + view {
            area = area.vertical_scroll_offset((y - view * 0.4).max(0.0));
        }
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let out = area.show_rows(ui, height, n, |ui, range| {
        for i in range {
            ui.push_id(i, |ui| f(ui, i));
        }
    });
    ui.data_mut(|d| d.insert_temp(key, (reveal, out.state.clamped_offset().y, out.inner_rect.height())));
}

/// Fixed-height rows inside an outer scroll area, building only the visible ones.
pub fn inline_rows(ui: &mut Ui, id: &str, height: f32, n: usize, mut f: impl FnMut(&mut Ui, usize)) {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height * n as f32), Sense::hover());
    let clip = ui.clip_rect();
    let first = (((clip.top() - all.top()) / height).floor().max(0.0) as usize).min(n);
    let last = (((clip.bottom() - all.top()) / height).ceil().max(0.0) as usize).min(n);
    let list = ui.scope_id().with(id);
    for i in first..last {
        let r = Rect::from_min_size(all.min + vec2(0.0, i as f32 * height), vec2(all.width(), height));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt((id, i)).max_rect(r));
        child.spacing_mut().item_spacing.y = 0.0;
        child.multiply_opacity(anim::listed(ui.ctx(), list, i - first, last - first));
        f(&mut child, i);
    }
}

/// Quiet key and value on one line. Long values are cut, with the rest on hover.
pub fn fact(ui: &mut Ui, key: &str, value: &str, mono_value: bool, warn: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
    let y = rect.center().y;
    text_at(ui, pos2(rect.left() + PAD, y), key, theme::ui(12.0), FAINT(), 84.0);
    let x = rect.left() + PAD + 88.0;
    let width = rect.right() - PAD - x;
    let font = if mono_value { mono(11.5) } else { theme::ui(12.0) };
    let g = galley(ui, value, font, if warn { WARN() } else { mix(DIM(), TEXT(), 0.5) }, width);
    let cut = g.elided;
    ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, TEXT());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{key}: {value}")));
    if cut { resp.on_hover_text(value) } else { resp }
}

/// A paragraph in the quiet voice, aligned with row text.
pub fn note(ui: &mut Ui, text: &str, color: egui::Color32) {
    let g = ui.painter().layout(text.into(), aside(12.0), color, ui.available_width() - 2.0 * PAD);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y + 6.0), Sense::hover());
    ui.painter().galley(rect.min + vec2(PAD, 3.0), g, color);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// A row that announces itself to screen readers (and tests) by name.
/// The entries of a row's menu that open the place it leads to in a tab, or beside what is read now.
pub fn open_menu(ui: &mut Ui, to: Action) -> Option<Action> {
    let tab = menu_item(ui, ph::TABS, "Open in a new tab", "");
    let beside = menu_item(ui, ph::SQUARE_SPLIT_HORIZONTAL, "Open beside", "");
    (tab || beside).then(|| Action::Apart(Box::new(to), beside))
}

pub fn named_row(ui: &mut Ui, height: f32, current: bool, name: &str) -> (Rect, Response) {
    let (rect, resp) = row(ui, height, current);
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, current, name));
    (rect, resp)
}

/// A text-only button. `accent` is for actions that change the bytes or the view of them.
pub fn link(ui: &mut Ui, label: &str, accent: bool) -> Response {
    let g = ui.painter().layout_no_wrap(label.into(), medium(11.5), TEXT());
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(0.0, 6.0), Sense::click());
    let on = ui.is_enabled();
    let h = anim::hover(ui.ctx(), resp.id, resp.hovered());
    let c = match (on, accent) {
        (false, _) => FAINT(),
        (_, true) => mix(LINK(), TEXT(), h),
        _ => mix(DIM(), TEXT(), h),
    };
    ui.painter().galley_with_override_text_color(rect.center() - g.size() / 2.0, g, c);
    if h > 0.0 {
        ui.painter().hline(rect.left()..=rect.left() + rect.width() * h, rect.bottom() - 2.0, egui::Stroke::new(1.0, fade(LINK(), 0.6)));
    }
    focus_ring(ui, rect.expand2(vec2(5.0, 0.0)), 5.0, &resp);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Context menu. Items fill the width they are given, so it has to be set.
pub fn menu(resp: &Response, items: impl FnOnce(&mut Ui)) {
    panes::zoom::steady(&resp.ctx, || {
        resp.context_menu(|ui| {
            ui.set_width(180.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            items(ui);
        })
    });
}

/// Section title with room for actions on the right.
pub fn heading(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    ui.add_space(12.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    world().head(ui.painter(), rect);
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), title, medium(11.5), FAINT(), rect.width() - 2.0 * PAD);
    let inner = rect.shrink2(vec2(PAD, 0.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::right_to_left(egui::Align::Center)));
    actions(&mut child);
}

/// The title of a part that can be folded, and how many it holds. `open` is how it begins; returns how it is.
pub fn folding(ui: &mut Ui, title: &str, count: usize, open: bool) -> bool {
    let id = panes::id(("fold", title));
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(open);
    ui.add_space(12.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, title));
    if resp.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    world().head(ui.painter(), rect);
    focus_ring(ui, rect, 5.0, &resp);
    let (y, color) = (rect.center().y, mix(FAINT(), TEXT(), anim::hover(ui.ctx(), resp.id, resp.hovered())));
    let x = text_at(ui, pos2(rect.left() + PAD, y), title, medium(11.5), color, rect.width() - 80.0);
    super::types::caret(ui, pos2(x + 9.0, y), anim::toggle(ui.ctx(), resp.id.with("open"), open, 0.14), color);
    text_right(ui, pos2(rect.right() - PAD, y), &commas(count as u64), theme::ui(11.0), FAINT());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    open
}

/// Reserve a slim strip and animate it while a job runs, so nothing jumps.
pub fn activity(ui: &mut Ui, running: Option<Option<f32>>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0), Sense::hover());
    if let Some(p) = running {
        progress(ui, rect, p);
    }
}

/// Filter field; returns true when the text changed.
pub fn filter(ui: &mut Ui, id: &'static str, text: &mut String, hint: &str) -> bool {
    field(ui, panes::id(id), text, hint, ph::FUNNEL_SIMPLE, false, false).changed()
}

/// Bytes as hex, cut at a whole byte to fit `width` in `mono(12.0)`.
pub fn hex_fit(ui: &Ui, bytes: &[u8], width: f32) -> String {
    let cw = ui.fonts_mut(|f| f.glyph_width(&mono(12.0), '0'));
    let columns = (width / cw + 0.01) as usize;
    let whole = (columns + 1) / 3;
    let n = if bytes.len() <= whole { bytes.len() } else { columns.saturating_sub(1) / 3 };
    let mut s = bytes[..n].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
    if n < bytes.len() {
        s.push_str(if n > 0 { " …" } else { "…" });
    }
    s
}

/// Error text from the parsers, as a sentence.
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// ASCII case-insensitive `contains`. `needle` must already be lowercase.
pub fn contains(hay: &str, needle: &str) -> bool {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    n.is_empty() || h.windows(n.len()).any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b))
}

pub fn region_icon(k: RegionKind) -> &'static str {
    match k {
        RegionKind::Code => ph::CODE,
        RegionKind::Text => ph::TEXT_T,
        RegionKind::Pointers => ph::ARROW_ELBOW_DOWN_RIGHT,
        RegionKind::Records => ph::ROWS,
        RegionKind::Padding => ph::MINUS,
        RegionKind::Compressed => ph::FILE_ZIP,
        RegionKind::Encrypted => ph::LOCK_SIMPLE,
        RegionKind::Media => ph::IMAGE,
        RegionKind::Data => ph::DATABASE,
    }
}

/// The surveyed regions of a file, as clickable rows.
pub fn regions(ui: &mut Ui, regions: &[Region], view: &mut View, actions: &mut Vec<Action>) {
    inline_rows(ui, "regions", 25.0, regions.len(), |ui, i| {
        let r = &regions[i];
        let kind = r.kind.label();
        let (rect, resp) = named_row(ui, 25.0, r.range.contains(&view.cursor), &format!("{kind} at {:X}", r.range.start));
        let y = rect.center().y;
        ui.painter().text(pos2(rect.left() + PAD, y), egui::Align2::LEFT_CENTER, region_icon(r.kind), icon(14.0), FAINT());
        let right = text_right(ui, pos2(rect.right() - PAD, y), &size(r.range.end - r.range.start), theme::ui(11.0), FAINT());
        let at = text_right(ui, pos2(right.min(rect.right() - PAD - 52.0) - 8.0, y), &format!("{:X}", r.range.start), mono(11.0), DIM());
        let x = text_at(ui, pos2(rect.left() + PAD + 22.0, y), kind, theme::ui(12.5), TEXT(), at - rect.left() - 38.0);
        if !r.label.is_empty() {
            text_at(ui, pos2(x + 6.0, y), &r.label, theme::ui(11.5), FAINT(), at - x - 14.0);
        }
        span(&resp, r.range.clone(), view);
        if goes(&resp) {
            actions.push(Action::Goto(r.range.start));
        }
    });
}

/// Show in the hex view what a hovered row stands for.
pub fn span(resp: &Response, r: Range<u64>, view: &mut View) {
    if resp.hovered() {
        view.highlight = Some(r);
    }
}
