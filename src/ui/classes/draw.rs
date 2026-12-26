//! Draws the pane: tabs, the head, the rows and the foot.
//!
//! What is wanted from memory is asked of `Pages`, which reads it within a budget, so a row may say "…" for a
//! frame. While the program runs `Watch` looks after what is on screen, and at rest nothing is drawn at all.
use super::{
    commit, edit, guess, home,
    keys::{self, Do},
    memory::{Byte, Source, Spans},
    menu,
    model::{Act, Cell, Choice, For, Home, Key, Pane, Part},
    objects::{self, Finder, Gone, Why},
    rows::{self, Loose, Plan, Root, Row, Shown, Tree},
    subject, who,
};
use crate::{
    core::{
        ask::Mistake,
        jobs::{self, Job, Poll},
    },
    dbg::{Region, RegionKind, SharedMemory, View, moment::When},
    re::{
        heap,
        know::{Object, Project},
        source::{
            amend::{self, Class, Expect, Op, Over, Piece, What, Yours},
            holds::{Holds, NO_MEMORY, Thing},
        },
        types::{Kind, Prim, Type, Types, parse, read},
    },
    ui::{
        anim,
        app::App,
        commands::{Cmd, NEEDS, keys_for},
        debug::{
            describe,
            names::Eyes,
            panel::{cell, child, gap, hex, item, menu as row_menu, quiet, ring},
        },
        doc::{Action, Doc},
        look::{Look, Phase},
        moving,
        panels::types::caret,
        panes,
        session::Asking,
        source::values,
        theme::{self, *},
        themes::{Here, Plate},
        widgets::*,
    },
};
use eframe::egui::{
    Align, Align2, Color32, Context, CursorIcon, EventFilter, FontId, Id, Layout, Popup, PopupCloseBehavior, Pos2, Rect, Response, Role, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder,
    WidgetInfo, pos2,
    text::{CCursorRange, LayoutJob, TextFormat},
    vec2,
};
use std::{collections::{BTreeSet, HashMap, HashSet}, ops::Range, sync::Arc};

const ROW: f32 = 20.0;
const INDENT: f32 = 14.0;
const PAD: f32 = 10.0;
const GUTTER: f32 = 14.0;
/// Heights of the tabs, of the line with the class and its address, of that with the filter, of a remark.
const TABS: f32 = 30.0;
const HEAD: f32 = 26.0;
const TOOLS: f32 = 32.0;
const SAYS: f32 = 22.0;
const FOOT: f32 = 46.0;
/// The list of classes, and from which width on it is there.
const LIST: f32 = 180.0;
const WIDE: f32 = 700.0;
/// From which width on there is room for addresses, and for every way to read unknown bytes.
const ADDRESSES: f32 = 560.0;
const READINGS: f32 = 620.0;
/// The least room for what unknown bytes may be, and for each way to read them.
const HINT: f32 = 76.0;
const COLUMN: f32 = 88.0;
/// Seconds that a value shines, and until the same one may do so again.
const SHINE: f64 = 1.2;
const AGAIN: f64 = 1.0;
/// Bytes that one row is watched and compared for, at most, and all rows together.
const PART: u64 = 0x1000;
const WATCHED: u64 = 64 << 10;
/// Bytes of an object that are looked at for what changed, whether or not they are on screen.
const LOOKED: u64 = 2 << 20;
/// Seconds after which what bytes may be is worked out again while the program runs.
const HINTS: f32 = 2.1;
/// The most bytes shown below one `void *`.
const BLOCK: u64 = 1 << 20;
/// Times that memory is asked in one frame for what the answers before lead to.
const ROUNDS: usize = 4;
/// Classes of others that are listed.
const OTHERS: usize = 200;

/// Where something is typed that is no part of a row.
struct Typing {
    /// Of a new object, that is to be of this type.
    new: Option<String>,
    text: String,
    error: Option<Mistake>,
    /// The frame of the click that asked for it, which takes the keyboard from the field once more.
    since: Option<u64>,
}

impl Typing {
    fn new(ctx: &Context, new: Option<String>, text: String) -> Self {
        Self { new, text, error: None, since: Some(ctx.cumulative_frame_nr()) }
    }
}

/// What was read to say what some bytes may be. That is kept for a while, and is not read again each time.
struct Beyond {
    va: u64,
    bytes: Vec<u8>,
    ranges: Vec<Range<u64>>,
    /// The last frame that it was shown in.
    frame: u64,
}

/// How the rows of an object were left.
#[derive(Default)]
struct Left {
    open: HashSet<Key>,
    more: HashMap<Key, usize>,
    widths: HashMap<Key, u8>,
    focus: Option<Key>,
    anchor: Option<Key>,
    selected: BTreeSet<Key>,
    top: f32,
}

/// What is known of the place of an object, which takes a while.
#[derive(Default)]
struct Told {
    of: Option<(u64, u32, u64)>,
    job: Option<Job<guess::Facts>>,
    known: Option<guess::Facts>,
}

/// What the pane remembers from frame to frame, beside what the user did.
#[derive(Default)]
pub struct State {
    /// The object that is shown, by where it is kept, its tab, and how many there are.
    shown: Option<(Home, usize, Object, usize)>,
    /// By its address and its type, since a structure may begin with another one.
    left: HashMap<(Home, String, String), Left>,
    typing: Option<Typing>,
    /// The object whose tab gets another name, and what was typed of it.
    naming: Option<(Object, String)>,
    menu: Menu,
    finder: Finder,
    told: Told,
    /// Sizes of the blocks behind pointers that were just unfolded, with where each leads.
    sizes: HashMap<Key, (u64, Job<guess::Facts>)>,
    /// The memory that `Pane::watch` looks at.
    watched: Option<SharedMemory>,
    /// What the rows are that were drawn last, and the text that they have their names from.
    rows: Option<(u64, Arc<Yours>)>,
    /// The filter, and what it left of those rows.
    filtered: Option<(Filtered, Arc<[u32]>)>,
    /// What was read for this frame, and beyond that for what bytes may be, by the row and what is asked.
    through: Vec<Range<u64>>,
    beyond: HashMap<(Key, u8), Beyond>,
    /// What the watcher was told last, and `Pages::news` by then.
    looked: Spans,
    news: u64,
    /// There is more of it than can be looked at for changes.
    cut: bool,
    /// The last stop, the memory that a program has got since, and the one with the other.
    grown: Option<(Arc<View>, Arc<[Region]>, Arc<View>)>,
    /// Since when a row shines.
    shines: HashMap<Key, f64>,
    /// Widths of the columns, as far as any row needed them.
    columns: Columns,
    /// The row that had the focus in the last frame, and whether it had the keyboard, too.
    focus: Option<Key>,
    keys: bool,
    /// The keyboard goes back to the rows in the next frame, which has them all again.
    enters: bool,
    /// Offset and height of the rows on screen, and where they are to be scrolled to.
    top: f32,
    high: f32,
    jump: Option<f32>,
    /// What classes are looked for, and those of others that were found, by what was known then.
    search: String,
    others: Option<(String, u64, Vec<(Arc<str>, u32)>)>,
}

/// The text, since when, and what was known to have changed.
type Filtered = (String, Option<u64>, u64);

#[derive(Clone, Copy, Default, PartialEq)]
struct Columns {
    name: f32,
    ty: f32,
    comment: f32,
}

/// Everything that is looked at while drawing, none of which changes.
struct Seen<'a> {
    app: &'a App,
    doc: &'a Doc,
    look: Look<'a>,
    home: Home,
    project: &'a Project,
    yours: Arc<Yours>,
    /// The tab that is open.
    n: usize,
}

impl<'a> Seen<'a> {
    fn object(&self) -> Option<&'a Object> {
        self.project.objects.get(self.n)
    }
    fn live(&self) -> bool {
        self.doc.live.is_some()
    }
    fn running(&self) -> bool {
        self.live() && self.look.phase == Phase::Running
    }
    /// Where the bytes come from, if there are any.
    fn source(&self) -> Option<Source<'a>> {
        match self.look.moment {
            Some(m) if m.when == When::Now => Some(Source::Live(m)),
            Some(m) => Some(Source::Then(m)),
            None if self.live() => None,
            None => Some(Source::File { snap: self.doc.buffer.view(), image: self.doc.image.as_deref() }),
        }
    }
    /// Whether an object is one of this class.
    fn opened(&self, name: &str) -> usize {
        self.project.objects.iter().filter(|o| o.ty == name).count()
    }
}

/// What the type of an object comes to.
enum Kin {
    Nobody,
    Class(Arc<str>),
    /// Something else that has a size, such as `int` or `Player *[4]`.
    Other(Type),
    /// There is no such type any more.
    Gone,
}

fn kin(types: &Types, ty: &str) -> Kin {
    if ty.trim().is_empty() {
        return Kin::Nobody;
    }
    match parse::expr(ty, types) {
        Err(_) => Kin::Gone,
        Ok(t) => match types.strip(&t) {
            Type::Named(n) if types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_))) => Kin::Class(n.clone()),
            _ if types.size_of(&t) == 0 => Kin::Gone,
            _ => Kin::Other(t),
        },
    }
}

/// Something that is no class, shown as the only field of one.
fn alone(types: &Types, name: &str, ty: Type) -> Arc<Class> {
    const LOCKED: &str = "This belongs to no class";
    let size = types.size_of(&ty).min(u32::MAX as u64) as u32;
    let field = Piece { what: What::Field, offset: 0, size, ty, bits: None, name: "value".into(), comment: String::new(), decl: 0..0, inner: vec![], locked: None };
    Arc::new(Class { name: name.into(), size, align: 1, union: false, packed: false, range: 0..0, pieces: vec![field], locked: Some(LOCKED) })
}

/// Whether a menu that was opened in the pane has just closed.
#[derive(Default)]
struct Menu {
    open: bool,
    /// The last press was in the pane.
    here: bool,
    /// For how many frames after it is closed the keyboard may still be on its way out of it.
    after: u8,
    /// The rows get the keyboard back, unless what was chosen has led to another pane. Only `tend` can tell.
    back: bool,
}

impl Menu {
    fn closed(&mut self, ctx: &Context, pane: Rect, open: bool) -> bool {
        if !self.open && let Some(p) = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.any_pressed())) {
            self.here = pane.contains(p);
        }
        if open && !self.open {
            self.after = if self.here { 4 } else { 0 };
        }
        self.open = open;
        let closed = !open && self.after > 0;
        if closed {
            self.after -= 1;
            ctx.request_repaint();
        }
        closed
    }
}

/// Before anything is drawn, and after everything that was chosen in the last frame.
pub(super) fn tend(app: &mut App) {
    if std::mem::take(&mut app.classes.pane.rows.draw.menu.back) {
        app.classes.pane.entered |= app.panes.focused().is_some_and(|p| p.view == panes::View::Classes);
    }
}

/// Only reads the app. What is to change goes into `actions`.
pub(in crate::ui) fn show(app: &App, ui: &mut Ui, rect: Rect, s: &mut Pane, actions: &mut Vec<Action>) {
    s.watching = None;
    let mut st = std::mem::take(&mut s.rows.draw);
    (s.rows.plan, s.rows.of) = Default::default();
    content(app, ui, rect, s, &mut st, actions);
    s.entered = std::mem::take(&mut st.enters);
    s.rows.draw = st;
    // A click takes the keyboard from whoever has it. After a button or a word nobody would have it, although one
    // goes on with the same row, unless it has led somewhere else.
    let ctx = ui.ctx();
    let popup = Popup::is_any_open(ctx);
    // Nor does a menu that was opened here give it back, whether something was chosen there or not.
    let busy = s.editing.is_some() || s.rows.wants.is_some() || app.classes.share.is_some() || s.rows.draw.typing.is_some() || s.rows.draw.naming.is_some();
    let closed = s.rows.draw.menu.closed(ctx, rect, popup);
    if closed && !busy && ctx.memory(|m| m.focused().is_none()) {
        (s.rows.draw.menu.back, s.rows.draw.menu.after) = (true, 0);
    }
    let clicked = ctx.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p)));
    let stays = actions.iter().all(|a| matches!(a, Action::Class(a) if !matches!(a, Act::Show(_))));
    if clicked && stays && !popup && !closed && ctx.memory(|m| m.focused().is_none()) && let Some(k) = &s.focus {
        ctx.memory_mut(|m| m.request_focus(row_id(k)));
    }
}

fn content(app: &App, ui: &mut Ui, rect: Rect, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) {
    let doc = subject(app).and_then(|id| app.docs.iter().find(|d| d.id == id));
    let Some((doc, home)) = doc.and_then(|d| Some((d, home(app, d.id)?))) else {
        return quiet(ui, rect, "No class yet", "Open a file or start a program first");
    };
    let Some(project) = app.project_at(&home) else { return };
    let ctx = ui.ctx().clone();
    let types = &doc.know.types;
    let yours = written(&ctx, s, &home, &project, types);
    let n = s.tab.get(&home).copied().unwrap_or(0).min(project.objects.len().saturating_sub(1));
    let f = Seen { app, doc, look: objects::look(app, doc), home, project: &project, yours, n };
    let mut u = child(ui, rect, rect, "classes");
    let ui = &mut u;
    match s.rows.wants.take() {
        Some(rows::Wants::Object) => st.typing = None,
        Some(rows::Wants::Place(ty)) => {
            st.typing = Some(Typing::new(&ctx, Some(ty), String::new()));
            ctx.memory_mut(|m| m.request_focus(address_id()));
        }
        other => s.rows.wants = other,
    }
    turn(&f, s, st);
    let mut rect = rect;
    if rect.width() >= WIDE {
        let list = rect.with_max_x(rect.left() + LIST);
        ui.painter().vline(list.right() + 0.5, list.y_range(), Stroke::new(1.0, LINE()));
        let mut u = child(ui, list.shrink2(vec2(6.0, 6.0)), list, "classes-list");
        match choose(&mut u, &f, st, "classes-list-filter", true) {
            Some(Pick::Go(name)) => {
                // An object of it that is open is what one looks for here. Another click goes on to the next one.
                let mut open = (1..=project.objects.len()).map(|i| (n + i) % project.objects.len()).filter(|i| project.objects[*i].ty == name);
                let new = st.typing.as_ref().is_some_and(|t| t.new.is_some());
                match open.next().filter(|_| !new) {
                    Some(i) => bring(&f, s, st, i),
                    None => {
                        // None is open, so where one is comes next. What is shown stays what it is.
                        if !new {
                            st.typing = Some(Typing::new(&ctx, Some(String::new()), String::new()));
                        }
                        chosen(&ctx, &f, st, name, actions);
                    }
                }
            }
            Some(Pick::Change(name)) => chosen(&ctx, &f, st, name, actions),
            None => {}
        }
        rect.min.x = list.right() + 1.0;
    }
    let Some(o) = f.object() else { return nothing(ui, rect, &f, s, st, actions) };
    // The field of the empty pane goes away when an object comes, which may be long after it was asked for.
    st.enters |= st.typing.is_none() && ctx.memory(|m| m.has_focus(address_id()));
    tabs(ui, rect.with_max_y(rect.top() + TABS), &f, s, st, actions);
    let rect = rect.with_min_y(rect.top() + TABS);
    if st.typing.as_ref().is_some_and(|t| t.new.is_some()) {
        return another(ui, rect, &f, s, st, actions);
    }
    object(ui, rect, &f, o, s, st, actions);
}

