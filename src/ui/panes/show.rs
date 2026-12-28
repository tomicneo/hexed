//! Drawing the panes of one window: titles, tabs, seams, and what is folded into the edges.
use super::{
    Choice, Do, HEAD, Hold, Host, Pane, Panes, Preset, Seen, Side, Stay, Target, Title, View, What, drag,
    fit::{self, Rules, STRIP, Shares, to_pixels, to_points},
    salted,
    tree::{Group, Node},
    zoom,
};
use crate::ui::{anim, chrome::hit, commands, theme::*, themes::Here, widgets::*};
use eframe::egui::{
    self, Align2, AreaState, Color32, Context, CursorIcon, FontId, Id, Key, LayerId, Modal, Modifiers, Order, Painter, Popup, Pos2, Rect, Role, ScrollArea, Sense, SetOpenCommand, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2, ViewportCommand, WidgetInfo, emath::easing, pos2, vec2,
};
use std::collections::HashMap;

/// How long panes take to their new places.
const GLIDE: f64 = 0.18;
/// How far beside a seam it can be taken.
const GRIP: f32 = 4.0;
const BUTTON: f32 = 24.0;
/// How far the edge fades beyond which there is more.
const FADE: f32 = 36.0;
/// Room for an icon before a short name.
const MARK: f32 = 19.0;

/// Where everything was when something changed.
#[derive(Clone)]
pub(super) struct Glide {
    from: HashMap<u64, Rect>,
    /// Those that left, and the edge they close to. Without one they stay until they are covered.
    gone: Vec<(u64, Option<Side>)>,
    /// One pane grows over the others or shrinks back from them, which stay where they are below it.
    under: bool,
    at: f64,
}

/// A folded group that is out for a moment.
#[derive(Clone)]
pub(super) struct Over {
    pub group: u64,
    /// The one in front of it, once it was drawn.
    pane: u64,
    /// Called by key or used since: it stays until something else is.
    held: bool,
    /// When the pointer left it.
    left: Option<f64>,
    pub leaving: Option<f64>,
    rect: Rect,
}

/// Seams on the move, and what they were before.
pub(super) struct Pull {
    pub window: u64,
    seams: Vec<(Shares, usize)>,
    from: Pos2,
    before: super::Layout,
}

#[derive(Clone, Copy)]
pub(super) struct Zooming {
    /// Where the wheel is, between the sizes that are used.
    wheel: f32,
    shown: f64,
    last: f32,
    seen: f64,
    /// What stays in place, from the corner of the pane.
    about: Vec2,
}

/// What a click in a title asks for.
enum Act {
    Do(Do),
    /// Another tab than the one in front, perhaps.
    Close(u64),
    Raise(u64),
    Join(u64),
    Choose(Choice),
    Lift(What),
}

/// One group as it is drawn.
struct Shown<'a> {
    group: &'a Group,
    panes: &'a [Pane],
    front: Pane,
    /// Its place at its full size, and what of that can be seen while it moves.
    rect: Rect,
    clip: Rect,
}

impl Seen {
    pub fn new() -> Self {
        let r = Rect::NOTHING;
        Seen {
            rect: r,
            whole: r,
            origin: Pos2::ZERO,
            ppp: 1.0,
            fit: Default::default(),
            tabs: HashMap::new(),
            now: HashMap::new(),
            glide: None,
            front: vec![],
            full: false,
            typing: false,
            over: None,
            bar: None,
        }
    }

    /// Whether a pane is on screen.
    pub fn shows(&self, pane: u64) -> bool {
        self.front.iter().any(|f| f.1 == pane) || self.over.as_ref().is_some_and(|o| o.pane == pane && o.leaving.is_none())
    }

    /// Where a pane is on screen.
    pub fn at(&self, pane: u64) -> Option<Rect> {
        self.now.get(&pane).copied().or(self.over.as_ref().filter(|o| o.pane == pane).map(|o| o.rect))
    }

    /// A pane goes by another id now, which is not a reason to move anything.
    pub fn rename(&mut self, old: u64, new: u64) {
        if let Some(r) = self.now.remove(&old) {
            self.now.insert(new, r);
        }
        self.front.iter_mut().filter(|f| f.1 == old).for_each(|f| f.1 = new);
    }
}

impl Over {
    fn new(group: u64, held: bool) -> Self {
        Self { group, pane: 0, held, left: None, leaving: None, rect: Rect::NOTHING }
    }
}

/// Whether anything in a part of a window has something to show now.
pub(super) fn has_any(n: &Node, host: &impl Host) -> bool {
    n.groups().iter().any(|g| g.here().any(|p| host.ready(p)))
}

/// Where everything in a window goes that is in `rect`.
pub(super) fn fit(node: &Node, rect: Rect, ppp: f32, host: &impl Host) -> fit::Fit {
    let shown = |g: &Group| g.here().any(|p| host.ready(p));
    let least = |g: &Group| {
        let Some(p) = g.front(|p| host.ready(p)) else { return Vec2::ZERO };
        let alone = g.here().filter(|p| host.ready(p)).count() == 1;
        let head = if alone && p.hold == Hold::Follow && host.bare(p.view).is_some() { 0.0 } else { HEAD };
        host.least(p.view) * p.zoom.min(1.0) + vec2(0.0, head)
    };
    fit::fit(node, to_pixels(rect, ppp), &Rules { ppp, shown: &shown, least: &least })
}

/// The outline of the place something would take, in the accent.
pub(super) fn outline(p: &Painter, r: Rect, alpha: f32) {
    let w = 1.5;
    p.rect_filled(r, 0.0, fade(A0(), 0.07 * alpha));
    let bar = |b: Rect| {
        p.add(gradient(b, [0.0; 4], 1.0, |q| fade(accent((q.x - r.left()) / r.width().max(1.0)), alpha)));
    };
    bar(r.with_max_y(r.top() + w));
    bar(r.with_min_y(r.bottom() - w));
    bar(r.with_max_x(r.left() + w));
    bar(r.with_min_x(r.right() - w));
}

/// The size a group has along an axis, by the innermost split of that direction.
fn extent(n: &Node, group: u64, down: bool) -> Option<f32> {
    let Node::Split { down: d, parts } = n else { return None };
    let part = parts.iter().find(|p| p.node.groups().iter().any(|g| g.id == group))?;
    extent(&part.node, group, down).or((*d == down).then_some(part.size))
}

/// The edge a rectangle closes to: away from the bytes.
fn outward(r: Rect, bytes: Rect) -> Side {
    if r.top() >= bytes.bottom() {
        Side::Bottom
    } else if r.bottom() <= bytes.top() {
        Side::Top
    } else if r.right() <= bytes.left() {
        Side::Left
    } else {
        Side::Right
    }
}

/// `r` pushed towards a side, as much of it as `t` leaves.
fn closed(r: Rect, side: Side, t: f32) -> Rect {
    let (w, h) = (r.width() * t, r.height() * t);
    match side {
        Side::Left => r.with_max_x(r.left() + w),
        Side::Right => r.with_min_x(r.right() - w),
        Side::Top => r.with_max_y(r.top() + h),
        Side::Bottom => r.with_min_y(r.bottom() - h),
    }
}

/// Content that comes out of an edge moves with its inner end.
fn follow(r: Rect, clip: Rect, side: Side) -> Rect {
    match side {
        Side::Left => r.translate(vec2(clip.right() - r.right(), 0.0)),
        Side::Right => r.translate(vec2(clip.left() - r.left(), 0.0)),
        Side::Top => r.translate(vec2(0.0, clip.bottom() - r.bottom())),
        Side::Bottom => r.translate(vec2(0.0, clip.top() - r.top())),
    }
}

