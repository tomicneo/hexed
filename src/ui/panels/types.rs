//! What the bytes at the cursor are: the structure around it, field by field, or the best guesses.
use super::{cards, common::*, template};
use crate::{
    core::inspect,
    re::{
        links::Table,
        template::Node,
        types::{Def, Kind, Mark, Origin, Prim, Type, Types, read},
    },
    ui::{
        anim,
        classes::Go,
        commands::{Cmd, keys_for},
        doc::{Action, Doc},
        look::Look,
        shape_ui,
        settings::Settings,
        panes,
        theme::{self, *},
        trail,
        widgets::*,
    },
};
use eframe::egui::{self, Align, Align2, Context, CursorIcon, Id, Key, Layout, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, WidgetInfo, pos2, text::CCursorRange, vec2};
use std::{collections::HashSet, ops::Range, sync::Arc};

mod making;
pub mod table;

/// How long the cursor must rest before a different structure takes over the panel.
const REST: f64 = 0.09;
/// The room that the fields keep below what else stands out.
const FIELDS: f32 = 6.0 * ROW;
/// Longer nodes start folded, so one big array does not bury the rest.
const OPEN_LIMIT: usize = 16;
const ROW: f32 = 25.0;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum View {
    #[default]
    Cursor,
    Yours,
    Template,
}

/// Show this part of the panel that follows the active file, the next time it is drawn.
pub fn open(ctx: &Context, view: View) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("types-view"), view));
}

/// The same for the one being drawn.
fn turn(ctx: &Context, view: View) {
    ctx.data_mut(|d| d.insert_temp(panes::id("types-view"), view));
}

pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    shape_ui::made(&ctx, doc, actions);
    let mut view = ctx.data(|d| d.get_temp::<View>(panes::id("types-view"))).unwrap_or_default();
    ui.spacing_mut().item_spacing.y = 0.0;
    let tabs = ui.available_rect_before_wrap();
    if segmented(ui, "types-view", &[(View::Cursor, "At cursor"), (View::Yours, "Your types"), (View::Template, "Template")], &mut view) {
        turn(&ctx, view);
    }
    // One that is neither kept nor dropped is not forgotten while something else is looked at.
    if doc.narrow.pending() && !(view == View::Yours && doc.narrow.page) {
        let w = galley(ui, "Your types", medium(11.5), TEXT(), f32::INFINITY).size().x;
        let at = pos2(tabs.center().x + w / 2.0 + 7.0, tabs.top() + 14.0);
        ui.painter().circle_filled(at, 2.5, EDIT());
        let resp = ui.interact(Rect::from_center_size(at, vec2(10.0, 10.0)), panes::id("types-pending"), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, "A new type is waiting"));
        resp.on_hover_text("A new type is waiting to be kept or dropped");
    }
    ui.add_space(8.0);
    match view {
        View::Cursor => cursor(ui, doc, actions),
        View::Yours if doc.narrow.page => making::show(ui, doc, look, actions),
        View::Yours => yours(ui, doc, actions),
        View::Template => template::show(ui, doc, actions),
    }
}

// ------------------------------------------------- Shared with other views

/// The current guesses, without those the user has ruled out.
pub fn guesses(doc: &Doc) -> Vec<Mark> {
    doc.guesses.iter().filter(|m| !ruled_out(doc, m.range.start)).cloned().collect()
}

fn ruled_out(doc: &Doc, at: u64) -> bool {
    doc.project.types.get(&at).is_some_and(|t| t.0.is_empty())
}

/// What a mark is called: its own name, else its type's.
pub fn title(m: &Mark) -> String {
    if m.name.is_empty() { read::name(&m.ty) } else { m.name.clone() }
}

/// Where the claim comes from, such as `Worked out: passed to InitializeCriticalSection`.
pub fn origin(m: &Mark) -> String {
    let who = match m.origin {
        Origin::Known => "Known".into(),
        Origin::Derived => "Worked out".into(),
        Origin::Seen => "Seen running".into(),
        Origin::User => "Yours".into(),
        Origin::Guess => format!("Guess, {:.0}% sure", m.confidence * 100.0),
    };
    if m.why.is_empty() { who } else { format!("{who}: {}", m.why) }
}

pub fn keep(m: &Mark) -> Action {
    Action::SetType(m.range.start, read::name(&m.ty), m.name.clone())
}

// ---------------------------------------------------------- At the cursor

struct Tree {
    mark: Mark,
    /// Buffer generation, revision, byte order.
    read_at: (u64, u64, bool),
    nodes: Vec<Node>,
}

#[derive(Clone, Default)]
struct Here {
    started: bool,
    cursor: u64,
    moved_at: f64,
    /// The position the panel shows. Follows the cursor once it rests.
    at: u64,
    guesses: Arc<Vec<Mark>>,
    /// The enclosing structure picked from the breadcrumbs.
    level: Option<Range<u64>>,
    tree: Option<Arc<Tree>>,
    /// Candidate being previewed.
    peek: usize,
}

fn cursor(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    if doc.is_empty() {
        empty(ui, ph::SHAPES, "No bytes to read", "This file is empty.");
        return;
    }
    let key = panes::id(("types-here", doc.id));
    let mut s: Here = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    settle(ui, doc, &mut s);
    let know = doc.know.clone();
    let around = know.marks.at(s.at);
    let t = table::at(doc, s.at);
    if around.is_empty() {
        s.level = None;
        match t {
            Some(t) => {
                table::alone(ui, doc, &t, actions);
                noticed(ui, doc, FIELDS, actions);
                table::show(ui, doc, &t, s.at, actions);
            }
            None => unknown(ui, doc, &mut s, actions),
        }
    } else {
        let level = around.iter().position(|m| Some(&m.range) == s.level.as_ref()).unwrap_or(around.len() - 1);
        known(ui, doc, &mut s, &around, level, t, actions);
    }
    ui.data_mut(|d| d.insert_temp(key, s));
}

/// Moving inside a structure shows at once. Leaving it waits for the cursor to rest,
/// so holding an arrow key does not make the panel flicker.
fn settle(ui: &Ui, doc: &Doc, s: &mut Here) {
    let now = ui.input(|i| i.time);
    // A selection is about what it begins with.
    let cursor = doc.view.selection(doc.len()).map_or(doc.view.cursor, |s| s.start);
    if !s.started {
        (s.started, s.cursor, s.moved_at) = (true, cursor, f64::NEG_INFINITY);
    } else if s.cursor != cursor {
        (s.cursor, s.moved_at) = (cursor, now);
    }
    let inner = |at| doc.know.marks.at(at).last().map(|m| m.range.clone());
    if now - s.moved_at >= REST || (inner(cursor).is_some() && inner(cursor) == inner(s.at)) {
        s.at = cursor;
        let fresh = guesses(doc);
        if *s.guesses != fresh {
            (s.guesses, s.peek) = (Arc::new(fresh), 0);
        }
    } else {
        ui.ctx().request_repaint_after_secs((REST - (now - s.moved_at)).max(0.0) as f32 + 0.005);
    }
}