/// What the user wrote. The text is the newest there is, and names and types follow it after a pause. A long one
/// is read aside, and until that is done the rows are those of the last one.
fn written(ctx: &Context, s: &mut Pane, home: &Home, project: &Project, types: &Types) -> Arc<Yours> {
    let is = |y: &Yours| y.is_of(&project.source, types);
    if let Some((of, job)) = s.reading.take().filter(|r| r.0 == *home && !s.yours.as_ref().is_some_and(|(h, y)| h == home && is(y))) {
        match job.poll() {
            Poll::Pending => s.reading = Some((of, job)),
            // There may be more letters by now, but it is newer than the last one.
            Poll::Ready(y) => s.yours = Some((of, Arc::new(y))),
            Poll::Failed => {}
        }
    }
    let last = s.yours.as_ref().filter(|(h, _)| h == home).map(|(_, y)| y.clone());
    let (known, ptr) = (|| amend::others(types), types.ptr());
    match last {
        Some(y) if !is(&y) && project.source.len() >= commit::INLINE => {
            if s.reading.is_none() {
                let (source, known) = (project.source.clone(), known());
                s.reading = Some((home.clone(), Job::spawn(Doc::wake(ctx), move |_| Yours::read(&source, &known, ptr))));
            }
            y
        }
        last => {
            let y = last.filter(|y| is(y)).unwrap_or_else(|| Arc::new(Yours::read(&project.source, &known(), ptr)));
            s.yours = Some((home.clone(), y.clone()));
            y
        }
    }
}

/// Another object is shown than in the last frame: put away what was unfolded, and bring back how that one
/// was left.
fn turn(f: &Seen, s: &mut Pane, st: &mut State) {
    let count = f.project.objects.len();
    let now = f.object().map(|o| (f.home.clone(), f.n, o.clone(), count));
    if st.shown == now {
        return;
    }
    let is = |a: &Object, b: &Object| (&a.at, &a.ty) == (&b.at, &b.ty);
    // Somebody has opened one meanwhile, which is what is to be seen now.
    let opened = now.as_ref().is_some_and(|x| st.shown.as_ref().is_none_or(|was| was.0 != x.0 || !is(&was.2, &x.2)));
    if let Some((home, n, o, many)) = st.shown.take() {
        // It is of another type, or its address was written in another way. It is the same one as before.
        let same = now.as_ref().is_some_and(|x| (&x.0, x.1, x.3) == (&home, n, many) && (x.2.at == o.at || !f.project.objects.iter().any(|x| x.at == o.at)));
        if same {
            st.shown = now;
            return;
        }
        let left = Left {
            open: std::mem::take(&mut s.open),
            more: std::mem::take(&mut s.more),
            widths: std::mem::take(&mut s.widths),
            focus: s.focus.take(),
            anchor: s.anchor.take(),
            selected: std::mem::take(&mut s.selected),
            top: st.top,
        };
        st.left.insert((home, o.at, o.ty), left);
        s.editing = None;
        s.since = None;
        s.filter.clear();
    }
    // It may be of another type since, unless there are two of them.
    let left = now.as_ref().and_then(|(home, _, o, _)| {
        let alone = f.project.objects.iter().filter(|x| x.at == o.at).count() < 2;
        let k = st.left.keys().filter(|k| (&k.0, &k.1) == (home, &o.at) && (alone || k.2 == o.ty)).max_by_key(|k| k.2 == o.ty)?.clone();
        st.left.remove(&k)
    });
    if let Some(l) = left {
        (s.open, s.more, s.widths, s.focus, s.anchor, s.selected) = (l.open, l.more, l.widths, l.focus, l.anchor, l.selected);
        st.jump = Some(l.top);
    } else {
        st.jump = Some(0.0);
    }
    st.focus = s.focus.clone();
    (st.columns, st.filtered, st.told, st.rows) = Default::default();
    st.sizes.clear();
    st.shines.clear();
    if st.typing.as_ref().is_some_and(|t| t.new.is_none() || opened) {
        st.typing = None;
    }
    st.shown = now;
}

// ---------------------------------------------------------------- Pieces

/// A field to type in, with nothing around it that would need more room than a line has.
#[expect(clippy::too_many_arguments)]
fn input(ui: &mut Ui, rect: Rect, id: Id, text: &mut String, hint: &str, glyph: &str, code: bool, error: Option<&Range<usize>>) -> Response {
    let focus = anim::toggle(ui.ctx(), id.with("focus"), ui.memory(|m| m.has_focus(id)), 0.15);
    world().plate(ui.painter(), Plate::Field { focus, error: error.is_some(), ground: BG() }, rect, 0.0, false);
    let mut x = rect.left() + 8.0;
    if !glyph.is_empty() {
        ui.painter().text(pos2(x, rect.center().y), Align2::LEFT_CENTER, glyph, icon(12.0), mix(FAINT(), LINK(), focus));
        x += 17.0;
    }
    let inner = Rect::from_min_max(pos2(x, rect.top()), pos2(rect.right() - 6.0, rect.bottom()));
    let font = if code { mono(11.5) } else { theme::ui(12.0) };
    let mut u = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    u.spacing_mut().interact_size.y = 0.0;
    let before = text.clone();
    let field = TextEdit::singleline(text).id(id).font(font.clone()).text_color(TEXT()).hint_text(eframe::egui::RichText::new(hint).color(FAINT()).font(font.clone()));
    let out = field.frame(eframe::egui::Frame::NONE).margin(eframe::egui::Margin::ZERO).align(Align2::LEFT_CENTER).desired_width(inner.width()).show(&mut u);
    // What cannot be read of it, as long as it is still the same.
    if let Some(r) = error.filter(|_| before == *text) {
        let edge = |at: usize| {
            let chars = text.char_indices().take_while(|c| c.0 < at).count();
            out.galley_pos.x + out.galley.pos_from_cursor(eframe::egui::text::CCursor::new(chars)).left()
        };
        let (a, b) = (edge(r.start), edge(r.end.max(r.start + 1)));
        ui.painter().with_clip_rect(inner).hline(a..=b.max(a + 5.0), rect.bottom() - 4.0, Stroke::new(1.5, ERROR()));
    }
    out.response.response
}

/// Put the keyboard into a field, with all that is in it selected.
fn begin(ctx: &Context, id: Id, text: &str) {
    let mut st = TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::select_all_str(text)));
    TextEdit::store_state(ctx, id, st);
    ctx.memory_mut(|m| m.request_focus(id));
}

/// A word that does something. Returns where it ends.
fn word(ui: &Ui, left: Pos2, id: Id, label: &str) -> (f32, bool) {
    let g = galley(ui, label, theme::ui(11.5), LINK(), f32::INFINITY);
    let r = Rect::from_min_size(pos2(left.x, left.y - g.size().y / 2.0), g.size());
    let resp = ui.interact(r.expand2(vec2(3.0, 2.0)), id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, label));
    ui.painter().galley(r.min, g, LINK());
    if resp.hovered() {
        ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, LINK()));
    }
    ring(ui, r.expand2(vec2(3.0, 1.0)), &resp);
    (r.right(), resp.clicked())
}

fn address_id() -> Id {
    panes::id("classes-address")
}
fn filter_id() -> Id {
    panes::id("classes-filter")
}
/// The row with this key, wherever it is.
pub fn row_id(k: &Key) -> Id {
    panes::id(("classes-row", &*k.0))
}

/// Read an address that was typed, and open what is there or move the object that is shown.
fn submit(f: &Seen, t: &mut Typing, actions: &mut Vec<Action>) -> bool {
    if t.text.trim().is_empty() {
        return true;
    }
    let mistake = |text: String| Some(Mistake { at: 0..t.text.len(), text });
    let asking = Asking::new(f.doc, &f.look);
    if let Err(e) = asking.read(&t.text) {
        t.error = Some(e);
        return false;
    }
    match (objects::lasting(f.app, f.doc, &t.text), &t.new) {
        (Err(e), _) => {
            t.error = mistake(e);
            return false;
        }
        (Ok(_), Some(ty)) => actions.push(Action::Class(Act::Open { at: t.text.trim().into(), ty: ty.clone() })),
        (Ok(new), None) => {
            if let Some(was) = f.object() {
                let now = Object { at: new.at, pid: new.pid, ..was.clone() };
                if now != *was {
                    actions.push(Action::Class(Act::Object { n: f.n, was: was.clone(), now: Some(now) }));
                }
            }
        }
    }
    true
}

/// The field for an address, and below it what is wrong with it. `true` once it is done with, and then the rows
/// get the keyboard unless somebody has clicked elsewhere.
fn address(ui: &mut Ui, rect: Rect, f: &Seen, st: &mut State, actions: &mut Vec<Action>) -> bool {
    let Some(t) = &mut st.typing else { return true };
    let was = t.text.clone();
    let resp = input(ui, rect, address_id(), &mut t.text, "Address, such as [game.exe+3010]", "", true, t.error.as_ref().map(|e| &e.at));
    resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Address of the object"));
    if t.text != was {
        t.error = None;
    }
    if submitted(ui, &resp) {
        if submit(f, t, actions) {
            st.enters = true;
            return true;
        }
        resp.request_focus();
        return false;
    }
    if !resp.has_focus() && t.since.is_some_and(|n| ui.ctx().cumulative_frame_nr() <= n + 1) {
        resp.request_focus();
        return false;
    }
    st.enters |= resp.lost_focus() && f.object().is_some() && ui.input(|i| i.key_pressed(eframe::egui::Key::Escape));
    resp.lost_focus()
}

// ---------------------------------------------------------------- Nothing open

/// Nothing is open: say how to begin, with the field for it.
fn nothing(ui: &mut Ui, rect: Rect, f: &Seen, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) {
    let new = st.typing.get_or_insert_with(|| Typing { new: Some(String::new()), text: String::new(), error: None, since: None });
    let ty = new.new.get_or_insert_default().clone();
    let (error, c) = (new.error.as_ref().map(|e| e.text.clone()), rect.center());
    let (title, body) = if ty.is_empty() { (if f.yours.names().next().is_none() { "No class yet" } else { "Nothing is open" }.to_string(), format!("Classes are your C types laid over memory. Press {} on an address, or type one here", keys_for(Cmd::ClassHere))) } else { (ty, "Type the address of one".to_string()) };
    // The field stands below the words, and both of them in the middle.
    quiet(ui, rect.translate(vec2(0.0, -20.0)), &title, &body);
    let high = ui.painter().layout(body, aside(12.0), FAINT(), rect.width() - 2.0 * PAD).size().y;
    let r = Rect::from_min_size(pos2(c.x - 140f32.min(rect.width() / 2.0 - PAD), c.y - 5.0 + high), vec2(280f32.min(rect.width() - 2.0 * PAD), 26.0));
    if s.entered {
        ui.memory_mut(|m| m.request_focus(address_id()));
    }
    if address(ui, r, f, st, actions) && !actions.is_empty() {
        st.typing = None;
    }
    if let Some(e) = error {
        said(ui, pos2(c.x, r.bottom() + 6.0), &e, rect.width() - 2.0 * PAD);
    }
}

/// A mistake, in the middle below its field.
fn said(ui: &Ui, top: Pos2, text: &str, width: f32) {
    let g = ui.painter().layout(text.into(), theme::ui(11.5), ERROR(), width);
    ui.painter().galley(pos2(top.x - g.size().x / 2.0, top.y), g, ERROR());
}

/// The tab of an object that has no address yet.
fn another(ui: &mut Ui, rect: Rect, f: &Seen, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) {
    if s.entered {
        ui.memory_mut(|m| m.request_focus(address_id()));
    }
    let t = st.typing.as_ref().unwrap();
    let (error, ty) = (t.error.as_ref().map(|e| e.text.clone()), t.new.clone().unwrap_or_default());
    let y = rect.top() + HEAD / 2.0;
    let x = picker(ui, pos2(rect.left() + PAD, y), &ty, "The class of the new object", f, st, actions) + 8.0;
    let field = Rect::from_min_max(pos2(x, y - 11.0), pos2(rect.right() - PAD, y + 11.0));
    let body = rect.with_min_y(rect.top() + HEAD);
    if address(ui, field, f, st, actions) && !Popup::is_any_open(ui.ctx()) {
        st.typing = None;
    }
    match error {
        Some(e) => _ = text_at(ui, pos2(rect.left() + PAD, body.top() + SAYS / 2.0), &e, theme::ui(11.5), ERROR(), rect.width() - 2.0 * PAD),
        None => quiet(ui, body, "Another object", "Type its address, such as rcx or [game.exe+3010]"),
    }
}

