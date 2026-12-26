//! Keeping arrangements, and making sense of whatever was kept.
//!
//! They are read leniently: a view this version does not know, a size from a broken file or a monitor that is
//! gone cost that one thing and nothing else.
use super::{
    Hold, Pane, Stay, View,
    tree::{FIRST_ID, Group, LEAST_WINDOW, Layout, Node, Part, Preset, Window, sane},
    zoom,
};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// The arrangement for every day, the one for debugging, and those saved under a name.
#[derive(Clone, PartialEq, Debug, Default, Serialize)]
pub struct Arrangements {
    pub normal: Layout,
    /// None until something was debugged.
    pub debugging: Option<Layout>,
    pub named: Vec<(String, Layout)>,
}

impl Arrangements {
    pub fn save(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn load(text: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        let one = |name: &str| v.get(name).filter(|v| !v.is_null()).map(layout);
        let named = v.get("named").and_then(Value::as_array).into_iter().flatten();
        Self {
            normal: one("normal").unwrap_or_default(),
            debugging: one("debugging"),
            named: named.filter_map(|n| Some((n.get(0)?.as_str()?.to_string(), layout(n.get(1)?)))).collect(),
        }
    }
}

/// The id of the pane of guesses, which is part of Types and of Structure now.
const INSIGHTS: u64 = 12;

/// A field, if it is there and makes sense.
fn get<T: DeserializeOwned>(m: &Map<String, Value>, name: &str) -> Option<T> {
    serde_json::from_value(m.get(name)?.clone()).ok()
}

fn layout(v: &Value) -> Layout {
    let window = |v: &Value| {
        let m = v.as_object()?;
        Some(Window {
            id: get(m, "id").unwrap_or(0),
            node: node(m.get("node")?)?,
            at: get(m, "at"),
            size: get(m, "size").unwrap_or(vec2(600.0, 400.0)),
            maximised: get(m, "maximised").unwrap_or(false),
            on_top: get(m, "on_top").unwrap_or(false),
        })
    };
    let Some(main) = v.get("main").and_then(node) else { return Layout::default() };
    let windows = v.get("windows").and_then(Value::as_array).into_iter().flatten().filter_map(window).collect();
    let mut l = Layout { main, windows, next: v.get("next").and_then(Value::as_u64).unwrap_or(0) };
    without_insights(&mut l);
    l.repair();
    l
}

fn node(v: &Value) -> Option<Node> {
    if let Some(m) = v.get("Group").and_then(Value::as_object) {
        let pane = |v: &Value| {
            let m = v.as_object()?;
            let hold = get(m, "hold").unwrap_or_default();
            let gone = m.get("view").and_then(Value::as_str) == Some("Insights");
            Some(Pane {
                id: if gone && hold == Hold::Follow { INSIGHTS } else { get(m, "id").unwrap_or(0) },
                view: if gone { View::Types } else { get(m, "view")? },
                zoom: get(m, "zoom").unwrap_or(1.0),
                hold,
                stay: get(m, "stay").unwrap_or_default(),
            })
        };
        let all: Vec<Option<Pane>> = m.get("panes")?.as_array()?.iter().map(pane).collect();
        let open: usize = get(m, "open").unwrap_or(0);
        let lost = all.iter().take(open).filter(|p| p.is_none()).count();
        return Some(Node::Group(Group { id: get(m, "id").unwrap_or(0), panes: all.into_iter().flatten().collect(), open: open - lost, hides: get(m, "hides").unwrap_or(false) }));
    }
    let m = v.get("Split")?.as_object()?;
    let part = |v: &Value| Some(Part { size: v.get("size").and_then(Value::as_f64).unwrap_or(f64::NAN) as f32, node: node(v.get("node")?)? });
    Some(Node::Split { down: get(m, "down").unwrap_or(false), parts: m.get("parts")?.as_array()?.iter().filter_map(part).collect() })
}

/// Whoever had the guesses open sees them in Types now, which takes that place unless it can be seen already.
fn without_insights(l: &mut Layout) {
    let mut all: Vec<&mut Node> = std::iter::once(&mut l.main).chain(l.windows.iter_mut().map(|w| &mut w.node)).collect();
    let mut groups: Vec<&mut Group> = all.iter_mut().flat_map(|n| n.groups_mut()).collect();
    let types = |p: &Pane| p.view == View::Types && p.hold == Hold::Follow && p.id != INSIGHTS;
    let seen = |of: &dyn Fn(&Pane) -> bool| groups.iter().any(|g| g.panes.iter().any(|p| of(p) && p.stay != Stay::Shut));
    let moves = seen(&|p| p.id == INSIGHTS) && !seen(&types);
    for g in &mut groups {
        let front = g.panes.get(g.open).is_some_and(|p| p.id == INSIGHTS);
        g.keep(|p| if moves { !types(p) } else { p.id != INSIGHTS });
        if front && let Some(i) = g.panes.iter().position(|p| p.view == View::Types && p.hold == Hold::Follow && p.stay != Stay::Shut) {
            g.open = i;
        }
    }
}

impl Layout {
    /// Make every rule of an arrangement true again, changing as little as possible.
    pub fn repair(&mut self) {
        let mut seen = HashSet::new();
        // The windows first: what is out there is the pane itself, and the main window has its place.
        for w in &mut self.windows {
            for g in w.node.groups_mut() {
                g.keep(|p| {
                    p.stay = Stay::Here;
                    p.sound() && p.id != View::Bytes.id() && seen.insert(p.id)
                });
            }
        }
        let out = seen;
        let mut seen = HashSet::new();
        for g in self.main.groups_mut() {
            g.keep(|p| {
                let sound = p.sound();
                match (out.contains(&p.id), p.stay) {
                    (true, _) => p.stay = Stay::Out,
                    (false, Stay::Out) => p.stay = Stay::Here,
                    // A closed pinned pane could never be opened again.
                    (false, Stay::Shut) if p.hold != Hold::Follow || p.view == View::Bytes => p.stay = Stay::Here,
                    _ => {}
                }
                sound && seen.insert(p.id)
            });
        }
        let default = Preset::Default.layout();
        // Without the bytes there is no telling what the rest was about.
        if self.main.groups().is_empty() {
            self.main = Node::Group(Group { id: 0, panes: vec![], open: 0, hides: false });
        }
        for view in View::ALL.into_iter().filter(|v| !seen.contains(&v.id())) {
            let stay = if out.contains(&view.id()) { Stay::Out } else { default.follower(view).unwrap().stay };
            self.settle(Pane { id: view.id(), view, zoom: 1.0, hold: Hold::Follow, stay });
            if view == View::Bytes {
                self.raise(view.id());
            }
        }
        fn sizes(n: &mut Node) {
            if let Node::Split { parts, .. } = n {
                for p in parts {
                    p.size = sane(p.size);
                    sizes(&mut p.node);
                }
            }
        }
        sizes(&mut self.main);
        for w in &mut self.windows {
            sizes(&mut w.node);
            let size = |v: f32, least: f32| if v.is_finite() { v.clamp(least, 10_000.0) } else { least * 2.0 };
            w.size = vec2(size(w.size.x, LEAST_WINDOW.x), size(w.size.y, LEAST_WINDOW.y));
            w.at = w.at.filter(|p| p.is_finite() && p.x.abs() < 100_000.0 && p.y.abs() < 100_000.0);
        }
        self.tidy();

        // Ids of groups and windows mean nothing beyond this arrangement, so doubled ones get new ones.
        const TOP: u64 = 1 << 52;
        let mut used: HashSet<u64> = self.groups().flat_map(|(_, g)| &g.panes).map(|p| p.id).collect();
        let all = self.groups().map(|(_, g)| g.id).chain(self.windows.iter().map(|w| w.id)).chain(used.iter().copied());
        self.next = all.filter(|i| *i < TOP).max().unwrap_or(0).max(self.next.clamp(FIRST_ID, TOP) - 1) + 1;
        self.renumber_if(|id| !(FIRST_ID..TOP).contains(&id) || !used.insert(id));
    }

