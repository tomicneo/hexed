//! The application: owns the open files, lays out the window and carries out commands.
use super::{
    assistant, change, chrome, classes,
    commands::{self, By, Cmd},
    debug::{self, Debugger, Space},
    dialogs::{self, Answer, Dialog},
    doc::{Action, Bookmark, Doc},
    dock, hexview, learn, moment, offers,
    palette::{self, Palette},
    panels,
    panes::{self, Do, Hold, Kind, Panes, View, zoom},
    session::{self, Program},
    settings::{Names, Settings},
    menus::{self, Item, Menu, Table},
    moments, shape_ui, source, stage, theme,
    themes::skin,
    trail, unpack,
    views::{Views, child},
    widgets::*,
};
use crate::{
    dbg::{Breakpoint, Command, Session, moment::{Moment, When}},
    presence::Presence,
    core::{
        buffer::Buffer,
        diff,
        export::Format,
        jobs::{self, Job, Token},
        search::Mode,
    },
    re::{
        image::Arch,
        links, patch, sig,
        smart::Suggestion,
        sym::{self, DebugState, Options},
        types::{self, Env},
        xref::{self, Xref},
    },
};
use eframe::egui::{self, Context, Key, Modifiers, Rect, Ui, ViewportCommand, pos2, vec2};
use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
};

const STORAGE_KEY: &str = "hexed";
const MAX_RECENT: usize = 12;

/// What a file dialog was opened for.
enum Purpose {
    Open,
    SaveAs(u64),
    SaveBytes(Vec<u8>),
    Compare,
    Symbols(u64),
    /// One more folder with PDBs.
    SymbolFolder,
    /// A file that the PDB of this document names.
    Source(u64, String),
    /// Classes of ReClass.
    Classes,
}

pub(super) struct Compare {
    /// Id of the file on the right; the active file is on the left.
    left: u64,
    right: u64,
    pub(super) diffs: Vec<Range<u64>>,
    job: Option<Job<Vec<Range<u64>>>>,
    /// Generations the differences were computed for.
    done: Option<(u64, u64)>,
}