// ---------------------------------------------------------------- The list of classes

/// What was chosen among the classes.
enum Pick {
    /// To see an object of it.
    Go(String),
    /// The object that is typed or shown is to be one.
    Change(String),
}

/// Every class of the user, and with a filter those of others. `goes`: a click only leads somewhere, and what the
/// shown object is changes from the menu of a row.
fn choose(ui: &mut Ui, f: &Seen, st: &mut State, id: &str, goes: bool) -> Option<Pick> {
    let id = panes::id(id);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let resp = input(ui, r, id, &mut st.search, "Find a class", ph::MAGNIFYING_GLASS, false, None);
    resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Find a class"));
    ui.add_space(4.0);
    let text = st.search.trim().to_lowercase();
    let has = |n: &str| text.is_empty() || n.to_lowercase().contains(&text);
    if !text.is_empty() && st.others.as_ref().is_none_or(|o| (&o.0, o.1) != (&text, f.doc.revision)) {
        let all = f.yours.types().libs.iter().skip(1).flat_map(|l| &l.defs).filter(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_)) && has(&d.name));
        st.others = Some((text.clone(), f.doc.revision, all.take(OTHERS).map(|d| (d.name.clone(), d.size)).collect()));
    }
    let mine: Vec<(&str, u32)> = f.yours.names().filter(|n| has(n)).map(|n| (n, f.yours.types().get(n).map_or(0, |d| d.size))).collect();
    let others = st.others.as_ref().filter(|_| !text.is_empty()).map_or(&[][..], |o| &o.2);
    let heads = [!mine.is_empty() || others.is_empty(), !others.is_empty()].map(usize::from);
    let first = heads[0] + mine.len().max((mine.is_empty() && others.is_empty()) as usize);
    let mut out = None;
    let shown = f.object().map(|o| o.ty.as_str());
    ScrollArea::vertical().id_salt(id).auto_shrink([false, true]).show_rows(ui, 24.0, first + heads[1] + others.len(), |ui, range| {
        for i in range {
            let head = |ui: &mut Ui, text: &str| {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                text_at(ui, pos2(r.left() + 4.0, r.center().y + 1.0), text, medium(11.0), FAINT(), r.width());
            };
            let (name, size) = match i {
                0 if heads[0] > 0 => {
                    head(ui, "Yours");
                    continue;
                }
                i if i < first && mine.is_empty() => {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                    text_at(ui, pos2(r.left() + 4.0, r.center().y), if text.is_empty() { "No class yet" } else { "Nothing has that name" }, theme::ui(11.5), FAINT(), r.width());
                    continue;
                }
                i if i < first => mine[i - heads[0]],
                i if i == first => {
                    head(ui, "Others");
                    continue;
                }
                i => (&*others[i - first - 1].0, others[i - first - 1].1),
            };
            let (r, resp) = row(ui, 24.0, shown == Some(name));
            resp.widget_info(|| WidgetInfo::selected(Role::Button, true, shown == Some(name), format!("Class {name}")));
            let y = r.center().y;
            let left = text_right(ui, pos2(r.right() - 5.0, y), &format!("0x{size:X}"), mono(10.5), FAINT());
            let open = f.opened(name);
            let left = if open > 0 { text_right(ui, pos2(left - 7.0, y), &format!("{open} open"), theme::ui(10.5), FAINT()) } else { left };
            text_at(ui, pos2(r.left() + 6.0, y), name, theme::ui(12.0), mix(DIM(), TEXT(), 0.7), left - r.left() - 12.0);
            let new = st.typing.as_ref().is_some_and(|t| t.new.is_some());
            let does = match open {
                _ if new => "\nClick to open one of these",
                n if goes && n > (shown == Some(name)) as usize => "\nClick to go to its object",
                _ if shown.is_none() || shown == Some(name) => "",
                _ if goes => "\nClick to type where one is",
                _ => "\nClick to show this object as one",
            };
            if goes && !new && shown.is_some_and(|s| s != name) {
                row_menu(&resp, |ui| {
                    if item(ui, ph::SHAPES, "Show this object as one", "", None) {
                        out = Some(Pick::Change(name.to_string()));
                    }
                });
            }
            if resp.on_hover_text(format!("{name}, {}{does}", plural(size as u64, "byte", "bytes"))).clicked() {
                out = Some(if goes { Pick::Go(name.to_string()) } else { Pick::Change(name.to_string()) });
            }
        }
    });
    out
}

/// A class was chosen: for the object that is being typed, else for the one that is shown.
fn chosen(ctx: &Context, f: &Seen, st: &mut State, name: String, actions: &mut Vec<Action>) {
    if let Some(t) = st.typing.as_mut().filter(|t| t.new.is_some()) {
        // The click takes the keyboard from the field once more.
        (t.new, t.since) = (Some(name), Some(ctx.cumulative_frame_nr()));
        return ctx.memory_mut(|m| m.request_focus(address_id()));
    }
    if let Some(was) = f.object().filter(|o| o.ty != name) {
        actions.push(Action::Class(Act::Object { n: f.n, was: was.clone(), now: Some(Object { ty: name, ..was.clone() }) }));
    }
}

/// The name of a class, with all others behind it. Returns where it ends.
fn picker(ui: &mut Ui, left: Pos2, ty: &str, tip: &str, f: &Seen, st: &mut State, actions: &mut Vec<Action>) -> f32 {
    let id = panes::id("classes-picker");
    let name = if ty.is_empty() { "No class" } else { ty };
    let g = galley(ui, name, medium(12.5), TEXT(), 170.0);
    let r = Rect::from_min_size(pos2(left.x - 5.0, left.y - 11.0), vec2(g.size().x + 23.0, 22.0));
    let resp = ui.interact(r, id, Sense::click());
    let t = anim::hover(ui.ctx(), id, resp.hovered() || Popup::is_id_open(ui.ctx(), Popup::default_response_id(&resp)));
    ui.painter().rect_filled(r, 5.0, fade(HOVER(), t));
    ring(ui, r, &resp);
    let color = if ty.is_empty() { mix(FAINT(), TEXT(), t) } else { TEXT() };
    ui.painter().galley_with_override_text_color(pos2(left.x, left.y - g.size().y / 2.0), g, color);
    ui.painter().text(pos2(r.right() - 5.0, left.y), Align2::RIGHT_CENTER, ph::CARET_DOWN, icon(9.0), mix(FAINT(), TEXT(), t));
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Class: {name}")));
    let resp = resp.on_hover_text(tip);
    let ctx = ui.ctx().clone();
    let mut name = None;
    panes::zoom::steady(&ctx, || {
        Popup::menu(&resp).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(250.0);
            ui.set_max_height(320.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if resp.clicked() {
                st.search.clear();
                ui.memory_mut(|m| m.request_focus(panes::id("classes-picker-filter")));
            }
            name = choose(ui, f, st, "classes-picker-filter", false);
            if name.is_some() {
                ui.close();
            }
        })
    });
    if let Some(Pick::Go(name) | Pick::Change(name)) = name {
        chosen(&ctx, f, st, name, actions);
    }
    r.right()
}

// ---------------------------------------------------------------- The tabs

fn title(o: &Object) -> &str {
    if !o.name.is_empty() { &o.name } else if !o.ty.is_empty() { &o.ty } else { &o.at }
}

/// Where each object is, as far as the tabs need it to be told apart: those with the title of another one.
fn wheres(all: &[Object]) -> Vec<String> {
    let alike = |i: usize| all.iter().enumerate().filter(move |(j, o)| *j != i && title(o) == title(&all[i]));
    let one = |(i, o): (usize, &Object)| {
        // Without a class the title is the address.
        if alike(i).next().is_none() || title(o) == o.at {
            return String::new();
        }
        let short = moduleless(&o.at);
        if alike(i).any(|(_, x)| moduleless(&x.at) == short) { o.at.clone() } else { short }
    };
    all.iter().enumerate().map(one).collect()
}

/// An address without the names of modules, which are mostly the same one and longer than all the rest.
fn moduleless(at: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
    let (mut out, mut rest) = (String::new(), at);
    while let Some(c) = rest.chars().next() {
        let quoted = rest.strip_prefix('"').and_then(|r| r.find('"')).map(|i| i + 2);
        let n = quoted.unwrap_or_else(|| rest.find(|c| !word(c)).unwrap_or(rest.len()).max(c.len_utf8()));
        let (one, behind) = rest.split_at(n);
        let module = behind.starts_with('+') && (quoted.is_some() || one.contains('.'));
        if !module {
            out += one;
        }
        rest = behind;
    }
    out
}

/// Bring the tab of another object to the front, and remember this one.
fn bring(f: &Seen, s: &mut Pane, st: &mut State, i: usize) {
    st.typing = None;
    // The row that had the keyboard belongs to the other object.
    st.enters = true;
    if i != f.n {
        s.back.extend(f.object().cloned());
        s.forward.clear();
        s.tab.insert(f.home.clone(), i);
    }
}

/// The field for what a tab is called. Its class has a name already, and this is that of the object alone.
fn naming(ui: &mut Ui, rect: Rect, f: &Seen, st: &mut State, actions: &mut Vec<Action>) {
    let Some((was, text)) = &mut st.naming else { return };
    let id = panes::id("classes-tab-name");
    let resp = input(ui, rect, id, text, if was.ty.is_empty() { "Name" } else { &was.ty }, "", false, None);
    resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Name of the object"));
    if !resp.lost_focus() {
        return;
    }
    let (enter, escape) = ui.input(|i| (i.key_pressed(eframe::egui::Key::Enter), i.key_pressed(eframe::egui::Key::Escape)));
    if enter
        && let Some(n) = f.project.objects.iter().position(|o| o == was)
        && text.trim() != was.name
    {
        actions.push(Action::Class(Act::Object { n, was: was.clone(), now: Some(Object { name: text.trim().into(), ..was.clone() }) }));
    }
    st.enters |= enter || escape;
    st.naming = None;
}

fn tabs(ui: &mut Ui, rect: Rect, f: &Seen, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) {
    let new = st.typing.as_ref().is_some_and(|t| t.new.is_some());
    let p = ui.painter().clone();
    p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE()));
    let wheres = wheres(&f.project.objects);
    if st.naming.as_ref().is_some_and(|x| !f.project.objects.contains(&x.0)) {
        st.naming = None;
    }
    let named = |st: &State, o: &Object| st.naming.as_ref().is_some_and(|x| x.0 == *o);
    let behind = |ui: &Ui, i: usize| if wheres[i].is_empty() { 0.0 } else { galley(ui, &wheres[i], mono(10.5), FAINT(), 130.0).size().x + 6.0 };
    let width = |(i, o): (usize, &Object)| if named(st, o) { 150.0 } else { galley(ui, title(o), medium(11.5), TEXT(), 130.0).size().x + behind(ui, i) + 32.0 };
    let widths: Vec<f32> = f.project.objects.iter().enumerate().map(width).collect();
    let all: f32 = widths.iter().sum();
    let room = rect.with_max_x(rect.right() - 32.0);
    let mut u = child(ui, room, room, "classes-tabs");
    let mut to = None;
    ScrollArea::horizontal().id_salt("classes-tabs").auto_shrink(false).scroll_bar_visibility(eframe::egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(&mut u, |ui| {
        let (line, _) = ui.allocate_exact_size(vec2(all + 6.0, TABS), Sense::hover());
        let mut x = line.left() + 5.0;
        for (i, (o, w)) in f.project.objects.iter().zip(&widths).enumerate() {
            let r = Rect::from_min_size(pos2(x, line.top() + 4.0), vec2(w - 3.0, TABS - 8.0));
            x += w;
            if named(st, o) {
                naming(ui, r, f, st, actions);
                continue;
            }
            let on = i == f.n && !new;
            let id = panes::id(("classes-tab", i));
            let resp = ui.interact(r, id, Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, format!("Object {} {}", title(o), wheres[i]).trim_end()));
            let close = Rect::from_center_size(pos2(r.right() - 11.0, r.center().y), vec2(16.0, 16.0));
            let c = ui.interact(close, id.with("close"), Sense::CLICK);
            c.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Close {}", title(o))));
            let over = resp.hovered() || c.hovered();
            let t = anim::hover(ui.ctx(), id, over);
            if on {
                world().here(ui.painter(), Here::Cell, r, 1.0);
            } else {
                ui.painter().rect_filled(r, 5.0, fade(HOVER(), t));
            }
            ring(ui, r, &resp);
            let color = if on { TEXT() } else { mix(DIM(), TEXT(), t) };
            let end = text_at(ui, pos2(r.left() + 8.0, r.center().y), title(o), medium(11.5), color, w - 32.0 - behind(ui, i));
            text_at(ui, pos2(end + 6.0, r.center().y), &wheres[i], mono(10.5), FAINT(), 130.0);
            if over || on {
                let h = anim::hover(ui.ctx(), c.id, c.hovered());
                ui.painter().rect_filled(close, 4.0, fade(LINE_STRONG(), h));
                ui.painter().text(close.center(), Align2::CENTER_CENTER, ph::X, icon(9.5), mix(FAINT(), TEXT(), h));
            }
            let mut closes = c.clicked() || resp.middle_clicked();
            let mut names = resp.double_clicked();
            row_menu(&resp, |ui| {
                names |= item(ui, ph::TAG, "Rename", "", None);
                closes |= item(ui, ph::X, "Close", "", None);
            });
            if names {
                st.naming = Some((o.clone(), o.name.clone()));
                begin(ui.ctx(), panes::id("classes-tab-name"), &o.name);
                ui.scroll_to_rect(r.with_max_x(r.left() + 150.0), None);
            }
            if closes {
                actions.push(Action::Class(Act::Object { n: i, was: o.clone(), now: None }));
                // The ones behind it move up.
                s.tab.insert(f.home.clone(), f.n - (i < f.n) as usize);
                st.enters = true;
            } else if resp.clicked() && !names {
                to = Some(i);
            }
            resp.on_hover_text(if o.ty.is_empty() { o.at.clone() } else { format!("{} at {}", o.ty, o.at) });
            if on && st.shown.as_ref().is_some_and(|x| x.1 == i) && st.jump.is_some() {
                ui.scroll_to_rect(r, None);
            }
        }
    });
    if let Some(i) = to {
        bring(f, s, st, i);
        ui.ctx().request_repaint();
    }
    let add = Rect::from_center_size(pos2((rect.left() + all + 18.0).min(rect.right() - 16.0), rect.center().y), vec2(22.0, 22.0));
    let resp = ui.interact(add, panes::id("classes-add"), Sense::click());
    let t = anim::hover(ui.ctx(), resp.id, resp.hovered() || new);
    p.rect_filled(add, 6.0, fade(HOVER(), t));
    p.text(add.center(), Align2::CENTER_CENTER, ph::PLUS, icon(12.0), mix(FAINT(), TEXT(), t));
    ring(ui, add, &resp);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Another object"));
    if resp.on_hover_text("Another object").clicked() {
        st.typing = Some(Typing::new(ui.ctx(), Some(String::new()), String::new()));
        ui.memory_mut(|m| m.request_focus(address_id()));
    }
}

