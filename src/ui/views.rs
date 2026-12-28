//! The app as the host of its panes: what each view draws, whose file and cursor it works with, and
//! where the keys go.
//!
//! The views know of one file with one cursor. A pinned pane has its own, which is lent to the file
//! while that pane draws or something it asked for is carried out: see [`App::lend`].
use super::{
    anim,
    app::App,
    assistant,
    chrome, classes,
    commands::{Cmd, NEEDS, NO_PROGRAM},
    debug::{self, Tab},
    dialogs::{self, Dialog},
    doc::{self, Action, DisasmState, Doc},
    dock, hexview,
    minimap, moving,
    panels::{self, Panel, symbols},
    panes::{self, DocRef, Hold, Host, Kind, Pane, Panes, Stay, Title, View},
    source, stage,
    theme::{self, medium},
    trail,
    widgets::*,
};
use crate::{
    core::{buffer::Snapshot, inspect},
    dbg::{self, Status, live::Layout, moment::When},
    re::{
        smart::{Insight, Suggestion},
        types::Mark,
    },
};
use eframe::egui::{self, Context, Id, Key, PointerButton, Rect, Ui, UiBuilder, Vec2, ViewportId, pos2, vec2};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    sync::Arc,
};

/// Something to do with the panes as soon as they are not being drawn.
type Wish = Box<dyn FnOnce(&mut Panes, &mut App)>;

/// What the app remembers about its panes, besides where they are.
#[derive(Default)]
pub struct Views {
    /// Cursor and listing of each pinned pane that has its own.
    own: HashMap<u64, Own>,
    /// What is pointed at, as the last frame found it, and as this one does.
    lit: Lit,
    found: Lit,
    /// What was asked for while drawing, with the pane and the file it is about.
    asked: Vec<Asked>,
    /// Every grid of the last frame, and of this one.
    grids: Vec<Id>,
    drawn: Vec<Id>,
    /// Whether the panes are being drawn, and what waits for that to be over.
    out: bool,
    wishes: VecDeque<Wish>,
    /// Where the open palette or dialog was called from.
    asker: Option<(Pane, u64)>,
    /// The file that is lent stays the active one.
    keep: bool,
    /// The pane for which something is carried out just now.
    pub(super) asking: Option<Pane>,
    /// Whether the pseudocode can be seen. While the panes are drawn they cannot be asked.
    written: bool,
    /// Which views of each kind a toggle put away, the front one first.
    away: [Vec<View>; 4],
    /// Where each listing is, for its title.
    notes: HashMap<u64, String>,
    /// Whether the file map is shown, for the preferences.
    pub(super) map: bool,
    /// Whether a listing that follows was on screen in the last frame.
    listing: bool,
    /// Whether this frame drew the palette and dialogs already.
    overlaid: bool,
    /// The window with the keyboard, or that had it last.
    pub(super) front: u64,
    /// Whether a window of its own has the keyboard.
    pub(super) awake: bool,
    /// The pane that had the keyboard of each window in the last frame.
    had: HashMap<ViewportId, u64>,
    /// The width that the bytes of the active file need for eight columns.
    columns: f32,
}

/// An own place in a file.
struct Own {
    view: doc::View,
    disasm: DisasmState,
    edit: Option<(inspect::Kind, String)>,
    /// What the bytes at its cursor may be, once something asks.
    guesses: (Vec<Mark>, Option<(u64, u64, u64)>),
    /// Always empty: what there is to say is about the cursor of the file.
    insights: Vec<Insight>,
    /// What the offsets above are about, in the memory of a program.
    layout: Option<Arc<Layout>>,
    /// The file, and where the number at its cursor led last, for `Hold::Leads`.
    led: Option<(u64, u64)>,
    trail: trail::Here,
}

/// A range in a file, and an address whose name the pointer is on.
#[derive(Clone, Default, PartialEq)]
struct Lit {
    range: Option<(u64, Range<u64>)>,
    name: Option<(u64, u64)>,
}

struct Asked {
    pane: Pane,
    doc: u64,
    /// By something in the view, not by a key or the palette.
    clicked: bool,
    action: Action,
}

pub(super) fn hex_id() -> Id {
    panes::id("hex-view")
}
fn hex_right_id() -> Id {
    panes::id("hex-view-right")
}

impl View {
    pub fn panel(self) -> Option<Panel> {
        Panel::ALL.into_iter().find(|p| View::from(*p) == self)
    }

    /// The part of the debugger it is.
    pub fn tab(self) -> Option<Tab> {
        match self {
            // The text came between them.
            View::Variables => Some(Tab::Variables),
            _ => (self.kind() == Kind::Debug).then(|| Tab::ALL[self as usize - View::Registers as usize]),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            View::Bytes => "Bytes",
            View::Inspector => "Inspector",
            View::Disassembly => "Disassembly",
            View::Map => "File map",
            View::Source => "Source",
            View::Pseudo => "Pseudocode",
            View::Assistant => "Assistant",
            View::Classes => "Classes",
            _ => self.panel().map(Panel::label).or(self.tab().map(Tab::label)).unwrap_or_default(),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            View::Bytes => ph::BINARY,
            View::Inspector => ph::EYEGLASSES,
            View::Disassembly => ph::CODE,
            View::Map => ph::ROWS,
            View::Source => ph::FILE_CODE,
            View::Pseudo => ph::BRACKETS_CURLY,
            View::Assistant => ph::SPARKLE,
            View::Classes => ph::CUBE,
            _ => self.panel().map(Panel::icon).or(self.tab().map(Tab::icon)).unwrap_or_default(),
        }
    }
}

/// Views that are about one place, and not about a whole file.
fn of_place(v: View) -> bool {
    matches!(v, View::Bytes | View::Inspector | View::Disassembly | View::Source | View::Pseudo)
}

/// Where a pinned pane is to have its own place.
fn has_own(p: &Pane) -> bool {
    p.hold == Hold::Leads || p.hold != Hold::Follow && of_place(p.view)
}

impl Own {
    fn new(p: &Pane, doc: &mut Doc) -> Self {
        let len = doc.len();
        let listing = p.view == View::Disassembly;
        let now = if listing { doc.code() } else { doc.view.cursor };
        let at = if let Hold::Place(_, at) = p.hold { place(doc, at) } else { now };
        // Pinned just now it goes on exactly as it was.
        let mut view = doc.view.clone();
        if at != view.cursor {
            view.move_to(at, false, len);
            view.scroll = view.target;
        }
        let mut disasm = DisasmState { arch: doc.disasm.arch, thumb: doc.disasm.thumb, ..Default::default() };
        if at == now && listing {
            std::mem::swap(&mut disasm, &mut doc.disasm);
            // The one that follows is still where it was.
            doc.disasm.light = disasm.light.clone();
        }
        Self { view, disasm, edit: None, guesses: Default::default(), insights: vec![], layout: doc.live.as_ref().map(|l| l.layout.clone()), led: None, trail: Default::default() }
    }

    /// Go along with the number at the cursor of the file. Until that leads elsewhere, whoever looks
    /// around here is left alone.
    fn lead(&mut self, doc: &Doc) {
        let to = trail::leads(doc).map(|at| (doc.id, at));
        if to != self.led
            && let Some((_, at)) = to
        {
            self.view.jump(at..at + 1, false, doc.len(), 0.0);
            self.view.scroll = self.view.target;
        }
        self.led = to;
    }