pub struct App {
    pub docs: Vec<Doc>,
    pub active: usize,
    pub settings: Settings,
    pub palette: Palette,
    pub dialog: Option<Dialog>,
    pub debug: Debugger,
    pub program: Program,
    pub presence: Presence,
    /// Where every view is. Empty while they are drawn: see `App::arrange`.
    pub panes: Panes,
    pub views: Views,
    pub source: source::State,
    pub assistant: assistant::State,
    pub classes: classes::State,
    /// The most recent actions carried out, for tests to look at.
    pub actions: Vec<Action>,
    pub(super) toasts: Vec<chrome::Toast>,
    next_id: u64,
    opening: Vec<(PathBuf, bool, Job<io::Result<Buffer>>)>,
    picker: Option<(Purpose, Job<Option<PathBuf>>)>,
    pub(super) compare: Option<Compare>,
    quitting: bool,
    title: String,
    focused: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        theme::install(&cc.egui_ctx);
        stage::install(cc);
        let mut settings = cc.storage.and_then(|s| eframe::get_value::<Settings>(s, STORAGE_KEY)).unwrap_or_default();
        settings.interface = if settings.interface.is_finite() { settings.interface.clamp(*zoom::INTERFACE.start(), *zoom::INTERFACE.end()) } else { 1.0 };
        let mut panes = Panes::new(&settings.panes);
        if settings.panes.is_empty()
            && let Some(before) = cc.storage.and_then(|s| eframe::get_value::<panes::before::Before>(s, STORAGE_KEY))
        {
            panes.arrangements = before.into();
        }
        #[cfg(windows)]
        if let Some(w) = cc.winit_window() {
            use winit::platform::windows::{CornerPreference, WindowExtWindows};
            w.set_corner_preference(CornerPreference::Round);
            w.set_undecorated_shadow(true);
        }
        let assistant = assistant::State::new(&settings.assistant);
        let mut debug = Debugger::default();
        // Only where settings are kept as well, so not in tests.
        debug.told.store.folder = cc.storage.and_then(|_| Some(eframe::storage_dir("hexed")?.join("seen")));
        Self {
            docs: vec![],
            active: 0,
            settings,
            palette: Palette::default(),
            dialog: None,
            debug,
            program: Program::default(),
            presence: Presence::default(),
            panes,
            views: Views::default(),
            source: Default::default(),
            assistant,
            classes: Default::default(),
            actions: vec![],
            toasts: vec![],
            next_id: 1,
            opening: vec![],
            picker: None,
            compare: None,
            quitting: false,
            title: String::new(),
            focused: true,
        }
    }

    /// Open a file in the background; it becomes the active tab when ready.
    pub fn open(&mut self, ctx: &Context, path: PathBuf) {
        if path.is_dir() {
            return source::folder(self, ctx, &path);
        }
        if self.present(&path).is_none() {
            self.load(ctx, path, false);
        }
    }

    /// Bring a file to the front that is open already.
    fn present(&mut self, path: &Path) -> Option<usize> {
        let i = self.docs.iter().position(|d| d.buffer.path.as_ref().is_some_and(|p| session::same_path(p, path)))?;
        // Whoever opens a file wants to work in it, not in what had the keyboard before.
        self.arrange(|p, _| p.rest());
        self.active = i;
        Some(i)
    }

    /// Whether a file is on its way.
    pub(super) fn is_opening(&self, path: &Path) -> bool {
        self.opening.iter().any(|o| session::same_path(&o.0, path))
    }

    fn load(&mut self, ctx: &Context, path: PathBuf, compare: bool) {
        let p = path.clone();
        self.opening.push((path, compare, Job::spawn(Doc::wake(ctx), move |_| Buffer::open(&p))));
    }

    /// Add an already loaded buffer as the active tab.
    pub fn add(&mut self, buffer: Buffer) {
        self.add_at(buffer, 0.0);
    }

    fn add_at(&mut self, buffer: Buffer, now: f64) -> usize {
        if let Some(i) = buffer.path.as_ref().and_then(|p| self.present(p)) {
            return i;
        }
        self.arrange(|p, _| p.rest());
        self.home_points();
        let mut doc = Doc::new(self.take_id(), buffer, now);
        let mut points: Vec<Breakpoint> = vec![];
        if let Some(p) = doc.buffer.path.clone() {
            doc.bookmarks = self.settings.bookmarks.get(&p).cloned().unwrap_or_default();
            doc.project = self.settings.projects.get(&p).cloned().unwrap_or_default();
            if !doc.project.template.is_empty() {
                doc.template.source.clone_from(&doc.project.template);
            }
            points = doc.project.breakpoints.iter().filter(|b| !session::shared(self, b, &p)).cloned().collect();
            points.iter_mut().for_each(|b| b.homes.0 = vec![p.clone()]);
            self.debug.breakpoints.extend(points.iter().cloned());
            self.settings.recent.retain(|r| *r != p);
            self.settings.recent.insert(0, p);
            self.settings.recent.truncate(MAX_RECENT);
        }
        doc.symbols_from = Options { chosen: doc.project.pdb.clone(), folders: self.settings.symbol_folders.clone(), cache: symbol_cache(), grounds: doc.project.roots.folders.clone() };
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        // While a program is debugged those that it has are the truth, and it does not know of these yet.
        if self.debug.debugged() {
            points.into_iter().for_each(|b| self.send(Command::AddBreakpoint(b)));
        }
        self.active
    }

    pub fn doc(&self) -> Option<&Doc> {
        self.docs.get(self.active)
    }
    pub fn doc_mut(&mut self) -> Option<&mut Doc> {
        self.docs.get_mut(self.active)
    }

    /// Whether another program is in front than the one that the debugger has or looks at.
    pub(super) fn elsewhere(&self) -> bool {
        self.doc().is_some_and(|d| self.debug.elsewhere(d))
    }

    /// Whether anything is still being computed or loaded in the background.
    pub fn busy(&self) -> bool {
        let working = |d: &Doc| d.working() || d.symbols.job.is_some() || d.live.as_ref().is_some_and(|l| l.learning());
        self.debug.busy() || self.debug.learn.busy() || self.debug.unpack.job.is_some() || self.debug.unpack.opening.is_some() || source::busy(self) || self.classes.history.busy() || !self.opening.is_empty() || self.docs.iter().any(working) || self.palette.busy() || self.compare.as_ref().is_some_and(|c| c.job.is_some())
    }

    pub(super) fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    /// Messages currently on screen, newest last.
    pub fn messages(&self) -> Vec<&str> {
        self.toasts.iter().map(|t| &*t.text).collect()
    }

    pub(super) fn say(&mut self, ctx: &Context, text: impl Into<String>, error: bool) {
        self.toast(ctx, text.into(), error, None);
    }

    /// Say something that goes with one more thing to do.
    pub(super) fn offer(&mut self, ctx: &Context, text: impl Into<String>, offer: Option<chrome::Offer>) {
        self.toast(ctx, text.into(), false, offer);
    }

    fn toast(&mut self, ctx: &Context, text: String, error: bool, offer: Option<chrome::Offer>) {
        // Whoever says that the debugger is needed need not know how to get it.
        let looked = self.debug.view().filter(|v| text == commands::NEEDS && v.alive() && v.looks);
        let offer = offer.or_else(|| looked.map(|v| chrome::Offer { label: "Debug it", actions: vec![Action::Attach(v.pid)] }));
        let at = ctx.input(|i| i.time);
        self.toasts.retain(|t| t.text != text);
        self.next_id += 1;
        self.toasts.push(chrome::Toast { text, error, at, id: self.next_id, offer, taken: false });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    fn remember_bookmarks(&mut self) {
        self.home_points();
        for i in 0..self.docs.len() {
            self.docs[i].project.breakpoints = self.breakpoints_of(&self.docs[i]);
        }
        for d in &self.docs {
            if let Some(p) = &d.buffer.path {
                if d.bookmarks.is_empty() {
                    self.settings.bookmarks.remove(p);
                } else {
                    self.settings.bookmarks.insert(p.clone(), d.bookmarks.clone());
                }
                if d.project.is_empty() {
                    self.settings.projects.remove(p);
                } else {
                    self.settings.projects.insert(p.clone(), d.project.clone());
                }
            }
        }
    }

    // ---- Background work ----

    fn poll(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let now = ctx.input(|i| i.time);
        while let Some(i) = self.toasts.iter().position(|t| t.taken) {
            actions.extend(self.toasts.remove(i).offer.into_iter().flat_map(|o| o.actions));
        }
        let mut i = 0;
        while i < self.opening.len() {
            match self.opening[i].2.poll() {
                jobs::Poll::Pending => i += 1,
                jobs::Poll::Failed => {
                    let (path, ..) = self.opening.remove(i);
                    self.say(ctx, format!("Could not open {}", path.display()), true);
                }
                jobs::Poll::Ready(result) => {
                    let (path, compare, _) = self.opening.remove(i);
                    match result {
                        Ok(b) => {
                            let left = self.active;
                            let at = self.add_at(b, now);
                            if compare && left != at {
                                self.active = left;
                                self.start_compare(at);
                            }
                        }
                        Err(e) => {
                            self.settings.recent.retain(|r| *r != path);
                            let name = path.file_name().map_or(path.display().to_string(), |n| n.to_string_lossy().into_owned());
                            self.say(ctx, format!("Could not open {name}: {}", plain(&e)), true);
                        }
                    }
                }
            }
        }

        if let Some((_, job)) = &self.picker {
            match job.poll() {
                jobs::Poll::Pending => {}
                jobs::Poll::Failed => self.picker = None,
                jobs::Poll::Ready(path) => {
                    let (purpose, _) = self.picker.take().unwrap();
                    if let Some(path) = path {
                        self.picked(ctx, purpose, path);
                    }
                }
            }
        }

        for d in &mut self.docs {
            actions.extend(d.poll(ctx, &self.debug.told.store));
        }
        self.follow_program(ctx);
        learn::tick(self, ctx);
        unpack::poll(self, ctx);
        source::poll(self, ctx);
        assistant::poll(self, ctx);
        self.poll_compare(ctx);

        // Coming back to the window is when an outside change matters.
        let focused = ctx.input(|i| i.focused) | std::mem::take(&mut self.views.awake);
        if focused && !self.focused {
            for d in &mut self.docs {
                d.disk_warning = d.buffer.changed_on_disk();
            }
            source::again(self);
        }
        self.focused = focused;
    }

    fn picked(&mut self, ctx: &Context, purpose: Purpose, path: PathBuf) {
        match purpose {
            Purpose::Open => self.open(ctx, path),
            Purpose::Compare => self.load(ctx, path, true),
            Purpose::Classes => classes::import(self, ctx, &path),
            Purpose::Source(id, file) => source::found(self, ctx, id, &file, &path),
            Purpose::Symbols(id) => {
                if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) {
                    d.project.pdb = Some(path.clone());
                    d.symbols_from.chosen = Some(path);
                    d.learn(ctx);
                }
            }
            Purpose::SymbolFolder => {
                if !self.settings.symbol_folders.contains(&path) {
                    self.settings.symbol_folders.push(path);
                    self.symbol_folders_changed(ctx, self.settings.symbol_folders.len() - 1);
                }
            }
            Purpose::SaveAs(id) => {
                if let Some(i) = self.docs.iter().position(|d| d.id == id) {
                    self.save(ctx, i, Some(path));
                }
            }
            Purpose::SaveBytes(data) => {
                let n = data.len() as u64;
                match std::fs::write(&path, data) {
                    Ok(()) => self.say(ctx, format!("Saved {} to {}", plural(n, "byte", "bytes"), file_name(&path)), false),
                    Err(e) => self.say(ctx, format!("Could not save: {}", plain(&e)), true),
                }
            }
        }
    }

    /// Ask for a file of ReClass to take classes from.
    pub(super) fn pick_classes(&mut self, ctx: &Context) {
        self.pick(ctx, Purpose::Classes);
    }

    /// What is open looks there as well from now on, at once if its PDB was not found yet. `had`: how many folders
    /// there were, which are the first ones of every file. Behind them are its own.
    fn symbol_folders_changed(&mut self, ctx: &Context, had: usize) {
        for d in &mut self.docs {
            let all = &mut d.symbols_from.folders;
            all.splice(..had.min(all.len()), self.settings.symbol_folders.iter().cloned());
            if d.missing_pdb().is_some() && d.download.is_none() {
                d.learn(ctx);
            }
        }
    }

    fn pick(&mut self, ctx: &Context, purpose: Purpose) {
        if self.picker.is_some() {
            return;
        }
        let doc = self.doc();
        let dir = doc.and_then(|d| d.buffer.path.as_ref()).or(self.settings.recent.first()).and_then(|p| p.parent()).map(Path::to_path_buf);
        let name = match &purpose {
            Purpose::SaveAs(id) => self.docs.iter().find(|d| d.id == *id).map(|d| d.name.clone()),
            Purpose::SaveBytes(_) => doc.map(|d| format!("{}_{:X}.bin", d.name.trim_end_matches(super::live::IN_MEMORY), d.focus().start)),
            _ => None,
        };
        let (saving, folder) = (name.is_some(), matches!(purpose, Purpose::SymbolFolder));
        let (symbols, classes) = (matches!(purpose, Purpose::Symbols(_)), matches!(purpose, Purpose::Classes));
        let choose = move || {
            let mut d = rfd::FileDialog::new();
            if symbols {
                d = d.add_filter("Program database", &["pdb"]);
            }
            if classes {
                d = d.add_filter("Classes of ReClass", &["rcnet", "reclass"]);
            }
            if let Some(dir) = dir {
                d = d.set_directory(dir);
            }
            if let Some(n) = name {
                d = d.set_file_name(n);
            }
            if folder { d.pick_folder() } else if saving { d.save_file() } else { d.pick_file() }
        };
        // macOS insists on the main thread; elsewhere the window keeps animating.
        let job = if cfg!(target_os = "macos") {
            let r = choose();
            Job::spawn(Doc::wake(ctx), move |_| r)
        } else {
            Job::spawn(Doc::wake(ctx), move |_| choose())
        };
        self.picker = Some((purpose, job));
    }

    /// Save a document where it came from, or under the path `to`. `false`: it was not saved.
    pub fn save(&mut self, ctx: &Context, i: usize, to: Option<PathBuf>) -> bool {
        let id = self.docs[i].id;
        let Some(path) = to.clone().or_else(|| self.docs[i].buffer.path.clone()) else {
            self.pick(ctx, Purpose::SaveAs(id));
            return false;
        };
        if let Some(c) = &mut self.compare
            && c.job.take().is_some()
        {
            c.done = None;
        }
        let doc = &mut self.docs[i];
        let (from, called) = (doc.buffer.path.clone(), doc.name.clone());
        if to.is_none() && self.settings.backup && doc.buffer.dirty() {
            let mut bak = path.clone().into_os_string();
            bak.push(".bak");
            if !Path::new(&bak).exists()
                && let Err(e) = std::fs::copy(&path, &bak)
            {
                moments::tell(ctx, moments::Moment::Fail);
                self.say(ctx, format!("Not saved, because the backup could not be written: {}", plain(&e)), true);
                return false;
            }
        }
        let asked = doc.search.refs_job.as_ref().map(|j| j.0);
        doc.cancel_jobs();
        let saved = doc.buffer.save(&path);
        // References that were being looked for are still wanted.
        if let Some(va) = asked {
            find_refs(doc, ctx, va);
        }
        match saved {
            Ok(()) => {
                doc.disk_warning = false;
                doc.name = file_name(&path);
                let name = doc.name.clone();
                if let Some(to) = doc.buffer.path.clone().filter(|p| from.as_ref().is_none_or(|f| !session::same_path(f, p))) {
                    self.points_follow(session::Renamed { from, to, name: called });
                }
                moments::tell(ctx, moments::Moment::Save);
                self.say(ctx, format!("Saved {name}"), false);
                true
            }
            Err(e) => {
                moments::tell(ctx, moments::Moment::Fail);
                let ours = self.debug.view().filter(|v| v.alive() && e.kind() == io::ErrorKind::PermissionDenied && v.modules.iter().any(|m| session::same_path(&m.path, &path)));
                let why = match ours {
                    Some(v) if v.looks => "the program that is looked at runs from it. End that first, or save under another name".into(),
                    Some(_) => "the program being debugged runs from it. Stop that first, or save under another name".into(),
                    None => plain(&e),
                };
                self.say(ctx, format!("Could not save: {why}"), true);
                false
            }
        }
    }

    pub(super) fn close(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        self.remember_bookmarks();
        let id = self.docs[i].id;
        self.docs.remove(i);
        self.arrange(move |p, _| p.forget(|h| matches!(h, Hold::File(d) | Hold::Place(d, _) if d.id == id)));
        // A question about a file that comes later is still about that one.
        match &mut self.dialog {
            Some(Dialog::ConfirmClose { tab, .. }) if *tab > i => *tab -= 1,
            Some(Dialog::ConfirmClose { tab, .. }) if *tab == i => self.dialog = None,
            _ => {}
        }
        if self.compare.as_ref().is_some_and(|c| c.left == id || c.right == id) {
            self.compare = None;
        }
        if self.active > i || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    fn reload(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        let Some(doc) = self.docs.get_mut(self.active) else { return };
        let Some(path) = doc.buffer.path.clone() else { return };
        match Buffer::open(&path) {
            Ok(b) => {
                let mut fresh = Doc::new(doc.id, b, now);
                // Whatever was worked out from the old bytes is out of date.
                fresh.buffer.generation = doc.buffer.generation + 1;
                std::mem::swap(&mut fresh.bookmarks, &mut doc.bookmarks);
                std::mem::swap(&mut fresh.project, &mut doc.project);
                std::mem::swap(&mut fresh.symbols_from, &mut doc.symbols_from);
                std::mem::swap(&mut fresh.template, &mut doc.template);
                fresh.view.cursor = doc.view.cursor.min(fresh.len());
                (fresh.view.scroll, fresh.view.target, fresh.view.cols) = (doc.view.scroll, doc.view.target, doc.view.cols);
                *doc = fresh;
                self.say(ctx, "Reloaded from disk", false);
            }
            Err(e) => self.say(ctx, format!("Could not reload: {}", plain(&e)), true),
        }
    }

    // ---- Comparing ----

    fn start_compare(&mut self, other: usize) {
        if other == self.active || other >= self.docs.len() {
            return;
        }
        self.compare = Some(Compare { left: self.docs[self.active].id, right: self.docs[other].id, diffs: vec![], job: None, done: None });
        let (cursor, target) = (self.docs[self.active].view.cursor, self.docs[self.active].view.target);
        let len = self.docs[other].len();
        let v = &mut self.docs[other].view;
        (v.cursor, v.target, v.scroll, v.anchor) = (cursor.min(len), target, target, None);
    }

    /// Indices of both sides while the comparison is on screen.
    pub(super) fn pair(&self) -> Option<(usize, usize)> {
        let c = self.compare.as_ref()?;
        let at = |id| self.docs.iter().position(|d| d.id == id);
        let (l, r) = (at(c.left)?, at(c.right)?);
        (self.active == l || self.active == r).then_some((l, r))
    }

    fn poll_compare(&mut self, ctx: &Context) {
        let Some((l, r)) = self.pair() else { return };
        let gens = (self.docs[l].buffer.generation, self.docs[r].buffer.generation);
        let (a, b) = (self.docs[l].buffer.snapshot(), self.docs[r].buffer.snapshot());
        let c = self.compare.as_mut().unwrap();
        if let Some(d) = jobs::take(&mut c.job) {
            let first = c.diffs.is_empty();
            c.diffs = d;
            if first {
                let text = match c.diffs.len() as u64 {
                    0 => "The files are identical".into(),
                    n => format!("{}. Press {} for the next one", plural(n, "difference", "differences"), commands::keys_for(Cmd::NextDiff)),
                };
                self.say(ctx, text, false);
            }
        }
        let c = self.compare.as_mut().unwrap();
        if c.done != Some(gens) && c.job.is_none() {
            c.done = Some(gens);
            c.job = Some(Job::spawn(Doc::wake(ctx), move |t| diff::diff(&a, &b, t)));
        }
    }

    fn step_diff(&mut self, ctx: &Context, forward: bool) {
        let pair = self.pair();
        let Some(doc) = self.doc() else { return };
        // Without another file beside it, against the program.
        let d = if pair.is_some() { &self.compare.as_ref().unwrap().diffs } else { &doc.differs };
        if pair.is_none() && d.is_empty() {
            return self.say(ctx, "Compare two files first", true);
        }
        let now = ctx.input(|i| i.time);
        let at = doc.view.cursor;
        let i = if forward { d.partition_point(|r| r.start <= at) } else { d.partition_point(|r| r.start < at).wrapping_sub(1) };
        let Some(to) = d.get(i).or(if forward { d.first() } else { d.last() }).cloned() else { return };
        for i in pair.map_or(vec![self.active], |(l, r)| vec![l, r]) {
            let len = self.docs[i].len();
            self.docs[i].show(to.start.min(len)..to.end.min(len), false, now);
        }
    }

    // ---- Commands ----

    /// Whether a field, a list or a button has the keyboard.
    fn typing(&self, ctx: &Context) -> bool {
        ctx.memory(|m| m.focused()).is_some_and(|f| !self.is_grid(f))
    }

    /// Keys that a list with the keyboard uses for its own row, once it had the chance to.
    fn late_shortcuts(&mut self, ctx: &Context) {
        if self.overlay() || !self.typing(ctx) || self.docs.is_empty() {
            return;
        }
        for cmd in [Cmd::Rename, Cmd::AddNote] {
            if commands::shortcut_for(cmd).is_some_and(|k| ctx.input_mut(|i| i.consume_shortcut(&k))) {
                self.ask_for(None, vec![Action::Run(cmd)]);
            }
        }
    }

    /// Whether a command about the program can be used now, or why not.
    fn possible(&self, cmd: Cmd) -> Result<(), &'static str> {
        commands::possible(cmd, &self.debug.look(), self.debug.state.attached())
    }

    pub(super) fn shortcuts(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        if self.overlay() {
            return;
        }
        let typing = self.typing(ctx);
        // The way back to now, before Esc means anything else.
        if self.debug.past.when != When::Now && !typing && !egui::Popup::is_any_open(ctx) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            actions.push(Action::Look(When::Now));
        }
        let mut defs: Vec<_> = commands::all().into_iter().filter(|d| d.shortcut().is_some()).collect();
        // Shift and Alt are ignored when matching, so try the most specific first. A command that is
        // not ready keeps its key to itself: Alt+F9 must not become F9.
        defs.sort_by_key(|d| {
            let m = d.shortcut().unwrap().modifiers;
            std::cmp::Reverse(m.shift as u8 + m.alt as u8 + (m.command || m.ctrl) as u8)
        });
        for d in defs {
            // The clipboard arrives as events, which the grid handles itself.
            if matches!(d.cmd, Cmd::Copy | Cmd::Paste) || (self.docs.is_empty() && !d.global) {
                continue;
            }
            if typing && (!d.anywhere || d.cmd == Cmd::ToggleBreakpoint && (self.debug.watches(ctx) || self.classes.watching(ctx))) {
                continue;
            }
            if ctx.input_mut(|i| i.consume_shortcut(&d.shortcut().unwrap())) {
                // The key closes what is in front: a place that stands in a tab of its own, and else the file.
                let own = d.cmd == Cmd::Close && self.panes.focused().is_some_and(|p| p.hold != Hold::Follow);
                actions.push(if own { Action::Panes(Do::Close) } else { Action::Run(d.cmd) });
            }
        }
    }

    pub fn run(&mut self, ctx: &Context, cmd: Cmd) {
        if moment::walk(self, ctx, cmd) {
            return;
        }
        if source::press(self, ctx, cmd) {
            return;
        }
        if let Err(why) = assistant::possible(self, cmd) {
            return self.say(ctx, why, true);
        }
        if let Err(why) = self.possible(cmd) {
            // In the past every one of them leads back to now.
            if self.debug.past.when != When::Now && self.debug.view().is_some_and(|v| v.stopped()) {
                self.debug.look_at(When::Now);
                return;
            }
            // Whoever holds a key down to step has nothing to learn while a step is still going on.
            if !matches!(cmd, Cmd::StepInto | Cmd::StepOver | Cmd::StepOut) || !self.debug.debugged() {
                self.say(ctx, why, true);
                return;
            }
        }
        if self.refuse(ctx, cmd) {
            return;
        }
        let done = match commands::owner(cmd) {
            By::App => false,
            By::Dock => dock::run(self, ctx, cmd),
            By::Moment => moment::run(self, ctx, cmd),
            By::Debug => debug::run(self, ctx, cmd),
            By::Session => session::run(self, ctx, cmd),
            By::Learn => learn::run(self, ctx, cmd),
            By::Unpack => unpack::run(self, ctx, cmd),
            By::Shape => shape_ui::run(self, ctx, cmd),
            By::Change => change::run(self, ctx, cmd),
            By::Source => source::run(self, ctx, cmd),
            By::Trail => trail::run(self, ctx, cmd),
            By::Assistant => assistant::run(self, ctx, cmd),
            By::Classes => classes::run(self, ctx, cmd),
        };
        if done {
            return;
        }
        let now = ctx.input(|i| i.time);
        match cmd {
            Cmd::Ask => self.palette.ask(String::new()),
            Cmd::Palette => {
                self.arrange(|p, app| app.palette.layouts = p.saved().map(String::from).collect());
                self.palette.attached = self.debug.state.attached();
                self.palette.show_mode(palette::Mode::Commands);
            }
            Cmd::Open => self.pick(ctx, Purpose::Open),
            Cmd::Preferences => self.dialog = Some(Dialog::Preferences),
            Cmd::Shortcuts => self.dialog = Some(Dialog::Shortcuts),
            Cmd::Theme => self.palette.pick_theme(ctx, &self.settings),
            Cmd::NextTheme => {
                let all = skin::names(&self.settings.themes);
                let at = all.iter().position(|t| t.0 == self.settings.theme).map_or(0, |i| (i + 1) % all.len());
                let (key, name) = all[at].clone();
                self.settings.theme = key;
                self.say(ctx, name, false);
            }
            Cmd::FullLight => {
                self.settings.full_light = !self.settings.full_light;
                self.say(ctx, if self.settings.full_light { "The light comes out everywhere" } else { "The light keeps away from the text" }, false);
            }
            Cmd::ToggleLeft => self.flip(Kind::Side),
            Cmd::ToggleRight => self.flip(Kind::Detail),
            Cmd::ToggleToolbar => self.settings.toolbar = !self.settings.toolbar,
            Cmd::ToggleGutter => self.settings.show_va = !self.settings.show_va,
            Cmd::ToggleStructures => self.settings.structures = !self.settings.structures,
            Cmd::StructureNames => {
                let s = &mut self.settings;
                (s.structures, s.structure_names) = (true, if s.structures && s.structure_names == Names::Inside { Names::Beside } else { Names::Inside });
            }
            Cmd::Columns(n) => self.settings.columns = n,
            Cmd::NextTab | Cmd::PrevTab if !self.docs.is_empty() => {
                let n = self.docs.len();
                self.act(ctx, Action::Activate((self.active + if cmd == Cmd::NextTab { 1 } else { n - 1 }) % n));
            }
            Cmd::EndCompare => {
                self.compare = None;
                self.docs.iter_mut().for_each(|d| d.differs.clear());
            }
            Cmd::NextDiff => self.step_diff(ctx, true),
            Cmd::PrevDiff => self.step_diff(ctx, false),
            Cmd::DebugAttach => self.debug.ask_attach(),
            Cmd::ToggleDebugPanel => self.flip(Kind::Debug),
            Cmd::FocusDebugPanel => self.go_to_debugger(ctx),
            Cmd::DebugPause => self.send(Command::Pause),
            Cmd::DebugDetach => self.send(Command::Detach),
            Cmd::StepInto | Cmd::StepOver if source::by_line(self) => source::step(self, ctx, cmd == Cmd::StepInto),
            Cmd::StepInto => self.send(Command::StepInto),
            Cmd::StepOver => self.send(Command::StepOver),
            Cmd::StepOut => self.send(Command::StepOut),
            Cmd::DebugStop if self.debug.view().is_some_and(|v| v.alive()) => self.send(Command::Stop),
            // Nothing left to stop: put the controls away.
            Cmd::DebugStop => (self.debug.session, self.debug.state.stand_in, self.debug.joining) = (None, None, None),
            Cmd::DebugRestart => {
                match self.debug.again() {
                    Some(a) => self.act(ctx, a),
                    None => self.say(ctx, "There is nothing to start again", true),
                }
            }
            Cmd::ShowNext => {
                let view = self.debug.view();
                // Looking at an earlier stop, that is the one that is shown.
                let shown = self.debug.told.moment.as_ref().filter(|m| m.when != When::Now).and_then(|m| m.view.ip());
                match view.as_ref().filter(|v| v.stopped()).and_then(|v| shown.or(v.ip())) {
                    Some(ip) => self.return_to(ctx, ip),
                    None if view.is_some_and(|v| v.alive() && !v.looks) => {
                        // Once it has paused, that place is shown to whoever asked.
                        self.program.seen = None;
                        self.toast(ctx, "Pause the program first".into(), true, Some(chrome::Offer { label: "Pause it", actions: vec![Action::Run(Cmd::DebugPause)] }));
                    }
                    None => self.say(ctx, "Pause the program first", true),
                }
            }
            Cmd::DebugRun if self.debug.debugged() && !self.elsewhere() => self.send(Command::Continue),
            // As the button does that is there then.
            Cmd::DebugRun if !self.elsewhere() && !self.debug.state.attached() && self.debug.view().is_some_and(|v| !v.looks && matches!(v.status, crate::dbg::Status::Exited(_))) => self.run(ctx, Cmd::DebugRestart),
            // It runs already. Another file can still be started, which ends the look.
            Cmd::DebugRun if self.debug.look().looks_here(self.doc()) => self.say(ctx, commands::NEEDS, true),
            _ if self.docs.is_empty() => {}
            Cmd::Save | Cmd::SaveAs if self.docs[self.active].live.is_some() => {
                self.say(ctx, "Edits here go straight into the program. To keep some memory, select it and save the selection", false);
            }
            Cmd::DebugRun => {
                let d = &self.docs[self.active];
                match d.buffer.path.clone() {
                    Some(p) => {
                        let main = source::has_main(d);
                        self.debug.ask_launch(&self.settings, p, d.buffer.dirty());
                        self.debug.offer_main(&self.settings, main);
                    }
                    None => self.say(ctx, "Save this file first. Only programs on disk can run", true),
                }
            }
            Cmd::RunToCursor => {
                let d = &self.docs[self.active];
                let memory = self.debug.memory_doc;
                let view = self.debug.view().filter(|v| v.stopped());
                let place = Space::of(d, memory).zip(d.va(d.beginning(d.focus().start))).and_then(|(space, va)| debug::place(space, va, view.as_deref()));
                let Some(place) = place else { return self.no_place(ctx) };
                if let Some(v) = view {
                    match v.address(&place) {
                        Some(a) => self.send(Command::RunTo(a)),
                        None => self.say(ctx, "This file is not loaded in the program", true),
                    }
                }
            }
            Cmd::Save => {
                self.save(ctx, self.active, None);
            }
            Cmd::SaveAs => {
                let id = self.docs[self.active].id;
                self.pick(ctx, Purpose::SaveAs(id));
            }
            Cmd::Reload => {
                let d = &self.docs[self.active];
                if d.buffer.dirty() {
                    self.dialog = Some(Dialog::ConfirmReload { name: d.name.clone() });
                } else {
                    self.reload(ctx);
                }
            }
            Cmd::Close => self.ask_close(self.active),
            Cmd::Goto => self.palette.show_mode(palette::Mode::Goto),
            Cmd::GotoSymbol => self.palette.show_mode(palette::Mode::Symbols),
            Cmd::InterpretAs => self.palette.show_mode(palette::Mode::Types),
            Cmd::Untype => match self.docs[self.active].own_type().map(|m| (m.range.start, super::panels::types::title(m))) {
                Some((at, name)) => {
                    self.act(ctx, Action::ClearType(at));
                    self.say(ctx, format!("These bytes are no longer read as {name}"), false);
                }
                None => self.say(ctx, NO_TYPE, true),
            },
            Cmd::Rename => {
                match self.subject() {
                    Some(va) => self.act(ctx, Action::AskName(va)),
                    None => self.say(ctx, "Only addresses in an executable can be named. Add a bookmark instead", true),
                }
            }
            Cmd::AddNote => {
                let d = &self.docs[self.active];
                // One that is there already is meant, wherever it is. A new one goes with the instruction.
                let at = Some(d.focus().start).filter(|at| d.know.notes.contains_key(at)).unwrap_or_else(|| d.beginning(d.focus().start));
                self.dialog = Some(Dialog::Note { at, text: d.know.notes.get(&at).cloned().unwrap_or_default() });
            }
            Cmd::LoadSymbols => {
                let id = self.docs[self.active].id;
                self.pick(ctx, Purpose::Symbols(id));
            }
            Cmd::DownloadSymbols => match self.docs[self.active].missing_pdb() {
                Some(_) if let Err(why) = sym::debug::usable(&self.settings.symbol_server) => {
                    let offer = chrome::Offer { label: "Preferences", actions: vec![Action::Run(Cmd::Preferences)] };
                    dialogs::turn_to(ctx, dialogs::Part::Programs);
                    self.toast(ctx, why.into(), true, Some(offer));
                }
                Some(id) => self.dialog = Some(Dialog::ConfirmDownload { pdb: id.name.clone(), server: self.settings.symbol_server.clone() }),
                None if matches!(self.docs[self.active].know.debug, DebugState::Loaded { .. }) => self.say(ctx, "The symbols for this file are already loaded", false),
                None => self.say(ctx, "This file does not say which PDB it was built with", true),
            },
            Cmd::Compare => {
                if self.docs.len() == 2 && self.pair().is_none() {
                    self.start_compare(1 - self.active);
                } else {
                    self.pick(ctx, Purpose::Compare);
                }
            }
            Cmd::SaveSelection => {
                let d = &self.docs[self.active];
                let data = d.buffer.view().slice(d.focus()).into_owned();
                self.pick(ctx, Purpose::SaveBytes(data));
            }
            // The key of a panel that one types in leads to it, and only closes it for whoever is in it already.
            // In the others the keyboard has nothing to do, so theirs show and hide.
            Cmd::Show(p) => {
                let view = View::from(p);
                let (open, inside) = (self.panes.is_open(view), self.panes.focused().is_some_and(|f| f.id == view.id()));
                if open && (inside || !matches!(view, View::Symbols | View::Strings | View::Search)) {
                    return self.toggle(view);
                }
                if open { self.reveal(view) } else { self.toggle(view) }
                let ctx = ctx.clone();
                self.arrange(move |p, app| {
                    if p.focused().is_some_and(|f| f.id == view.id()) {
                        super::panes::Host::enter(app, &ctx, &super::views::follower(view));
                    }
                });
            }
            // Without the bytes in sight one would not see that something else was taken back than what was done last.
            Cmd::Undo | Cmd::Redo if self.views.asking.as_ref().is_some_and(|p| p.view != View::Bytes) => {
                let d = &mut self.docs[self.active];
                let done = d.undo(cmd == Cmd::Redo, now);
                let at = d.view.cursor;
                let at = d.va(at).unwrap_or(at);
                let text = match (done, cmd == Cmd::Redo) {
                    (true, false) => format!("Took back the change of the bytes at {at:X}"),
                    (true, true) => format!("Changed the bytes at {at:X} again"),
                    (false, false) => "Nothing to undo. Names, notes and bookmarks are changed where they are".into(),
                    (false, true) => "Nothing to redo".into(),
                };
                self.say(ctx, text, false);
            }
            Cmd::Transform => {
                if self.docs[self.active].selected().is_empty() {
                    return self.say(ctx, "Select some bytes to transform first", true);
                }
                self.dialog = Some(Dialog::Transform { op: patch::Op::Xor, key: String::new() });
            }
            Cmd::Find => {
                let s = &mut self.docs[self.active].search;
                (s.focus, s.show_refs) = (true, false);
                self.act(ctx, Action::Reveal(View::Search));
            }
            Cmd::Xrefs => {
                match self.subject() {
                    Some(va) => self.act(ctx, Action::FindRefs(va)),
                    None => self.say(ctx, "This position has no virtual address to search for", true),
                }
            }
            Cmd::FollowInTab | Cmd::FollowBeside => {
                let d = &mut self.docs[self.active];
                let to = d.follow_target().or_else(|| {
                    let va = super::parts::enter(&self.debug.look(), d)?;
                    d.live.as_ref().map_or_else(|| d.image.as_ref()?.va_to_offset(va), |l| l.layout.offset(va))
                });
                // Where nothing leads anywhere, the place itself stays open there.
                let to = to.unwrap_or_else(|| self.docs[self.active].focus().start);
                self.open_tab(to, cmd == Cmd::FollowBeside);
            }
            Cmd::Follow if self.docs[self.active].follow_target().is_none() => {
                match super::parts::enter(&self.debug.look(), &mut self.docs[self.active]) {
                    Some(to) => self.act(ctx, Action::GotoAddress(to)),
                    None => self.say(ctx, "Nothing to follow here", true),
                }
            }
            _ => {
                let doc = &mut self.docs[self.active];
                if let Some((text, error)) = on_doc(doc, ctx, cmd, now) {
                    self.say(ctx, text, error);
                }
            }
        }
    }

    fn ask_close(&mut self, i: usize) {
        match self.docs.get(i) {
            Some(d) if d.buffer.dirty() => {
                self.active = i;
                self.dialog = Some(Dialog::ConfirmClose { tab: i, name: d.name.clone() });
            }
            _ => self.close(i),
        }
    }

    pub(super) fn answer(&mut self, ctx: &Context, dialog: Dialog, answer: Answer) {
        match dialog {
            Dialog::ConfirmClose { tab, .. } => {
                if answer == Answer::Discard || self.save(ctx, tab, None) {
                    self.close(tab);
                }
            }
            Dialog::ConfirmQuit { .. } => {
                let ok = answer == Answer::Discard || (0..self.docs.len()).all(|i| !self.docs[i].buffer.dirty() || self.save(ctx, i, None));
                if ok {
                    self.quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Dialog::ConfirmDownload { server, .. } if answer == Answer::Save => {
                let Some(cache) = symbol_cache() else { return self.say(ctx, "There is no folder to keep downloaded symbols in", true) };
                if let Some(d) = self.docs.get_mut(self.active)
                    && let Some(id) = d.missing_pdb().cloned()
                {
                    d.download = Some(Job::spawn(Doc::wake(ctx), move |t| sym::debug::download(&id, &server, &cache, t)));
                }
            }
            Dialog::ConfirmReload { .. } if answer == Answer::Discard => self.reload(ctx),
            Dialog::ConfirmTouch { points, .. } if answer == Answer::Save => {
                session::set_all(self, points);
                self.say(ctx, "Stops at every access to the pages of these bytes", false);
            }
            _ => {}
        }
    }

    pub fn act(&mut self, ctx: &Context, action: Action) {
        let now = ctx.input(|i| i.time);
        match action {
            Action::Run(cmd) => self.run(ctx, cmd),
            Action::Toast(t) => self.say(ctx, t, false),
            Action::Error(t) => self.say(ctx, t, true),
            Action::Open(p) => self.open(ctx, p),
            Action::CloseTab(i) => self.ask_close(i),
            Action::InTab(at) => self.open_tab(at, false),
            Action::Disassemble(at) => {
                let Some(doc) = self.docs.get_mut(self.active) else { return };
                trail::followed(doc, at);
                doc.read_at(at);
                self.reveal(View::Disassembly);
            }
            // Only what a pane asks for knows from where.
            Action::Apart(to, _) => self.act(ctx, *to),
            Action::Activate(i) => {
                self.active = i.min(self.docs.len().saturating_sub(1));
                self.program.left = None;
                let code = self.at_code();
                self.arrange(move |p, _| p.resume(code));
            }
            Action::Panes(what) => {
                let ctx = ctx.clone();
                self.arrange(move |p, app| p.run(&what, &ctx, app));
            }
            Action::Reveal(view) => {
                if view.kind() == Kind::Side {
                    self.keep();
                }
                self.reveal(view);
            }
            Action::Toggle(view) => self.toggle(view),
            Action::Layout(name) => self.arrange(move |p, _| p.apply_saved(&name)),
            Action::Unsave(name) => self.arrange(move |p, _| p.remove_saved(&name)),
            Action::Shown(view, on) => self.set_shown(view, on),
            Action::Theme(name) => self.settings.theme = name,
            Action::PullOut(i) => self.pull_out(i),
            Action::CompareWith(i) => self.start_compare(i),
            Action::Debug(c) => self.send(c),
            Action::Class(a) => classes::act(self, ctx, a),
            Action::Classes(to) => classes::go(self, ctx, to),
            Action::Look(_) | Action::WhereFrom(_) | Action::Input(_) => moment::act(self, ctx, action),
            Action::GotoSpot(..) | Action::Stop { .. } | Action::SetPoint(..) | Action::Waiting(..) | Action::SetProto(..) | Action::SetSlot { .. } | Action::SetVar { .. } | Action::SetHolds { .. } | Action::KeepNote(..) => session::act(self, ctx, action),
            Action::PickCall(_) | Action::Keep(_) => debug::act(self, ctx, action),
            Action::KeepEdits(mut edits) => change::keep(self, ctx, &mut edits),
            Action::Probe(_) => offers::act(self, ctx, action),
            Action::Narrow(_) => shape_ui::act(self, ctx, action),
            Action::Definition(_) | Action::Line { .. } => source::act(self, ctx, action),
            Action::Base(_) | Action::Trail(_) => trail::act(self, ctx, action),
            Action::FindSource(file) => {
                if let Some(id) = self.doc().map(|d| d.id) {
                    self.pick(ctx, Purpose::Source(id, file));
                }
            }
            Action::Ask(text) => self.palette.ask(text),
            Action::SymbolFolders(None) => self.pick(ctx, Purpose::SymbolFolder),
            Action::SymbolFolders(Some(i)) => {
                if i < self.settings.symbol_folders.len() {
                    self.settings.symbol_folders.remove(i);
                    self.symbol_folders_changed(ctx, self.settings.symbol_folders.len() + 1);
                }
            }
            Action::Strings(text) => {
                if let Some(d) = self.doc_mut() {
                    d.strings.filter = text;
                    self.reveal(View::Strings);
                }
            }
            Action::FindText(text) => {
                if let Some(d) = self.doc_mut() {
                    (d.search.mode, d.search.query, d.search.focus) = (Mode::Text, text, true);
                    d.start_search(ctx);
                    self.reveal(View::Search);
                }
            }
            Action::Launch(_) | Action::Attach(_) if source::hold_back(self, ctx, &action) => {}
            Action::Launch(l) => {
                let ctx = ctx.clone();
                self.new_program(&ctx);
                self.debug.end();
                self.points_for(&l.program);
                self.debug.state.origin = Some(debug::Origin::Launch(l.clone()));
                let program = l.program.clone();
                let (l, main) = source::first(self, &ctx, l);
                let l = self.with_changes(&ctx, l);
                let points = self.debug.breakpoints.iter().cloned().chain(main).collect();
                self.debug.session = Some(Session::launch(l, self.lowered(points), move || ctx.request_repaint()));
                learn::started(self, &program);
            }
            Action::LookAt(pid) => self.look_at_program(ctx, pid),
            Action::ShowProgram => self.show_program(ctx),
            Action::Attach(pid) if self.attach_from_looking(ctx, pid) => {}
            Action::Attach(pid) => {
                let ctx = ctx.clone();
                self.new_program(&ctx);
                self.debug.end();
                self.debug.state.origin = Some(debug::Origin::Attach(pid));
                self.debug.session = Some(Session::attach(pid, self.lowered(self.debug.breakpoints.clone()), move || ctx.request_repaint()));
            }
            Action::GotoAddress(va) => self.goto_address(ctx, va),
            Action::CopyText(t, what) => {
                ctx.copy_text(t);
                self.say(ctx, what, false);
            }
            _ => {
                let Some(doc) = self.docs.get_mut(self.active) else { return };
                match action {
                    Action::Goto(p) => doc.jump(p..p + 1, false, now),
                    Action::Select(r) => doc.jump(r, true, now),
                    Action::Write(at, bytes, what) => {
                        doc.write(at, &bytes, false, now);
                        if !what.is_empty() {
                            self.say(ctx, what, false);
                        }
                    }
                    Action::FindRefs(va) => {
                        if let Some(e) = find_refs(doc, ctx, va) {
                            return self.say(ctx, e, true);
                        }
                        // The way a value came belongs to another question.
                        self.debug.past.chain = Default::default();
                        // The next step is often in the bytes, so the keys stay there.
                        self.keep();
                        self.arrange(|p, _| p.present(View::Search));
                    }
                    Action::Apply(s) => self.apply(ctx, s, now),
                    Action::AskName(va) => {
                        let name = || doc.image.as_ref().and_then(|i| i.name_at(va)).unwrap_or_default().to_string();
                        let text = doc.project.protos.get(&va).cloned().unwrap_or_else(name);
                        self.dialog = Some(Dialog::Rename { va, text });
                    }
                    Action::SetType(_, ref ty, _) if let Err(e) = types::parse::expr(ty, &doc.know.types) => self.say(ctx, e, true),
                    Action::Rename(..) | Action::Unname(_) | Action::SetType(..) | Action::ClearType(_) | Action::Note(..) | Action::SetSource(_) => self.correct(ctx, action),
                    _ => {}
                }
            }
        }
    }

    fn apply(&mut self, ctx: &Context, s: Suggestion, now: f64) {
        let Some(doc) = self.docs.get_mut(self.active) else { return };
        match s {
            Suggestion::Goto(p) => doc.jump(p..p + 1, false, now),
            Suggestion::Select(r) => doc.jump(r, true, now),
            Suggestion::Columns(n) => self.settings.columns = n,
            Suggestion::Template { base, source } => {
                doc.start_template(source);
                (doc.template.base, doc.template.follow) = (base, false);
                panels::types::open(ctx, panels::types::View::Template);
                self.act(ctx, Action::Reveal(View::Types));
            }
            Suggestion::Decode { range, op, key } => {
                let mut b = doc.buffer.view().slice(range.clone()).into_owned();
                patch::apply(&mut b, op, &key);
                doc.write(range.start, &b, false, now);
                self.say(ctx, format!("Decoded {}. Undo restores the original", plural(range.end - range.start, "byte", "bytes")), false);
            }
            Suggestion::SetArch(a) => doc.disasm.arch = Some(a),
            Suggestion::Probe(p) => self.act(ctx, Action::Probe(p)),
            Suggestion::Copy(t) => {
                ctx.copy_text(t);
                self.say(ctx, "Copied", false);
            }
        }
    }

    /// A file was let go over a window.
    pub(super) fn dropped(&mut self, ctx: &Context, path: &Path) {
        if classes::takes(path) { classes::import(self, ctx, path) } else { self.open(ctx, path.to_path_buf()) }
    }

    fn update_title(&mut self, ctx: &Context) {
        let t = self.doc().map_or("hexed".into(), |d| format!("{}{} - hexed", d.name, if d.buffer.dirty() { " *" } else { "" }));
        if t != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        theme::BG().to_normalized_gamma_f32()
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.remember_bookmarks();
        self.settings.panes = self.panes.arrangements.save();
        eframe::set_value(storage, STORAGE_KEY, &self.settings);
        self.debug.told.store.save();
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        theme::dress(&ctx, &self.settings);
        super::pointer::set(&ctx, self.settings.own_pointer);
        commands::set_hands(self.settings.hands);
        let mut actions = vec![];
        self.poll(&ctx, &mut actions);
        self.tend_panes(&ctx);
        if !self.panes.layout().windows.is_empty() {
            self.panes.monitors = panes::monitors(frame);
        }
        self.panes.debugging(self.debug.shows());
        self.panes.notice(&ctx, 0);
        self.views.front = self.panes.front();
        self.ask_for(None, actions);
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            self.dropped(&ctx, f.path());
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            let count = self.docs.iter().filter(|d| d.buffer.dirty()).count();
            if count > 0 {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::ConfirmQuit { count });
            }
        }
        let pane = self.panes.keys_in(0).cloned();
        self.keys(&ctx, pane.as_ref());
        self.home_points();
        debug::let_go(self, &ctx);
        let idle = !self.overlay() && !egui::Popup::is_any_open(&ctx) && ctx.memory(|m| m.focused().is_none());

        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, theme::BG());
        stage::back(ui, all);
        let mut actions = vec![];
        let bar = Rect::from_min_size(all.min, vec2(all.width(), chrome::TITLEBAR));
        let compared = self.pair().map(|(l, r)| self.docs[if self.active == l { r } else { l }].id);
        chrome::titlebar(ui, bar, &self.docs, self.active, compared, &mut actions);
        let below = Rect::from_min_max(pos2(all.left(), bar.bottom()), all.max);
        let status = Rect::from_min_max(pos2(all.left(), all.bottom() - chrome::STATUS), all.max);
        let has_doc = !self.docs.is_empty();
        let rail = Rect::from_min_max(below.min, pos2(below.left() + chrome::RAIL, if has_doc { status.top() } else { below.bottom() }));
        chrome::rail(ui, rail, |v| self.panes.is_open(v), has_doc, &mut actions);
        let room = Rect::from_min_max(rail.right_top(), pos2(all.right(), rail.bottom()));
        // The controls are about the file that the keys go to, and so is what they do.
        let away = self.aim(self.panes.focused()).and_then(|(_, id)| self.docs.iter().find(|d| d.id == id)).or(self.doc()).is_some_and(|d| self.debug.elsewhere(d));
        let (tools, controls) = (self.toolbar_height(away), debug::height(&ctx, &mut self.debug));
        // Going from tab to tab nothing slides.
        let controls = if away { 0.0 } else { controls };
        let busy = self.debug.active() && !away;
        let (mut strip, room) = room.split_top_bottom_at_y(room.top() + tools.max(controls));
        // Without a toolbar the way to the panels is beside the controls.
        if tools == 0.0 && has_doc && busy {
            let top = Rect::from_min_size(strip.min, vec2(strip.width(), debug::BAR));
            strip.max.x = self.layout_button(&mut child(ui, top, top.with_max_y(top.top() + controls.min(debug::BAR)), "toolbar"), top, &mut actions);
        }
        if tools > 0.0 {
            // The controls of the debugger take its place, or the most of it, and cover it while they come.
            let top = strip.with_max_y(strip.top() + tools);
            let end = self.toolbar(&mut child(ui, top, top, "toolbar"), top, busy && controls <= debug::BAR, away, &mut actions);
            if busy {
                strip.max.x = end;
            }
        }
        strip.max.y = strip.top() + controls;
        self.debug.state.by_line = source::by_line(self);
        let memory = self.docs.iter().find(|d| Some(d.id) == self.debug.memory_doc);
        debug::strip(&mut child(ui, strip, strip, "debugger"), strip, &mut self.debug, memory, self.docs.get(self.active), &mut actions);
        let focused = self.panes.focused().cloned();
        self.ask_for(focused.as_ref(), actions);
        self.body(ui, room);
        // What nothing else had a use for takes the keyboard back to where one worked last.
        if idle && !self.panes.spared && ctx.input(|i| i.key_pressed(Key::Escape)) && self.panes.focused().is_none_or(|p| !p.view.reads()) {
            self.panes.resume(true);
        }
        let focused = self.panes.focused().cloned();
        self.late_shortcuts(&ctx);
        if let Some((p, id)) = self.aim(focused.as_ref()) {
            let mut actions = vec![];
            let past = self.debug.told.moment.as_ref().filter(|_| Some(id) == self.debug.memory_doc).and_then(shown_then);
            self.lend(&p, id, |app| chrome::status(ui, status, &mut app.docs[app.active], &mut app.settings, past.as_deref(), &mut actions));
            self.ask_for(Some(&p), actions);
        }
        if !self.opening.is_empty() {
            progress(ui, Rect::from_min_size(below.min, vec2(below.width(), 2.0)), None);
        }
        if self.views.front == 0 {
            self.overlays(&ctx, all.bottom() - chrome::STATUS, all.center().x);
        }
        self.carry_out(&ctx);
        if !self.flush_writes() {
            self.say(&ctx, "An earlier stop cannot be changed, so this is now again", true);
        }
        if let Some(said) = self.panes.said.take() {
            self.say(&ctx, said, false);
        }
        if let Some(why) = self.program.refused.take() {
            self.say(&ctx, why, true);
            ctx.request_repaint();
        }
        chrome::drop_overlay(&ctx);
        chrome::resize_edges(&ctx);
        self.update_title(&ctx);
        self.tell_discord(&ctx);
        moments::look(self, &ctx);
        stage::finish(Some(self), &ctx);
    }
}

