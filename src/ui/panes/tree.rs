//! The arrangement as plain data, and every change to it. Nothing here draws or asks the app.
//!
//! The main window has a place for every view, also for those that are closed or moved to another window:
//! a pane that comes back finds its exact spot because it never lost it.
use super::{Hold, Pane, SIDE, Stay, View};
use eframe::egui::{Pos2, Vec2, vec2};
use serde::Serialize;

/// Counted ids start above those that belong to the views.
pub(super) const FIRST_ID: u64 = 1000;
/// Splits within splits. Beyond some more than this, what was saved could not be read again.
const DEEPEST: usize = 20;
/// Smallest window of its own.
pub const LEAST_WINDOW: Vec2 = vec2(280.0, 180.0);

#[derive(Clone, PartialEq, Debug, Serialize)]
pub enum Node {
    Split { down: bool, parts: Vec<Part> },
    Group(Group),
}

/// `size` is in points along the split. The part with the bytes takes what the others leave.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Part {
    pub size: f32,
    pub node: Node,
}

/// Panes that share a place, one of them in front.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Group {
    pub id: u64,
    pub panes: Vec<Pane>,
    pub open: usize,
    /// Folds into the edge of the window whenever it is not used.
    pub hides: bool,
}

/// A window of its own. Its place is in pixels of the whole desktop, since points differ between monitors.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Window {
    pub id: u64,
    pub node: Node,
    pub at: Option<Pos2>,
    pub size: Vec2,
    pub maximised: bool,
    pub on_top: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Layout {
    pub main: Node,
    pub windows: Vec<Window>,
    /// The next id for a group, a window or a pinned pane.
    pub next: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];
    pub fn new(down: bool, after: bool) -> Self {
        match (down, after) {
            (false, false) => Side::Left,
            (false, true) => Side::Right,
            (true, false) => Side::Top,
            (true, true) => Side::Bottom,
        }
    }
    pub fn down(self) -> bool {
        matches!(self, Side::Top | Side::Bottom)
    }
    pub fn after(self) -> bool {
        matches!(self, Side::Right | Side::Bottom)
    }
}

/// What is being moved.
#[derive(Clone, PartialEq, Debug)]
pub enum What {
    Pane(u64),
    Group(u64),
    /// One that is not there yet, such as the bytes of a file dragged out of the title bar.
    New(View, Hold),
}

/// Where it goes. Window 0 is the main one.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    /// Beside a group, sharing its room.
    Split { group: u64, side: Side },
    /// Among the tabs of a group.
    Tab { group: u64, at: usize },
    /// Along a whole side of a window.
    Edge { window: u64, side: Side },
    /// A window of its own, in pixels of the desktop.
    Window { at: Option<Pos2>, size: Vec2 },
}

impl Group {
    pub fn here(&self) -> impl Iterator<Item = &Pane> {
        self.panes.iter().filter(|p| p.stay == Stay::Here)
    }

    /// The pane in front among those that are `ready`: the chosen one, or else its neighbour.
    pub fn front(&self, ready: impl Fn(&Pane) -> bool) -> Option<&Pane> {
        let shown = |p: &&Pane| p.stay == Stay::Here && ready(p);
        let (before, after) = self.panes.split_at(self.open.min(self.panes.len()));
        after.iter().find(shown).or_else(|| before.iter().rev().find(shown))
    }

    /// Whether this is where the bytes of the active file are.
    pub fn has_bytes(&self) -> bool {
        self.here().any(|p| p.view == View::Bytes && p.hold == Hold::Follow)
    }

    fn drop(&mut self, pane: u64) {
        let Some(i) = self.panes.iter().position(|p| p.id == pane) else { return };
        self.panes.remove(i);
        if i < self.open {
            self.open -= 1;
        }
        self.open = self.open.min(self.panes.len().saturating_sub(1));
    }
}

impl Node {
    pub fn groups(&self) -> Vec<&Group> {
        match self {
            Node::Group(g) => vec![g],
            Node::Split { parts, .. } => parts.iter().flat_map(|p| p.node.groups()).collect(),
        }
    }