    /// Swap this place with the one the file has now. Called again, that is undone.
    fn swap(&mut self, doc: &mut Doc) {
        // How the code is read is a property of the file.
        (self.disasm.arch, self.disasm.thumb) = (doc.disasm.arch, doc.disasm.thumb);
        std::mem::swap(&mut self.view, &mut doc.view);
        std::mem::swap(&mut self.disasm, &mut doc.disasm);
        std::mem::swap(&mut self.edit, &mut doc.inspect_edit);
        std::mem::swap(&mut self.guesses.0, &mut doc.guesses);
        std::mem::swap(&mut self.guesses.1, &mut doc.guesses_for);
        std::mem::swap(&mut self.insights, &mut doc.insights);
        std::mem::swap(&mut self.trail, &mut doc.trail.here);
    }

    /// Stay on the same address when the memory of the program is laid out anew, and within the file.
    fn settle(&mut self, doc: &Doc) {
        let len = doc.len();
        let now = doc.live.as_ref().map(|l| l.layout.clone());
        let v = &mut self.view;
        if let (Some(was), Some(now)) = (&self.layout, &now)
            && was != now
        {
            let to = |o: u64| was.address(o).and_then(|va| now.offset(va)).unwrap_or(o.min(len));
            let cols = v.cols.max(1);
            let row = (to(v.scroll.max(0.0) as u64 * cols) / cols) as f64;
            (v.cursor, v.anchor) = (to(v.cursor), v.anchor.map(to));
            v.target += row - v.scroll.floor();
            v.scroll = row + v.scroll.fract();
            self.disasm.light.map(to);
        }
        self.layout = now;
        v.within(len);
    }
}

/// The offset a pin points to: it keeps an address where the bytes are those of a program.
fn place(doc: &Doc, at: u64) -> u64 {
    doc.live.as_ref().map_or(Some(at), |l| l.layout.offset(at)).unwrap_or(0).min(doc.len())
}

fn doc_ref(d: &Doc) -> DocRef {
    DocRef { id: d.id, path: d.buffer.path.clone() }
}

fn is_of(h: &Hold, d: &Doc) -> bool {
    match h {
        Hold::Follow | Hold::Leads => false,
        Hold::File(r) | Hold::Place(r, _) => r.id == d.id || r.id == 0 && r.path.is_some() && r.path == d.buffer.path,
    }
}

/// Whether the user did something in a grid, so that commands are about what is there.
fn turned_to(grid: &egui::Response) -> bool {
    grid.clicked() || grid.secondary_clicked() || grid.drag_started()
}

/// Drawn at `rect`, and seen where `clip` lets it. The same id in every pane that follows.
pub(super) fn child(ui: &Ui, rect: Rect, clip: Rect, id: impl std::hash::Hash) -> Ui {
    let mut u = Ui::new(ui.ctx().clone(), panes::id(("child", egui::util::hash(id))), UiBuilder::new().layer_id(ui.layer_id()).max_rect(rect));
    u.set_clip_rect(clip.intersect(ui.clip_rect()));
    u
}

// ---------------------------------------------------------------- Files and places

impl App {
    /// Take the panes out of the app, so that it can be their host.
    pub(super) fn with_panes<R>(&mut self, f: impl FnOnce(&mut Panes, &mut App) -> R) -> R {
        let mut p = std::mem::take(&mut self.panes);
        self.views.out = true;
        let r = f(&mut p, self);
        while let Some(w) = self.views.wishes.pop_front() {
            w(&mut p, self);
        }
        self.views.out = false;
        self.panes = p;
        r
    }

    /// Do something with the panes: now, or as soon as they are drawn.
    pub(super) fn arrange(&mut self, f: impl FnOnce(&mut Panes, &mut App) + 'static) {
        if self.views.out { self.views.wishes.push_back(Box::new(f)) } else { self.with_panes(f) }
    }

    /// The file a pane shows, if that is open.
    pub(super) fn file_of(&self, p: &Pane) -> Option<u64> {
        // So that drawing, keys and commands are all about the same one.
        if p.view == View::Classes {
            return classes::subject(self);
        }
        if matches!(p.hold, Hold::Follow | Hold::Leads) { self.doc() } else { self.docs.iter().find(|d| is_of(&p.hold, d)) }.map(|d| d.id)
    }

    fn at(&self, id: u64) -> Option<usize> {
        self.docs.iter().position(|d| d.id == id)
    }

    /// While `f` runs the file `id` is the active one, with the cursor and the listing of pane `p` if that
    /// has its own. Nothing happens if the file is gone.
    pub(super) fn lend<R>(&mut self, p: &Pane, id: u64, f: impl FnOnce(&mut App) -> R) -> Option<R> {
        let i = self.at(id)?;
        let was = self.doc().map(|d| d.id).filter(|was| *was != id);
        self.active = i;
        let own = has_own(p);
        if own {
            let mut o = self.views.own.remove(&p.id).unwrap_or_else(|| Own::new(p, &mut self.docs[i]));
            o.settle(&self.docs[i]);
            if p.hold == Hold::Leads {
                o.lead(&self.docs[i]);
            }
            o.swap(&mut self.docs[i]);
            self.views.own.insert(p.id, o);
        }
        let before = self.docs[i].newest().0;
        let kept = std::mem::take(&mut self.views.keep);
        let r = f(self);
        let mut keep = std::mem::replace(&mut self.views.keep, kept);
        let at = self.at(id);
        if let Some(i) = at {
            if own {
                if let Some(mut o) = self.views.own.remove(&p.id) {
                    let d = &mut self.docs[i];
                    o.swap(d);
                    d.view.within(d.buffer.len());
                    self.views.own.insert(p.id, o);
                }
            } else {
                // The cursor went somewhere in a file whose bytes cannot be seen, so show them.
                keep |= self.docs[i].newest().0 != before;
            }
        }
        // Whatever else `f` made the active file stays so.
        if !keep
            && at.is_none_or(|i| i == self.active)
            && let Some(i) = was.and_then(|w| self.at(w))
        {
            self.active = i;
        }
        Some(r)
    }

    /// The file that is lent becomes the active one, since a view that follows is to show something of it.
    pub(super) fn keep(&mut self) {
        self.views.keep = true;
    }

    /// Open a position of the active file in a pane of its own, as the tab after the one that asks or `beside` it: code
    /// as that one shows it, or for a list as it was read last, and anything else as bytes. A function that has a tab
    /// already is not opened again.
    pub(super) fn open_tab(&mut self, at: u64, beside: bool) {
        let from = self.views.asking.clone().or_else(|| self.panes.focused().cloned()).unwrap_or_else(|| follower(View::Bytes));
        let Some(id) = self.doc().map(|d| d.id) else { return };
        self.arrange(move |p, app| {
            let Some(d) = app.docs.iter().find(|d| d.id == id) else { return };
            let view = match from.view {
                _ if d.image.is_none() || !d.runs(at) => View::Bytes,
                // An address among the bytes leads to code, which nobody wants to read as bytes.
                View::Bytes if !d.focus().contains(&at) => View::Disassembly,
                View::Bytes => View::Bytes,
                v if v.reads() => v,
                _ => p.code_view().unwrap_or(View::Disassembly),
            };
            // Of what there is no text there is still the code.
            let view = if view == View::Source && !d.va(at).is_some_and(|va| source::has_text(d, va)) { View::Disassembly } else { view };
            let same = |q: &&Pane| q.view == view && q.id != from.id && matches!(q.hold, Hold::Place(..)) && is_of(&q.hold, d) && app.stands_at(q, d, at);
            let there = p.layout().groups().flat_map(|(_, g)| g.here()).find(same).map(|q| q.id);
            // As a tab it belongs to the other code, so that the bytes it came from stay in sight.
            let code = from.view == View::Bytes && view != View::Bytes && !beside && p.layout().pane(view.id()).is_some_and(|q| q.stay == Stay::Here);
            let asks = if code { view.id() } else { from.id };
            match there {
                Some(there) => p.go_to(there),
                None => p.open_tab(asks, view, Hold::Place(doc_ref(d), d.live.as_ref().and_then(|l| l.layout.address(at)).unwrap_or(at)), beside),
            }
        });
    }

