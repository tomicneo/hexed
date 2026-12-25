//! Tables of offsets and lists, entry by entry: what each says, where it leads and what stands beside.
//! Only the rows on screen are read, so they can have any length.
use super::super::common::*;
use crate::{
    core::jobs::{self, Job},
    re::{
        links::{self, Beside, Input, Table},
        types::{Env, Mark, Origin, read},
    },
    ui::{
        doc::{Action, Doc},
        theme::{self, *},
        trail,
        widgets::*,
    },
};
use eframe::egui::{Context, CursorIcon, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use std::{ops::Range, sync::Arc};

const ROW: f32 = 23.0;

/// The table that Types shows, kept with the document.
#[derive(Default)]
pub struct Tables {
    /// The one at a place, for as long as nothing changes.
    now: Option<(Key, Option<Arc<Table>>)>,
    /// A list is shown instead of the structure that the cursor is in.
    list: bool,
    filter: String,
    /// The entries that the filter leaves, for the table that starts there.
    left: Option<(Asked, Vec<u32>)>,
    job: Option<(Asked, Job<Vec<u32>>)>,
}

/// Place, generation, revision, what is counted from, byte order.
type Key = (u64, u64, u64, Option<u64>, bool);
/// The key without the place, the bytes of the table, and the filter.
type Asked = (Key, Range<u64>, String);

fn is_list(t: &Table) -> bool {
    matches!(t.beside, Some(Beside::List(_)))
}

/// The entry of `t` that the byte at `at` is in.
fn entry(t: &Table, at: u64) -> Option<u64> {
    match &t.beside {
        Some(Beside::List(places)) => places.iter().position(|p| (*p..p + t.size).contains(&at)).map(|i| i as u64),
        _ => t.range.contains(&at).then(|| (at - t.range.start) / t.size),
    }
}

/// The table or list around a place.
pub fn at(doc: &mut Doc, at: u64) -> Option<Arc<Table>> {
    let key = (at, doc.buffer.generation, doc.revision, doc.trail.base, doc.little_endian);
    if let Some((k, t)) = &doc.trail.table.now {
        let same = (at, k.1, k.2, k.3, k.4) == key;
        // Going through the entries does not look for them again.
        if same && (k.0 == at || t.as_ref().is_some_and(|t| (!is_list(t) || doc.trail.table.list) && entry(t, at).is_some())) {
            return t.clone();
        }
    }
    let t = links::table(&doc.links(), at).map(Arc::new);
    doc.trail.table.list &= t.as_deref().is_some_and(is_list);
    doc.trail.table.now = Some((key, t.clone()));
    t
}

/// Whether it takes the place of the fields under `m`.
pub fn instead(doc: &Doc, t: &Table, m: &Mark) -> bool {
    if is_list(t) { doc.trail.table.list } else { t.range == m.range }
}

/// The way from the fields of a structure to the list it is in, and back.
pub fn turn(ui: &mut Ui, doc: &mut Doc, t: &Table) {
    if is_list(t) {
        let (label, tip) = if doc.trail.table.list { ("Show the fields", "The structure at the cursor") } else { ("Show the list", "Every structure that this leads to") };
        if link(ui, label, true).on_hover_text(tip).clicked() {
            doc.trail.table.list ^= true;
        }
    }
}

/// How wide each column is: in points where it holds numbers, else as a part of what those leave.
fn widths(t: &Table) -> &'static [f32] {
    match t.beside {
        Some(Beside::Exports(..)) => &[0.66, 50.0, 0.34],
        Some(Beside::Imports(..)) => &[1.0, 82.0, 82.0],
        Some(Beside::List(_)) => &[96.0, 1.0],
        None if t.size > 4 => &[112.0, 1.0],
        None => &[68.0, 1.0],
    }
}

