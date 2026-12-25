//! The themes. Each is a world of its own: colours, type, forms, motion, a background, and how it draws
//! what the views ask for. A new one takes a file, a `mod` line and a place in `ALL`.
pub mod corners;
pub mod draper;
pub mod faces;
pub mod filings;
pub mod hexed;
pub mod horizon;
pub mod lantern;
pub mod pick;
pub mod skin;
pub mod thin;

use super::{
    anim::Motion,
    moments::Moment,
    stage::{Frame, Place, Scene},
    theme::*,
    widgets::{accent_outline, accent_rect, glow, gradient},
};
use corners::Corners;
use eframe::egui::{Align2, Color32, Context, CornerRadius, Id, LayerId, Mesh, Order, Painter, Pos2, Rangef, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use faces::Faces;

/// Every preset. The first one is what hexed starts with.
pub static ALL: [&dyn World; 6] = [&horizon::Horizon, &hexed::Hexed, &filings::Filings, &thin::Thin, &draper::Draper, &lantern::Lantern];

/// The preset with this key.
pub fn find(key: &str) -> Option<&'static dyn World> {
    ALL.into_iter().find(|w| w.spec().key == key)
}

/// How heavy a byte or a word is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weight {
    Thin,
    Normal,
    Strong,
    Heavy,
}

/// Which end of the accent a colour follows when the user picks another.
#[derive(Clone, Copy, PartialEq)]
pub enum End {
    First,
    Middle,
    Second,
}

pub struct Spec {
    pub key: &'static str,
    pub name: &'static str,
    pub roles: [Color32; ROLES],
    pub faces: Faces,
    pub corners: Corners,
    pub motion: Motion,
    pub scene: Scene,
    /// The byte under the caret lies on a plate of `HERE`, written in `ON_HERE`; so are the other plates.
    pub solid: bool,
    /// How wide scroll bars are, and while the pointer is on them.
    pub bars: [f32; 2],
    pub weight: fn(u8, ByteColors) -> Weight,
    /// `FLOW`, `NAME`, `NUMBER`, `COMMENT`, or `TEXT` for a mnemonic.
    pub token: fn(Role) -> Weight,
    pub follows: &'static [(Role, End)],
    /// See `theme::moved`.
    pub moved: fn(u32) -> Option<Color32>,
    /// Seconds for which the views show a moment where it happened, 0 for one they do not.
    pub shows: fn(Moment) -> f32,
}

pub struct Caret<'a> {
    pub rect: Rect,
    /// The other column, which does not have the keys.
    pub other: bool,
    pub insert: bool,
    /// Where the next digit goes, in the bytes.
    pub digit: Option<Rangef>,
    pub focused: bool,
    /// How far the caret still has to go, for what follows it.
    pub trail: Vec2,
    /// Bytes it has left, and how many seconds ago, for as long as `Motion::glows` says.
    pub left: &'a [(Rect, f32)],
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wash {
    /// The row of the caret.
    Row,
    /// `over`: the height that a gradient runs along, if there is one.
    Select { strong: bool, over: Option<Rangef> },
    Diff,
    Changed,
    Hit,
    Found,
    Mark,
    Near,
    /// A field of a structure that is pointed at in a panel.
    Field,
    /// The byte the program goes on at.
    Next,
    /// The same as a whole line, and lines that stood there earlier or belong to the line of the source.
    NextRow,
    Then,
    Lit,
    /// Written just now, 1 to 0.
    Written(f32),
    Hover,
}

impl Wash {
    /// Without the form, for places with thousands of them.
    pub fn color(self) -> Color32 {
        match self {
            Wash::Row => fade(HOVER(), 0.75),
            Wash::Select { strong, .. } => fade(SELECT(), if strong { 0.933 } else { 0.555 }),
            Wash::Diff => DIFF(),
            Wash::Changed => fade(MOVED(), 0.24),
            Wash::Hit => HIT(),
            Wash::Found => FOUND(),
            Wash::Mark => MARK(),
            Wash::Near => NEAR(),
            Wash::Field | Wash::Then => fade(LINK(), 0.12),
            Wash::Next => fade(HERE(), 0.32),
            Wash::NextRow => NEXT_ROW(),
            Wash::Lit => fade(LINK(), 0.1),
            Wash::Written(t) => fade(EDIT(), 0.5 * t),
            Wash::Hover => fade(TEXT(), 0.10),
        }
    }
}