/// The values under `mark`, read again only when something they depend on changed.
fn values(doc: &Doc, s: &mut Here, mark: &Mark) -> Arc<Tree> {
    let read_at = (doc.buffer.generation, doc.revision, doc.little_endian);
    if let Some(t) = s.tree.as_ref().filter(|t| t.read_at == read_at && t.mark == *mark) {
        return t.clone();
    }
    let root = read::node(&doc.env(), &title(mark), &mark.ty, mark.range.start);
    let nodes = if root.children.is_empty() { vec![root] } else { root.children };
    let t = Arc::new(Tree { mark: mark.clone(), read_at, nodes });
    s.tree = Some(t.clone());
    t
}

fn interpret(ui: &mut Ui, accent: bool, actions: &mut Vec<Action>) {
    if link(ui, "Read as a type…", accent).on_hover_text(format!("Pick any type for these bytes  {}", keys_for(Cmd::InterpretAs))).clicked() {
        actions.push(Action::Run(Cmd::InterpretAs));
    }
}

fn known(ui: &mut Ui, doc: &mut Doc, s: &mut Here, around: &[&Mark], level: usize, t: Option<Arc<Table>>, actions: &mut Vec<Action>) {
    let m = around[level];
    let whole = t.clone().filter(|t| table::instead(doc, t, m));
    crumbs(ui, doc, s, around, level);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let name = whole.as_ref().map_or_else(|| read::name(&m.ty), |t| t.say());
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), &name, medium(14.5), TEXT(), rect.width() - 2.0 * PAD);
    span(&resp, m.range.clone(), &mut doc.view);
    resp.widget_info(|| WidgetInfo::labeled(Role::Heading, true, &name));
    resp.on_hover_text(format!("{name}\n{} at {:X}", plural(m.range.end - m.range.start, "byte", "bytes"), m.range.start));

    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let about = origin(m);
    // What to see of it is apart from what it is, which the links below change. They have no room to spare either.
    let line = rect.shrink2(vec2(PAD, 0.0));
    let mut beside = ui.new_child(UiBuilder::new().max_rect(line).layout(Layout::right_to_left(Align::Center)));
    if let Some(t) = &t {
        table::turn(&mut beside, doc, t);
    }
    let taken = beside.min_rect().intersect(line).width();
    let g = galley(ui, &about, theme::ui(11.5), FAINT(), line.width() - if taken > 0.0 { taken + 12.0 } else { 0.0 });
    let cut = g.elided;
    ui.painter().galley(pos2(rect.left() + PAD, rect.center().y - g.size().y / 2.0), g, FAINT());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &about));
    if cut {
        resp.on_hover_text(&about);
    }

    let class = match &m.ty {
        Type::Named(n) if doc.va(m.range.start).is_some() && doc.know.types.get(n).is_some_and(is_class) => Some(n.to_string()),
        _ => None,
    };
    links(ui, |ui| {
        interpret(ui, false, actions);
        if matches!(m.origin, Origin::Guess | Origin::Derived | Origin::Seen) && link(ui, "Keep", true).on_hover_text("Make this yours, so it stays whatever else is found").clicked() {
            actions.push(keep(m));
        }
        let (label, tip) = if m.origin == Origin::User { ("Remove", "Go back to what hexed finds here") } else { ("Not this", "Stop reading these bytes this way") };
        if link(ui, label, false).on_hover_text(tip).clicked() {
            actions.push(Action::ClearType(m.range.start));
        }
        // The words have no room for another one.
        if let Some(class) = class {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, ph::CUBE, "Open in Classes", 24.0).clicked() {
                    actions.push(Action::Classes(Go::Here(m.range.start, class)));
                }
            });
        }
    });
    noticed(ui, doc, FIELDS, actions);
    if let Some(t) = whole {
        return table::show(ui, doc, &t, s.at, actions);
    }
    ui.add_space(4.0);
    let t = values(doc, s, m);
    let id = panes::id(("types-tree", doc.id, m.range.start));
    tree(ui, doc, id, &t.nodes, Some(&t.mark), true, actions);
}

/// What else stands out, between what the bytes are and their fields.
fn noticed(ui: &mut Ui, doc: &mut Doc, keep: f32, actions: &mut Vec<Action>) {
    ui.add_space(4.0);
    hline(ui);
    if cards::noticed(ui, doc, Some(keep), actions) {
        hline(ui);
    }
}

/// Whether Classes can lay it over memory.
fn is_class(t: &Def) -> bool {
    matches!(t.kind, Kind::Struct(_) | Kind::Union(_))
}

fn links(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(Layout::left_to_right(Align::Center)));
    child.spacing_mut().item_spacing.x = 16.0;
    add(&mut child);
}

/// Where this is, outermost first. What does not fit is dropped from the outside.
fn crumbs(ui: &mut Ui, doc: &mut Doc, s: &mut Here, around: &[&Mark], level: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let y = rect.center().y;
    let at = text_right(ui, pos2(rect.right() - PAD, y), &format!("{:X}", around[level].range.start), mono(11.0), FAINT());
    let room = at - rect.left() - PAD - 10.0;
    let section = doc.image.as_ref().and_then(|i| i.section_at(s.at)).map(|s| s.name.clone());
    // The heading below already says what an unnamed structure is.
    let shown = |i: usize| around.len() > 1 || !around[i].name.is_empty();
    let mut parts: Vec<(String, Option<usize>)> = section.map(|n| (n, None)).into_iter().collect();
    parts.extend((0..around.len()).filter(|&i| shown(i)).map(|i| (title(around[i]), Some(i))));
    const GAP: f32 = 16.0;
    let widths: Vec<f32> = parts.iter().map(|p| ui.painter().layout_no_wrap(p.0.clone(), theme::ui(12.0), DIM()).size().x).collect();
    let mut from = 0;
    while from + 1 < parts.len() && widths[from..].iter().sum::<f32>() + GAP * (parts.len() - 1 - from) as f32 + if from > 0 { GAP } else { 0.0 } > room {
        from += 1;
    }
    let mut x = rect.left() + PAD;
    if from > 0 {
        x = text_at(ui, pos2(x, y), "…", theme::ui(12.0), FAINT(), GAP) + 4.0;
    }
    for (n, (label, mark)) in parts.iter().enumerate().skip(from) {
        if n > from {
            ui.painter().text(pos2(x + GAP / 2.0, y), Align2::CENTER_CENTER, ph::CARET_RIGHT, icon(9.0), FAINT());
            x += GAP;
        }
        let w = widths[n].min(at - 10.0 - x);
        let hit = Rect::from_min_max(pos2(x - 3.0, rect.top()), pos2(x + w + 3.0, rect.bottom()));
        let mut color = FAINT();
        if let Some(i) = mark {
            let resp = ui.interact(hit, ui.scope_id().with(("crumb", *i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, *i == level, format!("Show {label}")));
            color = if *i == level { mix(DIM(), TEXT(), 0.6) } else { mix(FAINT(), TEXT(), if resp.hovered() { 1.0 } else { 0.25 }) };
            span(&resp, around[*i].range.clone(), &mut doc.view);
            if resp.clicked() {
                s.level = Some(around[*i].range.clone());
            }
        }
        x = text_at(ui, pos2(x, y), label, theme::ui(12.0), color, w + 1.0);
    }
}

fn unknown(ui: &mut Ui, doc: &mut Doc, s: &mut Here, actions: &mut Vec<Action>) {
    let list = s.guesses.clone();
    if list.is_empty() {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| nothing(ui, doc, s.at, actions));
        return;
    }

    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), "This could be", medium(14.5), TEXT(), rect.width() * 0.5);
    let mut right = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(Layout::right_to_left(Align::Center)));
    interpret(&mut right, false, actions);
    ui.add_space(2.0);
    for (i, m) in list.iter().enumerate().take(5) {
        candidate(ui, doc, s, i, m, actions);
    }
    let peek = &list[s.peek.min(list.len() - 1)];
    noticed(ui, doc, FIELDS + 26.0, actions);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), &format!("Read as {}", read::name(&peek.ty)), theme::ui(11.5), FAINT(), rect.width() - 2.0 * PAD);
    let t = values(doc, s, peek);
    ui.multiply_opacity(0.8);
    let id = panes::id(("types-tree", doc.id, peek.range.start));
    tree(ui, doc, id, &t.nodes, None, true, actions);
}

