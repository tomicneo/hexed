//! Views that can stand anywhere: split, stacked as tabs, folded away, or in windows of their own.
//!
//! This part knows nothing about files or debugging. It decides where each view is and asks the app,
//! through [`Host`], to draw it there.
pub mod before;
pub mod fit;
pub mod tree;
pub mod zoom;

mod drag;
mod show;
mod store;
mod window;

use super::{panels::Panel, widgets::ph};
use eframe::egui::{Context, Id, Key, KeyboardShortcut, Modifiers, Pos2, Rect, Ui, Vec2, ViewportId, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, collections::HashMap, path::PathBuf};
pub use store::{Arrangements, bring_into};
pub use tree::{Group, Layout, Node, Part, Preset, Side, Target, What, Window};
pub use window::monitors;

/// Height of a title, in points.
pub const HEAD: f32 = 30.0;
/// How far a seam goes at a time when it is moved by a command.
const STRETCH: f32 = 40.0;
/// Two views of code are at least this wide beside each other, or else they stand one above the other.
const NARROW: f32 = 320.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum View {
    Bytes,
    Inspector,
    Disassembly,
    Map,
    Structure,
    Symbols,
    Strings,
    Search,
    Marks,
    Types,
    Statistics,
    /// The number before it belonged to a view that is gone. See `store::without_insights`.
    Registers = 12,
    Stack,
    Calls,
    Breakpoints,
    Threads,
    Modules,
    Memory,
    Log,
    /// What somebody wrote: a definition, or the lines of code.
    Source,
    Variables,
    /// What hexed makes of a function.
    Pseudo,
    /// The conversation with the assistant.
    Assistant,
    /// Objects in memory, field by field.
    Classes,
}

/// Views of a kind belong together when one of them needs a new place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Bytes,
    Detail,
    Side,
    Debug,
}

impl View {
    pub const ALL: [View; 24] = {
        use View::*;
        [
            Bytes,
            Inspector,
            Disassembly,
            Map,
            Structure,
            Symbols,
            Strings,
            Search,
            Marks,
            Types,
            Statistics,
            Registers,
            Stack,
            Calls,
            Breakpoints,
            Threads,
            Modules,
            Memory,
            Log,
            Source,
            Variables,
            Pseudo,
            Assistant,
            Classes,
        ]
    };

    /// The id of the pane that follows the active file. Pinned ones are counted separately.
    pub fn id(self) -> u64 {
        self as u64 + 1
    }

    /// Whether one works in it: the bytes and the views of code. The others lead there.
    pub fn reads(self) -> bool {
        matches!(self, View::Bytes | View::Disassembly | View::Source | View::Pseudo)
    }

    pub fn kind(self) -> Kind {
        match self {
            View::Bytes | View::Map => Kind::Bytes,
            View::Inspector | View::Disassembly | View::Source | View::Pseudo | View::Assistant | View::Classes => Kind::Detail,
            v if (v as u8) < View::Registers as u8 => Kind::Side,
            _ => Kind::Debug,
        }
    }
}

/// The views of the side panels, in the order of the rail.
pub const SIDE: [View; 7] = [View::Structure, View::Symbols, View::Strings, View::Search, View::Marks, View::Types, View::Statistics];

impl From<Panel> for View {
    fn from(p: Panel) -> View {
        SIDE[p as usize]
    }
}

/// An open file. The id is only good while hexed runs, the path is what survives.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct DocRef {
    #[serde(skip)]
    pub id: u64,
    pub path: Option<PathBuf>,
}

/// What a pane looks at.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum Hold {
    /// The active file and the cursor.
    #[default]
    Follow,
    File(DocRef),
    /// A file and an address or offset in it.
    Place(DocRef, u64),
    /// The active file, at the place where the number at its cursor leads.
    Leads,
}

/// Whether a pane is where the arrangement mentions it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Stay {
    #[default]
    Here,
    /// Closed, with its place kept.
    Shut,
    /// In a window of its own, with its place kept.
    Out,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Pane {
    pub id: u64,
    pub view: View,
    pub zoom: f32,
    pub hold: Hold,
    pub stay: Stay,
}

#[derive(Clone, Default, Debug)]
pub struct Title {
    pub icon: &'static str,
    pub text: String,
    /// What tells it from others of its view, for where there is no room for all of the text. It goes
    /// after the icon. Empty for a pane that follows.
    pub short: String,
    /// Quieter, after the text, such as where the view is.
    pub detail: String,
    /// How many things it lists, where that is worth knowing before it is opened. Tabs show it as well.
    pub count: usize,
}

/// What the panes ask of the app.
pub trait Host {
    fn title(&self, p: &Pane) -> Title;
    /// Whether it has anything to show now. Without that it takes no room, and keeps its place.
    fn ready(&self, p: &Pane) -> bool;
    /// Smallest useful size in points, at 100 % and without the title.
    fn least(&self, v: View) -> Vec2;
    /// The width in points that a view can make do with. In less than that, as when it is zoomed in, it
    /// keeps this width and moves sideways.
    fn narrow(&self, v: View) -> f32 {
        self.least(v).x
    }
    /// The height of a view's own top row when that serves as its title: it can be grabbed there.
    fn bare(&self, _v: View) -> Option<f32> {
        None
    }
    /// How much of the left of that row is the view's own to click, and does not hold the pane.
    fn own(&self, _v: View) -> f32 {
        0.0
    }
    /// What a pane is pinned to when its pin is pressed now. `Follow` for a view that offers no pin.
    fn hold(&self, v: View) -> Hold;
    /// Draw the view's own controls at the right end of its title. Returns where they begin.
    fn tools(&mut self, _ui: &mut Ui, rect: Rect, _p: &mut Pane) -> f32 {
        rect.right()
    }
    /// Draw the view. It is clipped to what can be seen of it.
    fn draw(&mut self, ui: &mut Ui, rect: Rect, p: &mut Pane);
    /// Give the keyboard to a pane.
    fn enter(&mut self, _ctx: &Context, _p: &Pane) {}
    /// Before a window draws, with its context: the place for shortcuts. Window 0 is the main one. `pane` is
    /// the one with the keyboard there, or nothing while the panes need all keys themselves.
    /// Returns whether the keys of the panes are free, which they are not while a dialog is open.
    fn begin(&mut self, _ctx: &Context, _window: u64, _pane: Option<&Pane>) -> bool {
        true
    }
    /// After a window of its own drew: the place for the palette, dialogs and messages.
    fn finish(&mut self, _ui: &mut Ui, _window: u64) {}
}

