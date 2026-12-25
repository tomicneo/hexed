//! Whole-file overview: byte classes and entropy, doubling as the scrollbar.
use super::{doc::Doc, look::Look, panes, remark, stage, theme::*};
use crate::core::stats::Bucket;
use eframe::egui::{self, Color32, Mesh, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use std::{ops::Range, sync::Arc};

pub const WIDTH: f32 = 64.0;
/// Height of a line of the map.
const STEP: f32 = 2.0;
/// The least height of the frame around what the grid shows.
const FRAME: f32 = 14.0;

/// The map as last drawn, and what it was drawn from.
struct Map {
    area: Rect,
    theme: u64,
    shown: usize,
    buckets: Vec<Bucket>,
    mesh: Arc<Mesh>,
}

/// The first `shown` of `rows` lines: byte classes in `class`, entropy in `ent`.
fn draw(buckets: &[Bucket], class: Rect, ent: Rect, rows: usize, shown: usize) -> Mesh {
    let mut mesh = Mesh::default();
    for r in 0..shown {
        let a = r * buckets.len() / rows;
        let b = ((r + 1) * buckets.len() / rows).max(a + 1).min(buckets.len());
        let n = (b - a) as f32;
        let mean = |f: fn(&Bucket) -> f32| buckets[a..b].iter().map(f).sum::<f32>() / n;
        let (e, zero, ascii, high) = (mean(|b| b.entropy), mean(|b| b.zero), mean(|b| b.ascii), mean(|b| b.high));
        let y = class.top() + r as f32 * STEP;
        let c = mix(mix(MAP_LOW(), MAP_TEXT(), ascii * 1.3), MAP_HIGH(), high);
        mesh.add_colored_rect(Rect::from_min_size(pos2(class.left(), y), vec2(class.width(), STEP)), mix(c, MAP_ZERO(), zero));
        // Pink is for what is packed or encrypted. Code and text stay well below that.
        let w = (e * ent.width()).max(1.0);
        mesh.add_colored_rect(Rect::from_min_size(pos2(ent.left(), y), vec2(w, STEP)), fade(accent(((e - 0.78) * 5.0).clamp(0.0, 1.0)), 0.14 + 0.5 * e * e));
    }
    mesh
}

/// Call `mark` with the top and bottom of what sorted ranges cover on a map of `len` bytes that is
/// `height` points high. Millions may land on the same spot, so what ends less than a point after a
/// mark is taken to be part of it.
fn marks<T>(items: &[T], range: impl Fn(&T) -> Range<u64>, len: u64, height: f32, mut mark: impl FnMut(f32, f32)) {
    let y_of = |pos: u64| (pos as f64 / len as f64) as f32 * height;
    let point = (len as f64 / height as f64) as u64;
    let mut rest = items;
    let mut step = 1;
    while let Some(r) = rest.first().map(&range) {
        mark(y_of(r.start), y_of(r.end));
        let next = r.end.saturating_add(point);
        // The next one is likely about as far away as this one was, which saves searching them all.
        let mut n = step * 2;
        while rest.get(n).is_some_and(|x| range(x).end < next) {
            n *= 2;
        }
        step = rest[..n.min(rest.len())].partition_point(|x| range(x).end < next).max(1);
        rest = &rest[step..];
    }
}

pub fn show(ui: &mut Ui, rect: Rect, doc: &mut Doc, look: &Look, diffs: Option<&[Range<u64>]>) {
    let resp = ui.interact(rect, panes::id(("minimap", doc.id)), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.vline(rect.left(), rect.y_range(), Stroke::new(1.0, LINE()));
    stage::room(ui, rect, stage::Room::Strip);
    let len = doc.len();
    if len == 0 {
        return;
    }
    let mut map = rect.shrink2(vec2(0.0, 6.0));
    // A small file is not stretched over the whole height.
    if doc.live.is_none() {
        map.max.y = map.max.y.min(map.top() + (len.div_ceil(doc.view.cols) as f32 * STEP).max(FRAME));
    }
    if map.height() <= 0.0 {
        return;
    }
    let ran = remark::ran(doc, look);
    stage::place(ui, stage::Place::Map, map);
    let usual = stage::map(ui.ctx());
    let y_of = |pos: u64| map.top() + (pos as f64 / len as f64) as f32 * map.height();
    let class = Rect::from_min_max(pos2(rect.left() + 12.0, map.top()), pos2(rect.left() + 24.0, map.bottom()));
    let ent = Rect::from_min_max(pos2(rect.left() + 28.0, map.top()), pos2(rect.right() - 10.0, map.bottom()));

    // The map wipes in from the top the first time it is available.
    let shown = super::anim::toggle(ui.ctx(), resp.id.with("in"), !doc.overview.buckets.is_empty(), 0.6);
    let buckets = &doc.overview.buckets;
    if usual && !buckets.is_empty() {
        let rows = (map.height() / STEP) as usize;
        let shown = (rows as f32 * shown) as usize;
        let id = resp.id.with("map");
        let same = |m: &Arc<Map>| m.area == map && m.theme == version() && m.shown == shown && m.buckets.len() == buckets.len() && m.buckets.iter().zip(buckets).all(|(a, b)| (a.entropy, a.zero, a.ascii, a.high) == (b.entropy, b.zero, b.ascii, b.high));
        let cached = ui.ctx().data(|d| d.get_temp::<Arc<Map>>(id)).filter(same).unwrap_or_else(|| {
            let m = Arc::new(Map { area: map, theme: version(), shown, buckets: buckets.clone(), mesh: draw(buckets, class, ent, rows, shown).into() });
            ui.ctx().data_mut(|d| d.insert_temp(id, m.clone()));
            m
        });
        p.add(Shape::Mesh(cached.mesh.clone()));
    }

    // Reading a whole program to draw it would take far too long, but what its memory is for is known.
    if let Some(l) = &doc.live {
        let mut below = f32::MIN;
        for (at, r) in l.layout.parts().iter().filter(|_| usual) {
            let (a, b) = (y_of(*at), y_of(at + (r.range.end - r.range.start)));
            // Regions too small to see are left to their neighbours.
            if b - below < 1.0 {
                continue;
            }
            let c = match (r.write, r.exec) {
                (true, true) => MEM_BOTH(),
                (_, true) => MEM_EXEC(),
                (true, _) => MEM_WRITE(),
                _ => MEM_READ(),
            };
            let a = a.max(below);
            let gap = if b - a > 3.0 { 1.0 } else { 0.0 };
            p.rect_filled(Rect::from_min_max(pos2(class.left(), a), pos2(ent.right(), (b - gap).max(a + 1.0))), 1.0, c);
            below = b;
        }
        marks(&l.changed, Range::clone, len, map.height(), |a, b| {
            p.rect_filled(Rect::from_min_max(pos2(rect.left() + 3.0, map.top() + a - 0.75), pos2(rect.left() + 9.0, map.top() + b + 0.75)), 0.0, fade(MOVED(), 0.6));
        });
    }

    let tick = |pos: u64, c: Color32| {
        p.rect_filled(Rect::from_min_size(pos2(rect.left() + 3.0, y_of(pos) - 0.75), vec2(6.0, 1.5)), 0.0, c);
    };
    let block = |c: Color32| {
        let (p, x, top) = (&p, rect.left() + 3.0, map.top());
        move |a: f32, b: f32| {
            p.rect_filled(Rect::from_min_max(pos2(x, top + a - 0.75), pos2(x + 6.0, top + b + 0.75)), 0.0, c);
        }
    };
    if let Some(d) = diffs {
        marks(d, Range::clone, len, map.height(), block(EDIT()));
    } else if !doc.search.show_refs {
        marks(&doc.search.matches, |m| m.start..m.end(), len, map.height(), block(LINK()));
    }
    doc.bookmarks.iter().for_each(|b| tick(b.start, TEXT()));

    // In the gap between the two columns, so without anything to show nothing is missing.
    marks(if usual { &ran } else { &[] }, Range::clone, len, map.height(), |a, b| {
        let top = map.top() + a;
        p.rect_filled(Rect::from_min_max(pos2(rect.left() + 24.5, top), pos2(rect.left() + 27.5, (map.top() + b).max(top + 1.0))), 0.0, DIM());
    });

    let v = &mut doc.view;
    let per = v.cols as f64;
    let (a, b) = (v.scroll * per, (v.scroll + v.rows_visible) * per);
    let h = (((b - a) / len as f64) as f32 * map.height()).max(FRAME);
    let y = map.top() + ((a / len as f64) as f32 * map.height()).min(map.height() - h);
    let view = Rect::from_min_size(pos2(rect.left() + 8.0, y), vec2(rect.width() - 14.0, h));
    let t = super::anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.dragged());
    // With all of it in view there is nothing to frame.
    if usual && (a > 0.0 || b < len as f64) {
        world().view(&p, view, map, t);
    }
    p.rect_filled(Rect::from_min_size(pos2(rect.left() + 3.0, y_of(v.cursor) - 1.0), vec2(6.0, 2.0)), 1.0, HERE());

    if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.is_pointer_button_down_on()) {
        let at = ((pos.y - map.top()) / map.height()).clamp(0.0, 1.0) as f64 * len as f64;
        v.target = (at / per - v.rows_visible / 2.0).clamp(0.0, v.max_scroll(len));
        if resp.dragged() {
            v.scroll = v.target;
        }
        ui.ctx().request_repaint();
    }
    if resp.hovered() && let Some(pos) = resp.hover_pos() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let at = (((pos.y - map.top()) / map.height()).clamp(0.0, 1.0) as f64 * len as f64) as u64;
        let e = buckets.get(((at as f64 / doc.overview.bucket_len.max(1.0)) as usize).min(buckets.len().saturating_sub(1)));
        let sec = doc.image.as_ref().and_then(|i| i.section_at(at)).map(|s| format!("  {}", s.name)).unwrap_or_default();
        let text = match e {
            Some(e) => format!("{at:X}{sec}\nentropy {:.2} of 8", e.entropy * 8.0),
            None => format!("{:X}{sec}", doc.va(at).unwrap_or(at)),
        };
        egui::Tooltip::for_widget(&resp).at_pointer().gap(14.0).show(|ui| ui.label(egui::RichText::new(text).font(mono(11.5)).color(TEXT())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(items: &[Range<u64>], len: u64, height: f32) -> Vec<(f32, f32)> {
        let mut out = vec![];
        marks(items, Range::clone, len, height, |a, b| out.push((a, b)));
        out
    }

    #[test]
    fn lone_marks_far_from_a_dense_cluster_are_drawn() {
        let mut m: Vec<Range<u64>> = (0..1_000_000).map(|i| i * 4..i * 4 + 1).collect();
        let lone = [20_000_000, 30_000_000, 35_000_000u64];
        m.extend(lone.map(|s| s..s + 1));
        let d = drawn(&m, 40_000_000, 588.0);
        for s in lone {
            let y = s as f32 / 40e6 * 588.0;
            assert!(d.iter().any(|&(a, b)| a <= y + 0.5 && b >= y - 0.5), "{s}");
        }
        // The cluster has no gaps, and takes few shapes.
        let top: Vec<_> = d.iter().take_while(|d| d.0 < 58.0).collect();
        assert!(top.windows(2).all(|w| w[1].0 - w[0].1 <= 1.5));
        assert!(d.len() < 200, "{}", d.len());
    }

    #[test]
    fn long_ranges_are_drawn_at_full_length() {
        assert_eq!(drawn(&[4_000_000..36_000_000], 40_000_000, 600.0), [(60.0, 540.0)]);
        // Also when another starts right before.
        let d = drawn(&[3_999_990..3_999_991, 4_000_000..36_000_000, 39_000_000..39_000_001], 40_000_000, 600.0);
        assert_eq!(d.len(), 3);
        assert_eq!(d[1], (60.0, 540.0));
    }

    #[test]
    fn a_small_file_is_not_stretched() {
        let ctx = egui::Context::default();
        install(&ctx);
        let bottom = |len: usize| {
            let mut doc = Doc::new(0, crate::core::buffer::Buffer::from_vec(vec![1; len]), 0.0);
            doc.overview.buckets = vec![Default::default(); 8];
            let mut out = f32::MIN;
            for i in 0..90 {
                let input = egui::RawInput { time: Some(i as f64 / 60.0), ..Default::default() };
                let o = ctx.run_ui(input, |ui| show(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(WIDTH, 600.0)), &mut doc, &Look::empty(), None));
                out = o.shapes.iter().filter(|s| matches!(s.shape, Shape::Mesh(_))).map(|s| s.shape.visual_bounding_rect().bottom()).fold(f32::MIN, f32::max);
                o.drop_without_applying_deltas();
            }
            out
        };
        assert!((60.0..80.0).contains(&bottom(512)), "{}", bottom(512));
        assert!(bottom(1 << 20) > 580.0);
    }

    #[test]
    fn any_size_of_map_works() {
        let m: Vec<Range<u64>> = (0..5000).map(|i| i * 10..i * 10 + 1).collect();
        for height in [f32::MIN_POSITIVE, 1e-3, 0.5, 1.0, 5000.0] {
            assert!(!drawn(&m, 50_000, height).is_empty());
        }
        let ctx = egui::Context::default();
        install(&ctx);
        let mut doc = Doc::new(0, crate::core::buffer::Buffer::from_vec(vec![1; 50_000]), 0.0);
        for height in [0.0, 1.0, 11.0, 12.0, 12.5, 40.0] {
            ctx.run_ui(Default::default(), |ui| show(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(WIDTH, height)), &mut doc, &Look::empty(), Some(&m))).drop_without_applying_deltas();
        }
    }
}