/// Where no type fits. What else stands out has all the room then.
fn nothing(ui: &mut Ui, doc: &mut Doc, at: u64, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let out = doc.guesses.iter().map(|g| g.range.start).chain([at]).find(|&at| ruled_out(doc, at));
    let code = doc.image.as_ref().and_then(|i| i.section_at(at)).is_some_and(|x| x.exec);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), if out.is_some() { "Ruled out by you" } else if code { "Code" } else { "Nothing known here" }, medium(14.5), TEXT(), rect.width() - 2.0 * PAD);
    let text = if out.is_some() {
        "You said hexed's idea of these bytes was wrong."
    } else if code {
        "The disassembly shows it as instructions."
    } else {
        "No structure is recorded for these bytes and none of the usual ones fits. If you know better, pick a type."
    };
    note(ui, text, FAINT());
    links(ui, |ui| {
        interpret(ui, true, actions);
        if let Some(at) = out
            && link(ui, "Take that back", false).clicked()
        {
            actions.push(Action::ClearType(at));
        }
    });
    ui.add_space(4.0);
    cards::noticed(ui, doc, None, actions);
    neighbours(ui, doc, at, actions);
    ui.add_space(16.0);
}

/// One guess. Pointing at it previews it, clicking keeps it.
fn candidate(ui: &mut Ui, doc: &mut Doc, s: &mut Here, i: usize, m: &Mark, actions: &mut Vec<Action>) {
    let name = read::name(&m.ty);
    let (word, sure) = cards::sureness(m.confidence);
    let (rect, resp) = named_row(ui, 42.0, false, &format!("Keep {name}. {word}"));
    let over = ui.rect_contains_pointer(rect);
    let p = ui.painter();
    if i == s.peek && !over {
        p.rect_filled(rect, 6.0, fade(HOVER(), 0.7));
    }
    let (a, b) = (rect.top() + 13.0, rect.top() + 29.0);
    cards::bars(p, pos2(rect.right() - PAD, a + 5.0), sure);
    let x = rect.left() + PAD;
    text_at(ui, pos2(x, a), &name, mono(12.5), TEXT(), rect.right() - 60.0 - x);
    let why = if m.why.is_empty() { word.to_string() } else { capital(&m.why) };
    let edge = if over { text_right(ui, pos2(rect.right() - PAD, b), "Click to keep", theme::ui(11.0), LINK()) - 8.0 } else { rect.right() - PAD };
    text_at(ui, pos2(x, b), &why, theme::ui(11.5), FAINT(), edge - x);
    let hit = Rect::from_center_size(pos2(rect.right() - 36.0, a + 1.0), egui::Vec2::splat(20.0));
    let no = ui.interact(hit, resp.id.with("no"), Sense::click());
    no.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Not {name}")));
    if over {
        ui.painter().text(hit.center(), Align2::CENTER_CENTER, ph::X, icon(11.0), if no.hovered() { TEXT() } else { FAINT() });
        s.peek = i;
        doc.view.highlight = Some(m.range.clone());
    }
    if no.clicked() {
        actions.push(Action::ClearType(m.range.start));
    } else if resp.clicked() {
        actions.push(keep(m));
    }
    no.on_hover_text("Not this. Stops suggestions for these bytes");
    resp.on_hover_text(format!("{word}, {:.0}% sure\n{} at {:X}", m.confidence * 100.0, plural(m.range.end - m.range.start, "byte", "bytes"), m.range.start));
}

/// The nearest known structures on either side, as somewhere to go from here.
fn neighbours(ui: &mut Ui, doc: &mut Doc, at: u64, actions: &mut Vec<Action>) {
    let know = doc.know.clone();
    let all = know.marks.all();
    let i = all.partition_point(|m| m.range.start <= at);
    let near = [(ph::ARROW_UP, i.checked_sub(1).map(|i| &all[i])), (ph::ARROW_DOWN, all.get(i))];
    if near.iter().all(|n| n.1.is_none()) {
        return;
    }
    heading(ui, "Nearest known structures", |_| {});
    for (glyph, m) in near.into_iter().filter_map(|(g, m)| Some((g, m?))) {
        let name = title(m);
        let (rect, resp) = named_row(ui, 26.0, false, &name);
        let y = rect.center().y;
        ui.painter().text(pos2(rect.left() + PAD, y), Align2::LEFT_CENTER, glyph, icon(12.0), FAINT());
        let edge = text_right(ui, pos2(rect.right() - PAD, y), &format!("{:X}", m.range.start), mono(11.0), DIM());
        text_at(ui, pos2(rect.left() + PAD + 20.0, y), &name, theme::ui(12.5), TEXT(), edge - rect.left() - PAD - 28.0);
        if resp.clicked() {
            actions.push(Action::Goto(m.range.start));
        }
    }
}

// ----------------------------------------------------------- The field tree

