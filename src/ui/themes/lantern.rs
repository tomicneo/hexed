//! Lantern: the open file is a drum with its bits punched through it and a lamp inside, hung where the
//! map of the file would be. Its light falls on the interface, and everything written there throws a
//! shadow away from the place that is being looked at. A running program is a moth round the lamp, which
//! settles where the program stops.
//!
//! While one works the light keeps away from what is written. It comes out for a moment when something
//! happens, and stays out on the start screen, or everywhere if the user wants that.
//!
//! `room` knows where everything is and how it moves, `light` puts the light over each finished frame.
mod light;
mod room;

use super::{Corners, End, Spec, Wash, Weight, World, rounding, faces::{Faces, Own, jetbrains, windows}};
use crate::ui::{
    anim::{List, Motion, Travel},
    moments::Moment,
    stage::Scene,
    theme::{Role::*, accent, fade, mix, palette, rgb, role, wash},
};
use eframe::egui::{Color32, Painter, Rect, Stroke, StrokeKind, emath::easing, pos2, vec2};

pub const KEY: &str = "lantern";

pub struct Lantern;

impl World for Lantern {
    fn spec(&self) -> &'static Spec {
        &SPEC
    }

    /// The drum shows the file, and two hoops hold what is on screen.
    fn map(&self) -> bool {
        false
    }

    /// The four grounds of bytes differ by more than their color.
    fn wash(&self, p: &Painter, w: Wash, parts: &[(Rect, [f32; 4])]) {
        for (r, radii) in parts {
            p.rect_filled(*r, rounding(*radii), w.color());
            let frame = |c: Color32| {
                p.rect_stroke(*r, rounding(*radii), Stroke::new(1.0, c), StrokeKind::Inside);
            };
            match w {
                Wash::Diff => drop(p.rect_filled(r.with_max_y(r.top() + 2.0), 0.0, role(EDIT))),
                Wash::Hit => frame(fade(role(LINK), 0.6)),
                Wash::Found => frame(role(HERE)),
                _ => {}
            }
        }
    }

    /// A lantern with some of its panes lit.
    fn logo(&self, p: &Painter, rect: Rect, alpha: f32) {
        let u = rect.width() / 16.0;
        let at = |x: f32, y: f32| rect.center() + vec2(x, y) * u;
        let warm = |t: f32| fade(accent(t), alpha);
        let line = (1.1 * u).max(1.0);
        p.circle_stroke(at(0.0, -6.4), 1.5 * u, Stroke::new(line * 0.8, warm(0.0)));
        for (y, t) in [(-4.3, 0.1), (6.6, 1.0)] {
            p.line_segment([at(-5.2, y), at(5.2, y)], Stroke::new(line * 1.3, warm(t)));
        }
        p.rect_stroke(Rect::from_min_max(at(-4.6, -4.3), at(4.6, 6.6)), 0.0, Stroke::new(line * 0.6, fade(mix(role(BG), role(A0), 0.55), alpha)), StrokeKind::Inside);
        for (i, lit) in [true, false, true, true, true, false].into_iter().enumerate() {
            let c = pos2((i % 2) as f32 * 3.4 - 1.7, (i / 2) as f32 * 3.1 - 1.95);
            let pane = Rect::from_center_size(at(c.x, c.y), vec2(2.3, 2.1) * u);
            p.rect_filled(pane, 0.5 * u, if lit { warm((i / 2) as f32 / 2.0) } else { fade(mix(role(BG), role(A0), 0.22), alpha) });
        }
    }
}

