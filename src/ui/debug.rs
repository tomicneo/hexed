//! The debugger's controls: toolbar, registers, stack, breakpoints, and how to start.
//!
//! Everything is drawn from an immutable `dbg::View`; what the user does goes out as `Action`s.
use super::{
    anim,
    app::App,
    commands::{self, Cmd},
    doc::{Action, Doc},
    learn,
    look::{Look, Phase},
    moment as past, panes, session,
    settings::Settings,
    unpack,
};
use crate::{
    dbg::{
        Batch, Breakpoint, Command, Entry, Launch, Module, Place, Session, SharedMemory, Status, Then, Trigger, View, What,
        journal::{self, Journal},
        moment::{Moment, When},
        recording::Recording,
        story::{self, Story},
    },
    re::{
        call, flow,
        phrase::Link,
        seen::{Build, Folder, Store},
    },
};
use eframe::egui::{Context, Id, Ui};
use std::{path::{Path, PathBuf}, sync::Arc};

mod bar;
pub mod kept;
pub(in crate::ui) mod lists;
pub(in crate::ui) mod names;
pub(in crate::ui) mod panel;
mod registers;
mod stack;
mod start;
mod variables;

pub use bar::allowed;
pub(super) use bar::describe;
pub(super) use lists::kind;
pub use panel::{Tab, Typed, ago, area, count, edit, enter, over, strip};
pub use stack::declared;
pub use start::{can_run, start};

/// Which start dialog is open.
#[derive(Clone, PartialEq, Debug)]
pub enum Start {
    /// Confirm before running a program: it runs for real, with the user's rights.
    Launch(Launch),
    Attach { filter: String },
}

#[derive(Default)]
pub struct Debugger {
    pub session: Option<Session>,
    pub start: Option<Start>,
    /// The debugger on its way to a program that is looked at. That goes on until it is there, or for good if
    /// Windows refuses. With it the breakpoints that it was given on the way.
    pub(super) joining: Option<(Session, Vec<Breakpoint>)>,
    /// Why the last one could not attach, for whoever waits for it.
    pub(super) refused: Option<String>,
    /// What hexed had to say about a program that is only looked at, such as that it could not write somewhere.
    /// There is no log one would read then, so the app says it.
    pub(super) remarks: Vec<String>,
    /// Kept between runs. While a program is debugged its `View::breakpoints` are the truth. While one is only
    /// looked at these are, since it has none.
    pub breakpoints: Vec<Breakpoint>,
    /// Id of the document showing the program's memory.
    pub memory_doc: Option<u64>,
    /// What the controls remember between frames.
    pub state: State,
    pub told: Told,
    /// Builds of which something new was seen. The app passes it on to the documents.
    pub changed: Vec<Build>,
    /// What other files remember.
    pub past: past::State,
    pub learn: learn::State,
    pub kept: kept::State,
    pub unpack: unpack::State,
}

/// What the program has told so far. Drawing reads it through `Look`.
#[derive(Default)]
pub struct Told {
    /// The newest view.
    now: Option<Arc<View>>,
    /// The one everything is drawn from: the last stop, or an earlier one that was asked for.
    pub moment: Option<Moment>,
    /// The last stop, while `moment` is an earlier one.
    present: Option<Moment>,
    pub journal: Journal,
    pub recording: Option<Arc<Recording>>,
    pub store: Store,
    story: Option<Story>,
}

/// Type and offset of what an entry of the stream is about, given the modules its places point into.
pub type FieldOf<'a> = &'a dyn Fn(&[Module], &Entry) -> Option<(String, u32)>;

/// What the panel may change while it draws.
pub struct Controls<'a> {
    pub state: &'a mut State,
    pub start: &'a mut Option<Start>,
    pub session: Option<&'a Session>,
    pub kept: &'a mut kept::State,
    pub unpack: &'a mut unpack::State,
}

/// Shown in place of a session, so that tests and pictures need no real program.
#[derive(Default)]
pub struct StandIn {
    pub view: Arc<View>,
    pub memory: Option<SharedMemory>,
    /// Handed over once, like that of a session.
    pub batch: Batch,
    pub recording: Option<Arc<Recording>>,
}

impl StandIn {
    pub fn new(view: impl Into<Arc<View>>, memory: Option<SharedMemory>) -> Self {
        Self { view: view.into(), memory, ..Default::default() }
    }
}

/// Height of the run controls.
pub const BAR: f32 = 36.0;
/// Height of what is below them when the program could not start.
pub const WHY: f32 = 120.0;
/// A step is over in milliseconds. Nothing changes its look before this much time has passed.
const PATIENCE: f64 = 0.15;

