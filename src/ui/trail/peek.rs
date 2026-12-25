//! A look at the other end of a number for as long as Space is held, and from there on to the next.
use super::{Key, arrive, key, label, target};
use crate::{
    re::{
        disasm,
        links::{self, Beside},
        template::Node,
        types::read,
    },
    ui::{
        doc::{Action, Doc, Pane},
        theme::{self, *},
        widgets::*,
    },
};
use std::ops::RangeInclusive;
use eframe::egui::{Align2, Context, Key as Pressed, Modifiers, Rect, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};

/// Rows read of what lies there, and shown at once.
const MOST: usize = 256;
const SHOWN: usize = 9;
const ROW: f32 = 20.0;

pub struct Peek {
    /// The numbers followed so far, and where they led.
    path: Vec<(String, u64)>,
    row: usize,
    there: Option<(Key, There)>,
}

struct There {
    title: String,
    rows: Vec<Line>,
}

struct Line {
    /// The number that a step from here follows.
    at: u64,
    name: String,
    /// What it says, column by column.
    values: Vec<String>,
    leads: bool,
}

/// While Space is held in the bytes, the keys are about what it shows. Called before anything else
/// gets them.
pub fn keys(ctx: &Context, doc: &mut Doc, actions: &mut Vec<Action>) {
    let (held, begun) = ctx.input(|i| (i.key_down(Pressed::Space), i.key_pressed(Pressed::Space) && !i.modifiers.any()));
    if doc.trail.here.peek.is_none() {
        // In the text it is a character. Held down it comes again and again.
        let again = ctx.input(|i| i.events.iter().any(|e| matches!(e, eframe::egui::Event::Key { key: Pressed::Space, repeat: true, .. })));
        if begun && !again && doc.view.pane == Pane::Hex {
            let at = doc.focus().start;
            match step(doc, at) {
                Some(s) => doc.trail.here.peek = Some(Peek { path: vec![s], row: 0, there: None }),
                None => actions.push(Action::Error("Nothing to follow here".into())),
            }
        }
        return;
    }
    if !held {
        doc.trail.here.peek = None;
        return;
    }
    let took = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let (on, back) = (took(Pressed::Enter), took(Pressed::Backspace) || took(Pressed::ArrowLeft));
    let by = took(Pressed::ArrowDown) as isize - took(Pressed::ArrowUp) as isize;
    look(doc);
    let Some(mut p) = doc.trail.here.peek.take() else { return };
    let rows = p.there.as_ref().map_or(&[][..], |t| &t.1.rows);
    p.row = p.row.saturating_add_signed(by).min(rows.len().saturating_sub(1));
    if on && let Some(s) = rows.get(p.row).filter(|r| r.leads).and_then(|r| step(doc, r.at)) {
        p.path.push(s);
        (p.row, p.there) = (0, None);
    } else if back && p.path.len() > 1 {
        p.path.pop();
        (p.row, p.there) = (0, None);
    }
    doc.trail.here.peek = Some(p);
}

fn step(doc: &mut Doc, at: u64) -> Option<(String, u64)> {
    let to = target(doc, at)?;
    arrive(doc, at, to);
    let l = links::at(&doc.links(), at).into_iter().find(|l| l.target == Some(to));
    let name = l.map(|l| label(doc, &l, Some(to), None));
    Some((name.unwrap_or_else(|| place(doc, to)), to))
}

fn place(doc: &Doc, at: u64) -> String {
    doc.va(at).and_then(|va| doc.image.as_ref()?.locate(va)).unwrap_or_else(|| format!("{at:X}"))
}

/// Read what lies at the end of the path, unless that is done.
fn look(doc: &mut Doc) {
    let Some(mut p) = doc.trail.here.peek.take() else { return };
    if let Some(to) = p.path.last().map(|s| s.1) {
        let now = key(doc, to);
        if p.there.as_ref().is_none_or(|t| t.0 != now) {
            let there = read_at(doc, to);
            // The first row that leads on is the likely one.
            p.row = there.rows.iter().position(|r| r.leads).unwrap_or(0);
            p.there = Some((now, there));
        }
    }
    doc.trail.here.peek = Some(p);
}