    /// Whether a pinned pane shows this place, or is somewhere in the function that begins there.
    fn stands_at(&self, p: &Pane, d: &Doc, at: u64) -> bool {
        let Hold::Place(_, held) = p.hold else { return false };
        let now = place(d, self.now_at(p.id, p.view).unwrap_or(held));
        let name = |at: u64| d.image.as_ref()?.locate(d.va(at)?);
        now == at || p.view != View::Bytes && name(at).is_some_and(|n| !n.contains('+') && name(now).is_some_and(|m| m.split('+').next() == Some(&n)))
    }

    /// Where a pinned pane is now, which is not where it was opened once one has gone on in it. As `Hold::Place` has it,
    /// so in a program that is an address: behind another tab nobody has told it yet that the memory is laid out anew.
    pub(super) fn now_at(&self, pane: u64, view: View) -> Option<u64> {
        let o = self.views.own.get(&pane)?;
        let grid = o.view.cursor;
        let at = if view == View::Disassembly { o.disasm.light.apart(grid).unwrap_or(grid) } else { grid };
        Some(o.layout.as_ref().map_or(Some(at), |l| l.address(at)).unwrap_or(at))
    }

    /// A pinned pane begins at the place that it is held at now.
    pub(super) fn forget_place(&mut self, pane: u64) {
        self.views.own.remove(&pane);
        self.views.notes.remove(&pane);
    }

    /// Carry a command out at a place of the active file, wherever the cursor is.
    pub(super) fn run_at(&mut self, ctx: &Context, at: u64, cmd: Cmd) {
        let Some(d) = self.doc() else { return };
        let (id, held) = (d.id, d.live.as_ref().and_then(|l| l.layout.address(at)).unwrap_or(at));
        let p = Pane { id: u64::MAX, hold: Hold::Place(doc_ref(d), held), ..follower(View::Bytes) };
        self.views.own.remove(&p.id);
        self.lend(&p, id, |app| app.act(ctx, Action::Run(cmd)));
        self.views.own.remove(&p.id);
    }

    /// Where something that goes somewhere leads: a position in the file that is active then.
    fn landing(&mut self, action: &Action) -> Option<u64> {
        let va = match action {
            Action::Goto(at) | Action::Apply(Suggestion::Goto(at)) => return Some(*at),
            Action::Select(r) | Action::Apply(Suggestion::Select(r)) => return Some(r.start),
            Action::GotoAddress(va) => *va,
            _ => return None,
        };
        let (i, at) = self.find_address(va)?;
        self.active = i;
        Some(at)
    }

    /// Bring what the pins say about files up to date, and forget the places of panes that are gone.
    pub(super) fn tend_panes(&mut self, ctx: &Context) {
        classes::tend(self, ctx);
        self.docs.iter_mut().for_each(moving::tend);
        let docs = &self.docs;
        self.panes.holds(|h| {
            if let Some(d) = docs.iter().find(|d| is_of(h, d))
                && let Hold::File(r) | Hold::Place(r, _) = h
                && (r.id != d.id || r.path != d.buffer.path)
            {
                *r = doc_ref(d);
            }
        });
        let a = &self.panes.arrangements;
        let there = |id: &u64| a.normal.pane(*id).is_some() || a.debugging.as_ref().is_some_and(|l| l.pane(*id).is_some());
        self.views.own.retain(|id, _| there(id));
        self.views.notes.retain(|id, _| there(id));
        self.views.map = self.panes.layout().follower(View::Map).is_some_and(|p| p.stay != Stay::Shut);
        (self.views.found, self.views.overlaid) = (Lit::default(), false);
    }

    /// Whether anything can stand in the panes now.
    pub(super) fn has_panes(&self) -> bool {
        !self.docs.is_empty() || self.debug.shows()
    }

    /// The pane that the keys of a window go to, and the file they are about.
    pub(super) fn aim(&self, p: Option<&Pane>) -> Option<(Pane, u64)> {
        p.map(|p| (p.clone(), self.file_of(p).or(self.doc().map(|d| d.id)).unwrap_or(0)))
    }

    /// The address whose name is pointed at in the active file.
    pub(super) fn hot_name(&self) -> Option<u64> {
        self.views.lit.name.filter(|n| self.doc().is_some_and(|d| d.id == n.0)).map(|n| n.1)
    }

    /// Whom giving a name and finding references are about: what is pointed at, else what the cursor is on.
    pub(super) fn subject(&self) -> Option<u64> {
        self.hot_name().or_else(|| self.doc()?.subject())
    }
}

// ---------------------------------------------------------------- Carrying out

/// These are about the app or its active file, whichever pane has the keyboard.
fn whole(a: &Action) -> bool {
    use Action::*;
    matches!(
        a,
        Activate(_)
            | CloseTab(_)
            | CompareWith(_)
            | Open(_)
            | PullOut(_)
            | Panes(_)
            | Layout(_)
            | Unsave(_)
            | SymbolFolders(_)
            | Shown(..)
            | Look(_)
            | Run(Cmd::NextTab
                | Cmd::PrevTab
                | Cmd::Compare
                | Cmd::EndCompare
                | Cmd::NextDiff
                | Cmd::PrevDiff
                | Cmd::Show(_)
                | Cmd::ToggleLeft
                | Cmd::ToggleRight
                | Cmd::ToggleDebugPanel
                | Cmd::FocusDebugPanel
                | Cmd::LookBack
                | Cmd::LookAhead)
    )
}

/// These only say where to look.
fn jump(a: &Action) -> bool {
    matches!(
        a,
        Action::Goto(_)
            | Action::Select(_)
            | Action::GotoAddress(_)
            | Action::GotoSpot(..)
            | Action::Apply(Suggestion::Goto(_) | Suggestion::Select(_))
            | Action::Run(Cmd::ShowNext)
    ) || matches!(a, Action::Trail(h) if h.moves())
}

/// The same gestures for everything that goes somewhere: with the middle button or Shift+Enter it opens in a tab, and
/// with Ctrl+Enter beside. Lists and the palette need only do what a click or Enter does.
fn apart(ctx: &Context, actions: &mut [Action]) {
    let (middle, tab, beside) = ctx.input(|i| {
        let enter = i.key_down(Key::Enter);
        (i.pointer.button_released(PointerButton::Middle), enter && i.modifiers.shift, enter && i.modifiers.command)
    });
    if middle || tab || beside {
        for a in actions.iter_mut().filter(|a| jump(a) && !matches!(a, Action::Run(_) | Action::Trail(_))) {
            *a = Action::Apart(Box::new(std::mem::replace(a, Action::Toast(String::new()))), beside);
        }
    }
}