// ---------------------------------------------------------------- An object

/// A line between the head and the rows, with what can be done about it.
struct Remark {
    text: String,
    bad: bool,
    ways: Vec<(&'static str, Way)>,
}

enum Way {
    Act(Act),
    Go(Action),
    Do(Do),
}

/// What is shown of the object, as far as it is known by now.
struct Looked<'a> {
    o: &'a Object,
    kin: Kin,
    class: Option<Arc<Class>>,
    va: Option<u64>,
    why: Option<Why>,
}

/// The rows as they are now. Memory is asked a few times over, since what is there leads to more.
fn plan(ctx: &Context, f: &Seen, o: &Object, s: &mut Pane, st: &mut State) -> (Plan, Option<u64>, Option<Why>, Option<Arc<Class>>) {
    let types = f.yours.types();
    let kin = kin(types, &o.ty);
    let single = if let Kin::Other(t) = &kin { Some(alone(types, &o.ty, t.clone())) } else { None };
    let named = |n: &str| single.as_ref().filter(|c| c.name == n).cloned().or_else(|| f.yours.class(n).ok());
    let source = f.source();
    let over = Gone::of(&f.app.debug.look(), f.doc);
    for round in 0.. {
        let (va, why) = st.finder.find(ctx, f.doc, &f.look, over, o, &s.memory);
        let root = match &kin {
            Kin::Class(name) => Root::Class { name: name.clone(), va },
            Kin::Other(_) => Root::Class { name: o.ty.as_str().into(), va },
            Kin::Nobody | Kin::Gone => Root::Raw { va: va.unwrap_or(0), size: if va.is_some() { s.more.get(&Key::default()).copied().unwrap_or(rows::RAW) as u64 } else { 0 } },
        };
        // Where the rows are depends on pointers that need not be on screen.
        s.memory.follow(f.running());
        let p = {
            let tree = Tree { types, class: &named, open: &s.open, more: &s.more, widths: &s.widths };
            rows::plan(&tree, root, &|va, out| s.memory.read(va, out))
        };
        st.through = s.memory.follow(false);
        // Whatever could come to be among what changed has to be known, too.
        let mut all = Spans::default();
        st.cut = s.since.is_some() && p.places().into_iter().fold(false, |cut, r| !all.add(r, LOOKED) || cut);
        s.memory.also(&all);
        // What will be on screen, going by the last frame.
        let from = (st.jump.unwrap_or(st.top) / ROW) as usize;
        let many = (st.high / ROW) as usize + 8;
        let wanted: Vec<Range<u64>> = (from.saturating_sub(4)..(from + many).min(p.len())).filter_map(|i| p.place(i).1).map(|r| r.start..r.end.min(r.start.saturating_add(PART))).collect();
        let Some(source) = &source else {
            // Nobody is left to take the answers.
            st.sizes.clear();
            return (p, va, why, class_of(f, &kin, single));
        };
        // Asking whether it is there also asks for what is old by now.
        wanted.iter().for_each(|r| _ = s.memory.there(r));
        if s.memory.asks() && round < ROUNDS || round == 0 && s.memory.missing() {
            s.memory.tick(ctx, source, &wanted);
            continue;
        }
        // Nothing is settled by what is not read yet.
        if s.memory.asks() || round >= ROUNDS || !(settle(f, &p, s, st) || s.memory.asks()) {
            return (p, va, why, class_of(f, &kin, single));
        }
    }
    unreachable!("it ends after some rounds")
}

fn class_of(f: &Seen, kin: &Kin, single: Option<Arc<Class>>) -> Option<Arc<Class>> {
    match kin {
        Kin::Class(n) => f.yours.class(n).ok().or_else(|| rows::of_def(f.yours.types(), n, rows::THEIRS)),
        _ => single,
    }
}

/// Settle what depends on memory, once for each row that was unfolded. Returns whether that changes the rows.
fn settle(f: &Seen, p: &Plan, s: &mut Pane, st: &mut State) -> bool {
    let mut new = false;
    // A row may be folded again before its answer is there, or lead elsewhere by then. Nobody would ever take that,
    // and as long as one is waited for there are frames.
    st.sizes.retain(|k, (va, _)| p.loose.iter().any(|(l, what, to)| (l, *what, *to) == (k, Loose::Raw, Some(*va))));
    for (k, what, to) in &p.loose {
        let n = match what {
            Loose::Again(yes) => *yes as usize,
            Loose::Table => match to.map_or(Some(0), |to| functions(f, s, to)) {
                Some(n) => n,
                None => continue,
            },
            Loose::Raw => {
                let Some(to) = to else {
                    s.more.insert(k.clone(), rows::RAW);
                    continue;
                };
                if !st.sizes.contains_key(k)
                    && let Some(job) = f.look.moment.and_then(|_| guess::facts(f.app, *to))
                {
                    st.sizes.insert(k.clone(), (*to, job));
                }
                let mut job = st.sizes.remove(k).map(|j| j.1);
                let block = jobs::take(&mut job).map(|t| room(t.block, *to));
                if let Some(job) = job {
                    st.sizes.insert(k.clone(), (*to, job));
                    continue;
                }
                block.flatten().unwrap_or(rows::RAW)
            }
        };
        s.more.insert(k.clone(), n);
        new = true;
    }
    new
}

/// How many bytes there are up to the end of the block.
fn room(b: Option<heap::Block>, va: u64) -> Option<usize> {
    let Some(heap::Block::In { start, size, .. }) = b else { return None };
    let left = start.checked_add(size)?.checked_sub(va)?.min(BLOCK);
    (left > 0).then_some(left as usize)
}

/// How many pointers to code stand there, one after the other. `None` as long as not all of them are read.
fn functions(f: &Seen, s: &Pane, at: u64) -> Option<usize> {
    let regions = s.memory.regions();
    let code = |va: u64| {
        if f.live() {
            return regions.get(regions.partition_point(|r| r.range.end <= va)).is_some_and(|r| r.exec && r.range.contains(&va));
        }
        f.doc.image.as_ref().is_some_and(|i| i.sections.iter().any(|x| x.exec && (x.va..x.va.saturating_add(x.vsize)).contains(&va)))
    };
    let ptr = f.yours.types().ptr() as usize;
    for i in 0..rows::TABLE {
        let Some(va) = at.checked_add((i * ptr) as u64) else { return Some(i) };
        if !s.memory.there(&(va..va.saturating_add(ptr as u64))) {
            return None;
        }
        let mut b = [0; 8];
        if !s.memory.read(va, &mut b[..ptr]) || !code(u64::from_le_bytes(b)) {
            return Some(i);
        }
    }
    Some(rows::TABLE)
}

fn object(ui: &mut Ui, rect: Rect, f: &Seen, o: &Object, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    let source = f.source();
    s.memory.about(&ctx, source.as_ref(), f.doc.id, f.doc.buffer.generation, f.running());
    s.memory.since(s.since);
    s.memory.told(now);
    let watches = f.running() && matches!(source, Some(Source::Live(_)));
    match (&s.watch, watches) {
        (Some(w), true) => w.fresh().iter().for_each(|x| s.memory.fresh(x, now)),
        _ => s.watch = None,
    }
    let (mut p, va, why, class) = plan(&ctx, f, o, s, st);
    let kin = kin(f.yours.types(), &o.ty);
    let x = Looked { o, kin, class, va, why };
    facts(&ctx, f, &x, s, st);

    // ---- The rows that are left ----
    let stamp = p.stamp();
    let new = st.rows.as_ref().is_none_or(|(was, y)| *was != stamp || !Arc::ptr_eq(y, &f.yours));
    if new {
        (st.rows, st.filtered) = (Some((stamp, f.yours.clone())), None);
    }
    let since = s.since;
    if since.is_some() || !s.filter.trim().is_empty() {
        let key: Filtered = (s.filter.clone(), since.map(f64::to_bits), if since.is_some() { s.memory.news() } else { 0 });
        match &st.filtered {
            Some((k, left)) if *k == key => p.leave(left.clone()),
            _ => {
                let changed = |r: &Range<u64>| since.is_some_and(|t| s.memory.changed(r).is_some_and(|at| at >= t));
                p.filter(&s.filter, since.is_some().then_some(&changed as &dyn Fn(&Range<u64>) -> bool));
                st.filtered = p.left().map(|l| (key, l));
            }
        }
    }
    let p = Arc::new(p);
    (s.rows.plan, s.rows.of) = (p.clone(), Some((f.doc.id, f.n, o.at.clone())));
    keep_focus(&p, new, s, st, &ctx);

    // ---- Where everything is ----
    let line = |top: f32, high: f32| Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), high));
    head(ui, line(rect.top(), HEAD), f, &x, s, st, actions);
    let mut top = rect.top() + HEAD;
    if rect.height() > 150.0 {
        tools(ui, line(top, TOOLS), &x, s, st, now, actions);
        top += TOOLS;
    }
    for (i, r) in remarks(f, &x, s, st).into_iter().enumerate() {
        remark(ui, line(top, SAYS), i, r, s, actions);
        top += SAYS;
    }
    let mut end = rect.bottom();
    if rect.height() > 220.0 {
        end -= FOOT;
    }
    if s.who.is_some() || s.hints.works() {
        // It stands at the bottom of the room it gets, and says how much of that it took.
        let r = Rect::from_min_max(pos2(rect.left(), end - ((end - top) * 0.45).max(0.0)), pos2(rect.right(), end));
        end -= who::strip(&mut child(ui, r, r, "classes-who"), r, s, &f.look, f.doc, actions).min(r.height());
    }
    ui.painter().hline(rect.x_range(), top - 0.5, Stroke::new(1.0, LINE()));
    let body = Rect::from_min_max(pos2(rect.left(), top + 2.0), pos2(rect.right(), end.max(top + 2.0)));
    s.memory.follow(watches);
    let over = list(ui, body, f, &x, &p, s, st, actions);
    if rect.height() > 220.0 {
        foot(ui, line(rect.bottom() - FOOT, FOOT), f, &x, over, &p, s, st, actions);
    }
    st.through.extend(s.memory.follow(false));

    // ---- What the next frame is for ----
    watch(&ctx, f, &p, s, st, watches);
    if f.source().is_some() && s.memory.missing() {
        ctx.request_repaint();
    }
    st.shines.retain(|_, at| now - *at < 10.0);
}

/// What is known of the program. While it runs that is of its last stop, but it does run, and may have got memory
/// since that something leads to.
fn around(f: &Seen, s: &Pane, st: &mut State) -> Arc<View> {
    let Some(m) = f.look.moment else { return Arc::default() };
    let (map, Some(now)) = (s.memory.regions(), f.look.now.filter(|_| f.running())) else {
        st.grown = None;
        return m.view.clone();
    };
    let known = st.grown.take().filter(|(view, regions, _)| Arc::ptr_eq(view, &m.view) && Arc::ptr_eq(regions, map));
    let new = || (m.view.clone(), map.clone(), Arc::new(View { regions: map.clone(), status: now.status.clone(), ..(*m.view).clone() }));
    st.grown.insert(known.unwrap_or_else(new)).2.clone()
}

/// Tell the watcher what is on screen, and all that was read to say so: the way to the object, what pointers
/// lead to, and what bytes may be.
fn watch(ctx: &Context, f: &Seen, p: &Plan, s: &mut Pane, st: &mut State, on: bool) {
    let Some(m) = f.look.moment.filter(|_| on) else {
        (s.watch, st.watched, st.looked) = (None, None, Spans::default());
        st.beyond.clear();
        return s.memory.rest();
    };
    if s.watch.is_none() || st.watched.as_ref().is_none_or(|w| !Arc::ptr_eq(w, &m.memory)) {
        (s.watch, st.watched, st.looked) = (Some(moving::watch(ctx, m.memory.clone())), Some(m.memory.clone()), Spans::default());
    }
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    st.beyond.retain(|_, b| b.frame == frame);
    let seen = (st.top / ROW) as usize..((st.top + st.high) / ROW).ceil() as usize;
    let rows = seen.start.min(p.len())..seen.end.min(p.len());
    // Of a row only its beginning is shown, so the rest of it is what is left out first.
    let mut all = Spans::default();
    let first = st.finder.links.iter().cloned().chain(std::mem::take(&mut st.through));
    for r in first.chain(st.beyond.values().flat_map(|b| b.ranges.iter().cloned())).chain(rows.filter_map(|i| p.place(i).1)) {
        all.add(r.start..r.end.min(r.start.saturating_add(PART)), WATCHED);
    }
    all.parts().filter(|r| !st.looked.has(r)).for_each(|r| s.memory.renew(&r, now));
    let known = all.parts().filter(|r| s.memory.there(r)).map(|r| {
        let bytes = s.memory.bytes(r.start, (r.end - r.start) as usize);
        let readable = bytes.iter().take_while(|b| matches!(b, Byte::Known(_))).count();
        (r.start, bytes.into_iter().map(|b| if let Byte::Known(b) = b { b } else { 0 }).collect(), readable)
    });
    let known = known.collect();
    if let Some(w) = &s.watch {
        w.show(known);
    }
    // The rest of the time goes to what is not on screen, if that is asked for.
    s.memory.around(ctx, &m.memory, WATCHED - all.bytes);
    st.looked = all;
    let news = s.memory.news();
    if std::mem::replace(&mut st.news, news) != news && st.beyond.values().flat_map(|b| &b.ranges).any(|r| s.memory.changed(r).is_some_and(|at| at >= now)) {
        // By then what was said of it is worked out again.
        ctx.request_repaint_after_secs(HINTS);
    }
}