/// Everything that can be done with the pane that has the keyboard, for the palette and the shortcuts.
#[derive(Clone, PartialEq, Debug)]
pub enum Do {
    Next,
    Previous,
    NextTab,
    PreviousTab,
    /// Pick the pane up, to place it with the arrows and Enter.
    Lift,
    Fill,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Pin,
    /// Another pane that shows where the number at the cursor leads.
    Leads,
    Hide,
    Move(Side),
    Wider,
    Narrower,
    Taller,
    Shorter,
    Out,
    OnTop,
    Back,
    Close,
    Apply(Preset),
    SaveAs,
    /// The arrangement for a program that runs and the one without are made the same.
    Both,
    Undo,
}

impl Do {
    pub const ALL: [Do; 31] = [
        Do::Next,
        Do::Previous,
        Do::NextTab,
        Do::PreviousTab,
        Do::Lift,
        Do::Fill,
        Do::ZoomIn,
        Do::ZoomOut,
        Do::ZoomReset,
        Do::Pin,
        Do::Leads,
        Do::Hide,
        Do::Move(Side::Left),
        Do::Move(Side::Right),
        Do::Move(Side::Top),
        Do::Move(Side::Bottom),
        Do::Wider,
        Do::Narrower,
        Do::Taller,
        Do::Shorter,
        Do::Out,
        Do::OnTop,
        Do::Back,
        Do::Close,
        Do::Apply(Preset::Default),
        Do::Apply(Preset::Code),
        Do::Apply(Preset::Debugging),
        Do::Apply(Preset::Source),
        Do::SaveAs,
        Do::Both,
        Do::Undo,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Do::Next => "Next pane",
            Do::Previous => "Previous pane",
            Do::NextTab => "Next tab of the pane",
            Do::PreviousTab => "Previous tab of the pane",
            Do::Lift => "Move pane with the arrows",
            Do::Fill => "Fill the window with the pane",
            Do::ZoomIn => "Zoom pane in",
            Do::ZoomOut => "Zoom pane out",
            Do::ZoomReset => "Zoom pane to 100 %",
            Do::Pin => "Pin pane to what it shows",
            Do::Leads => "Show the other end beside this",
            Do::Hide => "Fold pane into the edge when not used",
            Do::Move(s) => ["Move pane left", "Move pane right", "Move pane up", "Move pane down"][*s as usize],
            Do::Wider => "Make the pane wider",
            Do::Narrower => "Make the pane narrower",
            Do::Taller => "Make the pane taller",
            Do::Shorter => "Make the pane shorter",
            Do::Out => "Open pane in its own window",
            Do::OnTop => "Keep this window on top or not",
            Do::Back => "Put pane back",
            Do::Close => "Close pane",
            Do::Apply(p) => p.label(),
            Do::SaveAs => "Save this layout as…",
            Do::Both => "Use this layout with and without a program",
            Do::Undo => "Undo layout change",
        }
    }

    /// What other programs call it, for those who look for that.
    pub fn also(&self) -> &'static [&'static str] {
        match self {
            Do::Lift | Do::Move(_) => &["split", "dock", "rearrange"],
            Do::Out => &["undock", "detach", "float", "pop out", "tear off"],
            Do::Back => &["dock", "attach"],
            Do::Pin => &["lock"],
            Do::Leads => &["follow", "pointer", "offset", "where it leads"],
            Do::Fill => &["maximise", "maximize", "full screen"],
            Do::Hide => &["collapse", "auto hide"],
            Do::Apply(Preset::Code) => &["put code in the middle"],
            _ => &[],
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Do::Next | Do::NextTab => ph::CARET_RIGHT,
            Do::Previous | Do::PreviousTab => ph::CARET_LEFT,
            Do::Lift => ph::ARROWS_OUT_CARDINAL,
            Do::Fill => ph::CORNERS_OUT,
            Do::ZoomIn => ph::MAGNIFYING_GLASS_PLUS,
            Do::ZoomOut => ph::MAGNIFYING_GLASS_MINUS,
            Do::ZoomReset => ph::TEXT_AA,
            Do::Pin => ph::PUSH_PIN,
            Do::Leads => ph::SQUARE_SPLIT_HORIZONTAL,
            Do::OnTop => ph::ARROW_LINE_UP,
            Do::Hide => ph::SIDEBAR_SIMPLE,
            Do::Move(s) => [ph::ARROW_LEFT, ph::ARROW_RIGHT, ph::ARROW_UP, ph::ARROW_DOWN][*s as usize],
            Do::Wider | Do::Narrower => ph::ARROWS_LEFT_RIGHT,
            Do::Taller | Do::Shorter => ph::ARROWS_DOWN_UP,
            Do::Out => ph::APP_WINDOW,
            Do::Back => ph::ARROW_U_DOWN_LEFT,
            Do::Close => ph::X,
            Do::Apply(_) => ph::LAYOUT,
            Do::SaveAs => ph::FLOPPY_DISK,
            Do::Both => ph::COPY_SIMPLE,
            Do::Undo => ph::ARROW_COUNTER_CLOCKWISE,
        }
    }

    pub fn keys(&self) -> Option<KeyboardShortcut> {
        let both = Modifiers::CTRL | Modifiers::SHIFT;
        let (m, k) = match self {
            Do::Next => (Modifiers::CTRL, Key::F6),
            Do::Previous => (both, Key::F6),
            Do::Lift => (both, Key::F7),
            Do::Fill => (both, Key::Enter),
            Do::ZoomIn => (Modifiers::CTRL, Key::Plus),
            Do::ZoomOut => (Modifiers::CTRL, Key::Minus),
            Do::ZoomReset => (Modifiers::CTRL, Key::Num0),
            // As in a browser.
            Do::NextTab => (Modifiers::CTRL, Key::PageDown),
            Do::PreviousTab => (Modifiers::CTRL, Key::PageUp),
            _ => return None,
        };
        Some(KeyboardShortcut::new(m, k))
    }
}