impl App {
    /// Whether the active file is at code of a program now.
    pub(super) fn at_code(&self) -> bool {
        self.doc().is_some_and(|d| d.image.is_some() && d.runs(d.newest().0))
    }

    /// Ask for something on behalf of the pane that has the keyboard in a window.
    pub(super) fn ask_for(&mut self, p: Option<&Pane>, actions: Vec<Action>) {
        // Before there is any file or pane they still belong somewhere.
        let (pane, doc) = self.aim(p).unwrap_or_else(|| (follower(View::Bytes), self.doc().map_or(0, |d| d.id)));
        self.views.asked.extend(actions.into_iter().map(|action| Asked { pane: pane.clone(), doc, clicked: false, action }));
    }

    /// Do all that was asked for, each with the file and the cursor of the pane it came from.
    pub(super) fn carry_out(&mut self, ctx: &Context) {
        let asked = std::mem::take(&mut self.views.asked);
        if asked.is_empty() {
            return;
        }
        self.actions = asked.iter().map(|a| a.action.clone()).collect();
        let mut opened = None;
        for mut a in asked {
            // What follows the opening of a file is about that one.
            if let Some((from, to)) = opened && a.doc == from {
                a.doc = to;
            }
            let quiet = !self.overlay();
            let from = (a.pane.clone(), a.doc);
            let opens = matches!(a.action, Action::Open(_));
            self.one(ctx, a);
            if opens {
                opened = self.doc().map(|d| (from.1, d.id));
            }
            if quiet && self.overlay() {
                self.views.asker = Some(from);
            }
        }
        ctx.request_repaint();
    }

    fn one(&mut self, ctx: &Context, asked: Asked) {
        self.views.asking = Some(asked.pane.clone());
        self.one_of(ctx, asked);
        self.views.asking = None;
    }

    fn one_of(&mut self, ctx: &Context, Asked { pane, doc, clicked, action }: Asked) {
        // In a pane of its own, if the place can be found. Else at least it is gone to.
        let action = match action {
            Action::Apart(to, beside) => {
                self.active = self.at(doc).unwrap_or(self.active);
                match self.landing(&to) {
                    Some(at) => return self.open_tab(at, beside),
                    None => *to,
                }
            }
            a => a,
        };
        // To the other view of the same code: from a pane with a place of its own those that follow come there.
        let action = match action {
            Action::Run(Cmd::Pseudocode) if pane.view == View::Pseudo => Action::Reveal(View::Disassembly),
            a => a,
        };
        if has_own(&pane) && pane.view.reads() && matches!(action, Action::Run(Cmd::Pseudocode) | Action::Reveal(View::Source | View::Pseudo | View::Disassembly)) && self.at(doc).is_some() {
            let there = self.lend(&pane, doc, |app| app.doc().map(|d| d.newest().0)).flatten();
            self.active = self.at(doc).unwrap_or(self.active);
            if let Some((d, at)) = self.doc_mut().zip(there).filter(|(d, at)| d.newest().0 != *at) {
                d.read_at(at);
            }
            return self.act(ctx, action);
        }
        // The panes that follow go there, unless the pane has a cursor of its own that was meant.
        let follow = jump(&action) && !(has_own(&pane) && (!clicked || pane.view.reads()));
        if whole(&action) || self.at(doc).is_none() {
            self.act(ctx, action);
        } else if follow {
            self.active = self.at(doc).unwrap_or(self.active);
            let next = matches!(action, Action::Run(Cmd::ShowNext));
            self.act(ctx, action);
            // The same click may have opened a field.
            let field = ctx.memory(|m| m.focused()).is_some_and(|f| !self.is_grid(f));
            let code = self.at_code();
            // Whoever is in the code goes on reading there, and whoever came from a list where they read last.
            self.arrange(move |p, _| {
                let stays = pane.view.reads() && pane.hold == Hold::Follow && (code || next || pane.view == View::Bytes || p.is_open(View::Bytes));
                if !field && !stays {
                    p.resume(code || next);
                }
            });
        } else {
            self.lend(&pane, doc, |app| {
                // In a text some keys mean something else, and in a list they are about the chosen row.
                let text = matches!(pane.view, View::Source | View::Pseudo) && matches!(action, Action::Run(cmd) if source::does(app, ctx, &pane, cmd));
                let row = matches!(action, Action::Run(cmd) if symbols::does(app, ctx, pane.view, cmd));
                let class = matches!(action, Action::Run(cmd) if classes::does(app, ctx, &pane, cmd));
                if !text && !row && !class {
                    app.act(ctx, action);
                }
            });
        }
    }

    /// Whether something is open that takes all keys.
    pub(super) fn overlay(&self) -> bool {
        self.dialog.is_some() || self.palette.open || self.debug.start.is_some() || self.assistant.setup.is_some() || self.classes.share.is_some()
    }

    /// Whether `f` has the keyboard only as long as nothing else wants it.
    pub(super) fn is_grid(&self, f: Id) -> bool {
        self.views.grids.contains(&f)
    }

    /// The grid holds the keyboard whenever its pane does and nothing else wants it. A pane that came to
    /// have it by a command takes it from the field that had it.
    pub(super) fn hold_grid(&mut self, ctx: &Context, pane: Option<&Pane>) {
        let wanted = pane.filter(|p| matches!(p.view, View::Bytes | View::Source | View::Pseudo | View::Disassembly) && !self.overlay() && self.file_of(p).is_some());
        let id = |p: &Pane| match p.view {
            View::Bytes => hex_id(),
            View::Disassembly => dock::listing_id(),
            v => source::text_id(v),
        };
        let (left, right) = (wanted.map(|p| panes::salted(p, || id(p))), wanted.map(|p| panes::salted(p, hex_right_id)));
        let came = !self.overlay() && self.views.had.insert(ctx.viewport_id(), pane.map_or(0, |p| p.id)) != pane.map(|p| p.id);
        ctx.memory_mut(|m| match m.focused() {
            Some(f) if left == Some(f) || right == Some(f) && self.pair().is_some() => {}
            Some(f) if !self.is_grid(f) && !(came && left.is_some()) => {}
            now => match (left, now) {
                (Some(id), _) => m.request_focus(id),
                (None, Some(f)) => m.surrender_focus(f),
                _ => {}
            },
        });
    }

    /// The palette, the dialogs and the messages, in the window that has the keyboard.
    pub(super) fn overlays(&mut self, ctx: &Context, bottom: f32, center: f32) {
        if std::mem::replace(&mut self.views.overlaid, true) {
            return;
        }
        let from = self.views.asker.clone().filter(|_| self.overlay());
        // Without the file it was about there is nothing left to ask.
        if from.as_ref().is_some_and(|f| f.1 != 0 && self.at(f.1).is_none()) {
            self.palette.open = false;
            self.dialog.take_if(|d| !matches!(d, Dialog::Preferences | Dialog::Shortcuts | Dialog::ConfirmQuit { .. } | Dialog::ConfirmClose { .. }));
            self.views.asker = None;
        }
        let from = from.filter(|f| self.at(f.1).is_some());
        let mut actions = match &from {
            Some((p, id)) => self.lend(p, *id, |app| app.draw_overlays(ctx)).unwrap_or_default(),
            None => self.draw_overlays(ctx),
        };
        apart(ctx, &mut actions);
        let (pane, doc) = from.unwrap_or_else(|| (follower(View::Bytes), self.doc().map_or(0, |d| d.id)));
        self.views.asked.extend(actions.drain(..).map(|action| Asked { pane: pane.clone(), doc, clicked: false, action }));
        assistant::bubble::show(self, ctx, bottom);
        chrome::toasts(ctx, &mut self.toasts, bottom, center);
    }