/// What is known of an earlier moment, in one line. `None` for now.
fn shown_then(m: &Moment) -> Option<String> {
    match m.when {
        When::Now => None,
        When::Stop(_) => Some(format!("Registers and 4 KB of stack from {} back, other memory as it is now", plural(m.back.into(), "stop", "stops"))),
        When::Step(_) => Some("Registers and what was read or written as recorded, other memory as it is now".into()),
    }
}

/// Where downloaded PDBs are kept, laid out so that debuggers can share it.
pub(super) fn symbol_cache() -> Option<PathBuf> {
    Some(eframe::storage_dir("hexed")?.join("symbols"))
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or(p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Operating system errors without the trailing error number.
fn plain(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "the file no longer exists".into(),
        io::ErrorKind::PermissionDenied if e.raw_os_error().is_some() => "access was denied. It may be running or need administrator rights".into(),
        _ => {
            let s = e.to_string();
            s.split(" (os error").next().unwrap_or(&s).trim_end_matches('.').to_string()
        }
    }
}

fn find_refs(doc: &mut Doc, ctx: &Context, va: u64) -> Option<&'static str> {
    let Some(find) = references(doc, va) else { return Some("References need an executable with an address map") };
    doc.search.show_refs = true;
    doc.search.refs = None;
    doc.search.refs_job = Some((va, Job::spawn(Doc::wake(ctx), find)));
    None
}