/// Ask what is known of the place, whenever that is another one or the program has stood again.
fn facts(ctx: &Context, f: &Seen, x: &Looked, s: &mut Pane, st: &mut State) {
    let t = &mut st.told;
    let of = x.va.filter(|_| x.why.is_none()).zip(f.look.moment).map(|(va, m)| (va, m.view.pid, m.view.stop));
    if of.is_some() && t.of != of {
        if t.of.is_none_or(|t| Some(t.0) != x.va) {
            t.known = None;
        }
        (t.of, t.job) = (of, of.and_then(|o| guess::facts(f.app, o.0)));
    }
    if let Some(new) = jobs::take(&mut t.job) {
        // How many bytes nobody knows anything about is settled once.
        if let Some(n) = x.va.and_then(|va| room(new.block, va)) {
            s.more.entry(Key::default()).or_insert(n);
        }
        t.known = Some(new);
    }
    // These jobs wake nobody when they are done.
    if t.job.is_some() || !st.sizes.is_empty() {
        ctx.request_repaint_after_secs(0.05);
    }
}

/// The focus stays with its row, or with what stands in its place by now.
/// What only the filter has taken away is still there. `new` says that the rows are others than before.
fn keep_focus(p: &Plan, new: bool, s: &mut Pane, st: &mut State, ctx: &Context) {
    if p.len_all() > 0 {
        // There may be very many of them.
        if new {
            s.selected = std::mem::take(&mut s.selected).into_iter().filter_map(|k| p.instead(&k)).collect();
        }
        for k in [&mut s.focus, &mut s.anchor] {
            if let Some(old) = k
                && !p.has(old)
            {
                *k = p.nearest(old);
            }
        }
    }
    if std::mem::take(&mut s.entered) {
        if s.focus.as_ref().is_none_or(|k| p.find(k).is_none()) {
            s.focus = (!p.is_empty()).then(|| p.row(0).key);
        }
        match &s.focus {
            Some(k) => ctx.memory_mut(|m| m.request_focus(row_id(k))),
            None => ctx.memory_mut(|m| m.request_focus(if s.filter.is_empty() { address_id().with("shown") } else { filter_id() })),
        }
        st.focus = None;
    }
    if s.focus != st.focus {
        // Somebody moved it, so it has to be on screen, and the keyboard goes along.
        if let Some(k) = &s.focus {
            if st.keys {
                ctx.memory_mut(|m| m.request_focus(row_id(k)));
            }
            if let Some(i) = p.find(k) {
                let y = i as f32 * ROW;
                let top = st.jump.unwrap_or(st.top);
                if y < top {
                    st.jump = Some(y);
                } else if y + ROW > top + st.high && st.high > ROW {
                    st.jump = Some(y + ROW - st.high);
                }
            }
        }
        st.focus = s.focus.clone();
    }
}

// ---------------------------------------------------------------- The head

fn head(ui: &mut Ui, rect: Rect, f: &Seen, x: &Looked, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) {
    let (y, right) = (rect.center().y + 1.0, rect.right() - PAD);
    let tip = match &f.home {
        Home::Own(_) => "Lasts only while the program runs".into(),
        Home::File(p) => format!("Kept with {}", p.file_name().unwrap_or_default().to_string_lossy()),
        Home::Doc(_) => format!("Kept with {}", f.doc.name),
    };
    let left = picker(ui, pos2(rect.left() + PAD, y), &x.o.ty, &tip, f, st, actions) + 6.0;
    if st.typing.is_some() {
        let r = Rect::from_min_max(pos2(left, y - 11.0), pos2(right, y + 11.0));
        if address(ui, r, f, st, actions) {
            st.typing = None;
        }
        return;
    }

    // ---- Its size, and what is known of the place ----
    let size = x.class.as_ref().map(|c| plural(c.size as u64, "byte", "bytes"));
    let mut facts: Vec<String> = vec![];
    if let Some(t) = st.told.known.as_ref().filter(|_| x.va.is_some()) {
        facts.extend(Some(t.place.clone()).filter(|t| !t.is_empty()));
        facts.extend(t.class.as_ref().filter(|c| **c != x.o.ty).map(|c| format!("Class {c} by its RTTI")));
    }
    if facts.is_empty()
        && let Some(r) = x.va.and_then(|va| s.memory.regions().iter().find(|r| r.range.contains(&va)))
        && r.kind == RegionKind::Stack
    {
        facts.push("on the stack".into());
    }
    let free = matches!(st.told.known.as_ref().and_then(|t| t.block), Some(heap::Block::In { free: true, .. }));

    // ---- The address, and what it comes to ----
    let id = address_id().with("shown");
    let room = right - left;
    let g = galley(ui, &x.o.at, mono(11.5), DIM(), (room * 0.55).max(60.0));
    let leads = x.va.map(|va| format!("{va:X}")).filter(|t| *t != x.o.at.trim_start_matches("0x"));
    let mut end = left + 5.0 + g.size().x;
    let resp = {
        let r = Rect::from_min_max(pos2(left, y - 11.0), pos2(end + 5.0, y + 11.0));
        let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(CursorIcon::Text);
        ui.painter().rect_filled(r, 5.0, fade(HOVER(), anim::hover(ui.ctx(), id, resp.hovered())));
        ring(ui, r, &resp);
        resp
    };
    let color = if matches!(x.why, Some(Why::Mistake(_))) { ERROR() } else { mix(DIM(), TEXT(), 0.4) };
    ui.painter().galley_with_override_text_color(pos2(left + 5.0, y - g.size().y / 2.0), g, color);
    if let Some(Why::Mistake(m)) = &x.why {
        // Which part of it is meant.
        let edge = |at: usize| galley(ui, x.o.at.get(..at.min(x.o.at.len())).unwrap_or(&x.o.at), mono(11.5), DIM(), f32::INFINITY).size().x;
        let (a, b) = (left + 5.0 + edge(m.at.start), left + 5.0 + edge(m.at.end.max(m.at.start + 1)));
        ui.painter().hline(a.min(end)..=b.min(end), y + 8.0, Stroke::new(1.5, ERROR()));
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Address: {}", x.o.at)));
    // Where it is narrow there is no room for any of it.
    let all: String = leads.iter().map(|t| format!(" → {t}")).chain(size.iter().chain(&facts).map(|t| format!("\n{t}"))).collect();
    if resp.on_hover_text(format!("{}{all}\nClick to change the address", x.o.at)).clicked() {
        st.typing = Some(Typing::new(ui.ctx(), None, x.o.at.clone()));
        begin(ui.ctx(), address_id(), &x.o.at);
    }
    let behind = end;
    if let Some(t) = leads
        && end + 30.0 < right
    {
        ui.painter().text(pos2(end + 8.0, y), Align2::LEFT_CENTER, ph::ARROW_RIGHT, icon(10.0), FAINT());
        end = text_at(ui, pos2(end + 23.0, y), &t, mono(11.5), if x.why.is_some() { FAINT() } else { mix(DIM(), TEXT(), 0.4) }, right - end - 23.0);
    }

    // What is typed about the class itself, and where a row has no room for it.
    if let Some(c) = s.editing.as_ref().map(|e| e.cell.clone()).filter(|c| c.key == Key::default() || matches!(c.what, Part::Size | Part::Address)) {
        let row = s.rows.plan.find(&c.key).map(|i| s.rows.plan.row(i)).unwrap_or_else(Row::nobody);
        let (from, to) = if c.what == Part::Name { (rect.left() + PAD - 6.0, (left + 40.0).max(rect.left() + 200.0)) } else {
            // There may be three of them, and none says by itself what it is for.
            let what = match c.what {
                Part::Address => "Go to".to_string(),
                _ if c.key == Key::default() => "Class size".into(),
                _ => format!("Insert bytes at {:X}", row.offset),
            };
            // All offsets are hex, but a number of bytes is only with `0x`. So the other way to write it stands behind.
            let (field, form) = if c.what == Part::Size { (60.0, 50.0) } else { (90.0, 0.0) };
            let g = galley(ui, &what, theme::ui(11.5), DIM(), (right - left - field - 6.0 - form).max(0.0));
            let wide = g.size().x + field + 6.0 + form;
            // Where there is no room for it beside the number, that has to go, and then the address as well.
            let from = [end, behind].into_iter().map(|x| x + 10.0).find(|x| x + wide <= right).unwrap_or(left + 4.0);
            let line = Rect::from_min_max(pos2(from - 4.0, y - 11.0), pos2(from + wide, y + 11.0));
            ui.painter().rect_filled(Rect::from_min_max(line.min, pos2(line.right().max(end), line.bottom())), 0.0, BG());
            ui.interact(line, panes::id("classes-box-of"), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, &what));
            ui.painter().galley(pos2(from, y - g.size().y / 2.0), g, DIM());
            let to = from + wide - form;
            if let Some(t) = s.editing.as_ref().filter(|_| form > 0.0).and_then(|e| edit::other_form(&e.text)) {
                let r = Rect::from_min_max(pos2(to, line.top()), line.right_bottom());
                ui.interact(r, panes::id("classes-box-form"), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, &t));
                text_at(ui, pos2(to + 6.0, y), &t, mono(11.5), DIM(), r.width() - 6.0);
            }
            (to - field, to)
        };
        let r = Rect::from_min_max(pos2(from, y - 10.0), pos2(to.min(right), y + 10.0));
        ui.painter().rect_filled(r, 5.0, BG());
        close_cell(edit::cell(ui, r, &row, s, f.yours.types(), actions), &c, ui, s);
        if c.what != Part::Name {
            return;
        }
        end = end.max(r.right());
    }
    for (i, t) in size.iter().chain(&facts).enumerate() {
        let left = end + 14.0;
        if right - left < 40.0 {
            break;
        }
        end = text_at(ui, pos2(left, y), t, theme::ui(11.5), if free && i > 0 { WARN() } else { FAINT() }, right - left);
    }
}

