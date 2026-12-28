//! The listing as boxes that lead into each other. The rows in them are those of the list, so whatever
//! can be done there can be done here.
use super::*;
use crate::{
    re::graph::{Failed, Graph, Way, plan},
    ui::graph::{Drawn, Moved, PAD, Sight, on, pointer},
};
use std::sync::Arc;

const GUTTER: f32 = 15.0;
/// The most letters that a box is wide, and how many of them can be a remark.
const WIDEST: usize = 92;
const REMARK: usize = 36;

/// The function that is drawn, and what it was made from.
pub struct Shown {
    made: Made,
    pub graph: Arc<Graph>,
    pub drawn: Drawn,
    /// The lines of each box, and on which each of its instructions is.
    lines: Vec<(Vec<Line>, Vec<usize>)>,
}

/// The revision of what is known, how the code is read, a sum over its bytes, and how the rows look.
type Made = ((u64, bool), disasm::Mode, u64, (bool, bool, bool));

/// Kept with the document, for the function at its cursor.
pub type Kept = Result<Shown, (Failed, Made, u64)>;

fn eye_id(doc: &Doc) -> Id {
    panes::id(("graph-eye", doc.id))
}

fn sum(doc: &Doc, range: &Range<u64>) -> u64 {
    egui::util::hash(&*doc.buffer.view().slice(range.clone()))
}

/// Whether there is a function at the cursor that can be drawn, which is then in `doc.disasm.graph`.
pub fn ready(ui: &Ui, doc: &mut Doc, look: &Look, show_bytes: bool, show_lines: bool) -> Result<(), Failed> {
    let at = doc.code();
    let looks = (show_bytes, show_lines, ui.available_width() >= 420.0);
    let made = |doc: &Doc, r: &Range<u64>| ((doc.revision, doc.image.is_some()), doc.mode(), sum(doc, r), looks);
    match &doc.disasm.graph {
        Some(Ok(s)) if s.graph.find(at).is_some() && s.made == made(doc, &s.graph.range) => return Ok(()),
        Some(Err((why, k, of))) if *of == at && *k == made(doc, &(at..at + 1)) => return Err(*why),
        _ => {}
    }
    let graph = match Graph::read(doc.buffer.view(), doc.image.as_ref(), doc.mode(), at) {
        Ok(g) if g.find(at).is_some() => Arc::new(g),
        no => {
            let why = no.err().unwrap_or(Failed::NoFunction);
            doc.disasm.graph = Some(Err((why, made(doc, &(at..at + 1)), at)));
            return Err(why);
        }
    };
    let old = doc.disasm.graph.take().and_then(Result::ok);
    let lines: Vec<_> = graph.blocks.iter().map(|b| super::lines(doc, &b.insns, show_lines)).collect();
    // How wide the boxes are is up to the rows, which have to be worked out for that.
    let taken = std::mem::take(&mut doc.rows);
    let innermost = look.moment.map(|m| m.innermost());
    let innermost = Look { moment: innermost.as_ref(), ..*look };
    let (mut hover, mut actions) = (None, vec![]);
    let mut rows = Rows::new(ui, doc, taken, look, &innermost, show_bytes, true, looks.2, GUTTER, &mut hover, &mut actions);
    let mut wide = |i: &Insn| {
        let next = rows.is_next(i);
        let row = rows.rows.row(&rows.ev, i, next);
        let text = row.tokens.iter().map(|t| t.1.chars().count()).sum::<usize>();
        let remark = row.remark.as_ref().map_or(0, |r| r.words.iter().map(|w| w.text.chars().count()).sum::<usize>());
        let letters = text.min(WIDEST) as f32 * rows.cw + if remark > 0 { 10.0 + remark.min(REMARK) as f32 * rows.sw } else { 0.0 };
        let name = i.label.as_ref().map_or(0.0, |l| l.chars().count().min(WIDEST) as f32 * rows.cw * 0.95);
        (rows.addr_w + rows.bytes_w + letters).max(name)
    };
    let sizes: Vec<[f32; 2]> = graph
        .blocks
        .iter()
        .zip(&lines)
        .map(|(b, l)| {
            let w = b.insns.iter().map(&mut wide).fold(90.0, f32::max);
            [(GUTTER + 7.0 + w + 16.0).ceil(), l.0.len() as f32 * LINE_H + 2.0 * PAD]
        })
        .collect();
    rows.done().give(ui, doc, |_| None);
    // While a program runs its bytes change, but seldom where anything is.
    let same = |o: &Shown| o.drawn.sizes == sizes && o.graph.blocks.len() == graph.blocks.len() && o.graph.blocks.iter().zip(&graph.blocks).all(|(a, b)| a.out == b.out) && o.graph.first == graph.first;
    let plan = match old {
        Some(o) if same(&o) => Some(o.drawn.plan),
        _ => plan(&*graph, &sizes),
    };
    let made = made(doc, &graph.range);
    match plan {
        Some(plan) => doc.disasm.graph = Some(Ok(Shown { made, graph, drawn: Drawn { plan, sizes }, lines })),
        None => {
            let why = Failed::TooLarge(graph.blocks.len());
            doc.disasm.graph = Some(Err((why, key_at(doc, looks), at)));
            return Err(why);
        }
    }
    Ok(())
}