/// Fields with their values. With `whole`, plain values can be edited in place.
/// Returns whether a field was picked.
pub(super) fn tree(ui: &mut Ui, doc: &mut Doc, id: Id, nodes: &[Node], whole: Option<&Mark>, track: bool, actions: &mut Vec<Action>) -> bool {
    let folds = id.with("folds");
    let editing = id.with("edit");
    let mut flipped: Arc<HashSet<u64>> = ui.data(|d| d.get_temp(folds)).unwrap_or_default();
    let mut edit: Option<(u64, String)> = ui.data(|d| d.get_temp(editing));
    let mut rows = vec![];
    flatten(nodes, 0, 0, &flipped, &mut rows);
    let sel = doc.selected();
    let current = rows.iter().enumerate().filter(|(_, r)| track && !sel.is_empty() && r.node.range.start <= sel.start && r.node.range.end >= sel.end).min_by_key(|(_, r)| (r.node.range.end - r.node.range.start, usize::MAX - r.depth)).map(|r| r.0);
    let base = whole.map(|m| m.range.start);
    // With room to spare, offsets inside the structure are what one compares with notes.
    let offsets = if base.is_some() && ui.available_width() >= 330.0 { 38.0 } else { 0.0 };
    let mut picked = false;
    list(ui, "nodes", ROW, rows.len(), current, |ui, i| {
        let r = &rows[i];
        let n = r.node;
        let (rect, resp) = named_row(ui, ROW, current == Some(i), &n.name);
        if !ui.is_rect_visible(rect) {
            return;
        }
        let y = rect.center().y;
        let mut x = rect.left() + PAD;
        if offsets > 0.0 {
            text_at(ui, pos2(x, y), &format!("+{:X}", n.range.start.saturating_sub(base.unwrap_or(0))), mono(10.5), FAINT(), offsets - 4.0);
            x += offsets;
        }
        x += (r.depth as f32 * 12.0).min(rect.width() * 0.3);
        if !n.children.is_empty() {
            let hit = Rect::from_min_max(pos2(x - 4.0, rect.top()), pos2(x + 13.0, rect.bottom()));
            let fold = ui.interact(hit, ui.scope_id().with("fold"), Sense::click());
            fold.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Fold {}", n.name)));
            let t = anim::toggle(ui.ctx(), id.with(("fold", r.path)), r.open, 0.14);
            caret(ui, pos2(x + 4.0, y), t, if fold.hovered() { TEXT() } else { FAINT() });
            if fold.clicked() {
                let f = Arc::make_mut(&mut flipped);
                if !f.remove(&r.path) {
                    f.insert(r.path);
                }
            }
        }
        x += 14.0;
        let right = rect.right() - PAD;
        let name_w = ui.painter().layout_no_wrap(n.name.clone(), theme::ui(12.5), TEXT()).size().x;
        // The value may use whatever the name leaves, and never less than half the row.
        let room = (right - x - name_w - 10.0).max((right - x) * 0.5);

        if let Some((_, text)) = edit.as_mut().filter(|e| e.0 == r.path) {
            let slot = Rect::from_min_max(pos2(right - room.max(90.0) - 6.0, rect.top() + 1.0), pos2(rect.right(), rect.bottom() - 1.0));
            text_at(ui, pos2(x, y), &n.name, theme::ui(12.5), TEXT(), slot.left() - x - 8.0);
            let f = whole.and_then(|m| field_of(&doc.know.types, &m.ty, m.range.start, n, 0));
            match f.map(|f| edit_value(ui, value_id(), slot, text, &doc.know.types, &f, doc.little_endian, true)) {
                Some(Edit::Open) => {}
                Some(Edit::Write(b)) => {
                    actions.push(Action::Write(n.range.start, b, "Value written"));
                    edit = None;
                }
                _ => edit = None,
            }
            return;
        }

        let link = n.target.is_some();
        // A value that just changed says so, like the bytes do.
        let hot = if n.children.is_empty() { doc.view.flashes.iter().filter(|f| overlaps(&f.0, &n.range)).map(|f| f.1).reduce(f64::max) } else { None };
        let hot = hot.map_or(0.0, |t| anim::decay(ui.ctx(), t, 0.7));
        let color = mix(if link { LINK() } else { TEXT() }, MOVED(), hot);
        let g = galley(ui, &n.value, mono(11.5), color, room);
        let edge = right - g.size().x;
        let cut = g.elided;
        ui.painter().galley(pos2(edge, y - g.size().y / 2.0), g, TEXT());
        let end = text_at(ui, pos2(x, y), &n.name, theme::ui(12.5), if n.value.is_empty() { TEXT() } else { mix(DIM(), TEXT(), 0.4) }, edge - x - 8.0);
        if edge - end > 34.0 {
            text_at(ui, pos2(end + 6.0, y), &n.ty, theme::ui(11.0), FAINT(), edge - end - 14.0);
        }

        let mut hover = resp.hovered();
        let mut took = false;
        if !n.value.is_empty() {
            let hit = Rect::from_min_max(pos2(edge - 4.0, rect.top()), pos2(rect.right(), rect.bottom()));
            let v = ui.interact(hit, resp.id.with("value"), Sense::click());
            hover |= v.hovered();
            let plain = |doc: &Doc| whole.filter(|_| n.children.is_empty()).and_then(|m| field_of(&doc.know.types, &m.ty, m.range.start, n, 0)).and_then(|f| spell(doc, &f, n.range.start));
            if v.hovered() || v.clicked() || v.has_focus() {
                if let Some(to) = n.target {
                    ui.painter().hline(edge..=right, y + 8.0, Stroke::new(1.0, fade(LINK(), 0.7)));
                    v.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("Go to {to:X}")));
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    if v.clicked() {
                        took = true;
                        actions.push(trail::step_to(doc, n.range.start, to));
                    }
                } else if let Some(text) = plain(doc) {
                    ui.painter().hline(edge..=right, y + 8.0, Stroke::new(1.0, LINE_STRONG()));
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                    if v.clicked() {
                        begin(ui, value_id(), &text);
                        edit = Some((r.path, text));
                    }
                }
            }
            if n.target.is_none() || !v.hovered() {
                v.widget_info(|| WidgetInfo::labeled(if link { Role::Link } else { Role::Button }, true, format!("{} = {}", n.name, n.value)));
            }
            if v.clicked() && !took {
                pick(n, &mut picked, actions);
            }
            tip(v, n, base, cut, doc);
        }
        if hover {
            doc.view.highlight = Some(n.range.clone());
        }
        if resp.clicked() {
            pick(n, &mut picked, actions);
        }
        menu(&resp, |ui| {
            if menu_item(ui, ph::COPY, "Copy value", "") {
                actions.push(Action::CopyText(n.value.clone(), "Value copied"));
            }
            if menu_item(ui, ph::COPY_SIMPLE, "Copy name", "") {
                actions.push(Action::CopyText(n.name.clone(), "Name copied"));
            }
            if let Some(to) = n.target
                && menu_item(ui, ph::ARROW_ELBOW_DOWN_RIGHT, "Follow", "")
            {
                actions.push(trail::step_to(doc, n.range.start, to));
            }
            if whole.is_some() && n.target.is_some() {
                let text = whole.and_then(|m| field_of(&doc.know.types, &m.ty, m.range.start, n, 0)).and_then(|f| spell(doc, &f, n.range.start));
                if let Some(text) = text
                    && menu_item(ui, ph::PENCIL_SIMPLE, "Edit value", "")
                {
                    begin(ui, value_id(), &text);
                    edit = Some((r.path, text));
                }
            }
        });
        tip(resp, n, base, cut, doc);
    });
    ui.data_mut(|d| {
        d.insert_temp(folds, flipped);
        match edit {
            Some(e) => _ = d.insert_temp(editing, e),
            None => _ = d.remove::<(u64, String)>(editing),
        }
    });
    picked
}

fn pick(n: &Node, picked: &mut bool, actions: &mut Vec<Action>) {
    if !n.range.is_empty() {
        *picked = true;
        actions.push(Action::Select(n.range.clone()));
    }
}

