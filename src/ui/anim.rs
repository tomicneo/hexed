//! Motion. Everything is time-based and interruptible, and one switch turns it all off. How things move
//! is up to the running theme, how much of it there is up to the user.
use super::theme;
use eframe::egui::{self, Context, Id, LayerId, Pos2, Rect, Vec2, emath::TSTransform, vec2};
use std::cell::Cell;

/// How a theme moves.
pub struct Motion {
    /// Seconds for the pointer to be answered, and for that to end.
    pub hover: [f32; 2],
    /// The same for dialogs and menus, where the theme has times of its own.
    pub open: Option<[f32; 2]>,
    /// How large they are when they begin to open, as a share. 1 where they do not grow.
    pub grow: f32,
    pub ease: fn(f32) -> f32,
    /// How markers get from one place to another, and how the caret does.
    pub travel: Travel,
    pub caret: Travel,
    /// Of the way left, for every second of scrolling.
    pub scroll: f64,
    /// Longer or shorter times for everything else.
    pub pace: f32,
    pub list: List,
    /// Seconds for which the caret painter is told of the bytes that the caret has left.
    pub glows: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Travel {
    /// Fast at first, slower the closer it gets.
    Smooth,
    /// Along an arc, in this many seconds.
    Arc(f32),
    /// How stiff, and how much is lost: below 1 it goes too far and swings back.
    Spring(f64, f64),
    /// Shares of the way, each held for so many seconds.
    Steps([f32; 3], f32),
    Now,
}

/// In which order the rows of a new list appear. Seconds from row to row, and until the last at most.
#[derive(Clone, Copy, PartialEq)]
pub enum List {
    Now,
    FromMiddle(f32, f32),
    Down(f32, f32),
    Scattered(f32),
}

thread_local! {
    /// The user's amount of motion. Of the thread, like the theme.
    static AMOUNT: Cell<f32> = const { Cell::new(1.0) };
}

pub fn set_amount(share: f32) {
    AMOUNT.set(share.clamp(0.0, 1.0));
}
pub fn reduced() -> bool {
    AMOUNT.get() == 0.0
}
pub fn amount() -> f32 {
    AMOUNT.get()
}
fn motion() -> &'static Motion {
    &theme::world().spec().motion
}

/// Frame time, clamped so a stall never makes things leap.
pub fn dt(ctx: &Context) -> f32 {
    ctx.input(|i| i.stable_dt).min(0.05)
}

fn eased(ctx: &Context, id: Id, on: bool, secs: f32) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, on, secs * amount(), motion().ease)
}

/// Eased 0..=1 following `on`.
pub fn toggle(ctx: &Context, id: Id, on: bool, secs: f32) -> f32 {
    eased(ctx, id, on, secs * motion().pace)
}

pub fn hover(ctx: &Context, id: Id, on: bool) -> f32 {
    eased(ctx, id.with("hover"), on, motion().hover[!on as usize])
}

/// Something that opens over the rest: `secs`, unless the theme has its own times for it.
pub fn open(ctx: &Context, id: Id, on: bool, secs: f32) -> f32 {
    eased(ctx, id, on, motion().open.map_or(secs, |o| o[!on as usize]))
}

/// Exponential smoothing: frame-rate independent, and retargetable at any moment.
/// Returns true while still moving.
pub fn approach(cur: &mut f64, target: f64, rate: f64, dt: f32, epsilon: f64) -> bool {
    if reduced() || (target - *cur).abs() < epsilon {
        *cur = target;
        return false;
    }
    *cur += (target - *cur) * (1.0 - (-rate / amount() as f64 * dt as f64).exp());
    true
}

/// Scrolling, at the pace of the theme.
pub fn scroll(cur: &mut f64, target: f64, dt: f32, epsilon: f64) -> bool {
    approach(cur, target, motion().scroll, dt, epsilon)
}

/// A value on its way, kept in egui's memory.
#[derive(Clone, Copy)]
struct Mover {
    at: f64,
    speed: f64,
    from: f64,
    to: f64,
    began: f64,
}

