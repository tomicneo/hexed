//! Moving panes with the pointer or the arrows, within a window and between windows.
//!
//! The window a drag starts in keeps the pointer until it is let go, also outside of it. So places are
//! compared in pixels of the desktop, where points of different monitors have no say.
use super::{
    HEAD, Hold, Host, Pane, Panes, Side, Target, Title, View, What,
    fit::to_points,
    show::{fit, has_any, outline},
    tree::Group,
    zoom,
};
use crate::ui::{anim, theme::*};
use eframe::egui::{
    Align2, Context, CursorIcon, Id, Key, LayerId, Modifiers, Order, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2, ViewportBuilder, ViewportId, WindowLevel, pos2, vec2,
};

/// How close to the edge of a window counts as its whole side.
const EDGE: f32 = 16.0;
/// How far the pointer has to be in the next place before that is the target. A hand is never quite still.
const STEADY: f32 = 8.0;

/// Something on its way to another place.
pub(super) struct Lift {
    /// The window it came from, which has the pointer.
    window: u64,
    what: What,
    title: Title,
    /// Placed with the arrows instead of the pointer: the group, and where at it.
    keys: Option<(u64, Spot)>,
    /// The pointer, in pixels of the desktop.
    at: Pos2,
    target: Option<Goal>,
    /// The outline on its way to the target.
    shown: Option<(u64, [f64; 4])>,
}

#[derive(Clone, PartialEq)]
struct Goal {
    window: u64,
    to: Target,
    /// What lights up. Nothing while it is not worked out, and for a place outside of every window.
    rect: Rect,
}