/// The full story of a field: declaration, place, whole value and what a pointer leads to.
fn tip(resp: Response, n: &Node, base: Option<u64>, cut: bool, doc: &Doc) {
    if resp.context_menu_opened() {
        return;
    }
    resp.on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(egui::RichText::new(format!("{} {}", n.ty, n.name)).font(mono(11.5)).color(TEXT()));
        let len = plural(n.range.end - n.range.start, "byte", "bytes");
        let place = match base {
            Some(b) => format!("{len} at {:X}, +{:X} in the structure", n.range.start, n.range.start.saturating_sub(b)),
            None => format!("{len} at {:X}", n.range.start),
        };
        ui.label(egui::RichText::new(place).font(theme::ui(11.5)).color(DIM()));
        if cut {
            ui.label(egui::RichText::new(&n.value).font(mono(11.5)).color(TEXT()));
        }
        if let Some(to) = n.target {
            let there = doc.va(to).and_then(|va| doc.image.as_ref()?.locate(va)).unwrap_or_else(|| format!("{to:X}"));
            ui.label(egui::RichText::new(format!("Leads to {there}")).font(theme::ui(11.5)).color(LINK()));
        }
    });
}

pub(crate) fn caret(ui: &Ui, c: egui::Pos2, open: f32, color: egui::Color32) {
    let rot = egui::emath::Rot2::from_angle(open * std::f32::consts::FRAC_PI_2);
    let p = [vec2(-1.5, -3.0), vec2(1.5, 0.0), vec2(-1.5, 3.0)].map(|v| c + rot * v);
    ui.painter().line(p.to_vec(), Stroke::new(1.3, color));
}

struct Row<'a> {
    depth: usize,
    path: u64,
    node: &'a Node,
    open: bool,
}

/// Whether the line of a node says less than the lines below it would. That of a few numbers has them all.
fn worth_opening(n: &Node) -> bool {
    let numbers = n.children.iter().all(|c| c.children.is_empty() && c.name.starts_with('['));
    n.children.len() <= OPEN_LIMIT && (!numbers || n.value.is_empty() || n.value.ends_with('…'))
}

/// Visible nodes in order.
fn flatten<'a>(nodes: &'a [Node], depth: usize, parent: u64, flipped: &HashSet<u64>, out: &mut Vec<Row<'a>>) {
    for (i, node) in nodes.iter().enumerate() {
        let path = egui::util::hash((parent, i));
        let open = worth_opening(node) != flipped.contains(&path);
        out.push(Row { depth, path, node, open });
        if open {
            flatten(&node.children, depth + 1, path, flipped, out);
        }
    }
}

// ------------------------------------------------------------ Editing a value

/// A field's type, and its bits if it is a bitfield.
pub(crate) type FieldType = (Type, Option<(u8, u8)>);

/// Find the declaration a node was read from.
fn field_of(types: &Types, ty: &Type, base: u64, n: &Node, depth: usize) -> Option<FieldType> {
    if depth > 24 {
        return None;
    }
    let inside = |r: &Range<u64>| r.start <= n.range.start && r.end >= n.range.end;
    match types.strip(ty) {
        Type::Named(name) => match &types.get(name)?.kind {
            Kind::Struct(f) | Kind::Union(f) => f.iter().find_map(|f| {
                let at = base + f.offset as u64;
                let r = at..at + types.size_of(&f.ty);
                if r == n.range && *f.name == *n.name {
                    return Some((f.ty.clone(), f.bits));
                }
                inside(&r).then(|| field_of(types, &f.ty, at, n, depth + 1)).flatten()
            }),
            _ => (n.range == (base..base + types.size_of(ty))).then(|| (ty.clone(), None)),
        },
        Type::Array(t, _) => {
            let size = types.size_of(t).max(1);
            let at = base + n.range.start.checked_sub(base)? / size * size;
            let r = at..at + size;
            let leaf = !matches!(types.strip(t), Type::Array(..)) && !matches!(types.strip(t), Type::Named(n) if matches!(types.get(n).map(|d| &d.kind), Some(Kind::Struct(_) | Kind::Union(_))));
            if r == n.range && leaf { Some(((**t).clone(), None)) } else { inside(&r).then(|| field_of(types, t, at, n, depth + 1)).flatten() }
        }
        _ => (n.range == (base..base + types.size_of(ty))).then(|| (ty.clone(), None)),
    }
}

/// The value as it can be typed back, or `None` if this kind of value cannot be.
pub(crate) fn spell(doc: &Doc, f: &FieldType, at: u64) -> Option<String> {
    let types = &doc.know.types;
    let n = types.size_of(&f.0) as usize;
    if f.1.is_some() || !(1..=8).contains(&n) || at + n as u64 > doc.len() {
        return None;
    }
    let b = doc.buffer.view().slice(at..at + n as u64);
    let add = |a: u64, x: &u8| a << 8 | *x as u64;
    let v = if doc.little_endian { b.iter().rev().fold(0, add) } else { b.iter().fold(0, add) };
    spelled(types, &f.0, v)
}

/// The same for a value that is not in a document.
pub(crate) fn spelled(types: &Types, ty: &Type, v: u64) -> Option<String> {
    let n = types.size_of(ty) as usize;
    match types.strip(ty) {
        Type::Prim(Prim::Int(_, signed)) => {
            let shift = 64 - 8 * n as u32;
            Some(if *signed { (((v << shift) as i64) >> shift).to_string() } else { v.to_string() })
        }
        Type::Prim(Prim::Hex(_) | Prim::Rva | Prim::FileOffset) | Type::Pointer(_) => Some(format!("0x{v:X}")),
        Type::Prim(Prim::Bool(_)) => Some(if v == 0 { "false" } else { "true" }.into()),
        Type::Prim(Prim::Char(_)) => Some(char::from_u32(v as u32).filter(|c| !c.is_control()).map_or_else(|| v.to_string(), |c| format!("'{c}'"))),
        Type::Named(name) => match &types.get(name)?.kind {
            Kind::Enum { values, .. } => Some(values.iter().find(|x| x.1 == v).map_or(format!("0x{v:X}"), |x| x.0.to_string())),
            _ => None,
        },
        _ => None,
    }
}

/// The same for one of any size and kind, from its bytes in the order of memory. Of a text that is all up to
/// its end, without quotes.
pub(crate) fn spelled_bytes(types: &Types, f: &FieldType, bytes: &[u8]) -> Option<String> {
    let n = types.size_of(&f.0) as usize;
    let raw = |b: &[u8]| b.iter().rev().fold(0, |v, b| v << 8 | *b as u64);
    if n == 0 || bytes.len() != n {
        return None;
    }
    if let Some((from, width)) = f.1 {
        let v = raw(bytes.get(..n.min(8))?) >> from.min(63) & ones(width);
        // Its sign is that of its own highest bit.
        let v = if signed(types, &f.0) && width < 64 && width > 0 && v >> (width - 1) == 1 { v | !ones(width) } else { v };
        return spelled(types, &f.0, if signed(types, &f.0) { v } else { v & ones(8 * n.min(8) as u8) });
    }
    match types.strip(&f.0) {
        Type::Prim(Prim::Float(4)) => Some(format!("{:?}", f32::from_le_bytes(bytes.try_into().ok()?))),
        Type::Prim(Prim::Float(8)) => Some(format!("{:?}", f64::from_le_bytes(bytes.try_into().ok()?))),
        Type::Prim(Prim::Guid) => inspect::decode(inspect::Kind::Guid, bytes, true).map(|x| x.0),
        Type::Prim(Prim::FileTime | Prim::UnixTime(_)) | Type::Offset(..) if n <= 8 => Some(format!("0x{:X}", raw(bytes))),
        Type::Array(t, _) => {
            let Type::Prim(Prim::Char(unit)) = *types.strip(t) else { return None };
            let text = bytes.chunks_exact(unit as usize).map(raw).take_while(|c| *c != 0);
            let text = match unit {
                1 => String::from_utf8(text.map(|c| c as u8).collect()).ok()?,
                2 => String::from_utf16(&text.map(|c| c as u16).collect::<Vec<_>>()).ok()?,
                _ => text.map(|c| char::from_u32(c as u32)).collect::<Option<_>>()?,
            };
            // What cannot be seen in a field cannot be typed back either.
            (!text.chars().any(char::is_control)).then_some(text)
        }
        _ if n <= 8 => spelled(types, &f.0, raw(bytes)),
        _ => None,
    }
}