    fn draw_overlays(&mut self, ctx: &Context) -> Vec<Action> {
        let mut actions = vec![];
        if self.palette.open && let Some(d) = self.docs.get_mut(self.active) {
            d.guess();
        }
        if self.palette.wants_strings() && let Some(d) = self.docs.get_mut(self.active) {
            d.start_strings_calmly(ctx);
        }
        self.palette.in_text = self.source.last;
        self.palette.in_code = self.panes.focused().is_some_and(|p| p.view == View::Disassembly);
        self.palette.show(ctx, self.docs.get(self.active), &self.debug.look(), &mut actions);
        let status = self.presence.status();
        let answer = dialogs::show(ctx, &mut self.dialog, self.docs.get_mut(self.active), &mut self.settings, self.views.map, status, &mut actions);
        if let Some((d, a)) = answer {
            self.answer(ctx, d, a);
        }
        debug::start(ctx, &mut self.debug, &mut self.settings, &mut actions);
        assistant::setup(self, ctx);
        classes::overlays(self, ctx, &mut actions);
        actions
    }

    /// What is pointed at in any view, as a range of the active file.
    pub fn lit(&self) -> Option<&Range<u64>> {
        self.views.lit.range.as_ref().filter(|l| self.doc().is_some_and(|d| d.id == l.0)).map(|l| &l.1)
    }

    /// Cursor and scroll position of a pinned pane that has its own.
    pub fn view_of(&self, pane: u64) -> Option<&doc::View> {
        self.views.own.get(&pane).map(|o| &o.view)
    }
}

/// The pane of a view that follows, wherever that is.
pub(super) fn follower(view: View) -> Pane {
    Pane { id: view.id(), view, zoom: 1.0, hold: Hold::Follow, stay: Stay::Here }
}

// ---------------------------------------------------------------- Showing and putting away

/// Whether a view of the program has something to show, or what stands in the way. Without the debugger there are
/// no registers, no calls, and nothing that would stop.
pub(super) fn of_program(view: View, now: Option<&dbg::View>) -> Result<(), &'static str> {
    match now.filter(|v| !matches!(v.status, Status::Failed(_))) {
        None => Err(NO_PROGRAM),
        Some(v) if v.looks && !matches!(view, View::Threads | View::Modules | View::Memory) => Err(if v.alive() { NEEDS } else { "The program was only looked at" }),
        Some(_) => Ok(()),
    }
}

impl App {
    /// Whether a view can be shown now, or why not. Asked for every pane, and by everybody who wants to bring one up.
    pub(super) fn may_show(&self, view: View) -> Result<(), &'static str> {
        match view.kind() {
            Kind::Debug if !self.debug.shows() => Err(NO_PROGRAM),
            Kind::Debug => of_program(view, self.debug.told.now()),
            _ if view == View::Assistant || self.file_of(&follower(view)).is_some() => Ok(()),
            _ => Err("Open a file first"),
        }
    }

    /// Bring a view up in its place and give it the keyboard, or say why there is nothing to see in it.
    pub(super) fn reveal(&mut self, view: View) {
        match self.may_show(view) {
            Ok(()) => self.arrange(move |p, _| p.reveal(view)),
            Err(why) => self.program.refused = Some(why),
        }
    }

    /// The button of a side panel.
    pub(super) fn toggle(&mut self, view: View) {
        self.arrange(move |p, app| {
            let was = p.is_open(view);
            if !was && let Err(why) = app.may_show(view) {
                app.program.refused = Some(why);
                return;
            }
            p.toggle(view);
            if view == View::Search
                && !was
                && let Some(d) = app.doc_mut()
            {
                d.search.focus = true;
            }
        });
    }

    /// Show or close one view and leave the keyboard where it is.
    pub(super) fn set_shown(&mut self, view: View, on: bool) {
        self.arrange(move |p, app| {
            p.edit(|l| if on { l.open(&[view]) } else { l.close(view.id()) });
            app.views.map = p.layout().follower(View::Map).is_some_and(|p| p.stay != Stay::Shut);
        });
    }

    /// The views that come and go together. The assistant and the classes have buttons of their own, and what cannot
    /// be shown now stays as it was left.
    fn together(&self, p: &Panes, kind: Kind) -> Vec<View> {
        let here = |v: &View| p.layout().find(v.id()).is_some_and(|f| f.0 == 0) && (kind != Kind::Debug || self.may_show(*v).is_ok());
        View::ALL.into_iter().filter(|v| v.kind() == kind && !matches!(v, View::Assistant | View::Classes)).filter(here).collect()
    }

    /// Whether `flip` would put any of them away.
    pub(super) fn is_shown(&self, kind: Kind) -> bool {
        self.together(&self.panes, kind).into_iter().any(|v| self.panes.is_open(v))
    }

    /// Put away the views of a kind that are in the main window, or bring those back.
    pub(super) fn flip(&mut self, kind: Kind) {
        self.arrange(move |p, app| {
            let l = p.layout();
            let mut all = app.together(p, kind);
            let here = |v: &View| l.follower(*v).is_some_and(|q| q.stay == Stay::Here);
            let front = all.iter().copied().find(|v| p.is_open(*v));
            if front.is_none()
                && let Some(folded) = all.iter().copied().find(here)
            {
                return p.reveal(folded);
            }
            match front {
                // For someone who only wanted a look, back into the edge.
                Some(v) if p.is_out(v) => p.toggle(v),
                Some(v) => {
                    all.retain(here);
                    all.sort_by_key(|x| *x != v);
                    p.edit(|l| all.iter().fold(false, |done, v| l.close(v.id()) || done));
                    app.views.away[kind as usize] = all;
                }
                None => {
                    let last = &app.views.away[kind as usize];
                    let usual = |v: &View| if last.is_empty() { (kind != Kind::Side || *v == View::Structure) && !matches!(v, View::Source | View::Pseudo) } else { last.contains(v) };
                    if all.iter().any(usual) {
                        all.retain(usual);
                    } else {
                        // Of a program that is only looked at, its memory says the most.
                        all.sort_by_key(|v| *v != View::Memory);
                        all.truncate(1);
                    }
                    all.sort_by_key(|v| last.first() != Some(v));
                    p.edit(|l| l.open(&all));
                }
            }
        });
    }

    /// Give the keyboard to the views of the program.
    pub(super) fn go_to_debugger(&mut self, ctx: &Context) {
        let ctx = ctx.clone();
        self.arrange(move |p, app| {
            let all = || View::ALL.into_iter().filter(|v| v.kind() == Kind::Debug && app.may_show(*v).is_ok());
            let here = |v: &View| p.layout().follower(*v).is_some_and(|q| q.stay == Stay::Here);
            let usual = [View::Registers, View::Memory].into_iter().find(|v| app.may_show(*v).is_ok());
            let Some(v) = all().find(|v| p.is_open(*v)).or_else(|| all().find(here)).or(usual) else { return };
            p.reveal(v);
            app.enter(&ctx, &follower(v));
        });
    }

    /// The bytes of a file are on their way out of the title bar.
    pub(super) fn pull_out(&mut self, i: usize) {
        let Some(d) = self.docs.get(i) else { return };
        let pane = Pane { hold: Hold::File(doc_ref(d)), ..follower(View::Bytes) };
        let title = self.title(&pane);
        self.arrange(move |p, _| p.lift_new(pane.view, pane.hold, title));
    }

    /// Everything between the rail and the status line.
    pub(super) fn body(&mut self, ui: &mut Ui, rect: Rect) {
        self.views.drawn.clear();
        self.views.written = self.panes.is_open(View::Pseudo);
        self.panes.interface = self.settings.interface;
        let mut area = rect;
        if self.docs.is_empty() {
            // Attaching can work before there is any document to show it beside.
            if self.debug.shows() {
                area.min.y = area.bottom() - 236.0_f32.min(area.height() / 2.0);
            } else {
                area.min.y = area.bottom();
            }
            let mut actions = vec![];
            let rect = rect.with_max_y(area.top());
            // Beside a program one works with, it stays calm.
            stage::room(ui, rect, if self.debug.shows() { stage::Room::Empty } else { stage::Room::Start });
            chrome::welcome(ui, rect, &self.settings, &mut actions);
            self.ask_for(None, actions);
        }
        if let Some(d) = self.doc() {
            let s = &self.settings;
            self.views.columns = hexview::least(ui, d, s.font_size, s.columns, s.show_va || d.live.is_some());
        }
        if self.has_panes() {
            // The listing that follows says so when it is drawn. Whichever file is active next has it as well.
            let active = self.doc().map(|d| d.id);
            self.docs.iter_mut().for_each(|d| d.disasm.light.drawn = false);
            self.with_panes(|p, app| p.show(ui, area, app));
            let drawn = self.docs.iter().any(|d| Some(d.id) == active && d.disasm.light.drawn);
            self.views.listing = drawn;
            self.docs.iter_mut().for_each(|d| d.disasm.light.drawn = drawn);
        } else {
            self.panes.idle(ui.ctx());
        }
        // The wheel may have changed it.
        self.settings.interface = self.panes.interface;
        self.views.grids = std::mem::take(&mut self.views.drawn);
        // The bytes may be drawn before what lights them up, so they learn of it in the next frame.
        if self.views.lit != self.views.found {
            self.views.lit = self.views.found.clone();
            ui.ctx().request_repaint();
        }
        self.light();
    }
}

