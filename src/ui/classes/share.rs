//! Classes from and for other programs, with a dialog for each way.
//!
//! What a dialog shows is worked out aside, from the text of the user as it is then. So what is taken over in
//! the end is what was looked at, or it is looked at again.
use super::{
    commit::{self, Step, Touched},
    home,
    model::Home,
    subject,
};
use crate::{
    core::jobs::{self, Job},
    re::{
        know::Object,
        source::amend::{self, Yours},
        types::{
            Def, Kind, TypeLib, Types,
            emit::{self, Emitted, Lang},
            parse,
            reclass::{self, Entry, File, Imported, Way},
        },
    },
    ui::{
        anim,
        app::App,
        doc::{Action, Doc},
        panes::View,
        stage,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, Event, Frame, Id, Key, Label, Layout, Modal, Modifiers, RichText, Role, ScrollArea, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Height of a row in the lists, and of a line of code.
const ROW: f32 = 28.0;
const LINE: f32 = 17.0;
/// The most objects that can be open, as `commit` has it.
const TABS: usize = 64;
/// How many places are looked at before it is clear that most of them lead nowhere.
const ASKED: usize = 1000;

pub enum Dialog {
    Import(Box<Import>),
    Export(Box<Export>),
}

/// How far a dialog is.
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Fresh,
    Open,
    Closing,
}

enum Outcome {
    Stay,
    Close,
    /// It has done what it is for.
    Done,
}

pub struct Import {
    phase: Phase,
    name: String,
    reading: Option<Job<Result<File, String>>>,
    file: Option<Arc<File>>,
    /// Why nothing of it can be used.
    wrong: Option<String>,
    /// What was said about names that are taken.
    ways: HashMap<String, Way>,
    planning: Option<(Basis, Job<Plan>)>,
    plan: Option<(Basis, Plan)>,
    /// What becomes of the places in the plan, with the objects that were open then.
    places: Option<(Vec<Object>, Places)>,
    /// The program is of another width, and the user wants them all the same.
    anyway: bool,
    /// Go on as soon as that is possible.
    waiting: bool,
}

/// What a plan was made from. With anything else it is no plan any more.
#[derive(Clone)]
struct Basis {
    source: Arc<str>,
    types: Types,
    ways: HashMap<String, Way>,
}

impl Basis {
    fn is(&self, source: &str, types: &Types, ways: &HashMap<String, Way>) -> bool {
        *self.source == *source && self.ways == *ways && self.types.libs.len() == types.libs.len() && self.types.libs.iter().zip(&types.libs).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

struct Plan {
    clashes: Vec<Clash>,
    imported: Imported,
    /// How many classes and enums are written.
    many: (usize, usize),
    /// Your types afterwards, or why it cannot be done.
    source: Result<String, String>,
    /// What else comes of it.
    also: Vec<String>,
}

/// The places in memory that a file names.
#[derive(Default)]
struct Places {
    touched: Vec<(Home, Touched)>,
    /// How many are opened.
    new: usize,
    /// The first of them, which is shown afterwards.
    first: Option<Object>,
    /// Objects that are open already and get another class.
    also: Vec<String>,
    /// Which are not opened, and why.
    left_out: Vec<String>,
}

#[derive(Clone)]
struct Clash {
    name: String,
    /// It has the same fields.
    same: bool,
    /// It is one of the classes that the user has written, so another can stand in its place.
    own: bool,
    way: Way,
}

pub struct Export {
    phase: Phase,
    lang: Lang,
    /// Every class and whether it is wanted.
    classes: Vec<(String, bool)>,
    /// What the file is called, for that of the classes.
    stem: String,
    writing: Option<(Wanted, Job<Written>)>,
    written: Option<(Wanted, Written)>,
    saving: Option<Job<Option<Result<PathBuf, String>>>>,
}

type Wanted = (Lang, Vec<bool>);

struct Written {
    out: Emitted,
    /// Where each line begins.
    lines: Vec<usize>,
}

// ---- opening

pub(super) fn import(app: &mut App, ctx: &Context, path: &Path) {
    if subject(app).is_none() {
        return app.say(ctx, "Open a file or start a program first", true);
    }
    let from = path.to_path_buf();
    let read = move || {
        let size = std::fs::metadata(&from).map_err(|e| e.to_string())?.len();
        // One that is far too large is not even read.
        let bytes = if size > 1 << 30 { vec![0; (16 << 20) + 1] } else { std::fs::read(&from).map_err(|e| e.to_string())? };
        reclass::open(&bytes)
    };
    app.classes.share = Some(Dialog::Import(Box::new(Import {
        phase: Phase::Fresh,
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        reading: Some(Job::spawn(Doc::wake(ctx), move |_| read())),
        file: None,
        wrong: None,
        ways: HashMap::new(),
        planning: None,
        plan: None,
        places: None,
        anyway: false,
        waiting: false,
    })));
    ctx.request_repaint();
}

pub(super) fn export(app: &mut App, ctx: &Context) {
    let Some(d) = subject(app).and_then(|id| app.docs.iter().find(|d| d.id == id)) else { return app.say(ctx, "Open a file or start a program first", true) };
    let types = &d.know.types;
    let y = Yours::read(&d.project.source, &amend::others(types), types.ptr());
    let classes: Vec<(String, bool)> = y.names().map(|n| (n.to_string(), true)).collect();
    if classes.is_empty() {
        return app.say(ctx, "There are no classes yet", true);
    }
    let stem = Path::new(&d.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    app.classes.share = Some(Dialog::Export(Box::new(Export { phase: Phase::Fresh, lang: Lang::Cpp, classes, stem, writing: None, written: None, saving: None })));
    ctx.request_repaint();
}

// ---- both

fn anchor() -> Id {
    Id::unique("classes-share-anchor")
}

/// Draw the dialog that is open.
pub(super) fn show(app: &mut App, ctx: &Context, actions: &mut Vec<Action>) {
    let id = Id::unique("classes-share");
    let Some(mut open) = app.classes.share.take() else {
        anim::toggle(ctx, id, false, 0.0);
        return;
    };
    let (phase, wide) = match &mut open {
        Dialog::Import(s) => (&mut s.phase, 560.0),
        Dialog::Export(s) => (&mut s.phase, 900.0),
    };
    if *phase == Phase::Fresh {
        *phase = Phase::Open;
        // The keystroke that opened the dialog is not input for it.
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_) | Event::Key { .. })));
        ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
    }
    let closing = *phase == Phase::Closing;
    let t = anim::open(ctx, id, !closing, if closing { 0.09 } else { 0.13 });
    if closing && t <= 0.0 {
        // Whoever asked for it from Classes goes on with the same row. Before, it would not have let the keyboard go.
        app.classes.pane.entered |= ctx.memory(|m| m.focused().is_none()) && app.panes.focused().is_some_and(|p| p.view == View::Classes);
        ctx.request_repaint();
        return;
    }
    // Something has to have the keys, or those behind would.
    if !closing && ctx.memory(|m| m.focused().is_none()) {
        ctx.memory_mut(|m| m.request_focus(anchor()));
    }
    let area = Modal::default_area(id).anchor(Align2::CENTER_CENTER, vec2(0.0, 8.0 * (1.0 - t))).fade_in(false).interactable(!closing);
    let frame = Frame::NONE.inner_margin(22.0).fill(fade(RAISED(), t)).stroke(Stroke::new(1.0, fade(LINE_STRONG(), t))).corner_radius(14.0).shadow(egui::Shadow {
        offset: [0, 14],
        blur: 44,
        spread: 0,
        color: fade(SHADOW(), t),
    });
    let screen = ctx.content_rect();
    stage::scrim(ctx, t);
    let r = Modal::new(id).area(area).frame(frame).backdrop_color(Color32::TRANSPARENT).show(ctx, |ui| {
        ui.multiply_opacity(t);
        ui.set_width(f32::min(wide, screen.width() - 80.0));
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.visuals_mut().panel_fill = RAISED();
        let at = egui::Rect::from_min_size(ui.cursor().min, vec2(1.0, 1.0));
        ui.interact(at, anchor(), Sense::focusable_noninteractive());
        match &mut open {
            Dialog::Import(s) => s.show(ui, app, actions, closing),
            Dialog::Export(s) => s.show(ui, app, actions, closing),
        }
    });
    sheet(ctx, &r, t);
    let asked = r.should_close();
    let phase = match &mut open {
        Dialog::Import(s) => &mut s.phase,
        // The dialog of Windows stands in front of it.
        Dialog::Export(s) if s.saving.is_some() => return app.classes.share = Some(open),
        Dialog::Export(s) => &mut s.phase,
    };
    if !closing && (asked || !matches!(r.inner, Outcome::Stay)) {
        *phase = Phase::Closing;
        ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
        ctx.request_repaint();
    }
    app.classes.share = Some(open);
}

