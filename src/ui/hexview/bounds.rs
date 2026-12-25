//! Where structures begin and end: brackets at their first and last byte, a rail beside the rows that
//! shows how far they reach, and their names: at the very byte, on lines between the rows, or beside the
//! rows where there is room.
//!
//! What it shows are the marks of the document, so a type that is set, guessed or taken back anywhere
//! changes the grid at once.
use super::{Geo, HEADER, Opts, batch};
use crate::{
    re::types::{Kind, Mark, Origin, Type, Types, read},
    ui::{
        anim,
        doc::{Action, Doc, Pane},
        panes,
        settings::Names,
        theme::*,
        widgets::*,
    },
};
use eframe::egui::{Align2, Color32, CursorIcon, FontId, Galley, Id, Mesh, Painter, Pos2, Rect, Response, Role, Sense, Ui, WidgetInfo, emath::GuiRounding, pos2, vec2};
use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
    sync::Arc,
};

/// As many lie side by side in the rail. What is nested deeper shares the last one.
const LANES: usize = 3;
/// Less room than this beside the rows says nothing useful.
const ROOM: f32 = 56.0;
/// The end of anything shorter is seen together with its beginning.
const LONG: u64 = 4;

/// What stands on a line between two rows.
struct Tag {
    /// The byte that it is at.
    at: u64,
    /// One, or several that begin at the same byte, the outermost first.
    marks: Vec<Mark>,
    ends: bool,
}

/// The tags on the lines above these rows, by row. It depends on nothing but the marks, so that a line
/// does not come and go while one scrolls.
fn tags(doc: &Doc, rows: Range<u64>, cols: u64) -> BTreeMap<u64, Vec<Tag>> {
    let mut out: BTreeMap<u64, Vec<Tag>> = BTreeMap::new();
    let all = doc.know.marks.all();
    let from = |at: u64| all.partition_point(|m| m.range.start < at);
    let first = from(rows.start * cols);
    for (i, m) in all.iter().enumerate().skip(first).take_while(|m| m.1.range.start < rows.end * cols) {
        // In a run of the same, the first one says it.
        if !worth_a_line(m) || i.checked_sub(1).is_some_and(|b| title(&all[b]) == title(m)) {
            continue;
        }
        let line = out.entry(m.range.start / cols).or_default();
        match line.last_mut().filter(|t| t.at == m.range.start) {
            Some(t) => t.marks.push(m.clone()),
            None => line.push(Tag { at: m.range.start, marks: vec![m.clone()], ends: false }),
        }
    }
    let mut ended = HashSet::new();
    for m in doc.know.marks.within(rows.start.saturating_sub(1) * cols..rows.end * cols) {
        let (end, last) = (m.range.end, (m.range.end - 1) / cols);
        // What fits on two rows is seen as a whole, and of a short one the beginning of the next says it too.
        let long = last - m.range.start / cols;
        let said = long < 2 || long < 3 && all.get(from(end)).is_some_and(|n| n.range.start == end);
        if !said && worth_a_line(m) && rows.contains(&(last + 1)) && ended.insert(end) {
            out.entry(last + 1).or_default().push(Tag { at: end - 1, marks: vec![m.clone()], ends: true });
        }
    }
    out
}

/// Short texts would take a line each and say nothing that the text column does not.
fn worth_a_line(m: &Mark) -> bool {
    worth_naming(m) && (m.range.end - m.range.start >= 32 || m.origin == Origin::User || !matches!(kernel(&m.ty), Type::Prim(_)))
}

/// How high a line between the rows is now. It opens and closes.
pub(super) fn high(ui: &Ui, g: &Geo, o: &Opts) -> f32 {
    // Two files side by side would no longer have the same bytes next to each other.
    let on = o.structures == Some(Names::Inside) && o.against.is_none();
    (g.rh * 0.86).round() * anim::toggle(ui.ctx(), o.id.with("bounds-inside"), on, 0.2)
}

