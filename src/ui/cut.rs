//! What is cut because there is no room for it, and how the pointer brings out the rest. A line in a menu, a list or a
//! title moves past while the pointer is on its row. In text that is read, the listing and the pseudocode, nothing
//! moves: there it is broken into lines, over what stands below.
//!
//! egui keeps all of a text that it has cut, so the moving is done in one place, once a window is painted, and
//! whoever draws a row need not know of it.
use super::{anim, theme::*, widgets::ink};
use crate::re::phrase::Word;
use eframe::egui::{
    Context, CornerRadius, Galley, Id, LayerId, Pos2, Rect, Shape, Stroke, StrokeKind, Ui,
    epaint::TextShape,
    layers::ShapeIdx,
    pos2,
    text::{LayoutJob, TextFormat, TextWrapping},
    vec2,
};
use std::{hash::Hash, sync::Arc};

/// Seconds that the pointer rests before anything moves, for which either end stays, and for the way back.
const WAIT: f64 = 0.45;
const STAY: f64 = 1.4;
const BACK: f64 = 0.35;
/// Points in a second, as fast as one reads. What is very long goes faster, and has come past after so many seconds.
const SPEED: f32 = 60.0;
const LONGEST: f32 = 9.0;
/// Without motion, how long each part of it is shown, and how much of the room the next one takes.
const PART: f64 = 1.6;
const STEP: f32 = 0.8;
/// So often it goes past, and then rests until the pointer moves again.
const ROUNDS: f64 = 3.0;
/// The pointer has just moved if it was within so many seconds. What comes to be under one that rests keeps still.
const JUST: f32 = 0.3;
/// What is higher than this is no row.
const ROW: f32 = 64.0;

/// A text that is moving in this window.
#[derive(Clone, Copy)]
struct Run {
    key: u64,
    since: f64,
    pass: u64,
}

#[derive(Clone, Default)]
struct Runs(Vec<Run>);

/// The places in this pass where nothing moves.
#[derive(Clone, Default)]
struct Still(u64, Vec<(LayerId, Rect)>);

pub fn install(ctx: &Context) {
    ctx.on_end_pass("cut", Arc::new(|ui| move_on(ui.ctx())));
}

fn here(ctx: &Context, what: &str) -> Id {
    Id::unique(("cut", what)).with(ctx.viewport_id())
}

// ---------------------------------------------------------------- In a row

/// How long it takes for all of a line to go past, and to be back.
fn round(hidden: f32, width: f32, calm: bool) -> f64 {
    if calm { ((hidden / (width * STEP).max(20.0)).ceil() + 1.0) as f64 * PART } else { STAY + (hidden / SPEED.max(hidden / LONGEST)) as f64 + STAY + BACK }
}

/// How far a line has moved to the left after `t` seconds, of which `hidden` has no room in `width`, and when that
/// is another.
fn at(t: f64, hidden: f32, width: f32, calm: bool) -> (f32, f64) {
    let t = t - WAIT;
    if calm {
        let (step, n) = ((width * STEP).max(20.0), (t / PART) as u32);
        let parts = (hidden / step).ceil() as u32 + 1;
        return (((n % parts) as f32 * step).min(hidden), (n + 1) as f64 * PART - t);
    }
    let go = (hidden / SPEED.max(hidden / LONGEST)) as f64;
    let t = t % (STAY + go + STAY + BACK);
    match t {
        t if t < STAY / 2.0 => (0.0, STAY / 2.0 - t),
        t if t < STAY / 2.0 + go => (hidden * ((t - STAY / 2.0) / go) as f32, 0.0),
        t if t < STAY / 2.0 + go + STAY => (hidden, STAY / 2.0 + go + STAY - t),
        t if t < STAY / 2.0 + go + STAY + BACK => {
            let left = 1.0 - ((t - STAY / 2.0 - go - STAY) / BACK) as f32;
            (hidden * left * left, 0.0)
        }
        t => (0.0, STAY + go + STAY + BACK - t),
    }
}

