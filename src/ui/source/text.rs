//! Draws a text as an editor does: numbers, colours, a margin, and what stands beside the lines.
use crate::{
    re::source::{Ink, Text},
    ui::{
        anim,
        cut,
        theme::{self, *},
        themes::{Here, Mark, Wash, Weight},
        widgets::{accent_rect, bring, galley, plural},
    },
};
use eframe::egui::{
    Align2, Color32, CursorIcon, FontId, Galley, Id, PointerButton, Pos2, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2,
    text::{CCursor, LayoutJob, TextFormat},
    vec2,
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

pub(super) const LINE_H: f32 = 20.0;
pub(super) const SIZE: f32 = 12.0;
const TAB: usize = 4;
/// For breakpoints and the arrow.
pub(super) const MARGIN: f32 = 26.0;

/// Of a line with more characters only the part that can be seen is laid out, in steps of this many.
const PART: usize = 128;

/// Where one looks and marks in a text. Lines count from 1, columns are bytes.
#[derive(Default)]
pub(super) struct Eye {
    pub caret: (u32, u32),
    pub anchor: Option<(u32, u32)>,
    /// A line to bring into view, and whether the text is another one.
    pub go: Option<(u32, bool)>,
    /// The card of what is at the caret is asked for, until the caret moves.
    pub peek: bool,
    /// Lines that fit, for a page up or down.
    pub rows: u32,
    /// The height at which the text was drawn last, and whether the line of the caret could be seen.
    pub room: (f32, bool),
    /// The height of what stood above the text then, and how far the text was scrolled.
    above: Option<(f32, f32)>,
    /// The lines that were seen last.
    pub seen: Range<u32>,
    page: Drawing,
    /// The arrow is being moved: the line it came from, and the one it is over.
    drag: Option<(u32, u32)>,
    /// How many texts there were. Each scrolls for itself: the end of a short one would pull a long one
    /// back to it.
    turn: u32,
    /// How far down the text was scrolled, and where it is to be instead.
    down: f32,
    pub to: Option<f32>,
    /// Since when lines are on their way from where they stood in the text before, by how much. A line
    /// that was not there comes up out of the dark.
    pub moves: Option<(f64, Vec<Option<f32>>)>,
    /// A part of a line that something is to be put over.
    pub spot: Option<(u32, Range<u32>)>,
    /// What a screen reader calls the text.
    pub called: Option<&'static str>,
    /// The text was made anew, and what one looks at went from this line to that one. For who draws the lines
    /// elsewhere than below each other.
    pub stays: Option<(u32, u32)>,
}

/// Seconds for that.
const GLIDE: f64 = 0.22;

/// What was worked out for a text, while that is shown.
#[derive(Default)]
struct Drawing {
    text: Option<Arc<Text>>,
    /// Of the theme the lines are drawn in.
    theme: u64,
    /// The lines that can be seen.
    lines: HashMap<u32, Arc<Letters>>,
    /// The longest line that was seen. There is room for it from then on.
    wide: f32,
    /// Lines with values that were measured, the longest of them, and how far that has to be seen.
    valued: HashSet<u32>,
    whole: usize,
    keep: usize,
}

impl Eye {
    /// Look at a line of another text, or of the same one. What is far away is like another one.
    pub fn go(&mut self, at: (u32, u32), other: bool) {
        let near = self.seen.start.saturating_sub(self.rows)..self.seen.end + self.rows;
        let other = other || self.go.is_some_and(|g| g.1) || !near.contains(&at.0);
        self.put(at, false);
        self.go = Some((at.0, other));
    }

    /// Look at the line of the caret, if it is out of sight.
    pub fn again(&mut self) {
        if !self.room.1 {
            self.go = self.go.or(Some((self.caret.0, false)));
        }
    }

    /// The text is made anew: `was` is the line in the old one for each line of the new one. What one looks
    /// at stays at its height, and the rest glides to where it is now.
    pub fn remade(&mut self, was: &[Option<u32>], now: f64) {
        let stays = if self.room.1 { self.caret.0 } else { self.seen.start };
        let new = |old: u32| was.iter().position(|w| w.is_some_and(|w| w >= old)).map_or(was.len(), |i| i) as u32 + 1;
        let by = |n: usize| (new(stays) as f32 - stays as f32) - (n as f32 + 1.0);
        let moves: Vec<Option<f32>> = was.iter().enumerate().map(|(n, w)| Some((w.as_ref().map(|w| *w as f32)? + by(n)) * LINE_H)).collect();
        self.stays = Some((stays, new(stays)));
        self.to = Some((self.down + (new(stays) as f32 - stays as f32) * LINE_H).max(0.0));
        if moves.iter().any(|m| *m != Some(0.0)) && !anim::reduced() {
            self.moves = Some((now, moves));
        }
        (self.caret.0, self.anchor) = (new(self.caret.0).min(was.len().max(1) as u32), None);
    }

    /// Put the caret somewhere, with the selection reaching there if it is `kept`.
    pub fn put(&mut self, at: (u32, u32), kept: bool) {
        self.anchor = kept.then(|| self.anchor.unwrap_or(self.caret));
        (self.caret, self.peek) = (at, false);
    }

    /// The same by keyboard, which the text follows.
    pub fn step(&mut self, at: (u32, u32), kept: bool) {
        self.put(at, kept);
        self.go = Some((at.0, false));
    }

    /// The lines as they are drawn at `rows`.
    pub fn lay(&mut self, ui: &Ui, text: &Arc<Text>, rows: &[Row], sides: &[Beside], clip: Rect) -> Vec<Line> {
        let font = mono(SIZE);
        let page = &mut self.page;
        let width = |c: char| ui.fonts_mut(|f| f.glyph_width(&font, c));
        let same = std::mem::replace(&mut page.theme, version()) == version();
        page.lines.retain(|n, _| same && rows.binary_search_by_key(n, |r| r.n).is_ok());
        rows.iter().zip(sides).map(|(r, b)| {
            let kept = page.lines.get(&r.n).filter(|l| l.idle == b.idle && l.told == b.colors).cloned();
            let all = kept.unwrap_or_else(|| Arc::new(Letters::new(text, r.n, &b.idle, &b.colors, width)));
            page.lines.insert(r.n, all.clone());
            Line::new(ui, all, clip.left() - r.x..clip.right() - r.x, &font)
        }).collect()
    }

    /// Forget how the lines of another text were drawn.
    pub fn of(&mut self, text: &Arc<Text>) {
        if self.page.text.as_ref().is_none_or(|t| !Arc::ptr_eq(t, text)) {
            self.page = Drawing { text: Some(text.clone()), wide: self.page.wide, whole: self.page.whole, keep: self.page.keep, ..Default::default() };
        }
    }

    pub fn selection(&self) -> Option<Range<(u32, u32)>> {
        let a = self.anchor.filter(|a| *a != self.caret)?;
        Some(a.min(self.caret)..a.max(self.caret))
    }

    /// What is selected, or the line of the caret.
    pub fn copied(&self, text: &Text) -> String {
        let Some(s) = self.selection() else { return format!("{}\n", text.line(self.caret.0)) };
        let line = |n: u32| {
            let l = text.line(n);
            let from = if n == s.start.0 { l.floor_char_boundary(s.start.1 as usize) } else { 0 };
            let to = if n == s.end.0 { l.floor_char_boundary(s.end.1 as usize) } else { l.len() };
            &l[from..to.max(from)]
        };
        (s.start.0..=s.end.0).map(line).collect::<Vec<_>>().join("\n")
    }
}

/// The breakpoints of a line, shown as one.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Dot {
    pub count: usize,
    pub on: bool,
    pub conditional: bool,
    /// Why none of them stops here now.
    pub why: Option<Arc<str>>,
}

