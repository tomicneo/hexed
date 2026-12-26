//! The listing as boxes that lead into each other. The rows in them are those of the list, so whatever
//! can be done there can be done here.
use super::*;
use crate::re::graph::{Failed, Graph, Plan, Way, plan};
use eframe::egui::{Mesh, PointerButton, Pos2, Shape, Vec2, emath::GuiRounding};
use std::sync::Arc;

/// Room above the first row of a box and below its last.
const PAD: f32 = 7.0;
const GUTTER: f32 = 15.0;
/// The most letters that a box is wide, and how many of them can be a remark.
const WIDEST: usize = 92;
const REMARK: usize = 36;
/// What stays free around the row with the cursor.
const EDGE: f32 = 28.0;

/// The function that is drawn, and what it was made from.
pub struct Shown {
    made: Made,
    pub graph: Arc<Graph>,
    pub plan: Plan,
    /// The lines of each box, and on which each of its instructions is.
    lines: Vec<(Vec<Line>, Vec<usize>)>,
    sizes: Vec<[f32; 2]>,
}

/// The revision of what is known, how the code is read, a sum over its bytes, and how the rows look.
type Made = ((u64, bool), disasm::Mode, u64, (bool, bool, bool));

/// Kept with the document, for the function at its cursor.
pub type Kept = Result<Shown, (Failed, Made, u64)>;

/// What is on screen: the place in the drawing that is at the upper left corner.
#[derive(Clone, Copy)]
struct Eye {
    at: Vec2,
    /// Of which function, by where it begins.
    of: u64,
    room: Vec2,
}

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
    let same = |o: &Shown| o.sizes == sizes && o.graph.blocks.len() == graph.blocks.len() && o.graph.blocks.iter().zip(&graph.blocks).all(|(a, b)| a.out == b.out) && o.graph.first == graph.first;
    let plan = match old {
        Some(o) if same(&o) => Some(o.plan),
        _ => plan(&graph, &sizes),
    };
    let made = made(doc, &graph.range);
    match plan {
        Some(plan) => doc.disasm.graph = Some(Ok(Shown { made, graph, plan, lines, sizes })),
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
    let on = || block.out.iter().find(|o| o.1 == Way::Falls).or(block.out.first()).map(|o| o.0);
    let middle = |b: usize| pos2(s.plan.at[b][0] + s.sizes[b][0] / 2.0, s.plan.at[b][1] + s.sizes[b][1] / 2.0);
    // Where it came from is the nearest box above that leads here.
    let from = || s.plan.edges.iter().filter(|e| e.to == b && !e.back).map(|e| e.from).min_by(|x, y| middle(*x).distance(middle(b)).total_cmp(&middle(*y).distance(middle(b))));
    match key {
        Key::ArrowDown if i + 1 < block.insns.len() => Some(block.insns[i + 1].offset),
        Key::ArrowUp if i > 0 => Some(block.insns[i - 1].offset),
        Key::PageDown if i + 1 < block.insns.len() => last(b),
        Key::PageUp if i > 0 => first(b),
        Key::ArrowDown | Key::PageDown => first(on()?),
        Key::ArrowUp | Key::PageUp => last(from()?),
        Key::ArrowLeft | Key::ArrowRight => {
            let side = if key == Key::ArrowLeft { -1.0 } else { 1.0 };
            let here = middle(b);
            let far = |n: usize| (middle(n).x - here.x).abs() + 3.0 * (middle(n).y - here.y).abs();
            first((0..g.blocks.len()).filter(|n| (middle(*n).x - here.x) * side > 1.0).min_by(|x, y| far(*x).total_cmp(&far(*y)))?)
        }
        Key::Home => first(g.first),
        Key::End => last(g.blocks.len() - 1),
        _ => None,
    }
}