/// How the current session came about.
#[derive(Clone, PartialEq, Debug)]
pub enum Origin {
    Launch(Launch),
    Attach(u32),
    /// It is looked at, and does not notice.
    Look(u32),
}

#[derive(Default)]
pub struct State {
    pub stand_in: Option<StandIn>,
    /// F10 and F11 go by line, as `source::by_line` says.
    pub by_line: bool,
    /// The instruction of the moment and the line it stands on, as `Source` says it. `source::poll` sets it.
    pub line: Option<(u64, String)>,
    /// How the current or last session was started. `start` sets it.
    pub origin: Option<Origin>,
    /// The program that was started before another one was looked at. Breakpoints that name no file still belong
    /// to that one.
    lent: Option<PathBuf>,
    /// Edits to the program that are not on disk, and so not part of what runs.
    pub unsaved: bool,

    /// The call clicked while drawing, 0 being the innermost. `Moment::frame` has the selected one.
    pick: Option<usize>,

    /// Program, stop, thread and names that `Told::story` was made from.
    told_for: Option<(u32, u64, u32, u64)>,
    stopped_at: f64,
    /// Its number, for how long ago a value changed.
    stops: u64,
    running_since: Option<f64>,
    /// That of the memory document while there was one: what names were looked up with.
    revision: u64,
    /// The program that the user has ended.
    pub(super) ended: Option<u32>,
    /// Name of the instruction the program is stopped at.
    here: Option<(u64, String)>,
    edit: Option<Edit>,
    /// Bit per register group that is folded out.
    unfolded: u8,
    stack: stack::Stack,
    lists: lists::Lists,
    names: names::Cache,
    variables: variables::State,
    /// Width of the run controls with all that they say, for whoever shares the row with them.
    pub(super) wants: f32,
    /// The row that has the keyboard, if the key for a breakpoint is about its value.
    watching: Option<Id>,
    /// The value that has the keyboard, as it can be watched, and its row. Empty if it is watched already.
    value: Option<(Id, String)>,
    dialog: start::Dialog,
}

/// The one value being typed over in place.
struct Edit {
    what: Target,
    text: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Register(&'static str),
    Stack(u64),
    /// The name of the variable in this slot.
    Slot(u64),
    /// A text of the breakpoint with this id.
    Breakpoint(u32, Part),
    /// The kept value with this number, or one more.
    Kept(usize),
}

/// What can be typed for a breakpoint.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Condition,
    Log,
    /// Part of a name or text, or the code of an exception.
    Filter,
}

/// While it starts, nothing is armed yet. What is only looked at never has anything.
fn armed(view: &View) -> bool {
    !view.looks && matches!(view.status, Status::Running | Status::Stopped(_))
}

/// The breakpoints that are kept between runs.
fn lasting(view: &View) -> Vec<Breakpoint> {
    view.breakpoints.iter().filter(|b| !b.spec.once && !b.spec.quiet).map(|b| b.spec.clone()).collect()
}

fn field_id() -> Id {
    panes::id("debug-field")
}

/// A value in memory as something to ask that reads it again.
pub(super) fn expression(look: &Look, va: u64, size: u64) -> String {
    let at = match look.now.and_then(|v| v.module_at(va)) {
        Some(m) => format!("\"{}\"+{:X}", m.name, va - m.base),
        None => format!("{va:X}"),
    };
    let width = match size {
        1 => "byte ",
        2 => "word ",
        4 => "dword ",
        8 => "qword ",
        _ => return at,
    };
    format!("{width}[{at}]")
}

impl State {
    /// Note the value of a row if that has the keyboard. The palette takes the keyboard and still means this one.
    fn has_keys(&mut self, ui: &Ui, id: Id, text: impl FnOnce() -> Option<String>) {
        if ui.memory(|m| m.has_focus(id)) {
            self.value = text().map(|t| (id, t));
        }
    }
}

/// Forget the value that had the keyboard once something else has it that is not the palette.
pub fn let_go(app: &mut App, ctx: &Context) {
    let Some(now) = ctx.memory(|m| m.focused()).filter(|_| !app.palette.open) else { return };
    app.debug.state.value.take_if(|v| v.0 != now);
    app.docs.iter_mut().for_each(|d| _ = d.rows.value.take_if(|v| v.0 != now));
}