/// The rows that have a line above them, of those that can be seen from where `g` is scrolled to.
pub(super) fn rows(doc: &Doc, g: &Geo) -> Vec<u64> {
    let first = g.scroll.floor() as u64;
    tags(doc, first..first + g.rows().ceil() as u64 + 2, g.cols).into_keys().collect()
}

/// The names on the lines between the rows.
pub(super) fn inside(ui: &Ui, g: &Geo, doc: &mut Doc, o: &Opts, actions: &mut Vec<Action>) {
    if g.gaps.is_empty() {
        return;
    }
    let open = g.gap / (g.rh * 0.86).round();
    let painter = ui.painter_at(g.rect.with_min_y(g.top));
    let ppp = painter.pixels_per_point();
    let mut pen = Pen { ui, painter, id: o.id, shown: open * open, hovered: None };
    let right = g.rect.right() - 8.0;
    for (row, line) in tags(doc, g.gaps[0]..g.gaps[g.gaps.len() - 1] + 1, g.cols) {
        let below = g.y(row as f64);
        let y = below - g.gap / 2.0;
        let mut free = g.x_hex - 6.0;
        let begun: Vec<&Tag> = line.iter().filter(|t| !t.ends).collect();
        for (i, t) in begun.iter().enumerate() {
            let x = g.span(Pane::Hex, t.at % g.cols, t.at % g.cols).0;
            let to = begun.get(i + 1).map_or(right, |n| g.span(Pane::Hex, n.at % g.cols, n.at % g.cols).0 - 8.0);
            let here = t.marks.iter().any(|m| m.range.contains(&doc.view.cursor));
            // The staff of the flag goes on into the bracket at the byte.
            let staff = fade(color(&t.marks[0]), pen.shown * if here { 1.0 } else { 0.62 });
            for r in [Rect::from_min_max(pos2(x, below - g.gap + 3.0), pos2(x + 1.0, below + 1.0)), Rect::from_min_size(pos2(x + 1.0, below - g.gap + 3.0), vec2(5.0, 1.0))] {
                pen.painter.rect_filled(r.round_to_pixels(ppp), 0.0, staff);
            }
            let mut x = x + 9.0;
            for (n, m) in t.marks.iter().enumerate() {
                if to - x < 16.0 {
                    break;
                }
                if n > 0 {
                    let mark = galley(ui, "›", small(), FAINT(), 20.0);
                    let w = mark.size().x;
                    pen.painter.galley_with_override_text_color(pos2(x, y - mark.size().y / 2.0), mark, fade(FAINT(), pen.shown));
                    x += w + 5.0;
                }
                let c = match m.origin {
                    Origin::User => mix(YOURS(), TEXT(), 0.25),
                    _ if here || sure(m) => LINK(),
                    _ => mix(A0(), TEXT(), 0.35),
                };
                x = pen.say(m, &title(m), pos2(x, y), to, c, Action::Select(m.range.clone()), actions).right() + 5.0;
            }
            // What it is and how large, if nothing else needs the room.
            let m = &t.marks[t.marks.len() - 1];
            let more = if m.name.is_empty() { size(m.range.end - m.range.start) } else { format!("{}  {}", read::name(&m.ty), size(m.range.end - m.range.start)) };
            let more = galley(ui, &more, mono(10.5), FAINT(), f32::INFINITY);
            if x + 5.0 + more.size().x <= to {
                let w = more.size().x;
                pen.painter.galley_with_override_text_color(pos2(x + 5.0, y - more.size().y / 2.0), more, fade(FAINT(), pen.shown));
                x += 5.0 + w;
            }
            free = x + 12.0;
        }
        for t in line.iter().filter(|t| t.ends) {
            let m = &t.marks[0];
            let text = ending(m);
            let w = galley(ui, &text, small(), FAINT(), f32::INFINITY).size().x;
            // Below the last byte, or behind what begins in the same row.
            let x = (g.span(Pane::Hex, t.at % g.cols, t.at % g.cols).1 - w).max(free);
            if x + w <= right {
                free = pen.say(m, &text, pos2(x, y), right, mix(DIM(), BG(), 0.2), Action::Goto(m.range.start), actions).right() + 12.0;
            }
        }
    }
    if pen.hovered.is_some() {
        doc.view.highlight = pen.hovered;
    }
}