impl Dot {
    /// Together with another one on the same line.
    pub fn and(self, other: Self) -> Self {
        let stops = |d: &Self| d.on && d.why.is_none();
        let why = if stops(&self) || stops(&other) { None } else { self.why.or(other.why) };
        Self { count: self.count + other.count, on: self.on || other.on, conditional: self.conditional || other.conditional, why }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Arrow {
    Next,
    /// The next instruction of a stop that is over, or an outer call.
    Then,
}

/// A value behind a line.
#[derive(Clone, Default)]
pub(super) struct Value {
    pub text: String,
    /// All of it, if `text` is only how it begins.
    pub whole: Option<String>,
    /// It is another one than at the stop before, and how much that still glows.
    pub changed: bool,
    pub glow: f32,
}

impl Value {
    pub fn whole(&self) -> &str {
        self.whole.as_deref().unwrap_or(&self.text)
    }
}

/// What stands beside a line.
#[derive(Clone, Default)]
pub(super) struct Beside {
    pub dot: Option<Dot>,
    /// Whether a breakpoint can be set here.
    pub code: bool,
    pub arrow: Option<Arrow>,
    /// It goes on with what the line above began, which has the arrow for both.
    pub rest: bool,
    pub ran: Option<bool>,
    /// The line belongs to what is pointed at elsewhere.
    pub lit: bool,
    /// The place at the cursor, as the name that says what it is.
    pub here: Option<Range<u32>>,
    /// Other places on the line that are the same thing as what is at the caret.
    pub same: Vec<Range<u32>>,
    /// Names in branches that do not apply.
    pub idle: Vec<Range<u32>>,
    /// Colours of parts where more is known of them than how they are written.
    pub colors: Vec<(Range<u32>, Color32)>,
    pub values: Vec<Value>,
}

impl Beside {
    /// The line with all that stands beside it, in words.
    fn said(&self, n: u32, line: &str) -> String {
        let mut out = format!("Line {n}: {line}");
        for v in &self.values {
            out += &format!("; {}", v.whole());
        }
        match self.arrow.filter(|_| !self.rest) {
            Some(Arrow::Next) => out += "; next",
            Some(Arrow::Then) => out += "; in a call",
            None => {}
        }
        if self.lit {
            out += "; pointed at";
        }
        if let Some(d) = &self.dot {
            out += &format!("; {}{}", plural(d.count as u64, "breakpoint", "breakpoints"), if d.on { "" } else { ", off" });
            if let Some(why) = &d.why {
                out += &format!(". {why}");
            }
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Zone {
    Margin,
    /// The numbers, while a click there runs to the line.
    Number,
    Text,
    Value,
}

/// What the pointer did.
pub(super) struct Touch {
    pub resp: Response,
    /// Line and column under the pointer.
    pub at: Option<(Zone, u32, u32)>,
    /// Where the value of the line of the caret is, and the caret.
    pub value: Option<Rect>,
    pub caret: Option<Rect>,
    /// Where `Eye::spot` is.
    pub spot: Option<Rect>,
    /// The text was dragged over, so a click is none.
    pub dragged: bool,
    /// The line that the arrow was dropped on.
    pub moved: Option<u32>,
    /// How far below what can be seen, or above it, something is dragged to.
    pub beyond: f32,
}

/// Where a line is drawn that can be seen.
pub(super) struct Row {
    pub n: u32,
    /// From the margin to where values end.
    pub rect: Rect,
    /// Where the text begins.
    pub x: f32,
    /// How far below its place it still is, on the way from where it was, and how much of it is there yet.
    pub by: f32,
    pub alpha: f32,
}

/// What the lines are drawn on, and how a place there leads to one of them.
pub(super) struct Ground<'a> {
    pub clip: Rect,
    /// How far a row reaches before its text, if that is not scrolled.
    pub gutter: f32,
    pub margin: bool,
    /// A click before the text runs to the line.
    pub runs: bool,
    pub numbers: bool,
    /// Where the values stand, counted from where the text begins. Otherwise each stands behind its line.
    pub column: Option<f32>,
    /// The line at a place, if there is one.
    pub under: &'a dyn Fn(Pos2) -> Option<u32>,
    /// The line that the caret goes to for a place.
    pub near: &'a dyn Fn(Pos2) -> Option<u32>,
}

pub(super) fn color(ink: Ink) -> Color32 {
    match ink {
        Ink::Name => mix(DIM(), TEXT(), 0.82),
        Ink::Keyword => FLOW(),
        Ink::Number => NUMBER(),
        Ink::Quote => QUOTE(),
        Ink::Comment => COMMENT(),
        Ink::Directive => mix(DIM(), LINK(), 0.45),
        Ink::Sign => SIGN(),
    }
}

fn weight(ink: Ink) -> Weight {
    let kind = match ink {
        Ink::Keyword => theme::Role::FLOW,
        Ink::Number => theme::Role::NUMBER,
        Ink::Comment => theme::Role::COMMENT,
        _ => theme::Role::TEXT,
    };
    (world().spec().token)(kind)
}

/// What is drawn of a line, with tabs as spaces, and the way back to its bytes.
struct Letters {
    all: Vec<char>,
    /// The byte column of every character, and of the end.
    cols: Vec<u32>,
    /// The colours and weights, each up to a character.
    colors: Vec<(usize, Color32, Weight)>,
    /// Up to this byte column it is not covered by a value: a comment at the end may be.
    keep: u32,
    /// Where every character of a long line begins, and the end.
    xs: Vec<f32>,
    idle: Vec<Range<u32>>,
    told: Vec<(Range<u32>, Color32)>,
}

impl Letters {
    fn new(text: &Text, n: u32, idle: &[Range<u32>], told: &[(Range<u32>, Color32)], width: impl Fn(char) -> f32) -> Self {
        let s = text.line(n);
        let mut out = Self { all: vec![], cols: vec![], colors: vec![], keep: 0, xs: vec![], idle: idle.to_vec(), told: told.to_vec() };
        let mut add = |part: Range<usize>, c: Color32, w: Weight| {
            for (i, ch) in s[part.clone()].char_indices() {
                let n = if ch == '\t' { TAB - out.all.len() % TAB } else { 1 };
                let ch = match ch {
                    '\t' => ' ',
                    c if c.is_control() => '\u{B7}',
                    c => c,
                };
                out.all.extend(std::iter::repeat_n(ch, n));
                out.cols.extend(std::iter::repeat_n((part.start + i) as u32, n));
            }
            out.colors.push((out.all.len(), c, w));
        };
        let mut at = 0;
        for (r, ink) in text.inks(n) {
            add(at..r.start, DIM(), Weight::Normal);
            let dead = idle.iter().any(|i| i.start <= r.start as u32 && r.end as u32 <= i.end);
            let known = told.iter().find(|t| t.0.start <= r.start as u32 && r.start < t.0.end as usize).map_or_else(|| color(ink), |t| t.1);
            add(r.clone(), if dead { mix(BG(), FAINT(), 0.75) } else { known }, weight(ink));
            at = r.end;
            if ink != Ink::Comment {
                out.keep = at as u32;
            }
        }
        add(at..s.len(), DIM(), Weight::Normal);
        out.cols.push(s.len() as u32);
        if text.is_cut(n) {
            out.all.push('…');
            out.colors.push((out.all.len(), FAINT(), Weight::Normal));
        }
        if out.all.len() > 2 * PART {
            let mut x = 0.0;
            out.xs.push(x);
            out.xs.extend(out.all.iter().map(|c| {
                x += width(*c);
                x
            }));
        }
        out
    }

    /// The character at a byte column.
    fn nth(&self, col: u32) -> usize {
        self.cols.partition_point(|c| *c < col).min(self.cols.len() - 1)
    }
}

/// The part of a line that is laid out.
pub(super) struct Line {
    all: Arc<Letters>,
    galley: Arc<Galley>,
    /// Its characters, and where they begin.
    part: Range<usize>,
    left: f32,
}

impl Line {
    /// `seen` is what can be seen of its width.
    fn new(ui: &Ui, all: Arc<Letters>, seen: Range<f32>, font: &FontId) -> Self {
        let near = |x: f32| all.xs.partition_point(|at| *at < x) / PART;
        let part = if all.xs.is_empty() { 0..all.all.len() } else { near(seen.start).saturating_sub(1) * PART..((near(seen.end) + 1) * PART).min(all.all.len()) };
        let mut job = LayoutJob::default();
        let mut at = 0;
        for &(to, c, w) in &all.colors {
            let run = at.max(part.start)..to.min(part.end);
            if !run.is_empty() {
                job.append(&all.all[run].iter().collect::<String>(), 0.0, TextFormat::simple(mono_in(w, font.size), c));
            }
            at = to;
        }
        job.wrap.max_width = f32::INFINITY;
        Self { galley: ui.painter().layout_job(job), left: all.xs.get(part.start).copied().unwrap_or(0.0), part, all }
    }

    fn width(&self) -> f32 {
        self.all.xs.last().copied().unwrap_or(self.galley.size().x)
    }

    fn x_of(&self, i: usize) -> f32 {
        if (self.part.start..=self.part.end).contains(&i) {
            self.left + self.galley.pos_from_cursor(CCursor::new(i - self.part.start)).left()
        } else {
            self.all.xs[i]
        }
    }

    fn x(&self, col: u32) -> f32 {
        self.x_of(self.all.nth(col))
    }

    fn col(&self, x: f32, near: bool) -> u32 {
        // The gap nearest the pointer for the caret, the character under it for its meaning.
        let i: usize = if self.all.xs.is_empty() || (self.left..self.left + self.galley.size().x).contains(&x) {
            self.part.start + usize::from(self.galley.cursor_from_pos(vec2(x - self.left, 1.0)).index)
        } else {
            self.all.xs.partition_point(|at| *at <= x)
        };
        let i = i.min(self.all.cols.len() - 1);
        self.all.cols[if !near && i > 0 && self.x_of(i) > x { i - 1 } else { i }]
    }
}

/// Draw the lines that can be seen into all that is left of `ui`. `beside` says what stands beside them,
/// `valued` which lines have values, also where nobody sees them. In a `margin` breakpoints can be set, and
/// if it says so a click on a number runs to that line.
pub(super) fn show(ui: &mut Ui, id: Id, text: &Arc<Text>, eye: &mut Eye, margin: Option<bool>, valued: impl Iterator<Item = u32>, beside: impl FnOnce(&mut Ui, Range<u32>) -> Vec<Beside>) -> Touch {
    let ctx = ui.ctx().clone();
    let font = mono(SIZE);
    let small = mono(11.0);
    let cw = ui.fonts_mut(|f| f.glyph_width(&small, '0'));
    let area = ui.available_rect_before_wrap();
    let count = text.count();
    let digits = count.max(100).ilog10() as f32 + 1.0;
    let (runs, margin) = (margin == Some(true), margin.is_some());
    let left = if margin { MARGIN } else { 8.0 };
    let gutter = left + digits * cw + 14.0;
    let page = (area.height() / LINE_H).max(1.0);
    eye.rows = page as u32;
    if eye.room.1 && eye.room.0 != area.height() {
        // What one looks at stays in view when other panes take room.
        eye.go = eye.go.or(Some((eye.caret.0, false)));
    }
    // Below the last line there is half a page of nothing.
    let height = count as f32 * LINE_H + (area.height() - LINE_H * 2.0).max(0.0) * 0.5;
    let want = eye.go.take();
    let to = eye.to.take().filter(|_| want.is_none());
    if let Some((_, true)) = want {
        eye.moves = None;
        eye.turn = eye.turn.wrapping_add(1);
        eye.page = Drawing::default();
    }
    let mut scroll = ScrollArea::both().id_salt(("source-lines", eye.turn)).auto_shrink(false);
    if let Some((line, true)) = want {
        // Another text begins where one wants to look, a third from the top.
        let top = (line as f32 - 1.0) * LINE_H - area.height() / 3.0;
        scroll = scroll.vertical_scroll_offset(top.min(height - area.height()).max(0.0)).horizontal_scroll_offset(0.0);
    }
    // The row of callers comes and goes with a step, and must not push the text up and down.
    let above = area.top() - ui.max_rect().top();
    if let Some((was, offset)) = eye.above.filter(|a| a.0 != above)
        && !matches!(want, Some((_, true)))
    {
        scroll = scroll.vertical_scroll_offset((offset + above - was).max(0.0));
    }
    if let Some(to) = to {
        scroll = scroll.vertical_scroll_offset(to.min((height - area.height()).max(0.0)));
    }
    let k = eye.moves.as_ref().map_or(0.0, |m| anim::decay(&ctx, m.0, GLIDE));
    if k == 0.0 {
        eye.moves = None;
    }
    eye.of(text);
    let out = scroll.show_viewport(ui, |ui, view| {
        let origin = ui.max_rect().min;
        let first = (view.top() / LINE_H).floor().max(0.0) as u32 + 1;
        let last = ((view.bottom() / LINE_H).ceil() as u32).min(count);
        let visible = first..last.max(first - 1) + 1;
        let clip = ui.clip_rect();
        let y_of = |n: u32| origin.y + (n as f32 - 1.0) * LINE_H;
        eye.room = (area.height(), clip.y_range().contains(y_of(eye.caret.0) + LINE_H / 2.0) || want.is_some());
        eye.seen = visible.clone();
        let sides = beside(ui, visible.clone());
        let text_x = origin.x + gutter;
        let rows: Vec<Row> = visible.clone().map(|n| {
            // From where it was, or up out of the dark.
            let moved = eye.moves.as_ref().and_then(|m| m.1.get(n as usize - 1)).copied().unwrap_or(Some(0.0));
            Row { n, rect: Rect::from_min_size(pos2(clip.left(), y_of(n)), vec2(clip.width(), LINE_H)), x: text_x, by: moved.unwrap_or(0.0) * k, alpha: if moved.is_none() { 1.0 - k } else { 1.0 } }
        }).collect();
        let lines = eye.lay(ui, text, &rows, &sides, clip);
        let page = &mut eye.page;
        page.wide = lines.iter().map(Line::width).fold(page.wide, f32::max);
        ui.set_min_size(vec2(gutter + page.wide + 40.0, height));

        let inner = clip.with_min_x(clip.left() + gutter - 4.0);
        if let Some((line, false)) = want {
            let (up, beside) = ((LINE_H * 2.0).min(clip.height() / 4.0), 40.0_f32.min(inner.width() / 4.0));
            let (y, x) = (y_of(line), lines.get(line.wrapping_sub(first) as usize).map(|l| text_x + l.x(eye.caret.1)));
            let x = x.filter(|x| !(inner.left()..=inner.right() - beside).contains(x));
            let to = if y < clip.top() + up || y + LINE_H > clip.bottom() - up || x.is_some() {
                let wide = x.map_or(clip.x_range(), |x| (x - gutter - beside..=x + beside).into());
                let high = (LINE_H * 4.0).min(clip.height() / 3.0);
                Rect::from_x_y_ranges(wide, y - high..=y + LINE_H + high)
            } else {
                clip
            };
            bring(ui, to, ui.style().scroll_animation);
        }
        // ---- Where values stand
        let (right, width) = (clip.right() - 8.0, ui.fonts_mut(|f| f.glyph_width(&font, '0')));
        // The column only ever moves to the right, and never for a line that merely comes into view.
        for n in valued {
            if page.valued.insert(n) {
                let l = Letters::new(text, n, &[], &[], |_| 0.0);
                (page.whole, page.keep) = (page.whole.max(l.all.len()), page.keep.max(l.nth(l.keep)));
            }
        }
        let whole = page.whole as f32 * width + 28.0;
        // Without room for that they stand behind what has to be seen, over the comments.
        let (fits, most) = (text_x + whole + 150.0 <= right, (right - 150.0 - text_x).max(0.0));
        let column = if fits { whole } else { most.min(page.keep as f32 * width + 20.0) };
        let line_at = |p: Pos2| ((p.y - origin.y) / LINE_H).floor().clamp(0.0, count.saturating_sub(1) as f32) as u32 + 1;
        let ground = Ground {
            clip,
            gutter,
            margin,
            runs,
            numbers: true,
            column: Some(column),
            under: &|p| (clip.contains(p) && (p.y - origin.y) / LINE_H < count as f32).then(|| line_at(p)),
            near: &|p| Some(line_at(p)),
        };
        let touch = paint(ui, id, text, eye, &rows, &lines, &sides, &ground);
        if touch.beyond != 0.0 {
            ui.scroll_with_delta(vec2(0.0, -touch.beyond * anim::dt(&ctx) * 14.0));
            ctx.request_repaint();
        }
        touch
    });
    eye.above = Some((above, out.state.clamped_offset().y));
    eye.down = out.state.clamped_offset().y;
    out.inner
}

/// Draw lines, the rows of which are in their order, and take what the pointer does on them.
#[expect(clippy::too_many_arguments)]
pub(super) fn paint(ui: &mut Ui, id: Id, text: &Text, eye: &mut Eye, rows: &[Row], lines: &[Line], sides: &[Beside], ground: &Ground) -> Touch {
    let ctx = ui.ctx().clone();
    let small = mono(11.0);
    let Ground { clip, gutter, margin, runs, .. } = *ground;
    let nth = |n: u32| rows.binary_search_by_key(&n, |r| r.n).ok();
    let side = |n: u32| nth(n).and_then(|i| sides.get(i));
    // Rows are there for screen readers, below what takes the pointer.
    for (r, b) in rows.iter().zip(sides) {
        ui.interact(r.rect, id.with(("line", r.n)), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, b.said(r.n, text.line(r.n).trim())));
    }
    let resp = ui.interact(clip, id, Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, eye.called.unwrap_or("Source text")));
    let col_at = |n: u32, p: Pos2, near: bool| nth(n).map_or(0, |i| lines[i].col(p.x - rows[i].x, near));
    let value_x = |n: u32| {
        let i = nth(n)?;
        let (l, x) = (&lines[i], rows[i].x);
        let keep = x + l.x(l.all.keep) + 14.0;
        let width = value_width(ui, &sides.get(i)?.values, &small).min(70.0);
        Some((x + ground.column.unwrap_or(l.width() + 20.0)).min(rows[i].rect.right() - 8.0 - width).max(keep))
    };

    // ---- The pointer
    let over = resp.hover_pos().or(resp.interact_pointer_pos());
    let zone = over.and_then(|p| Some((p, (ground.under)(p)?))).map(|(p, n)| {
        let (left, x) = nth(n).map_or((clip.left(), clip.left() + gutter), |i| (rows[i].rect.left(), rows[i].x));
        let zone = if p.x < left + if margin { MARGIN - 4.0 } else { 0.0 } {
            Zone::Margin
        } else if runs && ground.numbers && p.x < left + gutter - 4.0 && side(n).is_some_and(|b| b.code || b.arrow == Some(Arrow::Next)) {
            Zone::Number
        } else if side(n).is_some_and(|b| !b.values.is_empty()) && value_x(n).is_some_and(|x| p.x >= x - 4.0) {
            Zone::Value
        } else {
            Zone::Text
        };
        let col = if zone == Zone::Text && p.x >= x + nth(n).map_or(0.0, |i| lines[i].width()) { u32::MAX } else { col_at(n, p, false) };
        (zone, n, col)
    });
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) || resp.secondary_clicked() {
        resp.request_focus();
    }
    let mut beyond = 0.0;
    if let Some((p, line)) = resp.interact_pointer_pos().and_then(|p| Some((p, (ground.near)(p)?))) {
        let at = (line, col_at(line, p, true));
        let in_text = zone.is_none_or(|z| z.0 == Zone::Text);
        let pressed = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
        if pressed {
            let grip = zone.filter(|z| runs && matches!(z.0, Zone::Margin | Zone::Number)).map(|z| z.1);
            eye.drag = grip.filter(|n| side(*n).is_some_and(|b| b.arrow == Some(Arrow::Next))).map(|n| (n, n));
        }
        if pressed && in_text {
            eye.put(at, shift);
        } else if resp.secondary_clicked() && in_text && !eye.selection().is_some_and(|s| s.contains(&at)) {
            eye.put(at, false);
        } else if resp.dragged_by(PointerButton::Primary) && ui.input(|i| i.pointer.is_decidedly_dragging()) && (eye.drag.is_some() || zone.is_none_or(|z| !matches!(z.0, Zone::Margin | Zone::Number))) {
            match &mut eye.drag {
                Some(d) => d.1 = at.0,
                None => eye.put(at, true),
            }
            beyond = (p.y - clip.bottom()).max(0.0) - (clip.top() - p.y).max(0.0);
        }
    }
    let moved = eye.drag.filter(|_| resp.drag_stopped()).map(|d| d.1).filter(|to| eye.drag.is_some_and(|d| d.0 != *to));
    if !resp.is_pointer_button_down_on() {
        eye.drag = None;
    }
    if resp.double_clicked()
        && let Some((Zone::Text, n, col)) = zone
        && let Some((r, _)) = text.inks(n).into_iter().find(|(r, _)| r.contains(&(col as usize)))
    {
        (eye.anchor, eye.caret) = (Some((n, r.start as u32)), (n, r.end as u32));
    }
    if resp.hovered() && zone.is_some_and(|z| matches!(z.0, Zone::Margin | Zone::Number)) {
        ctx.set_cursor_icon(CursorIcon::PointingHand);
    }

    // ---- The text
    let focus = resp.has_focus();
    let selection = eye.selection();
    let (mut value, mut caret, mut spot) = (None, None, None);
    let mut unfolds = None;
    cut::still(ui, clip);
    for ((at, line), b) in rows.iter().zip(lines).zip(sides) {
        let (n, text_x) = (at.n, at.x);
        let row = at.rect.translate(vec2(0.0, at.by));
        let mut on = ui.painter().with_clip_rect(Rect::from_x_y_ranges(row.left() + gutter - 4.0..=row.right(), clip.y_range()).intersect(clip));
        on.multiply_opacity(at.alpha);
        let y = row.center().y;
        let band = row.shrink2(vec2(2.0, 0.0));
        let wash = |w| world().wash(ui.painter(), w, &[(band, [5.0; 4])]);
        match b.arrow {
            Some(Arrow::Next) => wash(Wash::NextRow),
            Some(Arrow::Then) => wash(Wash::Then),
            None => {}
        }
        if b.lit {
            wash(Wash::Lit);
        }
        let current = b.here.is_some();
        if current && b.arrow.is_none() {
            world().here(ui.painter(), Here::Line, band, 1.0);
        } else if focus && eye.caret.0 == n && b.arrow.is_none() {
            ui.painter().rect_filled(band, 5.0, fade(TEXT(), 0.045));
        }
        if let Some(s) = selection.as_ref().filter(|s| (s.start.0..=s.end.0).contains(&n)) {
            let from = if n == s.start.0 { line.x(s.start.1) } else { 0.0 };
            let to = if n == s.end.0 { line.x(s.end.1) } else { line.width() + 6.0 };
            let part = Rect::from_min_max(pos2(text_x + from, row.top()), pos2(text_x + to.max(from), row.bottom()));
            world().wash(&on, Wash::Select { strong: focus, over: None }, &[(part, [3.0; 4])]);
        }
        if let Some(h) = b.here.as_ref().filter(|h| !h.is_empty()) {
            let r = Rect::from_min_max(pos2(text_x + line.x(h.start) - 2.0, row.top() + 2.5), pos2(text_x + line.x(h.end) + 2.0, row.bottom() - 2.5));
            on.rect_filled(r, 3.0, fade(LINK(), 0.22));
        }
        for s in &b.same {
            let r = Rect::from_min_max(pos2(text_x + line.x(s.start) - 1.0, row.top() + 2.5), pos2(text_x + line.x(s.end) + 1.0, row.bottom() - 2.5));
            on.rect_filled(r, 3.0, fade(LINK(), 0.13));
        }
        if let Some((_, s)) = eye.spot.as_ref().filter(|s| s.0 == n) {
            spot = Some(Rect::from_min_max(pos2(text_x + line.x(s.start), row.top()), pos2(text_x + line.x(s.end), row.bottom())));
        }
        let slot = if b.values.is_empty() { None } else { value_x(n) };
        // A comment that a value stands over is not cut in the middle of a word.
        let covered = slot.filter(|x| text_x + line.width() + 8.0 > *x);
        let shown = covered.map_or(on.clip_rect(), |_| on.clip_rect().with_max_x(text_x + line.x(line.all.keep) + 2.0));
        on.with_clip_rect(shown).galley(pos2(text_x + line.left, y - line.galley.size().y / 2.0), line.galley.clone(), TEXT());
        if eye.caret.0 == n {
            caret = Some(Rect::from_min_size(pos2(text_x + line.x(eye.caret.1), row.top()), vec2(1.0, LINE_H)));
        }
        if focus && eye.caret.0 == n && selection.is_none() {
            on.vline(text_x + line.x(eye.caret.1), row.shrink(3.0).y_range(), Stroke::new(1.0, mix(DIM(), TEXT(), 0.6)));
        }
        if let Some(x) = slot {
            let width = value_width(ui, &b.values, &small);
            values(ui, &on, pos2(x, y), row.right() - 8.0, &b.values, &small);
            let hides = covered.is_some() || x + width > row.right() - 8.0 || b.values.iter().any(|v| v.whole.is_some());
            if hides && resp.hovered() && eye.drag.is_none() && zone.is_some_and(|z| z.0 == Zone::Value && z.1 == n) {
                unfolds = Some((row, x, covered.and_then(|_| text.line(n).get(line.all.keep as usize..)).unwrap_or_default().trim(), &b.values));
            }
            if n == eye.caret.0 {
                let left = (x - 6.0).min(row.right() - 94.0).max(row.left());
                value = Some(Rect::from_min_max(pos2(left, row.top()), pos2((x + width + 40.0).clamp(left + 90.0, (row.right() - 4.0).max(left + 90.0)), row.bottom())));
            }
        }

        // ---- Beside it
        if ground.numbers {
            let c = if b.arrow.is_some() || current || eye.caret.0 == n && focus { LINK() } else { FAINT() };
            ui.painter().text(pos2(row.left() + gutter - 10.0, y), Align2::RIGHT_CENTER, n.to_string(), small.clone(), c);
        }
        if margin {
            let over = zone.filter(|z| z.1 == n && resp.hovered() && eye.drag.is_none()).map(|z| z.0);
            beside(ui, row, b, over);
        }
        if eye.drag.is_some_and(|d| d.1 == n && d.0 != n) {
            ui.painter().rect_stroke(band, 5.0, Stroke::new(1.0, fade(HERE(), 0.5)), StrokeKind::Inside);
            arrow(ui, row, Arrow::Then, 1.0);
        }
    }
    // Over the lines, so once they are all there. Each value has a line of its own.
    if let Some((row, x, comment, all)) = unfolds {
        let comment = (!comment.is_empty()).then(|| (comment, COMMENT()));
        let mut job = LayoutJob::default();
        for (s, c) in comment.into_iter().chain(all.iter().map(|v| (v.whole(), if v.changed { mix(DIM(), MOVED(), 0.75) } else { mix(DIM(), TEXT(), 0.6) }))) {
            job.append(if job.is_empty() { "" } else { "\n" }, 0.0, TextFormat::simple(small.clone(), c));
            job.append(s, 0.0, TextFormat::simple(small.clone(), c));
        }
        cut::unfold(ui, clip.with_min_x(clip.left() + gutter - 4.0), row, x, job);
    }
    let dragged = resp.drag_stopped() || eye.selection().is_some();
    Touch { resp, at: zone, value, caret, spot, dragged, moved, beyond }
}

fn value_width(ui: &Ui, all: &[Value], font: &FontId) -> f32 {
    all.iter().map(|v| ui.painter().layout_no_wrap(v.text.clone(), font.clone(), DIM()).size().x + 12.0).sum::<f32>() - 12.0
}

fn galley_dots(on: &eframe::egui::Painter, at: Pos2, font: &FontId) {
    on.text(at, Align2::LEFT_CENTER, "…", font.clone(), FAINT());
}

/// Up to `right`, where what does not fit ends in dots.
fn values(ui: &Ui, on: &eframe::egui::Painter, at: Pos2, right: f32, all: &[Value], font: &FontId) {
    let mut x = at.x;
    for v in all {
        if x >= right {
            break;
        }
        let g = galley(ui, &v.text, font.clone(), if v.changed { mix(DIM(), MOVED(), 0.75) } else { mix(FAINT(), DIM(), 0.6) }, right - x);
        // The first letters of it say nothing.
        if g.elided && right - x < 60.0 {
            galley_dots(on, pos2(x, at.y), font);
            break;
        }
        let w = g.size().x;
        if v.glow > 0.0 {
            accent_rect(on, Rect::from_min_size(pos2(x - 4.0, at.y - 8.0), vec2(w + 8.0, 16.0)), 4.0, 0.35 * v.glow);
        }
        on.galley(pos2(x, at.y - g.size().y / 2.0), g, DIM());
        x += w + 12.0;
    }
}

fn arrow(ui: &Ui, row: Rect, a: Arrow, alpha: f32) {
    let (tip, size) = (pos2(row.left() + 23.0, row.center().y), vec2(6.0, 8.0));
    let mut p = ui.painter().clone();
    p.multiply_opacity(alpha);
    world().mark(&p, tip, if a == Arrow::Next { Mark::Next(size) } else { Mark::Then(size) });
}

/// The margin: a point, the arrow, and whether the line ran. `over` is where the pointer is, if on this line.
fn beside(ui: &Ui, row: Rect, b: &Beside, over: Option<Zone>) {
    let (p, y) = (ui.painter(), row.center().y);
    let dot = pos2(row.left() + 9.0, y);
    match &b.dot {
        // One that waits for its module looks like one that is off.
        Some(d) => world().mark(p, dot, Mark::Breakpoint { on: d.on && d.why.is_none(), logs: false, conditional: d.conditional }),
        None if over == Some(Zone::Margin) && b.code => world().mark(p, dot, Mark::Offer),
        None => {}
    }
    if let Some(d) = b.dot.as_ref().filter(|d| d.count > 1 && b.arrow.is_none()) {
        p.text(pos2(dot.x + 6.0, y + 0.5), Align2::LEFT_CENTER, d.count, theme::ui(9.5), mix(DIM(), STOP(), 0.5));
    }
    if let Some(a) = b.arrow.filter(|_| !b.rest) {
        arrow(ui, row, a, 1.0);
    } else if over == Some(Zone::Number) && !b.rest {
        // A click runs to here.
        arrow(ui, row, Arrow::Next, 0.45);
    }
    if b.ran == Some(true) {
        p.vline(row.left() + MARGIN - 1.0, row.y_range(), Stroke::new(1.0, mix(BG(), LINK(), 0.55)));
    }
}