fn tools(ui: &mut Ui, rect: Rect, x: &Looked, s: &mut Pane, st: &mut State, now: f64, actions: &mut Vec<Action>) {
    let y = rect.center().y - 1.0;
    let field = Rect::from_min_size(pos2(rect.left() + PAD, y - 11.0), vec2((rect.width() * 0.42).clamp(90.0, 220.0), 22.0));
    let resp = input(ui, field, filter_id(), &mut s.filter, "Filter", ph::FUNNEL, false, None);
    resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Filter the fields"));
    if s.rows.wants.take() == Some(rows::Wants::Filter) {
        begin(ui.ctx(), filter_id(), &s.filter);
    }
    if (resp.has_focus() || resp.lost_focus()) && ui.input(|i| i.key_pressed(eframe::egui::Key::Escape)) {
        s.filter.clear();
        st.enters = true;
    }
    // Enter goes on among what it has left.
    if submitted(ui, &resp)
        && let Some(k) = s.focus.clone().filter(|k| s.rows.plan.find(k).is_some()).or_else(|| (!s.rows.plan.is_empty()).then(|| s.rows.plan.row(0).key))
    {
        // Not before the next frame, since the row would take this Enter for its own.
        st.enters = true;
        s.focus = Some(k);
    }
    let line = Rect::from_min_max(pos2(field.right() + 8.0, y - 11.0), pos2(rect.right() - PAD - 26.0, y + 11.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(line).layout(Layout::left_to_right(Align::Center)));
    u.set_clip_rect(line.expand(3.0).intersect(ui.clip_rect()));
    if chip(&mut u, "Only what changed", s.since.is_some(), "Only fields that have changed since this was turned on").clicked() {
        s.since = if s.since.is_some() { None } else { Some(now) };
    }
    let r = Rect::from_center_size(pos2(rect.right() - PAD - 10.0, y), vec2(24.0, 24.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(r));
    let resp = icon_button(&mut u, ph::DOTS_THREE, "More about the class", 24.0);
    let name = x.class.as_ref().filter(|_| matches!(x.kin, Kin::Class(_))).map(|c| c.name.clone()).unwrap_or_default();
    let wide = rect.width();
    panes::zoom::steady(ui.ctx(), || {
        Popup::menu(&resp).show(|ui| {
            ui.set_width(250.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            menu::class(ui, &name, s, actions);
            gap(ui);
            let narrow = (wide < READINGS).then_some("The pane is too narrow for that");
            if item(ui, if s.rows.all && narrow.is_none() { ph::CHECK } else { ph::COLUMNS }, "All readings in every row", "", narrow) {
                s.rows.all = !s.rows.all;
            }
            let narrow = (wide < ADDRESSES).then_some("The pane is too narrow for that");
            if item(ui, if !s.rows.bare && narrow.is_none() { ph::CHECK } else { ph::COLUMNS }, "Show addresses", "", narrow) {
                s.rows.bare = !s.rows.bare;
            }
        })
    });
}

/// What there is to say about the object and its class.
fn remarks(f: &Seen, x: &Looked, s: &Pane, st: &State) -> Vec<Remark> {
    let mut out = vec![];
    let mut say = |text: String, bad: bool, ways: Vec<(&'static str, Way)>| out.push(Remark { text, bad, ways });
    let text = |name: &str| ("Show the text", Way::Act(Act::Show(name.into())));
    if let Some(e) = st.typing.as_ref().and_then(|t| t.error.as_ref()) {
        say(e.text.clone(), true, vec![]);
    }
    match &x.why {
        Some(Why::Mistake(m)) => say(m.text.clone(), true, vec![]),
        // Without the debugger there is no such time.
        Some(Why::Stands) if f.look.looks() => say(NEEDS.into(), false, f.look.now.map(|v| ("Debug it", Way::Go(Action::Attach(v.pid)))).into_iter().collect()),
        Some(Why::Stands) => say("Known only while the program stands".into(), false, vec![]),
        Some(Why::NotThen) => say("Where it was is not known for this moment".into(), false, vec![]),
        Some(Why::Ended) => say("The program has ended".into(), false, vec![]),
        // In the words of the bar, which tells the debugger that let go from one that only looked.
        Some(Why::Left) => say(f.app.debug.look().now.map_or_else(String::new, |v| describe(v, false).0), false, vec![]),
        Some(Why::Starting) => say("The program is starting".into(), false, vec![]),
        Some(Why::Earlier) => {
            let now = f.look.now.filter(|_| f.live()).map(|v| Object { pid: Some(v.pid), ..x.o.clone() });
            let ways = now.map(|now| [("Look anyway", Way::Act(Act::Object { n: f.n, was: x.o.clone(), now: Some(now) })), ("Find objects like it", Way::Do(Do::Alike))]);
            say("This address was of an earlier run".into(), false, ways.into_iter().flatten().collect());
        }
        None => {
            if let Some(va) = x.va.filter(|va| s.memory.there(&(*va..va.saturating_add(1))) && s.memory.bytes(*va, 1) == [Byte::Unreadable]) {
                say(format!("The memory at {va:X} cannot be read"), true, vec![]);
            }
        }
    }
    match &x.kin {
        Kin::Nobody => say("No class yet. Name or type a field and one is made".into(), false, vec![]),
        Kin::Gone => say(format!("Nothing is called {} any more", x.o.ty), true, vec![]),
        Kin::Class(n) if x.class.as_ref().is_some_and(|c| c.locked.is_some_and(|l| l != rows::THEIRS)) => say("Change this one in its text".into(), false, vec![text(n)]),
        _ => {}
    }
    if st.cut {
        say(format!("Only the first {} MB are looked at for changes", LOOKED >> 20), false, vec![]);
    }
    // Somebody who is just writing a declaration knows that it is not done, and rows that go up and down with
    // every letter cannot be clicked.
    if let Some(p) = f.yours.problems().first().filter(|_| !f.doc.know.error.is_empty()) {
        let line = p.strip_prefix("line ").and_then(|p| p.split_once(':')).map(|p| p.0);
        let what = line.map_or("A part".into(), |n| format!("Line {n}"));
        say(format!("{what} of your types cannot be read. The rest still works"), true, vec![text("")]);
    }
    if let Some(t) = f.app.classes.history.changing() {
        say(t, false, vec![("Stop", Way::Do(Do::Undo))]);
    }
    out
}

fn remark(ui: &mut Ui, rect: Rect, i: usize, r: Remark, s: &mut Pane, actions: &mut Vec<Action>) {
    let y = rect.center().y - 2.0;
    let ways: f32 = r.ways.iter().map(|w| galley(ui, w.0, theme::ui(11.5), LINK(), f32::INFINITY).size().x + 14.0).sum();
    let (room, whole) = (rect.width() - 2.0 * PAD - ways, galley(ui, &r.text, theme::ui(11.5), DIM(), f32::INFINITY).size().x);
    // Where there is little room the first sentence says enough, and the pointer brings the rest.
    let text = r.text.split_once(". ").filter(|_| whole > room).map_or(&*r.text, |t| t.0);
    let mut x = text_at(ui, pos2(rect.left() + PAD, y), text, theme::ui(11.5), if r.bad { ERROR() } else { DIM() }, room);
    let resp = ui.interact(rect.with_max_x(x), panes::id(("classes-says", i)), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &r.text));
    resp.on_hover_text(&r.text);
    for (k, (label, does)) in r.ways.into_iter().enumerate() {
        let (end, clicked) = word(ui, pos2(x + 14.0, y), panes::id(("classes-way", i, k)), label);
        x = end;
        match does {
            _ if !clicked => {}
            Way::Act(act) => actions.push(Action::Class(act)),
            Way::Go(does) => actions.push(does),
            Way::Do(what) => ask(ui.ctx(), s, [what]),
        }
    }
}

// ---------------------------------------------------------------- The rows

/// Where the columns begin, the same for every row.
#[derive(Clone, Copy)]
struct Places {
    /// Width of a letter.
    w: f32,
    offset: f32,
    address: Option<f32>,
    name: f32,
    value: f32,
    /// Where the type ends, which is right-aligned.
    ty: f32,
    /// How wide it may be.
    ty_wide: f32,
    right: f32,
    /// Two more ways to read unknown bytes.
    all: bool,
    /// Where unknown bytes begin in rows that are not indented, if not with the values, and whether they are
    /// written as letters, too. What they may be says more than those.
    bytes: Option<f32>,
    letters: bool,
}

/// What a row says instead of a value, or as one.
#[derive(Default)]
struct Says {
    text: String,
    /// What a pointer leads to, or a number in the way the listing has it.
    more: String,
    /// It is no value, but why there is none.
    why: bool,
}

/// How strongly a row shines, and in which colour its value is without that.
#[derive(Clone, Copy)]
struct Shine {
    color: Option<Color32>,
    t: f32,
    /// Without motion it does so for the same time and does not fade.
    steady: bool,
}

/// Everything the rows are drawn with.
struct Rows<'a> {
    f: &'a Seen<'a>,
    x: &'a Looked<'a>,
    l: Places,
    eyes: Eyes<'a>,
    armed: &'a [(u64, u64)],
}

/// Returns the row under the pointer.
#[expect(clippy::too_many_arguments)]
fn list(ui: &mut Ui, rect: Rect, f: &Seen, x: &Looked, p: &Plan, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) -> Option<Row> {
    s.rows.page = (rect.height() / ROW) as usize;
    let filtered = s.since.is_some() || !s.filter.trim().is_empty();
    let ctx = ui.ctx().clone();
    // Its row may be off screen, and still has the keys.
    let focused = s.focus.clone();
    let id = focused.as_ref().map(row_id).filter(|id| ui.memory(|m| m.has_focus(*id)));
    st.keys = id.is_some();
    if let Some(id) = id
        && s.editing.is_none()
    {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        s.watching = Some(id);
        let todo = keys::take(ui, id, s, p);
        ask(&ctx, s, todo);
    }
    let keep = |ui: &Ui, id| _ = ui.interact(Rect::from_min_size(rect.min, vec2(1.0, 0.0)), id, Sense::focusable_noninteractive());
    if p.is_empty() {
        st.high = rect.height();
        if filtered {
            quiet(ui, rect, "Nothing here", if s.since.is_some() { "Fields show up as soon as they change" } else { "No field has that in its name, type or comment" });
        }
        // The row that has them may only be left out.
        id.into_iter().for_each(|id| keep(ui, id));
        return None;
    }
    let l = columns(ui, rect, f, x, s, st);
    let view = around(f, s, st);
    let ev = f.look.on(f.doc);
    let eyes = Eyes {
        view: &view,
        image: f.doc.image.as_deref(),
        doc: Some(f.doc),
        moment: f.look.moment,
        ev: Some(&ev),
        memory: None,
        bytes: None,
        session: None,
        locked: "",
        missing: "",
    };
    let armed: Vec<(u64, u64)> = f.look.now.map_or(vec![], |v| {
        v.breakpoints.iter().filter(|b| !b.spec.quiet && !b.spec.trigger.runs()).filter_map(|b| b.address.or_else(|| v.address(&b.spec.place))).map(|va| (va, va + 1)).collect()
    });
    let all = Rows { f, x, l, eyes, armed: &armed };
    let mut area = ScrollArea::vertical().id_salt("classes-rows").auto_shrink(false);
    if let Some(y) = st.jump.take() {
        area = area.vertical_scroll_offset(y.max(0.0));
    }
    let mut u = child(ui, rect, rect, "classes-rows");
    let (mut over, mut seen) = (None, false);
    let out = area.show_rows(&mut u, ROW, p.len(), |ui, range| {
        for i in range {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let row = p.row(i);
            seen |= focused.as_ref() == Some(&row.key);
            if one(ui, r, &all, p, &row, s, st, actions) {
                over = Some(row);
            }
        }
    });
    let top = out.state.clamped_offset().y;
    if (top - st.top).abs() > ROW || st.high != out.inner_rect.height() {
        // Other rows are on screen than was thought when memory was asked.
        ctx.request_repaint();
    }
    (st.top, st.high) = (top, out.inner_rect.height());
    id.filter(|_| !seen).into_iter().for_each(|id| keep(ui, id));
    over
}

/// Ask something about bytes that takes more memory than theirs, and remember which. The answer is kept for a
/// while without reading any of it, and has to be looked after all the same.
fn beyond<T>(ctx: &Context, s: &mut Pane, st: &mut State, slot: (Key, u8), va: u64, bytes: &[u8], ask: impl FnOnce(&mut Pane) -> T) -> T {
    if !s.memory.follows() {
        return ask(s);
    }
    st.through.extend(s.memory.follow(true));
    let (out, frame) = (ask(s), ctx.cumulative_frame_nr());
    let ranges = s.memory.follow(true);
    match st.beyond.get_mut(&slot) {
        Some(b) if ranges.is_empty() && b.va == va && b.bytes == bytes => b.frame = frame,
        _ => _ = st.beyond.insert(slot, Beyond { va, bytes: bytes.into(), ranges, frame }),
    }
    out
}

/// Carry something out before the next frame is drawn, when the app can be changed again.
fn ask(ctx: &Context, s: &mut Pane, todo: impl IntoIterator<Item = Do>) {
    let n = s.rows.todo.len();
    s.rows.todo.extend(todo);
    if s.rows.todo.len() > n {
        ctx.request_repaint();
    }
}

fn columns(ui: &Ui, rect: Rect, f: &Seen, x: &Looked, s: &Pane, st: &State) -> Places {
    let w = galley(ui, "0000000000", mono(11.5), DIM(), f32::INFINITY).size().x / 10.0;
    let most = x.class.as_ref().map_or(rows::RAW as u32, |c| c.size).max(s.more.get(&Key::default()).copied().unwrap_or(0) as u32);
    let digits = format!("{most:X}").len().max(2) as f32;
    let right = rect.right() - PAD;
    let mut at = rect.left() + GUTTER + digits * w + 10.0;
    let mut address = None;
    if rect.width() >= ADDRESSES && !s.rows.bare && x.va.is_some() {
        address = Some(at);
        at += w * if f.yours.types().ptr() == 8 { 12.0 } else { 8.0 } + 10.0;
    }
    let (name, room) = (at + 10.0, right - at - 10.0);
    let c = st.columns;
    let comment = if room > 280.0 { c.comment.min(room * 0.24) } else { 0.0 };
    let ty_wide = c.ty.min(room * 0.26);
    let value = name + c.name.clamp(48.0, (room * 0.34).max(48.0)) + 14.0;
    let ty = right - comment;
    let (all, eight) = (s.rows.all && rect.width() >= READINGS, w * 3.0 * f.yours.types().ptr() as f32 + 6.0);
    let letters = w * 8.0 + 12.0;
    let more = if all { 2.0 * COLUMN } else { 0.0 } + HINT;
    // No name stands in front of them, so where it is narrow they begin there.
    let bytes = (value + eight + letters + more > ty).then_some(name + 4.0);
    let letters = bytes.unwrap_or(value) + eight + letters + more <= ty;
    Places { w, offset: rect.left() + GUTTER, address, name, value, ty, ty_wide, right, all, bytes, letters }
}

/// How many bytes a row has.
fn long(types: &Types, r: &Row) -> u64 {
    match r.what {
        Shown::Unknown | Shown::Gap => r.at.len as u64,
        Shown::More(_) | Shown::Full | Shown::Again => 0,
        _ => types.size_of(&r.ty),
    }
}

fn range(types: &Types, r: &Row) -> Option<Range<u64>> {
    r.va.map(|va| va..va.saturating_add(long(types, r))).filter(|r| r.start < r.end)
}

const THEN: &str = "not known for this moment";

/// Why a row has no address. Nothing where that is said of the whole object.
fn nowhere(x: &Looked, p: &Plan, r: &Row, s: &Pane, ptr: usize) -> &'static str {
    if x.va.is_none() {
        return if x.why == Some(Why::NotThen) { THEN } else { "" };
    }
    // The last pointer on the way that is somewhere.
    let mut above = r.key.0.rmatch_indices(">/").filter_map(|(i, _)| p.row(p.find(&Key(r.key.0[..=i].into()))?).va);
    if above.next().is_some_and(|va| s.memory.bytes(va, ptr).contains(&Byte::NotThen)) { THEN } else { "nothing there" }
}

/// What there is to say of a field that is not there as a whole: how a text begins, or else why. `None` if it is.
fn partly(f: &Seen, h: &Holds, r: &Row, all: &Range<u64>, s: &Pane) -> Option<Says> {
    let bytes = s.memory.bytes(all.start, (all.end - all.start).min(PART) as usize);
    let n = bytes.iter().take_while(|b| matches!(b, Byte::Known(_))).count();
    let why = if *bytes.get(n)? == Byte::NotThen { THEN } else { "cannot be read" };
    let text = || {
        let Type::Array(each, _) = h.types.strip(&r.ty) else { return None };
        let Type::Prim(Prim::Char(unit)) = h.types.strip(each) else { return None };
        let (unit, bytes) = (*unit as usize, &bytes[..n]);
        // If it ends before that, all of it is known.
        let ends = bytes.chunks_exact(unit).any(|c| c.iter().all(|b| *b == Byte::Known(0)));
        let line = values::short(h, f.doc, &Thing::at(Type::Array(each.clone(), (n / unit) as u32), all.start)).filter(|_| n >= unit)?;
        Some(line.strip_suffix('"').filter(|t| !ends && !t.ends_with('…')).map_or(line.clone(), |t| format!("{t}…\"")))
    };
    Some(text().map_or_else(|| Says { text: why.into(), why: true, ..Default::default() }, |text| Says { text, ..Default::default() }))
}

/// The value of a field on one line.
fn value(f: &Seen, x: &Looked, p: &Plan, r: &Row, s: &Pane) -> Says {
    let why = |text: &str| Says { text: text.into(), why: true, ..Default::default() };
    let types = f.yours.types();
    if matches!(r.what, Shown::Gap | Shown::More(_) | Shown::Full | Shown::Again) {
        return Says::default();
    }
    let Some(va) = r.va else {
        let text = nowhere(x, p, r, s, types.ptr() as usize);
        return Says { text: text.into(), why: !text.is_empty(), ..Default::default() };
    };
    let Some(all) = range(types, r) else { return Says::default() };
    let first = all.start..all.end.min(all.start.saturating_add(64));
    if !s.memory.there(&first) {
        return why("…");
    }
    let bytes = s.memory.bytes(va, (first.end - first.start) as usize);
    let read = |va: u64, out: &mut [u8]| s.memory.read(va, out);
    let h = Holds { types, read: &read };
    if bytes.contains(&Byte::NotThen) {
        return partly(f, &h, r, &all, s).unwrap_or_default();
    }
    if r.what == Shown::Unknown {
        let text = |b: &Byte| if let Byte::Known(b) = b { format!("{b:02X}") } else { "??".into() };
        return Says { text: bytes.iter().map(text).collect::<Vec<_>>().join(" "), ..Default::default() };
    }
    if bytes[0] == Byte::Unreadable || bytes.len() <= 8 && bytes.contains(&Byte::Unreadable) {
        return why("cannot be read");
    }
    let t = Thing { bits: r.bits, ..Thing::at(r.ty.clone(), va) };
    let before = s.memory.misses();
    let line = values::short(&h, f.doc, &t).unwrap_or_default();
    // Something it leads to is on its way.
    let waits = s.memory.misses() != before;
    if matches!(r.what, Shown::Pointer | Shown::Table | Shown::Call) {
        let to = h.pointer(&t).unwrap_or(0);
        let text = format!("{to:X}");
        if to == 0 {
            return Says { text: "0".into(), ..Default::default() };
        }
        if waits {
            return Says { text, more: "…".into(), ..Default::default() };
        }
        if line.starts_with(['"', 'L', 'u']) && line.contains('"') {
            return Says { text: line, ..Default::default() };
        }
        let more = line.strip_prefix(&text).map(str::trim_start).unwrap_or(line.strip_prefix("-> ").unwrap_or(&line));
        let more = match more {
            NO_MEMORY => "cannot be read",
            // What a pointer to a pointer leads to would be taken for its own value.
            "null" => "",
            more => more,
        };
        // Something with a name, such as a table of functions, is better known by that than by what is in it.
        let more = f.doc.image.as_ref().and_then(|i| i.name_at(to)).filter(|_| r.what != Shown::Call).unwrap_or(more);
        // The name of a function says more than where it is.
        if r.what == Shown::Call && !more.is_empty() && more != "cannot be read" {
            return Says { text: more.into(), more: text, ..Default::default() };
        }
        return Says { text, more: more.into(), ..Default::default() };
    }
    if waits {
        return why("…");
    }
    if line.is_empty() && let Some(says) = partly(f, &h, r, &all, s) {
        return says;
    }
    let number = values::number_of(&h, &t).filter(|n| *n != line).unwrap_or_default();
    Says { text: line, more: number, why: false }
}

fn shine(ctx: &Context, f: &Seen, r: &Row, s: &Pane, st: &mut State) -> Shine {
    let none = Shine { color: None, t: 0.0, steady: false };
    let Some(at) = range(f.yours.types(), r) else { return none };
    let at = at.start..at.end.min(at.start.saturating_add(PART));
    let Some(when) = s.memory.changed(&at) else { return none };
    if !f.running() {
        return Shine { color: s.memory.age(&at).filter(|_| f.live()).and_then(theme::moved), ..none };
    }
    // What changes all the time goes out in between, so that it shows that it does.
    let since = st.shines.entry(r.key.clone()).or_insert(when);
    if when - *since >= AGAIN {
        *since = when;
    }
    let left = *since + SHINE - ctx.input(|i| i.time);
    if anim::reduced() && left > 0.0 {
        ctx.request_repaint_after_secs(left as f32 + 0.01);
        return Shine { color: Some(MOVED()), t: 0.0, steady: true };
    }
    Shine { t: if left > 0.0 { anim::decay(ctx, *since, SHINE) } else { 0.0 }, ..none }
}

/// The part of a row under the pointer that can be typed into.
fn part(l: &Places, x: f32) -> Do {
    match x {
        x if x < l.value - 7.0 => Do::Name,
        x if x < l.ty - l.ty_wide - 6.0 => Do::Value,
        x if x <= l.ty + 4.0 => Do::Type,
        _ => Do::Comment,
    }
}

/// Draws one row. Returns whether the pointer is on it.
#[expect(clippy::too_many_arguments)]
fn one(ui: &mut Ui, r: Rect, all: &Rows, p: &Plan, row: &Row, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) -> bool {
    let (f, l, types) = (all.f, &all.l, all.f.yours.types());
    let (y, id) = (r.center().y, row_id(&row.key));
    let ctx = ui.ctx().clone();
    let told = value(f, all.x, p, row, s);
    let label = match row.what {
        Shown::More(n) => format!("{} more, show them", commas(n as u64)),
        Shown::Full => "More than can be shown. Open the rest as its own object".into(),
        Shown::Again => "(again)".into(),
        _ => told.text.clone(),
    };
    let name = if row.name.is_empty() { format!("{:X}", row.offset) } else { row.name.to_string() };
    let is = s.focus.as_ref() == Some(&row.key);
    let resp = cell(ui, r, id, is || s.selected.contains(&row.key), format!("{name} {label}").trim_end());
    let focused = resp.has_focus();
    let hot = resp.contains_pointer() || focused;
    if focused && !is && !resp.clicked() {
        // The Tab key brought the keyboard here. What a click does depends on where it was before.
        (s.focus, s.anchor, st.focus) = (Some(row.key.clone()), Some(row.key.clone()), Some(row.key.clone()));
    }

    let shines = shine(&ctx, f, row, s, st);
    if shines.t > 0.0 || shines.steady {
        accent_rect(ui.painter(), r.shrink2(vec2(3.0, 1.0)), 4.0, if shines.steady { 0.15 } else { 0.3 * shines.t });
    }

    // ---- Where it is ----
    let plain = matches!(row.what, Shown::More(_) | Shown::Full);
    let stops = !plain && row.va.is_some() && row.what != Shown::Gap && f.live();
    let armed = range(types, row).is_some_and(|r| all.armed.iter().any(|a| overlaps(&(a.0..a.1), &r))) && !matches!(row.what, Shown::Group | Shown::Base);
    if stops {
        let dot = Rect::from_min_size(r.min, vec2(GUTTER, ROW));
        let d = ui.interact(dot, id.with("dot"), Sense::CLICK);
        d.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, armed, format!("Stop when {name} is written")));
        let color = if armed { STOP() } else { fade(STOP(), 0.4 * anim::hover(&ctx, d.id, d.hovered())) };
        ui.painter().circle_filled(pos2(r.left() + 8.5, y), 3.0, color);
        if d.on_hover_text(if armed { "No longer stop when it is written" } else { "Stop when it is written" }).clicked() {
            focus(s, st, &row.key);
            ui.memory_mut(|m| m.request_focus(id));
            ask(&ctx, s, [Do::Stop]);
        }
    }
    if !plain && row.what != Shown::Again {
        let digits = ((l.address.unwrap_or(l.name - 10.0) - l.offset - 10.0) / l.w).round().max(2.0) as usize;
        hex(ui, l.offset, y, row.offset as u128, digits, &mono(11.5), DIM());
        if let (Some(x), Some(va)) = (l.address, row.va) {
            text_at(ui, pos2(x, y), &format!("{va:X}"), mono(11.5), FAINT(), l.name - x - 14.0);
        }
    }

    // ---- What it is called ----
    let x = l.name + INDENT * row.depth as f32;
    let opens = row.opens(types);
    let open = opens && s.open.contains(&row.key);
    if opens {
        let c = ui.interact(Rect::from_min_max(pos2(x - 14.0, r.top()), pos2(x + 2.0, r.bottom())), id.with("caret"), Sense::CLICK);
        c.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {name}", if open { "Fold" } else { "Unfold" })));
        caret(ui, pos2(x - 6.0, y), anim::toggle(&ctx, id.with("open"), open, 0.1), if hot { TEXT() } else { DIM() });
        if c.clicked() {
            focus(s, st, &row.key);
            ui.memory_mut(|m| m.request_focus(id));
            rows::flip(s, row);
            ctx.request_repaint();
        }
    }
    let editing = s.editing.as_ref().filter(|e| e.cell.key == row.key).map(|e| e.cell.clone());
    let mut cut = false;
    let draw = |ui: &Ui, x: f32, text: &str, font: FontId, color: Color32, width: f32, cut: &mut bool| {
        let g = galley(ui, text, font, color, width);
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g.clone(), color);
        *cut |= g.elided;
        x + g.size().x
    };
    if plain {
        let color = if row.what == Shown::Full { FAINT() } else { mix(FAINT(), LINK(), 0.4 + 0.6 * hot as u8 as f32) };
        draw(ui, x + 4.0, &label, theme::ui(11.5), color, l.right - x - 4.0, &mut cut);
    }
    let gone = row.va.is_none() && all.x.va.is_some();
    let quiet_name = row.what == Shown::Gap || gone || amend::automatic(&row.name, row.at.offset);
    if !plain && row.what != Shown::Unknown {
        let g = galley(ui, &row.name, if row.what == Shown::Gap { theme::ui(11.5) } else { mono(11.5) }, NAME(), f32::INFINITY);
        st.columns.name = st.columns.name.max(g.size().x + INDENT * row.depth as f32);
        // What has nothing beside it may take all the room.
        let room = if told.text.is_empty() && !matches!(row.what, Shown::Again) { l.ty - l.ty_wide } else { l.value } - x - 8.0;
        draw(ui, x + 4.0, &row.name, if row.what == Shown::Gap { theme::ui(11.5) } else { mono(11.5) }, if quiet_name { FAINT() } else { NAME() }, room, &mut cut);
    }

    // ---- Its type and comment ----
    let hint = hint(&ctx, all, row, s, st);
    let ty = row.written(types);
    let mut ty_left = l.ty;
    if !ty.is_empty() && !(row.what == Shown::Unknown && hint.is_some()) {
        let g = galley(ui, &ty, theme::ui(11.0), FAINT(), f32::INFINITY);
        st.columns.ty = st.columns.ty.max(g.size().x);
        let g = galley(ui, &ty, theme::ui(11.0), FAINT(), l.ty_wide.max(30.0));
        ty_left = l.ty - g.size().x;
        cut |= g.elided;
        ui.painter().galley(pos2(ty_left, y - g.size().y / 2.0), g, FAINT());
    }
    if !row.comment.is_empty() {
        let g = galley(ui, &row.comment, aside(11.5), COMMENT(), f32::INFINITY);
        st.columns.comment = st.columns.comment.max(g.size().x + 12.0);
        if l.right > l.ty {
            draw(ui, l.ty + 12.0, &row.comment, aside(11.5), COMMENT(), l.right - l.ty - 12.0, &mut cut);
        }
    }

    // ---- Its value ----
    let room = ty_left - 10.0;
    match row.what {
        Shown::Unknown => cut |= unknown(ui, y, all, row, &told.text, hint.as_ref(), x, room, s, st, shines),
        Shown::Again => _ = draw(ui, l.value, "(again)", theme::ui(11.5), FAINT(), room - l.value, &mut cut),
        _ if told.text.is_empty() => {}
        _ => {
            let own = if gone { FAINT() } else { shines.color.unwrap_or(TEXT()) };
            let color = if told.why { FAINT() } else { mix(own, MOVED(), shines.t) };
            let end = draw(ui, l.value, &told.text, if told.why { theme::ui(11.5) } else { mono(11.5) }, color, room - l.value, &mut cut);
            let whole = |ui: &Ui| end + 10.0 + galley(ui, &told.more, mono(11.5), FAINT(), f32::INFINITY).size().x <= room;
            // The first few letters of it would say nothing.
            if !told.more.is_empty() && (end + 120.0 < room || whole(ui)) {
                let link = matches!(row.what, Shown::Pointer | Shown::Table);
                draw(ui, end + 10.0, &told.more, mono(11.5), if link { DIM() } else { FAINT() }, room - end - 10.0, &mut cut);
            }
        }
    }
    // What is typed into lies over what was there.
    if let Some(c) = &editing
        && let Some((a, b)) = match c.what {
            // Names get longer than those there are, and what is behind it can wait.
            Part::Name => Some((x, (l.value - 8.0).max(x + 120.0))),
            Part::Value => Some((if row.what == Shown::Unknown { x.min(l.value) } else { l.value } - 6.0, room.max(l.value + 60.0))),
            Part::Type => Some(((l.ty - l.ty_wide.max(150.0)).min(ty_left - 6.0), l.ty + 4.0)),
            Part::Comment => Some(((l.right - 200.0).max(l.value), l.right + 4.0)),
            Part::Address | Part::Size => None,
        }
    {
        let r = Rect::from_min_max(pos2(a, r.top()), pos2(b.min(l.right + 4.0), r.bottom()));
        ui.painter().rect_filled(r, 5.0, BG());
        close_cell(edit::cell(ui, r, row, s, types, actions), c, ui, s);
        return hot;
    }

    // ---- What is done with it ----
    menu::row(&resp, row, s, types, hint.as_ref().map(|h| &*h.text));
    let resp = match row.locked {
        _ if !cut && row.locked.is_none() => resp,
        locked => resp.on_hover_ui(|ui| {
            ui.set_max_width(460.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            let mut line = |text: &str, font: FontId, color: Color32| {
                if !text.is_empty() {
                    ui.label(eframe::egui::RichText::new(text).font(font).color(color));
                }
            };
            line(&row.name, mono(11.5), TEXT());
            line(&if told.more.is_empty() { label.clone() } else { format!("{label}  {}", told.more) }, mono(11.5), LINK());
            match &hint {
                Some(h) => {
                    line(&h.text, mono(11.5), TEXT());
                    line(&format!("{} takes it as {}", keys::text(Do::Take), h.types(" and ")), theme::ui(11.5), DIM());
                }
                None => line(&ty, theme::ui(11.5), DIM()),
            }
            line(&row.comment, theme::ui(11.5), COMMENT());
            line(locked.unwrap_or_default(), theme::ui(11.5), FAINT());
        }),
    };
    let twice = resp.double_clicked();
    if resp.clicked() {
        let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        match (shift, ctrl) {
            (true, _) => {
                let from = s.anchor.as_ref().or(s.focus.as_ref()).and_then(|k| p.find(k));
                let to = p.find(&row.key).unwrap_or(0);
                let from = from.unwrap_or(to);
                s.selected = (from.min(to)..=from.max(to)).map(|i| p.row(i).key).collect();
                (s.focus, st.focus) = (Some(row.key.clone()), Some(row.key.clone()));
            }
            (_, true) => {
                if s.selected.is_empty() {
                    s.selected.extend(s.focus.clone());
                }
                let mut to = row.key.clone();
                if !s.selected.remove(&row.key) {
                    s.selected.insert(row.key.clone());
                } else if let Some(k) = s.focus.clone().filter(|k| s.selected.contains(k)).or_else(|| s.selected.first().cloned()) {
                    // The keys are about the row that has the keyboard, so that has to be one of those that are left.
                    (to, st.enters) = (k, true);
                    ctx.request_repaint();
                }
                (s.focus, s.anchor, st.focus) = (Some(to.clone()), Some(to.clone()), Some(to));
            }
            _ => focus(s, st, &row.key),
        }
        if matches!(row.what, Shown::More(_)) && !shift && !ctrl {
            rows::flip(s, row);
            ctx.request_repaint();
        }
    } else if resp.secondary_clicked() && !s.selected.contains(&row.key) {
        focus(s, st, &row.key);
        ui.memory_mut(|m| m.request_focus(id));
    }
    if twice && !plain {
        let what = resp.interact_pointer_pos().map_or(Do::Enter, |p| part(l, p.x));
        // The value of something that unfolds is what is in it.
        ask(&ctx, s, [if what == Do::Value && (opens || row.what == Shown::Call) { Do::Enter } else { what }]);
    }
    resp.contains_pointer()
}