fn heading(ui: &mut Ui, text: &str, more: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let x = text_at(ui, r.left_center(), text, title(16.0), TEXT(), r.width());
    text_at(ui, pos2(x + 12.0, r.center().y + 1.0), more, theme::ui(12.0), FAINT(), r.right() - x - 12.0);
    ui.add_space(12.0);
}

fn paragraph(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(Label::new(RichText::new(text).font(theme::ui(13.0)).color(color)).wrap());
}

/// A line of a list, with all of it under the pointer where it does not fit.
fn told(ui: &mut Ui, text: &str, color: Color32) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
    let g = galley(ui, text, theme::ui(12.0), color, r.width());
    let whole = !g.elided;
    ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, color);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    if !whole {
        resp.on_hover_text(text);
    }
}

/// The first of many lines, and how many more there are.
fn lines(ui: &mut Ui, all: &[&String]) {
    all.iter().take(500).for_each(|l| told(ui, l, DIM()));
    if all.len() > 500 {
        told(ui, &format!("and {} more", commas(all.len() as u64 - 500)), FAINT());
    }
}

/// Text that is in the way of nothing, such as the head of a list.
fn small(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(text).font(medium(12.0)).color(DIM()));
    ui.add_space(5.0);
}

/// Enter, unless a button has the keyboard and takes it as a click.
fn enter(ui: &Ui) -> bool {
    ui.memory(|m| m.focused().is_none_or(|f| f == anchor())) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
}

