//! A text in boxes that lead into each other. The lines are drawn as in every text, only elsewhere: some
//! below each other in one box, the next ones in another. What the boxes have in common with those of the
//! disassembly is in `ui::graph`.
use super::text::{Beside, Eye, Ground, LINE_H, MARGIN, Row, SIZE, Touch, paint};
use crate::{
    re::{decompile::Block, graph::plan, source::Text},
    ui::{
        anim,
        graph::{Drawn, Moved, PAD, Sight, on, pointer},
        theme::mono,
    },
};
use eframe::egui::{Id, Key, PointerButton, Pos2, Rect, Ui, UiBuilder, Vec2, pos2, vec2};
use std::{ops::Range, sync::Arc};

/// Letters that make a box wider. What a line has beyond them is cut off at its edge.
const WIDEST: usize = 120;

/// The boxes as they were drawn last.
#[derive(Default)]
pub struct Boxed {
    text: Option<Arc<Text>>,
    /// Of the function that begins here.
    of: u64,
    blocks: Vec<Block>,
    drawn: Option<Drawn>,
    /// The width of a letter, and the room for values.
    made: (f32, f32),
    /// The box that the pointer went down in. The ground is dragged where that is none.
    hold: Option<usize>,
    /// How far a selection has left what can be seen.
    beyond: f32,
}

/// What there is to draw.
pub struct Shows<'a> {
    pub text: &'a Arc<Text>,
    /// In the order of the text, with at least one line between them.
    pub blocks: &'a [Block],
    /// Where the function begins.
    pub of: u64,
    /// The program may be told to go to a line.
    pub runs: bool,
    /// Letters that there is to be room for behind the lines.
    pub room: usize,
    /// The way that the program is about to go, from box to box.
    pub goes: Option<(usize, usize)>,
    /// The line that the program is at.
    pub next: Option<u32>,
}

/// The box that a line is in.
pub fn find(blocks: &[Block], line: u32) -> Option<usize> {
    let b = blocks.partition_point(|b| b.lines.end <= line);
    blocks.get(b).filter(|b| b.lines.contains(&line)).map(|_| b)
}

impl Boxed {
    fn place(&self, line: u32) -> Option<(usize, Rect)> {
        let (b, drawn) = (find(&self.blocks, line)?, self.drawn.as_ref()?);
        let r = drawn.place(b);
        Some((b, Rect::from_min_size(r.min + vec2(0.0, PAD + (line - self.blocks[b].lines.start) as f32 * LINE_H), vec2(r.width(), LINE_H))))
    }

    /// Work out where the boxes are, if they are others. Returns how far what one looks at is from where it
    /// was, or `None` if there can be no picture.
    fn lay(&mut self, what: &Shows, made: (f32, f32), stays: (u32, u32)) -> Option<Vec2> {
        if self.drawn.is_some() && self.made == made && self.text.as_ref().is_some_and(|t| Arc::ptr_eq(t, what.text)) {
            return Some(Vec2::ZERO);
        }
        let was = self.place(stays.0).filter(|_| self.of == what.of);
        let size = |b: &Block| {
            let wide = b.lines.clone().map(|n| what.text.line(n).chars().count()).max().unwrap_or(0).min(WIDEST);
            [(MARGIN + wide as f32 * made.0 + 18.0 + made.1).ceil().max(90.0), b.lines.len() as f32 * LINE_H + 2.0 * PAD]
        };
        let sizes: Vec<[f32; 2]> = what.blocks.iter().map(size).collect();
        let same = |o: &Drawn| o.sizes == sizes && self.blocks.len() == what.blocks.len() && self.blocks.iter().zip(what.blocks).all(|(a, b)| a.out == b.out);
        let plan = match self.drawn.take() {
            Some(o) if same(&o) => o.plan,
            _ => plan(what.blocks, &sizes)?,
        };
        (self.text, self.of, self.made, self.hold) = (Some(what.text.clone()), what.of, made, None);
        (self.blocks, self.drawn) = (what.blocks.to_vec(), Some(Drawn { plan, sizes }));
        Some(was.zip(self.place(stays.1)).map_or(Vec2::ZERO, |(was, now)| now.1.min - was.1.min))
    }