impl Mover {
    /// Moves on, returns true if it is not there yet.
    fn step(&mut self, to: f64, how: Travel, rate: f64, now: f64, dt: f32, epsilon: f64) -> bool {
        if self.to != to {
            (self.from, self.to, self.began) = (self.at, to, now);
        }
        let amount = amount() as f64;
        if amount == 0.0 || how == Travel::Now {
            (self.at, self.speed) = (to, 0.0);
            return false;
        }
        match how {
            Travel::Smooth | Travel::Now => return approach(&mut self.at, to, rate, dt, epsilon),
            Travel::Arc(secs) => {
                // One cell further is no flight.
                let t = ((now - self.began) / (secs as f64 * amount)).clamp(0.0, 1.0);
                self.at = self.from + (to - self.from) * (1.0 - (1.0 - t).powi(3));
                if t < 1.0 {
                    return true;
                }
            }
            Travel::Steps(shares, held) => {
                let n = ((now - self.began) / (held as f64 * amount)) as usize;
                if n < shares.len() && (to - self.from).abs() > epsilon {
                    self.at = self.from + (to - self.from) * shares[n] as f64;
                    return true;
                }
            }
            Travel::Spring(stiff, lost) => {
                // Solved rather than added up, so it is as steady at ten frames a second as at a hundred.
                let (w, t) = (stiff / amount, dt as f64);
                let (off, d) = (self.at - to, w * (1.0 - lost * lost).sqrt());
                let k = (self.speed + lost * w * off) / d;
                let (sin, cos) = (d * t).sin_cos();
                let fall = (-lost * w * t).exp();
                let next = fall * (off * cos + k * sin);
                self.speed = -lost * w * next + fall * d * (k * cos - off * sin);
                self.at = to + next;
                if next.abs() > epsilon || self.speed.abs() > epsilon * w {
                    return true;
                }
            }
        }
        (self.at, self.speed, self.from) = (to, 0.0, to);
        false
    }
}

/// A marker that follows its target the way the theme moves things.
pub fn glide(ctx: &Context, id: Id, target: f32, rate: f64) -> f32 {
    let how = if let Travel::Arc(_) = motion().travel { Travel::Smooth } else { motion().travel };
    moving(ctx, id, target, how, rate)
}

/// The same for what content hangs on, such as the height of a list, which never swings or steps.
pub fn smooth(ctx: &Context, id: Id, target: f32, rate: f64) -> f32 {
    moving(ctx, id, target, Travel::Smooth, rate)
}

fn moving(ctx: &Context, id: Id, target: f32, how: Travel, rate: f64) -> f32 {
    let to = target as f64;
    let mut m = ctx.data(|d| d.get_temp::<Mover>(id)).unwrap_or(Mover { at: to, speed: 0.0, from: to, to, began: 0.0 });
    if m.step(to, how, rate, ctx.input(|i| i.time), dt(ctx), 0.2) {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, m));
    m.at as f32
}

/// Puts what `glide` follows at a place at once.
pub fn jump(ctx: &Context, id: Id, at: f32) {
    let at = at as f64;
    ctx.data_mut(|d| d.insert_temp(id, Mover { at, speed: 0.0, from: at, to: at, began: 0.0 }));
}

/// The caret: its columns in the bytes and in the text and its row, from where `cur` says it is. Returns
/// how far it is off the straight way, for a theme in which it flies along an arc.
pub fn caret(ctx: &Context, id: Id, cur: &mut [f64; 3], want: [f64; 3]) -> f32 {
    let (now, dt) = (ctx.input(|i| i.time), dt(ctx));
    let mut all = ctx.data(|d| d.get_temp::<[Mover; 3]>(id)).filter(|m| m.map(|m| m.at) == *cur).unwrap_or_else(|| cur.map(|at| Mover { at, speed: 0.0, from: at, to: at, began: now }));
    // The way it sets out on now, if it does, and not the last one.
    let new = all.iter().zip(want).any(|(m, want)| m.to != want);
    let far = |i: usize| (want[i] - if new { all[i].at } else { all[i].from }) as f32;
    let way = vec2(far(0), far(2) * 20.0).length();
    let near = way < 32.0;
    let how = match motion().caret {
        Travel::Arc(secs) if near => Travel::Arc(secs * 0.46),
        Travel::Steps(..) if near => Travel::Now,
        how => how,
    };
    let mut busy = false;
    for ((m, want), epsilon) in all.iter_mut().zip(want).zip([0.2, 0.2, 0.01]) {
        busy |= m.step(want, how, 38.0, now, dt, epsilon);
    }
    *cur = all.map(|m| m.at);
    ctx.data_mut(|d| d.insert_temp(id, all));
    if busy {
        ctx.request_repaint();
    }
    match how {
        Travel::Arc(secs) if busy && !near => {
            let t = ((now - all[0].began.max(all[2].began)) as f32 / (secs * amount())).clamp(0.0, 1.0);
            -(t * std::f32::consts::PI).sin() * (way * 0.12).min(6.0)
        }
        _ => 0.0,
    }
}