impl Panes {
    /// Draw everything: the main window's panes into `rect`, and every window of its own.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, host: &mut impl Host) {
        let ctx = ui.ctx().clone();
        if let Some(w) = self.call.take().filter(|_| !self.quiet) {
            ctx.send_viewport_cmd_to(super::viewport(w), ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(super::viewport(w), ViewportCommand::Focus);
        }
        self.let_go(host);
        self.spared = false;
        // Changes made while drawing show in the next frame, in all windows at once.
        self.moving = std::mem::take(&mut self.moved);
        self.notice(&ctx, 0);
        let free = host.begin(&ctx, 0, self.keys_in(0));
        self.before(&ctx, 0, free, host);
        self.area(ui, rect, 0, host);
        self.windows(&ctx, host);
        self.ghost(&ctx);
        if self.moved {
            ctx.request_repaint();
        }
    }

    /// Notice which window has the keyboard, before anything is done with its keys.
    pub fn notice(&mut self, ctx: &Context, window: u64) {
        if ctx.input(|i| i.focused) && self.recent.last() != Some(&window) {
            self.recent.retain(|w| *w != window);
            self.recent.push(window);
        }
    }

    /// What a window does before it draws: take the keys that are for the panes.
    pub(super) fn before(&mut self, ctx: &Context, window: u64, free: bool, host: &mut impl Host) {
        self.scale(ctx);
        self.name(ctx, window);
        if self.naming.as_ref().is_some_and(|n| n.0 == window) || self.lift_keys(ctx, window, host) {
            return;
        }
        // Escape is for what is held, and for nothing else at the same time.
        if let Some(pull) = self.pull.take_if(|_| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))) {
            self.pull_by(&pull, Vec2::ZERO, 1.0);
        }
        if !free || Popup::is_any_open(ctx) {
            return;
        }
        let over = self.seen.get(&window).and_then(|s| s.over.as_ref()).is_some_and(|o| o.leaving.is_none());
        let full = self.full.is_some_and(|p| self.layout().find(p).is_some_and(|f| f.0 == window));
        // A field in it comes first. What it has no use for is for the pane.
        let typing = self.seen.get(&window).is_some_and(|s| s.typing) || ctx.text_edit_focused();
        // The rows of the classes go on with the keys after a field of theirs, wherever they are.
        let rows = self.focus_in(window).is_some_and(|p| p.view == View::Classes);
        self.spared |= (over || full || rows) && typing && ctx.input(|i| i.key_pressed(Key::Escape));
        if (over || full) && !typing && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if over {
                self.slide(window, None, false);
            } else {
                self.full = None;
                self.moved = true;
            }
        }
        // Those with Shift first, since the others would match them too.
        for shift in [true, false] {
            for what in Do::ALL {
                let Some(keys) = what.keys().filter(|k| k.modifiers.shift == shift) else { continue };
                let plus = what == Do::ZoomIn && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Equals));
                if plus || ctx.input_mut(|i| i.consume_shortcut(&keys)) {
                    let Some(pane) = self.focus_in(window).cloned() else { continue };
                    self.run_on(&what, &pane, window, ctx, host);
                }
            }
        }
    }

    /// Instead of `show` while there is nothing to show in any pane.
    pub fn idle(&mut self, ctx: &Context) {
        self.scale(ctx);
        self.seen.clear();
        (self.lift, self.pull) = (None, None);
    }

    /// Ctrl+Shift+scroll, for the size of everything.
    fn scale(&mut self, ctx: &Context) {
        let (by, keys) = ctx.input(|i| (i.zoom_delta(), i.modifiers));
        let r = zoom::INTERFACE;
        // The wheel runs on for a moment after the keys are up, for whatever it was turned for.
        self.whole = if by == 1.0 || keys.ctrl { keys.ctrl && keys.shift } else { self.whole };
        if by != 1.0 && self.whole {
            self.interface = (self.interface * by).clamp(*r.start(), *r.end());
        }
        // In steps, as every size needs its own glyphs.
        let z = (self.interface.clamp(*r.start(), *r.end()) * 20.0).round() / 20.0;
        if ctx.zoom_factor() != z {
            ctx.set_zoom_factor(z);
        }
    }

    /// Draw the panes of a window into `rect`.
    pub(super) fn area(&mut self, ui: &mut Ui, rect: Rect, window: u64, host: &mut impl Host) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let ppp = ctx.pixels_per_point();
        let Some(node) = self.layout().node(window).cloned() else { return };
        let mut s = self.seen.remove(&window).unwrap_or_else(Seen::new);
        let fresh = s.now.is_empty();
        (s.rect, s.whole, s.ppp) = (rect, ctx.content_rect(), ppp);
        s.origin = ctx.input(|i| i.viewport().inner_rect).map_or(Pos2::ZERO, |r| (r.min.to_vec2() * ppp).to_pos2());

        // One pane can have it all, for as long as it is there.
        let full = self.full.and_then(|p| node.groups().into_iter().find(|g| g.front(|p| host.ready(p)).is_some_and(|f| f.id == p)).cloned());
        if full.is_none() && self.full.is_some_and(|p| self.layout().find(p).is_none_or(|f| f.0 == window)) {
            self.full = None;
        }
        let filled = full.is_some();
        let node = full.map_or(node, |g| Node::Group(Group { hides: false, ..g }));
        let groups: Vec<&Group> = node.groups();
        let ready: HashMap<u64, Vec<Pane>> = groups.iter().map(|g| (g.id, g.here().filter(|p| host.ready(p)).cloned().collect())).collect();
        let front: HashMap<u64, Pane> = groups.iter().filter_map(|g| Some((g.id, g.front(|p| host.ready(p))?.clone()))).collect();
        let f = fit(&node, rect, ppp, host);
        let fronts: Vec<(u64, u64)> = f.groups.iter().filter_map(|(id, _)| Some((*id, front.get(id)?.id))).collect();
        let at = |id: u64| f.rect(id).map(|r| to_points(r, ppp));
        let bytes = groups.iter().find(|g| g.has_bytes()).and_then(|g| at(g.id));

        // The keyboard does not stay with what went out of sight.
        let over = s.over.as_ref().filter(|o| o.leaving.is_none()).and_then(|o| front.get(&o.group)).map(|p| p.id);
        if self.focus.get(&window).is_some_and(|p| Some(*p) != over && !fronts.iter().any(|f| f.1 == *p)) {
            self.focus.remove(&window);
        }

        // Another size of the window or a seam on the move is no reason to glide.
        let changed = fronts != s.front || ((self.moving || self.moved) && f.groups != s.fit.groups);
        if !fresh && changed && !anim::reduced() {
            let under = bytes.is_none() || filled != s.full;
            let side = |p: &u64| Some(outward(*s.now.get(p)?, bytes.filter(|_| !under)?));
            let gone = s.front.iter().filter(|(g, p)| !fronts.iter().any(|(h, q)| h == g || q == p)).map(|(_, p)| (*p, side(p))).collect();
            s.glide = Some(Glide { from: s.now.clone(), gone, under, at: now });
        }
        if s.glide.as_ref().is_some_and(|g| now - g.at >= GLIDE) {
            s.glide = None;
        }
        let t = s.glide.as_ref().map_or(1.0, |g| easing::cubic_out(((now - g.at) / GLIDE) as f32));
        if t < 1.0 {
            ctx.request_repaint();
        }

        // Those that leave are drawn once more, below the rest.
        s.now.clear();
        s.tabs.clear();
        let mut whole: Vec<u64> = fronts.iter().map(|f| f.0).collect();
        let gone: Vec<(u64, Option<Side>, Rect)> = s.glide.iter().flat_map(|g| g.gone.iter().filter_map(|(id, side)| Some((*id, *side, *g.from.get(id)?)))).collect();
        for (id, side, from) in gone {
            let Some((p, g)) = self.layout().find(id).filter(|f| f.0 == window).and_then(|(_, g)| Some((g.panes.iter().find(|p| p.id == id)?.clone(), g.clone()))) else {
                continue;
            };
            if host.ready(&p) {
                // One of several tabs looks like that until the end. A closed one is on its own, and so is one
                // whose tabs are drawn elsewhere, as nothing may be there twice.
                let tabs: Vec<Pane> = if p.stay == Stay::Here && !whole.contains(&g.id) { g.here().filter(|p| host.ready(p)).cloned().collect() } else { vec![p.clone()] };
                whole.push(g.id);
                let clip = side.map_or(from, |s| closed(from, s, 1.0 - t));
                let rect = side.map_or(from, |s| follow(from, clip, s));
                self.group(ui, &mut s, window, Shown { group: &g, panes: &tabs, rect, clip, front: p }, host);
            }
        }
        // And the one in use above the others while they pass each other, or the one that filled the window.
        let used = match &s.glide {
            Some(g) if g.under => fronts.iter().map(|f| f.1).find(|p| g.from.contains_key(p)),
            _ => self.focus_in(window).map(|p| p.id),
        };
        let mut all: Vec<(&Group, &Pane)> = groups.iter().filter(|g| f.rect(g.id).is_some()).filter_map(|g| Some((*g, front.get(&g.id)?))).collect();
        all.sort_by_key(|(_, p)| t < 1.0 && Some(p.id) == used);
        let mut edges = vec![];
        for (g, p) in all {
            let Some(to) = at(g.id) else { continue };
            let (rect, mut clip) = match s.glide.as_ref().map(|gl| gl.from.get(&p.id).or(gl.from.get(&g.id))) {
                Some(Some(from)) => {
                    let clip = Rect::from_min_max(from.min.lerp(to.min, t), from.max.lerp(to.max, t));
                    (Rect::from_min_size(clip.min, to.size()), clip)
                }
                Some(None) if let Some(b) = bytes.filter(|_| !s.glide.as_ref().is_some_and(|g| g.under)) => {
                    let side = outward(to, b);
                    let clip = closed(to, side, t);
                    (follow(to, clip, side), clip)
                }
                _ => (to, to),
            };
            if s.glide.as_ref().is_some_and(|g| g.under) {
                // What it leaves free is to be seen at once.
                clip = clip.intersect(rect);
            }
            edges.push(clip);
            s.now.insert(p.id, clip);
            s.now.insert(g.id, clip);
            let shown = Shown { group: g, panes: &ready[&g.id], front: p.clone(), rect, clip };
            if t < 1.0 && Some(p.id) == used {
                // Titles are above everything in their layer, so to cover others it takes another one.
                let mut u = raised(&ctx, Id::unique(("pane-passing", window)), clip);
                self.group(&mut u, &mut s, window, shown, host);
                let r = clip.intersect(s.rect.shrink(0.5));
                self.top(&u).rect_stroke(r, 0.0, Stroke::new(1.0, LINE()), StrokeKind::Middle);
            } else {
                self.group(ui, &mut s, window, shown, host);
            }
        }
        for (side, r) in f.strips.clone() {
            let r = to_points(r, ppp);
            edges.push(r);
            self.strip(ui, &mut s, window, side, r, &f, &groups, &ready, host);
        }
        (s.fit, s.front, s.full) = (f, fronts, filled);
        self.seams(ui, &s, window, &edges, t == 1.0);
        self.slide_over(ui, &mut s, window, &node, &ready, host);
        s.typing = ctx.text_edit_focused();
        self.seen.insert(window, s);
        self.lifted(&ctx, window, host);

        if let Some((p, at)) = self.flash {
            if let Some(r) = self.seen[&window].at(p) {
                outline(&zoom::above(&ctx, Id::unique("pane-flash")).with_clip_rect(r), r, anim::decay(&ctx, at, 0.7));
            }
        }
    }

    /// Whether the pointer is over the panes here, and not over a menu or something that slid over them.
    fn pointer_in(&self, ui: &Ui, rect: Rect) -> bool {
        let Some(p) = ui.ctx().input(|i| i.pointer.hover_pos()) else { return false };
        rect.intersect(ui.clip_rect()).contains(p) && ui.ctx().layer_id_at(p).is_none_or(|l| l.order <= ui.layer_id().order)
    }

    fn group(&mut self, ui: &mut Ui, s: &mut Seen, window: u64, g: Shown, host: &mut impl Host) {
        let ctx = ui.ctx().clone();
        if !g.clip.is_positive() {
            return;
        }
        let mut u = Ui::new(ctx.clone(), Id::unique(("pane-group", g.front.id)), UiBuilder::new().layer_id(ui.layer_id()).max_rect(g.rect));
        u.set_clip_rect(g.clip.intersect(ui.clip_rect()));
        u.set_opacity(ui.opacity());
        if s.glide.is_some() {
            u.painter().rect_filled(g.clip, 0.0, BG());
        }
        let over = self.pointer_in(&u, g.clip);
        if over && self.lift.is_none() && ctx.input(|i| i.pointer.any_pressed()) {
            self.focus.insert(window, g.front.id);
            self.turn_to(g.front.id);
            self.recent.retain(|w| *w != window);
            self.recent.push(window);
        }
        // A view that shows its own top row needs no title while it is alone and follows.
        let bar = s.bar.filter(|b| b.0 == g.front.id).map(|b| b.1);
        let bare = host.bare(g.front.view).filter(|_| g.panes.len() == 1 && g.front.hold == Hold::Follow && bar.is_none());
        let body = if bare.is_some() || bar.is_some() { g.rect } else { g.rect.with_min_y(g.rect.top() + HEAD) };
        let mut pane = g.front.clone();
        self.pane(&mut u, body, &mut pane, over, host);
        // That row is as high as the zoom makes it. What is below it belongs to the view.
        let zoom = zoom::snap(self.zooms[&pane.id].shown as f32);
        let head = bar.unwrap_or(g.rect.with_max_y(g.rect.top() + bare.map_or(HEAD, |h| (h * zoom).min(HEAD))));
        let act = self.head(&mut u, s, window, &g, &mut pane, head, bare.is_some(), over, host);
        // The view may have changed what it holds on to.
        if pane != g.front
            && let Some(p) = self.layout_mut().pane_mut(pane.id)
        {
            (p.zoom, p.hold) = (if pane.zoom == g.front.zoom { p.zoom } else { pane.zoom }, pane.hold.clone());
        }
        match act {
            Some(Act::Do(d)) => self.run_on(&d, &g.front, window, &ctx, host),
            Some(Act::Close(id)) => {
                if let Some(p) = g.panes.iter().find(|p| p.id == id) {
                    self.run_on(&Do::Close, p, window, &ctx, host);
                }
            }
            Some(Act::Raise(id)) => {
                self.layout_mut().raise(id);
                self.give(id);
                self.turn_to(id);
                if let Some(p) = g.panes.iter().find(|p| p.id == id) {
                    salted(p, || host.enter(&ctx, p));
                }
                ctx.request_repaint();
            }
            Some(Act::Join(to)) => {
                self.place(
                    &self.what(&g.front, self.layout().node(0).is_some_and(|n| n.groups().iter().any(|g| g.id == to)), host),
                    &Target::Tab { group: to, at: usize::MAX },
                    host,
                );
            }
            Some(Act::Choose(Choice::Do(d))) => self.run_on(&d, &g.front, window, &ctx, host),
            Some(Act::Choose(Choice::Saved(name))) => self.apply_saved(&name),
            Some(Act::Choose(Choice::Unsave(name))) => self.remove_saved(&name),
            // The menu of a pane has none.
            Some(Act::Choose(Choice::Switch(_))) => {}
            Some(Act::Lift(what)) => {
                let title = host.title(&g.front);
                self.lift = Some(drag::Lift::new(window, what, title));
            }
            None => {}
        }
    }

    /// The view itself, at its zoom.
    fn pane(&mut self, ui: &mut Ui, rect: Rect, pane: &mut Pane, over: bool, host: &mut impl Host) {
        let ctx = ui.ctx().clone();
        let start = Zooming { wheel: pane.zoom, shown: pane.zoom as f64, last: pane.zoom, seen: f64::NEG_INFINITY, about: Vec2::ZERO };
        let mut z = self.zooms.get(&pane.id).copied().unwrap_or(start);
        let over = over && self.lift.is_none() && self.pull.is_none();
        let (by, pointer, now) = ctx.input(|i| (i.zoom_delta(), i.pointer.hover_pos(), i.time));
        if z.last != pane.zoom {
            // By key or from elsewhere: the top stays.
            (z.wheel, z.last, z.about, z.seen) = (pane.zoom, pane.zoom, Vec2::ZERO, now);
        }
        if let Some(p) = pointer.filter(|p| by != 1.0 && !self.whole && over && rect.contains(*p)) {
            z.wheel = (z.wheel * by).clamp(*zoom::RANGE.start(), *zoom::RANGE.end());
            pane.zoom = zoom::snap(z.wheel);
            (z.last, z.about, z.seen) = (pane.zoom, p - rect.min, now);
        }
        let before = zoom::snap(z.shown as f32);
        if anim::approach(&mut z.shown, pane.zoom as f64, 26.0, anim::dt(&ctx), 0.004) {
            ctx.request_repaint();
        }
        let zoom = zoom::snap(z.shown as f32);
        // What was under the pointer stays there: the view scrolls by the difference.
        let mut shift = z.about / zoom - z.about / before;
        self.zooms.insert(pane.id, z);

        // Narrower than it can be, the view keeps its width and moves sideways.
        let room = rect.width() / zoom;
        let wide = (host.narrow(pane.view) - room).max(0.0);
        let pan = self.pans.entry(pane.id).or_default();
        if over && wide > 0.0 {
            let side = ctx.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.x));
            *pan -= side / zoom + shift.x;
            shift.x = 0.0;
        }
        *pan = pan.clamp(0.0, wide);
        let pan = *pan;
        let fade_in = anim::toggle(&ctx, Id::unique(("pane-in", pane.id)), true, 0.16);
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_opacity(ui.opacity() * (0.35 + 0.65 * fade_in));
            zoom::show(ui, Id::unique(("pane", pane.id)), rect, zoom, shift, |ui, r| {
                let r = Rect::from_min_size(r.min - vec2(pan, 0.0), r.size() + vec2(wide, 0.0));
                salted(&pane.clone(), || host.draw(ui, r, pane));
            });
        });
        if wide > 0.0 {
            let t = anim::toggle(&ctx, Id::unique(("pane-pan", pane.id)), over, 0.15);
            let (k, w) = (rect.width() / (room + wide), rect.width());
            let bar = Rect::from_min_size(pos2(rect.left() + pan * k, rect.bottom() - 4.0), vec2(w * room / (room + wide), 2.5));
            let p = self.top(ui);
            // What goes on beyond an edge fades towards it, so that no half of a number looks like a whole one.
            for (hidden, edge, inner) in [(pan, rect.left(), rect.left() + FADE), (wide - pan, rect.right(), rect.right() - FADE)] {
                let r = Rect::from_x_y_ranges(edge.min(inner)..=edge.max(inner), rect.y_range());
                p.add(gradient(r, [0.0; 4], 0.0, |q| fade(BG(), (q.x - inner) / (edge - inner) * (hidden * zoom / 8.0).min(1.0))));
            }
            p.rect_filled(bar, 1.0, fade(FAINT(), 0.45 + 0.35 * t));
        }
    }

    /// A painter over this layer's zoomed panes.
    fn top(&self, ui: &Ui) -> Painter {
        let layer = LayerId::new(ui.layer_id().order, ui.layer_id().id.with("pane-top"));
        ui.ctx().set_sublayer(ui.layer_id(), layer);
        ui.ctx().move_to_top(layer);
        Painter::new(ui.ctx().clone(), layer, ui.clip_rect())
    }

    /// Title, tabs and buttons. Everything here is at a place of its own, whether it shows or not.
    #[expect(clippy::too_many_arguments)]
    fn head(&mut self, ui: &mut Ui, s: &mut Seen, window: u64, g: &Shown, pane: &mut Pane, head: Rect, bare: bool, over: bool, host: &mut impl Host) -> Option<Act> {
        let ctx = ui.ctx().clone();
        // The rest of a view with its own top row may be zoomed, which puts it in a layer above this one.
        let layer = self.top(ui).layer_id();
        let mut top = Ui::new(ctx.clone(), Id::unique(("pane-head", pane.id)), UiBuilder::new().layer_id(layer).max_rect(head));
        let barred = s.bar.is_some_and(|b| b.0 == pane.id);
        top.set_clip_rect(if barred { head } else { ui.clip_rect() });
        top.set_opacity(ui.opacity());
        let ui = &mut top;
        let mut act = None;
        let titles: Vec<Title> = g.panes.iter().map(|p| salted(p, || host.title(p))).collect();
        let front = g.panes.iter().position(|p| p.id == pane.id).unwrap_or(0);
        let title = &titles[front];

        // The bar beside the name moves the window. A long name leaves half of it for that.
        let whole = galley(ui, &title.text, medium(13.0), TEXT(), f32::INFINITY).size().x;
        let held = if barred {
            head.with_max_x(head.left() + (whole + 26.0).min(head.width() / 2.0))
        } else if bare {
            head.with_min_x(head.left() + host.own(pane.view) * zoom::snap(self.zooms[&pane.id].shown as f32))
        } else {
            head
        };
        let r = ui.interact(held, Id::unique(("pane-title", pane.id)), Sense::click_and_drag());
        r.widget_info(|| WidgetInfo::labeled(Role::TitleBar, true, &title.text));
        if r.drag_started_by(egui::PointerButton::Primary) {
            act = Some(Act::Lift(if g.panes.len() > 1 { What::Group(g.group.id) } else { What::Pane(pane.id) }));
        }
        if r.double_clicked() && !barred {
            act = Some(Act::Do(Do::Fill));
        }
        // The view's own controls are where they always were, and the buttons left of them.
        let small = head.width() < 150.0;
        let mut menu = Popup::context_menu(&r);
        if bare && small && over && ctx.input(|i| i.pointer.secondary_clicked()) {
            // Without a title or buttons there is no telling where the menu would be, so it is everywhere.
            menu = menu.open_memory(Some(SetOpenCommand::Bool(true)));
        }
        menu.show(|ui| self.menu(ui, window, g, g.front.id, &mut act, host));
        let mut right = head.right() - 8.0;
        if !bare {
            let mut u = Ui::new(ctx.clone(), Id::unique(("pane-tools", pane.id)), UiBuilder::new().layer_id(ui.layer_id()).max_rect(head));
            u.set_clip_rect(ui.clip_rect());
            u.set_opacity(ui.opacity());
            // Tabs need the room more than what a view offers beside its most important buttons.
            let tabs = (g.panes.len().saturating_sub(1) as f32 * 90.0).min(head.width() * 0.5);
            right = salted(&pane.clone(), || host.tools(&mut u, head.with_max_x(right).with_min_x(head.left() + tabs), pane)).min(right) - 2.0;
        }
        let pinned = pane.hold != Hold::Follow;
        let (pins, closes) = (pinned || host.hold(pane.view) != Hold::Follow, pane.id != View::Bytes.id() && !barred);
        // Among many tabs the names need the room. Their menu has the rest.
        let packed = g.panes.len() > 2 && !barred;
        let (pins, dots) = (pins && !packed, !packed);
        let buttons = if small { 0.0 } else { BUTTON * (dots as u8 as f32 + pins as u8 as f32 + closes as u8 as f32) };
        let left = right - buttons;
        let button = |glyph: &str| Id::unique(("pane-button", glyph, pane.id));
        // They stay while their menu is open, which the pointer is in then.
        let open = [Some(r.clone()), ctx.read_response(button(ph::DOTS_THREE))].into_iter().flatten().any(|r| Popup::is_id_open(&ctx, Popup::default_response_id(&r)));
        let t = anim::toggle(&ctx, Id::unique(("pane-buttons", pane.id)), barred || (over || open) && self.lift.is_none(), 0.12);
        // The size of the pane shows for a moment.
        let z = self.zooms[&pane.id];
        let wait = z.seen + 0.9 - ctx.input(|i| i.time);
        let a = if wait > 0.0 { 1.0 } else { anim::decay(&ctx, z.seen + 0.9, 0.35) };
        if wait > 0.0 {
            ctx.request_repaint_after_secs(wait as f32);
        }
        if g.panes.len() > 1 {
            self.tabs(ui, s, window, g, &titles, front, head.with_max_x(left - 6.0), &mut act, host);
        } else if !bare {
            let y = head.center().y;
            // Only what shows all the time takes room from it. The buttons cover its end when they come.
            // The pin of a pinned pane is one of them.
            let free = if barred { left } else if pinned && !small { right - BUTTON } else { right };
            let room = free - head.left() - 24.0;
            let c = if barred && !ctx.input(|i| i.focused) { DIM() } else { TEXT() };
            let end = if whole > room && !title.short.is_empty() {
                r.clone().on_hover_text(&title.text);
                short_at(ui, pos2(head.left() + 16.0, y), title, medium(13.0), c, room, MARK)
            } else {
                text_at(ui, pos2(head.left() + 16.0, y), &title.text, medium(13.0), c, room)
            };
            s.tabs.insert(g.group.id, vec![head.left() + 6.0, end + 10.0]);
            // What the buttons or the size would cut off makes way for them.
            let detail = if title.count > 0 { commas(title.count as u64) } else { title.detail.clone() };
            let room = free - end - 18.0;
            let detail = galley(ui, if room > 24.0 { &detail } else { "" }, crate::ui::theme::ui(11.5), Color32::PLACEHOLDER, room.max(0.0));
            let to = end + 10.0 + detail.size().x;
            let hidden = if to > left - 6.0 { t } else { 0.0_f32 }.max(if to > left - 56.0 { a } else { 0.0 });
            ui.painter().galley(pos2(end + 10.0, y - detail.size().y / 2.0), detail, fade(FAINT(), 1.0 - hidden));
        }
        if r.hovered() && self.lift.is_none() && let Some(p) = ctx.input(|i| i.pointer.hover_pos()).filter(|p| p.x < left) {
            ctx.set_cursor_icon(if super::is_clickable(&ctx, p) { CursorIcon::PointingHand } else { CursorIcon::Grab });
        }

        // No higher than the row, which may be a low one.
        let high = (BUTTON - 2.0).min(head.height());
        if !small {
            if t > 0.0 {
                let r = Rect::from_x_y_ranges(left - 4.0..=right, head.center().y - high / 2.0..=head.center().y + high / 2.0);
                ui.painter().rect_filled(r, 0.0, fade(BG(), t));
                let r = r.with_max_x(r.left()).with_min_x(r.left() - 24.0);
                ui.painter().add(gradient(r, [0.0; 4], 0.0, |q| fade(BG(), t * (q.x - r.left()) / r.width())));
            }
            let mut x = right;
            let mut one = |ui: &Ui, glyph: &str, name: &str, on: bool| {
                x -= BUTTON;
                // A lit pin is alone at the end, and makes way when the others come.
                let x = if on { egui::lerp(right - BUTTON..=x, t) } else { x };
                let r = Rect::from_center_size(pos2(x + BUTTON / 2.0, head.center().y), vec2(BUTTON - 2.0, high));
                let (resp, h) = hit(ui, r, button(glyph), &format!("{name} {}", title.text));
                let a = if on { 1.0 } else { t };
                ui.painter().rect_filled(r, 6.0, fade(HOVER(), h * a));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon(13.0), fade(if on { LINK() } else { mix(FAINT(), TEXT(), h) }, a));
                resp
            };
            if closes && one(ui, ph::X, "Close", false).on_hover_text("Close").clicked() {
                act = Some(Act::Do(Do::Close));
            }
            if dots {
                let dots = one(ui, ph::DOTS_THREE, "Menu of", false);
                Popup::menu(&dots).show(|ui| self.menu(ui, window, g, g.front.id, &mut act, host));
            }
            let tip = if pinned { "Follow the active file again" } else { "Pin to what it shows" };
            if pins && one(ui, ph::PUSH_PIN, if pinned { "Unpin" } else { "Pin" }, pinned).on_hover_text(tip).clicked() {
                act = Some(Act::Do(Do::Pin));
            }
        }

        if a > 0.0 {
            let text = ui.painter().layout_no_wrap(format!("{:.0} %", pane.zoom * 100.0), medium(11.5), LINK());
            // A narrow pane has it below its top, as there is no room beside anything.
            let r = if small {
                Align2::CENTER_TOP.anchor_size(head.center_bottom() + vec2(0.0, 8.0), text.size())
            } else {
                Align2::RIGHT_CENTER.anchor_size(pos2(left - 10.0, head.center().y), text.size())
            };
            ui.painter().rect_filled(r.expand2(vec2(6.0, if small { 3.0 } else { (high - r.height()).max(0.0) / 2.0 })), 5.0, fade(BG(), a));
            ui.painter().add(egui::epaint::TextShape::new(r.min, text, LINK()).with_opacity_factor(a * ui.opacity()));
        }
        act
    }

    #[expect(clippy::too_many_arguments)]
    fn tabs(&self, ui: &mut Ui, s: &mut Seen, window: u64, g: &Shown, titles: &[Title], front: usize, rect: Rect, act: &mut Option<Act>, host: &impl Host) {
        let ctx = ui.ctx().clone();
        let gap = 20.0;
        let font = medium(12.5);
        let words = |t: &Title| galley(ui, &t.text, font.clone(), TEXT(), 200.0).size().x;
        let small = crate::ui::theme::ui(11.0);
        // How many there are goes after the name.
        let counts: Vec<_> = titles.iter().map(|t| (t.count > 0).then(|| ui.painter().layout_no_wrap(commas(t.count as u64), small.clone(), FAINT()))).collect();
        let widths: Vec<f32> = titles.iter().zip(&counts).map(|(t, c)| words(t) + c.as_ref().map_or(0.0, |c| c.size().x + 4.0)).collect();
        // Without room for all names those behind get by with less, and then the one in front as well.
        let room = rect.width() - 16.0 + gap / 2.0;
        let short = |t: &Title, or: Name| if t.short.is_empty() { or } else { Name::Short };
        // A name that would lose its end, where the offset is, does better with less before it.
        let full = |t: &Title| if galley(ui, &t.text, font.clone(), TEXT(), f32::INFINITY).size().x > 200.0 { short(t, Name::Full) } else { Name::Full };
        let cap = std::cell::Cell::new(150.0_f32);
        let wide = |i: usize, n: Name| match n {
            Name::Full => widths[i] + gap,
            // The icon is the same for most of them, so it goes first.
            Name::Short => (if cap.get() < 150.0 { 0.0 } else { MARK }) + galley(ui, &titles[i].short, font.clone(), TEXT(), f32::INFINITY).size().x.min(if i == front { cap.get().max(110.0) } else { cap.get() }) + gap,
            Name::Icon => 16.0,
        };
        let names = |first: bool, others: Option<bool>| -> Vec<Name> {
            let name = |(i, t): (usize, &Title)| match others {
                _ if i == front => if first { full(t) } else { short(t, Name::Full) },
                Some(true) => full(t),
                Some(false) => short(t, Name::Icon),
                None => Name::Icon,
            };
            titles.iter().enumerate().map(name).collect()
        };
        let fits = |n: &Vec<Name>| n.iter().enumerate().map(|(i, n)| wide(i, *n)).sum::<f32>() <= room;
        let names_of_last = names(false, None);
        let names_at = [(true, Some(true)), (true, Some(false)), (false, Some(false))].into_iter().map(|(a, b)| names(a, b)).find(fits);
        // Where there are many, all names lose something of their end before one is lost as a whole.
        let names = names_at.or_else(|| [110.0, 84.0, 60.0, 44.0].into_iter().find_map(|c| {
            cap.set(c);
            Some(names(false, Some(false))).filter(fits)
        }));
        let names = names.unwrap_or_else(|| {
            cap.set(150.0);
            names_of_last
        });
        let icons = names.iter().filter(|n| **n == Name::Icon).count().max(1) as f32;
        let taken: f32 = names.iter().enumerate().filter(|n| *n.1 != Name::Icon).map(|(i, n)| wide(i, *n)).sum();
        let cell = ((room - taken) / icons).clamp(16.0, 30.0);
        let mut x = rect.left() + 16.0 - gap / 2.0;
        let mut starts = vec![x];
        let mut under = (x, 0.0);
        for (i, (p, t)) in g.panes.iter().zip(titles).enumerate() {
            let (on, name) = (i == front, names[i]);
            let w = if name == Name::Icon { cell } else { wide(i, name).min(room) };
            let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
            let resp = ui.interact(r, Id::unique(("pane-tab", p.id)), Sense::click_and_drag());
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, &t.text));
            let c = if on { TEXT() } else { mix(FAINT(), TEXT(), anim::hover(&ctx, resp.id, resp.hovered()) * 0.8) };
            if name == Name::Full {
                let count = counts[i].clone();
                let end = text_at(ui, pos2(r.left() + gap / 2.0, r.center().y), &t.text, font.clone(), c, w - gap + 1.0 - count.as_ref().map_or(0.0, |c| c.size().x + 4.0));
                if let Some(n) = count {
                    ui.painter().galley(pos2(end + 4.0, r.center().y - n.size().y / 2.0), n, FAINT());
                }
            } else if name == Name::Short {
                short_at(ui, pos2(r.left() + gap / 2.0, r.center().y), t, font.clone(), c, w - gap + 1.0, if cap.get() < 150.0 { 0.0 } else { MARK });
            } else {
                ui.painter().text(r.center(), Align2::CENTER_CENTER, t.icon, icon(14.0), c);
            }
            if on {
                under = (r.left() + gap / 2.0, w - gap);
            }
            if resp.drag_started_by(egui::PointerButton::Primary) {
                *act = Some(Act::Lift(What::Pane(p.id)));
            } else if resp.double_clicked() {
                *act = Some(Act::Do(Do::Fill));
            } else if resp.middle_clicked() {
                *act = Some(Act::Close(p.id));
            } else if resp.clicked() || resp.secondary_clicked() {
                *act = Some(Act::Raise(p.id));
            }
            Popup::context_menu(&resp).show(|ui| self.menu(ui, window, g, p.id, act, host));
            if name != Name::Full {
                resp.on_hover_text(&t.text);
            }
            x += w;
            starts.push(x);
        }
        s.tabs.insert(g.group.id, starts);
        let id = Id::unique(("pane-tab-line", g.group.id));
        let at = anim::glide(&ctx, id, under.0 - rect.left(), 26.0);
        let w = anim::glide(&ctx, id.with("w"), under.1, 26.0);
        world().here(ui.painter(), Here::PaneTab, Rect::from_min_size(pos2(rect.left() + at, rect.top()), vec2(w, rect.height())), 1.0);
    }

    /// Everything that can be done with a pane.
    fn menu(&self, ui: &mut Ui, window: u64, g: &Shown, pane: u64, act: &mut Option<Act>, host: &impl Host) {
        let Some(p) = g.panes.iter().find(|p| p.id == pane) else { return };
        rows(ui, 264.0, |ui| self.menu_rows(ui, window, g, p, act, host));
    }

    fn menu_rows(&self, ui: &mut Ui, window: u64, g: &Shown, p: &Pane, act: &mut Option<Act>, host: &impl Host) {
        let item = |ui: &mut Ui, icon: &str, d: Do, label: &str, act: &mut Option<Act>| {
            let keys = d.keys().map_or(String::new(), |k| commands::keys(&k));
            // The menu is that of a pane, so its rows need not say so.
            if menu_item(ui, icon, &label.replacen("pane ", "", 1), &keys) {
                *act = Some(Act::Do(d));
            }
        };
        let (follows, bytes) = (p.hold == Hold::Follow, p.id == View::Bytes.id());
        if !follows || host.hold(p.view) != Hold::Follow {
            item(ui, if follows { ph::PUSH_PIN } else { ph::PUSH_PIN_SLASH }, Do::Pin, if follows { "Pin to what it shows" } else { "Follow the active file again" }, act);
        }
        if follows && matches!(p.view, View::Bytes | View::Types) {
            item(ui, Do::Leads.icon(), Do::Leads, Do::Leads.label(), act);
        }
        item(ui, ph::CORNERS_OUT, Do::Fill, if self.full == Some(p.id) { "Back to its place" } else { "Fill the window" }, act);
        if !g.group.has_bytes() {
            item(ui, ph::SIDEBAR_SIMPLE, Do::Hide, if g.group.hides { "Keep open" } else { Do::Hide.label() }, act);
        }
        separator(ui);
        for d in Side::ALL.map(Do::Move).into_iter().chain([Do::Lift]) {
            item(ui, d.icon(), d.clone(), d.label(), act);
        }
        let others: Vec<(u64, String)> = self
            .layout()
            .groups()
            .filter(|(w, h)| h.id != g.group.id && self.seen.get(w).is_none_or(|s| s.fit.rect(h.id).is_some()))
            .filter_map(|(_, h)| Some((h.id, host.title(h.front(|p| host.ready(p))?).text)))
            .collect();
        if !others.is_empty() {
            submenu(ui, ph::TABS, "Join with…", |ui| {
                rows(ui, 230.0, |ui| {
                    for (id, name) in others {
                        if menu_item(ui, "", &name, "") {
                            *act = Some(Act::Join(id));
                        }
                    }
                })
            });
        }
        item(ui, ph::APP_WINDOW, Do::Out, Do::Out.label(), act);
        if window != 0 {
            item(ui, ph::ARROW_U_DOWN_LEFT, Do::Back, Do::Back.label(), act);
        }
        separator(ui);
        submenu(ui, ph::LAYOUT, "Layout", |ui| {
            *act = self.choose(ui, &[]).map(Act::Choose).or(act.take());
        });
        if !bytes {
            item(ui, ph::X, Do::Close, Do::Close.label(), act);
        }
    }

    /// The layouts there are, below switches with their keys that are on or not. The first line says which of
    /// the two arrangements all this is about.
    pub fn choose(&self, ui: &mut Ui, switches: &[(&str, &str, bool)]) -> Option<Choice> {
        let mut out = None;
        rows(ui, 250.0, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            text_at(ui, pos2(r.left() + 10.0, r.center().y), self.which(), crate::ui::theme::ui(11.5), FAINT(), r.width() - 20.0);
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, self.which()));
            for (i, (name, keys, on)) in switches.iter().enumerate() {
                if menu_item(ui, if *on { ph::CHECK } else { "" }, name, keys) {
                    out = Some(Choice::Switch(i));
                }
            }
            if !switches.is_empty() {
                separator(ui);
            }
            for p in Preset::ALL {
                if menu_item(ui, ph::LAYOUT, ["Default", "Code in the middle", "Debugging", "Source"][p as usize], "") {
                    out = Some(Choice::Do(Do::Apply(p)));
                }
            }
            for name in self.saved() {
                if menu_item(ui, ph::BOOKMARK_SIMPLE, name, "") {
                    out = Some(Choice::Saved(name.into()));
                }
            }
            separator(ui);
            for (d, label) in [(Do::Both, "Use this one in both"), (Do::SaveAs, Do::SaveAs.label())] {
                if menu_item(ui, d.icon(), label, "") {
                    out = Some(Choice::Do(d));
                }
            }
            if self.saved().next().is_some() {
                submenu(ui, ph::TRASH, "Remove a saved layout", |ui| {
                    rows(ui, 230.0, |ui| {
                        for name in self.saved() {
                            if menu_item(ui, "", name, "") {
                                out = Some(Choice::Unsave(name.into()));
                            }
                        }
                    })
                });
            }
            if menu_item(ui, Do::Undo.icon(), Do::Undo.label(), "") {
                out = Some(Choice::Do(Do::Undo));
            }
        });
        out
    }

    // ---- Seams ----

    fn seams(&mut self, ui: &Ui, s: &Seen, window: u64, edges: &[Rect], still: bool) {
        let ctx = ui.ctx().clone();
        let p = self.top(ui);
        // The hairlines move with the panes.
        for r in edges {
            if r.left() > s.rect.left() + 0.5 {
                p.vline(r.left(), r.y_range(), Stroke::new(1.0, LINE()));
            }
            if r.top() > s.rect.top() + 0.5 {
                p.hline(r.x_range(), r.top(), Stroke::new(1.0, LINE()));
            }
        }
        let seams: Vec<(usize, usize, Rect)> = s.fit.seams().into_iter().map(|(a, b, r)| (a, b, to_points(r, s.ppp))).collect();
        let grip = |r: Rect| if r.width() < r.height() { r.expand2(vec2(GRIP, 0.0)) } else { r.expand2(vec2(0.0, GRIP)) };
        let mut top = Ui::new(ctx.clone(), Id::unique(("pane-seams", window)), UiBuilder::new().layer_id(p.layer_id()).max_rect(s.rect));
        top.set_clip_rect(ui.clip_rect());
        // Where seams meet, all of them are taken.
        let pointer = ctx.input(|i| i.pointer.hover_pos()).filter(|_| self.pointer_in(ui, s.rect) && self.lift.is_none());
        let near = |r: Rect| pointer.is_some_and(|p| r.expand(GRIP).contains(p));
        for (split, i, r) in &seams {
            let shares = &s.fit.splits[*split];
            let id = Id::unique(("pane-seam", window, &shares.path, i));
            let resp = top.interact(grip(*r), id, Sense::click_and_drag());
            let pulled = self.pull.as_ref().is_some_and(|p| p.window == window && p.seams.iter().any(|q| q.0.path == shares.path && q.1 == *i));
            let on = pulled || (self.pull.is_none() && near(*r) && seams.iter().any(|(_, _, o)| pointer.is_some_and(|p| grip(*o).contains(p))));
            let t = anim::hover(&ctx, id, on);
            if t > 0.0 {
                let bar = if shares.down { r.expand2(vec2(0.0, 1.0)) } else { r.expand2(vec2(1.0, 0.0)) };
                world().seam(&p, bar, t);
            }
            if on {
                let cross = seams.iter().any(|(o, _, r)| s.fit.splits[*o].down != shares.down && (near(*r)));
                ctx.set_cursor_icon(if cross {
                    CursorIcon::AllScroll
                } else if shares.down {
                    CursorIcon::ResizeVertical
                } else {
                    CursorIcon::ResizeHorizontal
                });
            }
            if resp.double_clicked() {
                let (shares, ppp) = (shares.clone(), s.ppp);
                self.pull = None;
                self.edit(|l| {
                    if let Some(n) = l.node_mut(window) {
                        fit::even(n, &shares, ppp);
                    }
                    true
                });
                return;
            }
            if still
                && self.pull.is_none()
                && resp.is_pointer_button_down_on()
                && ctx.input(|i| i.pointer.primary_pressed())
                && let Some(from) = pointer
            {
                let taken = seams.iter().filter(|(_, _, r)| near(*r)).map(|(s2, i, _)| (s.fit.splits[*s2].clone(), *i)).collect();
                self.pull = Some(Pull { window, seams: taken, from, before: self.layout().clone() });
            }
        }
        let Some(pull) = self.pull.take_if(|p| p.window == window) else { return };
        let by = ctx.input(|i| i.pointer.latest_pos()).map_or(Vec2::ZERO, |p| ((p - pull.from) * s.ppp).round());
        if self.pull_by(&pull, by, s.ppp) {
            ctx.request_repaint();
        }
        self.pull = Some(pull);
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.release();
        }
    }

    /// Put the seams that are held `by` pixels from where they were first, so that going back really is
    /// going back. Nothing but the sizes beside them changes. Says whether they did.
    fn pull_by(&mut self, pull: &Pull, by: Vec2, ppp: f32) -> bool {
        let (Some(first), Some(n)) = (pull.before.node(pull.window), self.layout_mut().node_mut(pull.window)) else { return false };
        let was = n.clone();
        pull.seams.iter().for_each(|(shares, _)| n.sizes_of(first, &shares.path));
        for (shares, i) in &pull.seams {
            fit::drag(n, shares, *i, if shares.down { by.y } else { by.x }, ppp);
        }
        *n != was
    }

    /// Leave the seams that are held where they are. That can be undone.
    pub(super) fn release(&mut self) {
        if let Some(pull) = self.pull.take()
            && pull.before != *self.layout()
        {
            self.remember(pull.before);
        }
    }

    // ---- Folded groups ----

    #[expect(clippy::too_many_arguments)]
    fn strip(&mut self, ui: &Ui, s: &mut Seen, window: u64, side: Side, rect: Rect, f: &fit::Fit, groups: &[&Group], ready: &HashMap<u64, Vec<Pane>>, host: &impl Host) {
        let ctx = ui.ctx().clone();
        let mut at = rect.min.to_vec2();
        let step = if side.down() { vec2(STRIP, 0.0) } else { vec2(0.0, STRIP) };
        // In the order they have on screen, not the one they went in.
        for g in groups.iter().filter(|g| f.folded.contains(&(side, g.id))) {
            for p in &ready[&g.id] {
                let r = Rect::from_min_size(at.to_pos2(), vec2(STRIP, STRIP));
                at += step;
                let title = host.title(p);
                let (resp, h) = hit(ui, r, Id::unique(("pane-fold", p.id)), &format!("Show {}", title.text));
                let open = s.over.as_ref().is_some_and(|o| o.group == g.id && o.leaving.is_none()) && g.front(|p| host.ready(p)).is_some_and(|q| q.id == p.id);
                let on = anim::toggle(&ctx, resp.id.with("on"), open, 0.15);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, title.icon, icon(16.0), mix(mix(FAINT(), DIM(), h), TEXT(), on));
                if on > 0.0 {
                    let bar = if side.down() { r.with_max_y(r.top() + 2.0).shrink2(vec2(9.0, 0.0)) } else { r.with_max_x(r.left() + 2.0).shrink2(vec2(0.0, 9.0)) };
                    accent_rect(ui.painter(), bar, 1.0, on);
                }
                // Resting on it is enough. The time also keeps it from opening while the pointer passes.
                let since = resp.id.with("since");
                let now = ctx.input(|i| i.time);
                let rest = resp.hovered() && self.lift.is_none() && self.pull.is_none();
                let from = ctx.data_mut(|d| {
                    let v = if rest { d.get_temp::<f64>(since).unwrap_or(now) } else { f64::INFINITY };
                    if rest {
                        d.insert_temp(since, v);
                    } else {
                        d.remove::<f64>(since);
                    }
                    v
                });
                if rest && !open && now - from < 0.25 {
                    ctx.request_repaint_after_secs((0.25 - (now - from)) as f32);
                }
                if resp.clicked() && open && s.over.as_ref().is_some_and(|o| o.held) {
                    s.over.as_mut().unwrap().leaving = Some(now);
                } else if resp.clicked() || (!open && now - from >= 0.25) {
                    self.layout_mut().raise(p.id);
                    s.over = Some(Over::new(g.id, resp.clicked()));
                    if resp.clicked() {
                        self.focus.insert(window, p.id);
                    }
                    ctx.request_repaint();
                }
            }
        }
    }

    /// Bring a folded group out, or let the one that is out go.
    pub(super) fn slide(&mut self, window: u64, group: Option<u64>, held: bool) {
        let Some(s) = self.seen.get_mut(&window) else { return };
        match group {
            Some(group) => s.over = Some(Over::new(group, held)),
            None => {
                if let Some(o) = &mut s.over {
                    o.leaving = Some(f64::NAN);
                }
            }
        }
        if let Some(p) = group.and_then(|g| self.layout().group(g)).and_then(|g| g.front(|_| true)).map(|p| p.id) {
            self.focus.insert(window, p);
        }
        self.moved = true;
    }

    fn slide_over(&mut self, ui: &Ui, s: &mut Seen, window: u64, node: &Node, ready: &HashMap<u64, Vec<Pane>>, host: &mut impl Host) {
        let ctx = ui.ctx().clone();
        let Some(mut o) = s.over.take() else { return };
        let now = ctx.input(|i| i.time);
        let Some(side) = s.fit.folded.iter().find(|f| f.1 == o.group).map(|f| f.0) else { return };
        let Some(g) = node.groups().into_iter().find(|g| g.id == o.group) else { return };
        let Some(front) = g.front(|p| host.ready(p)).cloned() else { return };
        let strip = s.fit.strips.iter().find(|t| t.0 == side).map_or(Rect::NOTHING, |t| to_points(t.1, s.ppp));
        let rest = s.fit.strips.iter().fold(s.rect, |r, (side, t)| {
            let t = to_points(*t, s.ppp);
            match side {
                Side::Left => r.with_min_x(t.right()),
                Side::Right => r.with_max_x(t.left()),
                Side::Top => r.with_min_y(t.bottom()),
                Side::Bottom => r.with_max_y(t.top()),
            }
        });
        let least = host.least(front.view) + vec2(0.0, HEAD);
        let (room, least) = if side.down() { (rest.height(), least.y) } else { (rest.width(), least.x) };
        let size = extent(node, g.id, side.down()).unwrap_or(320.0).max(least).min(room * 0.85);
        let full = closed(rest, side, size / room);

        if o.leaving.is_some_and(f64::is_nan) {
            o.leaving = Some(now);
        }
        let id = Id::unique(("pane-over", window));
        let t = anim::toggle(&ctx, id.with(g.id), o.leaving.is_none() && o.rect != Rect::NOTHING, GLIDE as f32);
        if o.rect == Rect::NOTHING {
            ctx.request_repaint();
        }
        if o.leaving.is_some() && t == 0.0 {
            return;
        }
        let clip = closed(full, side, t);
        (o.rect, o.pane) = (clip, front.id);
        let mut u = raised(&ctx, id, clip);
        self.group(&mut u, s, window, Shown { group: g, panes: &ready[&g.id], front, rect: follow(full, clip, side), clip }, host);
        let p = self.top(&u);
        let line = Stroke::new(1.0, LINE_STRONG());
        match side {
            Side::Left => p.vline(clip.right() - 0.5, clip.y_range(), line),
            Side::Right => p.vline(clip.left() + 0.5, clip.y_range(), line),
            Side::Top => p.hline(clip.x_range(), clip.bottom() - 0.5, line),
            Side::Bottom => p.hline(clip.x_range(), clip.top() + 0.5, line),
        };

        // Gone again when it is left alone.
        let (pointer, pressed) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_pressed()));
        let inside = pointer.is_some_and(|p| clip.expand(6.0).contains(p) || strip.contains(p));
        let menu = Popup::is_any_open(&ctx);
        if pressed && inside && !strip.contains(pointer.unwrap()) {
            o.held = true;
        }
        if inside || menu {
            o.left = None;
        } else if o.leaving.is_none() {
            let left = *o.left.get_or_insert(now);
            let elsewhere = self.focus.get(&window).is_some_and(|f| !g.panes.iter().any(|p| p.id == *f));
            if pressed || (o.held && elsewhere) || (!o.held && now - left > 0.25) {
                o.leaving = Some(now);
                ctx.request_repaint();
            } else if !o.held {
                ctx.request_repaint_after_secs((0.26 - (now - left)) as f32);
            }
        }
        s.over = Some(o);
    }

    /// Ask for the name of an arrangement.
    fn name(&mut self, ctx: &Context, window: u64) {
        let Some((_, mut text)) = self.naming.take_if(|n| n.0 == window) else { return };
        let id = Id::unique("pane-layout-name");
        let room = ctx.content_rect().size();
        let area = Modal::default_area(id.with("area")).anchor(Align2::CENTER_TOP, vec2(0.0, ((room.y - 130.0) / 2.0).clamp(4.0, 110.0)));
        let frame = egui::Frame::NONE.fill(RAISED()).stroke(Stroke::new(1.0, LINE_STRONG())).corner_radius(12).inner_margin(14);
        let mut done = false;
        let r = Modal::new(id).area(area).frame(frame).show(ctx, |ui| {
            ui.set_width((room.x - 60.0).min(300.0));
            ui.label(egui::RichText::new("Save this layout as").font(medium(13.0)).color(TEXT()));
            ui.add_space(8.0);
            let r = field(ui, id, &mut text, "Name", ph::LAYOUT, false, false);
            // Its line is always there, so that nothing jumps while typing.
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            if self.saved().any(|n| n == text.trim()) {
                text_at(ui, line.left_center() + vec2(2.0, 4.0), "Replaces the saved layout", crate::ui::theme::ui(12.0), LINK(), line.width());
            }
            if submitted(ui, &r) {
                if !text.trim().is_empty() {
                    self.save_as(text.trim());
                }
                done = true;
            } else if !r.has_focus() {
                r.request_focus();
            }
        });
        if !done && !r.should_close() {
            self.naming = Some((window, text));
        }
    }
}