/// So many bits that are all set.
fn ones(width: u8) -> u64 {
    if width >= 64 { u64::MAX } else { (1 << width) - 1 }
}

fn signed(types: &Types, ty: &Type) -> bool {
    match types.strip(ty) {
        Type::Prim(p) => matches!(p, Prim::Int(_, true) | Prim::Char(1)),
        Type::Named(n) => types.signed(n),
        _ => false,
    }
}

/// The bytes of a text for an array of so many, with an end if there is room for one. What is behind that is
/// left as it is.
fn text(text: &str, unit: u8, room: usize) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = match unit {
        1 => text.bytes().collect(),
        2 => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        _ => text.chars().flat_map(|c| (c as u32).to_le_bytes()).collect(),
    };
    if out.len() > room {
        return Err(format!("There is room for {}", plural(room as u64 / unit as u64, "letter", "letters")));
    }
    out.extend(std::iter::repeat_n(0, (unit as usize).min(room - out.len())));
    Ok(out)
}

/// The bytes of a GUID in one of the ways it is written.
fn guid(text: &str) -> Option<Vec<u8>> {
    let digits: String = text.trim().trim_start_matches('{').trim_end_matches('}').chars().filter(|c| *c != '-').collect();
    let v = u128::from_str_radix(&digits, 16).ok().filter(|_| digits.len() == 32)?.to_be_bytes();
    Some([3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15].map(|i| v[i]).to_vec())
}

/// `hex`: digits that make no decimal number are hexadecimal without saying so.
fn number(s: &str, hex: bool) -> Option<i128> {
    let s = s.trim().replace(['_', ','], "");
    let (neg, digits) = s.strip_prefix('-').map_or((false, &*s), |d| (true, d));
    let v = match digits.strip_prefix("0x").or(digits.strip_prefix("0X")) {
        Some(h) => i128::from_str_radix(h, 16).ok()?,
        None => digits.parse().ok().or_else(|| i128::from_str_radix(digits, 16).ok().filter(|_| hex))?,
    };
    Some(if neg { -v } else { v })
}

/// Bytes for what was typed: a number, for enums the constants' names joined with `|`, or a text, which can be
/// shorter than its array. Of a bitfield they are the bytes around it, with nothing in them but its own bits.
/// `hex` as in `number`.
pub(crate) fn encode(types: &Types, f: &FieldType, text: &str, little: bool, hex: bool) -> Result<Vec<u8>, String> {
    let n = types.size_of(&f.0) as usize;
    let order = |mut b: Vec<u8>| {
        if !little {
            b.reverse();
        }
        b
    };
    match types.strip(&f.0) {
        Type::Prim(Prim::Float(size)) => {
            let typed = text.trim().replace(',', ".");
            let bytes = if *size == 4 { typed.parse::<f32>().map(|v| v.to_le_bytes().to_vec()) } else { typed.parse::<f64>().map(|v| v.to_le_bytes().to_vec()) };
            return bytes.map(order).map_err(|_| "Not a number".into());
        }
        Type::Prim(Prim::Guid) => return guid(text).ok_or_else(|| "Write it like 12345678-1234-1234-1234-123456789ABC".into()),
        Type::Array(t, _) if let Type::Prim(Prim::Char(unit)) = *types.strip(t) => return self::text(text, unit, n),
        _ if !(1..=8).contains(&n) => return Err("Change its fields one by one".into()),
        _ => {}
    }
    let words: &[(Arc<str>, u64)] = match types.strip(&f.0) {
        Type::Named(t) => match types.get(t).map(|d| &d.kind) {
            Some(Kind::Enum { values, .. }) => values,
            _ => &[],
        },
        _ => &[],
    };
    // Names are shown without the part they all start with, so they can be typed that way too,
    // and with the number that is shown behind them.
    let cut = read::shared(words);
    let word = |w: &str| {
        let w = w.trim();
        let bare = w.split_once(" (").filter(|_| !words.is_empty()).map_or(w, |x| x.0);
        let named = words.iter().find(|x| x.0.eq_ignore_ascii_case(bare)).or_else(|| words.iter().find(|x| x.0[cut..].eq_ignore_ascii_case(bare))).map(|x| x.1 as i128);
        let truth = matches!(types.strip(&f.0), Type::Prim(Prim::Bool(_))).then(|| [("true", 1), ("false", 0)].iter().find(|x| x.0.eq_ignore_ascii_case(w)).map(|x| x.1)).flatten();
        let letter = w.strip_prefix('\'').and_then(|w| w.strip_suffix('\'')).and_then(|c| Some(c.parse::<char>().ok()? as i128));
        // A letter by itself is one, but a digit is a number, as those without a letter are shown.
        let mut bare = w.chars().filter(|c| !c.is_ascii_digit() && matches!(types.strip(&f.0), Type::Prim(Prim::Char(_))));
        let letter = letter.or_else(|| bare.next().filter(|_| w.chars().nth(1).is_none()).map(|c| c as i128));
        named.or(truth).or(letter).or_else(|| number(w, hex))
    };
    let wrong = || if !hex && number(text, true).is_some() { format!("Write 0x{} for hexadecimal", text.trim()) } else if words.is_empty() { "Not a number".into() } else { "Not a number or a known name".into() };
    let mut v = 0i128;
    for (i, w) in text.split('|').enumerate() {
        let w = word(w).ok_or_else(wrong)?;
        v = if i == 0 { w } else { v | w };
    }
    let (from, bits) = f.1.map_or((0, 8 * n as u32), |b| (b.0 as u32, (b.1 as u32).clamp(1, 8 * n as u32)));
    let low = if signed(types, &f.0) { -(1i128 << (bits - 1)) } else { 0 };
    if v < low || v >> bits > 0 {
        return Err(format!("Does not fit in {}", if f.1.is_some() { plural(bits as u64, "bit", "bits") } else { plural(n as u64, "byte", "bytes") }));
    }
    let v = (v as u64 & ones(bits as u8)).checked_shl(from).unwrap_or(0);
    Ok(order(v.to_le_bytes()[..n].to_vec()))
}

fn value_id() -> Id {
    panes::id("types-value")
}

/// Open the value field with everything selected. Each view has an `id` of its own for it, since two of
/// them can be open.
pub(crate) fn begin(ui: &Ui, id: Id, text: &str) {
    let mut st = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::select_all_str(text)));
    TextEdit::store_state(ui.ctx(), id, st);
    ui.memory_mut(|m| m.request_focus(id));
}

pub(crate) enum Edit {
    Open,
    Cancel,
    Write(Vec<u8>),
}