fn small() -> FontId {
    crate::ui::theme::ui(11.0)
}

/// Its last remark in brackets was said where it began.
fn ending(m: &Mark) -> String {
    format!("end of {}", title(m).split(" (").next().unwrap_or_default())
}

/// Writes names that can be clicked.
struct Pen<'a> {
    ui: &'a Ui,
    painter: Painter,
    id: Id,
    shown: f32,
    hovered: Option<Range<u64>>,
}

impl Pen<'_> {
    /// `at` is the middle of its left side.
    #[expect(clippy::too_many_arguments)]
    fn say(&mut self, m: &Mark, text: &str, at: Pos2, right: f32, c: Color32, go: Action, actions: &mut Vec<Action>) -> Rect {
        let text = galley(self.ui, text, small(), Color32::PLACEHOLDER, right - at.x);
        let r = Rect::from_min_size(pos2(at.x, at.y - text.size().y / 2.0), text.size());
        let back = matches!(go, Action::Goto(_));
        let id = panes::id((self.id, "bounds", m.range.start, m.range.end, back));
        // Not in the way of the Tab key.
        let resp = self.ui.interact(r.expand2(vec2(3.0, 2.0)).intersect(self.painter.clip_rect()), id, Sense::CLICK);
        let label = format!("{} {}", if back { "Go to the start of" } else { "Select" }, title(m));
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        let t = anim::hover(self.ui.ctx(), id, resp.hovered());
        self.painter.galley_with_override_text_color(r.min, text, fade(mix(c, TEXT(), t), self.shown));
        if resp.hovered() {
            self.hovered = Some(m.range.clone());
        }
        if explain(resp, m).clicked() {
            actions.push(go);
        }
        r
    }
}

/// A mark with how many others are around it.
fn nested(doc: &Doc, visible: &Range<u64>) -> Vec<(Mark, usize)> {
    let mut open: Vec<u64> = vec![];
    let mut out = vec![];
    for m in doc.know.marks.within(visible.clone()) {
        while open.last().is_some_and(|end| *end <= m.range.start) {
            open.pop();
        }
        out.push((m.clone(), open.len()));
        open.push(m.range.end);
    }
    out
}

fn sure(m: &Mark) -> bool {
    m.origin != Origin::Guess || m.confidence >= 1.0
}

/// Pink is the user's own, as everywhere.
fn color(m: &Mark) -> Color32 {
    match m.origin {
        Origin::User => YOURS(),
        _ if sure(m) => LINK(),
        _ => A0(),
    }
}

/// The size of an element, if the elements are structures themselves.
fn element(types: &Types, ty: &Type) -> Option<u64> {
    let (Type::Array(of, _) | Type::Counted(of, _)) = types.strip(ty) else { return None };
    let Type::Named(n) = types.strip(of) else { return None };
    let whole = matches!(types.get(n)?.kind, Kind::Struct(_) | Kind::Union(_));
    Some(types.size_of(of)).filter(|&n| whole && n >= 4)
}

/// What to call it: its own name, or else its type.
fn title(m: &Mark) -> String {
    if m.name.is_empty() { read::name(&m.ty) } else { m.name.clone() }
}

/// Text and plain numbers without a name are seen for what they are.
fn worth_naming(m: &Mark) -> bool {
    !m.name.is_empty() || !matches!(kernel(&m.ty), Type::Prim(_))
}

/// What an array is made of in the end.
fn kernel(mut ty: &Type) -> &Type {
    while let Type::Array(t, _) | Type::Counted(t, _) = ty {
        ty = t;
    }
    ty
}