fn read_at(doc: &Doc, to: u64) -> There {
    let input = doc.links();
    if let Some(t) = links::table(&input, to).filter(|t| !matches!(t.beside, Some(Beside::List(_)))) {
        let first = (to - t.range.start) / t.size;
        let rows = (first..t.count).take(MOST).filter_map(|i| {
            let r = t.row(&input, i)?;
            Some(Line { at: r.at.start, name: if t.before { String::new() } else { i.to_string() }, values: r.cells.into_iter().map(|c| c.text).collect(), leads: t.leads(&input, r.at.start).is_some_and(|l| l.1.is_some()) })
        });
        return There { title: t.say(), rows: rows.collect() };
    }
    if let Some(m) = doc.know.marks.at(to).into_iter().find(|m| m.range.start == to).or(doc.know.marks.innermost(to)) {
        let root = read::node(&doc.env(), &m.name, &m.ty, m.range.start);
        let mut rows = vec![];
        flat(&root.children, 0, &mut rows);
        if rows.is_empty() {
            rows.push(Line { at: root.range.start, name: root.name.clone(), values: vec![root.value.clone()], leads: root.target.is_some() });
        }
        let name = read::name(&m.ty);
        return There { title: if m.name.is_empty() || m.name == name { name } else { format!("{}, {name}", m.name) }, rows };
    }
    // A module without headers does not say which of its parts are code, but its exports are.
    let export = || doc.image.as_ref().is_some_and(|i| !i.sections.iter().any(|s| s.exec) && doc.va(to).is_some_and(|va| i.name_at(va).is_some()));
    if super::in_code(doc, to) || export() {
        let code = disasm::disassemble(doc.buffer.view(), doc.image.as_ref(), doc.mode(), to, 24);
        let goes = |i: &disasm::Insn| i.target.and_then(|va| doc.image.as_ref()?.va_to_offset(va)).is_some();
        let rows = code.iter().map(|i| Line { at: i.offset, name: format!("{:X}", i.va), values: vec![i.text()], leads: goes(i) }).collect();
        return There { title: place(doc, to), rows };
    }
    if let Some(unit) = links::land::text(&input, to) {
        let b = doc.buffer.view().slice(to..(to + 512).min(doc.len()));
        let text: String = b.chunks(unit as usize).take_while(|c| c[0] != 0).map(|c| c[0] as char).collect();
        return There { title: format!("\"{text}\""), rows: vec![] };
    }
    There { title: place(doc, to), rows: vec![] }
}

fn flat(nodes: &[Node], depth: usize, out: &mut Vec<Line>) {
    for n in nodes {
        if out.len() >= MOST {
            return;
        }
        out.push(Line { at: n.range.start, name: format!("{}{}", "  ".repeat(depth), n.name), values: vec![n.value.clone()], leads: n.target.is_some() });
        // Long arrays would hide what follows.
        if n.children.len() <= 16 {
            flat(&n.children, depth + 1, out);
        }
    }
}