/// `hex` as in `number`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn edit_value(ui: &mut Ui, id: Id, slot: Rect, text: &mut String, types: &Types, f: &FieldType, little: bool, hex: bool) -> Edit {
    let bytes = encode(types, f, text, little, hex);
    let error = bytes.as_ref().err().filter(|_| !text.trim().is_empty());
    if error.is_some() {
        ui.painter().rect_stroke(slot, 5.0, Stroke::new(1.0, ERROR()), StrokeKind::Inside);
    } else {
        accent_outline(ui.painter(), slot, 5.0, 1.0, BG());
    }
    let inner = slot.shrink2(vec2(7.0, 0.0));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    let resp = child.add(TextEdit::singleline(text).id(id).font(mono(11.5)).text_color(TEXT()).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).align(Align2::LEFT_CENTER).desired_width(inner.width()));
    if let Some(e) = error {
        resp.show_tooltip_text(egui::RichText::new(e).color(ERROR()));
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        Edit::Cancel
    } else if submitted(ui, &resp) {
        match bytes {
            Ok(b) => Edit::Write(b),
            // Keep the field open on the mistake instead of throwing the input away.
            Err(_) => {
                resp.request_focus();
                Edit::Open
            }
        }
    } else if resp.lost_focus() {
        Edit::Cancel
    } else {
        Edit::Open
    }
}

// --------------------------------------------------------------- Your types

const EXAMPLE: &str = "struct Player {\n    int health;\n    WCHAR name[16];\n    Player *next;\n};\n";
#[derive(Clone, Default)]
struct Draft {
    text: String,
    /// The declarations as they were seen last, and as they were sent last from here. Only what is
    /// neither comes from somebody else.
    seen: Option<String>,
    sent: Option<String>,
    /// Name and size of the types that were read last without a mistake, and whether they are classes.
    list: Arc<Vec<(Arc<str>, u32, bool)>>,
    list_for: Option<u64>,
}

