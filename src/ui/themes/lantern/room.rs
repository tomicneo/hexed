//! Where the drum, the lamp and the moth are, and how they get from one place to another.
use crate::ui::{
    App, anim,
    doc::Doc,
    moments::{self, Moment, State},
    stage::{self, Place},
    theme::{self, *},
};
use eframe::egui::{Align2, Context, Id, LayerId, Pos2, Rect, Vec2, pos2, vec2};
use std::{
    f64::consts::TAU,
    sync::{Arc, Mutex},
    time::Duration,
};

/// Holes in one turn of the drum: a double word of the file.
const HOLES: usize = 32;
/// Behind them the same as it looks when it moves quickly: the light of the row, that of the rows
/// around it, and for every hole that of its column.
pub const WIDE: usize = 2 * HOLES + 2;
/// Rows of holes for a file.
const ROWS: usize = 160;
/// Seconds of movement after the last thing that happened, on the start screen and with a file open.
const LINGERS: [f64; 2] = [20.0, 7.0];
/// What the shader is told, up to the boxes.
pub const SCENE: usize = 20;

const FLAME: [f32; 3] = [1.0, 0.60, 0.24];
const RUBY: [f32; 3] = [1.0, 0.045, 0.03];

/// What the glass in a hole is tinted with, which says what the bytes are for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Glass {
    /// Headers, and what belongs to nothing.
    #[default]
    Clear,
    Code,
    Constant,
    Data,
    Other,
}

impl Glass {
    /// Every kind is a family of three: for text, for high bytes, and for the rest.
    fn tint(self, byte: u8) -> [f32; 3] {
        let of = |text, high, rest| match byte {
            0x20..=0x7E => text,
            0x80..=0xFE => high,
            _ => rest,
        };
        match self {
            Glass::Clear => of([1.0, 0.80, 0.50], [1.0, 0.62, 0.30], [0.80, 0.80, 0.78]),
            Glass::Code => of([1.0, 0.42, 0.055], [1.0, 0.24, 0.025], [1.0, 0.085, 0.045]),
            Glass::Constant => of([0.06, 0.28, 1.0], [0.27, 0.13, 1.0], [0.02, 0.50, 0.85]),
            Glass::Data => of([0.02, 0.72, 0.30], [0.01, 0.55, 0.50], [0.38, 0.72, 0.05]),
            Glass::Other => of([0.95, 0.07, 0.22], [0.70, 0.06, 0.62], [1.0, 0.20, 0.08]),
        }
    }
}

/// The holes of a file, or the word on the start screen.
#[derive(Clone, PartialEq, Debug)]
pub struct Reel {
    pub rows: usize,
    /// `WIDE` pixels a row: the light through each hole, and whether there is one.
    pub pixels: Vec<u8>,
}

impl Reel {
    /// `at` gives the four bytes for a place in the file from 0 to 1, what they are for, and whether
    /// the program has been there.
    fn new(rows: usize, mut at: impl FnMut(f64) -> ([u8; 4], Glass, bool)) -> Self {
        let mut open = vec![[0.0f32; 4]; rows * HOLES];
        for r in 0..rows {
            let (word, glass, ran) = at((r as f64 + 0.5) / rows as f64);
            let bits = u32::from_be_bytes(word);
            for h in 0..HOLES {
                if bits >> (31 - h) & 1 == 1 {
                    let [x, y, z] = glass.tint(word[h / 8]).map(|c| if ran { c } else { c * 0.62 });
                    open[r * HOLES + h] = [x, y, z, 1.0];
                }
            }
        }
        Self::punched(rows, &open)
    }

