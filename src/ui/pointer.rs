//! The mouse pointer: a bare triangle, white on what is dark and black on what is light, so that it never
//! gets lost in what it points at.
//!
//! Windows draws it, as any other pointer, so it is where the mouse is and costs no frame. Fields to type in
//! and edges to pull keep the pointer that everybody knows.
use super::theme::{BG, luminance};
use eframe::egui::{Color32, Context, CursorIcon, CustomCursorImage, Id, LayerId, Pos2, Rect, Shape, Vec2, ViewportId, layers::GraphicLayers, pos2, vec2};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

/// From the tip, in points of the screen: zooming does not make a pointer larger.
const CORNERS: [Vec2; 3] = [Vec2::ZERO, vec2(16.0, 8.0), vec2(8.0, 16.0)];
/// How wide the edge is, which has the other colour. On an even ground nobody sees it, and where dark and
/// light meet it keeps the form.
const EDGE: f32 = 1.0;
/// Room for the edge around the corners.
const ROOM: f32 = 1.5;
/// How light it has to be below for a black one, and how dark for a white one again. In between it stays as
/// it is, or it would flicker on what glows.
const LIGHT: [f32; 2] = [0.42, 0.32];

/// Boxes that are as thin as this are lines.
const THIN: f32 = 3.0;

/// Whether the pointer is black, kept with each window.
#[derive(Clone, Copy, Default)]
struct Black(bool);
#[derive(Clone, Copy)]
struct Off;

pub fn install(ctx: &Context) {
    ctx.on_end_pass("pointer", Arc::new(|ui| follow(ui.ctx())));
}

/// Whether the triangle is shown at all, or the pointer of Windows.
pub fn set(ctx: &Context, own: bool) {
    let id = Id::unique("pointer-off");
    ctx.data_mut(|d| if own { d.remove::<Off>(id) } else { _ = d.insert_temp(id, Off) });
}

/// Once all of a window is painted.
fn follow(ctx: &Context) {
    let icon = ctx.output(|o| o.cursor_icon);
    let own = matches!(icon, CursorIcon::Default | CursorIcon::PointingHand) && ctx.data(|d| d.get_temp::<Off>(Id::unique("pointer-off"))).is_none();
    // Who drags something out of the window still has the pointer.
    let Some(tip) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let (scale, zoom) = ctx.input(|i| (i.viewport().native_pixels_per_point.unwrap_or(i.pixels_per_point), i.pixels_per_point));
    let image = own.then(|| {
        let id = Id::unique("pointer").with(ctx.viewport_id());
        let was = ctx.data(|d| d.get_temp::<Black>(id)).unwrap_or_default().0;
        let light = luminance(below(ctx, tip, scale / zoom));
        let black = light > LIGHT[was as usize];
        ctx.data_mut(|d| d.insert_temp(id, Black(black)));
        drawn(black, scale)
    });
    ctx.set_cursor_image(image.clone());
    // egui hands images to the main window only.
    #[cfg(windows)]
    if ctx.viewport_id() != ViewportId::ROOT {
        if image.is_some() {
            ctx.set_cursor_icon(CursorIcon::Default);
        }
        windows::show(ctx, image.as_ref());
    }
}

// ---------------------------------------------------------------- What it is on

/// The colour of what is painted under the triangle. Letters and lines are not looked at: they are thin, and the
/// ground is what the pointer could be lost in. Nor is what the graphics card draws by itself, which lies on `BG`.
fn below(ctx: &Context, tip: Pos2, size: f32) -> Color32 {
    let first = LayerId::background();
    let mut layers: Vec<LayerId> = std::iter::once(first).chain(ctx.memory(|m| m.layer_ids().filter(|l| *l != first).collect::<Vec<_>>())).collect();
    layers.sort_by_key(|l| l.order);
    let layers: Vec<_> = layers.into_iter().map(|l| (l, ctx.layer_transform_from_global(l))).collect();
    // The middle, and halfway from there to the corners.
    let middle = (CORNERS[0] + CORNERS[1] + CORNERS[2]) / 3.0;
    let spots = [middle, middle + (CORNERS[0] - middle) / 2.0, middle + (CORNERS[1] - middle) / 2.0, middle + (CORNERS[2] - middle) / 2.0].map(|v| tip + v * size);
    let found = ctx.graphics(|g| spots.map(|p| at(g, &layers, p)));
    let mean = |f: fn(&Color32) -> u8| (found.iter().map(|c| f(c) as u32).sum::<u32>() / found.len() as u32) as u8;
    Color32::from_rgb(mean(Color32::r), mean(Color32::g), mean(Color32::b))
}