/// Draw it over the bytes, below the cursor at `y` if there is room.
pub fn peek(ui: &mut Ui, rect: Rect, row: RangeInclusive<f32>, doc: &mut Doc) {
    if doc.trail.here.peek.is_none() {
        return;
    }
    look(doc);
    let Some(p) = &doc.trail.here.peek else { return };
    let (Some((_, there)), Some((_, to))) = (&p.there, p.path.last()) else { return };
    // The grid may go on beyond what is seen of it.
    let clip = rect.intersect(ui.clip_rect());
    // The row may be scrolled away.
    let (over, beneath) = (row.start().min(clip.bottom()) - 6.0, row.end().max(clip.top()) + 6.0);
    let (above, below) = (over - (clip.top() + 4.0), clip.bottom() - 4.0 - beneath);
    let (mut shown, mut lines) = (there.rows.len().min(SHOWN), if there.rows.is_empty() { 4 } else { 2 });
    let mut foot = 30.0;
    let height = |shown: usize, lines: u64, foot: f32| 34.0 + shown as f32 * ROW + if shown > 0 && lines > 0 { 13.0 } else { 4.0 } + lines as f32 * 18.0 + foot;
    // Below if all of it fits, else where there is more room. Then first the bytes go, and the last row last.
    let under = below >= height(shown, lines, foot) || below >= above;
    let room = if under { below } else { above };
    while height(shown, lines, foot) > room {
        match (lines, shown) {
            (1.., _) => lines -= 1,
            (_, 2..) => shown -= 1,
            _ if foot > 0.0 => foot = 0.0,
            (_, 1) => shown = 0,
            _ => break,
        }
    }
    let size = vec2((clip.width() - 32.0).min(660.0), height(shown, lines, foot));
    let cols = if size.x < 480.0 { 8 } else { 16 };
    let top = if under { beneath } else { over - size.y };
    let r = Rect::from_min_size(pos2(clip.left() + 16.0, top), size);
    let resp = ui.interact(r, crate::ui::panes::id("peek"), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("Looking at {}", there.title)));
    let mut ui = ui.new_child(eframe::egui::UiBuilder::new().max_rect(r));
    ui.set_clip_rect(clip);
    let ui = &ui;
    let paint = ui.painter();
    paint.add(eframe::egui::epaint::RectShape::filled(r.translate(vec2(0.0, 6.0)), 10.0, SHADOW()).with_blur_width(24.0));
    paint.rect(r, 10.0, RAISED(), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
    let (left, right) = (r.left() + 16.0, r.right() - 16.0);

    let y = r.top() + 19.0;
    let mut x = left;
    for (i, (name, _)) in p.path.iter().enumerate() {
        if i > 0 {
            paint.text(pos2(x + 9.0, y), Align2::CENTER_CENTER, ph::CARET_RIGHT, icon(9.0), FAINT());
            x += 18.0;
        }
        x = text_at(ui, pos2(x, y), name, theme::ui(12.0), if i + 1 == p.path.len() { LINK() } else { DIM() }, right - x);
    }
    let at = text_right(ui, pos2(right, y), &format!("{:X}", doc.va(*to).unwrap_or(*to)), mono(11.0), FAINT());
    if p.path.last().is_none_or(|l| l.0 != there.title) {
        text_at(ui, pos2(x + 14.0, y), &there.title, theme::ui(12.0), TEXT(), at - x - 26.0);
    }

    let mut y = r.top() + 34.0;
    let first = p.row.saturating_sub(shown / 2).min(there.rows.len() - shown);
    // Names and values each in a column of their own.
    let widest = |of: &dyn Fn(&Line) -> Option<&String>| {
        let all = there.rows.iter().skip(first).take(shown).filter_map(of);
        all.map(|s| paint.layout_no_wrap(s.clone(), mono(11.5), TEXT()).size().x).fold(0.0, f32::max).min(size.x * 0.45)
    };
    let names = widest(&|l| Some(&l.name));
    let mut columns = vec![left + if names > 0.0 { names + 18.0 } else { 0.0 }];
    for k in 0..there.rows.first().map_or(0, |l| l.values.len()) {
        columns.push(columns[k] + widest(&|l| l.values.get(k)) + 18.0);
    }
    for (i, l) in there.rows.iter().enumerate().skip(first).take(shown) {
        let line = Rect::from_min_max(pos2(r.left() + 8.0, y), pos2(r.right() - 8.0, y + ROW));
        if i == p.row {
            accent_rect(paint, line, 6.0, 0.2);
        }
        let c = line.center().y;
        text_at(ui, pos2(left, c), &l.name, mono(11.5), if i == p.row { TEXT() } else { DIM() }, names);
        for (k, v) in l.values.iter().enumerate() {
            // What only says the same again steps back.
            let again = k > 0 && *v == l.values[0];
            let color = if again { FAINT() } else if l.leads { LINK() } else { mix(DIM(), TEXT(), 0.6) };
            let room = columns.get(k + 1).map_or(right, |n| n - 18.0).min(right) - columns[k];
            if room > 0.0 {
                text_at(ui, pos2(columns[k], c), v, mono(11.5), color, room);
            }
        }
        y += ROW;
    }
    if shown > 0 && lines > 0 {
        paint.hline(left..=right, y + 6.0, Stroke::new(1.0, LINE()));
        y += 13.0;
    }
    let bytes = doc.buffer.view().slice(*to..(*to + lines * cols).min(doc.len()));
    for row in bytes.chunks(cols as usize) {
        let hex: String = row.iter().map(|b| format!("{b:02X} ")).collect();
        let text: String = row.iter().map(|b| crate::core::export::printable(*b)).collect();
        let end = text_at(ui, pos2(left, y + 9.0), &hex, mono(11.5), DIM(), right - left);
        if right - end > 60.0 {
            text_at(ui, pos2(end + 14.0, y + 9.0), &text, mono(11.5), FAINT(), right - end - 14.0);
        }
        y += 18.0;
    }
    if foot == 0.0 {
        return;
    }
    let hint = if there.rows.iter().any(|l| l.leads) { "Enter goes on from the marked row. Let go of Space to return" } else { "Let go of Space to return" };
    text_at(ui, pos2(left, r.bottom() - 15.0), hint, theme::ui(11.0), FAINT(), right - left);
}
