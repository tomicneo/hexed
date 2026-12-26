//! What is drawn of it: the line under numbers that lead somewhere, the card that says where, the
//! trail below the bytes, and what a number without a type may mean.
use super::{Hop, Key, Place, counting, field_type, in_code, key, label, module_of, stem};
use crate::{
    re::{
        links::{self, From, Link},
        types::{Anchor, Type, read},
    },
    ui::{
        commands::{self, Cmd},
        doc::{Action, Doc},
        panes::{self, zoom},
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Popup, Rect, Role, Sense, Stroke, Ui, WidgetInfo, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use std::{ops::Range, sync::Arc};

/// Height of the trail below the bytes, and of a reading in the inspector.
const STRIP: f32 = 30.0;
const ROW: f32 = 40.0;
/// Readings of one number that are worth showing, and how sure they have to be.
const WAYS: usize = 3;
const SENSIBLE: f32 = 0.3;

/// Numbers that lead somewhere, each with whether it has a line of its own.
type Lines = Arc<[(Range<u64>, bool)]>;

/// What was worked out for the last frame and holds until something changes.
#[derive(Default)]
pub struct Seen {
    lines: Option<(Key, u64, Lines)>,
    card: Option<(Key, u64, Option<Arc<Card>>)>,
}

/// The numbers among the visible bytes that certainly lead somewhere, and which of them say so by
/// themselves. Where one after the other does, with less than 16 bytes between it and the next, the first
/// that is seen of each table is enough, and where the cursor or the pointer is. In code only the latter
/// do, as the listing is there for the rest.
pub fn underlined(doc: &mut Doc, visible: &Range<u64>) -> Lines {
    const MANY: usize = 8;
    const APART: u64 = 16;
    let now = key(doc, visible.start);
    if let Some((_, _, l)) = doc.trail.here.seen.lines.as_ref().filter(|l| (l.0, l.1) == (now, visible.end)) {
        return l.clone();
    }
    // As far beyond the edges as it takes to see that there are many, or lines would come and go with them.
    let beyond = MANY as u64 * (APART + 8);
    let all = links::within(&doc.links(), visible.start.saturating_sub(beyond)..visible.end + beyond);
    let table = |r: &Range<u64>| doc.know.marks.at(r.start).into_iter().rfind(|m| matches!(doc.know.types.strip(&m.ty), Type::Array(..))).map(|m| m.range.start);
    let mut lines = vec![];
    for run in all.chunk_by(|a, b| b.start < a.end + APART) {
        let (few, mut last) = (run.len() <= MANY, None);
        for r in run.iter().filter(|r| overlaps(r, visible)) {
            let first = few || last.replace(table(r)) != Some(table(r));
            lines.push((r.clone(), first && !in_code(doc, r.start)));
        }
    }
    let lines: Lines = lines.into();
    doc.trail.here.seen.lines = Some((now, visible.end, lines.clone()));
    lines
}

// ---------------------------------------------------------------- The card

struct Card {
    say: LayoutJob,
    /// The first few of what lies there.
    rows: Vec<(String, String)>,
    why: String,
}

/// What a number counts from, after the words "from the".
fn counted_from(doc: &Doc, l: &Link) -> Option<String> {
    Some(match &l.from {
        From::Anchor(Anchor::Address) => return None,
        From::Anchor(Anchor::Module) => match module_of(doc, Place::Address(l.base)) {
            Some((name, _)) => format!("base of {}", stem(&name)),
            None => "base of the module".into(),
        },
        From::Anchor(Anchor::File) => "start of the file".into(),
        From::Anchor(Anchor::Itself) => "number itself".into(),
        From::Anchor(Anchor::Table) => "start of the table".into(),
        From::Anchor(Anchor::Root) => "start of the directory".into(),
        From::Anchor(Anchor::Struct) => "start of the structure".into(),
        From::Index(_) => "first function".into(),
        From::Place if doc.trail.base.map(|b| Place::of(doc, b).value()) == Some(l.base) => "place you count from".into(),
        From::Place if l.why.contains("instruction") => "end of the instruction".into(),
        From::Place => format!("place {:X}", l.base),
    })
}

fn raw(doc: &Doc, l: &Link) -> u64 {
    links::uint(&doc.links(), l.at.start, l.at.end - l.at.start).unwrap_or(0)
}

/// What lies where a link leads. Never empty.
fn lands(doc: &Doc, l: &Link) -> String {
    if !l.say.is_empty() {
        return l.say.clone();
    }
    let there = l.target.and_then(|t| doc.va(t)).and_then(|va| doc.image.as_ref()?.locate(va));
    there.or(l.target.map(|t| format!("{t:X}"))).unwrap_or_else(|| "nothing in here".into())
}

fn make(doc: &Doc, at: u64) -> Option<Card> {
    let input = doc.links();
    let l = links::at(&input, at).into_iter().next().filter(|l| l.sure >= links::CERTAIN && l.target.is_some())?;
    let mut say = LayoutJob::default();
    let mut add = |text: &str, font: FontId, color: Color32| say.append(text, 0.0, TextFormat::simple(font, color));
    add(&label(doc, &l, l.target, None), mono(12.0), TEXT());
    add("  ·  ", theme::ui(12.0), FAINT());
    add(&format!("{:X}", raw(doc, &l)), mono(12.0), LINK());
    if let Some(from) = counted_from(doc, &l) {
        add(&format!(" from the {from}"), theme::ui(12.0), DIM());
    }
    add("  →  ", theme::ui(12.0), FAINT());
    add(&lands(doc, &l), theme::ui(12.0), TEXT());
    let table = l.target.and_then(|t| Some((t, links::table(&input, t)?))).filter(|(t, table)| table.range.start == *t || matches!(table.beside, Some(links::Beside::List(_)))).map(|t| t.1);
    let mut rows = vec![];
    if let Some(t) = &table {
        for i in 0..t.count.min(4) {
            let Some(r) = t.row(&input, i) else { break };
            let mut cells = r.cells.into_iter().map(|c| c.text).filter(|c| !c.is_empty());
            // Where an entry leads is worth more than its value.
            let first = if t.heads()[0] == "Value" { cells.nth(1) } else { cells.next() };
            rows.push((if t.before { String::new() } else { i.to_string() }, first.unwrap_or_default()));
        }
    }
    // A field that says so itself needs no reason.
    let why = if field_type(doc, l.at.start).is_some_and(|t| !matches!(t, Type::Prim(_))) { String::new() } else { l.why };
    Some(Card { say, rows, why })
}

/// Whether the card about the byte at `at` is one about a number that leads somewhere, and draws that.
/// Without `ui` it only says so.
pub fn card(ui: Option<&mut Ui>, doc: &mut Doc, at: u64) -> bool {
    let now = key(doc, at);
    if doc.trail.here.seen.card.as_ref().is_none_or(|c| (c.0, c.1) != (now, version())) {
        let c = make(doc, at).map(Arc::new);
        doc.trail.here.seen.card = Some((now, version(), c));
    }
    let Some(c) = doc.trail.here.seen.card.as_ref().and_then(|c| c.2.clone()) else { return false };
    let Some(ui) = ui else { return true };
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.set_max_width(440.0);
    let mut say = c.say.clone();
    say.wrap.max_width = 430.0;
    let line = |ui: &mut Ui, job: LayoutJob| {
        let g = ui.painter().layout_job(job);
        let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, g.text()));
        ui.painter().galley(r.min, g, TEXT());
    };
    line(ui, say);
    if !c.rows.is_empty() {
        ui.add_space(3.0);
        for (i, text) in &c.rows {
            let (r, _) = ui.allocate_exact_size(vec2(300.0, 17.0), Sense::hover());
            text_right(ui, pos2(r.left() + 16.0, r.center().y), i, theme::ui(11.0), FAINT());
            text_at(ui, pos2(r.left() + if i.is_empty() { 0.0 } else { 26.0 }, r.center().y), text, mono(11.5), mix(DIM(), TEXT(), 0.5), 270.0);
        }
        ui.add_space(2.0);
    }
    let font = theme::ui(11.0);
    let foot = [c.why.clone(), "Ctrl+click goes there".into()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ");
    line(ui, LayoutJob::simple(foot, font, FAINT(), 430.0));
    true
}

// ---------------------------------------------------------------- Below the bytes

/// The trail, where the cursor is on one, or a module that was found around it. Takes room only then,
/// and gives what is left for the bytes.
pub fn strip(ui: &mut Ui, rect: Rect, doc: &Doc, actions: &mut Vec<Action>) -> Rect {
    let trail = super::parts(doc);
    let offer = super::found::offer(doc).filter(|_| trail.is_none());
    if trail.is_none() && offer.is_none() || rect.height() < 4.0 * STRIP {
        return rect;
    }
    let (above, bar) = rect.split_top_bottom_at_y((rect.bottom() - STRIP).round());
    let y = bar.center().y;
    ui.painter().hline(bar.x_range(), bar.top(), Stroke::new(1.0, LINE()));
    let id = panes::id("trail");
    if let Some((text, hop)) = offer {
        let take = act(ui, id.with("take"), pos2(bar.right() - 14.0, y), "Take it as one", actions, Action::Trail(hop));
        text_at(ui, pos2(bar.left() + 20.0, y), &text, theme::ui(12.0), DIM(), take - bar.left() - 36.0);
        return above;
    }
    let Some((mut parts, here)) = trail else { return above };
    let steps = &doc.trail.here.walk.steps;
    let guess = |n: Option<usize>| Some(format!("Only a guess. {}", steps.get(n?.checked_sub(1)?)?.guess.as_ref()?));
    parts.iter_mut().filter(|p| guess(p.1).is_some()).for_each(|p| p.0.push('?'));
    let mut right = bar.right() - 12.0;
    let mut button = |ui: &mut Ui, glyph: &str, name: &str| {
        right -= 24.0;
        let r = Rect::from_center_size(pos2(right + 12.0, y), vec2(22.0, 22.0));
        let resp = ui.interact(r, id.with(glyph), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        if resp.hovered() {
            ui.painter().rect_filled(r, 6.0, HOVER());
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon(13.0), if resp.hovered() { TEXT() } else { FAINT() });
        resp
    };
    if button(ui, ph::SQUARE_SPLIT_HORIZONTAL, "Show the other end beside this").on_hover_text("Show the other end beside this").clicked() {
        actions.push(Action::Panes(panes::Do::Leads));
    }
    if button(ui, ph::BINOCULARS, "Watch this trail").on_hover_text("Watch this trail: it is read again at every stop, also after a restart").clicked() {
        actions.push(Action::Trail(Hop::Keep));
    }
    let copy = button(ui, ph::COPY, "Copy this trail");
    zoom::steady(ui.ctx(), || {
        Popup::menu(&copy).show(|ui| {
            ui.set_width(210.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            for (glyph, name, hop) in [(ph::BRACKETS_SQUARE, "Copy as an expression", Hop::CopyExpression), (ph::CODE, "Copy as C", Hop::CopyC)] {
                if menu_item(ui, glyph, name, "") {
                    actions.push(Action::Trail(hop));
                }
            }
        })
    });
    copy.on_hover_text("Copy this trail");

    // What does not fit goes from the front, since the end is where one is.
    const GAP: f32 = 18.0;
    let font = theme::ui(12.0);
    let width = |s: &str| ui.painter().layout_no_wrap(s.into(), font.clone(), TEXT()).size().x.min(220.0);
    let widths: Vec<f32> = parts.iter().map(|p| width(&p.0)).collect();
    let (left, room) = (bar.left() + 20.0, right - bar.left() - 36.0);
    let mut first = 0;
    while first + 1 < parts.len() && widths[first..].iter().map(|w| w + GAP).sum::<f32>() > room {
        first += 1;
    }
    let mut x = left;
    if first > 0 {
        x = text_at(ui, pos2(x, y), "…", font.clone(), FAINT(), GAP) + 6.0;
    }
    for (i, (name, n)) in parts.iter().enumerate().skip(first) {
        if i > first {
            ui.painter().text(pos2(x + GAP / 2.0, y), Align2::CENTER_CENTER, ph::CARET_RIGHT, icon(9.0), FAINT());
            x += GAP;
        }
        let r = Rect::from_min_max(pos2(x - 4.0, bar.top() + 3.0), pos2(x + widths[i] + 4.0, bar.bottom() - 3.0));
        let to = n.map(|n| Action::Trail(Hop::Step(n))).or_else(|| super::root(doc).map(Action::Goto));
        let resp = ui.interact(r, id.with(("part", i)), if to.is_some() { Sense::click() } else { Sense::hover() });
        let resp = if to.is_some() { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
        let resp = match guess(*n) {
            Some(why) => resp.on_hover_text(why),
            None => resp,
        };
        resp.widget_info(|| WidgetInfo::selected(Role::Link, true, *n == Some(here), format!("Trail: {name}")));
        let color = if resp.hovered() && to.is_some() { TEXT() } else if *n == Some(here) { LINK() } else if n.is_some_and(|n| n > here) { FAINT() } else { DIM() };
        x = text_at(ui, pos2(x, y), name, font.clone(), color, widths[i] + 1.0);
        if resp.clicked() {
            actions.extend(to);
        }
    }
    // What is there, where the trail ends, or why anybody would think that it leads there.
    let say = here.checked_sub(1).filter(|_| Some(here) == parts[parts.len() - 1].1).and_then(|n| steps.get(n)).map(|s| guess(Some(here)).unwrap_or_else(|| s.say.clone())).unwrap_or_default();
    if !say.is_empty() && say != parts[parts.len() - 1].0 && left + room - x > 60.0 {
        text_at(ui, pos2(x + 14.0, y), &say, theme::ui(11.5), FAINT(), left + room - x - 14.0);
    }
    above
}

/// A word that does something, right-aligned at `at`. Gives its left end.
fn act(ui: &Ui, id: egui::Id, at: egui::Pos2, name: &str, actions: &mut Vec<Action>, a: Action) -> f32 {
    let g = ui.painter().layout_no_wrap(name.into(), medium(11.5), TEXT());
    let r = Align2::RIGHT_CENTER.anchor_size(at, g.size());
    let resp = ui.interact(r.expand2(vec2(5.0, 5.0)), id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    ui.painter().galley_with_override_text_color(r.min, g, if resp.hovered() { TEXT() } else { LINK() });
    if resp.clicked() {
        actions.push(a);
    }
    r.left()
}

// ---------------------------------------------------------------- The left column

/// The heading of the left column, which says what is counted from and changes it.
pub fn columns(ui: &mut Ui, rect: Rect, doc: &Doc, show_va: bool, actions: &mut Vec<Action>) {
    let counting = counting(doc);
    let live = doc.live.is_some();
    let addresses = show_va && doc.image.is_some();
    let title = match &counting {
        Some(c) => format!("{} +", c.name),
        None if addresses => "address".into(),
        None => "offset".into(),
    };
    let r = rect.with_min_x(rect.left() - 6.0);
    let resp = ui.interact(r.shrink2(vec2(0.0, 4.0)), panes::id(("counted-from", doc.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Counted from: {title}")));
    let color = if resp.hovered() { TEXT() } else if counting.is_some() { LINK() } else { FAINT() };
    text_at(ui, rect.left_center(), &title, theme::ui(11.0), color, rect.width());
    zoom::steady(ui.ctx(), || {
        Popup::menu(&resp).show(|ui| {
            ui.set_width(250.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            let tick = |on: bool| if on { ph::CHECK } else { "" };
            // Some have a single letter instead.
            let single = |c: Cmd| ('!'..='~').find(|&k| commands::single(k) == Some(c)).map_or(String::new(), |k| k.to_uppercase().to_string());
            let keys = |c: Cmd| commands::all().into_iter().find(|d| d.cmd == c).map(|d| d.keys()).filter(|k| !k.is_empty()).unwrap_or_else(|| single(c));
            for (name, va) in [("Offset in the file", false), ("Address", true)] {
                // Memory has no other, and without a map there are none.
                if if va { doc.image.is_none() } else { live } {
                    continue;
                }
                let on = addresses == va || live;
                if menu_item(ui, tick(on && counting.is_none()), name, &if on { String::new() } else { keys(Cmd::ToggleGutter) }) {
                    actions.push(Action::Base(None));
                    if !on {
                        actions.push(Action::Run(Cmd::ToggleGutter));
                    }
                }
            }
            let at = doc.view.cursor;
            if let Some((name, m)) = module_of(doc, Place::of(doc, at))
                && let Some(start) = doc.image.as_ref().and_then(|i| i.va_to_offset(m.start))
            {
                let on = doc.trail.base == Some(start);
                if menu_item(ui, tick(on), &format!("From the start of {}", stem(&name)), "") && !on {
                    actions.push(Action::Base(Some(start)));
                }
            }
            let picked = counting.as_ref().filter(|c| c.module.is_none());
            if let Some(c) = picked {
                menu_item(ui, ph::CHECK, &format!("From {}", c.name), "");
            }
            if doc.trail.base != Some(at) && menu_item(ui, "", "From the cursor", &keys(Cmd::CountFromHere)) {
                actions.push(Action::Base(Some(at)));
            }
        })
    });
    resp.on_hover_text("What this column counts from");
}

// ---------------------------------------------------------------- What a number may mean

/// The readings of a number that no type speaks for, best first.
fn readings(doc: &Doc) -> Vec<Link> {
    let all = links::at(&doc.links(), doc.newest().0);
    if all.first().is_none_or(|l| l.sure >= links::CERTAIN) {
        return vec![];
    }
    all.into_iter().filter(|l| l.sure >= SENSIBLE && l.target.is_some()).take(WAYS).collect()
}

/// The room that `ways` wants.
pub fn ways_height(doc: &Doc) -> f32 {
    match readings(doc).len() {
        0 => 0.0,
        n => 30.0 + n as f32 * ROW + 6.0,
    }
}

/// One quiet row for each sensible base: `kernel32 + A85B0 → "AddAtomA"`. A click goes there.
pub fn ways(ui: &mut Ui, rect: Rect, doc: &mut Doc, actions: &mut Vec<Action>) {
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut ui;
    ui.spacing_mut().item_spacing.y = 0.0;
    hline(ui);
    let (head, _) = ui.allocate_exact_size(vec2(rect.width(), 28.0), Sense::hover());
    text_at(ui, pos2(head.left() + 8.0, head.center().y + 1.0), "May lead to", medium(11.5), FAINT(), head.width());
    for (i, l) in readings(doc).into_iter().enumerate() {
        let from = match &l.from {
            From::Anchor(Anchor::Address) => None,
            From::Anchor(Anchor::Module) => module_of(doc, Place::Address(l.base)).map(|m| stem(&m.0)),
            From::Anchor(Anchor::File) => Some("file".into()),
            From::Anchor(Anchor::Itself) => Some("here".into()),
            _ => counting(doc).map(|c| c.name),
        };
        let number = format!("{:X}", raw(doc, &l));
        let sum = from.map_or(number.clone(), |f| format!("{f} + {number}"));
        let there = lands(doc, &l);
        let (r, resp) = ui.allocate_exact_size(vec2(rect.width(), ROW), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("{sum} leads to {there}")));
        // The word in the row is one of its own.
        let over = ui.rect_contains_pointer(r);
        if over {
            ui.painter().rect_filled(r, 6.0, HOVER());
            doc.view.highlight = Some(l.at.clone());
        }
        let (a, b, x) = (r.top() + 13.0, r.top() + 28.0, r.left() + 8.0);
        let end = text_at(ui, pos2(x, a), &sum, mono(11.5), if over { TEXT() } else { mix(DIM(), TEXT(), 0.4) }, r.width() * 0.55);
        let end = text_at(ui, pos2(end + 8.0, a), "→", theme::ui(12.0), FAINT(), 20.0);
        text_at(ui, pos2(end + 8.0, a), &there, theme::ui(12.0), LINK(), r.right() - end - 16.0);
        let mut edge = r.right() - 8.0;
        if let Some(ty) = l.ty.as_ref().filter(|_| over) {
            edge = act(ui, panes::id(("way", i)), pos2(edge, b), "Always read it like this", actions, Action::SetType(l.at.start, read::name(ty), String::new())) - 10.0;
        }
        text_at(ui, pos2(x, b), &l.why, theme::ui(11.0), FAINT(), edge - x);
        if resp.clicked()
            && let Some(to) = l.target
        {
            actions.push(if i == 0 { Action::Trail(Hop::Into(l.at.start)) } else { Action::Goto(to) });
        }
    }
}