/// Commands that belong to the panel.
pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    match cmd {
        Cmd::RunOut => app.send(Command::RunOut),
        Cmd::Hold => {
            if let Some(v) = app.debug.view() {
                let held = v.threads.iter().any(|t| t.id == v.thread && t.held);
                app.send(Command::Hold(v.thread, !held));
            }
        }
        // The way back from the value last asked about finds it again in the next run.
        Cmd::KeepValue => {
            let own = app.debug.state.value.as_ref().or_else(|| app.doc()?.rows.value.as_ref()).map(|v| v.1.clone());
            // Bytes of code are selected by whoever goes through a listing, and are no value.
            let bytes = || {
                let d = app.doc().filter(|d| d.live.is_some() && !d.in_code())?;
                let r = d.view.selection(d.len())?;
                let size = match r.end - r.start {
                    n @ (1 | 2 | 4 | 8) => n,
                    _ => 8,
                };
                Some(expression(&app.debug.look(), d.va(r.start)?, size))
            };
            match own.or_else(bytes).or_else(|| flow::path(&app.debug.past.chain.0)) {
                Some(text) if text.is_empty() || kept::keep(app, ctx, text.clone()) => app.say(ctx, "Watched under Variables", false),
                Some(_) => {}
                None => app.say(ctx, "Select a value first", true),
            }
        }
        _ => return false,
    }
    true
}

pub fn act(app: &mut App, ctx: &Context, action: Action) {
    match action {
        Action::PickCall(n) => {
            if let Some(m) = &mut app.debug.told.moment
                && let Some(f) = m.view.frames.get(n)
            {
                m.frame = n;
                let ip = f.ip;
                app.act(ctx, Action::GotoAddress(ip));
            }
        }
        a => kept::act(app, ctx, a),
    }
}

impl Told {
    /// The newest state of the program, if there is one.
    pub fn now(&self) -> Option<&View> {
        self.now.as_deref()
    }

    fn look<'a>(&'a self, past: &'a past::State, learn: &'a learn::State) -> Look<'a> {
        Look {
            past,
            learn,
            phase: Phase::of(self.now.as_deref()),
            moment: self.moment.as_ref(),
            now: self.now.as_ref(),
            journal: &self.journal,
            recording: self.recording.as_deref(),
            store: &self.store,
            story: self.story.as_ref().filter(|_| past.when == When::Now),
            hands: commands::hands(),
        }
    }
}

impl State {
    /// What starts the last session once more, for restarting and for trying again.
    fn again(&self) -> Option<Action> {
        Some(match self.origin.clone()? {
            Origin::Launch(l) => Action::Launch(l),
            Origin::Attach(pid) => Action::Attach(pid),
            Origin::Look(pid) => Action::LookAt(pid),
        })
    }

    /// Whether hexed did not start the program itself, so that it cannot do that again.
    pub(super) fn attached(&self) -> bool {
        matches!(self.origin, Some(Origin::Attach(_) | Origin::Look(_)))
    }

    /// The program that hexed started last, not counting what was only looked at since.
    pub(super) fn launched(&self) -> Option<&Path> {
        match &self.origin {
            Some(Origin::Launch(l)) => Some(&l.program),
            Some(Origin::Look(_)) => self.lent.as_deref(),
            _ => None,
        }
    }

    /// From now on another program is looked at.
    pub(super) fn looks_at(&mut self, pid: u32) {
        self.lent = self.launched().map(Path::to_path_buf);
        self.origin = Some(Origin::Look(pid));
    }
}