    pub fn groups_mut(&mut self) -> Vec<&mut Group> {
        match self {
            Node::Group(g) => vec![g],
            Node::Split { parts, .. } => parts.iter_mut().flat_map(|p| p.node.groups_mut()).collect(),
        }
    }

    pub fn has_bytes(&self) -> bool {
        self.groups().iter().any(|g| g.has_bytes())
    }

    fn depth(&self) -> usize {
        match self {
            Node::Group(_) => 0,
            Node::Split { parts, .. } => 1 + parts.iter().map(|p| p.node.depth()).max().unwrap_or(0),
        }
    }

    /// The way to a group, by which part to take at each level.
    pub(super) fn path(&self, group: u64) -> Option<Vec<usize>> {
        match self {
            Node::Group(g) => (g.id == group).then(Vec::new),
            Node::Split { parts, .. } => parts.iter().enumerate().find_map(|(i, p)| Some([vec![i], p.node.path(group)?].concat())),
        }
    }

    /// Give the split at `path` the sizes it has in `from`.
    pub(super) fn sizes_of(&mut self, from: &Node, path: &[usize]) {
        if let (Some(parts), Some(from)) = (self.split_mut(path), from.clone().split_mut(path)) {
            parts.iter_mut().zip(from).for_each(|(p, f)| p.size = f.size);
        }
    }

    /// The split at `path`, in the same way.
    pub(super) fn split_mut(&mut self, path: &[usize]) -> Option<&mut Vec<Part>> {
        match (self, path) {
            (Node::Split { parts, .. }, []) => Some(parts),
            (Node::Split { parts, .. }, [i, rest @ ..]) => parts.get_mut(*i)?.node.split_mut(rest),
            _ => None,
        }
    }

    /// Without empty groups, splits of one, and splits within splits of the same direction.
    pub(super) fn tidy(self) -> Option<Node> {
        let Node::Split { down, parts } = self else {
            return if self.groups()[0].panes.is_empty() { None } else { Some(self) };
        };
        let mut out: Vec<Part> = vec![];
        for part in parts {
            let Some(node) = part.node.tidy() else { continue };
            match node {
                Node::Split { down: d, parts } if d == down => {
                    // Where the bytes are the other sizes are absolute; elsewhere they are shares of this part.
                    let bytes = parts.iter().any(|p| p.node.has_bytes());
                    let k = if bytes { 1.0 } else { part.size / parts.iter().map(|p| p.size).sum::<f32>() };
                    out.extend(parts.into_iter().map(|p| Part { size: sane(p.size * k), node: p.node }));
                }
                node => out.push(Part { size: part.size, node }),
            }
        }
        match out.len() {
            0 => None,
            1 => out.pop().map(|p| p.node),
            _ => Some(Node::Split { down, parts: out }),
        }
    }

    /// Put `new` beside the group `at`, which keeps `old` points for itself.
    fn insert(&mut self, at: u64, side: Side, new: &mut Option<Node>, size: f32, old: f32) {
        match self {
            Node::Split { down, parts } if *down == side.down() && parts.iter().any(|p| matches!(&p.node, Node::Group(g) if g.id == at)) => {
                let i = parts.iter().position(|p| matches!(&p.node, Node::Group(g) if g.id == at)).unwrap();
                parts[i].size = sane(old);
                if let Some(node) = new.take() {
                    parts.insert(i + side.after() as usize, Part { size: sane(size), node });
                }
            }
            Node::Split { parts, .. } => parts.iter_mut().for_each(|p| p.node.insert(at, side, new, size, old)),
            Node::Group(g) if g.id == at && new.is_some() => self.wrap(side, new.take().unwrap(), size, old),
            Node::Group(_) => {}
        }
    }

    /// This node and `new` beside it, in a split of their own.
    fn wrap(&mut self, side: Side, new: Node, size: f32, old: f32) {
        let empty = Node::Split { down: side.down(), parts: vec![] };
        let mut parts = vec![Part { size: sane(old), node: std::mem::replace(self, empty) }];
        parts.insert(side.after() as usize, Part { size: sane(size), node: new });
        *self = Node::Split { down: side.down(), parts };
    }
}

