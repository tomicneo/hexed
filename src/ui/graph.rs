//! What every drawing of boxes that lead into each other has in common, whatever stands in the boxes: which
//! part of it is in sight and how that is moved, the lines between the boxes, and the small map of it all.
use super::{
    anim,
    theme::{self, *},
};
use crate::re::graph::{Edge, Plan, Way};
use eframe::egui::{Color32, CursorIcon, Id, Key, Mesh, PointerButton, Pos2, Rect, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, emath::GuiRounding, pos2, vec2};

/// Room above the first line of a box and below its last.
pub const PAD: f32 = 7.0;
/// What stays free around the line with the cursor.
const EDGE: f32 = 28.0;

/// The boxes, and where they are.
pub struct Drawn {
    pub plan: Plan,
    pub sizes: Vec<[f32; 2]>,
}

/// What is on screen: the place in the drawing that is at the upper left corner.
#[derive(Clone, Copy)]
struct Eye {
    at: Vec2,
    /// Of which function, by where it begins.
    of: u64,
    room: Vec2,
}

/// What happens to the part that is in sight.
#[derive(Clone, Copy, Default)]
pub struct Moved {
    /// The line with the cursor has to come into sight.
    pub want: bool,
    /// It is a new picture, so nothing glides.
    pub anew: bool,
    /// The boxes are elsewhere than before, by so much where one looks.
    pub shift: Vec2,
    /// It is dragged by so much, and whether the hand holds the ground for that.
    pub drag: Option<Vec2>,
    pub grabs: bool,
}

/// The part of a drawing that is in sight, for one frame.
pub struct Sight<'a> {
    drawn: &'a Drawn,
    id: Id,
    of: u64,
    view: Rect,
    /// Where the beginning of the drawing is on screen, and the same without rounding.
    zero: Pos2,
    seen: Vec2,
    /// The small map, if the drawing is larger than the pane, and its scale.
    map: Option<Rect>,
    scale: f32,
}

impl Drawn {
    pub fn whole(&self) -> Rect {
        Rect::from_min_size(Pos2::ZERO, self.plan.size.into())
    }

    /// Where a box is in the drawing.
    pub fn place(&self, b: usize) -> Rect {
        Rect::from_min_size(self.plan.at[b].into(), self.sizes[b].into())
    }

    /// The nearest box above that leads to this one.
    pub fn from(&self, b: usize) -> Option<usize> {
        let far = |x: &usize| self.place(*x).center().distance(self.place(b).center());
        self.plan.edges.iter().filter(|e| e.to == b && !e.back).map(|e| e.from).min_by(|x, y| far(x).total_cmp(&far(y)))
    }

    /// The nearest box to the left or to the right. One at the same height goes before those above and below.
    pub fn beside(&self, b: usize, key: Key) -> Option<usize> {
        let side = if key == Key::ArrowLeft { -1.0 } else { 1.0 };
        let here = self.place(b).center();
        let by = |n: usize| self.place(n).center() - here;
        let far = |n: usize| by(n).x.abs() + 3.0 * by(n).y.abs();
        let other = |n: usize| !self.place(n).y_range().intersects(self.place(b).y_range());
        (0..self.sizes.len()).filter(|n| by(*n).x * side > 1.0).min_by(|x, y| other(*x).cmp(&other(*y)).then(far(*x).total_cmp(&far(*y))))
    }
}

/// Where the pointer is for a pane, which may be zoomed.
pub fn pointer(ui: &Ui) -> Option<Pos2> {
    let p = ui.input(|i| i.pointer.latest_pos())?;
    Some(ui.ctx().layer_transform_from_global(ui.layer_id()).map_or(p, |t| t * p))
}