/// Something that comes after what it belongs to, at most `most` behind. Returns by how much it is off.
pub fn trail(ctx: &Context, id: Id, at: Pos2, rate: f32, most: f32) -> Vec2 {
    let old = ctx.data(|d| d.get_temp::<Pos2>(id)).unwrap_or(at);
    let mut off = old - at;
    if reduced() {
        off = Vec2::ZERO;
    }
    if off.length() > most {
        off *= most / off.length();
    }
    off *= (-rate * dt(ctx)).exp();
    if off.length() < 0.5 {
        off = Vec2::ZERO;
    } else {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, at + off));
    off
}

/// The last places of something, each with the seconds since it was left, for as long as the theme shows
/// that.
pub fn left(ctx: &Context, id: Id, at: u64) -> Vec<(u64, f32)> {
    const MOST: usize = 24;
    let glows = motion().glows;
    if glows == 0.0 || reduced() {
        return vec![];
    }
    let now = ctx.input(|i| i.time);
    let (last, mut old) = ctx.data(|d| d.get_temp::<(u64, Vec<(u64, f64)>)>(id)).unwrap_or((at, vec![]));
    old.retain(|o| now - o.1 < glows as f64 && o.0 != at);
    if last != at {
        old.retain(|o| o.0 != last);
        old.push((last, now));
        old.drain(..old.len().saturating_sub(MOST));
    }
    if !old.is_empty() {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, (at, old.clone())));
    old.into_iter().map(|(o, t)| (o, (now - t) as f32)).collect()
}

/// Lets a dialog grow out of where it was asked for, when it is `t` open.
pub fn grow(ctx: &Context, layer: LayerId, rect: Rect, t: f32) {
    let id = Id::unique("grows-from");
    let from = ctx.data(|d| d.get_temp::<Pos2>(id));
    if motion().grow == 1.0 || t >= 1.0 || reduced() {
        if from.is_some() {
            ctx.set_transform_layer(layer, TSTransform::IDENTITY);
            ctx.data_mut(|d| d.remove::<Pos2>(id));
        }
        return;
    }
    let from = from.unwrap_or_else(|| {
        let clicked = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.time_since_last_click() < 0.3));
        clicked.unwrap_or(rect.center())
    });
    ctx.data_mut(|d| d.insert_temp(id, from));
    let size = egui::lerp(motion().grow..=1.0, t);
    ctx.set_transform_layer(layer, TSTransform::new(from.to_vec2() * (1.0 - size), size));
}

/// How visible row `i` of `n` is in the list `id`, which came up a moment ago or is there already.
pub fn listed(ctx: &Context, id: Id, i: usize, n: usize) -> f32 {
    let wait = match motion().list {
        List::Now => return 1.0,
        List::FromMiddle(step, most) => (i.abs_diff(n / 2) as f32 * step).min(most),
        List::Down(step, most) => (i as f32 * step).min(most),
        List::Scattered(most) => (i as u32).wrapping_mul(0x9E37_79B9) as f32 / u32::MAX as f32 * most,
    };
    if reduced() {
        return 1.0;
    }
    // One that was not drawn in the last frame has come up.
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let (since, _) = ctx.data(|d| d.get_temp::<(f64, u64)>(id)).filter(|l| l.1 + 1 >= frame).unwrap_or((now, frame));
    ctx.data_mut(|d| d.insert_temp(id, (since, frame)));
    let t = ((now - since) as f32 / amount() - wait) / 0.05;
    if t < 1.0 {
        ctx.request_repaint();
    }
    t.clamp(0.0, 1.0)
}