/// The keys that move in a list, while no button has the keyboard.
fn moves(ui: &mut Ui, page: f32) {
    if ui.memory(|m| m.focused().is_some_and(|f| f != anchor())) {
        return;
    }
    let by = [(Key::ArrowUp, 3.0 * LINE), (Key::ArrowDown, -3.0 * LINE), (Key::PageUp, page), (Key::PageDown, -page), (Key::Home, 1e9), (Key::End, -1e9)];
    let by: f32 = ui.input_mut(|i| by.iter().filter(|(k, _)| i.consume_key(Modifiers::NONE, *k)).map(|(_, d)| d).sum());
    if by != 0.0 {
        ui.scroll_with_delta(vec2(0.0, by));
    }
}

// ---- in

impl Import {
    fn show(&mut self, ui: &mut Ui, app: &mut App, actions: &mut Vec<Action>, closing: bool) -> Outcome {
        heading(ui, "Import from ReClass", &self.name);
        let entered = !closing && enter(ui);
        if let Some(job) = &self.reading {
            match job.poll() {
                jobs::Poll::Pending => {}
                jobs::Poll::Ready(Ok(f)) => (self.file, self.reading) = (Some(Arc::new(f)), None),
                jobs::Poll::Ready(Err(e)) => (self.wrong, self.reading) = (Some(e), None),
                jobs::Poll::Failed => (self.wrong, self.reading) = (Some("This file cannot be read".into()), None),
            }
        }
        let doc = subject(app).and_then(|id| app.docs.iter().find(|d| d.id == id));
        let place = doc.and_then(|d| Some((d, home(app, d.id)?)));
        let place = place.and_then(|(d, h)| app.project_at(&h).map(|p| (d, h.clone(), p)));
        if place.is_none() && !closing {
            self.wrong = Some("The program is gone".into());
        }
        if let Some(e) = &self.wrong {
            paragraph(ui, e, ERROR());
            let (_, cancel) = footer(ui, None, "Close");
            return if cancel || entered { Outcome::Close } else { Outcome::Stay };
        }
        let (Some(file), Some((d, home, project))) = (self.file.clone(), place) else {
            paragraph(ui, "Reading…", DIM());
            let (_, cancel) = footer(ui, Some(("Import", Some("The file is still being read"))), "Cancel");
            return if cancel { Outcome::Close } else { Outcome::Stay };
        };
        let ready = !d.describing();
        let (id, wide) = (d.id, d.know.types.ptr() == 8);
        self.think(ui.ctx(), &file, &project.source, &d.know.types, ready);
        // The program goes on meanwhile, but only another tab makes a difference here.
        if let Some((_, p)) = &self.plan && self.places.as_ref().is_none_or(|(open, _)| *open != project.objects) {
            self.places = Some((project.objects.clone(), places(app, id, &p.imported.objects, &project.objects)));
        }
        let current = ready && self.plan.as_ref().is_some_and(|(b, _)| b.is(&project.source, &d.know.types, &self.ways));

        // What is in it.
        let (classes, enums) = file.counts();
        let mut counts = vec![plural(classes as u64, "class", "classes")];
        if enums > 0 {
            counts.push(plural(enums as u64, "enum", "enums"));
        }
        if let Some((_, p)) = self.places.as_ref().filter(|p| p.1.new > 0) {
            counts.push(plural(p.new as u64, "place in memory", "places in memory"));
        }
        paragraph(ui, &listed(&counts), TEXT());
        let foreign = file.wide.is_some_and(|w| w != wide);
        if foreign {
            ui.add_space(10.0);
            paragraph(ui, &format!("These classes are for {}-bit programs", if wide { 32 } else { 64 }), WARN());
            switch(ui, "Import them all the same", &mut self.anyway);
        }
        let mut problem = None;
        if let (Some((_, p)), Some((_, at))) = (&self.plan, &self.places) {
            let room = (ui.ctx().content_rect().height() - if foreign { 330.0 } else { 270.0 }).clamp(80.0, 380.0);
            let ways = &mut self.ways;
            ScrollArea::vertical().id_salt("classes-import").max_height(room).show(ui, |ui| {
                ui.set_width(ui.available_width() - 12.0);
                moves(ui, room);
                if !p.clashes.is_empty() {
                    small(ui, "These names are taken");
                    if p.clashes.len() > 1 {
                        clash(ui, "All of them", "", None, p.clashes.iter().any(|c| c.own), &mut |way| {
                            ways.extend(p.clashes.iter().filter(|c| c.own || way != Way::Take).map(|c| (c.name.clone(), way)));
                        });
                    }
                    let (from, step) = (ui.cursor().top(), ROW);
                    let clip = ui.clip_rect();
                    // Only those that can be seen are drawn: there may be thousands.
                    let first = (((clip.top() - from) / step).floor().max(0.0) as usize).min(p.clashes.len());
                    let last = (((clip.bottom() - from) / step).ceil().max(0.0) as usize).clamp(first, p.clashes.len());
                    ui.add_space(first as f32 * step);
                    for c in &p.clashes[first..last] {
                        let more = if c.same { "exists already and is the same" } else { "exists already" };
                        clash(ui, &c.name, more, Some(c.way), c.own, &mut |way| _ = ways.insert(c.name.clone(), way));
                    }
                    ui.add_space((p.clashes.len() - last) as f32 * step);
                }
                let also: Vec<&String> = p.also.iter().chain(&at.also).collect();
                if !also.is_empty() {
                    small(ui, "What else changes");
                    lines(ui, &also);
                }
                let left: Vec<&String> = p.imported.left_out.iter().chain(&at.left_out).collect();
                if !left.is_empty() {
                    small(ui, "What is not taken over as it is");
                    lines(ui, &left);
                }
            });
            problem = p.source.as_ref().err().cloned();
            if let Some(e) = &problem {
                ui.add_space(10.0);
                paragraph(ui, e, ERROR());
            }
        }
        if self.waiting && !current {
            ui.add_space(10.0);
            paragraph(ui, if ready { "Reading…" } else { "The types of the program are still being read. It goes on after that" }, DIM());
        }
        let nothing = self.plan.as_ref().is_some_and(|(_, p)| p.many == (0, 0)) && self.places.as_ref().is_some_and(|(_, p)| p.touched.is_empty());
        let no = if foreign && !self.anyway {
            Some("Say first that you want them all the same")
        } else if problem.is_some() {
            Some("This cannot be done")
        } else if nothing {
            Some("There is nothing to import")
        } else {
            None
        };
        let (go, cancel) = footer(ui, Some(("Import", no)), "Cancel");
        if cancel {
            return Outcome::Close;
        }
        self.waiting |= no.is_none() && (go || entered);
        self.waiting &= no.is_none() && !closing;
        if !self.waiting || !current {
            return Outcome::Stay;
        }
        self.waiting = false;
        let was = project.source.clone();
        let Some((_, plan)) = &self.plan else { return Outcome::Stay };
        // The program may have moved something since they were looked at.
        let at = places(app, id, &plan.imported.objects, &project.objects);
        drop(project);
        match take(app, ui.ctx(), home, was, plan, at) {
            Ok(()) => {
                actions.push(Action::Reveal(View::Classes));
                Outcome::Done
            }
            Err(why) => {
                app.say(ui.ctx(), why, true);
                Outcome::Stay
            }
        }
    }