fn key_at(doc: &Doc, looks: (bool, bool, bool)) -> Made {
    let at = doc.code();
    ((doc.revision, doc.image.is_some()), doc.mode(), sum(doc, &(at..at + 1)), looks)
}

/// Where the keys lead from the instruction `at`: through a box and on along its lines, and to the boxes beside it.
pub fn walk(s: &Shown, (b, i): (usize, usize), key: Key) -> Option<u64> {
    let g = &s.graph;
    let block = &g.blocks[b];
    let first = |b: usize| Some(g.blocks[b].insns[0].offset);
    let last = |b: usize| g.blocks[b].insns.last().map(|i| i.offset);
    match key {
        Key::ArrowDown if i + 1 < block.insns.len() => Some(block.insns[i + 1].offset),
        Key::ArrowUp if i > 0 => Some(block.insns[i - 1].offset),
        Key::PageDown if i + 1 < block.insns.len() => last(b),
        Key::PageUp if i > 0 => first(b),
        Key::ArrowDown | Key::PageDown => first(on(&block.out)?),
        Key::ArrowUp | Key::PageUp => last(s.drawn.from(b)?),
        Key::ArrowLeft | Key::ArrowRight => first(s.drawn.beside(b, key)?),
        Key::Home => first(g.first),
        Key::End => last(g.blocks.len() - 1),
        _ => None,
    }
}