fn focus(s: &mut Pane, st: &mut State, k: &Key) {
    s.selected.clear();
    (s.focus, s.anchor, st.focus) = (Some(k.clone()), Some(k.clone()), Some(k.clone()));
}

/// The field of a cell was drawn. Once it is closed the keyboard goes back to the row, unless it has gone on to
/// another cell.
fn close_cell(open: bool, c: &Cell, ui: &Ui, s: &mut Pane) {
    if open || s.editing.as_ref().is_some_and(|e| e.cell != *c) {
        return;
    }
    s.editing = None;
    if let Some(k) = s.focus.as_ref().or(Some(&c.key).filter(|k| **k != Key::default())) {
        ui.memory_mut(|m| m.request_focus(row_id(k)));
    }
}

/// What bytes that nobody knows may be.
fn hint(ctx: &Context, all: &Rows, r: &Row, s: &mut Pane, st: &mut State) -> Option<guess::Hint> {
    let (va, n) = (r.va?, r.at.len as usize);
    let mut bytes = vec![0; n];
    if r.what != Shown::Unknown || !s.memory.read(va, &mut bytes) {
        return None;
    }
    beyond(ctx, s, st, (r.key.clone(), 0), va, &bytes, |s| {
        let eyes = Eyes { memory: Some(s.memory.eyes()), ..all.eyes };
        guess::hint(&mut s.hints, &eyes, va, &bytes, all.f.yours.types().ptr())
    })
}