// ---------------------------------------------------------------- Drawing

impl Host for App {
    fn title(&self, p: &Pane) -> Title {
        let name = p.view.label();
        let doc = self.file_of(p).and_then(|id| Some(&self.docs[self.at(id)?]));
        // What it is pinned to tells it from the others.
        let short = match (&p.hold, doc) {
            // One can go on from there, and then it is about another function. Where no code is, the address says more.
            (Hold::Place(..), Some(_)) if matches!(p.view, View::Pseudo | View::Source) && let Some(name) = source::function(self, p) => name,
            (Hold::Place(..), Some(_)) if p.view == View::Disassembly && let Some(note) = self.views.notes.get(&p.id).filter(|n| !n.is_empty() && !n.ends_with("(not code)") && *n != "outside any section") => note.clone(),
            (Hold::Place(_, at), Some(d)) => {
                let va = if d.live.is_some() { Some(*at) } else { d.va(*at) };
                va.and_then(|va| d.image.as_ref()?.locate(va)).unwrap_or_else(|| format!("{:X}", va.unwrap_or(*at)))
            }
            (Hold::File(_), Some(d)) => d.name.clone(),
            (Hold::Leads, _) => "where it leads".into(),
            _ => String::new(),
        };
        let text = match (&p.hold, doc) {
            (Hold::Place(..), Some(d)) if self.docs.len() > 1 => format!("{name}: {short}, {}", d.name),
            // Which of the two positions it is about, if both can be seen, and of which moment.
            _ if p.view == View::Inspector && short.is_empty() => match doc.filter(|_| self.views.listing).and_then(|d| d.newest().1) {
                None => name.into(),
                Some(true) => format!("{name}, code"),
                Some(false) => format!("{name}, data"),
            },
            _ if matches!(p.view, View::Registers | View::Variables) => match self.debug.told.moment.as_ref().filter(|m| m.when != When::Now) {
                None => name.into(),
                Some(m) => format!("{name}, {}", debug::ago(m)),
            },
            _ if short.is_empty() => name.into(),
            _ => format!("{name}: {short}"),
        };
        let count = p.view.tab().map_or(0, |t| debug::count(&self.debug, t));
        let detail = match p.view {
            View::Source | View::Pseudo => Some(source::title(self, p)).map(|t| t.strip_prefix(&format!("{short} · ")).map(String::from).unwrap_or(t)),
            // Where that is, as the place itself may have no name of its own.
            _ if p.hold == Hold::Leads => doc.and_then(trail::end),
            _ => None,
        };
        let detail = detail.or_else(|| self.views.notes.get(&p.id).filter(|n| **n != short).cloned()).unwrap_or_default();
        Title { icon: p.view.icon(), text, short, detail, count }
    }

    fn ready(&self, p: &Pane) -> bool {
        // One that is pinned has a file of its own.
        if p.view.kind() == Kind::Debug || p.view == View::Assistant { self.may_show(p.view).is_ok() } else { self.file_of(p).is_some() }
    }

    fn least(&self, v: View) -> Vec2 {
        match v.kind() {
            Kind::Bytes if v == View::Map => vec2(48.0, 80.0),
            // Two grids side by side need twice the room.
            Kind::Bytes if self.pair().is_some() => vec2(2.0 * self.views.columns, 120.0),
            Kind::Bytes => vec2(self.views.columns, 120.0),
            // A value with some of what it means.
            Kind::Debug if matches!(v, View::Registers | View::Stack | View::Variables) => vec2(255.0, 90.0),
            Kind::Debug => vec2(230.0, 90.0),
            Kind::Detail if matches!(v, View::Source | View::Pseudo | View::Assistant | View::Classes) => vec2(300.0, 110.0),
            _ => vec2(240.0, 110.0),
        }
    }

    fn narrow(&self, v: View) -> f32 {
        match v.kind() {
            // Zoomed in, fewer columns are better than half of them.
            Kind::Bytes if v != View::Map => if self.pair().is_some() { 720.0 } else { 360.0 },
            Kind::Debug => 206.0,
            Kind::Detail => 240.0,
            _ => self.least(v).x,
        }
    }

    fn bare(&self, v: View) -> Option<f32> {
        match v {
            View::Bytes => Some(hexview::HEADER),
            View::Map => Some(8.0),
            _ => None,
        }
    }

    fn own(&self, v: View) -> f32 {
        if v == View::Bytes { hexview::HEADING } else { 0.0 }
    }

    fn hold(&self, v: View) -> Hold {
        // The views of the program share the field a value is typed into, so there is one of each. And there is
        // one conversation. The classes have tabs instead, and one selection.
        let Some(d) = self.doc().filter(|_| v.kind() != Kind::Debug && !matches!(v, View::Assistant | View::Classes)) else { return Hold::Follow };
        if !of_place(v) {
            return Hold::File(doc_ref(d));
        }
        let at = if v.reads() && v != View::Bytes { d.code() } else { d.view.cursor };
        Hold::Place(doc_ref(d), d.live.as_ref().and_then(|l| l.layout.address(at)).unwrap_or(at))
    }