    /// Give all groups and windows new ids, from `next` on.
    pub(super) fn renumber(&mut self, next: u64) {
        self.next = self.next.max(next);
        self.renumber_if(|_| true);
    }

    fn renumber_if(&mut self, mut bad: impl FnMut(u64) -> bool) {
        let mut next = self.next;
        let mut fix = |id: &mut u64| {
            if bad(*id) {
                *id = next;
                next += 1;
            }
        };
        self.main.groups_mut().into_iter().for_each(|g| fix(&mut g.id));
        for w in &mut self.windows {
            fix(&mut w.id);
            w.node.groups_mut().into_iter().for_each(|g| fix(&mut g.id));
        }
        self.next = next;
    }
}

impl Group {
    fn keep(&mut self, mut ok: impl FnMut(&mut Pane) -> bool) {
        let mut open = self.open;
        let mut i = 0;
        self.panes.retain_mut(|p| {
            let keep = ok(p);
            if !keep && i < self.open {
                open -= 1;
            }
            i += 1;
            keep
        });
        self.open = open.min(self.panes.len().saturating_sub(1));
    }
}

impl Pane {
    /// Bring the parts in line with each other. Says whether it can be a pane at all.
    fn sound(&mut self) -> bool {
        self.zoom = zoom::snap(self.zoom);
        if self.hold == Hold::Follow {
            self.id = self.view.id();
        }
        let counted = (FIRST_ID..1 << 52).contains(&self.id);
        match &self.hold {
            Hold::Follow => true,
            // The path is all that is left of a file by now.
            Hold::File(doc) | Hold::Place(doc, _) => doc.path.is_some() && counted,
            Hold::Leads => counted,
        }
    }
}

/// Where a window goes whose place may be on a monitor that is gone: the same place if its title can be
/// reached there, or else the nearest one that is. Everything in pixels of the desktop.
pub fn bring_into(at: Pos2, size: Vec2, monitors: &[Rect]) -> Pos2 {
    let title = Rect::from_min_size(at, vec2(size.x, 30.0));
    let reachable = |m: &Rect| {
        let i = m.intersect(title);
        i.width() >= 100.0_f32.min(size.x) && i.height() >= 20.0
    };
    if monitors.is_empty() || monitors.iter().any(reachable) {
        return at;
    }
    let into = |m: &Rect| {
        let fit = |v: f32, len: f32, lo: f32, hi: f32| v.min(hi - len).max(lo);
        pos2(fit(at.x, size.x, m.left(), m.right()), fit(at.y, size.y, m.top(), m.bottom()))
    };
    monitors.iter().map(into).min_by(|a, b| a.distance_sq(at).total_cmp(&b.distance_sq(at))).unwrap()
}