/// Draw the function that `ready` has found.
#[expect(clippy::too_many_arguments)]
pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, show_bytes: bool, walked: bool, hover: &mut Option<Range<u64>>, actions: &mut Vec<Action>) {
    let Some(Ok(s)) = doc.disasm.graph.take() else { return };
    let view = ui.max_rect();
    let current = s.graph.find(doc.code());
    let want = doc.disasm.scroll_to.take().is_some() || walked;
    let row_of = |(b, i): (usize, usize)| Rect::from_min_size(s.drawn.place(b).min + vec2(0.0, PAD + s.lines[b].1[i] as f32 * LINE_H), vec2(s.drawn.sizes[b][0], LINE_H));
    let id = eye_id(doc);
    let ground = ui.interact(view, id.with("ground"), Sense::CLICK | Sense::DRAG);
    let moved = Moved { want, drag: ground.dragged().then(|| ground.drag_delta()), grabs: true, ..Default::default() };
    let sight = Sight::new(ui, id, s.graph.range.start, &s.drawn, current.map(|c| (c.0, row_of(c))), moved);

    // ---- The rows
    let taken = std::mem::take(&mut doc.rows);
    let innermost = look.moment.map(|m| m.innermost());
    let innermost = Look { moment: innermost.as_ref(), ..*look };
    let mut rows = Rows::new(ui, doc, taken, look, &innermost, show_bytes, true, view.width() >= 420.0, GUTTER, hover, actions);
    rows.current = current.map(|(b, i)| s.graph.blocks[b].insns[i].offset);
    // The way the program is about to go: from which box to which.
    let next = s.graph.blocks.iter().enumerate().find_map(|(n, b)| b.insns.iter().find(|i| rows.is_next(i)).map(|i| (n, i)));
    let goes = next.filter(|(n, i)| s.graph.blocks[*n].insns.last().is_some_and(|l| l.offset == i.offset)).and_then(|(n, i)| {
        let row = rows.rows.row(&rows.ev, i, true);
        let out = &s.graph.blocks[n].out;
        let to = match i.flow {
            Flow::Cond => out.iter().find(|o| Some(o.1 == Way::Taken) == row.goes)?.0,
            _ if out.len() == 1 => out[0].0,
            _ => s.graph.find(doc.image.as_ref()?.va_to_offset(row.to?)?)?.0,
        };
        Some((n, to))
    });

    let (clip, mine) = (ui.clip_rect(), current.map(|c| c.0));
    let pointer = pointer(ui);
    if let Some(e) = sight.edges(ui, mine, goes, pointer.filter(|_| ground.hovered())).filter(|_| ground.clicked()) {
        let to = if sight.leads_on(e, pointer) { s.graph.blocks[e.to].insns.first() } else { s.graph.blocks[e.from].insns.last() };
        rows.select = to.map(|i| (i.offset, false));
        ui.data_mut(|d| d.insert_temp(id.with("walk"), true));
    }

    // ---- The boxes
    cut::still(ui, clip);
    for (b, block) in s.graph.blocks.iter().enumerate() {
        let Some(r) = sight.frame(ui, b, mine == Some(b)) else { continue };
        // The rows keep clear of the frame.
        let line = |l: usize| Rect::from_min_size(r.min + vec2(1.0, PAD + l as f32 * LINE_H), vec2(r.width() - 2.0, LINE_H));
        if let Some((_, i)) = current.filter(|c| c.0 == b) {
            world().here(ui.painter(), Here::Line, line(s.lines[b].1[i]).shrink2(vec2(3.0, 0.0)), 1.0);
        }
        // Rows take what is meant for them also where they are out of sight.
        for (l, what) in s.lines[b].0.iter().enumerate().filter(|(l, _)| line(*l).intersects(clip)) {
            match *what {
                Line::Label(i) => rows.heading(ui, &block.insns[i], line(l)),
                Line::Source(i) => rows.line(ui, &block.insns[i], line(l)),
                Line::Insn(i) => rows.insn(ui, &block.insns[i], line(l)),
            }
        }
        let typed = rows.rows.rewrite.as_ref().is_some_and(|w| w.pane == Some(rewrite_id()) && block.insns.iter().any(|i| i.offset == w.at));
        if typed {
            let x = line(0).left() + GUTTER + 1.0 + rows.addr_w + rows.bytes_w;
            rewrite(ui, doc, &mut rows.rows, &block.insns, |n| line(s.lines[b].1[n]).with_min_x(x), rows.actions);
        }
    }

    rows.unfold(ui);
    sight.map(ui, mine, next.map(|n| n.0));
    let len = |at: u64| s.graph.find(at).map(|(b, i)| s.graph.blocks[b].insns[i].len);
    rows.done().give(ui, doc, len);
    doc.disasm.graph = Some(Ok(s));
}

/// Whether a click has led along a line since this was asked last, so that its end has to come into sight.
pub fn led(ui: &Ui, doc: &Doc) -> bool {
    ui.data_mut(|d| d.remove_temp::<bool>(eye_id(doc).with("walk"))).is_some()
}