/// 1 at `start`, easing to 0 after `secs`. Requests repaints until done. Without motion nothing flashes.
pub fn decay(ctx: &Context, start: f64, secs: f64) -> f32 {
    let t = (ctx.input(|i| i.time) - start) / (secs * amount().max(0.01) as f64);
    if t >= 1.0 || reduced() {
        return 0.0;
    }
    ctx.request_repaint();
    let k = 1.0 - t.max(0.0) as f32;
    egui::lerp(0.0..=1.0, k * k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{theme, themes};

    /// Where it is after every frame of `dt` until it rests, on the way to 100 and, from `turn` on, to -50.
    fn way(how: Travel, dt: f32, turn: usize) -> Vec<f64> {
        let mut m = Mover { at: 0.0, speed: 0.0, from: 0.0, to: 0.0, began: 0.0 };
        let mut out = vec![];
        for i in 0..2000 {
            let to = if i < turn { 100.0 } else { -50.0 };
            let busy = m.step(to, how, 24.0, i as f64 * dt as f64, dt, 0.2);
            out.push(m.at);
            if !busy && (i >= turn || turn > 1999) {
                break;
            }
        }
        out
    }

    #[test]
    fn every_way_of_moving_arrives_also_when_sent_elsewhere() {
        let all = [Travel::Smooth, Travel::Arc(0.13), Travel::Spring(26.0, 0.42), Travel::Spring(38.0, 0.72), Travel::Steps([0.5, 0.85, 1.0], 0.028), Travel::Now];
        for how in all {
            for dt in [0.004, 1.0 / 60.0, 0.05] {
                for (turn, end) in [(usize::MAX, 100.0), (4, -50.0), (0, -50.0)] {
                    let w = way(how, dt, turn);
                    assert_eq!(*w.last().unwrap(), end);
                    assert!(w.len() as f32 * dt < 1.2, "{} frames of {dt}", w.len());
                    assert!(w.iter().all(|x| (-90.0..130.0).contains(x)), "{w:?}");
                }
            }
        }
    }

    #[test]
    fn a_spring_goes_as_far_beyond_as_its_theme_says_whatever_the_frame_rate() {
        for (lost, beyond) in [(0.42, 23.4), (0.72, 3.8)] {
            for dt in [0.002, 0.004] {
                let most = way(Travel::Spring(26.0, lost), dt, usize::MAX).into_iter().fold(0.0, f64::max);
                assert!((most - 100.0 - beyond).abs() < 0.5, "{most}");
            }
        }
    }

    /// Runs `f` with a theme at a time.
    fn at<T>(ctx: &Context, key: &str, time: f64, f: impl FnOnce() -> T) -> T {
        ctx.begin_pass(egui::RawInput { time: Some(time), ..Default::default() });
        let out = theme::with(&themes::skin::find(key, ""), f);
        ctx.end_pass().drop_without_applying_deltas();
        out
    }

    /// Also right after a step of one cell, which some themes do at once.
    #[test]
    fn the_caret_never_goes_back() {
        for key in ["hexed", "horizon", "thin"] {
            let (ctx, id, mut cur) = (Context::default(), Id::unique("caret"), [0.0; 3]);
            let mut time = 0.0;
            for most in [1.0, 9.0, 10.0, 13.0] {
                let mut last = cur[2];
                for _ in 0..40 {
                    time += 1.0 / 60.0;
                    at(&ctx, key, time, || caret(&ctx, id, &mut cur, [0.0, 0.0, most]));
                    assert!(cur[2] >= last - 0.01 && cur[2] <= most + 0.01, "{key}: {last} to {} of {most}", cur[2]);
                    last = cur[2];
                }
                assert_eq!(cur[2], most);
            }
        }
    }

    #[test]
    fn what_the_caret_has_left_glows_only_where_the_theme_says_so() {
        let ctx = Context::default();
        let left = |key, time, to| at(&ctx, key, time, || left(&ctx, Id::unique(key), to).into_iter().map(|l| l.0).collect::<Vec<_>>());
        for key in ["draper", "hexed"] {
            assert!(left(key, 1.0, 5).is_empty());
        }
        assert_eq!((left("draper", 2.0, 6), left("hexed", 2.0, 6)), (vec![5], vec![]));
        // What it comes back to is under it.
        assert_eq!(left("draper", 3.0, 5), [6]);
        assert!(left("draper", 6.0, 5).is_empty());
        (0..100).for_each(|i| drop(left("draper", 7.0, 100 + i)));
        assert_eq!(left("draper", 7.0, 199).len(), 24);
    }

    #[test]
    fn the_rows_of_a_list_come_up_once() {
        let ctx = Context::default();
        let rows = |key, time| at(&ctx, key, time, || (0..9).map(|i| listed(&ctx, Id::unique(key), i, 9)).collect::<Vec<_>>());
        assert_eq!(rows("hexed", 1.0), [1.0; 9]);
        assert_eq!(rows("horizon", 1.0), [0.0; 9]);
        let soon = rows("horizon", 1.04);
        assert!(soon[4] > soon[3] && soon[3] > soon[0], "{soon:?}");
        assert_eq!(rows("horizon", 1.3), [1.0; 9]);
    }
}