impl Debugger {
    /// For everything that only reads.
    pub fn look(&self) -> Look<'_> {
        self.told.look(&self.past, &self.learn)
    }

    /// Whether the key for a breakpoint is about a value in a list.
    pub(super) fn watches(&self, ctx: &Context) -> bool {
        self.state.watching.is_some() && self.state.watching == ctx.memory(|m| m.focused())
    }

    /// For the panel, which changes the controls while it reads the rest.
    pub fn split(&mut self) -> (Look<'_>, Controls<'_>) {
        let Self { session, start, state, told, past, learn, kept, unpack, .. } = self;
        (told.look(past, learn), Controls { state, start, session: session.as_ref(), kept, unpack })
    }

    /// The latest state of the session, if there is one.
    pub fn view(&self) -> Option<Arc<View>> {
        self.state.stand_in.as_ref().map(|s| s.view.clone()).or_else(|| self.session.as_ref().map(Session::view))
    }

    /// Whether the debugger has a program, so that it can be stopped and told what to do. One that is only
    /// looked at is alive as well.
    pub fn debugged(&self) -> bool {
        self.view().is_some_and(|v| v.debugged())
    }

    /// Whether a program is looked at without the debugger.
    pub fn looks(&self) -> bool {
        self.view().is_some_and(|v| v.alive() && v.looks)
    }

    pub fn memory(&self) -> Option<SharedMemory> {
        match &self.state.stand_in {
            Some(s) => s.memory.clone(),
            None => self.session.as_ref().map(Session::memory),
        }
    }

    /// Whether the run bar belongs on screen.
    pub fn active(&self) -> bool {
        self.session.is_some() || self.state.stand_in.is_some()
    }

    /// Whether a document is another program than the one that the debugger has or looks at, so that running it means
    /// starting it. Until it is known what belongs to that one nothing is.
    pub fn elsewhere(&self, doc: &Doc) -> bool {
        let Some(v) = self.view().filter(|v| !v.program.as_os_str().is_empty()) else { return false };
        let head = doc.buffer.view().slice(0..1 << 12);
        if doc.live.is_some() || self.memory_doc == Some(doc.id) || doc.image.is_none() && !head.starts_with(b"MZ") {
            return false;
        }
        // What was taken out of the program's memory is no file yet, and only files can run.
        if doc.buffer.path.as_ref().is_none_or(|p| session::same_path(p, &v.program)) {
            return false;
        }
        match v.status {
            // Whoever wanted to attach reads here why that did not work.
            Status::Failed(_) => !self.state.attached(),
            // A library may still be loaded, and breakpoints in it wait for that.
            _ if v.alive() => !v.modules.is_empty() && !start::is_library(&head) && !Space::of(doc, None).is_some_and(|s| v.modules.iter().any(|m| s.is(m))),
            _ => true,
        }
    }

    /// Whether there is a program to show something of. One that could not start is none.
    pub fn shows(&self) -> bool {
        self.active() && self.told.now.as_ref().is_some_and(|v| !matches!(v.status, Status::Failed(_)))
    }

    /// Whether anything is being looked up in the background.
    pub fn busy(&self) -> bool {
        self.state.dialog.busy()
    }

    /// Take in the newest view and all that happened up to it. Cheap when nothing changed. The one
    /// place that does, called once per frame before anything is drawn. `field` finds the type and
    /// offset that an access went to.
    pub fn observe(&mut self, ctx: &Context, field: FieldOf) {
        let Some(view) = self.view() else { return };
        self.take_in(&view, field);
        if !view.alive() && self.told.now.as_ref().is_some_and(|v| v.alive()) {
            self.told.store.save();
        }
        if self.told.now.as_ref().is_some_and(|v| Arc::ptr_eq(v, &view)) {
            return;
        }
        let recording = match (&self.state.stand_in, &self.session) {
            (Some(s), _) => s.recording.clone(),
            (_, s) => s.as_ref().and_then(Session::recording),
        };
        if let Some(r) = recording.as_ref().filter(|r| !self.told.recording.as_ref().is_some_and(|old| Arc::ptr_eq(old, r))) {
            // A step tells as much about the code as something that was logged, but it is no line.
            let b = Batch { entries: r.entries().collect(), modules: r.modules().clone(), ..Default::default() };
            self.fold(&b, &view, true, field);
            self.past.follow(r);
        }
        self.told.recording = recording;
        let memory = self.memory();
        let (s, told) = (&mut self.state, &mut self.told);
        let now = ctx.input(|i| i.time);
        if told.now.as_ref().is_some_and(|v| v.pid != view.pid) {
            (told.moment, told.present, s.here, s.edit) = (None, None, None, None);
            self.past.when = When::Now;
            // Its addresses mean something else in another program.
            (self.past.input, self.past.reached, self.past.chain) = Default::default();
        }
        // Whoever looks at an earlier stop goes on doing so until the program has moved.
        if self.past.when != When::Now && told.present.as_ref().is_none_or(|m| !view.stopped() || m.view.stop != view.stop) {
            (told.moment, self.past.when) = (told.present.take(), When::Now);
        }
        let last_stop = if self.past.when == When::Now { &mut told.moment } else { &mut told.present };
        if view.looks && view.status == Status::Running {
            // It never stands, so what there is now is all there is to show. Nothing of it belongs to a stop.
            (told.moment, told.present) = (Some(Moment::now(view.clone(), memory.unwrap_or_else(|| Arc::new(())))), None);
            told.story = None;
        } else if view.stopped() {
            let same = last_stop.as_ref().filter(|m| m.view.stop == view.stop && m.view.thread == view.thread);
            let frame = same.map_or(0, |m| m.frame);
            if same.is_none() {
                s.stopped_at = now;
                s.stops = view.stop;
                // What was being typed was meant for the old values. These were not.
                if !matches!(s.edit, Some(Edit { what: Target::Breakpoint(..) | Target::Kept(_), .. })) {
                    s.edit = None;
                }
            }
            let last = match same {
                Some(m) => m.last.clone(),
                None => self.past.before(view.stop, view.thread).cloned().map(Arc::new),
            };
            *last_stop = Some(Moment { frame, last, ..Moment::now(view.clone(), memory.unwrap_or_else(|| Arc::new(()))) });
        }
        // A clock says how long nothing has stopped it, and nothing can stop what is only looked at.
        if view.status == Status::Running && !view.looks {
            s.running_since.get_or_insert(now);
        } else {
            s.running_since = None;
        }
        // What was set just before it ended counts as well.
        if armed(&view) || !view.looks && !view.alive() && told.now.as_ref().is_some_and(|v| armed(v) && v.pid == view.pid) {
            self.breakpoints = lasting(&view);
        }
        told.now = Some(view);
    }

    /// End the program before another one starts, which gets its breakpoints. The last of them may have been
    /// set this very moment. One that is only looked at goes on, and has none.
    pub fn end(&mut self) {
        self.joining = None;
        let Some(s) = self.session.take() else { return };
        let set = armed(&s.view());
        let last = s.end();
        if set {
            self.breakpoints = lasting(&last);
        }
    }

    /// Show the program as it was at an earlier moment, or as it is. `false` if that is not known.
    pub fn look_at(&mut self, when: When) -> bool {
        if when == self.past.when {
            return true;
        }
        let Some(now) = self.told.now.clone() else { return false };
        let last = if self.past.when == When::Now { &self.told.moment } else { &self.told.present };
        let Some(present) = last.clone() else { return false };
        let moment = if when == When::Now || when == When::Stop(present.view.stop) {
            present.clone()
        } else {
            let Some(m) = self.past.moment(when, &now, &present.memory, self.told.recording.as_deref()) else { return false };
            m
        };
        self.past.when = moment.when;
        self.told.present = (moment.when != When::Now).then_some(present);
        self.told.moment = Some(moment);
        // Neither what was being typed nor what counts as changed belongs to another stop.
        self.state.edit = None;
        self.state.stack.forget();
        self.state.lists.forget();
        true
    }

    /// Everything that happened since the last frame, into the log and into what is known of the files.
    fn take_in(&mut self, view: &View, field: FieldOf) {
        let b = match (&mut self.state.stand_in, &self.session) {
            (Some(s), _) => std::mem::take(&mut s.batch),
            (None, Some(s)) => s.take(),
            (None, None) => return,
        };
        if b.is_empty() {
            return;
        }
        if view.looks {
            self.remarks.extend(b.entries.iter().filter_map(|e| if let What::Remark(t) = &e.what { Some(t.clone()) } else { None }));
        }
        self.told.journal.push(&b);
        self.fold(&b, view, false, field);
        self.past.push(b.stops);
    }

    /// Into what is known of the files.
    fn fold(&mut self, b: &Batch, view: &View, recorded: bool, field: FieldOf) {
        let memory = self.memory();
        let Told { journal, store, .. } = &mut self.told;
        let folder = Folder {
            modules: &b.modules,
            regions: &view.regions,
            round: (self.learn.round, &self.learn.name),
            recorded,
            bytes: &|va, out| memory.as_ref().map_or(0, |m| m.read(va, out)),
            failed: &|name, value| journal::signature(name).is_some_and(|s| s.last_error && call::failed(&s, value)),
            field: &|e| field(&b.modules, e),
            block: &|va| journal.block(va),
        };
        self.changed.extend(store.fold(b, &folder));
    }

    /// Whether the story is that of the stop that is shown.
    pub(super) fn explained(&self) -> bool {
        let now = self.look().now.map(|v| (v.pid, v.stop));
        self.state.told_for.map(|t| (t.0, t.1)) == now
    }

    /// Find out why it stopped. `doc` is the memory document.
    fn tell(&mut self, doc: Option<&Doc>) {
        // The story is that of the last stop.
        if self.past.when != When::Now {
            return;
        }
        let Some((m, d)) = self.told.moment.as_ref().filter(|m| m.view.stopped()).zip(doc) else { return };
        let key = (m.view.pid, m.view.stop, m.view.thread, d.revision);
        match self.state.told_for {
            // Another thread is looked at, which has nothing to do with why the program stopped. The
            // calls and registers that are shown now are not those of the story.
            Some((pid, stop, thread, _)) if (pid, stop) == (key.0, key.1) && thread != key.2 => {
                if let Some(s) = &mut self.told.story {
                    (s.blame, s.ask) = (None, None);
                    s.cause.iter_mut().chain(&mut s.origin).filter(|w| matches!(w.link, Some(Link::Call(_)))).for_each(|w| w.link = None);
                }
                self.state.told_for = Some((pid, stop, thread, u64::MAX));
            }
            told if told == Some(key) => {}
            _ => {
                self.state.told_for = Some(key);
                self.told.story = story::tell(&self.look().on(d));
            }
        }
    }

    /// Open the dialog that runs `program`, filled in as it was last time.
    pub fn ask_launch(&mut self, settings: &Settings, program: PathBuf, unsaved: bool) {
        let mut launch = settings.launches.get(&program).cloned().unwrap_or_default();
        launch.program = program;
        self.state.unsaved = unsaved;
        self.start = Some(Start::Launch(launch));
    }

    pub fn ask_attach(&mut self) {
        self.start = Some(Start::Attach { filter: String::new() });
    }

    pub fn again(&self) -> Option<Action> {
        self.state.again()
    }

    // ---- What the grid needs to know ----

    /// Set a breakpoint at `va` as `space` counts, or remove the one that is there.
    /// While a program is being debugged the answer is a command to send to it.
    pub fn toggle_breakpoint(&mut self, space: Space, va: u64) -> Option<Command> {
        let view = self.view();
        let live = view.as_ref().filter(|v| v.alive());
        self.toggle(place(space, va, live.map(|v| &**v))?, Trigger::Execute)
    }

    /// The same for any trigger. Only one that is of the same kind counts as being there.
    pub fn toggle(&mut self, place: Place, trigger: Trigger) -> Option<Command> {
        let view = self.view();
        let alike = |t: Trigger| t.runs() == trigger.runs();
        if let Some(v) = view.as_ref().filter(|v| v.debugged()) {
            if let Some(b) = v.breakpoints.iter().find(|b| !b.spec.quiet && alike(b.spec.trigger) && same(&b.spec.place, &place, Some(v))) {
                return Some(Command::RemoveBreakpoint(b.id));
            }
        } else if let Some(i) = self.breakpoints.iter().position(|b| alike(b.trigger) && same(&b.place, &place, None)) {
            self.breakpoints.remove(i);
            return None;
        }
        self.add(Breakpoint { trigger, ..Breakpoint::at(place) })
    }

    /// Keep a breakpoint, or return the command that sets it in the program.
    pub fn add(&mut self, b: Breakpoint) -> Option<Command> {
        if self.debugged() {
            return Some(Command::AddBreakpoint(b));
        }
        self.breakpoints.push(b);
        None
    }

    /// Breakpoints to draw beside a document, by address as `space` counts.
    pub fn marks(&self, space: Space) -> Vec<Mark> {
        let view = self.view();
        // Those of a program that is only looked at wait for the debugger. Its modules say where they will be.
        let looked = view.as_ref().filter(|v| v.alive() && v.looks).map(|v| &**v);
        let mut out: Vec<Mark> = match view.as_ref().filter(|v| v.debugged()) {
            Some(v) => {
                let there = !space.replaced(v);
                v.breakpoints
                    .iter()
                    .filter(|b| !b.spec.quiet)
                    .filter_map(|b| Some(Mark { va: address(space, &b.spec.place, Some(v))?, trigger: b.spec.trigger, on: there && b.spec.enabled && b.error.is_empty(), conditional: !b.spec.condition.is_empty(), logs: b.spec.then == Then::Log }))
                    .collect()
            }
            None => self
                .breakpoints
                .iter()
                .filter(|b| !b.quiet)
                .filter_map(|b| Some(Mark { va: address(space, &b.place, looked)?, trigger: b.trigger, on: b.enabled && !looked.is_some_and(|v| v.only_looks_at(&b.place)), conditional: !b.condition.is_empty(), logs: b.then == Then::Log }))
                .collect(),
        };
        out.sort_by_key(|m| m.va);
        out
    }

    /// The instruction to highlight in a document: where the selected thread is stopped.
    pub fn current(&self, space: Space) -> Option<u64> {
        let v = self.view().filter(|v| v.stopped())?;
        space.find(v.ip()?, &v)
    }
}