/// The colours that everybody knows from other programs, as far as the theme is dark or light. What is
/// certain is thicker than what is one of two, so the colours are not all there is to tell them by.
fn color(way: Way) -> Color32 {
    let light = BG().r() as u16 + BG().g() as u16 + BG().b() as u16 > 384;
    let c = match (way, light) {
        (Way::Taken, false) => theme::rgb(0x5FBF80),
        (Way::Taken, true) => theme::rgb(0x2C8A4E),
        (Way::Falls, false) => theme::rgb(0xE5686E),
        (Way::Falls, true) => theme::rgb(0xC23B42),
        (Way::Always, false) => theme::rgb(0x6F9FE6),
        (Way::Always, true) => theme::rgb(0x2F68BE),
        (Way::Case, false) => theme::rgb(0xB59A5C),
        (Way::Case, true) => theme::rgb(0x8A6A1F),
    };
    mix(c, DIM(), 0.12)
}

fn wire(p: &egui::Painter, path: &[Pos2], c: Color32, wide: f32) {
    p.add(Shape::line(path.to_vec(), Stroke::new(wide, c)));
    if let Some(tip) = path.last() {
        p.add(Shape::convex_polygon(vec![*tip, *tip + vec2(-4.0, -7.0), *tip + vec2(4.0, -7.0)], c, Stroke::NONE));
    }
}