/// Sizes stay within what a screen can have, whatever happens.
pub(super) fn sane(size: f32) -> f32 {
    if size.is_finite() { size.clamp(20.0, 10_000.0) } else { 300.0 }
}

impl Layout {
    pub(super) fn take_id(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    pub fn node(&self, window: u64) -> Option<&Node> {
        if window == 0 { Some(&self.main) } else { self.windows.iter().find(|w| w.id == window).map(|w| &w.node) }
    }
    pub fn node_mut(&mut self, window: u64) -> Option<&mut Node> {
        if window == 0 { Some(&mut self.main) } else { self.windows.iter_mut().find(|w| w.id == window).map(|w| &mut w.node) }
    }

    /// Every group, with the window it is in.
    pub fn groups(&self) -> impl Iterator<Item = (u64, &Group)> {
        let others = self.windows.iter().flat_map(|w| w.node.groups().into_iter().map(|g| (w.id, g)));
        self.main.groups().into_iter().map(|g| (0, g)).chain(others)
    }
    fn groups_mut(&mut self) -> impl Iterator<Item = &mut Group> {
        self.main.groups_mut().into_iter().chain(self.windows.iter_mut().flat_map(|w| w.node.groups_mut()))
    }
    pub fn group(&self, id: u64) -> Option<&Group> {
        self.groups().map(|(_, g)| g).find(|g| g.id == id)
    }
    pub fn group_mut(&mut self, id: u64) -> Option<&mut Group> {
        self.groups_mut().find(|g| g.id == id)
    }

    /// The window and the group a pane is in. One that was moved out counts where it is now.
    pub fn find(&self, pane: u64) -> Option<(u64, &Group)> {
        self.groups().find(|(_, g)| g.panes.iter().any(|p| p.id == pane && p.stay != Stay::Out))
    }
    pub fn pane(&self, id: u64) -> Option<&Pane> {
        self.groups().flat_map(|(_, g)| &g.panes).find(|p| p.id == id && p.stay != Stay::Out)
    }
    pub fn pane_mut(&mut self, id: u64) -> Option<&mut Pane> {
        self.panes_mut().find(|p| p.id == id && p.stay != Stay::Out)
    }
    /// Every pane, and every place that is kept for one.
    pub(super) fn panes_mut(&mut self) -> impl Iterator<Item = &mut Pane> {
        self.groups_mut().flat_map(|g| &mut g.panes)
    }
    /// The one pane of a view that follows the active file and the cursor.
    pub fn follower(&self, view: View) -> Option<&Pane> {
        self.pane(view.id())
    }

    /// The group in the main window, and the position in it, that is kept for a pane.
    fn slot(&mut self, pane: u64) -> Option<(&mut Group, usize)> {
        self.main.groups_mut().into_iter().find_map(|g| {
            let i = g.panes.iter().position(|p| p.id == pane)?;
            Some((g, i))
        })
    }

    /// Forget a pane wherever it is or was.
    fn remove(&mut self, pane: u64) {
        self.groups_mut().for_each(|g| g.drop(pane));
    }

    pub(super) fn tidy(&mut self) {
        let hollow = Node::Split { down: false, parts: vec![] };
        if let Some(n) = std::mem::replace(&mut self.main, hollow.clone()).tidy() {
            self.main = n;
        }
        self.windows.retain_mut(|w| match std::mem::replace(&mut w.node, hollow.clone()).tidy() {
            Some(n) => {
                w.node = n;
                true
            }
            None => false,
        });
    }

    /// The group of the main window where a pane without a place of its own belongs: among its like.
    fn home(&mut self, view: View) -> &mut Group {
        let mut groups = self.main.groups_mut();
        let like = |g: &Group| g.panes.iter().filter(|p| p.view.kind() == view.kind()).count();
        // The text of a program goes where its code is, and its variables beside the registers.
        let code = |g: &Group| {
            let beside = match view {
                View::Source => View::Disassembly,
                View::Variables => View::Registers,
                _ => return false,
            };
            g.panes.iter().any(|p| p.view == beside)
        };
        let i = (0..groups.len()).max_by_key(|&i| (code(groups[i]), like(groups[i]), groups[i].has_bytes(), std::cmp::Reverse(i))).unwrap();
        groups.swap_remove(i)
    }

    pub(super) fn settle(&mut self, pane: Pane) {
        let column = [(View::Assistant, 380.0), (View::Classes, 460.0)].into_iter().find(|c| pane.id == c.0.id());
        if let Some((_, size)) = column {
            // Along the whole right side, whatever is in the rest of the window.
            let id = self.take_id();
            let node = Node::Group(Group { id, panes: vec![pane], open: 0, hides: false });
            return match &mut self.main {
                Node::Split { down: false, parts } => parts.push(Part { size, node }),
                main => main.wrap(Side::Right, node, size, 1000.0),
            };
        }
        if pane.id != View::Pseudo.id() {
            return self.home(pane.view).panes.push(pane);
        }
        let new = Group { id: self.take_id(), panes: vec![pane], open: 0, hides: false };
        if let Some(mut left) = beside_code(&mut self.main, new) {
            self.home(View::Source).panes.append(&mut left.panes);
        }
    }

    /// Take in the pinned panes of another arrangement that are not here yet.
    pub(super) fn bring(&mut self, from: &Layout) {
        self.next = self.next.max(from.next);
        for p in from.groups().flat_map(|(_, g)| g.here()).filter(|p| p.hold != Hold::Follow) {
            if self.pane(p.id).is_none() {
                self.settle(p.clone());
            }
        }
    }

    // ---- What people do ----

    /// Move something. `size` is what it gets along the split and `old` what is left of the place it goes to.
    /// Says whether anything changed, and which pane is to have the keyboard now.
    pub fn place(&mut self, what: &What, to: &Target, size: f32, old: f32) -> Option<u64> {
        let window = match *to {
            Target::Split { group, .. } | Target::Tab { group, .. } => Some(self.groups().find(|(_, g)| g.id == group)?.0),
            Target::Edge { window, .. } => Some(window),
            Target::Window { .. } => None,
        };
        let into_main = window == Some(0);
        if matches!(to, Target::Split { .. } | Target::Edge { .. }) && self.node(window?)?.depth() >= DEEPEST {
            return None;
        }
        let (mut panes, front) = match what {
            What::New(..) => (vec![], None),
            What::Pane(id) => (self.pane(*id).cloned().into_iter().collect(), Some(*id)),
            What::Group(id) => {
                let g = self.group(*id)?;
                (g.here().cloned().collect::<Vec<_>>(), g.front(|_| true).map(|p| p.id))
            }
        };
        // The bytes of the active file stay in the main window.
        panes.retain(|p| p.stay == Stay::Here && (into_main || p.id != View::Bytes.id()));
        if let What::New(view, hold) = what {
            panes.push(Pane { id: self.take_id(), view: *view, zoom: 1.0, hold: hold.clone(), stay: Stay::Here });
        }
        let front = front.filter(|f| panes.iter().any(|p| p.id == *f)).or(panes.first().map(|p| p.id))?;
        // Beside itself is where it already is.
        if let Target::Split { group, .. } = *to
            && self.group(group)?.here().all(|h| panes.iter().any(|p| p.id == h.id))
        {
            return None;
        }

        // Remember the place by what is before it, as removing shifts what follows.
        let mut to = to.clone();
        if let Target::Tab { group, at } = &mut to {
            let g = self.group(*group)?;
            *at = g.panes.iter().take(*at).filter(|q| !panes.iter().any(|p| p.id == q.id)).count();
        }
        for p in &panes {
            let from_main = self.find(p.id).is_some_and(|(w, _)| w == 0);
            if into_main {
                self.remove(p.id);
            } else if from_main {
                if let Some((g, i)) = self.slot(p.id) {
                    g.panes[i].stay = Stay::Out;
                }
            } else {
                self.windows.iter_mut().flat_map(|w| w.node.groups_mut()).for_each(|g| g.drop(p.id));
            }
        }
        if let Target::Tab { group, at } = to {
            let g = self.group_mut(group)?;
            let at = at.min(g.panes.len());
            g.open = at + panes.iter().position(|p| p.id == front).unwrap_or(0);
            g.panes.splice(at..at, panes);
        } else {
            let open = panes.iter().position(|p| p.id == front).unwrap_or(0);
            let new = Node::Group(Group { id: self.take_id(), panes, open, hides: false });
            match to {
                Target::Split { group, side } => {
                    let mut new = Some(new);
                    self.main.insert(group, side, &mut new, size, old);
                    self.windows.iter_mut().for_each(|w| w.node.insert(group, side, &mut new, size, old));
                }
                Target::Edge { window, side } => match self.node_mut(window)? {
                    Node::Split { down, parts } if *down == side.down() => {
                        let i = if side.after() { parts.len() } else { 0 };
                        parts.insert(i, Part { size: sane(size), node: new });
                    }
                    n => n.wrap(side, new, size, old),
                },
                Target::Window { at, size } => {
                    let id = self.take_id();
                    self.windows.push(Window { id, node: new, at, size, maximised: false, on_top: false });
                }
                Target::Tab { .. } => {}
            }
        }
        self.tidy();
        Some(front)
    }

    /// Return a pane from a window of its own to the place it came from.
    pub fn put_back(&mut self, pane: u64) -> bool {
        if self.find(pane).is_none_or(|(w, _)| w == 0) {
            return false;
        }
        let p = self.pane(pane).unwrap().clone();
        self.windows.iter_mut().flat_map(|w| w.node.groups_mut()).for_each(|g| g.drop(pane));
        match self.slot(pane) {
            Some((g, i)) => g.panes[i] = p,
            None => self.settle(p),
        }
        self.tidy();
        true
    }

    /// Everything in a window goes back, and the window with it.
    pub fn close_window(&mut self, id: u64) -> bool {
        let Some(node) = self.node(id).filter(|_| id != 0) else { return false };
        let panes: Vec<u64> = node.groups().iter().flat_map(|g| &g.panes).map(|p| p.id).collect();
        panes.into_iter().for_each(|p| {
            self.put_back(p);
        });
        true
    }

    /// A following pane keeps its place for the next time; a pinned one is gone. The bytes stay.
    pub fn close(&mut self, pane: u64) -> bool {
        let Some(p) = self.pane(pane).cloned().filter(|p| p.stay == Stay::Here && p.id != View::Bytes.id()) else { return false };
        if p.hold == Hold::Follow {
            self.put_back(pane);
            if let Some(p) = self.pane_mut(pane) {
                p.stay = Stay::Shut;
            }
        } else {
            self.remove(pane);
        }
        self.tidy();
        true
    }

    /// Bring a view to the front, opening it in its place if it is closed.
    pub fn show(&mut self, view: View) -> u64 {
        let id = view.id();
        let Some(g) = self.groups_mut().find(|g| g.panes.iter().any(|p| p.id == id && p.stay != Stay::Out)) else { return id };
        let i = g.panes.iter().position(|p| p.id == id).unwrap();
        // The side panels take turns, unless someone made tabs of them.
        let alone = g.here().count() == 1;
        if g.panes[i].stay == Stay::Shut && alone && view.kind() == super::Kind::Side {
            for p in g.panes.iter_mut().filter(|p| p.stay == Stay::Here && p.hold == Hold::Follow && p.view.kind() == super::Kind::Side) {
                p.stay = Stay::Shut;
            }
        }
        g.panes[i].stay = Stay::Here;
        g.open = i;
        id
    }

    /// Open closed views in their places, the first of them in front, whatever else is there.
    pub fn open(&mut self, views: &[View]) -> bool {
        let before = self.clone();
        for v in views {
            if let Some(p) = self.pane_mut(v.id()) {
                p.stay = Stay::Here;
            }
        }
        if let Some(v) = views.first() {
            self.raise(v.id());
        }
        *self != before
    }

    /// Keep a pane at what it shows. Another one takes over following, closed for now. Returns its new id.
    pub fn pin(&mut self, pane: u64, hold: Hold) -> Option<u64> {
        let p = self.pane(pane).filter(|p| p.stay == Stay::Here && p.hold == Hold::Follow && hold != Hold::Follow)?.clone();
        let id = self.take_id();
        for q in self.groups_mut().flat_map(|g| &mut g.panes).filter(|q| q.id == pane) {
            (q.id, q.hold) = (id, hold.clone());
        }
        // The bytes of the active file are always there.
        let stay = if p.view == View::Bytes { Stay::Here } else { Stay::Shut };
        let follower = Pane { hold: Hold::Follow, stay, ..p };
        match self.slot(id) {
            Some((g, i)) => {
                g.panes.insert(i + 1, follower);
                g.open += (g.open > i) as usize;
            }
            None => self.settle(follower),
        }
        Some(id)
    }

    /// Follow again, in place of whichever pane did so meanwhile. Returns the id it has now.
    pub fn unpin(&mut self, pane: u64) -> Option<u64> {
        let p = self.pane(pane).filter(|p| p.hold != Hold::Follow)?;
        let (view, id) = (p.view, p.view.id());
        if view == View::Bytes {
            self.remove(pane);
        } else {
            let place = self.slot(pane).is_some();
            self.windows.iter_mut().flat_map(|w| w.node.groups_mut()).for_each(|g| g.drop(id));
            // One that was made in a window has no place in the main one, and takes over the other's.
            match self.slot(id) {
                Some((g, i)) if !place => g.panes[i].stay = Stay::Out,
                _ => self.remove(id),
            }
            for q in self.groups_mut().flat_map(|g| &mut g.panes).filter(|q| q.id == pane) {
                (q.id, q.hold) = (id, Hold::Follow);
            }
        }
        self.tidy();
        self.show(view);
        Some(id)
    }

    /// Bring a pane to the front of its group.
    pub fn raise(&mut self, pane: u64) {
        if let Some(g) = self.groups_mut().find(|g| g.panes.iter().any(|p| p.id == pane && p.stay == Stay::Here)) {
            g.open = g.panes.iter().position(|p| p.id == pane).unwrap();
        }
    }

    /// Drop the panes whose pin points to something that is gone for good.
    pub fn forget(&mut self, gone: impl Fn(&Hold) -> bool) {
        let ids: Vec<u64> = self.groups().flat_map(|(_, g)| &g.panes).filter(|p| p.hold != Hold::Follow && gone(&p.hold)).map(|p| p.id).collect();
        ids.into_iter().for_each(|id| self.remove(id));
        self.tidy();
    }
}

// ---------------------------------------------------------------- Ready-made layouts

/// Those that come with hexed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    Default,
    Code,
    Debugging,
    /// Text and code side by side, for a program whose source is there.
    Source,
}

