//! hexed: two waves meet, violet and pink on black. The look everything began with.
use super::{Corners, End, Spec, Under, Weight, World, faces::{Faces, geist, jetbrains}, front, over_all, under};
use crate::ui::{
    anim::{self, List, Motion, Travel},
    moments::Moment,
    stage::{Frame, Place, Scene, Wgsl},
    theme::{Role::*, fade, mix, palette, rgb, role, wash, word},
    widgets::gradient,
};
use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, FontId, Id, ImageData, Painter, Pos2, RawInput, Rect, Stroke, StrokeKind, TextureId, ViewportId, lerp,
    emath::easing,
    text::{LayoutJob, TextFormat},
};

pub struct Hexed;

impl World for Hexed {
    fn spec(&self) -> &'static Spec {
        &SPEC
    }

    /// From violet to pink.
    fn word(&self, p: &Painter, at: Pos2, alpha: f32) {
        let mut job = LayoutJob::default();
        for (i, c) in "hexed".char_indices() {
            job.append(&"hexed"[i..i + c.len_utf8()], 0.0, TextFormat::simple(word(34.0), fade(mix(role(LINK), role(HERE), i as f32 / 4.0), alpha)));
        }
        let g = p.layout_job(job);
        p.galley(Align2::CENTER_CENTER.anchor_size(at, g.size()).min, g, role(TEXT));
    }

    /// What was written is still marked as changed since the file was opened, so a light runs along the
    /// lines instead of only taking them away.
    fn under(&self, p: &Painter, u: Under, r: Rect) {
        let Under::Saved(t) = u else { return under(p, u, r) };
        let x = lerp(r.right() + HEAD..=r.left(), t);
        under(p, Under::Edited, r.with_min_x(x.min(r.right())));
        let head = Rect::from_x_y_ranges(x - HEAD..=x, r.bottom() - 2.5..=r.bottom() - 1.0);
        p.with_clip_rect(r.intersect(p.clip_rect())).add(gradient(head, [0.0; 4], 1.0 / p.pixels_per_point(), |q| fade(role(LOUD), (q.x - head.left()) / HEAD)));
    }

    /// After a crash a wave of light goes over everything, once.
    fn ring(&self, p: &Painter, r: Rect, m: Moment, t: f32) {
        let c = r.center();
        match m {
            Moment::Jump => drop(p.rect_stroke(r.expand(t * 9.0), 5.0 + t * 6.0, Stroke::new(1.5, fade(role(HERE), t)), StrokeKind::Outside)),
            Moment::Break => drop(p.circle_stroke(c, 16.0 - 12.0 * t, Stroke::new(1.0, fade(role(STOP), t)))),
            Moment::Crash => {
                p.circle_stroke(c, 16.0 - 12.0 * t, Stroke::new(1.0, fade(role(ERROR), t)));
                let (p, far) = over_all(p, c);
                front(&p, c, far * (1.0 - t * t), &[(-220.0, 0.0), (-90.0, 0.07), (-14.0, 0.22), (0.0, 0.30), (14.0, 0.0)], fade(role(ERROR), (2.0 * t).min(1.0)));
            }
            _ => {}
        }
    }

    fn feed(&self, ctx: &Context, f: &Frame, places: &[(Place, Rect)], own: &mut [[f32; 4]; 32]) {
        let mut at = f.pointer;
        let here = at[0] > -1e3;
        let mut lit = here as u8 as f32;
        // The light comes and goes softly where the pointer enters and leaves. Cards have none.
        if ctx.content_rect().size() == f.size.into() {
            let id = Id::unique(("hexed-light", ctx.viewport_id()));
            lit = anim::toggle(ctx, id, here, if ctx.input(|i| i.focused) { 0.4 } else { 0.0 });
            if here {
                ctx.data_mut(|d| d.insert_temp(id, at));
            } else {
                at = ctx.data(|d| d.get_temp(id)).unwrap_or(at);
            }
        }
        let beside = ctx.viewport_id() != ViewportId::ROOT || places.iter().any(|p| p.0 == Place::Tab);
        // Where its time stands still the first wave would stay for good.
        let age = if beside || f.still > 0.5 { 1e3 } else { (f.tau - STILL) / SPEED };
        own[0] = [at[0], at[1], lit, age];
        let [r, g, b, _] = role(ERROR).to_normalized_gamma_f32();
        own[1] = [r, g, b, beside as u8 as f32];
    }
}