    /// Where a key leads from the caret: through a box and on along its lines, and to the boxes beside it.
    pub fn walk(&self, text: &Text, (line, col): (u32, u32), key: Key, command: bool) -> Option<(u32, u32)> {
        let (b, drawn) = (find(&self.blocks, line)?, self.drawn.as_ref()?);
        let own = &self.blocks[b].lines;
        let in_line = |n: u32| (n, col.min(text.line(n).len() as u32));
        let first = |b: usize| in_line(self.blocks[b].lines.start);
        let last = |b: usize| in_line(self.blocks[b].lines.end - 1);
        match key {
            Key::ArrowDown if line + 1 < own.end => Some(in_line(line + 1)),
            Key::ArrowUp if line > own.start => Some(in_line(line - 1)),
            Key::PageDown if line + 1 < own.end => Some(last(b)),
            Key::PageUp if line > own.start => Some(first(b)),
            Key::ArrowDown | Key::PageDown => on(&self.blocks[b].out).map(first),
            Key::ArrowUp | Key::PageUp => drawn.from(b).map(last),
            Key::ArrowLeft | Key::ArrowRight if command => drawn.beside(b, key).map(|b| (self.blocks[b].lines.start, 0)),
            Key::Home if command => Some((1, 0)),
            Key::End if command => self.blocks.last().map(|b| (b.lines.end - 1, text.line(b.lines.end - 1).len() as u32)),
            _ => None,
        }
    }

    /// All lines of the box that a line is in, or no more than that one.
    pub fn around(&self, line: u32) -> Range<u32> {
        find(&self.blocks, line).map_or(line..line + 1, |b| self.blocks[b].lines.clone())
    }

    /// What is selected stays in one box, as lines of two of them do not follow each other.
    pub fn hold(&self, eye: &mut Eye) {
        if eye.anchor.is_some_and(|a| !self.around(eye.caret.0).contains(&a.0)) {
            eye.anchor = None;
        }
    }
}

