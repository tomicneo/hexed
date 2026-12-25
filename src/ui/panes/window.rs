//! Windows of their own: real ones, drawn in the same frame and with the same state as the main one.
use super::{Do, Host, Pane, Panes, Seen, Window, bring_into, show::has_any, tree::LEAST_WINDOW, viewport};
use crate::ui::{
    chrome::{self, CUSTOM_FRAME, hit},
    stage,
    theme::*,
    widgets::*,
};
use eframe::egui::{
    Align2, Color32, Context, CursorIcon, IconData, Id, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel,
    pos2, vec2,
};
use std::sync::{Arc, LazyLock};

/// Height of the title bar.
const BAR: f32 = 34.0;
/// From this width on the title of a single pane, with all of its buttons, leaves room to move the window by.
const ONE_ROW: f32 = 480.0;

/// Made once: another one, even if it is the same, would be a change to tell the system in every frame.
static ICON: LazyLock<Arc<IconData>> = LazyLock::new(|| Arc::new(chrome::window_icon()));

/// What is known about a window of the system.
pub(super) struct Placed {
    /// What it was made with. The system is only told of differences, so this must not change.
    made: (Option<Pos2>, Vec2, bool),
    /// Where it is, in pixels of the desktop, and its size in points.
    at: Option<Pos2>,
    size: Vec2,
    /// Frames until it has settled where it was put.
    young: u8,
    /// When it was last shown.
    pass: u64,
}

/// The monitors in pixels of the desktop, for [`Panes::monitors`].
pub fn monitors(frame: &eframe::Frame) -> Vec<Rect> {
    let Some(w) = frame.winit_window() else { return vec![] };
    w.available_monitors()
        .map(|m| {
            let (p, s) = (m.position(), m.size());
            Rect::from_min_size(pos2(p.x as f32, p.y as f32), vec2(s.width as f32, s.height as f32))
        })
        .collect()
}

impl Panes {
    pub(super) fn windows(&mut self, ctx: &Context, host: &mut impl Host) {
        // One whose panes have nothing to show now would be an empty frame.
        let all: Vec<Window> = self.layout().windows.iter().filter(|w| has_any(&w.node, host)).cloned().collect();
        let known = |id: &u64| *id == 0 || all.iter().any(|w| w.id == *id);
        self.placed.retain(|id, _| known(id));
        self.seen.retain(|id, _| known(id));
        self.focus.retain(|id, _| known(id));
        self.recent.retain(known);
        for w in all {
            self.one(ctx, w, host);
        }
    }