/// The filter, what the columns are, and the entries.
pub fn show(ui: &mut Ui, doc: &mut Doc, t: &Arc<Table>, cursor: u64, actions: &mut Vec<Action>) {
    ui.add_space(4.0);
    let mut text = std::mem::take(&mut doc.trail.table.filter);
    filter(ui, "table-filter", &mut text, "Filter");
    doc.trail.table.filter = text;
    let left = sift(ui.ctx(), doc, t);
    ui.add_space(4.0);

    // The entry that a table without a known start is counted from is not its first.
    let numbered = !t.before;
    let digits = t.count.max(1).ilog10() + 1;
    let first = if numbered { 14.0 + 6.8 * digits.max(2) as f32 } else { 0.0 };
    let columns = |rect: eframe::egui::Rect| -> Vec<Range<f32>> {
        let (mut x, room) = (rect.left() + PAD + first, rect.width() - 2.0 * PAD - first);
        let numbers: f32 = widths(t).iter().filter(|w| **w > 1.0).sum();
        let cut = |w: &f32| {
            let w = if *w > 1.0 { *w } else { w * (room - numbers).max(60.0) };
            x += w;
            x - w..x - 10.0
        };
        widths(t).iter().map(cut).collect()
    };
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    for (c, name) in columns(head).iter().zip(t.heads()) {
        text_at(ui, pos2(c.start, head.center().y), name, theme::ui(11.0), FAINT(), c.end - c.start);
    }
    ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, LINE()));

    let n = left.as_ref().map_or(t.count as usize, |l| l.len());
    if n == 0 {
        ui.add_space(6.0);
        note(ui, "No entry says that", FAINT());
        return;
    }
    let which = |i: usize| left.as_ref().map_or(i as u64, |l| l[i] as u64);
    let here = entry(t, cursor);
    let current = here.and_then(|h| match &left {
        Some(l) => l.binary_search(&(h as u32)).ok(),
        None => Some(h as usize),
    });
    list(ui, "table", ROW, n, current, |ui, i| {
        let number = which(i);
        let input = doc.links();
        let Some(r) = t.row(&input, number) else { return };
        let says = r.cells.iter().map(|c| c.text.as_str()).filter(|c| !c.is_empty()).collect::<Vec<_>>().join(", ");
        let (rect, resp) = named_row(ui, ROW, current == Some(i), &format!("Entry {number}: {says}"));
        let y = rect.center().y;
        if numbered {
            text_right(ui, pos2(rect.left() + PAD + first - 12.0, y), &number.to_string(), theme::ui(11.0), FAINT());
        }
        let own = t.leads(&input, r.at.start).and_then(|l| l.1);
        let mut took = false;
        for (k, (cell, x)) in r.cells.iter().zip(columns(rect)).enumerate() {
            if cell.text.is_empty() {
                continue;
            }
            // What only says the name again steps back.
            let again = k > 0 && cell.text == r.cells[0].text;
            let color = if again { FAINT() } else if cell.target.is_some() { LINK() } else { mix(DIM(), TEXT(), 0.4) };
            let g = galley(ui, &cell.text, mono(11.5), color, x.end - x.start);
            let (end, cut) = (x.start + g.size().x, g.elided);
            ui.painter().galley(pos2(x.start, y - g.size().y / 2.0), g, color);
            let Some(to) = cell.target else { continue };
            let hit = eframe::egui::Rect::from_min_max(pos2(x.start - 3.0, rect.top()), pos2(end + 3.0, rect.bottom()));
            let v = ui.interact(hit, resp.id.with(k), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            v.widget_info(|| WidgetInfo::labeled(Role::Link, true, format!("Go to {}", cell.text)));
            if v.hovered() {
                ui.painter().hline(x.start..=end, y + 8.0, Stroke::new(1.0, fade(LINK(), 0.7)));
            }
            if v.clicked() {
                took = true;
                actions.push(if own == Some(to) && !is_list(t) { trail::step_to(doc, r.at.start, to) } else { Action::Goto(to) });
            }
            if cut {
                v.on_hover_text(&cell.text);
            }
        }
        if resp.clicked() && !took {
            actions.push(if is_list(t) { Action::Goto(r.at.start) } else { Action::Select(r.at.clone()) });
        }
        span(&resp, r.at, &mut doc.view);
    });
}