/// Draw the boxes that can be seen into all that is left of `ui`. Returns too the line that a click between
/// the boxes leads to, and `None` where there can be no picture.
pub fn show(ui: &mut Ui, id: Id, what: &Shows, eye: &mut Eye, kept: &mut Boxed, beside: impl Fn(&mut Ui, Range<u32>) -> Vec<Beside>) -> Option<(Touch, Option<u32>)> {
    let view = ui.available_rect_before_wrap();
    let ui = &mut ui.new_child(UiBuilder::new().max_rect(view));
    ui.set_clip_rect(ui.clip_rect().intersect(view));
    let clip = ui.clip_rect();
    let [cw, sw] = [SIZE, 11.0].map(|s| ui.fonts_mut(|f| f.glyph_width(&mono(s), '0')));
    let other = !kept.text.as_ref().is_some_and(|t| Arc::ptr_eq(t, what.text));
    let stays = eye.stays.take().unwrap_or((eye.caret.0, eye.caret.0));
    let shift = kept.lay(what, (cw, what.room as f32 * sw), stays)?;
    // Between two boxes there is no line.
    if find(what.blocks, eye.caret.0).is_none() {
        let b = what.blocks.partition_point(|b| b.lines.end <= eye.caret.0).min(what.blocks.len() - 1);
        eye.put((what.blocks[b].lines.start, 0), false);
    }
    let want = eye.go.take();
    (eye.rows, eye.to, eye.moves) = ((view.height() / LINE_H).max(1.0) as u32, None, None);
    eye.of(what.text);

    // ---- What is in sight
    let current = kept.place(eye.caret.0).map(|(b, r)| {
        // Of a line that is wider than the pane the part around the caret.
        let x = r.left() + MARGIN + eye.caret.1 as f32 * cw;
        (b, if r.width() > view.width() - 60.0 && x > r.left() + view.width() * 0.6 { r.with_min_x(x - 60.0).with_max_x(x + 60.0) } else { r })
    });
    let mine = current.map(|c| c.0);
    let before = ui.ctx().read_response(id);
    let pointer = pointer(ui);
    let pull = std::mem::take(&mut kept.beyond);
    let ground = before.as_ref().filter(|r| kept.hold.is_none() && r.dragged_by(PointerButton::Primary)).map(|r| r.drag_delta());
    let drag = ground.or((pull != 0.0).then(|| vec2(0.0, -pull * anim::dt(ui.ctx()) * 14.0)));
    let drawn = kept.drawn.as_ref()?;
    let moved = Moved { want: want.is_some(), anew: other && want.is_some_and(|w| w.1), shift, drag, grabs: ground.is_some() };
    let sight = Sight::new(ui, id.with("boxes"), what.of, drawn, current, moved);
    if before.as_ref().is_some_and(|r| r.is_pointer_button_down_on()) && ui.input(|i| i.pointer.any_pressed()) {
        kept.hold = pointer.and_then(|p| sight.under(p));
    }
    let hold = kept.hold;

    // ---- The lines between the boxes, below them
    let over = pointer.filter(|_| before.as_ref().is_some_and(|r| r.hovered()));
    let led = sight.edges(ui, mine, what.goes, over).filter(|_| before.as_ref().is_some_and(|r| r.clicked())).map(|e| {
        if sight.leads_on(e, pointer) { what.blocks[e.to].lines.start } else { what.blocks[e.from].lines.end - 1 }
    });

    // ---- The boxes
    let top = |b: usize| sight.place(b).top() + PAD;
    let line_in = |b: usize, p: Pos2| {
        let lines = &what.blocks[b].lines;
        lines.start + (((p.y - top(b)) / LINE_H).floor().max(0.0) as u32).min(lines.len() as u32 - 1)
    };
    let (mut rows, mut sides) = (vec![], vec![]);
    for (b, block) in what.blocks.iter().enumerate() {
        let Some(r) = sight.frame(ui, b, mine == Some(b)) else { continue };
        // The rows keep clear of the frame.
        let place = |n: u32| Rect::from_min_size(pos2(r.left() + 1.0, top(b) + (n - block.lines.start) as f32 * LINE_H), vec2(r.width() - 2.0, LINE_H));
        let mut seen = block.lines.clone().filter(|n| place(*n).intersects(clip));
        let Some(first) = seen.next() else { continue };
        let seen = first..seen.last().unwrap_or(first) + 1;
        rows.extend(seen.clone().map(|n| Row { n, rect: place(n), x: r.left() + MARGIN, by: 0.0, alpha: 1.0 }));
        sides.extend(beside(ui, seen));
    }
    eye.room = (view.height(), want.is_some() || rows.iter().any(|r| r.n == eye.caret.0 && clip.y_range().contains(r.rect.center().y)));
    eye.seen = rows.first().map_or(0, |r| r.n)..rows.last().map_or(0, |r| r.n + 1);
    let lines = eye.lay(ui, what.text, &rows, &sides, clip);
    let lies = Ground {
        clip,
        gutter: MARGIN,
        margin: true,
        runs: what.runs,
        numbers: false,
        column: None,
        under: &|p| Some(line_in(sight.under(p).filter(|_| clip.contains(p))?, p)),
        near: &|p| Some(line_in(hold?, p)),
    };
    let touch = paint(ui, id, what.text, eye, &rows, &lines, &sides, &lies);
    kept.beyond = touch.beyond;
    if touch.beyond != 0.0 {
        ui.ctx().request_repaint();
    }
    sight.map(ui, mine, what.next.and_then(|n| find(what.blocks, n)));
    kept.hold(eye);
    Some((touch, led))
}
