//! The hex grid: layout, painting, mouse and keyboard.
mod bounds;

use super::{
    anim,
    commands::{self, Cmd},
    doc::{Action, Doc, Pane, View},
    look::Look,
    moments::{self, Moment},
    moving, panes,
    settings::Names,
    stage,
    theme::*,
    themes::{self, Mark, Under, Wash, Weight},
    trail,
    widgets::*,
};
use crate::{
    core::{buffer::Snapshot, export},
    re::image::Section,
};
use eframe::egui::{
    self, Align2, Color32, Event, EventFilter, FontId, Galley, Id, Key, Mesh, Painter, Pos2, Rangef, Rect, Response, Sense, Stroke, Ui, Vec2,
    emath::GuiRounding,
    epaint::{TextShape, text::RowVisuals},
    pos2, vec2,
};
use std::{cell::RefCell, ops::Range, sync::Arc};

pub const HEADER: f32 = 30.0;
/// How far the heading of the left column reaches, a click on which says what is counted from.
pub const HEADING: f32 = 84.0;
/// With more highlights than this on screen, neighbours merge and corners are square. Rounded ones
/// take ten times the vertices: several milliseconds a frame for thousands of single-byte hits.
const DENSE: usize = 512;

pub struct Opts<'a> {
    pub font_size: f32,
    pub colors: ByteColors,
    /// 0 fits as many as the width allows.
    pub columns: u16,
    pub show_va: bool,
    /// Mark where structures begin and end, with their names there.
    pub structures: Option<Names>,
    /// Bytes to compare against, position for position.
    pub against: Option<&'a Snapshot>,
    pub id: Id,
}

/// Room before the addresses.
const PAD: f32 = 20.0;

/// The width that eight columns need, or all of them if fewer were chosen.
pub fn least(ui: &Ui, doc: &Doc, font_size: f32, columns: u16, show_va: bool) -> f32 {
    let cw = ui.fonts_mut(|f| f.glyph_width(&mono(font_size), '0'));
    Geo::need(if columns == 0 { 8 } else { columns.min(8) as u64 }, cw, Geo::digits(doc, show_va)).ceil()
}

/// Where everything goes this frame.
struct Geo {
    rect: Rect,
    top: f32,
    cols: u64,
    cw: f32,
    rh: f32,
    x_off: f32,
    x_hex: f32,
    x_text: f32,
    step: f32,
    group: f32,
    tw: f32,
    digits: usize,
    scroll: f64,
    /// Rows with a line of names above them, in order, and how high that is.
    gaps: Vec<u64>,
    gap: f32,
}

impl Geo {
    fn width(cols: u64, cw: f32) -> (f32, f32, f32, f32) {
        let step = (cw * 2.95).round();
        let group = (cw * 1.1).round();
        let tw = (cw * 1.12).round();
        let hex = step * cols as f32 + group * ((cols - 1) / 8) as f32;
        (step, group, tw, hex)
    }

    /// How many digits an address has.
    fn digits(doc: &Doc, show_va: bool) -> usize {
        let max = match &doc.image {
            Some(i) if show_va => i.sections.iter().map(|s| s.va.saturating_add(s.vsize.max(s.size))).max().unwrap_or(0),
            _ => doc.len(),
        };
        match max {
            0xFFFF_FFFF_FFFF.. => 16,
            0xFFFF_FFFF.. => 12,
            _ => 8,
        }
    }

    /// The room that this many columns take.
    fn need(cols: u64, cw: f32, digits: usize) -> f32 {
        let (_, _, tw, hex) = Self::width(cols, cw);
        PAD + digits as f32 * cw + 26.0 + hex + 20.0 + tw * cols as f32 + 14.0
    }

    fn new(ui: &Ui, rect: Rect, doc: &Doc, o: &Opts) -> Self {
        let font = mono(o.font_size);
        let cw = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let rh = (o.font_size * 1.72).round();
        let digits = Self::digits(doc, o.show_va);
        let x_hex = rect.left() + PAD + digits as f32 * cw + 26.0;
        let fits = |c: u64| Self::need(c, cw, digits) <= rect.width();
        let want = if o.columns == 0 { 64 } else { o.columns as u64 };
        let cols = [64, 48, 32, 24, 16, 8].into_iter().filter(|&c| c <= want).find(|&c| fits(c)).unwrap_or(if want < 8 { want } else { 4 });
        let (step, group, tw, hex) = Self::width(cols, cw);
        Self {
            rect,
            top: rect.top() + HEADER,
            cols,
            cw,
            rh,
            x_off: rect.left() + PAD,
            x_hex,
            x_text: x_hex + hex + 20.0 - (step - 2.0 * cw),
            step,
            group,
            tw,
            digits,
            scroll: 0.0,
            gaps: vec![],
            gap: 0.0,
        }
        .at(ui, doc, o, doc.view.scroll)
    }

    /// The same, scrolled to a row.
    fn at(mut self, ui: &Ui, doc: &Doc, o: &Opts, scroll: f64) -> Self {
        (self.scroll, self.gap) = (scroll, bounds::high(ui, &self, o));
        self.gaps = if self.gap > 0.0 { bounds::rows(doc, &self) } else { vec![] };
        self
    }

    fn hex_x(&self, col: u64) -> f32 {
        self.x_hex + col as f32 * self.step + (col / 8) as f32 * self.group
    }
    fn text_x(&self, col: u64) -> f32 {
        self.x_text + col as f32 * self.tw
    }
    fn y(&self, row: f64) -> f32 {
        // A line of names belongs to the row below it, and leaves the view together with that. While a
        // caret glides past one, it passes through it.
        let lines: f64 = self.gaps.iter().map(|&r| (r as f64 - self.scroll + 1.0).min(row - r as f64 + 1.0).clamp(0.0, 1.0)).sum();
        self.top + ((row - self.scroll) * self.rh as f64 + lines * self.gap as f64) as f32
    }
    /// The row at a height. A line of names counts to the row below it.
    fn row_at(&self, y: f32) -> u64 {
        let plain = (self.scroll + ((y - self.top) / self.rh) as f64).max(0.0) as u64;
        if self.gaps.is_empty() || y < self.top {
            return plain;
        }
        (self.scroll as u64..=plain).rfind(|&r| y >= self.y(r as f64) - if self.gaps.contains(&r) { self.gap } else { 0.0 }).unwrap_or(plain)
    }
    /// How many rows fit, with what is between them now.
    fn fit(&self) -> f64 {
        let from = self.scroll.floor();
        let seen = (0..self.rows().ceil() as u64).map(|i| from + i as f64).take_while(|&r| self.y(r) + self.rh <= self.rect.bottom()).last();
        if self.gaps.is_empty() { self.rows() } else { seen.map_or(1.0, |r| r + 1.0 - self.scroll) }
    }
    fn rows(&self) -> f64 {
        ((self.rect.bottom() - self.top) / self.rh) as f64
    }

    fn visible(&self, len: u64) -> Range<u64> {
        let first = self.scroll.floor() as u64;
        (first * self.cols).min(len)..((first + self.rows().ceil() as u64 + 1) * self.cols).min(len)
    }

    /// Column under `x`. While dragging, positions outside a pane clamp to its edge.
    fn col(&self, x: f32, pane: Pane) -> u64 {
        let c = match pane {
            Pane::Text => (x - self.x_text) / self.tw,
            Pane::Hex => {
                let half = (self.step - 2.0 * self.cw) / 2.0;
                let block = self.step * 8.0 + self.group;
                let rel = (x - self.x_hex + half).max(0.0);
                let b = (rel / block).floor();
                b * 8.0 + ((rel - b * block) / self.step).min(7.0)
            }
        };
        (c.max(0.0) as u64).min(self.cols - 1)
    }