fn at(g: &GraphicLayers, layers: &[(LayerId, Option<eframe::egui::emath::TSTransform>)], p: Pos2) -> Color32 {
    let mut out = BG();
    for (layer, back) in layers {
        let p = back.map_or(p, |t| t * p);
        for s in g.get(*layer).into_iter().flat_map(|l| l.all_entries()) {
            if s.clip_rect.contains(p) {
                add(&s.shape, p, &mut out);
            }
        }
    }
    out
}

fn add(s: &Shape, p: Pos2, out: &mut Color32) {
    let fill = match s {
        Shape::Vec(all) => return all.iter().for_each(|s| add(s, p, out)),
        // A soft one is a shadow or a glow.
        Shape::Rect(r) if r.brush.is_none() && r.blur_width < 2.0 && r.rect.size().min_elem() > THIN && r.rect.contains(p) => r.fill,
        Shape::Circle(c) if c.center.distance_sq(p) <= c.radius * c.radius => c.fill,
        Shape::Path(f) if f.closed && f.fill != Color32::TRANSPARENT && inside(&f.points, p) => f.fill,
        Shape::Mesh(m) if m.texture_id == Default::default() => {
            for t in m.indices.as_chunks::<3>().0 {
                let v = t.map(|i| m.vertices[i as usize]);
                let Some(k) = weights(v.map(|v| v.pos), p) else { continue };
                let mixed = |f: fn(&Color32) -> u8| (0..3).map(|i| f(&v[i].color) as f32 * k[i]).sum::<f32>().round() as u8;
                *out = out.blend(Color32::from_rgba_premultiplied(mixed(Color32::r), mixed(Color32::g), mixed(Color32::b), mixed(Color32::a)));
            }
            return;
        }
        _ => return,
    };
    *out = out.blend(fill);
}

fn inside(points: &[Pos2], p: Pos2) -> bool {
    let mut odd = false;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            odd = !odd;
        }
    }
    odd
}

/// How much each corner of a triangle counts at `p`, if that is in it.
fn weights([a, b, c]: [Pos2; 3], p: Pos2) -> Option<[f32; 3]> {
    if !Rect::from_points(&[a, b, c]).contains(p) {
        return None;
    }
    let cross = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;
    let all = cross(b - a, c - a);
    let k = [cross(b - p, c - p) / all, cross(c - p, a - p) / all, cross(a - p, b - p) / all];
    k.iter().all(|k| *k >= 0.0).then_some(k)
}

// ---------------------------------------------------------------- What it looks like

/// `scale`: pixels to a point.
fn drawn(black: bool, scale: f32) -> CustomCursorImage {
    // Who gets the same picture again need not give it to Windows again.
    static DRAWN: Mutex<Option<HashMap<(bool, u32), CustomCursorImage>>> = Mutex::new(None);
    let scale = if scale.is_finite() { scale.clamp(1.0, 8.0) } else { 1.0 };
    DRAWN.lock().unwrap().get_or_insert_default().entry((black, scale.to_bits())).or_insert_with(|| draw(black, scale)).clone()
}

fn draw(black: bool, scale: f32) -> CustomCursorImage {
    let room = (ROOM * scale).ceil();
    let size = (16.0 * scale + 2.0 * room).ceil() as usize;
    // The hot spot is a whole pixel, and the tip is in the middle of it.
    let corners = CORNERS.map(|c| (c * scale).to_pos2() + vec2(room + 0.5, room + 0.5));
    let mut rgba = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let away = (0..3).map(|i| to_line(p, corners[i], corners[(i + 1) % 3])).fold(f32::MAX, f32::min);
            let out = if weights(corners, p).is_some() { -away } else { away };
            let covered = |edge: f32| (0.5 - (out - edge)).clamp(0.0, 1.0);
            let (all, fill) = (covered(EDGE * scale / 2.0), covered(-EDGE * scale / 2.0));
            let level = ((if black { 1.0 - fill } else { fill }) * 255.0).round() as u8;
            rgba.extend([level, level, level, (all * 255.0).round() as u8]);
        }
    }
    CustomCursorImage { rgba: rgba.into(), size: [size as u16; 2], hotspot: [room as u16; 2] }
}