pub(crate) fn yours(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    let key = panes::id(("types-draft", doc.id));
    let mut d: Draft = ui.data(|m| m.get_temp(key)).unwrap_or_default();
    let source = Some(&doc.project.source);
    if d.seen.as_ref() != source {
        if d.sent.as_ref() != source {
            d.text.clone_from(&doc.project.source);
            d.sent = None;
        }
        d.seen = source.cloned();
    }
    // Until they are read again, what was wrong may be right by now.
    let error = if doc.describing() { String::new() } else { doc.know.error.clone() };
    let (line, message) = template::located(&error);

    note(ui, "The same types are in Classes, where they can be drawn over memory", FAINT());
    if doc.narrow.pending() {
        links(ui, |ui| doc.narrow.page |= link(ui, making::TITLE, true).on_hover_text("It waits to be kept or dropped").clicked());
    }
    ui.add_space(4.0);
    let id = panes::id(("types-source", doc.id));
    let mut changed = template::editor(ui, id, &mut d.text, "Your types", EXAMPLE, line, !error.is_empty()).changed();
    if error.is_empty() && d.list_for != Some(doc.revision) {
        let own = doc.know.types.libs.iter().find(|l| l.name == "Yours");
        d.list = Arc::new(own.map(|l| l.defs.iter().map(|t| (t.name.clone(), t.size, is_class(t))).collect()).unwrap_or_default());
        d.list_for = Some(doc.revision);
    }

    if d.text.trim().is_empty() {
        ui.add_space(4.0);
        note(ui, "Paste or write C structs. They are remembered for this file, and can be used wherever the built-in types can.", FAINT());
        links(ui, |ui| {
            if link(ui, "Start with an example", true).clicked() {
                d.text = EXAMPLE.into();
                changed = true;
            }
        });
    } else if !error.is_empty() {
        ui.add_space(4.0);
        note(ui, &match line {
            Some(n) => format!("Line {n}: {message}"),
            None => capital(message),
        }, ERROR());
    }

    let list = d.list.clone();
    if !list.is_empty() && !d.text.trim().is_empty() {
        heading(ui, "Use at the cursor", |ui| {
            text_right(ui, ui.max_rect().right_center(), &commas(list.len() as u64), theme::ui(11.0), FAINT());
        });
        if !error.is_empty() {
            ui.multiply_opacity(0.45);
        }
        let at = doc.selected().start;
        super::common::list(ui, "own", 28.0, list.len(), None, |ui, i| {
            let (name, size, class) = &list[i];
            let (rect, resp) = named_row(ui, 28.0, false, &format!("Use {name}"));
            let y = rect.center().y;
            let side = Rect::from_center_size(pos2(rect.right() - PAD - 8.0, y), vec2(24.0, 24.0));
            let edge = text_right(ui, pos2(side.left() - 2.0, y), &plural(*size as u64, "byte", "bytes"), theme::ui(11.0), FAINT());
            text_at(ui, pos2(rect.left() + PAD, y), name, mono(12.0), TEXT(), edge - rect.left() - PAD - 8.0);
            if *size > 0 {
                span(&resp, at..(at + *size as u64).min(doc.len()), &mut doc.view);
            }
            if resp.clicked() {
                actions.push(Action::SetType(at, name.to_string(), String::new()));
                turn(ui.ctx(), View::Cursor);
            }
            resp.on_hover_text(format!("Read the bytes at {at:X} as {name}"));
            if *class && icon_button(&mut ui.new_child(UiBuilder::new().max_rect(side)), ph::CUBE, &format!("Open {name} in Classes"), 24.0).clicked() {
                actions.push(Action::Classes(Go::Of(name.to_string())));
            }
        });
    }
    // At once, so that nobody who changes a class works on an older text. They are read after a pause.
    if changed {
        d.sent = Some(d.text.clone());
        actions.push(Action::SetSource(d.text.clone()));
    }
    ui.data_mut(|m| m.insert_temp(key, d));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::types::{Def, Field, TypeLib};

    fn types() -> Types {
        let mut l = TypeLib::new("Win32", 8);
        let f = |name: &str, ty, offset, bits| Field { name: name.into(), ty, offset, bits };
        let values = vec![(Arc::from("READ"), 1), (Arc::from("WRITE"), 2)];
        l.insert(Def { name: "ACCESS".into(), kind: Kind::Enum { flags: true, values }, size: 2, align: 2 });
        let inner = vec![f("x", Type::Prim(Prim::Int(2, true)), 0, None), f("access", Type::Named("ACCESS".into()), 2, None)];
        l.insert(Def { name: "INNER".into(), kind: Kind::Struct(inner), size: 4, align: 2 });
        let outer = vec![f("", Type::Named("INNER".into()), 0, None), f("low", Type::Prim(Prim::Hex(4)), 4, Some((0, 3))), f("list", Type::Array(Box::new(Type::Named("INNER".into())), 3), 8, None)];
        l.insert(Def { name: "OUTER".into(), kind: Kind::Struct(outer), size: 20, align: 4 });
        Types { libs: vec![Arc::new(l)] }
    }

    fn node(name: &str, range: Range<u64>) -> Node {
        Node { name: name.into(), range, ..Default::default() }
    }

    #[test]
    fn fields_are_found_through_nesting() {
        let t = types();
        let outer = Type::Named("OUTER".into());
        let f = |n: &Node| field_of(&t, &outer, 0x100, n, 0);
        assert_eq!(f(&node("x", 0x100..0x102)), Some((Type::Prim(Prim::Int(2, true)), None)), "through an anonymous struct");
        assert_eq!(f(&node("access", 0x10E..0x110)), Some((Type::Named("ACCESS".into()), None)), "in an array element");
        assert_eq!(f(&node("low", 0x104..0x108)).unwrap().1, Some((0, 3)));
        assert_eq!(f(&node("list", 0x108..0x114)).unwrap().0, Type::Array(Box::new(Type::Named("INNER".into())), 3));
        assert_eq!(f(&node("nope", 0x100..0x101)), None);
    }

    #[test]
    fn values_are_checked_and_encoded() {
        let t = types();
        let e = |ty: Type, s: &str, le| encode(&t, &(ty, None), s, le, true);
        let i16_ = Type::Prim(Prim::Int(2, true));
        assert_eq!(e(i16_.clone(), "-2", true), Ok(vec![0xFE, 0xFF]));
        assert_eq!(e(i16_.clone(), "0x1234", false), Ok(vec![0x12, 0x34]));
        assert_eq!(e(i16_.clone(), "-32769", true).unwrap_err(), "Does not fit in 2 bytes");
        assert_eq!(e(i16_, "65536", true).unwrap_err(), "Does not fit in 2 bytes");
        assert_eq!(e(Type::Named("ACCESS".into()), "read | WRITE", true), Ok(vec![3, 0]));
        assert_eq!(e(Type::Named("ACCESS".into()), "fly", true).unwrap_err(), "Not a number or a known name");
        assert_eq!(e(Type::Pointer(Box::new(Type::Prim(Prim::Void))), "0x140001000", true), Ok(vec![0, 0x10, 0, 0x40, 1, 0, 0, 0]));
        assert_eq!(e(Type::Prim(Prim::Hex(1)), "-1", true).unwrap_err(), "Does not fit in 1 byte");
        assert_eq!(e(Type::Prim(Prim::Bool(1)), "TRUE", true), Ok(vec![1]));
    }

    /// What is shown to be typed over gives the same bytes when nothing is changed.
    #[test]
    fn all_kinds_can_be_typed_back() {
        let t = types();
        let array = |unit, n| Type::Array(Box::new(Type::Prim(Prim::Char(unit))), n);
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let there = [
            (Type::Prim(Prim::Float(4)), 1.5f32.to_le_bytes().to_vec(), "1.5"),
            (Type::Prim(Prim::Float(4)), 0.1f32.to_le_bytes().to_vec(), "0.1"),
            (Type::Prim(Prim::Float(8)), (-1e300f64).to_le_bytes().to_vec(), "-1e300"),
            (Type::Prim(Prim::Float(4)), f32::INFINITY.to_le_bytes().to_vec(), "inf"),
            (Type::Prim(Prim::Guid), vec![0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x56, 1, 2, 3, 4, 5, 6, 7, 8], "12345678-1234-5678-0102-030405060708"),
            (Type::Prim(Prim::Int(2, true)), vec![0xFE, 0xFF], "-2"),
            (Type::Prim(Prim::FileTime), 0x1D0_0000_0000_0000u64.to_le_bytes().to_vec(), "0x1D0000000000000"),
            (Type::Named("ACCESS".into()), vec![2, 0], "WRITE"),
            (array(1, 4), b"abcd".to_vec(), "abcd"),
            (array(1, 4), b"ab\0".to_vec(), "ab"),
            (array(2, 4), utf16("ß7\0"), "ß7"),
        ];
        for (ty, mut bytes, text) in there {
            let f = (ty, None);
            assert_eq!(encode(&t, &f, text, true, false), Ok(bytes.clone()), "{text}");
            // What is behind the end of a text is nobody's.
            bytes.resize(t.size_of(&f.0) as usize, 7);
            assert_eq!(spelled_bytes(&t, &f, &bytes).as_deref(), Some(text));
        }
        assert_eq!(encode(&t, &(array(1, 4), None), "abcde", true, false).unwrap_err(), "There is room for 4 letters");
        assert_eq!(encode(&t, &(array(1, 4), None), "", true, false), Ok(vec![0]));
        assert_eq!(encode(&t, &(Type::Prim(Prim::Float(4)), None), "1,5", false, false), Ok(1.5f32.to_be_bytes().to_vec()));
        assert_eq!(encode(&t, &(Type::Prim(Prim::Float(4)), None), "x", true, false).unwrap_err(), "Not a number");
        assert!(encode(&t, &(Type::Prim(Prim::Guid), None), "1234", true, false).is_err() && encode(&t, &(Type::Named("OUTER".into()), None), "1", true, false).is_err());
        assert_eq!([spelled_bytes(&t, &(array(1, 2), None), b"\n\0"), spelled_bytes(&t, &(Type::Named("OUTER".into()), None), &[0; 20]), spelled_bytes(&t, &(Type::Prim(Prim::Float(4)), None), &[0; 3])], [None, None, None]);
    }

    #[test]
    fn bitfields_have_only_their_own_bits() {
        let t = types();
        let of = |ty: Prim, from, width| (Type::Prim(ty), Some((from, width)));
        let (count, sign) = (of(Prim::Int(4, false), 3, 5), of(Prim::Int(4, true), 4, 4));
        assert_eq!(spelled_bytes(&t, &count, &[0b1010_1111, 1, 2, 3]).as_deref(), Some("21"));
        assert_eq!(encode(&t, &count, "21", true, false), Ok(vec![0b1010_1000, 0, 0, 0]));
        assert_eq!(encode(&t, &count, "32", true, false).unwrap_err(), "Does not fit in 5 bits");
        assert_eq!(spelled_bytes(&t, &sign, &[0xEF, 0, 0, 0]).as_deref(), Some("-2"));
        assert_eq!(encode(&t, &sign, "-2", true, false), Ok(vec![0xE0, 0, 0, 0]));
    }

    #[test]
    fn letters_and_digits_mean_what_they_look_like() {
        let t = types();
        let e = |ty: Prim, s: &str, hex| encode(&t, &(Type::Prim(ty), None), s, true, hex);
        for (typed, byte) in [("C", b'C'), ("'C'", b'C'), ("7", 7), ("'7'", b'7'), ("0x41", b'A'), ("-1", 0xFF)] {
            assert_eq!(e(Prim::Char(1), typed, false), Ok(vec![byte]), "{typed}");
        }
        assert_eq!(e(Prim::Char(4), "ß", false), Ok(vec![0xDF, 0, 0, 0]));
        // Among decimal numbers `1A` is a slip, where bytes are shown it is one.
        assert_eq!(e(Prim::Int(4, true), "1A", false).unwrap_err(), "Write 0x1A for hexadecimal");
        assert_eq!(e(Prim::Int(4, true), "0x1A", false), Ok(vec![0x1A, 0, 0, 0]));
        assert_eq!(e(Prim::Int(4, true), "1A", true), Ok(vec![0x1A, 0, 0, 0]));
        assert_eq!(e(Prim::Int(4, true), "x", false).unwrap_err(), "Not a number");
    }
}