/// What was chosen among the layouts.
#[derive(Clone)]
pub enum Choice {
    /// One of the switches above them, by its number.
    Switch(usize),
    Do(Do),
    Saved(String),
    Unsave(String),
}

/// What a window looked like when it was last drawn. Rectangles are in its points.
struct Seen {
    /// Where panes can be.
    rect: Rect,
    /// The whole window, and where that is on the desktop in pixels.
    whole: Rect,
    origin: Pos2,
    ppp: f32,
    fit: fit::Fit,
    /// Left edges of the tabs of each group, and the end of the last one.
    tabs: HashMap<u64, Vec<f32>>,
    /// Where panes and groups are on screen, which lags behind while they move.
    now: HashMap<u64, Rect>,
    glide: Option<show::Glide>,
    /// The groups and front panes, to notice when something comes or goes.
    front: Vec<(u64, u64)>,
    /// Whether one pane had it all.
    full: bool,
    /// Whether a field to type in had the keyboard. Escape takes it away before anybody can ask.
    typing: bool,
    over: Option<show::Over>,
    /// The pane that is alone in a window of its own, and the room for its title in the bar of that.
    bar: Option<(u64, Rect)>,
}

#[derive(Default)]
pub struct Panes {
    pub arrangements: Arrangements,
    /// Whether the arrangement for debugging is the one in use.
    debugging: bool,
    /// Size of everything, in all windows.
    pub interface: f32,
    /// Whether the wheel is zooming everything now, not one pane.
    whole: bool,
    /// The monitors in pixels of the desktop, if known. See [`monitors`].
    pub monitors: Vec<Rect>,
    /// Windows open without taking the keyboard. For demonstrations.
    pub quiet: bool,
    undo: Vec<(bool, Layout)>,
    next: u64,
    seen: HashMap<u64, Seen>,
    /// The pane with the keyboard in each window, and the windows by when they last had it.
    focus: HashMap<u64, u64>,
    recent: Vec<u64>,
    /// The panes of bytes and code that the user worked in, the last one at the end. That is where one is.
    read: Vec<u64>,
    /// A window to bring to the front, since a view in it was asked for.
    call: Option<u64>,
    /// The pane that fills its window.
    full: Option<u64>,
    /// Escape was for a field in this frame, and nobody else has a use for it.
    pub spared: bool,
    lift: Option<drag::Lift>,
    pull: Option<show::Pull>,
    zooms: HashMap<u64, show::Zooming>,
    /// How far panes are moved sideways that are wider than their room.
    pans: HashMap<u64, f32>,
    /// Something changed that the panes should glide for, and did before this frame.
    moved: bool,
    moving: bool,
    /// A pane reached by key, shown by an outline that fades.
    flash: Option<(u64, f64)>,
    naming: Option<(u64, String)>,
    /// What was done to an arrangement that cannot be seen, for the app to say.
    pub said: Option<&'static str>,
    /// What the system was last told about each window.
    placed: HashMap<u64, window::Placed>,
}

thread_local! {
    static SALT: Cell<u64> = const { Cell::new(0) };
}

/// A view draws something to click at this place of its top row. The row lies above it and holds the
/// pane, but there it leaves the pointer a hand.
pub fn clickable(ctx: &Context, r: Rect) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Vec<(u64, Rect)>>(Id::unique("pane-clickable"));
        all.retain(|p| p.0 + 1 >= now);
        all.push((now, r));
    });
}

fn is_clickable(ctx: &Context, p: Pos2) -> bool {
    let now = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<Vec<(u64, Rect)>>(Id::unique("pane-clickable"))).is_some_and(|all| all.iter().any(|c| c.0 + 1 >= now && c.1.contains(p)))
}

/// An id for something in a view. The same as `Id::unique` in a pane that follows, and different in each
/// pinned one, so that two of the same view can be on screen.
pub fn id(source: impl std::hash::Hash + std::fmt::Debug) -> Id {
    match SALT.get() {
        0 => Id::unique(source),
        salt => Id::unique((salt, eframe::egui::util::hash(source))),
    }
}

/// Run `add` with the ids of a pane, as everything the panes ask of the app about one is.
pub fn salted<R>(p: &Pane, add: impl FnOnce() -> R) -> R {
    let was = SALT.replace(if p.hold == Hold::Follow { 0 } else { p.id });
    let out = add();
    SALT.set(was);
    out
}

fn viewport(window: u64) -> ViewportId {
    if window == 0 { ViewportId::ROOT } else { ViewportId(Id::unique(("panes-window", window))) }
}

/// The one that is `by` steps on from `now`, around the end.
fn around<T>(all: &[T], now: Option<usize>, by: isize) -> Option<&T> {
    all.get(now.map_or(0, |i| (i as isize + by).rem_euclid(all.len() as isize) as usize))
}

impl Panes {
    pub fn new(saved: &str) -> Self {
        Self { arrangements: Arrangements::load(saved), interface: 1.0, ..Default::default() }
    }

    pub fn layout(&self) -> &Layout {
        self.arrangements.debugging.as_ref().filter(|_| self.debugging).unwrap_or(&self.arrangements.normal)
    }
    fn layout_mut(&mut self) -> &mut Layout {
        self.arrangements.debugging.as_mut().filter(|_| self.debugging).unwrap_or(&mut self.arrangements.normal)
    }

    /// Change the arrangement. If `f` says it did, that can be undone and the panes glide.
    pub fn edit(&mut self, f: impl FnOnce(&mut Layout) -> bool) -> bool {
        self.release();
        let before = self.layout().clone();
        self.layout_mut().next = self.count();
        let changed = f(self.layout_mut());
        if changed {
            self.remember(before);
            // Whatever fills the window would hide the change.
            self.full = None;
            self.moved = true;
        }
        changed
    }