    /// Find out what would come of it, unless that is known.
    fn think(&mut self, ctx: &Context, file: &Arc<File>, source: &str, types: &Types, ready: bool) {
        if let Some((basis, job)) = &self.planning {
            match job.poll() {
                jobs::Poll::Pending => return,
                jobs::Poll::Ready(p) => {
                    self.plan = Some((basis.clone(), p));
                    self.places = None;
                    self.planning = None;
                }
                jobs::Poll::Failed => return self.wrong = Some("This file cannot be read".into()),
            }
        }
        if !ready || self.plan.as_ref().is_some_and(|(b, _)| b.is(source, types, &self.ways)) {
            return;
        }
        let basis = Basis { source: source.into(), types: types.clone(), ways: self.ways.clone() };
        let (file, b) = (file.clone(), basis.clone());
        self.planning = Some((basis, Job::spawn(Doc::wake(ctx), move |_| plan(&file, &b))));
    }
}

/// Buttons on the right: the one that matters, and the one that does nothing.
fn footer(ui: &mut Ui, go: Option<(&str, Option<&str>)>, no: &str) -> (bool, bool) {
    let (mut yes, mut cancel) = (false, false);
    ui.add_space(20.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        if let Some((label, why)) = go {
            let r = ui.add_enabled_ui(why.is_none(), |ui| button(ui, label, Tone::Primary).clicked());
            yes = r.inner;
            if let Some(why) = why {
                r.response.on_hover_text(why);
            }
        }
        cancel = button(ui, no, Tone::Quiet).clicked();
    });
    (yes, cancel)
}

/// `a, b and c`.
fn listed(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [front @ .., last] => format!("{} and {last}", front.join(", ")),
    }
}

/// A name that is taken, with what can be done about it.
fn clash(ui: &mut Ui, name: &str, more: &str, now: Option<Way>, own: bool, say: &mut dyn FnMut(Way)) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let mut u = ui.new_child(UiBuilder::new().max_rect(r).layout(Layout::right_to_left(Align::Center)));
    u.spacing_mut().item_spacing.x = 6.0;
    let all = [(Way::LeaveOut, "Leave out", "What is there already is used in its place"), (Way::Take, "Replace", "What is there already goes"), (Way::Rename, "Rename", "It gets a name that is free")];
    let mut left = r.right();
    for (way, label, tip) in all.into_iter().filter(|w| own || w.0 != Way::Take) {
        let c = chip(&mut u, label, now == Some(way), tip);
        c.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, now == Some(way), format!("{label} {name}")));
        left = c.rect.left();
        if c.clicked() {
            say(way);
        }
    }
    let x = text_at(ui, r.left_center(), name, if now.is_some() { mono(12.5) } else { theme::ui(12.5) }, TEXT(), (left - r.left()) * 0.6);
    text_at(ui, pos2(x + 8.0, r.center().y), more, theme::ui(12.0), FAINT(), (left - x - 16.0).max(0.0));
}