/// Slow work, for a job: everything in a document that leads to an address.
pub(super) fn references(doc: &Doc, va: u64) -> Option<impl FnOnce(&Token) -> Vec<Xref> + Send + 'static> {
    let (img, snap) = (doc.image.clone()?, doc.buffer.snapshot());
    let (know, here, big_endian) = (doc.know.clone(), doc.trail.base, !doc.little_endian);
    Some(move |t: &Token| {
        let mut found = xref::find(&snap, &img, va, t);
        // Offsets lead there as well as addresses do.
        if let Some(at) = img.va_to_offset(va) {
            let input = links::Input { env: Env { snap: &snap, types: &know.types, image: Some(&img), big_endian }, marks: &know.marks, here };
            found.extend(links::into(&input, at..at + 1, t).into_iter().filter_map(|l| {
                let text = if l.sure >= links::CERTAIN { "Offset in data" } else { "Perhaps an offset in data" };
                Some(Xref { offset: l.at.start, va: img.offset_to_va(l.at.start)?, len: l.at.end - l.at.start, text: text.into(), ..Default::default() })
            }));
            // Sorting keeps what was there first of two for one place.
            found.sort_by_key(|x| x.offset);
            found.dedup_by_key(|x| x.offset);
        }
        found
    })
}

/// Commands that act on the open file. Returns a message and whether it is an error.
fn on_doc(doc: &mut Doc, ctx: &Context, cmd: Cmd, now: f64) -> Option<(String, bool)> {
    let len = doc.len();
    let sel = doc.focus();
    let n = sel.end - sel.start;
    let ok = |s: String| Some((s, false));
    let err = |s: &str| Some((s.to_string(), true));
    match cmd {
        Cmd::Undo | Cmd::Redo => {
            let redo = cmd == Cmd::Redo;
            if !doc.undo(redo, now) {
                return ok(if redo { "Nothing to redo" } else { "Nothing to undo" }.into());
            }
        }
        Cmd::Copy | Cmd::CopyAs(_) => {
            const LIMIT: u64 = 32 << 20;
            if n > LIMIT {
                return err("That is too much for the clipboard. Use Save selection to file instead");
            }
            let f = match cmd {
                Cmd::CopyAs(f) => f,
                _ if doc.view.pane == super::doc::Pane::Text => Format::Text,
                _ => Format::Hex,
            };
            ctx.copy_text(doc.copy(f));
            return ok(format!("Copied {}{}", plural(n, "byte", "bytes"), if f == Format::Hex { String::new() } else { format!(" as {}", f.label().to_lowercase()) }));
        }
        Cmd::CopyOffset => {
            let va = doc.va(sel.start);
            ctx.copy_text(va.map_or_else(|| format!("{:X}", sel.start), |va| source::copied(doc, va)));
            return ok(if va.is_some() { "Virtual address copied" } else { "Offset copied" }.into());
        }
        Cmd::Paste => match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(t) => {
                let mut a = vec![];
                hexview::paste(doc, &t, now, &mut a);
                return a.into_iter().find_map(|a| match a {
                    Action::Toast(t) => Some((t, false)),
                    Action::Error(t) => Some((t, true)),
                    _ => None,
                });
            }
            Err(_) => return err("The clipboard has no text to paste"),
        },
        Cmd::SelectAll if len > 0 => (doc.view.anchor, doc.view.cursor) = (Some(0), len - 1),
        Cmd::Back | Cmd::Forward => doc.revisit(cmd == Cmd::Forward, now),
        Cmd::Follow => match doc.follow_target() {
            Some(p) => {
                trail::followed(doc, p);
                doc.jump(p..p + 1, false, now);
            }
            None => return err("Nothing to follow here"),
        },
        Cmd::FindNext | Cmd::FindPrev => match doc.adjacent_match(cmd == Cmd::FindNext) {
            Some(m) => doc.jump(m.start..m.end(), true, now),
            None => return err("No matches"),
        },
        Cmd::Bookmark if n > 0 => {
            if let Some(i) = doc.bookmarks.iter().position(|b| b.start == sel.start) {
                doc.bookmarks.remove(i);
                return ok("Bookmark removed".into());
            }
            let name = doc.va(sel.start).and_then(|va| doc.image.as_ref()?.locate(va)).unwrap_or_else(|| format!("Bookmark {}", doc.bookmarks.len() + 1));
            doc.bookmarks.push(Bookmark { start: sel.start, end: sel.end, name });
            doc.bookmarks.sort_by_key(|b| b.start);
            return ok("Bookmark added".into());
        }
        Cmd::Signature => {
            if n > 4096 {
                return err("Select at most 4,096 bytes for a signature");
            }
            let (s, _) = sig::mask(&doc.buffer.view().slice(sel), doc.arch().0);
            ctx.copy_text(sig::to_string(&s));
            return ok("Signature copied".into());
        }
        Cmd::UniqueSignature => {
            let (snap, arch) = (doc.buffer.snapshot(), doc.arch().0);
            let at = sel.start;
            doc.signature_job = Some(Job::spawn(Doc::wake(ctx), move |t| sig::unique(&snap, arch, at, t)));
        }
        Cmd::Nop => {
            let r = if n > 1 || doc.view.selection(len).as_ref() == Some(&sel) { sel } else { doc.insn_at(sel.start).map_or(sel, |i| i.offset..i.offset + i.len) };
            match patch::nops(doc.arch().0, doc.disasm.thumb, (r.end - r.start) as usize) {
                Some(b) => doc.write(r.start, &b, false, now),
                None => return err("Select whole instructions to replace them with NOPs"),
            }
        }
        Cmd::InvertBranch | Cmd::ForceBranch => {
            let Some(i) = doc.insn_at(sel.start) else { return err("There is no branch here") };
            let code = doc.buffer.view().slice(i.offset..i.offset + i.len).into_owned();
            let f = if cmd == Cmd::InvertBranch { patch::invert_branch } else { patch::force_branch };
            match f(doc.arch().0, &code) {
                Some(b) => doc.write(i.offset, &b, false, now),
                None => return err("There is no conditional branch here"),
            }
        }
        Cmd::Revert => {
            let hits: Vec<_> = doc.buffer.view().patches(100_000).into_iter().filter(|p| overlaps(&(p.offset..p.offset + p.new.len() as u64), &sel)).collect();
            if hits.is_empty() {
                return ok("Nothing has changed here".into());
            }
            if hits.iter().any(|p| p.old.is_empty()) {
                return err("The file changed length, so single patches cannot be reverted. Use undo");
            }
            for (i, p) in hits.iter().enumerate() {
                doc.write(p.offset, &p.old, i > 0, now);
            }
            return ok(format!("Reverted {}", plural(hits.len() as u64, "patch", "patches")));
        }
        Cmd::ExportPatches => {
            let list = doc.buffer.view().patches(100_000);
            if list.is_empty() {
                return ok("There are no patches to copy".into());
            }
            let hex = |b: &[u8]| crate::core::export::format(b, 0, Format::Hex);
            let text: String = list.iter().map(|p| format!("{:08X}: {} -> {}\n", p.offset, if p.old.is_empty() { "?".into() } else { hex(&p.old) }, hex(&p.new))).collect();
            ctx.copy_text(text);
            return ok(format!("Copied {}", plural(list.len() as u64, "patch", "patches")));
        }
        Cmd::ToggleInsert => {
            doc.view.insert = !doc.view.insert;
            doc.view.low_nibble = false;
        }
        Cmd::ToggleEndian => doc.little_endian = !doc.little_endian,
        _ => {}
    }
    None
}