static SPEC: Spec = Spec {
    key: KEY,
    name: "Lantern",
    roles: ROLES,
    faces: Faces {
        key: KEY,
        ui: windows(TREBUCHET, &[], 0.98, Own::Geist(400.0)),
        small: windows(TREBUCHET, &[], 0.98, Own::Geist(420.0)),
        medium: windows(TREBUCHET_BOLD, &[], 0.98, Own::Geist(580.0)),
        title: windows(TREBUCHET_BOLD, &[], 0.98, Own::Geist(580.0)),
        note: windows(TREBUCHET, &[], 0.98, Own::Geist(400.0)),
        word: windows(&["Candarab.ttf"], &[], 1.1, Own::Geist(560.0)),
        mono: [jetbrains(430.0), jetbrains(470.0), jetbrains(600.0), jetbrains(760.0)],
    },
    corners: Corners::Round(u8::MAX),
    // Light swells quickly and dies away slowly.
    motion: Motion { hover: [0.10, 0.30], open: Some([0.20, 0.16]), grow: 1.0, ease: easing::cubic_out, travel: Travel::Smooth, caret: Travel::Smooth, scroll: 18.0, pace: 1.0, list: List::Now, glows: 0.0 },
    scene: Scene::Own { install: light::install, tell: room::tell, card: light::card },
    solid: true,
    bars: [4.0, 6.0],
    weight: |b, _| match b {
        0 => Weight::Thin,
        0xFF => Weight::Strong,
        _ => Weight::Normal,
    },
    token: |t| if t == FLOW { Weight::Strong } else { Weight::Normal },
    follows: &[(PRESS, End::First), (ON_PRESS, End::First), (HERE, End::First), (ON_HERE, End::First), (EDIT, End::Second), (MOVED, End::Second), (STOP, End::Second), (YOURS, End::Second), (FLOW, End::First), (BLOOM, End::First)],
    moved: |age| (age == 0).then(|| role(MOVED)),
    shows: |m| match m {
        Moment::Jump => 0.75,
        Moment::Save => 0.3,
        Moment::Break | Moment::Crash => 0.4,
        _ => 0.0,
    },
};

const TREBUCHET: &[&str] = &["trebuc.ttf"];
const TREBUCHET_BOLD: &[&str] = &["trebucbd.ttf"];

#[rustfmt::skip]
const ROLES: [Color32; crate::ui::theme::ROLES] = palette(&[
    (BG, rgb(0x000000)), (RAISED, rgb(0x0A090D)), (HOVER, rgb(0x151319)), (LINE, rgb(0x1C1921)), (LINE_STRONG, rgb(0x37323E)), (TEXT, rgb(0xF6EFE6)), (DIM, rgb(0xB2A9AE)), (FAINT, rgb(0x8A8189)), (LOUD, rgb(0xFFFFFF)),
    (A0, rgb(0xFFA63D)), (A1, rgb(0xFF5577)), (PRESS, rgb(0xFFA63D)), (ON_PRESS, rgb(0x1C0A02)), (LINK, rgb(0x93B1FF)), (WARN, rgb(0xFFD873)), (ON_WARN, rgb(0x1A1200)), (ERROR, rgb(0xFF6257)), (ON_ERROR, rgb(0x1C0402)), (HERE, rgb(0xFFB95C)), (ON_HERE, rgb(0x1C0A02)),
    (EDIT, rgb(0xFF7BA6)), (MOVED, rgb(0xFF7BA6)), (STOP, rgb(0xFF4F6E)), (NEXT, rgb(0xCFF3A6)), (YOURS, rgb(0xFF7BA6)), (CLOSE, rgb(0xC92B45)), (LIMIT, rgb(0x120F14)),
    (SELECT, rgb(0x43203A)), (DIFF, rgb(0x341530)), (HIT, rgb(0x1B1E38)), (FOUND, rgb(0x2F3568)), (MARK, rgb(0x15142A)), (NEAR, rgb(0x121017)), (NEXT_ROW, rgb(0x18240F)),
    (FLOW, rgb(0xFFB454)), (REGISTER, rgb(0xE6D7C6)), (NUMBER, rgb(0x7FD3B2)), (NAME, rgb(0x93B1FF)), (QUOTE, rgb(0xE99FDC)), (COMMENT, rgb(0x9B9099)), (SIGN, rgb(0x8A8189)), (LEAD, rgb(0x423C48)),
    (ZERO, rgb(0x7D757F)), (CONTROL, rgb(0xD98C8C)), (ASCII, rgb(0xF9E8C8)), (HIGH, rgb(0xE89A45)), (FF, rgb(0xFF6C5A)), (PLAIN, rgb(0xE3D9D0)), (LOW, rgb(0x8FA9F5)), (MID, rgb(0xE89A45)), (TOP, rgb(0xFF8DB0)),
    (MAP_ZERO, rgb(0x121016)), (MAP_LOW, rgb(0x4A4350)), (MAP_TEXT, rgb(0xF9E8C8)), (MAP_HIGH, rgb(0xC98A48)), (MEM_EXEC, rgb(0x7A4A14)), (MEM_WRITE, rgb(0x0F4A33)), (MEM_BOTH, rgb(0x8A1F3F)), (MEM_READ, rgb(0x1E2C5E)),
    (SCRIM, wash(0, 0.65)), (SHADOW, wash(0, 0.78)), (BLOOM, wash(0xFFA63D, 0.30)),
]);