    fn tools(&mut self, ui: &mut Ui, rect: Rect, p: &mut Pane) -> f32 {
        if !matches!(p.view, View::Inspector | View::Disassembly | View::Source | View::Pseudo) {
            return rect.right();
        }
        let mut asked = vec![];
        let tools = |app: &mut App| match (p.view, &mut app.docs[app.active]) {
            (View::Inspector, d) => dock::inspector_tools(ui, rect, d),
            (View::Disassembly, d) => dock::disassembly_tools(ui, rect, d, &mut app.settings, app.views.written, &mut asked),
            _ => source::tools(app, ui, rect, p),
        };
        let left = self.file_of(p).and_then(|id| self.lend(p, id, tools));
        let doc = self.file_of(p).unwrap_or(0);
        self.views.asked.extend(asked.into_iter().map(|action| Asked { pane: p.clone(), doc, clicked: true, action }));
        left.unwrap_or(rect.right())
    }

    fn draw(&mut self, ui: &mut Ui, rect: Rect, p: &mut Pane) {
        let mut actions = vec![];
        if p.view == View::Assistant {
            let mut u = child(ui, rect, rect, p.view);
            assistant::draw(self, &mut u, rect, &mut actions);
        } else if let Some(tab) = p.view.tab() {
            let memory = self.docs.iter().find(|d| Some(d.id) == self.debug.memory_doc);
            // Its lists begin where the title does.
            debug::area(ui, rect.with_min_x(rect.left() + 6.0), tab, &mut self.debug, memory, &mut actions);
        } else if let Some(id) = self.file_of(p).filter(|_| p.view == View::Classes) {
            let mut u = child(ui, rect, rect, p.view);
            self.lend(p, id, |app| classes::show(app, &mut u, rect, &mut actions));
        } else if let Some(id) = self.file_of(p) {
            self.lend(p, id, |app| app.view(ui, rect, p, &mut actions));
        }
        // The views of code say themselves what the other button does.
        if !p.view.reads() {
            apart(ui.ctx(), &mut actions);
        }
        let doc = self.file_of(p).unwrap_or(0);
        self.views.asked.extend(actions.into_iter().map(|action| Asked { pane: p.clone(), doc, clicked: true, action }));
    }

    fn enter(&mut self, ctx: &Context, p: &Pane) {
        match p.view {
            View::Bytes => ctx.memory_mut(|m| m.request_focus(hex_id())),
            View::Source | View::Pseudo => ctx.memory_mut(|m| m.request_focus(source::text_id(p.view))),
            View::Disassembly => ctx.memory_mut(|m| m.request_focus(dock::listing_id())),
            View::Assistant => assistant::enter(self),
            View::Classes => classes::enter(self, ctx),
            View::Search => {
                if let Some(i) = self.file_of(p).and_then(|id| self.at(id)) {
                    self.docs[i].search.focus = true;
                }
            }
            // One types at once what to look for, and the arrows go through the list.
            View::Symbols => ctx.memory_mut(|m| m.request_focus(panes::id("symbol-filter"))),
            View::Strings => ctx.memory_mut(|m| m.request_focus(panes::id("string-filter"))),
            v => {
                if let Some(t) = v.tab() {
                    debug::enter(ctx, &self.debug, t);
                }
            }
        }
    }

    fn begin(&mut self, ctx: &Context, window: u64, pane: Option<&Pane>) -> bool {
        // The main window did this before anything was drawn.
        if window != 0 {
            if ctx.input(|i| i.focused) {
                (self.views.front, self.views.awake) = (window, true);
            }
            for f in ctx.input(|i| i.raw.dropped_files.clone()) {
                self.dropped(ctx, f.path());
            }
            let waiting = std::mem::take(&mut self.views.asked);
            self.keys(ctx, pane);
            self.views.asked = waiting;
        }
        !self.overlay()
    }

    fn finish(&mut self, ui: &mut Ui, window: u64) {
        if window == self.views.front {
            let r = ui.ctx().content_rect();
            self.overlays(ui.ctx(), r.bottom(), r.center().x);
        }
    }
}

impl App {
    /// The shortcuts of a window, and then who gets the rest of its keys.
    pub(super) fn keys(&mut self, ctx: &Context, pane: Option<&Pane>) {
        // F10 and F11 go by line for whoever is in the text, and by instruction for whoever is in the listing.
        match pane.map(|p| p.view) {
            Some(v @ (View::Source | View::Pseudo | View::Disassembly)) => self.source.turned_to(v),
            _ => {}
        }
        if pane.is_some() || !self.has_panes() {
            let mut actions = vec![];
            // Space looks at the other end, and has the keys for that while it is held.
            if let Some(p) = pane.filter(|p| p.view == View::Bytes && !self.overlay() && ctx.memory(|m| m.focused()).is_some_and(|f| self.is_grid(f)))
                && let Some(id) = self.file_of(p)
            {
                self.lend(p, id, |app| trail::keys(ctx, &mut app.docs[app.active], &mut actions));
            }
            self.shortcuts(ctx, &mut actions);
            self.ask_for(pane, actions);
        }
        // Before anything is drawn, so a key typed right after a shortcut that opens an overlay goes to
        // the overlay and never into the file.
        self.carry_out(ctx);
        self.hold_grid(ctx, pane);
    }

    /// One view of the active file. Only what it shows, without a title.
    fn view(&mut self, ui: &mut Ui, rect: Rect, p: &Pane, actions: &mut Vec<Action>) {
        let i = self.active;
        let follows = p.hold == Hold::Follow;
        if p.hold == Hold::Leads && self.views.own.get(&p.id).is_some_and(|o| o.led.is_none()) {
            text_at(ui, rect.min + vec2(16.0, 18.0), "Nothing at the cursor leads anywhere", theme::ui(12.0), theme::FAINT(), rect.width() - 32.0);
            return;
        }
        if p.view.kind() == Kind::Bytes {
            self.light();
            return if p.view == View::Bytes { self.bytes(ui, rect, follows, actions) } else { self.map(ui, rect, follows) };
        }

        let doc = &mut self.docs[i];
        let look = self.debug.look();
        let before = doc.view.cursor;
        (doc.view.highlight, doc.view.hot_name) = (None, None);
        match p.view {
            View::Source | View::Pseudo => {
                let mut u = child(ui, rect, rect, (p.view, doc.id));
                self.views.drawn.push(source::text_id(p.view));
                source::show(self, &mut u, p, actions);
            }
            View::Inspector | View::Disassembly => {
                let mut rect = rect.shrink2(vec2(8.0, 0.0));
                if p.view == View::Inspector {
                    // What a number without a type may mean goes below what its bytes are.
                    let ways = trail::ways_height(doc).min(rect.height() / 2.0);
                    if ways > 0.0 {
                        let (above, below) = rect.split_top_bottom_at_y(rect.bottom() - ways);
                        trail::ways(ui, below, doc, actions);
                        rect = above;
                    }
                }
                let mut u = child(ui, rect, rect, (p.view, doc.id));
                if p.view == View::Inspector {
                    // It has the bytes of the last stop, which step back once they are others by now.
                    let at = doc.newest().0;
                    let r = at..(at + 32).min(doc.len());
                    moving::tick(ui.ctx(), doc, &look, u.scope_id(), r.clone());
                    let stale = moving::bytes(doc, r.clone()) != doc.buffer.view().slice(r);
                    u.multiply_opacity(1.0 - 0.55 * anim::toggle(ui.ctx(), u.scope_id().with("stale"), stale, 0.25));
                    dock::inspector(&mut u, doc, &look, actions);
                } else {
                    self.views.drawn.push(dock::listing_id());
                    dock::disassembly(&mut u, doc, &look, &self.settings, actions);
                    let note = dock::whereabouts(doc);
                    // The title was drawn before the listing knew.
                    if self.views.notes.get(&p.id) != Some(&note) {
                        self.views.notes.insert(p.id, note);
                        ui.ctx().request_repaint();
                    }
                }
            }
            v => {
                let Some(panel) = v.panel() else { return };
                let mut u = child(ui, Rect::from_min_max(rect.min + vec2(8.0, 2.0), rect.max - vec2(8.0, 0.0)), rect, (v, doc.id));
                // Calling for the search field means the one that follows.
                let focus = !follows && std::mem::take(&mut doc.search.focus);
                panels::show(&mut u, panel, doc, &look, &mut self.settings, actions);
                doc.search.focus |= focus;
            }
        }
        let doc = &mut self.docs[i];
        if let Some(r) = doc.view.highlight.take() {
            self.views.found.range = Some((doc.id, r));
        }
        if let Some(va) = doc.view.hot_name.take() {
            self.views.found.name = Some((doc.id, va));
        }
        // Whoever moves the caret from a list goes on where they read last.
        let moved = follows && doc.view.cursor != before && !p.view.reads();
        if moved && ui.memory(|m| m.focused()).is_none_or(|f| self.is_grid(f)) {
            let code = self.at_code();
            self.arrange(move |p, _| p.resume(code));
        }
    }