/// The box where one goes on: the way that is not a jump, or the first there is.
pub fn on(out: &[(usize, Way)]) -> Option<usize> {
    out.iter().find(|o| o.1 == Way::Falls).or(out.first()).map(|o| o.0)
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

fn wire(p: &eframe::egui::Painter, path: &[Pos2], c: Color32, wide: f32) {
    p.add(Shape::line(path.to_vec(), Stroke::new(wide, c)));
    if let Some(tip) = path.last() {
        p.add(Shape::convex_polygon(vec![*tip, *tip + vec2(-4.0, -7.0), *tip + vec2(4.0, -7.0)], c, Stroke::NONE));
    }
}

impl<'a> Sight<'a> {
    /// `current` is the box with the cursor, and where in the drawing its line is.
    pub fn new(ui: &Ui, id: Id, of: u64, drawn: &'a Drawn, current: Option<(usize, Rect)>, moved: Moved) -> Self {
        let view = ui.max_rect();
        let whole = Vec2::from(drawn.plan.size);
        let old = ui.data(|d| d.get_temp::<Eye>(id)).filter(|e| e.of == of && !moved.anew);
        let mut at = old.map_or(Vec2::ZERO, |e| e.at);
        let mut still = old.is_none();
        if moved.shift != Vec2::ZERO && !still {
            (at, still) = (at + moved.shift, true);
        }
        match (old, current) {
            (None, Some((b, row))) => {
                let block = drawn.place(b);
                // From the top of the box if that leaves the row in sight, and in the middle.
                let top = if row.bottom() - block.top() < view.height() * 0.7 { block.top() - EDGE } else { row.center().y - view.height() * 0.4 };
                at = vec2(block.center().x - view.width() / 2.0, top);
                if block.width() > view.width() - EDGE {
                    at.x = block.left() - 10.0;
                }
            }
            (Some(e), Some((_, row))) if moved.want || e.room != view.size() && row.translate(-e.at).intersects(Rect::from_min_size(Pos2::ZERO, e.room)) => {
                let (seen, room) = (Rect::from_min_size(at.to_pos2(), view.size()), vec2(EDGE.min(view.width() / 6.0), (EDGE * 1.5).min(view.height() / 4.0)));
                if !seen.shrink2(vec2(0.0, room.y)).y_range().contains(row.center().y) {
                    at.y = row.center().y - view.height() * if row.center().y < seen.top() { 0.35 } else { 0.55 };
                }
                // The left end of it says what it is, and has to be seen before the right one.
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
        let over = ui.rect_contains_pointer(view);
        // In a pane that is drawn larger the same way on screen is a shorter one.
        let scale = ui.ctx().layer_transform_from_global(ui.layer_id()).map_or(1.0, |t| t.scaling);
        let (wheel, middle) = ui.input(|i| (i.smooth_scroll_delta, if i.pointer.button_down(PointerButton::Middle) { i.pointer.delta() * scale } else { Vec2::ZERO }));
        let mut by = Vec2::ZERO;
        if over && wheel != Vec2::ZERO {
            ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
            by += wheel;
        }
        if let Some(drag) = moved.drag {
            by += drag;
            if moved.grabs {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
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

        let scale = (150.0 / whole.x).min(130.0 / whole.y);
        let small = (whole.x > view.width() || whole.y > view.height()) && view.width() > 330.0 && view.height() > 260.0;
        let map = small.then(|| Rect::from_min_size(view.right_bottom() - whole * scale - vec2(12.0, 12.0), whole * scale));
        if still {
            anim::jump(ui.ctx(), id.with("x"), at.x);
            anim::jump(ui.ctx(), id.with("y"), at.y);
        }
        ui.data_mut(|d| d.insert_temp(id, Eye { at, of, room: view.size() }));
        let seen = vec2(anim::glide(ui.ctx(), id.with("x"), at.x, 18.0), anim::glide(ui.ctx(), id.with("y"), at.y, 18.0));
        // On whole pixels, or the letters would tremble.
        let zero = (view.min - seen).round_to_pixels(ui.pixels_per_point());
        Self { drawn, id, of, view, zero, seen, map, scale }
    }

    /// Where a box is on screen.
    pub fn place(&self, b: usize) -> Rect {
        self.drawn.place(b).translate(self.zero.to_vec2())
    }

    /// The box under the pointer, where the small map does not lie over it.
    pub fn under(&self, p: Pos2) -> Option<usize> {
        (0..self.drawn.sizes.len()).find(|b| self.place(*b).contains(p)).filter(|_| !self.on_map(p))
    }

    fn on_map(&self, p: Pos2) -> bool {
        self.map.is_some_and(|m| m.expand(5.0).contains(p))
    }

    /// The lines, which lie below the boxes. `mine` is the box with the cursor, `goes` the way that the program
    /// is about to go. Returns the one that `pointer` is on, which leads somewhere, however far away that is.
    pub fn edges(&self, ui: &Ui, mine: Option<usize>, goes: Option<(usize, usize)>, pointer: Option<Pos2>) -> Option<&'a Edge> {
        let (clip, edges) = (ui.clip_rect(), &self.drawn.plan.edges);
        let on = |p: &[f32; 2]| self.zero + Vec2::from(*p);
        let touches = |e: &Edge, p: Pos2| e.path.windows(2).any(|w| Rect::from_two_pos(on(&w[0]), on(&w[1])).expand(4.0).contains(p));
        let pointed = pointer.filter(|p| self.under(*p).is_none() && !self.on_map(*p)).and_then(|p| edges.iter().position(|e| touches(e, p)));
        let mut above = vec![];
        for (n, e) in edges.iter().enumerate() {
            let path: Vec<Pos2> = e.path.iter().map(on).collect();
            if !Rect::from_points(&path).expand(8.0).intersects(clip) {
                continue;
            }
            let c = color(e.way);
            if pointed == Some(n) || goes == Some((e.from, e.to)) {
                above.push((path, mix(c, TEXT(), 0.25), 2.5));
            } else if mine.is_some_and(|m| m == e.from || m == e.to) {
                above.push((path, c, 1.75));
            } else {
                wire(ui.painter(), &path, fade(c, 0.62), 1.0);
            }
        }
        for (path, c, w) in above {
            wire(ui.painter(), &path, c, w);
        }
        if pointed.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        pointed.map(|n| &edges[n])
    }

    /// Whether the end of a line that is farther from where it was clicked is the one it leads to.
    pub fn leads_on(&self, e: &Edge, pointer: Option<Pos2>) -> bool {
        let far = |b: usize| pointer.map_or(0.0, |p| self.place(b).distance_to_pos(p));
        far(e.to) >= far(e.from)
    }

    /// Draw a box without what is in it. `None` for one that is out of sight.
    pub fn frame(&self, ui: &Ui, b: usize, mine: bool) -> Option<Rect> {
        let r = self.place(b);
        if !r.intersects(ui.clip_rect()) {
            return None;
        }
        ui.painter().rect(r, 6.0, mix(BG(), HOVER(), 0.35), Stroke::new(1.0, if mine { mix(LINE_STRONG(), LINK(), 0.75) } else { LINE_STRONG() }), StrokeKind::Inside);
        Some(r)
    }

    /// The small map of it all, above the boxes. `next` is the box that the program stands in.
    pub fn map(&self, ui: &Ui, mine: Option<usize>, next: Option<usize>) {
        let Some(map) = self.map else { return };
        let (scale, view, p) = (self.scale, self.view, ui.painter());
        let frame = map.expand(5.0);
        p.rect(frame, 6.0, mix(BG(), HOVER(), 0.5), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
        let mut mesh = Mesh::default();
        for (b, size) in self.drawn.sizes.iter().enumerate() {
            let r = Rect::from_min_size(map.min + Vec2::from(self.drawn.plan.at[b]) * scale, (Vec2::from(*size) * scale).max(Vec2::splat(1.0)));
            mesh.add_colored_rect(r, if mine == Some(b) { LINK() } else if next == Some(b) { NEXT() } else { mix(FAINT(), DIM(), 0.4) });
        }
        p.add(Shape::mesh(mesh));
        let r = Rect::from_min_size(map.min + self.seen * scale, view.size() * scale).intersect(frame.shrink(1.0));
        p.rect(r, 2.0, fade(TEXT(), 0.07), Stroke::new(1.0, DIM()), StrokeKind::Inside);

        // It is asked after the boxes, as it lies above them, and what it says holds from the next frame on.
        let r = ui.interact(frame, self.id.with("map"), Sense::CLICK | Sense::DRAG);
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Overview of the graph"));
        if (r.dragged() || r.clicked()) && let Some(p) = r.interact_pointer_pos() {
            // Between the boxes there is nothing to look at, so the nearest one comes into sight.
            let to = Pos2::ZERO + (p - map.min) / scale;
            let near = (0..self.drawn.sizes.len()).map(|b| self.drawn.place(b).clamp(to)).min_by(|a, b| a.distance(to).total_cmp(&b.distance(to)));
            let free = view.size() * 0.12;
            let to = near.map_or(to, |n| pos2(to.x.clamp(n.x - free.x, n.x + free.x), to.y.clamp(n.y - free.y, n.y + free.y)));
            let at = to.to_vec2() - view.size() / 2.0;
            anim::jump(ui.ctx(), self.id.with("x"), at.x);
            anim::jump(ui.ctx(), self.id.with("y"), at.y);
            ui.data_mut(|d| d.insert_temp(self.id, Eye { at, of: self.of, room: view.size() }));
            ui.ctx().request_repaint();
        }
    }
}