/// What becomes of the places that a file names, while `open` are the objects that are open. Each is said by its
/// class, so that somebody can look for it in ReClass.
fn places(app: &App, doc: u64, all: &[Object], open: &[Object]) -> Places {
    let mut out = Places::default();
    // Who has a place already, as the file writes it and as it is kept here.
    let mut whose: HashMap<String, &str> = HashMap::new();
    for (i, o) in all.iter().enumerate() {
        let mut leave = |why: String| out.left_out.push(format!("{}: {why}, so no tab is opened for it", o.ty));
        if let Some(other) = whose.get(&o.at) {
            leave(format!("{other} is at the same place"));
            continue;
        }
        if i >= ASKED {
            leave("There are too many places".into());
            continue;
        }
        let mut touched = match commit::opened(app, doc, &o.at, &o.ty, true) {
            Ok(touched) => touched,
            Err(_) if open.len() >= TABS => {
                leave(format!("{TABS} are open already"));
                continue;
            }
            Err(why) => {
                leave(format!("{} cannot be found. {why}", o.at));
                continue;
            }
        };
        let Some((_, Touched::Object(was, Some(now)))) = touched.first() else {
            // It is open, as one of the same class.
            whose.insert(o.at.clone(), &o.ty);
            continue;
        };
        if let Some(other) = whose.get(&now.at) {
            leave(format!("{other} is at the same place"));
            continue;
        }
        match was {
            None if open.len() + out.new >= TABS => {
                leave(format!("Only {TABS} can be open"));
                continue;
            }
            None => out.new += 1,
            Some(was) if was.ty.is_empty() || was.ty == now.ty => {}
            Some(was) => out.also.push(format!("{} is open as {} and becomes {}", now.at, was.ty, now.ty)),
        }
        whose.extend([(o.at.clone(), &*o.ty), (now.at.clone(), &*o.ty)]);
        out.first.get_or_insert_with(|| now.clone());
        out.touched.append(&mut touched);
    }
    out
}

/// Take it over, as one step.
fn take(app: &mut App, ctx: &Context, home: Home, was: String, plan: &Plan, places: Places) -> Result<(), String> {
    let source = plan.source.clone()?;
    let mut touched = vec![];
    if source != was {
        touched.push((home.clone(), Touched::Source(was, source)));
    }
    touched.extend(places.touched);
    if !app.edit_classes(ctx, &touched, false) {
        return Err(amend::Refusal::Stale.to_string());
    }
    if !touched.is_empty() {
        app.classes.history.record(Step::Said(touched));
    }
    // There may be others at the same place.
    let tab = places.first.and_then(|first| app.project_at(&home)?.objects.iter().position(|o| *o == first));
    if let Some(n) = tab {
        app.classes.pane.tab.insert(home, n);
    }
    let (classes, enums) = plan.many;
    let mut all = vec![];
    if classes > 0 {
        all.push(plural(classes as u64, "class", "classes"));
    }
    if enums > 0 {
        all.push(plural(enums as u64, "enum", "enums"));
    }
    if places.new > 0 {
        all.push(plural(places.new as u64, "place in memory", "places in memory"));
    }
    let said = if all.is_empty() { "Everything was there already".into() } else { format!("Imported {}", listed(&all)) };
    app.say(ctx, said, false);
    Ok(())
}

/// Fields as somebody sees them: name, offset and type.
fn fields(d: &Def) -> Vec<(&str, u32, String)> {
    match &d.kind {
        Kind::Struct(f) | Kind::Union(f) => f.iter().map(|f| (&*f.name, f.offset, crate::re::types::read::name(&f.ty))).collect(),
        Kind::Enum { values, .. } => values.iter().map(|(n, v)| (&**n, 0, v.to_string())).collect(),
        Kind::Alias(t) => vec![("", 0, crate::re::types::read::name(t))],
    }
}

/// Without the types whose name only says where they stand.
fn same(a: &Def, b: &Def) -> bool {
    let (x, y) = (fields(a), fields(b));
    let own = |t: &str| t.contains("::");
    a.size == b.size && x.len() == y.len() && x.iter().zip(&y).all(|(x, y)| (x.0, x.1) == (y.0, y.1) && (x.2 == y.2 || own(&x.2) && own(&y.2)))
}

/// Names that the text gives another meaning before anything is compiled.
fn defined(source: &str) -> HashSet<&str> {
    let word = |l: &str| l.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(l.len());
    source.lines().filter_map(|l| l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("define")?.strip_prefix([' ', '\t'])).map(|l| l.trim_start()).map(|l| &l[..word(l)]).collect()
}