/// A line or the like that belongs to a run of bytes or a value.
#[derive(Clone, Copy, PartialEq)]
pub enum Under {
    Edited,
    /// It was, until it was saved. From 1 to 0.
    Saved(f32),
    /// Changed by the program `age` stops ago; `up` if it is known to have grown or shrunk.
    Moved { age: u32, up: Option<bool> },
    Bookmark,
    Leads,
    Pointed,
}

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Stopped,
    Running,
    Bad,
    Quiet,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Breakpoint { on: bool, logs: bool, conditional: bool },
    /// Where one would be set.
    Offer,
    /// One in the list, which can be switched.
    Switch { lit: f32, hovered: bool, broken: bool },
    /// The program goes on here. The place is the tip, the size that of the triangle.
    Next(Vec2),
    /// It did at the moment that is looked at.
    Then(Vec2),
    Bookmark,
    Unsaved,
    /// It was, until it was saved. From 1 to 0.
    Saved(f32),
    /// And for how many seconds.
    State(State, f32),
    /// Beside a line of code this high that has run, or not, while that is looked at.
    Ran(bool, f32),
}

/// What shows where one is.
#[derive(Clone, Copy, PartialEq)]
pub enum Here {
    Tab,
    /// The same over a pane.
    PaneTab,
    Rail,
    Segment,
    /// A line of the listing or of a source file.
    Line,
    /// A row of a list, of the debugger's lists, and of the palette.
    Row,
    Cell,
    Item,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Plate {
    /// A button that is not `enabled` does not answer the pointer.
    Primary { enabled: bool },
    Quiet,
    Icon,
    Chip { on: f32 },
    Switch { on: f32 },
    /// `ground` is what it stands on.
    Field { focus: f32, error: bool, ground: Color32 },
}

pub struct Arrow<'a> {
    pub path: &'a [Pos2],
    /// Whether the program goes this way, once that is known.
    pub taken: Option<bool>,
    pub lit: bool,
    /// Tip and direction, unless it ends out of sight.
    pub head: Option<(Pos2, Vec2)>,
}

/// The lines of hexed, which a theme can keep for what it says nothing about.
pub fn under(p: &Painter, u: Under, r: Rect) {
    let px = 1.0 / p.pixels_per_point();
    let line = |r: Rect, top: f32, high: f32, c: Color32| {
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(r.with_min_y(top).with_max_y(top + high).round_to(p.pixels_per_point()), c);
        p.add(Shape::mesh(mesh));
    };
    match u {
        Under::Edited => line(r, r.bottom() - 2.5, 1.5, EDIT()),
        // The line runs out to the right.
        Under::Saved(t) => line(r.with_min_x(eframe::egui::lerp(r.right()..=r.left(), t)), r.bottom() - 2.5, 1.5, EDIT()),
        Under::Moved { .. } => {}
        Under::Bookmark => drop(p.hline(r.x_range().shrink(3.0), r.bottom() - 1.5, Stroke::new(1.5, fade(LINK(), 0.6)))),
        Under::Leads => line(r, (r.bottom() - 3.0).round(), px, fade(LINK(), 0.34)),
        Under::Pointed => line(r, (r.bottom() - 3.0).round(), 1.0, LINK()),
    }
}

/// Lines across a rectangle, for what a colour alone would tell.
pub fn hatch(p: &Painter, r: Rect, apart: f32, stroke: Stroke) {
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    // On one grid, so that they go on from one row to the next.
    let (first, last) = (((r.left() + r.top()) / apart).ceil() as i64, ((r.right() + r.bottom()) / apart).floor() as i64);
    for k in first..=last {
        let sum = k as f32 * apart;
        p.line_segment([pos2(sum - r.top(), r.top()), pos2(sum - r.bottom(), r.bottom())], stroke);
    }
}