    fn punched(rows: usize, open: &[[f32; 4]]) -> Self {
        // An open hole takes up about half of its cell.
        fn mean<'a>(cells: impl Iterator<Item = &'a [f32; 4]>) -> [f32; 4] {
            let (sum, n) = cells.fold(([0.0; 3], 0.0f32), |(s, n), c| ([s[0] + c[0], s[1] + c[1], s[2] + c[2]], n + 1.0));
            [sum[0] / n * 0.5, sum[1] / n * 0.5, sum[2] / n * 0.5, 1.0]
        }
        let mut pixels = Vec::with_capacity(rows * WIDE * 4);
        for r in 0..rows {
            let line = &open[r * HOLES..(r + 1) * HOLES];
            let around = &open[r.saturating_sub(6) * HOLES..(r + 7).min(rows) * HOLES];
            let columns = (0..HOLES).map(|h| mean(around[h..].iter().step_by(HOLES)));
            let blurred = [mean(line.iter()), mean(around.iter())];
            pixels.extend(line.iter().copied().chain(blurred).chain(columns).flatten().map(|c| (c * 255.0) as u8));
        }
        Self { rows, pixels }
    }

    /// With nothing open one turn of the drum reads HEXED, in glass of every colour, among its own bits.
    pub fn title() -> Self {
        const LETTERS: [[u8; 7]; 5] = [
            [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
            [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
            [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
            [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
            [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        ];
        const ROWS: usize = 27;
        let mut open = vec![[0.0f32; 4]; ROWS * HOLES];
        let mut seed = 0x9E37_79B9u32;
        for r in 0..ROWS {
            for h in 0..HOLES {
                seed = seed.wrapping_mul(0x2545_F491).wrapping_add(0x9E37_79B9) ^ seed >> 15;
                let word = (10..17).contains(&r);
                let on = if word {
                    let (letter, x) = (h / 6, h % 6);
                    x < 5 && LETTERS.get(letter).is_some_and(|l| l[r - 10] >> (4 - x) & 1 == 1)
                } else {
                    // Nothing right above and below the word.
                    !(8..19).contains(&r) && seed >> 24 < 90
                };
                if on {
                    let glass = match r {
                        10..17 => Glass::Code,
                        0..5 => Glass::Constant,
                        5..8 => Glass::Data,
                        _ => Glass::Other,
                    };
                    let t = glass.tint(if word { b"HEXED "[h / 6] } else { (seed >> 16) as u8 });
                    open[r * HOLES + h] = [t[0], t[1], t[2], 1.0];
                }
            }
        }
        Self::punched(ROWS, &open)
    }
}

/// Where a file is on screen, and what of it is being looked at.
struct File {
    id: u64,
    /// Changes when the holes have to be punched again.
    version: u64,
    /// The strip that shows the whole file. The drum hangs there.
    strip: Option<Rect>,
    /// What is being looked at, from 0 to 1 along the file.
    at: f32,
    /// How much of it is on screen.
    part: f32,
    /// First line on screen. The drum turns with it.
    line: f64,
    /// Grows with every change to its bytes, but not in a running program, where it does so by itself.
    edits: u64,
    reel: Arc<Reel>,
}

struct Told {
    file: Option<File>,
    state: State,
    /// Where the line is that the program stops at, if it is on screen.
    next: Option<Rect>,
    /// Something is being searched or worked out.
    busy: bool,
    /// The newest save, by its number.
    saved: Option<u64>,
    caret: Option<Pos2>,
    /// How far the light may come out, from 0, where it keeps away from what is written, to 1.
    wild: f64,
    /// How much of the lantern there is while the theme changes, and how strong its light is.
    shown: f32,
    colors: Colors,
}

/// The light in the colours of the running palette.
#[derive(Clone, Copy)]
pub struct Colors {
    pub ground: [f32; 4],
    pub ends: [[f32; 4]; 2],
    /// What there is behind text at most.
    limit: f32,
    pub flame: [f32; 3],
}

impl Colors {
    pub fn now(strength: f32) -> Self {
        let foreign = theme::world().spec().key != super::KEY;
        let paper = is_light(&Role::ALL.map(role));
        let [a, b, limit] = [A0(), A1(), LIMIT()].map(eframe::egui::Rgba::from).map(|c| [c.r(), c.g(), c.b()]);
        let g = BG().to_normalized_gamma_f32();
        Self {
            ground: [g[0], g[1], g[2], strength],
            ends: [[a[0], a[1], a[2], foreign as u8 as f32], [b[0], b[1], b[2], paper as u8 as f32]],
            limit: 0.2126 * limit[0] + 0.7152 * limit[1] + 0.0722 * limit[2],
            // Its own flame is a little paler than the accent, which is written with.
            flame: if foreign || A0() == super::ROLES[Role::A0 as usize] { FLAME } else { a },
        }
    }
}

/// Follows a target without overshooting, however often that changes.
#[derive(Clone, Copy, Default)]
struct Spring {
    at: f64,
    speed: f64,
}

impl Spring {
    fn to(at: f64) -> Self {
        Self { at, speed: 0.0 }
    }
    fn follow(&mut self, target: f64, rate: f64, dt: f64) -> bool {
        let e = (-rate * dt).exp();
        let off = self.at - target;
        let push = (self.speed + rate * off) * dt;
        self.speed = (self.speed - rate * push) * e;
        self.at = target + (off + push) * e;
        let still = off.abs() < 2e-3 && self.speed.abs() < 2e-2;
        if still {
            *self = Self::to(target);
        }
        !still
    }
}

pub struct Lantern {
    /// Of the frame before.
    time: f64,
    x: Spring,
    z: Spring,
    radius: Spring,
    top: Spring,
    bottom: Spring,
    lamp: Spring,
    turn: Spring,
    /// Turning that is not due to the file.
    drift: f64,
    /// Seconds the dust has been moving.
    dust: f64,
    /// How hard it drifts, how strongly it burns, how red it is, how much there is of the moth.
    spin: Spring,
    strength: Spring,
    glow: Spring,
    red: Spring,
    blade: Spring,
    blade_y: Spring,
    blade_x: [f32; 2],
    beam: Spring,
    beam_turn: f64,
    moth: [Spring; 3],
    moth_size: Spring,
    moth_open: Spring,
    moth_there: Spring,
    moth_turn: Spring,
    flown: f64,
    wipe: Spring,
    /// Where a ring of light spreads from, since when, how strong, and how far.
    pulse: Option<(Pos2, f64, f32, f32)>,
    /// The last time something happened that is worth moving for.
    stirred: f64,
    pub lit: bool,
    /// Since the end of the last frame of the main window.
    pub told: bool,
    pub old: Arc<Reel>,
    pub new: Arc<Reel>,
    shown: Option<(u64, u64)>,
    state: State,
    /// How far the light has come out.
    wild: Spring,
    /// The save and the change to a byte that a ring last went out for.
    saved: u64,
    edits: u64,
    pointer: Vec2,
    moving: bool,
    pub scene: [[f32; 4]; SCENE],
}

impl Lantern {
    fn new() -> Self {
        let title = Arc::new(Reel::title());
        Self {
            time: 0.0,
            x: Spring::default(),
            z: Spring::to(200.0),
            radius: Spring::to(100.0),
            top: Spring::default(),
            bottom: Spring::default(),
            lamp: Spring::default(),
            turn: Spring::default(),
            drift: 0.0,
            dust: 0.0,
            spin: Spring::default(),
            strength: Spring::default(),
            glow: Spring::default(),
            red: Spring::default(),
            blade: Spring::default(),
            blade_y: Spring::default(),
            blade_x: [0.0; 2],
            beam: Spring::default(),
            beam_turn: 0.0,
            moth: [Spring::default(); 3],
            moth_size: Spring::to(20.0),
            moth_open: Spring::to(1.0),
            moth_there: Spring::default(),
            moth_turn: Spring::default(),
            flown: 0.0,
            wipe: Spring::to(1.0),
            pulse: None,
            stirred: 0.0,
            lit: false,
            told: false,
            old: title.clone(),
            new: title,
            shown: None,
            state: State::None,
            wild: Spring::to(1.0),
            saved: 0,
            edits: 0,
            pointer: Vec2::ZERO,
            moving: false,
            scene: [[0.0; 4]; SCENE],
        }
    }

    /// One frame of `size` later, in points.
    fn step(&mut self, told: &Told, size: Vec2, pointer: Option<Pos2>, now: f64, awake: bool) {
        let still = anim::reduced();
        // With nobody watching everything is where it belongs at once.
        let motion = anim::amount() as f64;
        let real = (now - self.time).clamp(0.0, 0.05);
        let dt = if still || !awake { 1e3 } else { real / motion };
        self.time = now;
        let first = !self.lit;
        let (w, h) = (size.x as f64, size.y as f64);

        // What has happened since.
        let id = told.file.as_ref().map(|f| (f.id, f.version));
        let same = id.map(|i| i.0) == self.shown.map(|i| i.0);
        if !same {
            self.stirred = now;
            self.old = self.new.clone();
            self.new = told.file.as_ref().map_or_else(|| Arc::new(Reel::title()), |f| f.reel.clone());
            self.wipe = Spring::default();
        } else if let Some(f) = &told.file
            && id != self.shown
        {
            self.new = f.reel.clone();
        }
        self.shown = id;
        let broken = told.state == State::Crashed;
        if told.state != self.state {
            self.stirred = now;
        }
        if broken && self.state != State::Crashed && !still {
            // The lamp goes out before it comes back red.
            self.strength = Spring::to(0.0);
            self.glow = Spring::to(0.0);
            self.red = Spring::to(1.0);
        }
        self.state = told.state;
        let edits = told.file.as_ref().map_or(0, |f| f.edits);
        let edited = same && edits != self.edits;
        self.edits = edits;
        if let Some(n) = told.saved.filter(|n| *n > self.saved) {
            self.saved = n;
            self.pulse = Some((pos2(self.x.at as f32, self.lamp.at as f32), now, 0.55, 900.0));
        } else if let Some(c) = told.caret.filter(|_| edited && self.pulse.is_none_or(|p| now - p.1 > 0.4)) {
            // Small, for somebody may type a hundred bytes in a row, and never more than three a second.
            self.pulse = Some((c, now, 0.3, 90.0));
        }

        // Where it hangs.
        let strip = told.file.as_ref().map(|f| f.strip);
        let goal = match strip {
            None => {
                let r = (h * 0.135).min(w * 0.09);
                [(w * 0.73).max(w / 2.0 + 250.0 + r * 1.15), r * 1.75, r, h * 0.17, h * 0.83]
            }
            Some(Some(s)) => [s.center().x as f64, 170.0, (s.width() * 0.33).min(45.0) as f64, s.top() as f64 + 10.0, s.bottom() as f64 - 10.0],
            // The map is not on screen, but the light still comes from beside the window.
            Some(None) => [w + 60.0, 170.0, 21.0, 60.0, h - 40.0],
        };
        let lamp = match &told.file {
            Some(f) => goal[3] + (goal[4] - goal[3]) * f.at.clamp(0.0, 1.0) as f64,
            None => h * 0.5,
        };
        if first {
            (self.x, self.z, self.radius, self.top, self.bottom, self.lamp) = (Spring::to(goal[0]), Spring::to(goal[1]), Spring::to(goal[2]), Spring::to(goal[3]), Spring::to(goal[4]), Spring::to(lamp));
            self.lit = true;
            self.stirred = now;
            // It is lit in front of one's eyes.
            self.strength = Spring::to(still as u8 as f64);
        }
        let mut moving = false;
        for (s, to) in [&mut self.x, &mut self.z, &mut self.radius, &mut self.top, &mut self.bottom].into_iter().zip(goal) {
            moving |= s.follow(to, 6.5, dt);
        }
        moving |= self.lamp.follow(lamp, 11.0, dt);
        moving |= self.wipe.follow(1.0, 4.0, dt);

        // The drum turns with the lines. On a long way only the lamp travels, which draws the light out
        // into streaks along the drum: a jump looks different from scrolling.
        let turn = told.file.as_ref().map_or(0.0, |f| f.line * 0.25);
        let period = HOLES as f64;
        let rows = (self.new.rows as f64).max(1.0);
        let along = self.lamp.speed.abs() / (self.bottom.at - self.top.at).max(1.0) * rows;
        if (turn - self.turn.at).abs() > period * 0.75 || along > 3.0 {
            self.drift += self.turn.at - turn;
            self.turn = Spring::to(turn);
        }
        moving |= self.turn.follow(turn, 9.0, dt);

        // How lively it is. All of it ends by itself.
        let start = told.file.is_none();
        let running = told.state == State::Running;
        let lively = awake && !still && now - self.stirred < LINGERS[!start as usize];
        let spin = if !lively { 0.0 } else if start { 0.55 } else if running { 1.6 } else { 0.0 };
        moving |= self.spin.follow(spin, 2.6, dt);
        if !still {
            self.drift += self.spin.at * real * motion;
            self.dust += self.spin.at / 0.55 * real * motion;
        }
        let ended = told.state == State::Ended;
        moving |= self.red.follow(broken as u8 as f64, 6.0, dt);
        moving |= self.strength.follow(if ended { 0.35 } else if running { 1.15 } else { 1.0 }, if ended { 2.4 } else { 3.0 }, dt);
        moving |= self.glow.follow(if running { 0.05 } else { 0.006 }, 3.0, dt);
        let blade = told.next.filter(|_| matches!(told.state, State::Stopped | State::Crashed));
        moving |= self.blade.follow(blade.is_some() as u8 as f64, 8.0, dt);
        if let Some(b) = blade {
            if self.blade.at < 0.02 {
                self.blade_y = Spring::to(b.center().y as f64);
            }
            self.blade_x = [b.left().min(self.x.at as f32), b.right().max(self.x.at as f32)];
            moving |= self.blade_y.follow(b.center().y as f64, 14.0, dt);
        }
        let searching = told.busy && lively;
        moving |= self.beam.follow(searching as u8 as f64, 5.0, dt);
        self.beam_turn = (self.beam_turn + self.beam.at * real * motion * TAU / 3.2) % TAU;

        // The moth: round the lamp while the program runs, on its line when it stops.
        let flying = running && lively;
        if flying {
            self.flown += self.moth_there.at * real * motion;
        }
        let t = self.flown;
        // Close round the lamp while the light keeps to itself.
        let wild = self.wild.at;
        let around = self.radius.at * (0.7 + 1.3 * wild) + 40.0 * wild;
        let (sin, cos) = (t * 1.9).sin_cos();
        let orbit = [
            // Rather over the empty margin of the bytes than over what stands on the other side.
            self.x.at - 30.0 * wild + cos * around * (1.0 + 0.25 * (t * 0.7).sin()),
            self.lamp.at + (t * 1.27).sin() * around * 0.75 + (t * 3.1).sin() * 9.0,
            self.z.at * (0.52 + 0.16 * sin),
        ];
        let rest = blade.map(|b| [b.left() as f64 - 1.5, b.center().y as f64, 3.0]);
        // With nobody watching it sits down on the drum.
        let perch = [self.x.at - self.radius.at * 0.2, self.lamp.at + 26.0, self.z.at + self.radius.at];
        let (goal, rate, span) = match rest {
            Some(r) => (r, 7.0, 8.0),
            None if flying => (orbit, 5.0, 11.0 + 11.0 * wild),
            // It stays where it was in the air when somebody looks away.
            None if running && !awake => (self.moth.map(|s| s.at), 5.0, self.moth_size.at),
            None => (perch, 3.0, 11.0),
        };
        let there = running || rest.is_some();
        if self.moth_there.at < 0.01 && there {
            self.moth = if flying || !running { orbit } else { perch }.map(Spring::to);
        }
        moving |= self.moth_there.follow(there as u8 as f64, 4.0, dt);
        for (s, to) in self.moth.iter_mut().zip(goal) {
            moving |= s.follow(to, rate, dt) && self.moth_there.at > 0.0;
        }
        moving |= self.moth_size.follow(span, 6.0, dt) && self.moth_there.at > 0.0;
        let flying_still = self.moth[0].speed.hypot(self.moth[1].speed) > 30.0;
        moving |= self.moth_open.follow(if rest.is_some() && !flying_still { 0.85 } else { 1.0 }, 5.0, dt);
        let heading = if flying_still { self.moth[0].speed.atan2(-self.moth[1].speed).clamp(-1.3, 1.3) } else { 0.0 };
        moving |= self.moth_turn.follow(heading, 6.0, dt);
        // The wings beat below three times a second, because their shadow is large.
        let beat = if flying_still { 0.62 + 0.38 * (now * TAU * 2.6).sin() } else { 1.0 };

        moving |= self.wild.follow(told.wild, if told.wild > self.wild.at { 6.0 } else { 3.2 }, dt);
        let pulse = self.pulse.map(|(at, since, strength, reach)| (at, ((now - since) / 0.9) as f32, strength, reach)).filter(|p| p.1 < 1.0 && !still && awake);
        if pulse.is_none() {
            self.pulse = None;
        }
        moving |= pulse.is_some() || lively && (start || running || searching);

        // The eye moves a little with the pointer, which is what makes it a room.
        if let Some(p) = pointer.filter(|_| start && !still) {
            let want = (p.to_vec2() - size * 0.5) * vec2(0.10, 0.14);
            self.pointer += (want - self.pointer) * (1.0 - (-3.0 * real as f32).exp());
            moving |= (want - self.pointer).length() > 0.5;
        } else if !start {
            self.pointer *= (-6.0 * dt as f32).exp();
        }
        self.moving = moving && !still && awake;

        let quick = |v: f64, from: f64, to: f64| ((v.abs() - from) / (to - from)).clamp(0.0, 1.0) as f32;
        let red = self.red.at as f32;
        let flame = told.colors.flame;
        let lamp_color: [f32; 3] = std::array::from_fn(|i| flame[i] + (RUBY[i] - flame[i]) * red);
        let wild = self.wild.at as f32;
        let between = |calm: f32, all: f32| calm + (all - calm) * wild;
        let flicker = 1.0 + 0.05 * (self.spin.at / 1.6).min(1.0) as f32 * ((now * 5.3).sin() * 0.6 + (now * 8.9).sin() * 0.4) as f32;
        let near = if start { 2.4 } else { 6.0 };
        let f = |v: f64| v as f32;
        let half = told.file.as_ref().map_or(0.0, |f| ((self.bottom.at - self.top.at) as f32 * f.part / 2.0).max(5.0));
        let hoops = if half > 0.0 { [f(self.lamp.at) - half, f(self.lamp.at) + half] } else { [0.0; 2] };
        let (pulse_at, pulse_r, pulse_s) = pulse.map_or((Pos2::ZERO, 0.0, 0.0), |(at, t, s, reach)| (at, 20.0 + reach * (1.0 - (1.0 - t).powi(2)), s * (1.0 - t).powi(2)));
        // Its own palette leaves room for more than the limit. Every other one is taken at its word.
        let limit = told.colors.limit;
        let quiet = |v: f32| if told.colors.ends[0][3] == 0.0 { v.max(limit) } else { limit };
        self.scene = [
            [size.x, size.y, 1.0, f(self.dust)],
            [size.x / 2.0 + self.pointer.x, size.y / 2.0 + self.pointer.y, size.y * near, if start { 0.30 } else { 0.0004 }],
            [f(self.x.at), f(self.z.at), f(self.radius.at), f((self.turn.at + self.drift).rem_euclid(period))],
            [f(self.top.at), f(self.bottom.at), f(self.lamp.at), 1.0],
            [lamp_color[0], lamp_color[1], lamp_color[2], f(self.strength.at) * flicker * if start { 1.0 } else { 0.62 }],
            [self.old.rows as f32, self.new.rows as f32, f(self.wipe.at), hoops[0]],
            [quick(self.turn.speed + self.spin.at, 2.0, 4.0), quick(along, 2.0, 4.0), 1.0, if start { size.x * 0.34 } else { between(300.0, (size.x * 0.40).max(520.0)) }],
            if start { [0.62, quiet(0.0148), 0.85, 8.0] } else { [between(0.10, 0.142), quiet(between(0.0, 0.0155)), 0.85, 5.0] },
            [f(self.moth[0].at), f(self.moth[1].at), f(self.moth[2].at), f(self.moth_size.at)],
            [f(self.moth_turn.at), f(self.moth_open.at * beat).max(0.12), f(self.moth_there.at), f(self.moth_there.at)],
            [f(self.blade_y.at), f(self.blade.at) * 0.22, 9.0, hoops[1]],
            [pulse_at.x, pulse_at.y, pulse_r, pulse_s],
            [lamp_color[0], lamp_color[1], lamp_color[2], f(self.beam.at) * 0.9],
            [f(self.beam_turn), 0.0, 60.0, 0.0],
            [red, f(self.glow.at), self.blade_x[0], self.blade_x[1]],
            [0.0, 0.0, told.shown, 0.0],
            [1.0 - wild, limit * 0.65, 0.0, 0.0],
            told.colors.ground,
            told.colors.ends[0],
            told.colors.ends[1],
        ];
    }
}

type Shared = Arc<Mutex<Lantern>>;

pub fn lantern(ctx: &Context) -> Shared {
    ctx.data_mut(|d| d.get_temp_mut_or_insert_with(Id::unique("lantern"), || Arc::new(Mutex::new(Lantern::new()))).clone())
}

/// The bits of `doc`, four bytes for every row.
fn reel(doc: &Doc) -> Reel {
    let (len, view) = (doc.len(), doc.buffer.view());
    let (image, ran) = (doc.image.as_deref(), &doc.rows.ran.1);
    // What is too short for the drum goes along it more than once.
    Reel::new(len.div_ceil(4).clamp(24, ROWS as u64) as usize, |k| {
        let at = (k * len as f64) as u64 & !3;
        if let Some(l) = &doc.live {
            // Reading a whole program would take too long. What is seen instead is the number of the page,
            // through glass that tells what may be done with it.
            let page = (doc.va(at).unwrap_or(at) >> 12) as u32;
            let glass = l.layout.parts().iter().rev().find(|(from, _)| *from <= at).map_or(Glass::Clear, |(_, r)| match (r.write, r.exec) {
                (true, true) => Glass::Other,
                (_, true) => Glass::Code,
                (true, _) => Glass::Data,
                _ => Glass::Constant,
            });
            return (page.to_be_bytes(), glass, true);
        }
        let word = std::array::from_fn(|i| view.byte(at + i as u64).unwrap_or(0));
        let glass = image.and_then(|i| i.section_at(at)).map_or(Glass::Clear, |s| match (s.exec, s.write) {
            _ if s.name == "headers" => Glass::Clear,
            (true, _) => Glass::Code,
            (_, true) => Glass::Data,
            _ if s.name.starts_with(".rdata") || s.name.starts_with(".rodata") => Glass::Constant,
            _ => Glass::Other,
        });
        let i = ran.partition_point(|r| r.end <= at);
        (word, glass, ran.get(i).is_some_and(|r| r.start < at + len / ROWS as u64))
    })
}

/// How far a moment brings the light out. What one goes on reading during it does not.
fn wild(m: Moment) -> f64 {
    match m {
        Moment::Open(_) | Moment::Run | Moment::Crash | Moment::Exit => 1.0,
        Moment::Break | Moment::Stop | Moment::Save | Moment::Fail => 0.8,
        Moment::Jump => 0.45,
        Moment::Edit | Moment::Step | Moment::Search(_) | Moment::Learn => 0.0,
    }
}

/// Once a frame: what there is to know. Asks for the next one if anything still moves.
pub fn tell(app: &App, ctx: &Context, f: &stage::Frame, places: &[(Place, Rect)]) {
    let place = |kind| places.iter().rev().find(|p| p.0 == kind).map(|p| p.1);
    let strip = place(Place::Map);
    let file = app.docs.get(app.active).map(|d| {
        let (v, len) = (&d.view, d.len().max(1) as f64);
        let memory = d.live.as_ref().map_or(0, |l| l.layout.len ^ l.layout.parts().len() as u64);
        let version = memory ^ d.revision ^ d.buffer.generation << 20 ^ (d.rows.ran.1.len() as u64) << 40;
        // Punching it again takes no time worth speaking of, but it need not happen in every frame.
        let kept = Id::unique("lantern-reel");
        let known = ctx.data(|c| c.get_temp::<(u64, u64, Arc<Reel>)>(kept)).filter(|k| (k.0, k.1) == (d.id, version));
        let reel = known.map(|k| k.2).unwrap_or_else(|| {
            let r = Arc::new(reel(d));
            ctx.data_mut(|c| c.insert_temp(kept, (d.id, version, r.clone())));
            r
        });
        let row = v.scroll + v.rows_visible.min(len / v.cols as f64) / 2.0;
        File { id: d.id, version, strip, at: (row * v.cols as f64 / len) as f32, part: (v.rows_visible * v.cols as f64 / len).min(1.0) as f32, line: v.scroll, edits: if d.live.is_none() { d.buffer.generation } else { 0 }, reel }
    });
    // The listing marks the line in its margin, the bytes where it is on the grid, on screen or not. The
    // moth takes the place of the arrow there, between breakpoint and address, and sits beside the byte.
    let listed = |r: &Rect| r.width() < 10.0;
    let next = |of: bool| places.iter().filter(|p| p.0 == Place::Next).map(|p| p.1).find(|r| listed(r) == of);
    let seen = |r: &Rect| strip.is_none_or(|s| s.y_range().contains(r.center().y));
    let next = next(true).map(|r| r.with_max_x(r.right() + 340.0)).or_else(|| next(false).filter(seen).map(|r| r.with_min_x(r.left() - 13.0)));
    let (now, awake, touched, pointer) = ctx.input(|i| {
        let focused = i.focused || i.raw.viewports.values().any(|v| v.focused == Some(true));
        (i.time, focused && i.viewport().visible().unwrap_or(true), !i.events.is_empty(), i.pointer.latest_pos())
    });
    let d = app.docs.get(app.active);
    let out = if d.is_none() || app.settings.full_light { 1.0 } else { 0.0 };
    let alive = moments::alive(ctx);
    let told = Told {
        state: moments::state(ctx).0,
        next,
        // Goes on for a moment, or a quick search would only flicker.
        busy: alive.iter().any(|h| matches!(h.what, Moment::Search(_))),
        saved: alive.iter().rev().find(|h| h.what == Moment::Save).map(|h| h.number),
        caret: place(Place::Caret).map(|r| r.center()),
        wild: alive.iter().filter(|_| awake).map(|h| wild(h.what)).fold(out, f64::max),
        shown: f.weights[1],
        colors: Colors::now(f.weights[0]),
        file,
    };
    if told.file.is_none() && !app.debug.shows() {
        digits(ctx);
    }
    let shared = lantern(ctx);
    let mut l = shared.lock().unwrap();
    if touched && awake {
        l.stirred = now;
    }
    l.told = true;
    l.step(&told, ctx.content_rect().size(), pointer, now, awake);
    if l.moving {
        // Thirty times a second is enough for light.
        ctx.request_repaint_after(Duration::from_millis(30));
    }
}

/// Bytes on the wall of the start screen, almost as dark as that, which only the light brings out.
fn digits(ctx: &Context) {
    let p = ctx.layer_painter(LayerId::background());
    let (area, color) = (ctx.content_rect(), mix(BG(), TEXT(), 0.075));
    let grid = vec2(30.0, 26.0);
    let (cols, rows) = (((area.width() - 76.0) / grid.x) as usize, ((area.height() - 60.0) / grid.y) as usize);
    for i in 0..cols * rows {
        let at = pos2(68.0 + (i % cols) as f32 * grid.x, 58.0 + (i / cols) as f32 * grid.y);
        // Nothing where there is something to read.
        let off = (at - area.center()).abs() - vec2(225.0, 215.0);
        let a = (off.max_elem() / 150.0).clamp(0.0, 1.0);
        if a > 0.0 {
            let byte = (i * 50 + i / cols * 7 + i * i % 11) as u8;
            p.text(at, Align2::LEFT_CENTER, format!("{byte:02X}"), mono(12.0), fade(color, a));
        }
    }
}