fn plan(file: &File, basis: &Basis) -> Plan {
    let ptr = basis.types.ptr();
    let y = Yours::read(&basis.source, &amend::others(&basis.types), ptr);
    let mut known = y.types().clone();
    if known.libs.is_empty() {
        known.libs.push(Arc::new(TypeLib::new("", ptr)));
    }
    let never: HashSet<&str> = parse::builtins(ptr).map(|b| b.0).chain(defined(&basis.source)).collect();
    let taken = |n: &str| never.contains(n) || known.get(n).is_some();
    let clashing: Vec<&Entry> = file.entries.iter().filter(|e| !never.contains(&*e.name) && known.get(&e.name).is_some()).collect();
    let mut alike = HashSet::new();
    if !clashing.is_empty() {
        // As they would be on their own.
        let alone = file.written(&known, &|_| Way::Take, &|_| false).0.source;
        let alone = parse::lenient("", &alone, ptr, &Types::default()).0;
        alike.extend(clashing.iter().filter(|e| alone.get(&e.name).zip(known.get(&e.name)).is_some_and(|(a, b)| same(a, b))).map(|e| e.name.clone()));
    }
    let clashes = clashing.iter().map(|e| {
        let same = alike.contains(&e.name);
        let own = y.names().any(|n| n == e.name) && matches!(e.what, reclass::Body::Class(_));
        let way = basis.ways.get(&e.name).copied().unwrap_or(if same { Way::LeaveOut } else { Way::Rename });
        Clash { name: e.name.clone(), same, own, way: if own || way != Way::Take { way } else { Way::Rename } }
    });
    let clashes: Vec<Clash> = clashes.collect();
    let ways: HashMap<&str, Way> = clashes.iter().map(|c| (&*c.name, c.way)).collect();
    let (imported, names) = file.written(&known, &|e| ways.get(&*e.name).copied().unwrap_or(Way::Rename), &taken);
    let mut many = (0, 0);
    let mut also = vec![];
    for (e, name) in file.entries.iter().zip(&names) {
        if ways.get(&*e.name) != Some(&Way::LeaveOut) {
            *if matches!(e.what, reclass::Body::Class(_)) { &mut many.0 } else { &mut many.1 } += 1;
        }
        if e.name != *name {
            also.push(format!("{} becomes {name}", e.name));
        }
    }
    let gone: Vec<&str> = clashes.iter().filter(|c| c.way == Way::Take).map(|c| &*c.name).collect();
    let source = if imported.source.trim().is_empty() {
        Ok(basis.source.to_string())
    } else if gone.is_empty() {
        amend::append(&y, &imported.source).map(|a| a.new.source().to_string()).map_err(|e| e.to_string())
    } else {
        instead(&y, &gone, &imported.source, &mut also)
    };
    Plan { clashes, imported, many, source, also }
}

/// The text with new classes in the place of some. Others may hold them, so they have to come before those.
fn instead(y: &Yours, gone: &[&str], text: &str, also: &mut Vec<String>) -> Result<String, String> {
    let was = &**y.source();
    let mut cuts = vec![];
    for name in gone {
        let c = y.class(name).map_err(|e| format!("{name}: {e}"))?;
        cuts.push(packed(was, c.range.clone()));
    }
    cuts.sort_by_key(|c| c.start);
    cuts.dedup();
    if cuts.windows(2).any(|w| w[0].end > w[1].start) {
        return Err("One of them is written inside of another. Leave it out or rename it".into());
    }
    let end = if was.contains("\r\n") { "\r\n" } else { "\n" };
    let text = text.trim().replace('\n', end);
    // `None` puts them behind everything.
    let with = |place: Option<usize>| {
        let mut out = String::with_capacity(was.len() + text.len());
        let mut at = 0;
        for (i, c) in cuts.iter().enumerate() {
            out += &was[at..c.start];
            if place == Some(i) {
                out += &text;
                at = c.end;
            } else {
                // Its empty line goes with it.
                let rest = &was[c.end..];
                at = c.end + (rest.len() - rest.trim_start_matches(['\r', '\n']).len());
            }
        }
        out += &was[at..];
        if place.is_none() {
            out.truncate(out.trim_end().len());
            if !out.is_empty() {
                out += end;
                out += end;
            }
            out += &text;
            out += end;
        }
        out
    };
    let others = amend::others(y.types());
    let ptr = y.types().ptr();
    let plain = |p: &str| p.split_once(": ").filter(|p| p.0.starts_with("line ")).map_or(p, |p| p.1).to_string();
    let mut why = None;
    for place in [Some(0), None, Some(cuts.len() - 1)] {
        let new = Yours::read(&with(place), &others, ptr);
        let mut old: Vec<String> = y.problems().iter().map(|p| plain(p)).collect();
        let problem = new.problems().iter().map(|p| plain(p)).find(|p| match old.iter().position(|o| o == p) {
            Some(i) => {
                old.swap_remove(i);
                false
            }
            None => true,
        });
        if let Some(p) = problem {
            why.get_or_insert(p);
            continue;
        }
        // Each has to be read there as it is on its own, and all others have to be there still.
        let alone = parse::lenient("", &text, ptr, new.types()).0;
        let fine = alone.defs.iter().filter(|d| !d.name.contains("::")).all(|d| new.types().get(&d.name).is_some_and(|n| same(n, d)));
        if !fine || y.names().any(|n| new.names().all(|m| m != n)) {
            continue;
        }
        for n in y.names().filter(|n| !gone.contains(n)) {
            let size = |t: &Types| t.get(n).map_or(0, |d| d.size);
            let (a, b) = (size(y.types()), size(new.types()));
            if a != b {
                also.push(format!("{n} holds one of them and has {b:#X} bytes instead of {a:#X}"));
            }
        }
        return Ok(new.source().to_string());
    }
    Err(why.unwrap_or_else(|| "They cannot be put in the place of the others. Rename them, or leave them out".into()))
}