/// How a tab is named: in full, by what tells it from others, or by its icon alone.
#[derive(Clone, Copy, PartialEq)]
enum Name {
    Full,
    Short,
    Icon,
}

/// The icon of a view and what tells the pane from others. Returns where that ends.
/// `mark` is the room for the icon, and without any there is none.
fn short_at(ui: &Ui, pos: Pos2, t: &Title, font: FontId, color: Color32, width: f32, mark: f32) -> f32 {
    if mark > 0.0 {
        ui.painter().text(pos, Align2::LEFT_CENTER, t.icon, icon(13.0), color);
    }
    // Shortened in the middle, as names begin alike and offsets are at the end.
    let whole = galley(ui, &t.short, font.clone(), color, f32::INFINITY);
    let line = Rect::from_center_size(pos + vec2(mark + (width - mark) / 2.0, 0.0), vec2(width - mark, whole.size().y));
    if let Some(by) = crate::ui::cut::passing(ui, line, &t.short, || whole.size().x) {
        let clip = ui.clip_rect().intersect(line);
        ui.painter().with_clip_rect(clip).galley(line.min - vec2(by, 0.0), whole, color);
        return line.right();
    }
    let all: Vec<char> = t.short.chars().collect();
    let mut text = t.short.clone();
    for n in (2..all.len()).rev() {
        if galley(ui, &text, font.clone(), color, f32::INFINITY).size().x <= width - mark {
            break;
        }
        text = all[..n.div_ceil(2)].iter().chain(&['…']).chain(&all[all.len() - n / 2..]).collect();
    }
    text_at(ui, pos + vec2(mark, 0.0), &text, font, color, width - mark)
}

/// A layer over the panes of the window, black, that takes the pointer there.
fn raised(ctx: &Context, id: Id, r: Rect) -> Ui {
    let layer = LayerId::new(Order::Middle, id);
    ctx.memory_mut(|m| m.areas_mut().set_state(layer, AreaState { pivot_pos: Some(r.min), size: Some(r.size()), ..Default::default() }));
    let mut u = Ui::new(ctx.clone(), id, UiBuilder::new().layer_id(layer).max_rect(r).sense(Sense::click_and_drag()));
    u.set_clip_rect(r);
    u.painter().rect_filled(r, 0.0, BG());
    u
}

/// The rows of a menu, which scroll where the window is too low for all of them.
fn rows(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ui.set_width(width);
    let high = ui.ctx().content_rect().height() - 30.0;
    ScrollArea::vertical().max_height(high).min_scrolled_height(high).show(ui, add);
}

fn separator(ui: &mut Ui) {
    ui.add_space(4.0);
    hline(ui);
    ui.add_space(4.0);
}