    fn one(&mut self, ctx: &Context, w: Window, host: &mut impl Host) {
        let id = viewport(w.id);
        let zoom = ctx.zoom_factor();
        let monitors = &self.monitors;
        // Left out for a while, as without an open file, it was closed and is made anew where it was last.
        let pass = ctx.cumulative_pass_nr();
        self.placed.retain(|id, p| *id != w.id || p.pass + 1 >= pass);
        let placed = self.placed.entry(w.id).or_insert_with(|| {
            let at = w.at.map(|at| bring_into(at, w.size, monitors));
            Placed { made: (at.map(|a| (a.to_vec2() / zoom).to_pos2()), w.size, w.maximised), at, size: w.size, young: 2, pass }
        });
        placed.pass = pass;
        let (at, size, maximised) = placed.made;
        let title = self.focus_in(w.id).map_or(String::new(), |p| host.title(p).text);
        let mut b = ViewportBuilder::default()
            .with_title(format!("{title} - hexed"))
            .with_inner_size(size)
            .with_min_inner_size(LEAST_WINDOW)
            .with_decorations(!CUSTOM_FRAME)
            .with_maximized(maximised)
            .with_active(!self.quiet)
            .with_icon(ICON.clone())
            .with_window_level(if w.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
        if let Some(at) = at {
            b = b.with_position(at);
        }
        ctx.show_viewport_immediate(id, b, |ui, _| self.inside(ui, w.id, host));
    }

    fn inside(&mut self, ui: &mut Ui, window: u64, host: &mut impl Host) {
        let ctx = ui.ctx().clone();
        let info = ctx.input(|i| i.viewport().clone());
        let maximised = info.maximized.unwrap_or(false);
        self.follow(&ctx, window, maximised);

        self.notice(&ctx, window);
        let free = host.begin(&ctx, window, self.keys_in(window));
        self.before(&ctx, window, free, host);
        let rect = ctx.content_rect();
        ui.set_clip_rect(rect);
        ui.painter().rect_filled(rect, 0.0, BG());
        stage::back(ui, rect);
        let bar = rect.with_max_y(rect.top() + BAR);
        // One pane alone needs no name besides its own, which goes into the bar if there is room.
        let node = self.layout().node(window);
        let all: Vec<&Pane> = node.iter().flat_map(|n| n.groups()).flat_map(|g| g.here()).filter(|p| host.ready(p)).collect();
        let alone = if let [p] = all[..] { Some(p.id).filter(|_| CUSTOM_FRAME) } else { None };
        let shared = alone.filter(|_| bar.width() >= ONE_ROW);
        let close = CUSTOM_FRAME && self.bar(ui, bar, window, maximised, (alone.is_none(), shared), host);
        let area = if CUSTOM_FRAME { rect.with_min_y(bar.bottom()) } else { rect };
        self.area(ui, area, window, host);
        host.finish(ui, window);
        if CUSTOM_FRAME && !maximised {
            // Black on black needs an edge.
            border(&ctx, rect);
        }
        chrome::resize_edges(&ctx);
        stage::finish(None, &ctx);
        if close || info.close_requested() {
            self.edit(|l| l.close_window(window));
        }
        // The other windows show what was done here.
        if ctx.input(|i| !i.events.is_empty()) {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// Keep the arrangement and the real window in line: people move the one, undo changes the other.
    fn follow(&mut self, ctx: &Context, window: u64, maximised: bool) {
        let (outer, inner, small, ppp) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect, i.viewport().minimized.unwrap_or(false), i.pixels_per_point));
        let (Some(outer), Some(inner)) = (outer, inner) else { return };
        let Some(known) = self.placed.get_mut(&window) else { return };
        let at = pos2((outer.min.x * ppp).round(), (outer.min.y * ppp).round());
        // The scale of the monitor it is made on is not known before it is there.
        if known.young > 0 {
            known.young -= 1;
            if let Some(want) = known.at.filter(|w| !maximised && w.distance(at) > 1.5) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition((want.to_vec2() / ppp).to_pos2()));
                return ctx.request_repaint();
            }
        }
        let l = self.arrangements.debugging.as_mut().filter(|_| self.debugging).unwrap_or(&mut self.arrangements.normal);
        let Some(w) = l.windows.iter_mut().find(|w| w.id == window) else { return };
        if known.young == 0
            && let Some(want) = w.at.filter(|a| known.at != Some(*a))
        {
            // Changed from outside, by an undo or another arrangement, maybe from when there were more monitors.
            let want = bring_into(want, w.size, &self.monitors);
            (w.at, known.at) = (Some(want), Some(want));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition((want.to_vec2() / ppp).to_pos2()));
            if w.size != known.size {
                known.size = w.size;
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(w.size));
            }
            return;
        }
        w.maximised = maximised;
        if !maximised && !small {
            (w.at, w.size) = (Some(at), inner.size());
            (known.at, known.size) = (w.at, w.size);
        }
    }

    /// Name, on top, put back, close. Returns whether to close.
    fn bar(&mut self, ui: &mut Ui, bar: Rect, window: u64, maximised: bool, (named, shared): (bool, Option<u64>), host: &impl Host) -> bool {
        let ctx = ui.ctx().clone();
        let bg = ui.interact(bar, Id::unique(("panes-bar", window)), Sense::click_and_drag());
        if bg.drag_started_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximised));
        }
        let on_top = self.layout().windows.iter().any(|w| w.id == window && w.on_top);
        let focused = ctx.input(|i| i.focused);
        let mut x = bar.right();
        let mut one = |glyph: &str, name: &str, tip: &str, hover: Color32, on: bool| {
            x -= 38.0;
            let r = Rect::from_min_size(pos2(x, bar.top()), vec2(38.0, bar.height() - 1.0));
            let (resp, t) = hit(ui, r, Id::unique(("panes-bar", window, glyph)), name);
            ui.painter().rect_filled(r, 0.0, fade(hover, t));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon(13.0), if on { LINK() } else { mix(DIM(), TEXT(), t) });
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::Default);
            }
            resp.on_hover_text(tip).clicked()
        };
        let close = one(ph::X, "Close window", "Close, and put everything in it back", CLOSE(), false);
        let back = one(ph::ARROW_U_DOWN_LEFT, "Put back", "Put this pane back", LINE(), false);
        let pin = one(Do::OnTop.icon(), "Keep on top", if on_top { "No longer on top of other programs" } else { "Keep on top of other programs" }, LINE(), on_top);
        let p = ui.painter();
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, LINE()));
        world().logo(ui.painter(), Rect::from_center_size(pos2(bar.left() + 19.0, bar.center().y), vec2(14.0, 14.0)), if focused { 1.0 } else { 0.45 });
        let pane: Option<Pane> = self.focus_in(window).cloned();
        self.seen.entry(window).or_insert_with(Seen::new).bar = shared.map(|p| (p, Rect::from_x_y_ranges(bar.left() + 20.0..=x - 2.0, bar.top()..=bar.bottom() - 1.0)));
        if let Some(p) = pane.as_ref().filter(|_| named) {
            text_at(ui, pos2(bar.left() + 36.0, bar.center().y), &host.title(p).text, medium(12.5), if focused { TEXT() } else { DIM() }, x - bar.left() - 48.0);
        }
        if pin {
            self.keep_on_top(window);
        }
        if back && let Some(p) = pane {
            self.edit(|l| l.put_back(p.id));
            self.give(p.id);
        }
        close
    }
}

fn border(ctx: &Context, rect: Rect) {
    super::zoom::above(ctx, Id::unique("panes-border")).rect_stroke(rect, 0.0, Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
}