/// The bytes of a declaration, with the packing that is there for it alone.
fn packed(text: &str, r: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let before = text[..r.start].trim_end().rsplit('\n').next().unwrap_or("");
    let rest = text[r.end..].trim_start();
    let behind = rest.split_inclusive('\n').next().unwrap_or("").trim_end();
    let start = text[..r.start].trim_end().len() - before.len();
    if before.trim().starts_with("#pragma pack(push") && behind == "#pragma pack(pop)" { start..text.len() - rest.len() + behind.len() } else { r }
}

// ---- out

fn extension(lang: Lang) -> &'static str {
    match lang {
        Lang::C => "h",
        Lang::Cpp => "hpp",
        Lang::Rust => "rs",
        Lang::CSharp => "cs",
    }
}

impl Export {
    fn show(&mut self, ui: &mut Ui, app: &mut App, actions: &mut Vec<Action>, closing: bool) -> Outcome {
        heading(ui, "Export classes", "");
        let entered = !closing && self.saving.is_none() && enter(ui);
        segmented(ui, "classes-export", &[(Lang::Cpp, "C++"), (Lang::C, "C"), (Lang::Rust, "Rust"), (Lang::CSharp, "C#")], &mut self.lang);
        ui.add_space(12.0);
        self.write(ui.ctx(), app);
        let height = (ui.ctx().content_rect().height() - 300.0).clamp(120.0, 460.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let list = 220.0f32.min(r.width() * 0.35);
        let left = egui::Rect::from_min_size(r.min, vec2(list, height));
        let right = egui::Rect::from_min_max(pos2(left.right() + 14.0, r.top()), r.max);
        self.list(&mut ui.new_child(UiBuilder::new().id_salt("list").max_rect(left).layout(Layout::top_down(Align::Min))));
        ui.painter().rect_filled(right, 8.0, BG());
        let inner = right.shrink2(vec2(12.0, 8.0));
        self.preview(&mut ui.new_child(UiBuilder::new().id_salt("preview").max_rect(inner).layout(Layout::top_down(Align::Min))));
        let wanted = self.wanted();
        let done = self.written.as_ref().filter(|w| w.0 == wanted).map(|w| &w.1.out);
        if let Some(left) = self.written.as_ref().map(|w| &w.1.out.left_out).filter(|l| !l.is_empty()) {
            small(ui, "What this language cannot say");
            ScrollArea::vertical().id_salt("classes-export-left").max_height(63.0).show_rows(ui, 21.0, left.len(), |ui, rows| {
                ui.set_width(ui.available_width() - 12.0);
                rows.for_each(|i| told(ui, &left[i], DIM()));
            });
        }
        ui.add_space(20.0);
        let ready = done.is_some_and(|o| !o.text.is_empty());
        let (mut copy, mut save, mut close) = (entered, false, false);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(ready && self.saving.is_none(), |ui| {
                copy |= button(ui, "Copy", Tone::Primary).clicked();
                save = button(ui, "Save…", Tone::Quiet).clicked();
            });
            close = button(ui, "Close", Tone::Quiet).clicked();
        });
        copy |= !closing && ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)));
        if let Some(out) = done.filter(|_| ready) {
            if copy {
                actions.push(Action::CopyText(out.text.clone(), "Classes copied"));
            }
            if save && self.saving.is_none() {
                self.saving = Some(ask(ui.ctx(), app, &self.stem, self.lang, out.text.clone()));
            }
        }
        if let Some(job) = &self.saving {
            match job.poll() {
                jobs::Poll::Pending => {}
                jobs::Poll::Ready(r) => {
                    self.saving = None;
                    match r {
                        Some(Ok(path)) => {
                            app.say(ui.ctx(), format!("Saved {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), false);
                            return Outcome::Done;
                        }
                        Some(Err(why)) => app.say(ui.ctx(), format!("Could not save: {why}"), true),
                        None => {}
                    }
                }
                jobs::Poll::Failed => self.saving = None,
            }
        }
        if close { Outcome::Close } else { Outcome::Stay }
    }

    fn wanted(&self) -> Wanted {
        (self.lang, self.classes.iter().map(|c| c.1).collect())
    }

    /// Write what is wanted, unless that is there.
    fn write(&mut self, ctx: &Context, app: &App) {
        if let Some((wanted, job)) = &self.writing {
            match job.poll() {
                jobs::Poll::Pending => return,
                jobs::Poll::Ready(w) => self.written = Some((wanted.clone(), w)),
                jobs::Poll::Failed => self.written = Some((wanted.clone(), Written { out: Emitted { text: String::new(), left_out: vec!["This did not work".into()] }, lines: vec![] })),
            }
            self.writing = None;
        }
        let wanted = self.wanted();
        if self.written.as_ref().is_some_and(|w| w.0 == wanted) {
            return;
        }
        let Some(d) = subject(app).and_then(|id| app.docs.iter().find(|d| d.id == id)) else { return };
        let (types, source, lang) = (d.know.types.clone(), d.project.source.clone(), self.lang);
        let roots: Vec<String> = self.classes.iter().filter(|c| c.1).map(|c| c.0.clone()).collect();
        let job = Job::spawn(Doc::wake(ctx), move |_| {
            // From the text itself: what is known of it may still be on its way.
            let y = Yours::read(&source, &amend::others(&types), types.ptr());
            let roots: Vec<&str> = roots.iter().map(|r| &**r).collect();
            let out = emit::own(&y, &roots, lang);
            let lines = std::iter::once(0).chain(out.text.match_indices('\n').map(|m| m.0 + 1)).filter(|&i| i < out.text.len()).collect();
            Written { out, lines }
        });
        self.writing = Some((wanted, job));
    }

    fn list(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let all = self.classes.iter().all(|c| c.1);
        if tick(ui, &plural(self.classes.len() as u64, "class", "classes"), all, false) {
            self.classes.iter_mut().for_each(|c| c.1 = !all);
        }
        ui.add_space(4.0);
        let height = ui.available_height();
        ScrollArea::vertical().id_salt("classes-export-list").max_height(height).auto_shrink(false).show_rows(ui, ROW, self.classes.len(), |ui, rows| {
            ui.set_width(ui.available_width() - 12.0);
            for c in &mut self.classes[rows] {
                if tick(ui, &c.0, c.1, true) {
                    c.1 = !c.1;
                }
            }
        });
    }

    fn preview(&self, ui: &mut Ui) {
        let Some((_, w)) = &self.written else { return paragraph(ui, "Writing…", DIM()) };
        if w.lines.is_empty() {
            return paragraph(ui, "Choose a class", DIM());
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let height = ui.available_height();
        ScrollArea::vertical().id_salt(("classes-export-text", extension(self.lang))).max_height(height).auto_shrink(false).show_rows(ui, LINE, w.lines.len(), |ui, rows| {
            moves(ui, height - LINE);
            for i in rows {
                let till = w.lines.get(i + 1).copied().unwrap_or(w.out.text.len());
                let line = w.out.text[w.lines[i]..till].trim_end();
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, LINE), Sense::hover());
                let (code, note) = line.split_at(line.find("//").unwrap_or(line.len()));
                let x = text_at(ui, r.left_center(), code, mono(12.0), TEXT(), r.width());
                text_at(ui, pos2(x, r.center().y), note, mono(12.0), COMMENT(), (r.right() - x).max(0.0));
            }
        });
    }
}