/// Draw the function that `ready` has found.
#[expect(clippy::too_many_arguments)]
pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, show_bytes: bool, walked: bool, hover: &mut Option<Range<u64>>, actions: &mut Vec<Action>) {
    let Some(Ok(s)) = doc.disasm.graph.take() else { return };
    let view = ui.max_rect();
    let current = s.graph.find(doc.code());
    let want = doc.disasm.scroll_to.take().is_some() || walked;
    let whole = Vec2::from(s.plan.size);
    let row_of = |(b, i): (usize, usize)| Rect::from_min_size(Pos2::from(s.plan.at[b]) + vec2(0.0, PAD + s.lines[b].1[i] as f32 * LINE_H), vec2(s.sizes[b][0], LINE_H));

    // ---- What is in sight
    let id = eye_id(doc);
    let old = ui.data(|d| d.get_temp::<Eye>(id)).filter(|e| e.of == s.graph.range.start);
    let mut at = old.map_or(Vec2::ZERO, |e| e.at);
    let mut still = old.is_none();
    match (old, current) {
        (None, Some((b, i))) => {
            let (block, row) = (Rect::from_min_size(s.plan.at[b].into(), s.sizes[b].into()), row_of((b, i)));
            // From the top of the box if that leaves the row in sight, and in the middle.
            let top = if row.bottom() - block.top() < view.height() * 0.7 { block.top() - EDGE } else { row.center().y - view.height() * 0.4 };
            at = vec2(block.center().x - view.width() / 2.0, top);
            if block.width() > view.width() - EDGE {
                at.x = block.left() - 10.0;
            }
        }
        (Some(e), Some(c)) if want || e.room != view.size() && row_of(c).translate(-e.at).intersects(Rect::from_min_size(Pos2::ZERO, e.room)) => {
            let row = row_of(c);
            let (seen, room) = (Rect::from_min_size(at.to_pos2(), view.size()), vec2(EDGE.min(view.width() / 6.0), (EDGE * 1.5).min(view.height() / 4.0)));
            if !seen.shrink2(vec2(0.0, room.y)).y_range().contains(row.center().y) {
                at.y = row.center().y - view.height() * if row.center().y < seen.top() { 0.35 } else { 0.55 };
            }
            // The left end of it has the instruction, and has to be seen before the right one.
            if row.right() > seen.right() - room.x {
                at.x = row.right() + room.x - view.width();
            }
            if row.left() < at.x + room.x {
                at.x = row.left() - room.x;
            }
        }
        _ => {}
    }

    // ---- Moved by hand
    let ground = ui.interact(view, id.with("ground"), Sense::CLICK | Sense::DRAG);
    let over = ui.rect_contains_pointer(view);
    let (wheel, pointer, middle) = ui.input(|i| (i.smooth_scroll_delta, i.pointer.latest_pos(), if i.pointer.button_down(PointerButton::Middle) { i.pointer.delta() } else { Vec2::ZERO }));
    let mut by = Vec2::ZERO;
    if over && wheel != Vec2::ZERO {
        ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
        by += wheel;
    }
    if ground.dragged() {
        by += ground.drag_delta();
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if over {
        by += middle;
    }
    if by != Vec2::ZERO {
        // From where it is seen, not from where it was going.
        at = vec2(anim::glide(ui.ctx(), id.with("x"), at.x, 18.0), anim::glide(ui.ctx(), id.with("y"), at.y, 18.0)) - by;
        still = true;
    }
    // Some of it always stays in sight, and all of it in the middle if there is room.
    let keep = |at: f32, whole: f32, room: f32| if whole + 2.0 * EDGE <= room { (whole - room) / 2.0 } else { at.clamp(-room * 0.5, whole - room * 0.5) };
    at = vec2(keep(at.x, whole.x, view.width()), if whole.y + 2.0 * EDGE <= view.height() { -EDGE } else { keep(at.y, whole.y, view.height()) });

    // ---- The small map of it all
    let scale = (150.0 / whole.x).min(130.0 / whole.y);
    let small = (whole.x > view.width() || whole.y > view.height()) && view.width() > 330.0 && view.height() > 260.0;
    let map = Rect::from_min_size(view.right_bottom() - whole * scale - vec2(12.0, 12.0), whole * scale);
    if still {
        anim::jump(ui.ctx(), id.with("x"), at.x);
        anim::jump(ui.ctx(), id.with("y"), at.y);
    }
    ui.data_mut(|d| d.insert_temp(id, Eye { at, of: s.graph.range.start, room: view.size() }));
    let seen = vec2(anim::glide(ui.ctx(), id.with("x"), at.x, 18.0), anim::glide(ui.ctx(), id.with("y"), at.y, 18.0));
    // On whole pixels, or the letters would tremble.
    let zero = (view.min - seen).round_to_pixels(ui.pixels_per_point());
    let place = |b: usize| Rect::from_min_size(zero + Vec2::from(s.plan.at[b]), s.sizes[b].into());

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

    // ---- The lines, below the boxes
    let clip = ui.clip_rect();
    // One that is pointed at leads somewhere, however far away that is.
    let free = pointer.filter(|p| ground.hovered() && !(small && map.expand(5.0).contains(*p)) && !(0..s.sizes.len()).any(|b| place(b).contains(*p)));
    let touches = |e: &crate::re::graph::Edge, p: Pos2| {
        e.path.windows(2).any(|w| Rect::from_two_pos(zero + Vec2::from(w[0]), zero + Vec2::from(w[1])).expand(4.0).contains(p))
    };
    let pointed = free.and_then(|p| s.plan.edges.iter().position(|e| touches(e, p)));
    let mut above = vec![];
    for (n, e) in s.plan.edges.iter().enumerate() {
        let path: Vec<Pos2> = e.path.iter().map(|p| zero + Vec2::from(*p)).collect();
        if !Rect::from_points(&path).expand(8.0).intersects(clip) {
            continue;
        }
        let mine = current.is_some_and(|c| c.0 == e.from || c.0 == e.to);
        let taken = goes == Some((e.from, e.to));
        let c = color(e.way);
        if pointed == Some(n) || taken {
            above.push((path, mix(c, TEXT(), 0.25), 2.5));
        } else if mine {
            above.push((path, c, 1.75));
        } else {
            wire(ui.painter(), &path, fade(c, 0.62), 1.0);
        }
    }
    for (path, c, w) in above {
        wire(ui.painter(), &path, c, w);
    }
    if let Some(e) = pointed.map(|n| &s.plan.edges[n]) {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        if ground.clicked() {
            // To the end that is farther from where it was clicked.
            let far = |b: usize| pointer.map_or(0.0, |p| place(b).distance_to_pos(p));
            let to = if far(e.to) >= far(e.from) { s.graph.blocks[e.to].insns[0].offset } else { s.graph.blocks[e.from].insns[s.graph.blocks[e.from].insns.len() - 1].offset };
            rows.select = Some((to, false));
            ui.data_mut(|d| d.insert_temp(id.with("walk"), true));
        }
    }

    // ---- The boxes
    for (b, block) in s.graph.blocks.iter().enumerate() {
        let r = place(b);
        if !r.intersects(clip) {
            continue;
        }
        let mine = current.is_some_and(|c| c.0 == b);
        ui.painter().rect(r, 6.0, mix(BG(), HOVER(), 0.35), Stroke::new(1.0, if mine { mix(LINE_STRONG(), LINK(), 0.75) } else { LINE_STRONG() }), StrokeKind::Inside);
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

    if small {
        let p = ui.painter();
        let frame = map.expand(5.0);
        p.rect(frame, 6.0, mix(BG(), HOVER(), 0.5), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
        let mut mesh = Mesh::default();
        for (b, size) in s.sizes.iter().enumerate() {
            let r = Rect::from_min_size(map.min + Vec2::from(s.plan.at[b]) * scale, (Vec2::from(*size) * scale).max(Vec2::splat(1.0)));
            let c = if current.is_some_and(|c| c.0 == b) { LINK() } else if next.is_some_and(|n| n.0 == b) { NEXT() } else { mix(FAINT(), DIM(), 0.4) };
            mesh.add_colored_rect(r, c);
        }
        p.add(Shape::mesh(mesh));
        let r = Rect::from_min_size(map.min + seen * scale, view.size() * scale).intersect(frame.shrink(1.0));
        p.rect(r, 2.0, fade(TEXT(), 0.07), Stroke::new(1.0, DIM()), StrokeKind::Inside);
    }

    // It lies above the boxes, so it is asked after them, and what it says holds from the next frame on.
    if small {
        let r = ui.interact(map.expand(5.0), id.with("map"), Sense::CLICK | Sense::DRAG);
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Overview of the graph"));
        if (r.dragged() || r.clicked()) && let Some(p) = r.interact_pointer_pos() {
            // Between the boxes there is nothing to look at, so the nearest one comes into sight.
            let to = Pos2::ZERO + (p - map.min) / scale;
            let near = s.plan.at.iter().zip(&s.sizes).map(|(at, size)| Rect::from_min_size(Pos2::from(*at), Vec2::from(*size)).clamp(to)).min_by(|a, b| a.distance(to).total_cmp(&b.distance(to)));
            let free = view.size() * 0.12;
            let to = near.map_or(to, |n| pos2(to.x.clamp(n.x - free.x, n.x + free.x), to.y.clamp(n.y - free.y, n.y + free.y)));
            let at = to.to_vec2() - view.size() / 2.0;
            anim::jump(ui.ctx(), id.with("x"), at.x);
            anim::jump(ui.ctx(), id.with("y"), at.y);
            ui.data_mut(|d| d.insert_temp(id, Eye { at, of: s.graph.range.start, room: view.size() }));
            ui.ctx().request_repaint();
        }
    }

    let len = |at: u64| s.graph.find(at).map(|(b, i)| s.graph.blocks[b].insns[i].len);
    rows.done().give(ui, doc, len);
    doc.disasm.graph = Some(Ok(s));
}

/// Whether a click has led along a line since this was asked last, so that its end has to come into sight.
pub fn led(ui: &Ui, doc: &Doc) -> bool {
    ui.data_mut(|d| d.remove_temp::<bool>(eye_id(doc).with("walk"))).is_some()
}