/// Brackets and rails, under the digits.
pub(super) fn paint(ui: &Ui, body: &Painter, g: &Geo, doc: &Doc, o: &Opts, visible: &Range<u64>, probe: &Arc<Galley>) {
    let shown = anim::toggle(ui.ctx(), o.id.with("bounds"), o.structures.is_some(), 0.18);
    if shown == 0.0 || visible.is_empty() {
        return;
    }
    let marks = nested(doc, visible);
    // The staff of a flag comes down into the bracket.
    let flags: HashSet<u64> = match (g.gaps.first(), g.gaps.last()) {
        (Some(a), Some(b)) => tags(doc, *a..b + 1, g.cols).into_values().flatten().filter(|t| !t.ends).map(|t| t.at).collect(),
        _ => HashSet::new(),
    };
    let ppp = body.pixels_per_point();
    let thin = (1.0f32).max(1.0 / ppp);
    batch(body, o.id.with("bounds-lines"), probe, |mesh| {
        let mut line = |x: f32, y: f32, w: f32, h: f32, c: Color32| line(mesh, ppp, Rect::from_min_size(pos2(x, y), vec2(w, h)), c);
        for (i, (m, depth)) in marks.iter().enumerate() {
            let (first, last) = (m.range.start, m.range.end - 1);
            let here = m.range.contains(&doc.view.cursor);
            let c = |a: f32| fade(color(m), a * shown);
            let strong = if here { 1.0 } else if sure(m) { 0.62 } else { 0.7 };
            // A guess has only the corners, as if drawn in pencil.
            let tall = if sure(m) { g.rh - 2.0 } else { (g.rh * 0.36).round() };
            for (pane, foot, a) in [(Pane::Hex, 5.0, strong), (Pane::Text, 3.0, strong * 0.6)] {
                if visible.contains(&first) {
                    let (x, y) = (g.span(pane, first % g.cols, first % g.cols).0, g.y((first / g.cols) as f64) + 1.0);
                    line(x, y, thin, tall, c(a));
                    if pane == Pane::Text || !flags.contains(&first) {
                        line(x + thin, y, foot, thin, c(a));
                    }
                }
                if visible.contains(&last) {
                    let (x, y) = (g.span(pane, last % g.cols, last % g.cols).1 - thin, g.y((last / g.cols) as f64) + g.rh - 1.0);
                    line(x, y - tall, thin, tall, c(a));
                    line(x - foot, y - thin, foot, thin, c(a));
                }
            }
            // Notches where the next element begins, unless each has a mark of its own.
            let own = marks.get(i + 1).is_some_and(|n| n.0.range.start < m.range.end);
            if let Some(size) = element(&doc.know.types, &m.ty).filter(|_| !own) {
                let from = first + size * (visible.start.saturating_sub(first).div_ceil(size)).max(1);
                for at in (from..m.range.end.min(visible.end)).step_by(size as usize) {
                    let (x, y) = (g.span(Pane::Hex, at % g.cols, at % g.cols).0, g.y((at / g.cols) as f64) + 1.0);
                    line(x, y, thin, (g.rh * 0.36).round(), c(strong * 0.7));
                    line(x + thin, y, 3.0, thin, c(strong * 0.7));
                }
            }
            // The rail, for what is more than a row. It ends in the middle of a row that it shares.
            let rows = (first / g.cols, last / g.cols);
            if rows.0 == rows.1 {
                continue;
            }
            let x = g.x_hex - 19.0 + 5.0 * (*depth).min(LANES - 1) as f32;
            let a = g.y(rows.0 as f64) + if first % g.cols == 0 { 2.0 } else { g.rh / 2.0 + 1.0 };
            let b = g.y(rows.1 as f64) + if last % g.cols == g.cols - 1 { g.rh - 2.0 } else { g.rh / 2.0 - 1.0 };
            let (top, bottom) = (a.max(g.top - 4.0), b.min(g.rect.bottom() + 4.0));
            line(x, top, thin, bottom - top, c(if here { 0.95 } else { 0.42 }));
            for y in [a, b - thin].into_iter().filter(|y| (g.top - 4.0..g.rect.bottom() + 4.0).contains(y)) {
                line(x + thin, y, 3.0, thin, c(if here { 0.95 } else { 0.42 }));
            }
        }
    });
}