/// A breakpoint beside the grid.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mark {
    pub va: u64,
    pub trigger: Trigger,
    /// Enabled and working, in the code that the document shows.
    pub on: bool,
    pub conditional: bool,
    /// Writes down what goes by and does not stop.
    pub logs: bool,
}

/// What the addresses of a document mean.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Space<'a> {
    /// The program's own, as it runs.
    Live,
    /// A file on disk, laid out for the base address it prefers.
    File { name: &'a str, base: u64, build: Option<&'a Build> },
}

impl<'a> Space<'a> {
    /// `None` when the document has no addresses to put a breakpoint on.
    pub fn of(doc: &'a Doc, memory_doc: Option<u64>) -> Option<Self> {
        if memory_doc == Some(doc.id) {
            return Some(Space::Live);
        }
        let image = doc.image.as_ref()?;
        Some(Space::File { name: &doc.name, base: image.base, build: image.build.as_ref() })
    }

    /// Whether a module was loaded from this file. One of the same name may be another build, which
    /// has other code at the same places.
    pub fn is(&self, m: &Module) -> bool {
        self.named(m) && matches!(self, Space::File { build, .. } if build.is_none() || m.build.is_none() || *build == m.build.as_ref())
    }

    fn named(&self, m: &Module) -> bool {
        matches!(self, Space::File { name, .. } if m.name.eq_ignore_ascii_case(name))
    }