/// Length of the light that runs along what was saved.
const HEAD: f32 = 36.0;

/// How fast the waves go on, and where they stand when nothing moves.
const SPEED: f32 = 0.35;
const STILL: f32 = 2.1;

static SPEC: Spec = Spec {
    key: "hexed",
    name: "hexed",
    roles: ROLES,
    faces: Faces {
        key: "hexed",
        ui: geist(400.0),
        small: geist(400.0),
        medium: geist(560.0),
        title: geist(560.0),
        note: geist(400.0),
        word: geist(560.0),
        mono: [jetbrains(400.0); 4],
    },
    corners: Corners::Round(u8::MAX),
    motion: Motion { hover: [0.12, 0.12], open: None, grow: 1.0, ease: easing::cubic_out, travel: Travel::Smooth, caret: Travel::Smooth, scroll: 20.0, pace: 1.0, list: List::Now, glows: 0.0 },
    scene: Scene::Wgsl(Wgsl {
        source: include_str!("hexed.wgsl"),
        bake: None,
        picture: Some(digits),
        scale: 1.0,
        ambient: |_| SPEED,
        still: STILL,
        rooms: [1.0, 0.45, 0.0, 0.0, 0.0, 1.0],
        dense: 1.0,
        lingers: 0.0,
        lasts: |m| match m {
            Moment::Open(_) | Moment::Crash => 1.0,
            Moment::Jump => 0.75,
            _ => 0.0,
        },
    }),
    solid: false,
    bars: [3.0, 6.0],
    weight: |_, _| Weight::Normal,
    token: |_| Weight::Normal,
    follows: &[(PRESS, End::Middle), (ON_PRESS, End::Middle), (LINK, End::First), (HERE, End::Second), (EDIT, End::Second), (MOVED, End::Second), (STOP, End::Second), (YOURS, End::Second), (SELECT, End::First), (DIFF, End::Second), (HIT, End::First), (FOUND, End::First), (MARK, End::First), (NEAR, End::First), (NEXT_ROW, End::Second), (FLOW, End::First), (NAME, End::First), (BLOOM, End::Middle)],
    moved: |age| (age == 0).then(|| role(MOVED)),
    shows: |m| match m {
        Moment::Jump => 0.75,
        Moment::Save => 0.24,
        Moment::Break => 0.3,
        Moment::Crash => 0.65,
        _ => 0.0,
    },
};