fn line(mesh: &mut Mesh, ppp: f32, r: Rect, c: Color32) {
    mesh.add_colored_rect(r.round_to_pixels(ppp), c);
}

/// Names beside the rows, and in the heading that of the structure which the view is in the middle of.
/// `taken` says how far a row is written on already.
pub(super) fn names(ui: &Ui, g: &Geo, doc: &mut Doc, o: &Opts, taken: &[(u64, f32)], actions: &mut Vec<Action>) {
    let shown = anim::toggle(ui.ctx(), o.id.with("bounds"), o.structures.is_some(), 0.18);
    // Two files side by side have no lines between their rows.
    let on = o.structures == Some(Names::Beside) || o.structures.is_some() && o.against.is_some();
    let beside = anim::toggle(ui.ctx(), o.id.with("bounds-beside"), on, 0.18);
    let (left, right) = (g.text_x(g.cols) + 14.0, g.rect.right() - 6.0);
    if shown == 0.0 {
        return;
    }
    let len = doc.len();
    let first = g.scroll.floor() as u64;
    let visible = (first * g.cols).min(len)..((first + g.rows().ceil() as u64 + 1) * g.cols).min(len);
    if visible.is_empty() {
        return;
    }
    let painter = ui.painter_at(Rect::from_min_max(pos2(left, g.top), g.rect.max));
    let marks: Vec<Mark> = nested(doc, &visible).into_iter().map(|m| m.0).collect();
    let mut pen = Pen { ui, painter, id: o.id, shown: beside, hovered: None };

    let mut before = String::new();
    let mut next = 0;
    let rows = if right - left < ROOM || beside == 0.0 { 0..0 } else { first..(visible.end - 1) / g.cols + 1 };
    for row in rows {
        let at = row * g.cols..(row + 1) * g.cols;
        while next < marks.len() && marks[next].range.start < at.start {
            next += 1;
        }
        let begun = &marks[next..];
        let begun: Vec<&Mark> = begun.iter().take_while(|m| m.range.start < at.end).filter(|m| worth_naming(m)).collect();
        let y = g.y(row as f64) + g.rh / 2.0;
        let mut x = taken.iter().find(|t| t.0 == row).map_or(left, |t| t.1 + 14.0);
        if begun.is_empty() {
            before.clear();
            let ended = marks.iter().filter(|m| at.contains(&(m.range.end - 1)) && worth_naming(m) && row - m.range.start / g.cols >= LONG);
            // The outermost, which is what one has come out of.
            if let Some(m) = ended.max_by_key(|m| m.range.end - m.range.start).filter(|_| right - x > ROOM) {
                pen.say(m, &ending(m), pos2(x, y), right, mix(FAINT(), BG(), 0.15), Action::Goto(m.range.start), actions);
            }
            continue;
        }
        for (i, m) in begun.iter().enumerate() {
            if right - x < ROOM {
                pen.painter.text(pos2(x, y), Align2::LEFT_CENTER, format!("+{}", begun.len() - i), crate::ui::theme::ui(11.0), fade(FAINT(), beside));
                break;
            }
            let text = title(m);
            // In a long list of the same, the first one says it.
            let again = text == before;
            let c = match m.origin {
                Origin::User => mix(YOURS(), TEXT(), 0.25),
                _ if m.range.contains(&doc.view.cursor) => LINK(),
                _ if again => mix(FAINT(), BG(), 0.4),
                _ if sure(m) => DIM(),
                _ => FAINT(),
            };
            x = pen.say(m, &text, pos2(x, y), right, c, Action::Select(m.range.clone()), actions).right() + 12.0;
            before = text;
            if begun.len() == 1 && !again && !m.name.is_empty() && right - x > ROOM {
                let ty = galley(ui, &read::name(&m.ty), mono(10.5), FAINT(), right - x);
                pen.painter.galley_with_override_text_color(pos2(x, y - ty.size().y / 2.0), ty, fade(mix(FAINT(), BG(), 0.15), beside));
            }
        }
    }

    // What the first whole row is in the middle of, so that one never scrolls out of sight of the name.
    let top = ((g.scroll - 0.01).ceil().max(0.0) as u64 * g.cols).min(len - 1);
    let around = doc.know.marks.at(top);
    if let Some(m) = around.into_iter().rfind(|m| m.range.start < top && worth_naming(m)) {
        // Without room beside the rows there still is some above the text.
        let left = if right - left < ROOM { g.text_x(0) + 38.0 } else { left };
        let head = ui.painter_at(Rect::from_min_max(pos2(left, g.rect.top()), pos2(right, g.top - 1.0)));
        let mut text = title(m);
        // Which one of many.
        if let Some(size) = element(&doc.know.types, &m.ty) {
            text += &format!(" [{}]", (top - m.range.start) / size);
        }
        let y = g.rect.top() + HEADER / 2.0;
        let text = galley(ui, &text, crate::ui::theme::ui(11.0), Color32::PLACEHOLDER, right - left);
        let r = Rect::from_min_size(pos2(left, y - text.size().y / 2.0), text.size());
        let id = panes::id((o.id, "bounds-heading"));
        // A pane is held by its top row, in a layer above this one, so this has to look for itself.
        let ctx = ui.ctx();
        let hit = r.expand2(vec2(3.0, 6.0));
        panes::clickable(ctx, hit);
        let over = ctx.pointer_latest_pos().filter(|p| hit.contains(*p) && ctx.layer_id_at(*p).is_none_or(|l| l.order == ui.layer_id().order)).is_some();
        ui.interact(r, id, Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Back to the start of {}", title(m))));
        let c = if m.origin == Origin::User { YOURS() } else { LINK() };
        let x = r.right() + 10.0;
        head.galley_with_override_text_color(r.min, text, fade(mix(c, TEXT(), anim::hover(ctx, id, over)), shown));
        if over && ctx.input(|i| i.pointer.primary_clicked()) {
            actions.push(Action::Goto(m.range.start));
        }
        if right - x > ROOM {
            let far = format!("+{:X} of {:X}", top - m.range.start, m.range.end - m.range.start);
            let far = galley(ui, &far, mono(10.5), FAINT(), right - x);
            head.galley_with_override_text_color(pos2(x, y - far.size().y / 2.0), far, fade(FAINT(), shown));
        }
    }
    if pen.hovered.is_some() {
        doc.view.highlight = pen.hovered;
    }
}

fn explain(resp: Response, m: &Mark) -> Response {
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    resp.on_hover_ui(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.set_max_width(420.0);
        let mut say = |text: String, font, c| {
            if !text.is_empty() {
                let g = galley(ui, &text, font, c, 410.0);
                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                ui.painter().galley(r.min, g, c);
            }
        };
        say(m.name.clone(), crate::ui::theme::ui(12.0), TEXT());
        say(read::name(&m.ty), mono(12.0), LINK());
        say(format!("{:X} to {:X}, {}", m.range.start, m.range.end - 1, size(m.range.end - m.range.start)), mono(11.0), DIM());
        let how = match m.origin {
            Origin::User => "Set by you".into(),
            _ if sure(m) => m.why.clone(),
            _ if m.why.is_empty() => format!("A guess, {:.0}% sure", m.confidence * 100.0),
            _ => format!("{}, {:.0}% sure", m.why, m.confidence * 100.0),
        };
        say(how, crate::ui::theme::ui(11.5), DIM());
    })
}