    /// Whether the program has another build where this file would be.
    pub fn replaced(&self, view: &View) -> bool {
        view.modules.iter().any(|m| self.named(m)) && !view.modules.iter().any(|m| self.is(m))
    }

    /// Where an address of the program is in the document, or `None` if it is not in there.
    pub fn find(&self, va: u64, view: &View) -> Option<u64> {
        match self {
            Space::Live => Some(va),
            Space::File { base, .. } => view.module_at(va).filter(|m| self.is(m)).map(|m| base.wrapping_add(va - m.base)),
        }
    }
}

/// `va` in a form that survives a restart. `view` is the running program, if any. `None` if that has
/// something else there.
pub fn place(space: Space, va: u64, view: Option<&View>) -> Option<Place> {
    match space {
        Space::Live => Some(view.map_or(Place::Address(va), |v| v.place(va))),
        Space::File { name, base, .. } => Some(Place::Module(name.to_lowercase(), va.checked_sub(base).filter(|_| !view.is_some_and(|v| space.replaced(v)))?)),
    }
}

/// Where a place is as `space` counts, or `None` if it is not in there. Goes by the name of the file.
pub fn address(space: Space, place: &Place, view: Option<&View>) -> Option<u64> {
    match (space, place) {
        (Space::Live, Place::Address(a)) => Some(*a),
        (Space::Live, _) => view?.address(place),
        (Space::File { name, base, .. }, Place::Module(n, rva)) => n.eq_ignore_ascii_case(name).then(|| base.wrapping_add(*rva)),
        (Space::File { .. }, other) => space.find(view?.address(other)?, view?),
    }
}