#[rustfmt::skip]
const ROLES: [Color32; crate::ui::theme::ROLES] = palette(&[
    (BG, rgb(0x000000)), (RAISED, rgb(0x08070B)), (HOVER, rgb(0x121017)), (LINE, rgb(0x18161E)), (LINE_STRONG, rgb(0x2A2733)), (TEXT, rgb(0xECE8F4)), (DIM, rgb(0x9A93AA)), (FAINT, rgb(0x676075)), (LOUD, rgb(0xFFFFFF)),
    (A0, rgb(0x8B5CF6)), (A1, rgb(0xFF5CAA)), (PRESS, rgb(0x8F41A5)), (ON_PRESS, rgb(0xFFFFFF)), (LINK, rgb(0xB79CFF)), (WARN, rgb(0xFFB86B)), (ON_WARN, rgb(0x000000)), (ERROR, rgb(0xFF6B81)), (ON_ERROR, rgb(0x000000)), (HERE, rgb(0xFF5CAA)), (ON_HERE, rgb(0xFFFFFF)),
    (EDIT, rgb(0xFF5CAA)), (MOVED, rgb(0xFF5CAA)), (STOP, rgb(0xFF5CAA)), (NEXT, rgb(0xECE8F4)), (YOURS, rgb(0xFF5CAA)), (CLOSE, rgb(0xC42B4A)), (LIMIT, rgb(0x0E0C14)),
    (SELECT, wash(0x8B5CF6, 0.45)), (DIFF, wash(0xFF5CAA, 0.26)), (HIT, wash(0xB79CFF, 0.2)), (FOUND, wash(0xB79CFF, 0.26)), (MARK, wash(0x8B5CF6, 0.16)), (NEAR, wash(0x8B5CF6, 0.10)), (NEXT_ROW, wash(0xFF5CAA, 0.14)),
    (FLOW, rgb(0xB79CFF)), (REGISTER, rgb(0xC2BAD0)), (NUMBER, rgb(0xA08FD0)), (NAME, rgb(0xB79CFF)), (QUOTE, rgb(0xE5B1DD)), (COMMENT, rgb(0x676075)), (SIGN, rgb(0x9A93AA)), (LEAD, rgb(0x3A3642)),
    (ZERO, rgb(0x665F72)), (CONTROL, rgb(0x938BA3)), (ASCII, rgb(0xECE8F4)), (HIGH, rgb(0xA08FD0)), (FF, rgb(0xC77BA6)), (PLAIN, rgb(0xD9D4E3)), (LOW, rgb(0x9080EC)), (MID, rgb(0xC58BFF)), (TOP, rgb(0xFFA3CF)),
    (MAP_ZERO, rgb(0x121016)), (MAP_LOW, rgb(0x3B3548)), (MAP_TEXT, rgb(0xDDD7EA)), (MAP_HIGH, rgb(0x8674C4)), (MEM_EXEC, rgb(0x322159)), (MEM_WRITE, rgb(0x211C2E)), (MEM_BOTH, rgb(0x996E40)), (MEM_READ, rgb(0x18161E)),
    (SCRIM, wash(0, 0.65)), (SHADOW, wash(0, 0.78)), (BLOOM, wash(0xD15CC8, 0.45)),
]);

/// Points of a digit of the background, and pixels for each.
const CELL: [usize; 2] = [8, 16];
const FINE: usize = 2;

/// The sixteen digits side by side, for the shader.
fn digits() -> ColorImage {
    let ctx = egui::Context::default();
    ctx.set_fonts(super::faces::definitions(None));
    let mut input = RawInput::default();
    input.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(FINE as f32);
    let mut text = None;
    let out = ctx.run_ui(input, |ui| text = Some(ui.painter().layout_no_wrap("0123456789ABCDEF".into(), FontId::monospace(12.0), Color32::WHITE)));
    let (w, h) = (CELL[0] * FINE, CELL[1] * FINE);
    let mut image = ColorImage::filled([w * 16, h], Color32::TRANSPARENT);
    let atlas = out.textures_delta.set.get(&TextureId::default()).and_then(|all| all.iter().rev().find(|d| d.pos.is_none()));
    if let (Some(text), Some(ImageData::Color(atlas))) = (text, atlas.map(|d| &d.image)) {
        let advance = text.size().x / 16.0;
        for (i, [a, .., b]) in text.rows[0].visuals.mesh.vertices.as_chunks::<4>().0.iter().enumerate() {
            let at = |x: f32, from: f32| ((x - from) * FINE as f32).round() as usize;
            let (x0, y0) = (at(a.pos.x, i as f32 * advance), at(a.pos.y, 0.0));
            for y in a.uv.y as usize..b.uv.y as usize {
                for x in a.uv.x as usize..b.uv.x as usize {
                    let (to_x, to_y) = (x0 + x - a.uv.x as usize, y0 + y - a.uv.y as usize);
                    if to_x < w && to_y < h && x < atlas.width() && y < atlas.height() {
                        image[(i * w + to_x, to_y)] = atlas[(x, y)];
                    }
                }
            }
        }
    }
    out.drop_without_applying_deltas();
    image
}