/// How far the line `what` has moved by now. `None` while the pointer has only just come.
fn moved(ctx: &Context, what: impl Hash, hidden: f32, width: f32) -> Option<f32> {
    let (key, now, pass) = (eframe::egui::util::hash(what), ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    // Asked first, as nothing else of the context can be while its data is held.
    let id = here(ctx, "runs");
    let (just, whole) = (ctx.input(|i| i.pointer.time_since_last_movement()) < JUST, WAIT + ROUNDS * round(hidden, width, anim::reduced()));
    let since = ctx.data_mut(|d| {
        let runs: &mut Runs = d.get_temp_mut_or_default(id);
        // Whoever was not drawn in the pass before begins anew.
        runs.0.retain(|r| r.pass + 1 >= pass);
        match runs.0.iter_mut().find(|r| r.key == key) {
            Some(r) => {
                if just && now - r.since > whole {
                    r.since = now;
                }
                r.pass = pass;
                Some(r.since)
            }
            None if just => {
                runs.0.push(Run { key, since: now, pass });
                Some(now)
            }
            None => None,
        }
    });
    let t = now - since?;
    if t > whole {
        return None;
    }
    if t < WAIT {
        ctx.request_repaint_after_secs((WAIT - t) as f32);
        return None;
    }
    let (by, next) = at(t, hidden, width, anim::reduced());
    ctx.request_repaint_after_secs(next as f32);
    Some(by)
}

/// Where the pointer is, the layer that it is on, and the rows there that it is on.
struct Pointer {
    layer: LayerId,
    at: Pos2,
    rows: Vec<Rect>,
}

impl Pointer {
    fn new(ctx: &Context) -> Option<Self> {
        let at = ctx.input(|i| i.pointer.latest_pos())?;
        if ctx.dragged_id().is_some() {
            return None;
        }
        let layer = ctx.layer_id_at(at).unwrap_or(LayerId::background());
        let at = ctx.layer_transform_from_global(layer).map_or(at, |t| t * at);
        let rows = ctx.viewport(|v| {
            let of = |id: &Id| v.this_pass.widgets.get(*id).or_else(|| v.prev_pass.widgets.get(*id));
            v.interact_widgets.contains_pointer.iter().filter_map(of).filter(|w| w.layer_id == layer && w.rect.height() <= ROW).map(|w| w.rect).collect()
        });
        Some(Self { layer, at, rows })
    }

    /// Whether it is on this line, or on the row that the line is in.
    fn on(&self, line: Rect) -> bool {
        line.expand2(vec2(2.0, 5.0)).contains(self.at) || self.rows.iter().any(|r| r.expand(1.0).contains(line.left_center()))
    }
}

/// Nothing moves here in this pass: it is text that is read.
pub fn still(ui: &Ui, place: Rect) {
    let (ctx, pass, id) = (ui.ctx(), ui.ctx().cumulative_pass_nr(), here(ui.ctx(), "still"));
    ctx.data_mut(|d| {
        let s: &mut Still = d.get_temp_mut_or_default(id);
        if s.0 != pass {
            *s = Still(pass, vec![]);
        }
        s.1.push((ui.layer_id(), place));
    });
}

fn is_still(ctx: &Context, layer: LayerId, line: Rect) -> bool {
    let id = here(ctx, "still");
    let s: Still = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    s.0 == ctx.cumulative_pass_nr() && s.1.iter().any(|(l, r)| *l == layer && r.contains(line.left_center()))
}

/// The same for whoever draws a line in pieces, or cuts it in a way of its own: how far it has moved, if it does.
/// `whole` is how wide all of it is, which is only asked where the pointer is.
pub fn passing(ui: &Ui, line: Rect, what: impl Hash, whole: impl FnOnce() -> f32) -> Option<f32> {
    let ctx = ui.ctx();
    let p = Pointer::new(ctx).filter(|p| p.layer == ui.layer_id() && ui.clip_rect().contains(p.at) && p.on(line))?;
    let whole = whole();
    if whole <= line.width() || is_still(ctx, ui.layer_id(), line) {
        return None;
    }
    moved(ctx, (what, line.left() as i32, p.layer), whole - line.width(), line.width())
}

/// Once all of a window is painted: every line that egui has cut and that the pointer is on.
fn move_on(ctx: &Context) {
    let Some(p) = Pointer::new(ctx) else { return };
    let cut: Vec<(usize, Rect, TextShape)> = ctx.graphics(|g| {
        let all = g.get(p.layer).into_iter().flat_map(|l| l.all_entries()).enumerate();
        all.filter_map(|(n, s)| match &s.shape {
            Shape::Text(t) if t.galley.elided && t.galley.job.wrap.max_rows == 1 && t.opacity_factor > 0.0 => Some((n, s.clip_rect, t.clone())),
            _ => None,
        }).collect()
    });
    for (n, clip, t) in cut {
        let width = t.galley.job.wrap.max_width;
        let line = Rect::from_min_size(t.pos, vec2(width, t.galley.size().y));
        if !p.on(line) || !clip.contains(line.left_center()) || is_still(ctx, p.layer, line) {
            continue;
        }
        let mut job = (*t.galley.job).clone();
        job.wrap = TextWrapping::no_max_width();
        let whole = ctx.fonts_mut(|f| f.layout_job(job));
        let hidden = whole.size().x - width;
        if hidden > 0.0 && let Some(by) = moved(ctx, (&whole.job.text, line.left() as i32, p.layer), hidden, width) {
            let clip = clip.intersect(Rect::from_x_y_ranges(line.x_range(), clip.y_range()));
            let shape = Shape::Text(TextShape { pos: t.pos - vec2(by, 0.0), galley: whole, ..t });
            ctx.graphics_mut(|g| g.entry(p.layer).set(ShapeIdx(n), clip, shape));
        }
    }
}

// ---------------------------------------------------------------- In text

/// Words as one text, with the whole of each.
pub fn job(words: &[Word], size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for w in words {
        let (font, color) = ink(w.tone, size);
        job.append(&w.whole().replace(['\n', '\r', '\t'], " "), 0.0, TextFormat::simple(font, color));
    }
    job
}

/// The one behind the other.
pub fn join(job: &mut LayoutJob, more: &LayoutJob) {
    for s in &more.sections {
        job.append(&more.text[s.byte_range.start.0..s.byte_range.end.0], 0.0, s.format.clone());
    }
}

/// Broken into lines where it reaches `width`.
pub fn lines(ui: &Ui, mut job: LayoutJob, width: f32) -> Arc<Galley> {
    job.wrap = TextWrapping::wrap_at_width(width.max(40.0));
    ui.painter().layout_job(job)
}

/// With less than this beside what it belongs to, it goes below that.
const NARROW: f32 = 280.0;
const AROUND: f32 = 7.0;

/// All of what was cut in the line `row`, where its text begins at `from`, over what else there is `within` the pane.
pub fn unfold(ui: &Ui, within: Rect, row: Rect, from: f32, job: LayoutJob) {
    let within = within.shrink(3.0);
    let beside = within.right() - from >= NARROW;
    let left = if beside { from } else { within.left() + AROUND };
    let g = lines(ui, job, within.right() - AROUND - left);
    let size = g.size() + vec2(2.0 * AROUND, 8.0);
    let mut top = if beside { row.center().y - g.rows.first().map_or(0.0, |r| r.size.y) / 2.0 - 4.0 } else { row.bottom() };
    if top + size.y > within.bottom() {
        // Where it stands below its line it must not cover that.
        top = if beside { within.bottom() } else { row.top() } - size.y;
    }
    let r = Rect::from_min_size(pos2(left - AROUND, top.max(within.top())), size);
    let p = ui.painter().with_clip_rect(within.expand(1.0));
    p.rect(r, CornerRadius::same(corners().radius(6.0, r.size()) as u8), RAISED(), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
    p.galley(r.min + vec2(AROUND, 4.0), g, TEXT());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both ends are shown for a while, however much there is, and nothing leaps but the way back.
    #[test]
    fn it_reaches_both_ends() {
        for (hidden, width) in [(5.0, 100.0), (300.0, 200.0), (6000.0, 90.0)] {
            for calm in [false, true] {
                let all: Vec<f32> = (0..60 * 200).map(|n| at(WAIT + n as f64 / 60.0, hidden, width, calm).0).collect();
                assert!(all.iter().all(|x| (0.0..=hidden).contains(x)));
                let longest = |end: f32| all.split(|x| *x != end).map(<[f32]>::len).max().unwrap();
                assert!(longest(0.0) >= 60 && longest(hidden) >= 60, "{hidden} {calm}: {} {}", longest(0.0), longest(hidden));
                let most = all.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max);
                assert!(most <= if calm { width * STEP + 0.1 } else { SPEED.max(hidden / LONGEST) / 60.0 + 0.1 }, "{hidden} {calm}: {most}");
            }
        }
    }
}