/// Whether two places are one. A bare address may lie in a module by now.
fn same(a: &Place, b: &Place, view: Option<&View>) -> bool {
    let plain = match (a, b) {
        (Place::Module(m, x), Place::Module(n, y)) => m.eq_ignore_ascii_case(n) && x == y,
        _ => a == b,
    };
    plain || view.is_some_and(|v| v.address(a).is_some() && v.address(a) == v.address(b))
}

/// Height of the run controls below the title bar right now, sliding in and out, with the reason
/// below them if the program could not start.
pub fn height(ctx: &Context, dbg: &mut Debugger) -> f32 {
    let on = dbg.active();
    let bar = anim::toggle(ctx, Id::unique("debug-bar-open"), on, 0.2);
    let failed = matches!(dbg.told.now.as_ref().map(|v| &v.status), Some(Status::Failed(_)));
    let why = anim::toggle(ctx, Id::unique("debug-why-open"), on && failed, 0.2);
    if !on && bar == 0.0 && dbg.told.now.is_some() {
        // Closed for good: forget the session, keep what the user arranged.
        let old = std::mem::take(&mut dbg.state);
        dbg.state = State { origin: old.origin, lent: old.lent, unfolded: old.unfolded, dialog: old.dialog, unsaved: old.unsaved, ..Default::default() };
        (dbg.told.now, dbg.told.moment, dbg.told.present, dbg.told.story) = (None, None, None, None);
        dbg.past.when = When::Now;
    }
    (BAR * bar + WHY * why).round()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbg::{Armed, Group, Past, Reason, Register};

    fn view() -> View {
        let armed = |id, place, trigger| Armed { id, address: None, hits: 0, error: String::new(), spec: Breakpoint { trigger, ..Breakpoint::at(place) } };
        View {
            status: Status::Stopped(Reason::Step),
            modules: vec![
                Module { name: "Demo.exe".into(), path: "C:/x/Demo.exe".into(), base: 0x7FF6_0000_0000, size: 0x10000, build: None },
                Module { name: "ntdll.dll".into(), path: "".into(), base: 0x7FFB_0000_0000, size: 0x20000, build: None },
            ]
            .into(),
            registers: vec![Register { name: "rip", group: Group::General, value: 0x7FF6_0000_1234, size: 8, changed: true }],
            breakpoints: vec![
                armed(1, Place::Module("demo.exe".into(), 0x1000), Trigger::Execute),
                armed(2, Place::Address(0x2_0000), Trigger::Write(4)),
                armed(3, Place::Module("late.dll".into(), 0x10), Trigger::Execute),
                armed(4, Place::Address(0x7FF6_0000_2000), Trigger::Execute),
            ],
            ..Default::default()
        }
    }
    fn live() -> Debugger {
        Debugger { state: State { stand_in: Some(StandIn::new(view(), None)), ..Default::default() }, ..Default::default() }
    }
    const FILE: Space = Space::File { name: "Demo.exe", base: 0x1_4000_0000, build: None };

    #[test]
    fn toggling_without_a_program() {
        let mut d = Debugger::default();
        assert!(d.toggle_breakpoint(FILE, 0x1_4000_1000).is_none());
        assert_eq!(d.breakpoints[0].place, Place::Module("demo.exe".into(), 0x1000));
        assert_eq!(d.marks(FILE), [Mark { va: 0x1_4000_1000, trigger: Trigger::Execute, on: true, conditional: false, logs: false }]);
        assert!(d.marks(Space::File { name: "other.exe", base: 0, build: None }).is_empty());
        // Another base for the same file is the same place.
        d.toggle_breakpoint(Space::File { name: "DEMO.EXE", base: 0x40_0000, build: None }, 0x40_1000);
        assert!(d.breakpoints.is_empty());
        assert_eq!(d.toggle_breakpoint(FILE, 5).is_some() as usize + d.breakpoints.len(), 0, "below the base there is nothing");
        assert_eq!(d.current(FILE), None);
    }

    #[test]
    fn toggling_in_a_running_program() {
        let mut d = live();
        // From the file and from memory, the same breakpoint is found.
        assert!(matches!(d.toggle_breakpoint(FILE, 0x1_4000_1000), Some(Command::RemoveBreakpoint(1))));
        assert!(matches!(d.toggle_breakpoint(Space::Live, 0x7FF6_0000_1000), Some(Command::RemoveBreakpoint(1))));
        // One set by address counts as well, seen from either side.
        assert!(matches!(d.toggle_breakpoint(FILE, 0x1_4000_2000), Some(Command::RemoveBreakpoint(4))));
        match d.toggle_breakpoint(Space::Live, 0x7FFB_0000_0040) {
            Some(Command::AddBreakpoint(b)) => assert_eq!(b, Breakpoint::at(Place::Module("ntdll.dll".into(), 0x40))),
            c => panic!("{c:?}"),
        }
        // A watchpoint is not a breakpoint on code.
        match d.toggle_breakpoint(Space::Live, 0x2_0000) {
            Some(Command::AddBreakpoint(b)) => assert_eq!(b.place, Place::Address(0x2_0000)),
            c => panic!("{c:?}"),
        }
    }

    #[test]
    fn marks_and_current_instruction() {
        let d = live();
        let at = |s| d.marks(s).iter().map(|m| m.va).collect::<Vec<_>>();
        assert_eq!(at(FILE), [0x1_4000_1000, 0x1_4000_2000]);
        // The one in a module that is not loaded has no address yet.
        assert_eq!(at(Space::Live), [0x2_0000, 0x7FF6_0000_1000, 0x7FF6_0000_2000]);
        assert_eq!(d.current(Space::Live), Some(0x7FF6_0000_1234));
        assert_eq!(d.current(FILE), Some(0x1_4000_1234));
        assert_eq!(d.current(Space::File { name: "ntdll.dll", base: 0, build: None }), None);
    }

    #[test]
    fn views_are_taken_in() {
        let ctx = Context::default();
        let mut d = live();
        let nothing: FieldOf = &|_, _| None;
        d.observe(&ctx, nothing);
        assert_eq!(d.told.moment.as_ref().unwrap().frame, 0);
        assert_eq!(d.breakpoints.len(), 4);
        d.told.moment.as_mut().unwrap().frame = 2;
        let same_stop = View { revision: 9, ..view() };
        d.state.stand_in = Some(StandIn::new(same_stop, None));
        d.observe(&ctx, nothing);
        assert_eq!(d.told.moment.as_ref().unwrap().frame, 2, "only a new stop starts over");
        let next_stop = View { revision: 10, stop: 2, ..view() };
        let past = |stop, thread| Past { stop, thread, reason: Reason::Step, registers: vec![], frames: [].into(), stack: (0, [].into()), modules: [].into(), regions: [].into() };
        let stops = [past(0, 0), past(1, 7), past(2, 0)].into();
        d.state.stand_in = Some(StandIn { batch: Batch { stops, ..Default::default() }, ..StandIn::new(next_stop, None) });
        d.observe(&ctx, nothing);
        let m = d.told.moment.as_ref().unwrap();
        assert_eq!((m.frame, m.last.as_ref().map(|p| p.stop)), (0, Some(0)), "the stop before, of the same thread");
        // While starting nothing is armed yet, which must not wipe what is kept.
        d.state.stand_in = Some(StandIn::default());
        d.observe(&ctx, nothing);
        assert_eq!(d.breakpoints.len(), 4);
        d.state.stand_in = Some(StandIn::new(View { status: Status::Failed("It is gone".into()), ..Default::default() }, None));
        d.observe(&ctx, nothing);
        assert_eq!(d.breakpoints.len(), 4, "nor one that did not start");
    }
}