    fn remember(&mut self, before: Layout) {
        self.undo.push((self.debugging, before));
        if self.undo.len() > 50 {
            self.undo.remove(0);
        }
    }

    /// The next id. None is used twice, also not after an undo or in the other arrangement.
    fn count(&mut self) -> u64 {
        let a = &self.arrangements;
        self.next = self.next.max(a.normal.next).max(a.debugging.as_ref().map_or(0, |d| d.next));
        self.next
    }

    /// Use the arrangement for debugging, or the usual one, which is what debugging starts with.
    /// Pinned panes come along, and into debugging also the texts that one reads.
    pub fn debugging(&mut self, on: bool) {
        if on != self.debugging {
            // What is held belongs to the arrangement that goes.
            self.release();
            self.lift = None;
            let a = &mut self.arrangements;
            let debugging = a.debugging.get_or_insert_with(|| a.normal.clone());
            if on {
                debugging.bring(&a.normal);
                // Programs that ran before may have left an arrangement without them. What has the keyboard comes last,
                // as two of them may have to take turns in one place.
                let read = |v: &View| a.normal.groups().any(|(_, g)| g.front(|_| true).is_some_and(|p| p.id == v.id()));
                let mut texts: Vec<View> = [View::Pseudo, View::Source].into_iter().filter(read).collect();
                texts.sort_by_key(|v| self.focus.values().any(|f| *f == v.id()));
                for v in texts {
                    debugging.show(v);
                }
            } else {
                a.normal.bring(debugging)
            }
            self.debugging = on;
            self.full = None;
            self.moved = true;
        }
    }