    fn pane_at(&self, x: f32) -> Option<Pane> {
        if x >= self.x_text - 8.0 && x <= self.text_x(self.cols) + 6.0 {
            Some(Pane::Text)
        } else if x >= self.x_hex - 8.0 && x < self.x_text - 8.0 {
            Some(Pane::Hex)
        } else {
            None
        }
    }

    fn pos_at(&self, p: Pos2, pane: Pane, len: u64) -> u64 {
        (self.row_at(p.y) * self.cols + self.col(p.x, pane)).min(len)
    }

    /// Horizontal extent of columns `a..=b` in a pane.
    fn span(&self, pane: Pane, a: u64, b: u64) -> (f32, f32) {
        match pane {
            Pane::Hex => {
                let pad = ((self.step - 2.0 * self.cw) / 2.0).floor();
                (self.hex_x(a) - pad, self.hex_x(b) + 2.0 * self.cw + pad)
            }
            Pane::Text => (self.text_x(a) - 1.0, self.text_x(b) + self.tw),
        }
    }

    /// Row rectangles covering `range`, each with the corner radii that make the
    /// whole run read as one shape.
    fn blocks(&self, range: &Range<u64>, pane: Pane, visible: &Range<u64>, r: f32, mut f: impl FnMut(Rect, [f32; 4])) {
        let (s, e) = (range.start.max(visible.start), range.end.min(visible.end));
        if s >= e {
            return;
        }
        let (first, last) = (range.start / self.cols, (range.end - 1) / self.cols);
        let start_col = range.start % self.cols;
        let end_col = (range.end - 1) % self.cols;
        for row in s / self.cols..=(e - 1) / self.cols {
            let a = if row == first { start_col } else { 0 };
            let b = if row == last { end_col } else { self.cols - 1 };
            let (x0, x1) = self.span(pane, a, b);
            let y = self.y(row as f64);
            let on = |c: bool| if c { r } else { 0.0 };
            let radii = [
                on(row == first || (row == first + 1 && start_col > b)),
                on(row == first || (row == first + 1 && start_col > b)),
                on(row == last || (row + 1 == last && end_col < a)),
                on(row == last || (row + 1 == last && end_col < a)),
            ];
            let radii = [
                if row == first + 1 && start_col > 0 { r } else { radii[0] },
                radii[1],
                if row + 1 == last && end_col < self.cols - 1 { r } else { radii[2] },
                radii[3],
            ];
            // Neighbouring rows abut exactly, so translucent fills never double up.
            f(Rect::from_min_max(pos2(x0, y.round()), pos2(x1, (y + self.rh).round())), radii);
        }
    }
}

/// Where a glyph goes relative to the top left of its text, and where it is in the atlas, in texels.
#[derive(Clone, Copy)]
struct Quad {
    rect: Rect,
    uv: Rect,
}

/// Monospace glyphs, kept from frame to frame.
struct Glyphs {
    /// egui hands out the same galley until it repacks its atlas, so this tells whether the rest still holds.
    probe: Arc<Galley>,
    fonts: [FontId; 4],
    /// Of every font once, and which of them each weight has.
    sets: Vec<Set>,
    of: [usize; 4],
}

struct Set {
    /// By digit, then by how many digits come before it: subpixel offsets differ along a number.
    digits: Vec<[Quad; 16]>,
    /// By byte.
    text: Vec<Quad>,
}

impl Glyphs {
    fn get(p: &Painter, size: f32) -> Arc<Self> {
        let fonts = [Weight::Thin, Weight::Normal, Weight::Strong, Weight::Heavy].map(|w| mono_in(w, size));
        let probe = p.layout_no_wrap("00".into(), fonts[1].clone(), Color32::PLACEHOLDER);
        let id = panes::id("hex glyphs");
        if let Some(g) = p.ctx().data(|d| d.get_temp::<Arc<Self>>(id)).filter(|g| Arc::ptr_eq(&g.probe, &probe) && g.fonts == fonts) {
            return g;
        }
        let mut own: Vec<&FontId> = vec![];
        let of = std::array::from_fn(|i| {
            own.iter().position(|f| **f == fonts[i]).unwrap_or_else(|| {
                own.push(&fonts[i]);
                own.len() - 1
            })
        });
        let sets = own.iter().map(|f| Set::new(p, f)).collect();
        let g = Arc::new(Self { probe, fonts, sets, of });
        p.ctx().data_mut(|d| d.insert_temp(id, g.clone()));
        g
    }

    fn set(&self, w: Weight) -> &Set {
        &self.sets[self.of[w as usize]]
    }
}

impl Set {
    fn new(p: &Painter, font: &FontId) -> Self {
        let quads = |s: String| -> Vec<Quad> {
            let g = p.layout_no_wrap(s, font.clone(), Color32::PLACEHOLDER);
            let (at, v) = (g.rows[0].pos.to_vec2(), &g.rows[0].row.visuals.mesh.vertices);
            v.as_chunks::<4>().0.iter().map(|[a, .., b]| Quad { rect: Rect::from_min_max(a.pos + at, b.pos + at), uv: Rect::from_min_max(a.uv, b.uv) }).collect()
        };
        let digits = "0123456789ABCDEF".chars().map(|c| quads(c.to_string().repeat(16)).try_into().unwrap_or([NO_QUAD; 16])).collect();
        let text = (0..=255).map(|b| quads(export::printable(b).to_string()).first().copied().unwrap_or(NO_QUAD)).collect();
        Self { digits, text }
    }
}

const NO_QUAD: Quad = Quad { rect: Rect::ZERO, uv: Rect::ZERO };

fn put(mesh: &mut Mesh, at: Vec2, q: &Quad, c: Color32) {
    mesh.add_rect_with_uv(q.rect.translate(at), q.uv, c);
}

/// Paint what `fill` adds to a mesh, as one shape. A galley rather than a bare mesh, because only text
/// gets its texture coordinates scaled at the end of the frame, when the size of the atlas is final.
fn batch(p: &Painter, id: Id, probe: &Arc<Galley>, fill: impl FnOnce(&mut Mesh)) {
    // Last frame's buffers, unless something still holds on to them: a megabyte of fresh memory
    // costs more in page faults than filling it does.
    let old = p.ctx().data_mut(|d| d.remove_temp::<Option<Arc<Galley>>>(id)).flatten().and_then(|g| Arc::try_unwrap(g).ok());
    let mut g = old.unwrap_or_else(|| (**probe).clone());
    let row = Arc::make_mut(&mut g.rows[0].row);
    row.glyphs.clear();
    let mut mesh = std::mem::take(&mut row.visuals.mesh);
    mesh.vertices.clear();
    mesh.indices.clear();
    fill(&mut mesh);
    (g.num_vertices, g.num_indices, g.mesh_bounds) = (mesh.vertices.len(), mesh.indices.len(), p.clip_rect());
    row.visuals = RowVisuals { glyph_index_start: 0, glyph_vertex_range: 0..mesh.vertices.len(), mesh_bounds: p.clip_rect(), mesh };
    (g.rows[0].pos, g.pixels_per_point) = (Pos2::ZERO, p.pixels_per_point());
    let g = Arc::new(g);
    p.ctx().data_mut(|d| d.insert_temp(id, Some(g.clone())));
    p.add(TextShape::new(Pos2::ZERO, g, TEXT()));
}

/// Colours of a byte in the hex and text panes: plain, on a highlight, then under the caret or selection.
type Tint = [[Color32; 2]; 3];

/// Dots that stand for unprintable bytes recede, but not on a highlight, which would swallow them.
fn tint(c: Color32, placeholder: bool) -> Tint {
    let lit = mix(c, LOUD(), 0.75);
    let [quiet, marked, lit_quiet] = if placeholder { [mix(c, BG(), 0.45), mix(c, LOUD(), 0.25), mix(lit, BG(), 0.45)] } else { [c, c, lit] };
    [[c, quiet], [c, marked], [lit, lit_quiet]]
}