fn to_line(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let along = ((p - a).dot(b - a) / (b - a).length_sq()).clamp(0.0, 1.0);
    p.distance(a + (b - a) * along)
}

// ---------------------------------------------------------------- In windows of their own

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{cell::{Cell, RefCell}, ptr::null_mut, sync::OnceLock};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{ClientToScreen, CreateBitmap, DeleteObject},
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::*,
    };

    thread_local! {
        /// What answered the messages of a window before.
        static BEFORE: RefCell<HashMap<isize, WNDPROC>> = RefCell::default();
        /// The pictures that were made into pointers, by where they are. They are kept in `DRAWN` for good.
        static MADE: RefCell<HashMap<usize, HCURSOR>> = RefCell::default();
        /// What the window under the mouse shows, null for what it would show by itself.
        static SHOWN: Cell<HCURSOR> = const { Cell::new(null_mut()) };
    }

    /// Asks a window to show it once more, since what was shown before a frame is set again after it.
    fn again() -> u32 {
        static ID: OnceLock<u32> = OnceLock::new();
        *ID.get_or_init(|| unsafe { RegisterWindowMessageW(windows_sys::w!("hexed.pointer")) })
    }

    pub fn show(ctx: &Context, image: Option<&CustomCursorImage>) {
        let new = image.map_or(null_mut(), made);
        let changed = SHOWN.replace(new) != new;
        let Some(window) = under_mouse(ctx) else { return };
        let known = BEFORE.with_borrow(|b| b.contains_key(&(window as isize)));
        unsafe {
            if !known {
                let before = GetWindowLongPtrW(window, GWLP_WNDPROC);
                if before == 0 {
                    return;
                }
                BEFORE.with_borrow_mut(|b| b.insert(window as isize, std::mem::transmute::<isize, WNDPROC>(before)));
                SetWindowLongPtrW(window, GWLP_WNDPROC, answer as *const () as isize);
            }
            if changed || !known {
                PostMessageW(window, again(), 0, 0);
            }
        }
    }

    /// The window that is being drawn, if the mouse is over it.
    fn under_mouse(ctx: &Context) -> Option<HWND> {
        let (inner, scale) = ctx.input(|i| (i.viewport().inner_rect, i.pixels_per_point));
        let corner = inner?.min;
        unsafe {
            let (mut at, mut zero, mut area) = (POINT::default(), POINT::default(), RECT::default());
            if GetCursorPos(&mut at) == 0 {
                return None;
            }
            let window = GetAncestor(WindowFromPoint(at), GA_ROOT);
            // Tests have windows only on paper, and there it would be one of somebody else.
            if window.is_null() || GetWindowThreadProcessId(window, null_mut()) != GetCurrentThreadId() || GetClientRect(window, &mut area) == 0 || ClientToScreen(window, &mut zero) == 0 {
                return None;
            }
            let near = |a: f32, b: i32| (a * scale - b as f32).abs() <= 2.0;
            (near(corner.x, zero.x) && near(corner.y, zero.y)).then_some(window)
        }
    }

    unsafe extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let shown = SHOWN.try_with(Cell::get).unwrap_or(null_mut());
        let before = BEFORE.try_with(|b| b.try_borrow().ok().and_then(|b| b.get(&(window as isize)).copied())).ok().flatten().flatten();
        unsafe {
            if !shown.is_null() {
                // Only inside: the edges have pointers of their own.
                if message == WM_SETCURSOR && l as u32 & 0xFFFF == HTCLIENT {
                    SetCursor(shown);
                    return 1;
                }
                if message == again() {
                    let mut at = POINT::default();
                    if GetCursorPos(&mut at) != 0 && GetAncestor(WindowFromPoint(at), GA_ROOT) == window {
                        SetCursor(shown);
                    }
                    return 0;
                }
            }
            if message == WM_NCDESTROY {
                _ = BEFORE.try_with(|b| b.try_borrow_mut().map(|mut b| b.remove(&(window as isize))));
                if let Some(f) = before {
                    SetWindowLongPtrW(window, GWLP_WNDPROC, f as *const () as isize);
                }
            }
            match before {
                Some(_) => CallWindowProcW(before, window, message, w, l),
                None => DefWindowProcW(window, message, w, l),
            }
        }
    }

    fn made(image: &CustomCursorImage) -> HCURSOR {
        MADE.with_borrow_mut(|m| *m.entry(image.rgba.as_ptr() as usize).or_insert_with(|| make(image)))
    }

    /// Null if it cannot be made, which leaves the usual pointer.
    fn make(image: &CustomCursorImage) -> HCURSOR {
        let (wide, high) = (image.size[0] as i32, image.size[1] as i32);
        // Red and blue change places, but they are the same here.
        let mask = vec![0xFFu8; (wide as usize).div_ceil(16) * 2 * high as usize];
        unsafe {
            let color = CreateBitmap(wide, high, 1, 32, image.rgba.as_ptr().cast());
            let mask = CreateBitmap(wide, high, 1, 1, mask.as_ptr().cast());
            let made = CreateIconIndirect(&ICONINFO { fIcon: 0, xHotspot: image.hotspot[0].into(), yHotspot: image.hotspot[1].into(), hbmMask: mask, hbmColor: color });
            DeleteObject(color);
            DeleteObject(mask);
            made
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn windows_takes_it() {
            for scale in [1.0, 1.25, 2.0, 3.5] {
                let image = drawn(false, scale);
                let made = make(&image);
                assert!(!made.is_null());
                let mut info = ICONINFO::default();
                unsafe {
                    assert!(GetIconInfo(made, &mut info) != 0);
                    assert_eq!((info.fIcon, info.xHotspot, info.yHotspot), (0, image.hotspot[0] as u32, image.hotspot[1] as u32));
                    DeleteObject(info.hbmColor);
                    DeleteObject(info.hbmMask);
                    DestroyCursor(made);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// White with a black edge or the other way round, and the tip is where one clicks.
    #[test]
    fn a_bare_triangle() {
        for scale in [1.0, 1.5, 2.0] {
            for black in [false, true] {
                let i = drawn(black, scale);
                let pixel = |v: Vec2| {
                    let at = (v * scale).round() + vec2(i.hotspot[0] as f32, i.hotspot[1] as f32);
                    let n = (at.y as usize * i.size[0] as usize + at.x as usize) * 4;
                    (i.rgba[n], i.rgba[n + 3])
                };
                assert_eq!(i.rgba.len(), i.size[0] as usize * i.size[1] as usize * 4);
                assert_eq!(pixel(vec2(8.0, 8.0)), (if black { 0 } else { 255 }, 255), "the middle at {scale}");
                assert!(pixel(Vec2::ZERO).1 > 200, "the tip at {scale}");
                assert_eq!(pixel(vec2(15.0, 0.0)).1, 0, "beside it at {scale}");
                assert!(Arc::ptr_eq(&i.rgba, &drawn(black, scale).rgba), "it is made once");
            }
        }
    }

    #[test]
    fn what_lies_below_is_added_up() {
        let square = Rect::from_min_size(Pos2::ZERO, vec2(10.0, 10.0));
        let mut c = Color32::BLACK;
        add(&Shape::rect_filled(square, 0.0, Color32::from_white_alpha(128)), pos2(5.0, 5.0), &mut c);
        assert!((126..=130).contains(&c.r()), "{c:?}");
        add(&Shape::rect_filled(square, 0.0, Color32::WHITE), pos2(15.0, 5.0), &mut c);
        assert!(c.r() < 131, "it is not there: {c:?}");
        add(&Shape::rect_filled(square.with_max_x(2.0), 0.0, Color32::WHITE), pos2(1.0, 5.0), &mut c);
        assert!(c.r() < 131, "only a line: {c:?}");
        let corners = vec![pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(0.0, 10.0)];
        add(&Shape::convex_polygon(corners.clone(), Color32::RED, eframe::egui::Stroke::NONE), pos2(8.0, 8.0), &mut c);
        assert!(c.r() < 131, "beside the long side: {c:?}");
        add(&Shape::convex_polygon(corners, Color32::RED, eframe::egui::Stroke::NONE), pos2(2.0, 2.0), &mut c);
        assert_eq!(c, Color32::RED);
    }
}