/// A row that is wanted or not.
fn tick(ui: &mut Ui, name: &str, on: bool, code: bool) -> bool {
    let (r, resp) = row(ui, ROW, false);
    let sign = if on { ph::CHECK_SQUARE } else { ph::SQUARE };
    ui.painter().text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, sign, icon(16.0), if on { LINK() } else { FAINT() });
    text_at(ui, r.left_center() + vec2(32.0, 0.0), name, if code { mono(12.5) } else { theme::ui(12.5) }, if on { TEXT() } else { DIM() }, r.width() - 38.0);
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, name));
    resp.clicked()
}

/// Ask where to, and write it there.
fn ask(ctx: &Context, app: &App, stem: &str, lang: Lang, text: String) -> Job<Option<Result<PathBuf, String>>> {
    let dir = app.doc().and_then(|d| d.buffer.path.as_ref()).and_then(|p| p.parent()).map(Path::to_path_buf);
    let ext = extension(lang);
    let name = if stem.is_empty() { format!("classes.{ext}") } else { format!("{stem}_classes.{ext}") };
    let choose = move || {
        let mut d = rfd::FileDialog::new().set_file_name(name).add_filter(match lang { Lang::C => "C", Lang::Cpp => "C++", Lang::Rust => "Rust", Lang::CSharp => "C#" }, &[ext]);
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        let path = d.save_file()?;
        Some(std::fs::write(&path, &text).map(|_| path).map_err(|e| e.to_string()))
    };
    // macOS insists on the main thread; elsewhere the window keeps animating.
    if cfg!(target_os = "macos") {
        let r = choose();
        Job::spawn(Doc::wake(ctx), move |_| r)
    } else {
        Job::spawn(Doc::wake(ctx), move |_| choose())
    }
}