/// Put what is read next to the code beside it, in a column of its own that takes no room until it is
/// opened. Gives it back where there is no code.
fn beside_code(n: &mut Node, new: Group) -> Option<Group> {
    const WIDTH: f32 = 600.0;
    let has = |n: &Node, v: View| n.groups().iter().any(|g| g.panes.iter().any(|p| p.view == v && p.hold == Hold::Follow));
    match n {
        Node::Group(g) if g.panes.iter().any(|p| p.id == View::Disassembly.id()) => {
            let code = std::mem::replace(n, Node::Split { down: false, parts: vec![] });
            *n = Node::Split { down: false, parts: vec![Part { size: WIDTH, node: code }, Part { size: WIDTH, node: Node::Group(new) }] };
            None
        }
        Node::Group(_) => Some(new),
        Node::Split { down, parts } => {
            let Some(i) = parts.iter().position(|p| has(&p.node, View::Disassembly)) else { return Some(new) };
            // A narrow column at the side stays as it is.
            if !*down && !has(&parts[i].node, View::Bytes) {
                parts.insert(i, Part { size: WIDTH, node: Node::Group(new) });
                return None;
            }
            beside_code(&mut parts[i].node, new)
        }
    }
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Default, Preset::Code, Preset::Debugging, Preset::Source];
    pub fn label(self) -> &'static str {
        ["Layout: default", "Layout: code in the middle", "Layout: debugging", "Layout: source"][self as usize]
    }

    pub fn layout(self) -> Layout {
        use View::*;
        let mut next = FIRST_ID;
        // Every view has its place. Those named in `open` can be seen, the first of them in front.
        let mut group = |size: f32, views: &[View], open: &[View]| {
            let pane = |v: &View| Pane { id: v.id(), view: *v, zoom: 1.0, hold: Hold::Follow, stay: if open.contains(v) { Stay::Here } else { Stay::Shut } };
            next += 1;
            let at = open.first().and_then(|o| views.iter().position(|v| v == o)).unwrap_or(0);
            Part { size, node: Node::Group(Group { id: next - 1, panes: views.iter().map(pane).collect(), open: at, hides: false }) }
        };
        let split = |size: f32, down: bool, parts: Vec<Part>| Part { size, node: Node::Split { down, parts } };
        const CODE: [View; 2] = [Disassembly, Source];
        const STATE: [View; 2] = [Registers, Variables];
        const LISTS: [View; 6] = [Calls, Breakpoints, Threads, Modules, Memory, Log];
        let main = match self {
            Preset::Default => {
                let above = vec![group(292.0, &SIDE, &[Structure]), group(690.0, &[Bytes], &[Bytes]), group(64.0, &[Map], &[Map])];
                let below = vec![group(450.0, &STATE, &STATE), group(270.0, &[Stack], &[Stack]), group(330.0, &LISTS, &LISTS)];
                let left = split(1046.0, false, vec![split(594.0, true, vec![split(594.0, false, above), split(236.0, false, below)])]);
                let right = split(344.0, true, vec![group(338.0, &[Inspector], &[Inspector]), group(492.0, &CODE, &[Disassembly])]);
                split(0.0, false, vec![left, right])
            }
            Preset::Code => {
                let bytes = split(300.0, false, vec![group(690.0, &[Bytes], &[Bytes]), group(64.0, &[Map], &[Map])]);
                let below = split(236.0, false, vec![group(450.0, &STATE, &STATE), group(270.0, &[Stack], &[Stack]), group(330.0, &LISTS, &LISTS)]);
                let middle = split(754.0, true, vec![group(440.0, &CODE, &[Disassembly]), bytes, below]);
                split(0.0, false, vec![group(292.0, &SIDE, &[Structure]), middle, group(344.0, &[Inspector], &[Inspector])])
            }
            Preset::Debugging => {
                let bytes = split(300.0, false, vec![group(292.0, &SIDE, &[]), group(690.0, &[Bytes], &[Bytes]), group(64.0, &[Map], &[Map])]);
                let left = split(900.0, true, vec![group(420.0, &CODE, &[Disassembly]), bytes]);
                let right = vec![group(330.0, &STATE, &STATE), group(270.0, &[Stack], &[Stack]), group(230.0, &LISTS, &LISTS), group(330.0, &[Inspector], &[])];
                split(0.0, false, vec![left, split(430.0, true, right)])
            }
            Preset::Source => {
                const HERE: [View; 3] = [Variables, Registers, Stack];
                let above = split(560.0, false, vec![group(620.0, &[Source], &[Source]), group(430.0, &[Disassembly], &[Disassembly])]);
                let below = split(300.0, false, vec![group(620.0, &HERE, &HERE), group(430.0, &LISTS, &LISTS)]);
                let bytes = split(520.0, false, vec![group(292.0, &SIDE, &[]), group(690.0, &[Bytes], &[Bytes]), group(64.0, &[Map], &[])]);
                split(0.0, false, vec![split(1050.0, true, vec![above, below]), split(700.0, true, vec![bytes, group(340.0, &[Inspector], &[Inspector])])])
            }
        };
        let mut out = Layout { main: main.node.tidy().unwrap(), windows: vec![], next };
        for v in [Pseudo, View::Assistant, View::Classes] {
            out.settle(Pane { id: v.id(), view: v, zoom: 1.0, hold: Hold::Follow, stay: Stay::Shut });
        }
        out
    }
}

impl Default for Layout {
    fn default() -> Self {
        Preset::Default.layout()
    }
}