/// What makes the way that a table was read the one that everybody does, where that is not so already.
pub fn keep(t: &Table, around: Option<&Mark>) -> Option<Action> {
    let known = around.is_some_and(|m| m.range == t.range && m.origin != Origin::Guess);
    t.ty().filter(|_| !known && !t.before).map(|ty| Action::SetType(t.range.start, read::name(&ty), String::new()))
}

/// The entries that the filter leaves. Everything has to be read for that, so somebody else does it, and
/// until then the last answer stays.
fn sift(ctx: &Context, doc: &mut Doc, t: &Arc<Table>) -> Option<Vec<u32>> {
    let text = doc.trail.table.filter.trim().to_ascii_lowercase();
    if text.is_empty() {
        (doc.trail.table.left, doc.trail.table.job) = (None, None);
        return None;
    }
    let asked: Asked = ((0, doc.buffer.generation, doc.revision, doc.trail.base, doc.little_endian), t.range.clone(), text.clone());
    let s = &mut doc.trail.table;
    if let Some((of, job)) = &s.job {
        match job.poll() {
            jobs::Poll::Pending => {}
            jobs::Poll::Ready(l) => {
                s.left = Some((of.clone(), l));
                s.job = None;
            }
            jobs::Poll::Failed => {
                s.left = Some((of.clone(), vec![]));
                s.job = None;
            }
        }
    }
    if s.left.as_ref().is_none_or(|l| l.0 != asked) && s.job.as_ref().is_none_or(|j| j.0 != asked) {
        let (snap, know, image, here, big_endian, t) = (doc.buffer.snapshot(), doc.know.clone(), doc.image.clone(), doc.trail.base, !doc.little_endian, t.clone());
        let work = move |token: &jobs::Token| {
            let input = Input { env: Env { snap: &snap, types: &know.types, image: image.as_deref(), big_endian }, marks: &know.marks, here };
            let says = |i: &u32| t.row(&input, *i as u64).is_some_and(|r| r.cells.iter().any(|c| contains(&c.text, &text)));
            (0..t.count as u32).take_while(|_| !token.cancelled()).filter(says).collect()
        };
        doc.trail.table.job = Some((asked, Job::spawn(Doc::wake(ctx), work)));
    }
    let of = |l: &&(Asked, Vec<u32>)| l.0.1 == t.range;
    doc.trail.table.left.as_ref().filter(of).map(|l| l.1.clone())
}

/// The whole of what a table without a type is, for where nothing else is known.
pub fn alone(ui: &mut Ui, doc: &mut Doc, t: &Arc<Table>, at: u64, actions: &mut Vec<Action>) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let sure = t.sure >= links::CERTAIN;
    let title = if sure { t.say() } else { format!("Perhaps {}", t.say()) };
    let place = text_right(ui, pos2(rect.right() - PAD, rect.center().y), &format!("{:X}", t.range.start), mono(11.0), FAINT());
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), &title, medium(14.5), TEXT(), place - rect.left() - PAD - 8.0);
    resp.widget_info(|| WidgetInfo::labeled(Role::Heading, true, &title));
    span(&resp, t.range.clone(), &mut doc.view);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let g = galley(ui, &capital(&t.why), theme::ui(11.5), FAINT(), rect.width() - 2.0 * PAD);
    let cut = g.elided;
    ui.painter().galley(pos2(rect.left() + PAD, rect.center().y - g.size().y / 2.0), g, FAINT());
    if cut {
        resp.on_hover_text(&t.why);
    }
    if let Some(a) = keep(t, None) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        let mut u = ui.new_child(eframe::egui::UiBuilder::new().max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(eframe::egui::Layout::left_to_right(eframe::egui::Align::Center)));
        if link(&mut u, "Always read it like this", true).on_hover_text("Make this yours, so it stays whatever else is found").clicked() {
            actions.push(a);
        }
    }
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top() + 3.0, Stroke::new(1.0, LINE()));
    ui.add_space(4.0);
    show(ui, doc, t, at, actions);
}