    /// Which of the two arrangements is the one in use.
    pub fn which(&self) -> &'static str {
        if self.debugging { "While a program runs" } else { "Without a program" }
    }

    /// The window that has the keyboard, or had it last.
    pub fn front(&self) -> u64 {
        self.recent.last().copied().filter(|w| self.layout().node(*w).is_some()).unwrap_or(0)
    }

    /// The pane with the keyboard in the window that has it.
    pub fn focused(&self) -> Option<&Pane> {
        self.focus_in(self.front())
    }

    /// The pane that gets the keys of a window: nothing while they place a pane or name an arrangement.
    pub fn keys_in(&self, window: u64) -> Option<&Pane> {
        self.focus_in(window).filter(|_| self.lift.is_none() && self.naming.is_none())
    }

    /// Without one of its own choice it is where one worked last, or the bytes, or whatever else can be seen.
    fn focus_in(&self, window: u64) -> Option<&Pane> {
        let l = self.layout();
        let here = |id: &u64| l.find(*id).is_some_and(|(w, g)| w == window && g.here().any(|p| p.id == *id));
        let seen: Vec<u64> = self.seen.get(&window).iter().flat_map(|s| &s.front).map(|f| f.1).filter(here).collect();
        let bytes = Some(View::Bytes.id()).filter(|b| window == 0 && (seen.is_empty() || seen.contains(b)));
        let first = || l.node(window)?.groups().into_iter().find_map(|g| g.front(|_| true));
        let last = || self.read.iter().rev().copied().find(|id| seen.contains(id));
        let id = self.focus.get(&window).copied().filter(here).or_else(last).or(bytes).or(seen.first().copied());
        id.and_then(|id| l.pane(id)).or_else(first)
    }

    /// Give the keyboard to a pane. One that fills the window makes way, or its tab does the same.
    fn give(&mut self, pane: u64) {
        let Some((w, g)) = self.layout().find(pane) else { return };
        if let Some(full) = self.full.filter(|f| *f != pane && self.layout().find(*f).is_none_or(|f| f.0 == w)) {
            let tabs = g.panes.iter().any(|p| p.id == full);
            self.full = tabs.then_some(pane);
            self.moved = true;
        }
        self.focus.insert(w, pane);
    }

    /// The user works in this pane now.
    fn turn_to(&mut self, pane: u64) {
        if self.layout().pane(pane).is_some_and(|p| p.view.reads()) && self.read.last() != Some(&pane) {
            self.read.retain(|p| *p != pane);
            self.read.push(pane);
            if self.read.len() > 40 {
                self.read.remove(0);
            }
        }
    }

    /// The panes of bytes and code that are still there, the one worked in last first.
    fn readers(&self) -> impl Iterator<Item = &Pane> {
        self.read.iter().rev().filter_map(|id| self.layout().pane(*id)).filter(|p| p.stay == Stay::Here)
    }

    /// The view that code is read in: the one used last, if any was.
    pub fn code_view(&self) -> Option<View> {
        self.readers().map(|p| p.view).find(|v| *v != View::Bytes)
    }

    /// Whether a view can be seen somewhere.
    pub fn is_open(&self, view: View) -> bool {
        let id = view.id();
        self.layout().find(id).filter(|(_, g)| g.here().any(|p| p.id == id)).and_then(|(w, _)| self.seen.get(&w)).is_some_and(|s| s.shows(id))
    }

    /// The window a pane is seen in and where it is there, with its title.
    pub fn rect(&self, pane: u64) -> Option<(u64, Rect)> {
        let window = self.layout().find(pane)?.0;
        let s = self.seen.get(&window)?;
        let r = s.at(pane)?;
        Some((window, s.bar.filter(|b| b.0 == pane).map_or(r, |b| r.with_min_y(b.1.top()))))
    }

    /// Whether it is seen only for now, out of the edge that it is folded into.
    pub fn is_out(&self, view: View) -> bool {
        let Some((window, group)) = self.layout().find(view.id()).map(|(w, g)| (w, g.id)) else { return false };
        self.is_open(view) && self.seen[&window].over.as_ref().is_some_and(|o| o.group == group)
    }

    /// What the button or key of a view does: bring it up, or put it away if it can be seen.
    pub fn toggle(&mut self, view: View) {
        let id = view.id();
        let Some((window, _)) = self.layout().find(id) else { return };
        if !self.is_open(view) {
            self.reveal(view);
        } else if self.is_out(view) {
            self.slide(window, None, false);
        } else {
            self.edit(|l| l.close(id));
        }
    }

    /// Bring a view to the front, where it can be seen, and give it the keyboard.
    pub fn reveal(&mut self, view: View) {
        let hidden = self.layout().follower(view).is_none_or(|p| p.stay != Stay::Here);
        if hidden {
            self.edit(|l| {
                l.show(view);
                true
            });
        } else {
            self.layout_mut().show(view);
        }
        self.bring(view.id());
    }

    /// Give the keyboard to a pane that is in front of its group, wherever that is.
    fn bring(&mut self, pane: u64) {
        self.give(pane);
        self.turn_to(pane);
        self.call = self.layout().find(pane).map(|f| f.0).filter(|w| *w != self.front());
        // A group without a place in the window is folded into its edge, and comes out for this.
        let (window, group) = self.layout().find(pane).map_or((0, 0), |(w, g)| (w, g.id));
        if self.seen.get(&window).is_some_and(|s| s.fit.rect(group).is_none()) {
            self.slide(window, Some(group), true);
        }
    }

    /// Open another pane of a view as a tab after the pane `beside`, if that shows bytes or code itself. Else it goes
    /// to where one read last, or where that view has its place. With `apart` both can be seen: where panes stand beside
    /// that one already it joins them, and otherwise they share its room.
    pub fn open_tab(&mut self, beside: u64, view: View, hold: Hold, apart: bool) {
        let l = self.layout();
        let last = || self.readers().find(|p| p.view == view).or_else(|| self.readers().find(|p| p.view != View::Bytes)).map(|p| p.id);
        let id = if l.pane(beside).is_some_and(|p| p.view.reads()) { beside } else { last().unwrap_or(view.id()) };
        let Some((window, g)) = l.groups().find(|(_, g)| g.panes.iter().any(|p| p.id == id && p.stay != Stay::Out)) else { return };
        // Those that were opened from it before stand after it, in the order in which they were opened.
        let at = g.panes.iter().position(|p| p.id == id).unwrap_or(0) + 1;
        let own = |p: &Pane| p.hold != Hold::Follow && p.view.reads();
        let at = if g.panes[at - 1].hold == Hold::Follow { at + g.panes[at..].iter().take_while(|p| own(p)).count() } else { at };
        let to = if apart {
            let other = l.groups().find(|(w, o)| *w == window && o.id != g.id && o.here().any(own));
            let room = self.size_of(id).unwrap_or(vec2(800.0, 600.0));
            match other {
                Some((_, o)) => Target::Tab { group: o.id, at: o.panes.len() },
                None => Target::Split { group: g.id, side: if room.x >= 2.0 * NARROW || room.x > room.y { Side::Right } else { Side::Bottom } },
            }
        } else {
            Target::Tab { group: g.id, at }
        };
        let mut new = None;
        self.edit(|l| {
            new = l.place(&What::New(view, hold), &to, 0.0, 0.0);
            new.is_some()
        });
        if let Some(id) = new {
            self.bring(id);
        }
    }

    /// What is in front where a view stands that follows, and the views of code that follow behind it, the one used last
    /// first.
    pub fn neighbours(&self, view: View) -> Option<(View, Vec<View>)> {
        let g = self.layout().find(view.id())?.1;
        let front = g.front(|_| true)?;
        let used = |v: View| self.read.iter().rposition(|id| *id == v.id()).map_or(0, |i| i + 1);
        let mut others: Vec<View> = g.here().filter(|p| p.hold == Hold::Follow && p.id != front.id && matches!(p.view, View::Disassembly | View::Pseudo)).map(|p| p.view).collect();
        others.sort_by_key(|v| std::cmp::Reverse(used(*v)));
        Some((if front.hold == Hold::Follow { front.view } else { View::Bytes }, others))
    }

    /// Bring one view to the front where another one was, with the keyboard only if that had it.
    pub fn instead(&mut self, was: View, now: View) {
        let had = self.focused().is_some_and(|p| p.id == was.id());
        self.layout_mut().raise(now.id());
        if had {
            self.give(now.id());
            self.turn_to(now.id());
        }
    }

    /// Bring a pane that is there already to the front, with the keyboard.
    pub fn go_to(&mut self, pane: u64) {
        self.layout_mut().raise(pane);
        self.bring(pane);
    }

    /// Bring a view to the front and leave the keyboard where it is, if that can still be seen.
    pub fn present(&mut self, view: View) {
        let was = self.focused().and_then(|p| Some((p.id, self.layout().find(p.id)?)).map(|(id, (w, g))| (id, w, g.id)));
        self.reveal(view);
        let Some((window, group)) = self.layout().find(view.id()).map(|(w, g)| (w, g.id)) else { return };
        // One that came out of the edge goes again as soon as the keyboard is elsewhere.
        let out = self.seen.get(&window).is_some_and(|s| s.over.as_ref().is_some_and(|o| o.group == group));
        if let Some((id, w, g)) = was
            && w == window
            && g != group
            && !out
        {
            self.give(id);
        }
    }

    /// Do something with the pane that has the keyboard.
    pub fn run(&mut self, what: &Do, ctx: &Context, host: &mut impl Host) {
        let window = self.front();
        let Some(pane) = self.focus_in(window).cloned() else { return };
        self.run_on(what, &pane, window, ctx, host);
    }

    fn run_on(&mut self, what: &Do, pane: &Pane, window: u64, ctx: &Context, host: &mut impl Host) {
        let id = pane.id;
        match what {
            Do::Next => self.step(window, 1, ctx, host),
            Do::Previous => self.step(window, -1, ctx, host),
            Do::NextTab => self.turn(pane, 1, ctx, host),
            Do::PreviousTab => self.turn(pane, -1, ctx, host),
            Do::Lift => self.lift_by_key(pane, window, host.title(pane)),
            Do::Fill => {
                self.full = if self.full == Some(id) { None } else { Some(id) };
                self.moved = true;
            }
            Do::ZoomIn => self.zoom_to(id, ((pane.zoom * 10.0 + 0.01).floor() + 1.0) / 10.0),
            Do::ZoomOut => self.zoom_to(id, ((pane.zoom * 10.0 - 0.01).ceil() - 1.0) / 10.0),
            Do::ZoomReset => self.zoom_to(id, 1.0),
            Do::Pin => {
                let hold = host.hold(pane.view);
                let full = self.full == Some(id);
                let mut new = None;
                self.edit(|l| {
                    new = if pane.hold == Hold::Follow { l.pin(id, hold) } else { l.unpin(id) };
                    new.is_some()
                });
                if let Some(n) = new {
                    // It is the same pane to the eye: nothing glides, and the keyboard stays.
                    self.seen.values_mut().for_each(|s| s.rename(id, n));
                    self.zooms.remove(&id);
                    self.full = full.then_some(n);
                    self.gone(pane);
                    self.give(n);
                }
            }
            Do::Leads => self.lead(pane, host),
            Do::Hide => {
                if let Some(g) = self.layout().find(id).map(|f| f.1.id) {
                    if self.layout().group(g).is_some_and(|g| g.has_bytes()) {
                        self.said = Some("The bytes always stay, so this place cannot be folded");
                        return;
                    }
                    self.edit(|l| {
                        let Some(g) = l.group_mut(g).filter(|g| !g.has_bytes()) else { return false };
                        g.hides = !g.hides;
                        true
                    });
                }
            }
            Do::Move(side) => self.nudge(pane, window, *side, host),
            Do::Wider => self.stretch(id, window, false, STRETCH),
            Do::Narrower => self.stretch(id, window, false, -STRETCH),
            Do::Taller => self.stretch(id, window, true, STRETCH),
            Do::Shorter => self.stretch(id, window, true, -STRETCH),
            Do::Out => {
                let size = self.size_of(id).unwrap_or(vec2(520.0, 420.0));
                let at = self.seen.get(&window).map(|s| s.origin + (s.now.get(&id).map_or(vec2(80.0, 80.0), |r| r.min.to_vec2()) + vec2(24.0, 24.0)) * s.ppp);
                self.place(&self.what(pane, false, host), &Target::Window { at, size }, host);
            }
            Do::OnTop => self.keep_on_top(window),
            Do::Back => {
                self.edit(|l| l.put_back(id));
                self.give(id);
            }
            Do::Close => {
                let group = self.layout().find(id).map(|f| f.1.id);
                if !self.edit(|l| l.close(id)) {
                    self.said = Some("The bytes always stay. Another view can take most of their room, or stand in front of them");
                    return;
                }
                self.gone(pane);
                // The one that is in front there now is read next.
                let next = group.and_then(|g| self.layout().group(g)).and_then(|g| g.front(|p| host.ready(p))).filter(|p| pane.view.reads() && p.view.reads()).map(|p| p.id);
                if let Some(next) = next {
                    self.give(next);
                    self.turn_to(next);
                }
            }
            Do::Apply(p) => {
                self.apply(p.layout());
                if *p == Preset::Code {
                    // Whoever asks for code in the middle wants to work in it.
                    self.reveal(View::Disassembly);
                }
            }
            Do::SaveAs => self.naming = Some((window, String::new())),
            Do::Both => {
                let mut new = self.layout().clone();
                let a = &mut self.arrangements;
                // Without one of its own, debugging begins with the usual one.
                if let Some(other) = if self.debugging { Some(&mut a.normal) } else { a.debugging.as_mut() } {
                    new.bring(other);
                    if *other != new {
                        let before = std::mem::replace(other, new);
                        self.undo.push((!self.debugging, before));
                    }
                }
                self.said = Some(if self.debugging { "This layout is used without a program too now" } else { "This layout is used while a program runs too now" });
            }
            Do::Undo => {
                self.release();
                self.count();
                // The other arrangement cannot be seen, so nothing happens to it.
                if let Some(i) = self.undo.iter().rposition(|u| u.0 == self.debugging) {
                    *self.layout_mut() = self.undo.remove(i).1;
                    self.full = None;
                    self.moved = true;
                }
            }
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Put a pane beside this one that shows where its number leads. The keyboard stays, as looking on is
    /// the point.
    fn lead(&mut self, pane: &Pane, host: &impl Host) {
        let view = if matches!(pane.view, View::Types | View::Disassembly) { pane.view } else { View::Bytes };
        let there = self.layout().groups().flat_map(|(_, g)| g.here()).find(|p| p.hold == Hold::Leads && p.view == view).map(|p| p.id);
        if let Some(there) = there {
            return self.layout_mut().raise(there);
        }
        let Some(group) = self.layout().find(pane.id).map(|(_, g)| g.id) else { return };
        // Bytes that do not fit next to each other go below.
        let room = self.size_of(group).map_or(0.0, |s| s.x);
        let side = if room >= 2.0 * host.least(view).x { Side::Right } else { Side::Bottom };
        self.place(&What::New(view, Hold::Leads), &Target::Split { group, side }, host);
        self.give(pane.id);
    }

    /// A pinned pane that was closed or follows again is no longer pinned in the other arrangement either.
    fn gone(&mut self, pane: &Pane) {
        let a = &mut self.arrangements;
        if pane.hold != Hold::Follow
            && let Some(other) = if self.debugging { Some(&mut a.normal) } else { a.debugging.as_mut() }
        {
            other.close(pane.id);
        }
    }

    fn keep_on_top(&mut self, window: u64) {
        if let Some(w) = self.layout_mut().windows.iter_mut().find(|w| w.id == window) {
            w.on_top = !w.on_top;
        }
    }

    /// Use another arrangement. Pinned panes come along.
    pub fn apply(&mut self, layout: Layout) {
        self.edit(|l| {
            let mut new = layout;
            let zooms: Vec<(u64, f32)> = l.groups().flat_map(|(_, g)| &g.panes).map(|p| (p.id, p.zoom)).collect();
            new.renumber(l.next);
            new.bring(l);
            for (id, zoom) in zooms {
                if let Some(p) = new.pane_mut(id) {
                    p.zoom = zoom;
                }
            }
            let changed = *l != new;
            *l = new;
            changed
        });
    }

    /// Names of the saved arrangements.
    pub fn saved(&self) -> impl Iterator<Item = &str> {
        self.arrangements.named.iter().map(|n| n.0.as_str())
    }
    pub fn save_as(&mut self, name: &str) {
        let l = self.layout().clone();
        let named = &mut self.arrangements.named;
        named.retain(|n| n.0 != name);
        named.push((name.into(), l));
    }
    pub fn remove_saved(&mut self, name: &str) {
        self.arrangements.named.retain(|n| n.0 != name);
    }
    pub fn apply_saved(&mut self, name: &str) {
        if let Some((_, l)) = self.arrangements.named.iter().find(|n| n.0 == name).cloned() {
            self.apply(l);
        }
    }

    /// Set the zoom of a pane. It gets there smoothly.
    pub fn zoom_to(&mut self, pane: u64, zoom: f32) {
        if let Some(p) = self.layout_mut().pane_mut(pane) {
            p.zoom = zoom::snap(zoom);
        }
    }

    /// Size on screen of a pane or group, in points, once it is where it is going.
    fn size_of(&self, id: u64) -> Option<Vec2> {
        self.seen.values().find_map(|s| {
            let group = s.front.iter().find(|f| f.0 == id || f.1 == id)?.0;
            Some(s.fit.rect(group)?.size() / s.ppp)
        })
    }

    /// What to move when a pane is moved. The bytes of the active file stay where they are, so
    /// another view of them goes instead.
    fn what(&self, p: &Pane, into_main: bool, host: &impl Host) -> What {
        if p.id == View::Bytes.id() && !into_main { What::New(View::Bytes, host.hold(View::Bytes)) } else { What::Pane(p.id) }
    }

    /// Carry out a move, sharing the room there sensibly. The moved pane gets the keyboard.
    fn place(&mut self, what: &What, to: &Target, host: &impl Host) -> Option<u64> {
        let (new, old) = self.shares(what, to, host);
        let mut out = None;
        self.edit(|l| {
            out = l.place(what, to, new, old);
            out.is_some()
        });
        if let Some(p) = out {
            self.give(p);
        }
        out
    }

    /// What a moved thing gets where it goes, and what is left for the one that was there.
    fn shares(&self, what: &What, to: &Target, host: &impl Host) -> (f32, f32) {
        let l = self.layout();
        let view = match what {
            What::Pane(id) => l.pane(*id).map(|p| p.view),
            What::Group(id) => l.group(*id).and_then(|g| g.front(|_| true)).map(|p| p.view),
            What::New(v, _) => Some(*v),
        };
        let least = view.map_or(Vec2::ZERO, |v| host.least(v)) + vec2(0.0, HEAD);
        let along = |v: Vec2, side: Side| if side.down() { v.y } else { v.x };
        match *to {
            Target::Split { group, side } => {
                let now = self.size_of(group).map_or(600.0, |s| along(s, side));
                fit::halves(now, along(least, side))
            }
            Target::Edge { window, side } => {
                let room = self.seen.get(&window).map_or(900.0, |s| along(s.rect.size(), side));
                let id = match what {
                    What::Pane(id) | What::Group(id) => *id,
                    What::New(..) => 0,
                };
                // As wide as it was, within reason.
                let size = self.size_of(id).map_or(room / 3.0, |s| along(s, side)).max(along(least, side)).min(room * 0.45);
                (size, room - size)
            }
            _ => (0.0, 0.0),
        }
    }

    /// Move a pane one step to a side: past its neighbour, out of its tabs, or to the edge.
    fn nudge(&mut self, pane: &Pane, window: u64, side: Side, host: &impl Host) {
        let Some((_, g)) = self.layout().find(pane.id) else { return };
        let (own, tabs) = (g.id, g.here().filter(|p| host.ready(p)).count() > 1);
        let next = self.seen.get(&window).and_then(|s| s.fit.beside(own, side));
        let to = match next {
            _ if tabs => Target::Split { group: own, side },
            Some(group) => Target::Split { group, side },
            None => Target::Edge { window, side },
        };
        self.place(&What::Pane(pane.id), &to, host);
    }

    /// Move the seam between a pane and the larger of its neighbours, which has the most to give.
    fn stretch(&mut self, pane: u64, window: u64, down: bool, by: f32) {
        let l = self.layout();
        let Some(path) = l.find(pane).and_then(|(_, g)| l.node(window)?.path(g.id)) else { return };
        let Some(s) = self.seen.get(&window) else { return };
        // Of the splits in this direction, the innermost one it has a part in.
        let part = |f: &fit::Shares| f.parts.iter().position(|p| path.strip_prefix(&f.path[..]).and_then(|r| r.first()) == Some(&p.0));
        let split = s.fit.splits.iter().filter(|f| f.down == down).filter_map(|f| Some((f, part(f)?))).max_by_key(|f| f.0.path.len());
        let Some((split, i)) = split.map(|(f, i)| (f.clone(), i)) else { return };
        let size = |i: Option<usize>| i.and_then(|i| split.parts.get(i)).map_or(0.0, |p| p.1);
        let (at, by) = if size(i.checked_sub(1)) > size(Some(i + 1)) { (i - 1, -by) } else { (i, by) };
        let ppp = s.ppp;
        self.edit(|l| l.node_mut(window).is_some_and(|n| fit::drag(n, &split, at, (by * ppp).round(), ppp)));
    }

    /// The panes of a window in reading order, with their groups. Folded ones are where their icons are.
    fn order(&self, window: u64, host: &impl Host) -> Vec<(u64, u64)> {
        let Some(s) = self.seen.get(&window) else { return vec![] };
        let mut all: Vec<(Pos2, u64, u64)> = s.front.iter().filter_map(|(g, p)| Some((s.fit.rect(*g)?.min, *g, *p))).collect();
        for g in self.layout().node(window).map_or(vec![], Node::groups) {
            let strip = s.fit.folded.iter().find(|f| f.1 == g.id).and_then(|f| s.fit.strips.iter().find(|t| t.0 == f.0));
            if let (Some(strip), Some(p)) = (strip, g.front(|p| host.ready(p))) {
                all.push((strip.1.min, g.id, p.id));
            }
        }
        all.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.0.y.total_cmp(&b.0.y)));
        all.into_iter().map(|a| (a.1, a.2)).collect()
    }

    /// To the next pane. A folded one comes out.
    fn step(&mut self, window: u64, by: isize, ctx: &Context, host: &mut impl Host) {
        let order = self.order(window, host);
        let now = self.focus_in(window).and_then(|p| order.iter().position(|o| o.1 == p.id));
        let Some(&(group, next)) = around(&order, now, by) else { return };
        if self.seen[&window].fit.rect(group).is_none() {
            self.slide(window, Some(group), true);
        }
        self.enter(next, ctx, host);
    }

    /// To the next tab of the same group.
    fn turn(&mut self, pane: &Pane, by: isize, ctx: &Context, host: &mut impl Host) {
        let Some((_, g)) = self.layout().find(pane.id) else { return };
        let tabs: Vec<u64> = g.here().filter(|p| host.ready(p)).map(|p| p.id).collect();
        let Some(&next) = around(&tabs, tabs.iter().position(|t| *t == pane.id), by) else { return };
        self.layout_mut().raise(next);
        self.enter(next, ctx, host);
    }

    /// Give the keyboard to a pane by key, and show where that is.
    fn enter(&mut self, pane: u64, ctx: &Context, host: &mut impl Host) {
        self.give(pane);
        self.turn_to(pane);
        self.flash = Some((pane, ctx.input(|i| i.time)));
        if let Some(p) = self.layout().pane(pane).cloned() {
            ctx.memory_mut(|m| m.stop_text_input());
            salted(&p, || host.enter(ctx, &p));
        }
    }

    /// Give the keyboard back to the bytes that follow, and bring them out from behind other tabs.
    pub fn rest(&mut self) {
        self.layout_mut().raise(View::Bytes.id());
        self.give(View::Bytes.id());
    }

    /// Back to where one worked last, for somebody who went somewhere from a list, or is done there. `code`: what is
    /// there now is code, which is read in the view of it that was used last and otherwise in the listing. Bytes are for
    /// data, and for those who worked in them. A pane that is pinned stays as it is, and the one that follows comes out
    /// from behind it.
    pub fn resume(&mut self, code: bool) {
        let last = self.readers().next().map(|p| p.view);
        let open = |v: View| self.layout().follower(v).is_some_and(|p| p.stay == Stay::Here) && self.layout().find(v.id()).is_some_and(|f| f.0 == 0);
        let view = match last {
            _ if !code => None,
            Some(View::Bytes) => None,
            // The one that is pinned may be the only one of its kind.
            Some(v) if open(v) => Some(v),
            _ => [View::Disassembly, View::Pseudo, View::Source].into_iter().find(|v| self.is_open(*v)),
        };
        match view {
            Some(v) => {
                self.layout_mut().raise(v.id());
                self.give(v.id());
                let folded = self.layout().find(v.id()).is_some_and(|(w, g)| self.seen.get(&w).is_some_and(|s| s.fit.rect(g.id).is_none()));
                if folded && self.full.is_none() {
                    self.bring(v.id());
                }
            }
            None => self.rest(),
        }
    }

    /// Bring what the pins point to up to date, wherever they are.
    pub fn holds(&mut self, mut f: impl FnMut(&mut Hold)) {
        let a = &mut self.arrangements;
        for l in std::iter::once(&mut a.normal).chain(&mut a.debugging) {
            l.panes_mut().for_each(|p| f(&mut p.hold));
        }
    }

    /// The panes that are pinned, by what they are and show.
    pub fn pins(&mut self, mut f: impl FnMut(u64, View, &mut Hold)) {
        let a = &mut self.arrangements;
        for l in std::iter::once(&mut a.normal).chain(&mut a.debugging) {
            l.panes_mut().filter(|p| p.hold != Hold::Follow).for_each(|p| f(p.id, p.view, &mut p.hold));
        }
        self.moved = true;
    }

    /// Let the place where the program stands be seen: the code that follows it comes out from behind the tabs that were
    /// opened from it. The keyboard goes along only from a tab that this covers.
    pub fn uncover(&mut self) {
        let follows = |p: &Pane| p.hold == Hold::Follow && p.view.reads() && p.view != View::Bytes;
        let covered = |v: View| self.layout().groups().any(|(_, g)| g.here().any(|p| p.id == v.id()) && g.front(|_| true).is_some_and(|f| f.hold != Hold::Follow && f.view.reads()));
        // The view that one steps in, and if none was used yet any will do.
        let last = self.readers().find(|p| follows(p)).map(|p| p.view);
        let seen = self.layout().groups().any(|(_, g)| g.front(|_| true).is_some_and(follows));
        let view = last.filter(|v| covered(*v)).or_else(|| [View::Disassembly, View::Source, View::Pseudo].into_iter().find(|v| !seen && covered(*v)));
        let Some(view) = view else { return };
        let had = self.layout().find(view.id()).is_some_and(|(w, g)| self.focus.get(&w).is_some_and(|f| g.here().any(|p| p.id == *f)));
        self.layout_mut().show(view);
        if had {
            self.give(view.id());
        }
        self.moved = true;
    }

    /// Drop panes that are pinned to a file which is closed for good.
    pub fn forget(&mut self, gone: impl Fn(&Hold) -> bool) {
        self.release();
        self.arrangements.normal.forget(&gone);
        self.arrangements.debugging.iter_mut().for_each(|l| l.forget(&gone));
        self.moved = true;
    }

    fn desktop(&self, window: u64, p: Pos2) -> Pos2 {
        self.seen.get(&window).map_or(p, |s| pos2(s.origin.x + p.x * s.ppp, s.origin.y + p.y * s.ppp))
    }
}