impl Goal {
    fn new(window: u64, to: Target) -> Self {
        Self { window, to, rect: Rect::NOTHING }
    }
    /// A window of its own is the same target wherever it goes.
    fn like(&self, other: &Goal) -> bool {
        self.to == other.to || matches!((&self.to, &other.to), (Target::Window { .. }, Target::Window { .. }))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Spot {
    At(Side),
    Middle,
    /// Along the whole side of the window.
    Edge(Side),
}

impl Lift {
    pub fn new(window: u64, what: What, title: Title) -> Self {
        Self { window, what, title, keys: None, at: Pos2::ZERO, target: None, shown: None }
    }
}

impl Panes {
    /// Pick up something that is not a pane yet, such as the bytes of a file dragged out of the title bar.
    /// Call it once when the drag starts, in the main window.
    pub fn lift_new(&mut self, view: View, hold: Hold, title: Title) {
        self.lift = Some(Lift::new(0, What::New(view, hold), title));
    }

    pub(super) fn lift_by_key(&mut self, pane: &Pane, window: u64, title: Title) {
        let Some((_, g)) = self.layout().find(pane.id) else { return };
        let keys = Some((g.id, Spot::Middle));
        self.lift = Some(Lift { keys, ..Lift::new(window, What::Pane(pane.id), title) });
    }

    /// Let go of whatever is held once it is gone, or its window is: no release would ever come.
    pub(super) fn let_go(&mut self, host: &impl Host) {
        let l = self.layout();
        let window = |id: u64| id == 0 || l.node(id).is_some_and(|n| has_any(n, host));
        let shown = |p: &Pane| p.stay == super::Stay::Here && host.ready(p);
        let lifted = self.lift.as_ref().is_some_and(|x| {
            window(x.window)
                && match &x.what {
                    What::Pane(id) => l.pane(*id).is_some_and(shown),
                    What::Group(id) => l.group(*id).is_some_and(|g| g.here().any(shown)),
                    What::New(..) => true,
                }
        });
        let pulled = self.pull.as_ref().is_some_and(|p| window(p.window));
        let named = self.naming.as_ref().is_some_and(|n| window(n.0));
        self.lift.take_if(|_| !lifted);
        self.pull.take_if(|_| !pulled);
        self.naming.take_if(|_| !named);
    }

    /// Whether something is being moved.
    pub fn is_lifted(&self) -> bool {
        self.lift.is_some()
    }

    /// Where it would go if it were let go now, and the place that is lit for it.
    pub fn target(&self) -> Option<(&Target, Rect)> {
        self.lift.as_ref()?.target.as_ref().map(|g| (&g.to, g.rect))
    }

    /// What is lifted, as it goes to a window. See [`Panes::what`].
    fn cargo(&self, window: u64, host: &impl Host) -> Option<What> {
        match &self.lift.as_ref()?.what {
            What::Pane(id) if let Some(p) = self.layout().pane(*id) => Some(self.what(p, window == 0, host)),
            w => Some(w.clone()),
        }
    }

    /// Work out what to light: the place it gets, found by putting it there in a copy. It is not always
    /// where the pointer is, since what it leaves behind closes up.
    fn lit(&self, goal: Goal, host: &impl Host) -> Option<Goal> {
        if let Some(old) = self.lift.as_ref()?.target.as_ref().filter(|g| g.to == goal.to) {
            return Some(old.clone());
        }
        if goal.rect != Rect::NOTHING || matches!(goal.to, Target::Window { .. }) {
            return Some(goal);
        }
        let s = self.seen.get(&goal.window)?;
        let what = self.cargo(goal.window, host)?;
        let (new, old) = self.shares(&what, &goal.to, host);
        let mut l = self.layout().clone();
        let pane = l.place(&what, &goal.to, new, old)?;
        let f = fit(l.node(goal.window)?, s.rect, s.ppp, host);
        let group = l.find(pane)?.1.id;
        // Without the room for it, it goes into an edge.
        let folded = || f.folded.iter().find(|x| x.1 == group).and_then(|x| f.strips.iter().find(|t| t.0 == x.0)).map(|t| t.1);
        let rect = to_points(f.rect(group).or_else(folded)?, s.ppp);
        Some(Goal { rect, ..goal })
    }

    /// What letting go at a point of the desktop would do. The last target stays until the pointer is well
    /// inside of another one.
    fn steady(&self, at: Pos2, host: &impl Host) -> Option<Goal> {
        let l = self.lift.as_ref()?;
        let aim = |by: Vec2| self.aim(at + by, host).filter(|g| self.changes(&g.to));
        let new = aim(Vec2::ZERO);
        let Some(old) = &l.target else { return new };
        if new.as_ref().is_some_and(|g| g.like(old)) {
            return new;
        }
        let d = STEADY * self.seen.get(&l.window).map_or(1.0, |s| s.ppp);
        let still = [vec2(d, 0.0), vec2(-d, 0.0), vec2(0.0, d), vec2(0.0, -d)].into_iter().any(|by| aim(by).is_some_and(|g| g.like(old)));
        if !still {
            return new;
        }
        Some(if matches!(old.to, Target::Window { .. }) { self.outside(at) } else { old.clone() })
    }

    /// A window of its own, with its title under the pointer.
    fn outside(&self, at: Pos2) -> Goal {
        let id = match self.lift.as_ref().map(|l| &l.what) {
            Some(What::Pane(id) | What::Group(id)) => *id,
            _ => View::Bytes.id(),
        };
        let size = self.size_of(id).unwrap_or(vec2(520.0, 420.0)).clamp(vec2(320.0, 240.0), vec2(900.0, 700.0));
        Goal::new(u64::MAX, Target::Window { at: Some(at - vec2(60.0, 16.0)), size })
    }

    /// The target right under a point of the desktop.
    fn aim(&self, at: Pos2, host: &impl Host) -> Option<Goal> {
        let inside = |w: &u64| self.seen.get(w).is_some_and(|s| Rect::from_min_size(s.origin, s.whole.size() * s.ppp).contains(at));
        // The one on top: those kept there, then the one used last.
        let on_top = |w: &u64| self.layout().windows.iter().any(|x| x.id == *w && x.on_top);
        let all = self.layout().windows.iter().map(|w| w.id).chain([0]).filter(inside);
        let Some(window) = all.max_by_key(|w| (on_top(w), self.recent.iter().position(|r| r == w))) else { return Some(self.outside(at)) };
        let s = &self.seen[&window];
        let p = ((at - s.origin) / s.ppp).to_pos2();
        if !s.rect.contains(p) {
            return None;
        }
        let over = s.front.iter().filter_map(|(g, _)| Some((*g, *s.now.get(g)?))).find(|(_, r)| r.contains(p));
        // Titles come before the edges of the window: those at the top of it are where tabs are put in order.
        if let Some((group, r)) = over.filter(|(_, r)| p.y < r.top() + HEAD)
            && let Some(tabs) = s.tabs.get(&group)
        {
            // Between two tabs, by which half of one the pointer is over.
            let i = tabs.windows(2).filter(|t| p.x > (t[0] + t[1]) / 2.0).count();
            let line = Rect::from_center_size(pos2(tabs[i].min(r.right() - 2.0), r.top() + HEAD / 2.0), vec2(3.0, HEAD - 8.0));
            return Some(Goal { window, to: Target::Tab { group, at: self.position(group, i, host) }, rect: line });
        }
        let near = |side: Side| match side {
            Side::Left => p.x - s.rect.left(),
            Side::Right => s.rect.right() - p.x,
            Side::Top => p.y - s.rect.top(),
            Side::Bottom => s.rect.bottom() - p.y,
        };
        if s.front.len() > 1
            && let Some(side) = Side::ALL.into_iter().filter(|s| near(*s) < EDGE).min_by(|a, b| near(*a).total_cmp(&near(*b)))
        {
            return Some(Goal::new(window, Target::Edge { window, side }));
        }
        let (group, r) = over?;
        let q = (p - r.min) / r.size();
        let sides = [(q.x, Side::Left), (1.0 - q.x, Side::Right), (q.y, Side::Top), (1.0 - q.y, Side::Bottom)];
        let (d, side) = sides.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        Some(Goal::new(window, if d < 0.28 { Target::Split { group, side } } else { Target::Tab { group, at: usize::MAX } }))
    }

    /// The position in a group of the tab that is `i`th on screen.
    fn position(&self, group: u64, i: usize, host: &impl Host) -> usize {
        let Some(g) = self.layout().group(group) else { return 0 };
        let seen = |p: &Pane| g.here().any(|q| q.id == p.id) && host.ready(p);
        g.panes.iter().enumerate().filter(|(_, p)| seen(p)).nth(i).map_or(g.panes.len(), |p| p.0)
    }

    /// Follow the pointer in the window it belongs to, and show the target in the window that has it.
    pub(super) fn lifted(&mut self, ctx: &Context, window: u64, host: &impl Host) {
        let Some(mut l) = self.lift.take() else { return };
        if l.window == window && l.keys.is_none() {
            let (at, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
            if let Some(p) = at {
                l.at = self.desktop(window, p);
            }
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            let at = l.at;
            self.lift = Some(l);
            let target = self.steady(at, host).and_then(|g| self.lit(g, host));
            if !down {
                // Where it was let go counts, not where it was last drawn.
                self.drop_at(target, host);
                return ctx.request_repaint();
            }
            l = self.lift.take().unwrap();
            if target != l.target {
                l.target = target;
                // Windows drawn before this one show it in the next frame.
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        if let Some(g) = l.target.as_ref().filter(|g| g.window == window) {
            let to = [g.rect.min.x, g.rect.min.y, g.rect.max.x, g.rect.max.y].map(|v| v as f64);
            let mut now = l.shown.filter(|s| s.0 == window).map_or(to, |s| s.1);
            for (v, to) in now.iter_mut().zip(to) {
                if anim::approach(v, to, 24.0, anim::dt(ctx), 0.3) {
                    ctx.request_repaint();
                }
            }
            l.shown = Some((window, now));
            let [a, b, c, d] = now.map(|v| v as f32);
            outline(&zoom::above(ctx, Id::unique("pane-target")), Rect::from_min_max(pos2(a, b), pos2(c, d)), 1.0);
            if l.keys.is_some() {
                label(&tip(ctx), pos2((a + c) / 2.0, (b + d) / 2.0), Align2::CENTER_CENTER, &l.title);
            }
        }
        // The label is drawn by the window under the pointer. Outside of all there is one of its own.
        if l.keys.is_none()
            && let Some(s) = self.seen.get(&window)
        {
            let p = ((l.at - s.origin) / s.ppp).to_pos2();
            let here = l.target.as_ref().map_or(l.window == window, |g| g.window == window);
            if here && s.whole.contains(p) {
                label(&tip(ctx), p + vec2(14.0, 14.0), Align2::LEFT_TOP, &l.title);
            }
        }
        self.lift = Some(l);
    }

    /// Put what is lifted where it was aimed at.
    fn drop_at(&mut self, goal: Option<Goal>, host: &impl Host) {
        let what = goal.as_ref().and_then(|g| self.cargo(g.window, host));
        self.lift = None;
        if let (Some(what), Some(goal)) = (what, goal) {
            self.place(&what, &goal.to, host);
        }
    }

    /// Whether a move would do anything, so that nothing lights up for nothing.
    fn changes(&self, to: &Target) -> bool {
        let Some(l) = &self.lift else { return false };
        let own = |g: &Group| match &l.what {
            What::Pane(id) => g.here().any(|p| p.id == *id),
            What::Group(id) => g.id == *id,
            What::New(..) => false,
        };
        let alone = |g: &Group| own(g) && (matches!(l.what, What::Group(_)) || g.here().count() == 1);
        match *to {
            Target::Split { group, .. } => self.layout().group(group).is_some_and(|g| !alone(g)),
            Target::Tab { group, at } => self.layout().group(group).is_some_and(|g| !own(g) || (at != usize::MAX && !alone(g))),
            _ => true,
        }
    }

    /// The label while the pointer is outside of every window.
    pub(super) fn ghost(&self, ctx: &Context) {
        let Some(l) = self.lift.as_ref().filter(|l| l.target.as_ref().is_some_and(|g| g.window == u64::MAX)) else { return };
        let id = ViewportId(Id::unique("pane-ghost"));
        let ppp = ctx.input_for(id, |i| i.pixels_per_point);
        let size = size(&tip(ctx), &l.title);
        let b = ViewportBuilder::default()
            .with_title("hexed")
            .with_position(((l.at.to_vec2() + vec2(14.0, 14.0)) / ppp).to_pos2())
            .with_inner_size(size)
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_active(false)
            .with_mouse_passthrough(true)
            .with_window_level(WindowLevel::AlwaysOnTop);
        ctx.show_viewport_immediate(id, b, |ui, _| {
            ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, BG());
            label(ui.painter(), Pos2::ZERO, Align2::LEFT_TOP, &l.title);
        });
    }

    /// The keys while something is lifted: Escape in any case, and the arrows to place it with. Returns
    /// whether they are taken.
    pub(super) fn lift_keys(&mut self, ctx: &Context, window: u64, host: &impl Host) -> bool {
        let Some(l) = &self.lift else { return false };
        let key = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            self.lift = None;
            ctx.stop_dragging();
            ctx.request_repaint();
            return true;
        }
        let Some((mut group, mut spot)) = l.keys.filter(|_| l.window == window) else { return true };
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.lift = None;
            return true;
        }
        if key(Key::Enter) {
            let target = self.lift.as_ref().and_then(|l| l.target.clone());
            self.drop_at(target, host);
            return true;
        }
        for (k, side) in [(Key::ArrowLeft, Side::Left), (Key::ArrowRight, Side::Right), (Key::ArrowUp, Side::Top), (Key::ArrowDown, Side::Bottom)] {
            if key(k) {
                (group, spot) = self.walk(window, group, spot, side);
            }
        }
        if let Some(l) = &mut self.lift {
            l.keys = Some((group, spot));
        }
        let to = match spot {
            Spot::At(side) => Target::Split { group, side },
            Spot::Middle => Target::Tab { group, at: usize::MAX },
            Spot::Edge(side) => Target::Edge { window, side },
        };
        let target = self.lit(Goal::new(window, to), host);
        if let Some(l) = &mut self.lift {
            l.target = target;
        }
        true
    }

    /// The next place in a direction: from one side of a group over its middle to the other side, then
    /// to the group beyond, and at last to the edge of the window.
    fn walk(&self, window: u64, group: u64, spot: Spot, dir: Side) -> (u64, Spot) {
        let Some(s) = self.seen.get(&window) else { return (group, spot) };
        let opposite = Side::new(dir.down(), !dir.after());
        match spot {
            Spot::At(side) if side == dir => match s.fit.beside(group, dir) {
                Some(next) => (next, Spot::At(opposite)),
                None => (group, Spot::Edge(dir)),
            },
            Spot::At(side) if side == opposite => (group, Spot::Middle),
            Spot::Edge(side) if side == dir => (group, spot),
            Spot::Edge(side) => {
                // Back in: the group at that edge, from its outer side.
                let at = s.front.iter().map(|f| f.0).find(|g| s.fit.beside(*g, side).is_none());
                (at.filter(|_| side == opposite).unwrap_or(group), Spot::At(if side == opposite { side } else { dir }))
            }
            _ => (group, Spot::At(dir)),
        }
    }
}

fn tip(ctx: &Context) -> Painter {
    ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("pane-label")))
}

fn size(p: &Painter, t: &Title) -> Vec2 {
    vec2(p.layout_no_wrap(t.text.clone(), medium(12.5), TEXT()).size().x + 46.0, 28.0)
}

/// What is being moved, small and beside the pointer.
fn label(p: &Painter, at: Pos2, align: Align2, t: &Title) {
    let r = align.anchor_size(at, size(p, t));
    p.rect(r, 7.0, RAISED(), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
    p.text(r.left_center() + vec2(11.0, 0.0), Align2::LEFT_CENTER, t.icon, icon(14.0), LINK());
    p.text(r.left_center() + vec2(33.0, 0.0), Align2::LEFT_CENTER, &t.text, medium(12.5), TEXT());
}