/// How each byte is written, worked out again when the theme changes.
type Tints = Arc<Vec<(Tint, Weight)>>;

fn tints(mode: ByteColors) -> Tints {
    thread_local! {
        static KEPT: RefCell<[Option<(u64, Tints)>; 3]> = const { RefCell::new([None, None, None]) };
    }
    KEPT.with_borrow_mut(|kept| {
        let kept = &mut kept[mode as usize];
        if let Some((_, t)) = kept.as_ref().filter(|k| k.0 == version()) {
            return t.clone();
        }
        let weight = world().spec().weight;
        let all: Tints = Arc::new((0..=255).map(|b| (tint(byte_color(b, mode), export::printable(b) == '.' && b != b'.'), weight(b, mode))).collect());
        *kept = Some((version(), all.clone()));
        all
    })
}

pub fn show(ui: &mut Ui, rect: Rect, doc: &mut Doc, look: &Look, o: &Opts, actions: &mut Vec<Action>) -> Response {
    let ctx = ui.ctx().clone();
    trail::tend(&ctx, doc, look);
    // A look at the other end is over once Space is up or somebody else has the keys.
    if !ctx.input(|i| i.key_down(Key::Space)) || !ctx.memory(|m| m.has_focus(o.id)) {
        doc.trail.here.peek = None;
    }
    let rect = trail::strip(ui, rect, doc, actions);
    let resp = ui.interact(rect, o.id, Sense::click_and_drag());
    let g = Geo::new(ui, rect, doc, o);
    let len = doc.len();
    if doc.view.cols != g.cols {
        // Keep the same bytes on screen when the width changes, and while the wheel zooms the ones
        // under the pointer.
        let turned = ctx.input(|i| i.smooth_scroll_delta().y);
        let under = resp.hover_pos().filter(|_| turned != 0.0).map_or(0.0, |p| ((p.y - turned - g.top) / g.rh) as f64);
        // A jump may still be on its way, and what counts is where it leads.
        let top = if turned == 0.0 { doc.view.target } else { doc.view.scroll };
        let row = (top + under) * doc.view.cols as f64 / g.cols as f64;
        doc.view.target = if turned == 0.0 { row.floor() } else { (row - under).max(0.0) };
        doc.view.scroll = doc.view.target;
        doc.view.caret = None;
        doc.view.cols = g.cols;
    }
    let (had, last) = (doc.view.rows_most, (doc.view.cursor / g.cols) as f64);
    let seen = last >= doc.view.target && last < doc.view.target + doc.view.rows_visible;
    (doc.view.rows_visible, doc.view.rows_most) = (g.fit(), g.rows());
    // Something opened below and took the row that was being looked at, such as the panels of the debugger.
    if seen && g.rows() < had && last + 1.0 > doc.view.target + g.fit() {
        doc.view.reveal(len, 1.0);
    }

    mouse(ui, &resp, &g, doc, actions);
    if resp.has_focus() {
        ctx.memory_mut(|m| m.set_focus_lock_filter(o.id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        keyboard(ui, doc, actions);
    }
    let g = arrive(ui, g, doc, o);
    doc.step_scroll(&ctx);
    let g = g.at(ui, doc, o, doc.view.scroll);
    if ui.is_rect_visible(rect) {
        moving::tick(&ctx, doc, look, o.id, g.visible(len));
        let taken = paint(ui, &g, doc, o, resp.has_focus(), len);
        bounds::names(ui, &g, doc, o, &taken, actions);
        bounds::inside(ui, &g, doc, o, actions);
        let left = Rect::from_min_max(pos2(g.x_off, rect.top()), pos2((g.x_hex - 14.0).min(rect.left() + HEADING), g.top));
        trail::columns(ui, left, doc, o.show_va, actions);
        let row = g.y((doc.view.cursor / g.cols) as f64);
        trail::peek(ui, rect.with_min_y(g.top), row..=row + g.rh, doc);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Grid, true, "Hex view"));
    let Some(at) = doc.view.hover.filter(|_| !resp.is_pointer_button_down_on() && doc.trail.here.peek.is_none()) else { return resp };
    let leads = trail::card(None, doc, at);
    // What is said about the number says it all, unless something happened here.
    let more = if leads { happened(doc, at) } else { super::card::worth_it(doc, at) };
    if !leads && !more {
        return resp;
    }
    resp.on_hover_ui_at_pointer(|ui| {
        trail::card(Some(ui), doc, at);
        if more {
            super::card::show(ui, doc, at);
        }
    })
}

/// Names between the rows leave less room for them, and how much less is only known there. So once the
/// cursor has moved, look whether it will be in view.
fn arrive(ui: &Ui, mut g: Geo, doc: &mut Doc, o: &Opts) -> Geo {
    if std::mem::replace(&mut doc.view.looked, doc.view.cursor) == doc.view.cursor || g.gap == 0.0 {
        return g;
    }
    let row = (doc.view.cursor / g.cols) as f64;
    for _ in 0..4 {
        g = g.at(ui, doc, o, doc.view.target);
        let below = g.y(row) + g.rh * 1.5 - g.rect.bottom();
        if below <= 0.0 || row <= doc.view.target {
            break;
        }
        doc.view.target = (doc.view.target + (below / g.rh).ceil() as f64).min(row);
    }
    g
}

/// Whether somebody noted something there, or the program did something.
fn happened(doc: &Doc, at: u64) -> bool {
    doc.know.notes.contains_key(&at) || doc.next == Some(at) || doc.changed(at) || doc.points.iter().any(|p| (p.at..p.at + p.watch.unwrap_or(1)).contains(&at))
}

fn mouse(ui: &mut Ui, resp: &Response, g: &Geo, doc: &mut Doc, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let len = doc.len();
    let v = &mut doc.view;
    v.hover = None;
    if resp.contains_pointer() {
        let d = ctx.input(|i| i.smooth_scroll_delta().y);
        if d != 0.0 {
            v.target -= (d / g.rh) as f64;
            // egui already smooths the wheel; easing on top would feel sluggish.
            v.scroll -= (d / g.rh) as f64;
            let max = v.max_scroll(len);
            v.target = v.target.clamp(0.0, max);
            v.scroll = v.scroll.clamp(0.0, max);
        }
    }
    let Some(p) = resp.interact_pointer_pos().or(resp.hover_pos()) else { return };
    let (shift, ctrl) = ctx.input(|i| (i.modifiers.shift, i.modifiers.command));
    let over = g.pane_at(p.x).filter(|_| p.y > g.top);
    if resp.hovered() && let Some(pane) = over {
        let at = Some(g.pos_at(p, pane, len)).filter(|&h| h < len);
        doc.view.hover = at;
        let goes = ctrl && at.is_some_and(|at| trail::goes(doc, at));
        if goes {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    let v = &mut doc.view;
    let pressed = resp.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed());
    if pressed || resp.secondary_clicked() {
        resp.request_focus();
    }
    if pressed && let Some(pane) = over {
        v.pane = pane;
        let at = g.pos_at(p, pane, len);
        v.move_to(at, shift, len);
    } else if resp.dragged_by(egui::PointerButton::Primary) && ctx.input(|i| i.pointer.is_decidedly_dragging()) {
        let at = g.pos_at(p, v.pane, len);
        if at != v.cursor || v.anchor.is_some() {
            v.anchor.get_or_insert(v.cursor);
            v.cursor = at.min(len.saturating_sub(1));
            v.low_nibble = false;
        }
        // Scroll faster the further the pointer leaves the grid.
        let beyond = (p.y - (g.rect.bottom() - g.rh)).max(0.0) - (g.top + g.rh * 0.5 - p.y).max(0.0);
        if beyond != 0.0 {
            v.target += (beyond / g.rh * anim::dt(&ctx) * 14.0) as f64;
            ctx.request_repaint();
        }
    }
    if resp.secondary_clicked() && let Some(pane) = over {
        let at = g.pos_at(p, pane, len);
        if !v.selection(len).is_some_and(|s| s.contains(&at)) {
            v.pane = pane;
            v.move_to(at, false, len);
        }
    }
    if resp.triple_clicked() {
        let row = v.cursor / g.cols * g.cols;
        (v.anchor, v.cursor) = (Some(row), (row + g.cols - 1).min(len.saturating_sub(1)));
    } else if resp.double_clicked() && v.cursor < len {
        let r = word_at(doc.buffer.view(), v.cursor);
        (v.anchor, v.cursor) = (Some(r.start), r.end - 1);
    }
    // The buttons beside the thumb go through where one has been, as they do everywhere.
    for (button, hop) in [(egui::PointerButton::Extra1, trail::Hop::Back), (egui::PointerButton::Extra2, trail::Hop::Forward)] {
        if resp.contains_pointer() && ctx.input(|i| i.pointer.button_pressed(button)) {
            actions.push(Action::Trail(hop));
        }
    }
    let at = doc.view.cursor;
    if resp.clicked() && ctrl && !shift && over.is_some() && at < len && trail::goes(doc, at) {
        actions.push(Action::Trail(trail::Hop::Into(at)));
    }
}

/// The run of like bytes around `pos`: text, zeroes, or anything else.
fn word_at(s: &Snapshot, pos: u64) -> Range<u64> {
    let class = |b: u8| match b {
        0 => 0,
        0x20..=0x7E => 1,
        _ => 2,
    };
    let from = pos.saturating_sub(4096);
    let b = s.slice(from..pos + 4096);
    let i = (pos - from) as usize;
    let k = class(b[i]);
    let start = b[..i].iter().rposition(|&x| class(x) != k).map_or(0, |p| p + 1);
    let end = b[i..].iter().position(|&x| class(x) != k).map_or(b.len(), |p| i + p);
    from + start as u64..from + end as u64
}

fn keyboard(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    // Nobody types into what they only look at.
    if doc.trail.here.peek.is_some() {
        return;
    }
    let now = ui.input(|i| i.time);
    let events = ui.input(|i| i.events.clone());
    for e in events {
        let len = doc.len();
        match e {
            Event::Copy => actions.push(Action::Run(Cmd::Copy)),
            Event::Cut => {
                actions.push(Action::Run(Cmd::Copy));
                if doc.view.insert {
                    delete(doc, doc.selected(), now);
                } else {
                    actions.push(Action::Toast("Copied. Switch to insert mode to cut bytes out".into()));
                }
            }
            Event::Paste(s) => paste(doc, &s, now, actions),
            Event::Text(s) => typed(doc, &s, now, actions),
            Event::Key { key, pressed: true, modifiers: m, .. } => {
                let v = &mut doc.view;
                let c = v.cursor;
                let page = (v.rows_visible as u64).saturating_sub(2).max(1) * v.cols;
                let to = match key {
                    // Alt+arrows are history; leave those to the app.
                    _ if m.alt => None,
                    // Plain arrows collapse a selection to its edge.
                    Key::ArrowLeft if v.anchor.is_some() && !m.shift => v.selection(len).map(|s| s.start),
                    Key::ArrowRight if v.anchor.is_some() && !m.shift => v.selection(len).map(|s| s.end - 1),
                    Key::ArrowLeft => Some(c.saturating_sub(if m.command { 8 } else { 1 })),
                    Key::ArrowRight => Some(c + if m.command { 8 } else { 1 }),
                    Key::ArrowUp => Some(if c >= v.cols { c - v.cols } else { c }),
                    Key::ArrowDown => Some(if c + v.cols <= len { c + v.cols } else { c }),
                    Key::PageUp => Some(if c >= page { c - page } else { c % v.cols }),
                    Key::PageDown => Some((c + page).min(len.saturating_sub(1))),
                    Key::Home => Some(if m.command { 0 } else { c / v.cols * v.cols }),
                    Key::End => Some(if m.command { len.saturating_sub(1) } else { (c / v.cols * v.cols + v.cols - 1).min(len.saturating_sub(1)) }),
                    _ => None,
                };
                if let Some(to) = to {
                    if matches!(key, Key::PageUp | Key::PageDown) {
                        v.target += (to as f64 - c as f64) / v.cols as f64;
                    }
                    v.move_to(to, m.shift, len);
                    continue;
                }
                match key {
                    Key::Tab if !m.any() => {
                        v.pane = if v.pane == Pane::Hex { Pane::Text } else { Pane::Hex };
                        v.low_nibble = false;
                    }
                    Key::Escape => {
                        v.anchor = None;
                        v.low_nibble = false;
                    }
                    Key::Delete | Key::Backspace if !m.any() => {
                        let sel = v.selection(len);
                        if !v.insert {
                            if key == Key::Backspace {
                                v.move_to(c.saturating_sub(1), false, len);
                            } else {
                                actions.push(Action::Toast("Press Insert to switch to insert mode before deleting".into()));
                            }
                        } else if let Some(s) = sel {
                            delete(doc, s, now);
                        } else if key == Key::Delete && c < len {
                            delete(doc, c..c + 1, now);
                        } else if key == Key::Backspace && c > 0 {
                            delete(doc, c - 1..c, now);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn delete(doc: &mut Doc, r: Range<u64>, now: f64) {
    if r.is_empty() {
        return;
    }
    doc.buffer.delete(r.clone());
    let len = doc.len();
    doc.view.move_to(r.start, false, len);
    doc.touched(r.start..r.start + 1, now);
}

fn typed(doc: &mut Doc, s: &str, now: f64, actions: &mut Vec<Action>) {
    for c in s.chars() {
        let len = doc.len();
        if doc.view.pane == Pane::Text {
            let mut b = [0; 4];
            let bytes = c.encode_utf8(&mut b).as_bytes();
            let at = begin_typing(doc);
            if doc.view.insert {
                doc.buffer.insert(at, bytes, false);
                doc.touched(at..at + bytes.len() as u64, now);
            } else {
                doc.write(at, bytes, false, now);
            }
            let len = doc.len();
            doc.view.move_to(at + bytes.len() as u64, false, len);
            continue;
        }
        let Some(d) = c.to_digit(16) else {
            // Letters that are not hex digits double as single-key commands.
            if let Some(cmd) = commands::single(c) {
                actions.push(Action::Run(cmd));
            }
            return;
        };
        let at = begin_typing(doc);
        let low = doc.view.low_nibble;
        let old = doc.buffer.view().byte(at);
        if low {
            let b = old.unwrap_or(0) & 0xF0 | d as u8;
            // One step with the first digit, unless another pane edited something meanwhile.
            doc.write(at, &[b], doc.view.digit == doc.buffer.generation, now);
            let len = doc.len();
            doc.view.move_to(at + 1, false, len);
        } else {
            if doc.view.insert || at >= len {
                doc.buffer.insert(at, &[(d << 4) as u8], false);
                doc.touched(at..at + 1, now);
            } else {
                doc.write(at, &[old.unwrap_or(0) & 0x0F | (d << 4) as u8], false, now);
            }
            (doc.view.low_nibble, doc.view.digit) = (true, doc.buffer.generation);
        }
    }
}

/// Typing with a selection starts at its beginning.
fn begin_typing(doc: &mut Doc) -> u64 {
    let len = doc.len();
    if let Some(s) = doc.view.selection(len) {
        doc.view.move_to(s.start, false, len);
    }
    doc.view.cursor
}

pub fn paste(doc: &mut Doc, s: &str, now: f64, actions: &mut Vec<Action>) {
    let data = match doc.view.pane {
        Pane::Text => s.as_bytes().to_vec(),
        Pane::Hex => match export::parse_hex(s) {
            Some(d) => d,
            None => {
                actions.push(Action::Error("The clipboard does not contain hex. Paste into the text column to insert it as text".into()));
                return;
            }
        },
    };
    let n = data.len() as u64;
    let sel = doc.view.selection(doc.len());
    let at = sel.as_ref().map_or(doc.view.cursor, |s| s.start);
    if doc.view.insert {
        doc.buffer.replace(at, sel.map_or(0, |s| s.end - s.start), &data, false);
        doc.touched(at..at + n, now);
    } else {
        doc.write(at, &data, false, now);
    }
    let len = doc.len();
    doc.view.move_to(at + n, false, len);
    actions.push(Action::Toast(format!("Pasted {}", plural(n, "byte", "bytes"))));
}

/// Returns the rows that have something written beside them, and how far it reaches.
fn paint(ui: &Ui, g: &Geo, doc: &mut Doc, o: &Opts, focused: bool, len: u64) -> Vec<(u64, f32)> {
    let ctx = ui.ctx();
    let p = ui.painter_at(g.rect);
    let body = p.with_clip_rect(Rect::from_min_max(pos2(g.rect.left(), g.top - 1.0), g.rect.max));
    let px = 1.0 / p.pixels_per_point();
    let font = mono(o.font_size);
    let glyphs = Glyphs::get(&p, o.font_size);

    let first = g.scroll.floor() as u64;
    let last = first + g.rows().ceil() as u64 + 1;
    let visible = g.visible(len);
    let leading = trail::underlined(doc, &visible);
    let snap = doc.buffer.snapshot();
    let data = moving::bytes(doc, visible.clone()).into_owned();
    let counting = trail::counting(doc);
    let patched = snap.patched_mask(visible.clone());
    let v = &doc.view;
    let sel = v.selection(len);
    let cur = (v.cursor / g.cols, v.cursor % g.cols);

    // Bands under everything: the current row, then ranges from quiet to loud.
    let row_y = g.y(cur.0 as f64);
    world().wash(&body, Wash::Row, &[(Rect::from_min_max(pos2(g.rect.left() + 8.0, row_y), pos2(g.text_x(g.cols) + 10.0, row_y + g.rh)), [6.0; 4])]);

    let fill = |r: &Range<u64>, w: Wash, radius: f32| {
        for pane in [Pane::Hex, Pane::Text] {
            let mut parts = vec![];
            g.blocks(r, pane, &visible, radius, |rect, radii| parts.push((rect, radii)));
            world().wash(&body, w, &parts);
        }
    };
    let fill_many = |name: &str, ranges: &[Range<u64>], w: Wash| {
        if ranges.len() <= DENSE {
            return ranges.iter().for_each(|r| fill(r, w, 4.0));
        }
        let c = w.color();
        let mut joined: Vec<Range<u64>> = vec![];
        for r in ranges {
            match joined.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => joined.push(r.clone()),
            }
        }
        batch(&body, o.id.with(name), &glyphs.probe, |mesh| {
            for (r, pane) in joined.iter().flat_map(|r| [(r, Pane::Hex), (r, Pane::Text)]) {
                g.blocks(r, pane, &visible, 0.0, |rect, _| mesh.add_colored_rect(rect.round_to_pixels(p.pixels_per_point()), c));
            }
        });
    };
    let mut marked = vec![false; data.len()];
    let mut mark = |r: &Range<u64>| {
        let at = |pos: u64| (pos.clamp(visible.start, visible.end) - visible.start) as usize;
        marked[at(r.start)..at(r.end)].fill(true);
    };
    if let Some(other) = o.against {
        let theirs = other.slice(visible.clone());
        let (mut runs, mut run): (Vec<Range<u64>>, Option<u64>) = (vec![], None);
        for i in 0..=data.len() {
            let differs = i < data.len() && theirs.get(i) != Some(&data[i]);
            let at = visible.start + i as u64;
            match (differs, run) {
                (true, None) => run = Some(at),
                (false, Some(s)) => {
                    runs.push(s..at);
                    run = None;
                }
                _ => {}
            }
        }
        runs.iter().for_each(&mut mark);
        fill_many("diffs", &runs, Wash::Diff);
    } else if !doc.differs.is_empty() {
        let d = &doc.differs;
        let shown: Vec<_> = d[d.partition_point(|r| r.end <= visible.start)..].iter().take_while(|r| r.start < visible.end).cloned().collect();
        shown.iter().for_each(&mut mark);
        fill_many("diffs", &shown, Wash::Diff);
    }
    // The structure around the caret, just enough to see how far it reaches.
    if let Some(m) = doc.know.marks.at(v.cursor).last() {
        fill(&m.range, Wash::Near, 5.0);
    }
    if let Some((_, field)) = v.hover.and_then(|h| super::dock::field_path(doc, h)) {
        fill(&field, Wash::Field, 4.0);
    }
    if let Some(l) = &doc.live {
        let c = &l.changed;
        let shown: Vec<_> = c[c.partition_point(|r| r.end <= visible.start)..].iter().take_while(|r| r.start < visible.end).cloned().collect();
        shown.iter().for_each(&mut mark);
        fill_many("changed", &shown, Wash::Changed);
    }
    if let Some(at) = doc.next {
        fill(&(at..at + 1), Wash::Next, 4.0);
    }
    for b in doc.bookmarks.iter().filter(|b| overlaps(&(b.start..b.end), &visible)) {
        mark(&(b.start..b.end));
        fill(&(b.start..b.end), Wash::Mark, 4.0);
        for pane in [Pane::Hex, Pane::Text] {
            g.blocks(&(b.start..b.end), pane, &visible, 4.0, |rect, _| world().under(&body, Under::Bookmark, rect));
        }
    }
    let m = &doc.search.matches;
    if !doc.search.show_refs {
        let shown: Vec<_> = m[m.partition_point(|m| m.end() <= visible.start)..].iter().take_while(|m| m.start < visible.end).map(|m| m.start..m.end()).collect();
        shown.iter().for_each(&mut mark);
        fill_many("matches", &shown, Wash::Hit);
    }
    if let Some(h) = &v.highlight {
        mark(h);
        fill(h, Wash::Found, 4.0);
        g.blocks(h, Pane::Hex, &visible, 4.0, |rect, _| stage::place(ui, stage::Place::Match, rect));
    }
    for (r, at) in v.flashes.iter().chain(&doc.moving.glows) {
        let t = anim::decay(ctx, *at, 0.9);
        if t > 0.0 && !anim::reduced() {
            fill(r, Wash::Written(t), 4.0);
        }
    }
    if let Some(s) = &sel {
        let over = Some(Rangef::new(g.top, g.top + g.rect.height()));
        for pane in [Pane::Hex, Pane::Text] {
            // Rows of equal width join into one shape, which also leaves no seams between them.
            let mut joined: Vec<(Rect, [f32; 4])> = vec![];
            g.blocks(s, pane, &visible, 5.0, |rect, radii| match joined.last_mut() {
                Some((b, [_, _, se, sw])) if b.x_range() == rect.x_range() && [*se, *sw, radii[0], radii[1]] == [0.0; 4] => {
                    b.max.y = rect.max.y;
                    [*se, *sw] = [radii[2], radii[3]];
                }
                _ => joined.push((rect, radii)),
            });
            world().wash(&body, Wash::Select { strong: pane == v.pane, over }, &joined);
        }
    }
    if let Some(h) = v.hover {
        fill(&(h..h + 1), Wash::Hover, 4.0);
    }
    if let Some((r, at)) = &v.pulse {
        let t = anim::decay(ctx, *at, (world().spec().shows)(Moment::Jump) as f64);
        if t > 0.0 && !anim::reduced() {
            g.blocks(r, v.pane, &visible, 5.0, |rect, _| world().ring(&body, rect, Moment::Jump, t));
        }
    }

    bounds::paint(ui, &body, g, doc, o, &visible, &glyphs.probe);
    // What leads somewhere says so with a thin line, and lights up under the pointer.
    let pointed = v.hover.and_then(|h| leading.iter().map(|l| &l.0).find(|r| r.contains(&h)));
    let row = cur.0 * g.cols..(cur.0 + 1) * g.cols;
    // The digits of a run, row by row.
    let digits = |r: &Range<u64>, u: Under| {
        for row in r.start / g.cols..=(r.end - 1) / g.cols {
            let (a, b) = (r.start.max(row * g.cols) % g.cols, (r.end - 1).min(row * g.cols + g.cols - 1) % g.cols);
            let y = g.y(row as f64);
            world().under(&body, u, Rect::from_min_max(pos2(g.hex_x(a), y), pos2(g.hex_x(b) + 2.0 * g.cw, y + g.rh)));
        }
    };
    for (r, _) in leading.iter().filter(|(r, own)| *own || Some(r) == pointed || overlaps(r, &row)) {
        digits(r, if Some(r) == pointed { Under::Pointed } else { Under::Leads });
    }
    // What was changed is told by more than its colour.
    let mut from = visible.start;
    let mut edits: Vec<Range<u64>> = vec![];
    for run in patched.chunk_by(|a, b| a == b) {
        if run[0] {
            edits.push(from..from + run.len() as u64);
        }
        from += run.len() as u64;
    }
    edits.iter().for_each(|r| digits(r, Under::Edited));
    // Once it is saved it is remembered for as long as that is shown.
    let (saved, id) = (moments::shown(ctx, Moment::Save), o.id.with(("edits", doc.id)));
    if saved == 0.0 {
        ctx.data_mut(|d| d.insert_temp(id, edits));
    } else {
        let before: Vec<Range<u64>> = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
        before.iter().filter(|r| r.start >= visible.start && r.end <= visible.end).for_each(|r| digits(r, Under::Saved(saved)));
    }

    let caret = caret_position(ui, g, &mut doc.view, cur, o.id);
    paint_caret(ui, &body, g, &doc.view, caret, focused, o.id);
    let v = &doc.view;
    // On a plate of its colour the byte under the caret is written in another, once the plate is there.
    let plate = world().spec().solid && !v.insert && (caret[0] - g.hex_x(cur.1)).abs() < g.step / 2.0 && (caret[2] - row_y).abs() < g.rh / 2.0;

    let snap_px = |x: f32| (x / px).round() * px;
    // Object files can have thousands of sections, so narrow them down once.
    let image = doc.image.clone();
    let sections: Vec<&Section> = image.iter().flat_map(|i| &i.sections).filter(|s| overlaps(&s.range(), &visible)).collect();
    let va = |at: u64| sections.iter().find(|s| s.va != 0 && s.range().contains(&at)).map(|s| s.va.wrapping_add(at - s.offset));
    let rows = first..last.min(len / g.cols + 1);
    let gutter_x = snap_px(g.x_off);

    // Glyphs.
    let gh = p.fonts_mut(|f| f.row_height(&font));
    let xs: Vec<[f32; 2]> = (0..g.cols).map(|c| [g.hex_x(c), g.text_x(c) + (g.tw - g.cw) / 2.0].map(snap_px)).collect();
    let tints = tints(o.colors);
    let edited = [[EDIT(); 2], [EDIT(); 2], [mix(EDIT(), LOUD(), 0.45); 2]];
    let lit = sel.unwrap_or(0..0);
    batch(&body, o.id.with("glyphs"), &glyphs.probe, |mesh| {
        let lines = data.chunks(g.cols as usize).zip(patched.chunks(g.cols as usize)).zip(marked.chunks(g.cols as usize));
        for (row, ((line, patched), marked)) in (first..).zip(lines) {
            let y = snap_px(g.y(row as f64) + (g.rh - gh) / 2.0);
            for (i, (&b, &[hex, text])) in line.iter().zip(&xs).enumerate() {
                let at = row * g.cols + i as u64;
                let (tint, weight) = &tints[b as usize];
                let tint = if patched[i] { &edited } else { tint };
                let [mut c, mut quiet] = tint[if at == v.cursor || lit.contains(&at) { 2 } else { marked[i] as usize }];
                if plate && at == v.cursor {
                    *if v.pane == Pane::Hex { &mut c } else { &mut quiet } = ON_HERE();
                }
                let set = glyphs.set(*weight);
                put(mesh, vec2(hex, y), &set.digits[b as usize >> 4][0], c);
                put(mesh, vec2(hex, y), &set.digits[b as usize & 15][1], c);
                if b != b' ' {
                    put(mesh, vec2(text, y), &set.text[b as usize], quiet);
                }
            }
        }
        for row in rows.clone() {
            let at = row * g.cols;
            let away = counting.as_ref().map(|c| c.row(doc, at));
            let Some(n) = (match away {
                // Text says it, since there is something in front of it.
                Some(by) => by.and_then(|by| u64::try_from(by).ok()),
                None if o.show_va && image.is_some() => va(at),
                None => Some(at),
            }) else {
                continue;
            };
            // Leading zeroes carry no information, so they recede.
            let used = (n.max(1).ilog2() / 4 + 1) as usize;
            let zeros = if away.is_some() || o.show_va && image.is_none() { 0 } else { g.digits.saturating_sub(used) };
            let y = g.y(row as f64) + g.rh / 2.0 - glyphs.probe.size().y / 2.0;
            let place = |x: f32| pos2(x, y).round_to_pixels(p.pixels_per_point()).to_vec2();
            let (a, b) = (place(gutter_x), place(gutter_x + zeros as f32 * g.cw));
            let (quiet, loud) = if row == cur.0 { (FAINT(), LINK()) } else { (LEAD(), FAINT()) };
            let numbers = &glyphs.set(Weight::Normal).digits;
            for q in &numbers[0][..zeros] {
                put(mesh, a, q, quiet);
            }
            let shown = if away.is_some() { used } else { g.digits.max(used) - zeros };
            for i in 0..shown {
                put(mesh, b, &numbers[(n >> (4 * (shown - 1 - i)) & 15) as usize][i], loud);
            }
        }
    });

    // Beside the rows: section names and bookmarks.
    let mut taken = vec![];
    for row in rows {
        let at = row * g.cols;
        let y = g.y(row as f64) + g.rh / 2.0;
        let instead = match &counting {
            Some(c) => match c.row(doc, at) {
                Some(by) if by < 0 => Some(format!("-{:X}", by.unsigned_abs())),
                Some(_) => None,
                None => Some("·".into()),
            },
            None => (o.show_va && image.is_some() && va(at).is_none()).then(|| format!("{:>w$}", "·", w = g.digits)),
        };
        if let Some(text) = instead {
            let c = if row == cur.0 { LINK() } else { FAINT() };
            body.text(pos2(gutter_x, y), Align2::LEFT_CENTER, text, font.clone(), c);
        }
        // Returns where it ends. A name cut in half says less than none.
        let beside = |name: &str, font: FontId, color: Color32| {
            let name = body.layout_no_wrap(name.into(), font, color);
            let from = pos2(g.text_x(g.cols) + 14.0, y - name.size().y / 2.0);
            let end = from.x + name.size().x;
            (end < g.rect.right() - 4.0).then(|| {
                body.galley(from, name, color);
                end
            })
        };
        let names: Vec<&str> = sections.iter().filter(|s| s.size > 0 && s.name != "headers" && s.offset >= at && s.offset < at + g.cols).map(|s| &*s.name).collect();
        if !names.is_empty() {
            if let Some(end) = beside(&names.join(" "), medium(11.0), LINK()) {
                taken.push((row, end));
            }
            body.hline(g.x_hex - 4.0..=g.text_x(g.cols), g.y(row as f64), Stroke::new(1.0, LINE_STRONG()));
        }
        let on_row = |p: u64| p >= at && p < at + g.cols;
        // Clear of the arrow, which the same row can have.
        let dot = pos2(g.x_off - 12.5, y);
        if let Some(b) = doc.bookmarks.iter().find(|b| on_row(b.start)) {
            world().mark(&body, dot, Mark::Bookmark);
            if names.is_empty() && let Some(end) = beside(&b.name, ui_font(), DIM()) {
                taken.push((row, end));
            }
        }
        if let Some(p) = doc.points.iter().find(|p| on_row(p.at)) {
            world().mark(&body, dot, Mark::Breakpoint { on: p.on, logs: false, conditional: false });
            stage::place(ui, stage::Place::Breakpoint, Rect::from_center_size(dot, vec2(8.0, 8.0)));
            let hit = moments::shown(ctx, Moment::Break);
            if hit > 0.0 && doc.next == Some(p.at) {
                world().ring(&body, Rect::from_center_size(dot, vec2(9.0, 9.0)), Moment::Break, hit);
            }
        }
        if doc.next.is_some_and(on_row) {
            let tip = pos2(g.x_off - 3.0, y);
            world().mark(&body, tip, Mark::Next(vec2(5.0, 7.0)));
        }
    }
    // Also where they are out of view, so that what goes on there comes from the right edge.
    let on_grid = |at: u64| Rect::from_min_size(pos2(g.hex_x(at % g.cols), g.y((at / g.cols) as f64)), vec2(2.0 * g.cw, g.rh));
    if let Some(at) = doc.next {
        stage::place(ui, stage::Place::Next, on_grid(at));
    }
    if let Some(at) = pointed.and_then(|r| trail::target(doc, r.start)).or_else(|| stage::aimed(ctx, doc.id)) {
        stage::place(ui, stage::Place::Target, on_grid(at));
    }

    let right = g.text_x(g.cols) + 14.0;
    let end = g.y((len / g.cols + 1) as f64).max(g.top);
    stage::room(ui, Rect::from_min_max(pos2(right, g.top), g.rect.max), stage::Room::Margin);
    stage::room(ui, Rect::from_min_max(pos2(g.rect.left(), end), pos2(right, g.rect.bottom())), stage::Room::Margin);

    // Column header, following the caret.
    let hy = g.rect.top() + HEADER / 2.0;
    let head = mono((o.font_size - 1.5).max(9.0));
    for c in 0..g.cols {
        let near = if c == cur.1 { LINK() } else { FAINT() };
        p.text(pos2(g.hex_x(c) + g.cw, hy), Align2::CENTER_CENTER, format!("{c:02X}"), head.clone(), near);
    }
    p.text(pos2(g.text_x(0), hy), Align2::LEFT_CENTER, "text", ui_font(), FAINT());
    p.hline(g.rect.x_range(), g.top - 1.0, Stroke::new(1.0, LINE()));

    if len == 0 {
        p.text(g.rect.center(), Align2::CENTER_CENTER, "This file is empty. Start typing to add bytes.", super::theme::ui(13.0), DIM());
    }
    taken
}

fn ui_font() -> FontId {
    super::theme::ui(11.0)
}

/// Advance the gliding caret and return `[hex x, text x, y]`.
fn caret_position(ui: &Ui, g: &Geo, v: &mut View, cur: (u64, u64), id: Id) -> [f32; 3] {
    let want = [(g.hex_x(cur.1) - g.x_hex) as f64, (g.text_x(cur.1) - g.x_text) as f64, cur.0 as f64];
    let c = v.caret.get_or_insert(want);
    if (c[2] - want[2]).abs() > g.rows() {
        *c = want;
    }
    let off = anim::caret(ui.ctx(), id.with("caret"), c, want);
    [g.x_hex + c[0] as f32, g.x_text + c[1] as f32, g.y(c[2]) + off]
}

fn paint_caret(ui: &Ui, p: &Painter, g: &Geo, v: &View, [hx, tx, y]: [f32; 3], focused: bool, id: Id) {
    let pad = ((g.step - 2.0 * g.cw) / 2.0).floor();
    let hex = Rect::from_min_size(pos2(hx - pad, y + 1.0), vec2(2.0 * g.cw + 2.0 * pad, g.rh - 2.0));
    let text = Rect::from_min_size(pos2(tx - 1.0, y + 1.0), vec2(g.tw + 2.0, g.rh - 2.0));
    let left = anim::left(ui.ctx(), id.with("left"), v.cursor);
    for (pane, rect) in [(Pane::Hex, hex), (Pane::Text, text)] {
        let other = pane != v.pane;
        let digit = (pane == Pane::Hex).then(|| {
            let x = hx + if v.low_nibble { g.cw } else { 0.0 };
            Rangef::new(x, x + g.cw)
        });
        let trail = if other || BLOOM() == Color32::TRANSPARENT { Vec2::ZERO } else { anim::trail(ui.ctx(), id.with("bloom"), rect.center(), 14.0, 24.0) };
        // Where the caret would be on the bytes it has left.
        let on = |at: u64| {
            let (col, y) = (at % g.cols, g.y((at / g.cols) as f64) + 1.0);
            rect.translate(pos2(if pane == Pane::Hex { g.hex_x(col) - pad } else { g.text_x(col) - 1.0 }, y) - rect.min)
        };
        let left: Vec<_> = if other { vec![] } else { left.iter().map(|(at, age)| (on(*at), *age)).collect() };
        world().caret(p, &themes::Caret { rect, other, insert: v.insert, digit, focused, trail, left: &left });
        if !other && focused {
            stage::place(ui, stage::Place::Caret, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::buffer::Buffer;

    fn doc(b: &[u8]) -> Doc {
        Doc::new(0, Buffer::from_vec(b.to_vec()), 0.0)
    }
    fn bytes(d: &Doc) -> Vec<u8> {
        d.buffer.view().all().into_owned()
    }

    #[test]
    fn typing_hex_overwrites_by_nibble() {
        let mut d = doc(&[0x11, 0x22]);
        typed(&mut d, "a", 0.0, &mut vec![]);
        assert_eq!(bytes(&d), [0xA1, 0x22]);
        typed(&mut d, "Bc", 0.0, &mut vec![]);
        assert_eq!(bytes(&d), [0xAB, 0xC2]);
        assert_eq!((d.view.cursor, d.view.low_nibble), (1, true));
        d.undo(false, 0.0);
        d.undo(false, 0.0);
        assert_eq!(bytes(&d), [0x11, 0x22], "both nibbles of a byte are one step");
    }

    #[test]
    fn typing_appends_at_the_end_and_inserts() {
        let mut d = doc(&[1]);
        d.view.cursor = 1;
        typed(&mut d, "ff", 0.0, &mut vec![]);
        assert_eq!(bytes(&d), [1, 0xFF]);
        d.view.cursor = 0;
        d.view.insert = true;
        typed(&mut d, "77", 0.0, &mut vec![]);
        assert_eq!(bytes(&d), [0x77, 1, 0xFF]);
        d.view.pane = Pane::Text;
        typed(&mut d, "é", 0.0, &mut vec![]);
        assert_eq!(bytes(&d), [0x77, 0xC3, 0xA9, 1, 0xFF]);
    }

    #[test]
    fn letters_run_commands_only_in_the_hex_pane() {
        let mut d = doc(&[1]);
        let mut a = vec![];
        typed(&mut d, "g", 0.0, &mut a);
        assert!(matches!(a[..], [Action::Run(Cmd::Goto)]));
        d.view.pane = Pane::Text;
        typed(&mut d, "g", 0.0, &mut a);
        assert_eq!((a.len(), bytes(&d)), (1, b"g".to_vec()));
    }

    #[test]
    fn paste_respects_pane_and_mode() {
        let mut d = doc(&[0; 4]);
        paste(&mut d, "AA BB", 0.0, &mut vec![]);
        assert_eq!(bytes(&d), [0xAA, 0xBB, 0, 0]);
        let mut a = vec![];
        paste(&mut d, "not hex", 0.0, &mut a);
        assert!(matches!(a[..], [Action::Error(_)]));
        d.view.insert = true;
        (d.view.anchor, d.view.cursor) = (Some(0), 1);
        paste(&mut d, "CC", 0.0, &mut vec![]);
        assert_eq!(bytes(&d), [0xCC, 0, 0]);
    }

    /// Run one frame of `f` with the app's fonts.
    fn frame(ctx: &egui::Context, mut f: impl FnMut(&Painter)) {
        ctx.run_ui(Default::default(), |ui| f(ui.painter())).drop_without_applying_deltas();
    }

    #[test]
    fn cached_glyphs_match_laid_out_text() {
        for ppp in [1.0, 1.25, 1.5] {
            let ctx = egui::Context::default();
            install(&ctx);
            ctx.set_pixels_per_point(ppp);
            frame(&ctx, |_| {});
            frame(&ctx, |p| {
                assert_eq!(p.pixels_per_point(), ppp);
                let font = mono(13.5);
                let glyphs = Glyphs::get(p, font.size);
                let set = &glyphs.sets[glyphs.of[Weight::Normal as usize]];
                let check = |s: String, quads: &[Quad]| {
                    let g = p.layout_no_wrap(s, font.clone(), TEXT());
                    let mut m = Mesh::default();
                    quads.iter().for_each(|q| put(&mut m, vec2(0.0, 0.0), q, TEXT()));
                    let want = &g.rows[0].row.visuals.mesh;
                    assert_eq!((&m.vertices, m.indices.len()), (&want.vertices, want.indices.len()), "{:?} at {ppp}", g.text());
                };
                for b in 0..=255u8 {
                    check(format!("{b:02X}"), &[set.digits[b as usize >> 4][0], set.digits[b as usize & 15][1]]);
                    if b != b' ' {
                        check(export::printable(b).to_string(), &[set.text[b as usize]]);
                    }
                }
                check("FEDCBA9876543210".into(), &(0..16).map(|i| set.digits[15 - i][i]).collect::<Vec<_>>());
            });
        }
    }

    #[test]
    fn cached_glyphs_last_until_the_atlas_changes() {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut seen = vec![];
        let mut look = || frame(&ctx, |p| seen.push(Glyphs::get(p, 13.5)));
        look();
        look();
        ctx.all_styles_mut(|s| s.visuals.text_options.subpixel_binning = false);
        look();
        look();
        assert!(Arc::ptr_eq(&seen[0], &seen[1]), "kept from frame to frame");
        assert!(!Arc::ptr_eq(&seen[1], seen.last().unwrap()), "rebuilt with the atlas");
    }

    #[test]
    fn the_gutter_has_room_for_every_address() {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut d = doc(&[0; 4096]);
        let mut image = crate::re::image::parse(&crate::re::image::tests::own_binary()).unwrap();
        image.sections = vec![Section { name: "t".into(), size: 4096, vsize: 4096, ..Default::default() }];
        for (va, digits) in [(0x1000, 8), (0x1_4000_0000, 12), (0xFFFF_FFFF_8100_0000, 16), (0u64.wrapping_sub(16), 16)] {
            image.sections[0].va = va;
            d.image = Some(Arc::new(image.clone()));
            let o = Opts { font_size: 13.5, colors: ByteColors::Class, columns: 0, show_va: true, structures: Some(Names::Inside), against: None, id: Id::unique("hex") };
            let mut seen = 0;
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 600.0));
            ctx.run_ui(Default::default(), |ui| {
                let g = Geo::new(ui, rect, &d, &o);
                assert!(g.x_off + g.digits as f32 * g.cw < g.x_hex);
                seen = g.digits;
                show(ui, rect, &mut d, &Look::empty(), &o, &mut vec![]);
            })
            .drop_without_applying_deltas();
            assert_eq!(seen, digits, "{va:x}");
        }
    }

    /// Lines between the rows: every height belongs to the row that is drawn there, nothing jumps while one
    /// scrolls, and a whole row further is a whole row further.
    #[test]
    fn rows_make_room_for_lines() {
        let geo = |scroll: f64, gaps: &[u64]| Geo {
            rect: Rect::from_min_size(Pos2::ZERO, vec2(900.0, 630.0)), top: 30.0, cols: 16, cw: 8.0, rh: 23.0, x_off: 20.0, x_hex: 110.0, x_text: 500.0,
            step: 24.0, group: 9.0, tw: 9.0, digits: 8, scroll, gaps: gaps.to_vec(), gap: 20.0,
        };
        for gaps in [&[][..], &[0], &[3], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], &[2, 3, 7, 40]] {
            let mut before: Option<Vec<f32>> = None;
            for i in 0..1200 {
                let g = geo(i as f64 / 100.0, gaps);
                let ys: Vec<f32> = (0..40).map(|r| g.y(r as f64)).collect();
                if let Some(b) = &before {
                    let far = ys.iter().zip(b).map(|(a, b)| b - a).fold(0.0, f32::max);
                    assert!(far < 0.5 && ys.iter().zip(b).all(|(a, b)| a <= b), "{far} at {} with {gaps:?}", g.scroll);
                }
                for r in g.scroll.ceil() as u64..20 {
                    let y = g.y(r as f64);
                    assert!([0.5, 11.0, 22.5].iter().all(|d| y + d < g.top || g.row_at(y + d) == r), "row {r} at {} with {gaps:?}", g.scroll);
                    assert!(y + 23.0 <= g.y(r as f64 + 1.0) + 0.01);
                    // A line belongs to the row below it.
                    assert!(!gaps.contains(&r) || y - 5.0 < g.top || g.row_at(y - 5.0) == r);
                }
                let fit = (g.scroll + g.fit()).round() as u64;
                assert!(gaps.is_empty() || g.y(fit as f64 - 1.0) + 23.0 <= 630.0 && g.y(fit as f64) + 23.0 > 630.0, "{fit}");
                before = Some(ys);
            }
            // At rest a line is whole, above its row.
            for &r in gaps {
                assert_eq!(geo(r as f64, gaps).y(r as f64), 50.0);
            }
        }
    }

    #[test]
    fn placeholder_dots_stand_out_from_highlights() {
        let light = |c: Color32| 0.2126 * (c.r() as f32 / 255.0).powf(2.2) + 0.7152 * (c.g() as f32 / 255.0).powf(2.2) + 0.0722 * (c.b() as f32 / 255.0).powf(2.2) + 0.05;
        for fill in [DIFF(), HIT(), FOUND(), MARK()] {
            for mode in ByteColors::ALL {
                let dot = tints(mode)[0].0[1][1];
                // The fills are premultiplied and lie on black, so they look like their own colour.
                assert!(light(dot) / light(fill) > 2.5, "{dot:?} on {fill:?}");
            }
        }
    }

    #[test]
    fn double_click_selects_like_bytes() {
        let s = Snapshot::from_vec(b"\x01\x02hello\0\0".to_vec());
        assert_eq!(word_at(&s, 4), 2..7);
        assert_eq!(word_at(&s, 0), 0..2);
        assert_eq!(word_at(&s, 8), 7..9);
    }
}