/// Bytes in hex, then as letters, then what they may be, as far as there is room. Returns whether there was too
/// little of it for that.
#[expect(clippy::too_many_arguments)]
fn unknown(ui: &Ui, y: f32, all: &Rows, r: &Row, why: &str, hint: Option<&guess::Hint>, name: f32, room: f32, s: &mut Pane, st: &mut State, shines: Shine) -> bool {
    let (l, f) = (&all.l, all.f);
    let n = r.at.len as usize;
    let most = n.max(f.yours.types().ptr() as usize) as f32;
    let mut x = l.bytes.map_or(l.value, |x| x + name - l.name);
    let say = |text: &str, x: f32| {
        text_at(ui, pos2(x, y), text, theme::ui(11.5), FAINT(), room - x);
        false
    };
    let Some(va) = r.va else {
        return say(why, x);
    };
    if !s.memory.there(&(va..va.saturating_add(n as u64))) {
        return say("…", x);
    }
    let bytes = s.memory.bytes(va, n);
    if bytes.iter().all(|b| *b == Byte::NotThen) {
        return say(THEN, x);
    }
    let mode = f.app.settings.colors;
    let font = mono(11.5);
    let color = |b: &Byte| match b {
        Byte::Known(b) => mix(shines.color.unwrap_or(byte_color(*b, mode)), MOVED(), shines.t),
        _ => FAINT(),
    };
    let line = |write: &dyn Fn(&Byte) -> String| {
        let mut job = LayoutJob::default();
        bytes.iter().for_each(|b| job.append(&write(b), 0.0, TextFormat::simple(font.clone(), color(b))));
        ui.painter().layout_job(job)
    };
    let g = line(&|b| match b {
        Byte::Known(b) => format!("{b:02X} "),
        Byte::Unreadable => "?? ".into(),
        Byte::NotThen => "·· ".into(),
    });
    let clip = ui.painter().with_clip_rect(ui.clip_rect().with_max_x(room.min(ui.clip_rect().right())));
    clip.galley(pos2(x, y - g.size().y / 2.0), g, TEXT());
    x += 3.0 * l.w * most + 6.0;
    if l.letters {
        let g = line(&|b| match b {
            Byte::Known(b @ 0x20..=0x7E) => (*b as char).to_string(),
            Byte::Known(_) => ".".into(),
            _ => " ".into(),
        });
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, DIM());
        x += l.w * most + 12.0;
    }
    let known: Vec<u8> = bytes.iter().filter_map(|b| if let Byte::Known(b) = b { Some(*b) } else { None }).collect();
    if l.all && known.len() == n {
        let t = beyond(ui.ctx(), s, st, (r.key.clone(), 1), va, &known, |s| {
            let eyes = Eyes { memory: Some(s.memory.eyes()), ..all.eyes };
            guess::readings(&mut s.hints, &eyes, va, &known, f.yours.types().ptr())
        });
        for text in [Some(t.int), t.float.or(t.double)] {
            text_at(ui, pos2(x, y), text.as_deref().unwrap_or("-"), mono(11.0), FAINT(), COLUMN - 8.0);
            x += COLUMN;
        }
    }
    let Some(h) = hint else { return false };
    let g = galley(ui, &h.text, mono(11.5), DIM(), l.ty - x);
    if x + 24.0 >= l.ty {
        return true;
    }
    ui.painter().galley(pos2(x, y - g.size().y / 2.0), g.clone(), DIM());
    g.elided
}

// ---------------------------------------------------------------- The foot

/// Take bytes that nobody knew anything about as this type. The first time that makes the class.
fn take_as(o: &Object, r: &Row, ty: &str) -> Act {
    let op = Op::Type { at: r.at.clone(), ty: ty.into(), over: Over::Refuse };
    let size = |r: &Row| (r.at.offset + r.at.len).max(rows::RAW as u32);
    match &r.from {
        _ if !r.class.is_empty() => Act::Change { class: r.class.to_string(), ops: vec![op], expect: Expect::default(), say: "" },
        Some((class, at)) => Act::Create { name: String::new(), size: size(r), to: For::Pointer { class: class.to_string(), at: at.clone() }, then: vec![op] },
        None => Act::Create { name: String::new(), size: size(r), to: For::Object(o.at.clone()), then: vec![op] },
    }
}

/// Every way to read the row with the focus, or the one under the pointer. Never higher or lower, so no row
/// moves because of it.
#[expect(clippy::too_many_arguments)]
fn foot(ui: &mut Ui, rect: Rect, f: &Seen, x: &Looked, over: Option<Row>, p: &Plan, s: &mut Pane, st: &mut State, actions: &mut Vec<Action>) {
    ui.painter().hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, LINE()));
    let rows = [rect.top() + 14.0, rect.top() + 32.0];
    let left = rect.left() + PAD;
    if let Some(Choice { text, ways }) = s.choice.clone() {
        let end = text_at(ui, pos2(left, rows[0]), &text, theme::ui(12.0), TEXT(), rect.width() - 2.0 * PAD);
        let line = Rect::from_min_max(pos2(left, rows[0] - 9.0), pos2(end, rows[0] + 9.0));
        ui.interact(line, panes::id("classes-choice-text"), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
        let mut x = left;
        for (i, (label, act)) in ways.into_iter().enumerate() {
            let (end, clicked) = word(ui, pos2(x, rows[1]), panes::id(("classes-choice", i)), label);
            x = end + 16.0;
            if clicked {
                actions.push(Action::Class(act));
                s.choice = None;
            }
        }
        return;
    }
    let unknown = |r: &Row| r.what == Shown::Unknown && r.va.is_some();
    let focused = s.focus.as_ref().and_then(|k| p.find(k)).map(|i| p.row(i));
    let row = focused.clone().filter(unknown).or(over.filter(unknown));
    let Some(r) = row else {
        // Something else has the focus. Where it is and how large says what no row does.
        if let Some(r) = focused.filter(|r| !matches!(r.what, Shown::More(_) | Shown::Full | Shown::Again)) {
            // One of many is called after all of them.
            let name = match &*r.at.name {
                "" => r.name.to_string(),
                all if r.name.starts_with('[') && all != &*r.name => format!("{all}{}", r.name),
                one => one.to_string(),
            };
            let of = format!("{}{}", r.class, if r.class.is_empty() || name.is_empty() { "" } else { "." });
            text_at(ui, pos2(left, rows[0]), &format!("{of}{name} at +{:X}, {}", r.offset, plural(long(f.yours.types(), &r), "byte", "bytes")), theme::ui(11.5), DIM(), rect.width() - 2.0 * PAD);
            let note = r.locked.map(Into::into).unwrap_or_else(|| r.written(f.yours.types()));
            text_at(ui, pos2(left, rows[1]), &note, theme::ui(11.5), FAINT(), rect.width() - 2.0 * PAD);
        }
        return;
    };
    let (va, n, ptr) = (r.va.unwrap_or(0), r.at.len as usize, f.yours.types().ptr());
    let mut bytes = vec![0; n];
    let known = s.memory.read(va, &mut bytes);
    let (view, ev) = (around(f, s, st), f.look.on(f.doc));
    let t = if known {
        beyond(ui.ctx(), s, st, (Key::default(), 1), va, &bytes, |s| {
            let eyes = Eyes { view: &view, image: f.doc.image.as_deref(), doc: Some(f.doc), moment: f.look.moment, ev: Some(&ev), memory: Some(s.memory.eyes()), bytes: None, session: None, locked: "", missing: "" };
            guess::readings(&mut s.hints, &eyes, va, &bytes, ptr)
        })
    } else {
        guess::Readings::default()
    };
    let some = |t: String| (!t.is_empty()).then_some(t);
    // Of more than four bytes the number is that of the first four.
    let int = |signed| read::name(&Type::Prim(Prim::Int(n.min(4) as u8, signed)));
    let ways = [
        ("int", some(t.int), int(true)),
        ("uint", some(t.uint), int(false)),
        ("float", t.float, "float".into()),
        ("double", t.double, "double".into()),
        ("text", t.text, t.letters),
        ("pointer", t.pointer, "void *".into()),
    ];
    // A whole number is wrong if some of it is missing, so where it is narrow the others have to make room.
    let room = rect.width() - 2.0 * PAD;
    let (shares, font) = if room < 360.0 { ([0.0, 0.335, 0.7, 1.0], mono(10.5)) } else { ([0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0], mono(11.5)) };
    for (i, (label, text, ty)) in ways.into_iter().enumerate() {
        let (at, y) = (left + room * shares[i % 3], rows[i / 3]);
        let w = room * (shares[i % 3 + 1] - shares[i % 3]);
        let free = text.is_some() && r.locked.is_none();
        let slot = Rect::from_min_max(pos2(at - 4.0, y - 9.0), pos2(at + w - 8.0, y + 9.0));
        let resp = ui.interact(slot, panes::id(("classes-reading", i)), if free { Sense::click() } else { Sense::hover() });
        if free {
            ui.painter().rect_filled(slot, 4.0, fade(HOVER(), anim::hover(ui.ctx(), resp.id, resp.hovered())));
            ring(ui, slot, &resp);
        }
        let end = text_at(ui, pos2(at, y), label, theme::ui(11.0), FAINT(), w);
        let said = text.as_deref().unwrap_or("-");
        text_at(ui, pos2(end + 6.0, y), said, font.clone(), if text.is_some() { mix(DIM(), TEXT(), 0.6) } else { FAINT() }, slot.right() - end - 8.0);
        resp.widget_info(|| WidgetInfo::labeled(if free { Role::Button } else { Role::Label }, true, format!("Read as {label}: {said}")));
        if free && resp.on_hover_text(format!("{said}\nTake it as {ty}")).clicked() {
            actions.push(Action::Class(take_as(x.o, &r, &ty)));
        }
    }
}

/// The pane has got the keyboard: the row that had it last, else the first one, else the address.
pub(in crate::ui) fn enter(app: &mut App, _ctx: &Context) {
    app.classes.pane.entered = true;
}