    /// Tell every file which of its bytes light up.
    fn light(&mut self) {
        for d in &mut self.docs {
            d.view.highlight = self.views.lit.range.clone().filter(|l| l.0 == d.id).map(|l| l.1);
        }
    }

    /// The bytes of the active file, or of both that are compared.
    fn bytes(&mut self, ui: &mut Ui, mut rect: Rect, follows: bool, actions: &mut Vec<Action>) {
        let ctx = ui.ctx().clone();
        if self.docs[self.active].disk_warning {
            rect.min.y += self.disk_banner(ui, rect, actions);
        }
        let doc = &mut self.docs[self.active];
        let mut u = child(ui, rect, rect, "center");
        // A new file fades up instead of snapping in.
        u.multiply_opacity(anim::toggle(&ctx, Id::unique(("doc-in", doc.id)), true, 0.25));
        let ui = &mut u;

        let look = self.debug.look();
        let runs = look.now.is_some_and(|v| v.alive());
        let s = &self.settings;
        let live = doc.live.is_some();
        let opts = |id, against| hexview::Opts { font_size: s.font_size, colors: s.colors, columns: s.columns, show_va: s.show_va || live, structures: s.marked(), against, id };
        self.views.drawn.push(hex_id());
        let Some((l, r)) = self.pair().filter(|_| follows) else {
            let doc = &mut self.docs[self.active];
            let resp = hexview::show(ui, rect, doc, &look, &opts(hex_id(), None), actions);
            if turned_to(&resp) {
                doc.disasm.light.leave();
            }
            super::app::context_menu(&resp, doc, runs, actions);
            return;
        };

        // Two grids that move as one.
        self.views.drawn.push(hex_right_id());
        let snaps: [Snapshot; 2] = [self.docs[l].buffer.snapshot(), self.docs[r].buffer.snapshot()];
        let mid = rect.center().x.round();
        let title = 28.0;
        let mut lead = if ctx.memory(|m| m.has_focus(hex_right_id())) { r } else { l };
        for (i, id, x0, x1, other) in [(l, hex_id(), rect.left(), mid, 1), (r, hex_right_id(), mid, rect.right(), 0)] {
            let half = Rect::from_min_max(pos2(x0, rect.top() + title), pos2(x1, rect.bottom()));
            text_at(ui, pos2(x0 + 20.0, rect.top() + title / 2.0 + 2.0), &self.docs[i].name, medium(12.0), if i == lead { theme::TEXT() } else { theme::DIM() }, half.width() - 40.0);
            let before = self.docs[i].view.target;
            let mut u = child(ui, half, half, id);
            let mut own = vec![];
            let resp = hexview::show(&mut u, half, &mut self.docs[i], &look, &opts(id, Some(&snaps[other])), &mut own);
            if turned_to(&resp) {
                self.docs[i].disasm.light.leave();
            }
            super::app::context_menu(&resp, &mut self.docs[i], runs, &mut own);
            let doc = self.docs[i].id;
            self.views.asked.extend(own.into_iter().map(|action| Asked { pane: follower(View::Bytes), doc, clicked: true, action }));
            if resp.contains_pointer() && self.docs[i].view.target != before {
                lead = i;
            }
        }
        ui.painter().vline(mid, rect.y_range(), egui::Stroke::new(1.0, theme::LINE()));
        self.active = if ctx.memory(|m| m.has_focus(hex_right_id())) { r } else { l };
        let other = if lead == l { r } else { l };
        let (scroll, target, cursor, anchor) = {
            let v = &self.docs[lead].view;
            (v.scroll, v.target, v.cursor, v.anchor)
        };
        let len = self.docs[other].len();
        let v = &mut self.docs[other].view;
        (v.scroll, v.target) = (scroll, target);
        if lead == self.active {
            (v.cursor, v.anchor) = (cursor.min(len), anchor.map(|a| a.min(len)));
        }
    }

    fn map(&mut self, ui: &mut Ui, rect: Rect, follows: bool) {
        let look = self.debug.look();
        let pair = self.pair().filter(|_| follows);
        let i = pair.map_or(self.active, |p| p.0);
        let doc = &mut self.docs[i];
        let before = doc.view.target;
        match &self.compare {
            Some(c) if pair.is_some() => minimap::show(ui, rect, doc, &look, Some(&*c.diffs)),
            _ => {
                let differs = std::mem::take(&mut doc.differs);
                minimap::show(ui, rect, doc, &look, Some(&differs[..]).filter(|d| !d.is_empty()));
                doc.differs = differs;
            }
        }
        let (scroll, target) = (doc.view.scroll, doc.view.target);
        if target == before {
            return;
        }
        if let Some((_, r)) = pair {
            (self.docs[r].view.scroll, self.docs[r].view.target) = (scroll, target);
        } else if !follows {
            // The bytes that go along are those of this file.
            self.keep();
        }
    }

    fn disk_banner(&mut self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) -> f32 {
        let h = 40.0;
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), h));
        ui.painter().hline(bar.x_range(), bar.bottom(), egui::Stroke::new(1.0, theme::LINE()));
        let mut u = child(ui, bar.shrink2(vec2(16.0, 4.0)), bar, "disk");
        u.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if button(ui, "Ignore", Tone::Quiet).clicked() {
                self.docs[self.active].disk_warning = false;
                self.docs[self.active].buffer.accept_disk_state();
            }
            if button(ui, "Reload", Tone::Quiet).clicked() {
                actions.push(Action::Run(Cmd::Reload));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new("Another program changed this file").color(theme::WARN()));
            });
        });
        h
    }
}