/// For what nobody may miss, a crash: a painter over everything in the window, and how far away the corner
/// is that is farthest from `at`.
pub fn over_all(p: &Painter, at: Pos2) -> (Painter, f32) {
    let all = p.ctx().content_rect();
    let far = [all.left_top(), all.right_top(), all.right_bottom(), all.left_bottom()].map(|q| q.distance(at)).into_iter().fold(0.0, f32::max);
    (p.ctx().layer_painter(LayerId::new(Order::Foreground, Id::unique("over-all"))), far)
}

/// A ring of light round `at`. `steps`: how far from `r`, and how bright it is there, from the inside out.
pub fn front(p: &Painter, at: Pos2, r: f32, steps: &[(f32, f32)], c: Color32) {
    const N: u32 = 120;
    let n = steps.len() as u32;
    let mut mesh = Mesh::default();
    for i in 0..=N {
        let to = Vec2::angled(std::f32::consts::TAU * i as f32 / N as f32);
        for (off, light) in steps {
            mesh.colored_vertex(at + (r + off).max(0.0) * to, fade(c, *light));
        }
        for k in 0..if i > 0 { n - 1 } else { 0 } {
            let (a, b) = ((i - 1) * n + k, i * n + k);
            mesh.add_triangle(a, a + 1, b);
            mesh.add_triangle(b, b + 1, a + 1);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// What a theme draws. The defaults are the look of hexed. Painters get no `Ui`, so they can neither
/// take input nor room.
pub trait World: Sync {
    fn spec(&self) -> &'static Spec;

    fn caret(&self, p: &Painter, c: &Caret) {
        let (r, px) = (c.rect, 1.0 / p.pixels_per_point());
        let strength = if c.focused { 1.0 } else { 0.45 };
        if c.other {
            p.rect_stroke(r, 5.0, Stroke::new(1.0, fade(LINK(), 0.45 * strength)), StrokeKind::Inside);
            return;
        }
        if c.focused && BLOOM() != Color32::TRANSPARENT {
            glow(p, r.translate(c.trail), BLOOM(), 16.0);
        }
        if c.insert {
            let bar = Rect::from_min_size(r.min, vec2(2.0, r.height()));
            p.add(gradient(bar, [1.0; 4], px, |q| fade(accent(1.0 - (q.y - bar.top()) / bar.height()), strength)));
        } else if world().spec().solid {
            p.rect_filled(r, 5.0, mix(BG(), HERE(), if c.focused { 1.0 } else { 0.8 }));
        } else {
            let inner = mix(BG(), accent(0.5), 0.38 * strength);
            p.add(gradient(r, [5.0; 4], px, |q| fade(accent((q.x - r.left()) / r.width()), strength)));
            p.rect_filled(r.shrink(1.25), 4.0, inner);
        }
        if let Some(x) = c.digit.filter(|_| c.focused) {
            // Underline the digit the next keystroke will replace.
            p.hline(x, r.bottom() - 2.5, Stroke::new(1.5, if c.insert { HERE() } else { ON_HERE() }));
        }
    }

    /// Behind bytes or lines: what is told apart by it, and where, each with its radii.
    fn wash(&self, p: &Painter, w: Wash, parts: &[(Rect, [f32; 4])]) {
        for (r, radii) in parts {
            match w {
                Wash::Select { strong, over: Some(over) } if !world().spec().solid => {
                    p.add(gradient(*r, *radii, 1.0 / p.pixels_per_point(), |q| fade(accent((q.y - over.min) / over.span() * 0.9), if strong { 0.42 } else { 0.24 })));
                }
                _ => drop(p.rect_filled(*r, rounding(*radii), w.color())),
            }
        }
    }

    /// `r` is as wide as what is meant, and as high as its row.
    fn under(&self, p: &Painter, u: Under, r: Rect) {
        under(p, u, r);
    }

    fn mark(&self, p: &Painter, at: Pos2, m: Mark) {
        let triangle = |s: Vec2| vec![at, at - vec2(s.x, s.y / 2.0), at - vec2(s.x, -s.y / 2.0)];
        let dot = |size: f32| accent_rect(p, Rect::from_center_size(at, vec2(7.0, 7.0) * size), 3.5 * size, 1.0);
        match m {
            Mark::Breakpoint { on, logs: true, .. } => {
                let shape = [vec2(0.0, -4.5), vec2(4.5, 0.0), vec2(0.0, 4.5), vec2(-4.5, 0.0)].map(|v| at + v).to_vec();
                p.add(Shape::convex_polygon(shape, if on { STOP() } else { Color32::TRANSPARENT }, Stroke::new(1.0, STOP())));
            }
            Mark::Breakpoint { on: true, conditional, .. } => {
                p.circle_filled(at, 3.75, STOP());
                if conditional {
                    p.circle_filled(at, 1.4, BG());
                }
            }
            Mark::Breakpoint { .. } => drop(p.circle_stroke(at, 3.5, Stroke::new(1.0, STOP()))),
            Mark::Offer => drop(p.circle_filled(at, 3.0, fade(STOP(), 0.35))),
            Mark::Switch { lit, hovered, broken } => {
                p.circle_stroke(at, 4.5, Stroke::new(1.2, if broken { ERROR() } else { mix(FAINT(), STOP(), lit.max(hovered as u8 as f32 * 0.5)) }));
                if lit > 0.0 && !broken {
                    accent_rect(p, Rect::from_center_size(at, vec2(9.0, 9.0) * lit), 4.5, lit);
                }
            }
            Mark::Next(size) => drop(p.add(Shape::convex_polygon(triangle(size), NEXT(), Stroke::NONE))),
            Mark::Then(size) => drop(p.add(Shape::convex_polygon(triangle(size), Color32::TRANSPARENT, Stroke::new(1.0, NEXT())))),
            Mark::Bookmark => drop(p.circle_filled(at, 2.5, LINK())),
            Mark::Unsaved => dot(1.0),
            Mark::Saved(t) => dot(t),
            // It fills when the program stops.
            Mark::State(State::Stopped, age) => dot((0.4 + age / 0.2).min(1.0)),
            Mark::State(State::Running, _) => drop(p.circle_stroke(at, 3.0, Stroke::new(1.5, LINK()))),
            Mark::State(State::Bad, _) => drop(p.circle_filled(at, 3.5, ERROR())),
            Mark::State(State::Quiet, _) => drop(p.circle_filled(at, 3.0, FAINT())),
            Mark::Ran(true, high) => drop(p.rect_filled(Rect::from_center_size(at, vec2(2.0, high)), 0.0, DIM())),
            Mark::Ran(false, _) => {}
        }
    }

    /// `r` is the whole tab, segment, row or place in the rail.
    fn here(&self, p: &Painter, h: Here, r: Rect, shown: f32) {
        let px = 1.0 / p.pixels_per_point();
        match h {
            Here::Tab => accent_rect(p, Rect::from_min_size(pos2(r.left() + 12.0, r.bottom() - 2.5), vec2(r.width() - 24.0, 2.0)), 1.0, shown),
            Here::PaneTab => accent_rect(p, Rect::from_min_size(pos2(r.left(), r.bottom() - 2.0), vec2(r.width(), 1.5)), 0.7, 0.9 * shown),
            Here::Rail => {
                let bar = Rect::from_min_size(pos2(r.left(), r.top() + 11.0), vec2(2.5, 20.0));
                p.add(gradient(bar, [0.0, 1.5, 1.5, 0.0], px, |q| fade(accent((q.y - bar.top()) / 20.0), shown)));
            }
            Here::Segment => accent_rect(p, r.shrink(3.0), 5.0, 0.28 * shown),
            Here::Line => {
                accent_rect(p, r, 5.0, 0.2 * shown);
                let bar = Rect::from_min_size(r.min + vec2(0.0, 3.0), vec2(2.0, r.height() - 6.0));
                p.add(gradient(bar, [1.0; 4], px, |q| fade(accent(1.0 - (q.y - bar.top()) / bar.height()), shown)));
            }
            Here::Row => accent_rect(p, r, 6.0, 0.2 * shown),
            Here::Cell => accent_rect(p, r, 5.0, 0.2 * shown),
            Here::Item => accent_rect(p, r, 8.0, 0.19 * shown),
        }
    }

    /// Returns the colour of what is written on it.
    fn plate(&self, p: &Painter, k: Plate, r: Rect, hover: f32, down: bool) -> Color32 {
        let px = 1.0 / p.pixels_per_point();
        match k {
            Plate::Primary { enabled } => {
                let r = r.shrink(if down { 1.0 } else { 0.0 });
                if enabled && BLOOM() != Color32::TRANSPARENT {
                    glow(p, r, fade(BLOOM(), 0.49 * hover), 18.0);
                }
                if world().spec().solid {
                    p.rect_filled(r, 8.0, mix(PRESS(), TEXT(), 0.12 * hover));
                } else {
                    // Darkened so that what is written on it keeps its contrast on the light end.
                    p.add(gradient(r, [8.0; 4], px, |q| legible(mix(mix(accent((q.x - r.left()) / r.width()), BG(), 0.3), accent(0.5), hover * 0.25), ON_PRESS())));
                }
                ON_PRESS()
            }
            Plate::Quiet => {
                p.rect(r.shrink(if down { 1.0 } else { 0.0 }), 8.0, fade(HOVER(), hover), Stroke::new(1.0, mix(LINE_STRONG(), FAINT(), hover)), StrokeKind::Inside);
                TEXT()
            }
            Plate::Icon => {
                p.rect_filled(r, 7.0, fade(HOVER(), hover));
                mix(DIM(), TEXT(), hover)
            }
            Plate::Chip { on } => {
                p.rect(r, 6.0, mix(fade(HOVER(), hover), fade(A0(), 0.22), on), Stroke::new(1.0, mix(LINE_STRONG(), fade(accent(0.4), 0.7), on)), StrokeKind::Inside);
                mix(mix(DIM(), TEXT(), hover), TEXT(), on)
            }
            Plate::Switch { on } => {
                p.rect_stroke(r, 9.0, Stroke::new(1.0, mix(LINE_STRONG(), FAINT(), hover)), StrokeKind::Inside);
                accent_rect(p, r, 9.0, on);
                let knob = if world().spec().solid { ON_PRESS() } else { LOUD() };
                p.circle_filled(pos2(eframe::egui::lerp(r.left() + 9.0..=r.right() - 9.0, on), r.center().y), 5.5, mix(DIM(), knob, on));
                TEXT()
            }
            Plate::Field { focus, error, ground } => {
                p.rect_stroke(r, 8.0, Stroke::new(1.0, if error { fade(ERROR(), 0.8) } else { LINE_STRONG() }), StrokeKind::Inside);
                if !error && focus > 0.0 {
                    accent_outline(p, r, 8.0, focus, ground);
                }
                TEXT()
            }
        }
    }

    /// The box of a message, and what its icon and its text are drawn in.
    fn note(&self, error: bool) -> (eframe::egui::Frame, Color32, Color32) {
        (eframe::egui::Frame::NONE.fill(RAISED()).stroke(Stroke::new(1.0, LINE_STRONG())).corner_radius(10), if error { ERROR() } else { LINK() }, TEXT())
    }

    /// Round what has the keyboard; `large` for what stands alone, such as a button.
    fn focus(&self, p: &Painter, r: Rect, large: bool) {
        let (radius, stroke) = if large { (10.0, Stroke::new(1.5, LINK())) } else { (5.0, Stroke::new(1.0, fade(LINK(), 0.7))) };
        p.rect_stroke(r, radius, stroke, StrokeKind::Inside);
    }

    /// Behind the title of a section, which stands in `r`.
    fn head(&self, _p: &Painter, _r: Rect) {}

    /// Over a dialog or the palette, which is `t` open.
    fn sheet(&self, _p: &Painter, _r: Rect, _t: f32) {}

    /// On the line between two panes. `t` is how much it is pointed at or held.
    fn seam(&self, p: &Painter, r: Rect, t: f32) {
        let along = |q: Pos2| if r.width() > r.height() { (q.x - r.left()) / r.width() } else { (q.y - r.top()) / r.height() };
        p.add(gradient(r, [0.0; 4], 1.0, |q| fade(accent(along(q)), t * 0.8)));
    }

    /// Whether the map of the file is drawn behind this theme's background, which may have its own.
    fn map(&self) -> bool {
        true
    }

    /// The part of the file that is on screen, on the map of the whole.
    fn view(&self, p: &Painter, r: Rect, _map: Rect, t: f32) {
        p.rect(r, 5.0, fade(LINK(), 0.10 + 0.08 * t), Stroke::new(1.0, fade(LINK(), 0.45 + 0.4 * t)), StrokeKind::Inside);
    }

    /// A jump, beside the listing.
    fn arrow(&self, p: &Painter, a: &Arrow) {
        let c = if a.taken == Some(true) || a.lit { LINK() } else { LINE_STRONG() };
        if a.taken == Some(false) {
            p.extend(Shape::dashed_line(a.path, Stroke::new(1.0, c), 3.0, 3.0));
        } else {
            let stroke = Stroke::new(if a.taken == Some(true) { 1.5 } else { 1.0 }, c);
            p.add(if let [a, b] = *a.path { Shape::line_segment([a, b], stroke) } else { Shape::line(a.path.to_vec(), stroke) });
        }
        if let Some((at, dir)) = a.head {
            p.add(Shape::convex_polygon(vec![at + dir * 3.5, at + dir.rot90() * 2.5, at - dir.rot90() * 2.5], c, Stroke::NONE));
        }
    }

    /// A hexagon in the accent with a caret inside.
    fn logo(&self, p: &Painter, rect: Rect, alpha: f32) {
        let c = rect.center();
        let r = rect.width() / 2.0;
        let pt = |i: usize, r: f32| {
            let a = std::f32::consts::FRAC_PI_3 * i as f32 - std::f32::consts::FRAC_PI_2;
            c + vec2(a.cos(), a.sin()) * r
        };
        let w = (rect.width() * 0.1).max(1.4);
        for i in 0..6 {
            // Short runs of solid colour read as a gradient at this size.
            for k in 0..6 {
                let at = |f: f32| pt(i, r) + (pt(i + 1, r) - pt(i, r)) * f;
                let (a, b) = (at(k as f32 / 6.0), at((k + 1) as f32 / 6.0 + 0.02));
                let t = ((a.x - rect.left()) + (a.y - rect.top())) / (rect.width() * 2.0);
                p.line_segment([a, b], Stroke::new(w, fade(accent(t), alpha)));
            }
            p.circle_filled(pt(i, r), w / 2.0, fade(accent(((pt(i, r).x - rect.left()) + (pt(i, r).y - rect.top())) / (rect.width() * 2.0)), alpha));
        }
        p.rect_filled(Rect::from_center_size(c, vec2(w * 1.1, r * 0.8)), w * 0.4, fade(HERE(), alpha));
    }

    /// The name of the program on the start screen.
    fn word(&self, p: &Painter, at: Pos2, alpha: f32) {
        p.text(at, Align2::CENTER_CENTER, "hexed", word(34.0), fade(TEXT(), alpha));
    }

    /// Round a place where something just happened; `t` goes from 1 to 0.
    fn ring(&self, p: &Painter, r: Rect, m: Moment, t: f32) {
        match m {
            // One ring contracting onto the target.
            Moment::Jump => drop(p.rect_stroke(r.expand(t * 9.0), 5.0 + t * 6.0, Stroke::new(1.5, fade(HERE(), t)), StrokeKind::Outside)),
            Moment::Break => drop(p.circle_stroke(r.center(), 16.0 - 12.0 * t, Stroke::new(1.0, fade(STOP(), t)))),
            Moment::Crash => drop(p.circle_stroke(r.center(), 16.0 - 12.0 * t, Stroke::new(1.0, fade(ERROR(), t)))),
            _ => {}
        }
    }

    /// Numbers of the theme's own for its shader. What it has to remember it keeps in `ctx`.
    fn feed(&self, _ctx: &Context, _f: &Frame, _places: &[(Place, Rect)], _own: &mut [[f32; 4]; 32]) {}
}

/// Radii clockwise from the upper left, as a box takes them.
pub fn rounding(r: [f32; 4]) -> CornerRadius {
    CornerRadius { nw: r[0] as u8, ne: r[1] as u8, se: r[2] as u8, sw: r[3] as u8 }
}

trait ToPixels {
    fn round_to(self, ppp: f32) -> Self;
}
impl ToPixels for Rect {
    fn round_to(self, ppp: f32) -> Self {
        use eframe::egui::emath::GuiRounding;
        self.round_to_pixels(ppp)
    }
}