pub(super) const NO_TYPE: &str = "You have set no type here";

/// The menu of the bytes. `runs`: there is a program, which has another tab.
pub(super) fn context_menu(resp: &egui::Response, doc: &mut Doc, runs: bool, actions: &mut Vec<Action>) {
    zoom::steady(&resp.ctx, || egui::Popup::context_menu(resp).show(|ui| {
        let (t, at) = (Table::default(), doc.view.cursor);
        let line = doc.va(at);
        let code = doc.image.as_ref().and_then(|i| i.section_at(at)).is_none_or(|s| s.exec) && doc.arch().0 != Arch::Other;
        let mut m = Menu::default();
        m.top = vec![t.row(Cmd::Copy), menus::sub(ph::COPY_SIMPLE, "Copy as", Format::ALL.map(|f| t.row(Cmd::CopyAs(f))).into()), t.row(Cmd::Paste)];
        m.go.extend(t.follow(doc, runs));
        if let Some(line) = line {
            let whom = doc.subject().unwrap_or(line);
            let (refs, other) = t.references(doc, whom, line);
            m.go.push(refs);
            if code {
                m.go.push(t.row(Cmd::Pseudocode));
            }
            if runs {
                m.go.push(t.named(Cmd::SamePlace, commands::same_place(doc.live.is_some())));
            }
            m.know.push(t.rename(doc, whom, line));
            m.stop.push(t.breakpoint(doc.points.iter().any(|p| p.at == at && p.watch.is_none()), code));
            m.more.extend(other);
        }
        m.know.extend([Cmd::AddNote, Cmd::InterpretAs].map(|c| t.row(c)));
        m.know.extend(t.untype(doc));
        m.know.push(t.bookmark(doc));
        m.know.extend([Cmd::ClassHere, Cmd::Explain].map(|c| t.row(c)));
        m.change.push(t.row(Cmd::Transform));
        if code {
            m.change.push(t.row(Cmd::Nop));
        }
        if doc.buffer.dirty() {
            m.change.push(t.row(Cmd::Revert));
        }
        m.more.extend([Cmd::Definition, Cmd::CountFromHere, Cmd::TypeFromUse].map(|c| t.row(c)));
        if doc.live.is_some() {
            m.more.extend([Cmd::WhereFrom, Cmd::ThisIsInput].map(|c| t.row(c)));
        }
        m.more.push(Item::Line);
        if code {
            m.more.extend([Cmd::InvertBranch, Cmd::ForceBranch, Cmd::Signature].map(|c| t.row(c)));
        }
        if doc.view.selection(doc.len()).is_some() {
            m.more.push(t.row(Cmd::SaveSelection));
        }
        m.show(ui, 270.0, actions);
    }));
}
