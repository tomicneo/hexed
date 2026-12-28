//! One open file: its bytes, view state, analysis results and running jobs.
use super::{anim, learn, moving, panes, remark, shape_ui, source, trail, widgets::plural};
use crate::{
    core::{
        buffer::Buffer,
        export::Format,
        inspect::Kind,
        jobs::{self, Job},
        narrow::Keep,
        search::{self, Match, Pattern},
        stats::{self, Digests, Overview},
    },
    dbg::{Breakpoint, Module, Place, Spot, Then, Trigger, moment::When},
    re::{
        decompile::Storage,
        disasm::{self, Insn, Mode},
        evidence,
        flow::Want,
        image::{self, Arch, Image},
        know::{self, Facts, Knowledge, Project},
        links,
        scan::Finding,
        seen::{Build, Digest, Store},
        smart::{self, FileModel, Insight, Probe, Suggestion},
        strings::Hit,
        sym::{self, DebugState, Options},
        template::{self, Node},
        types::{self, Env, Mark},
        xref::{self, Aim, Xref},
    },
};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range, path::PathBuf, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Pane {
    #[default]
    Hex,
    Text,
}

/// What can be done with a breakpoint before there is a program to stop.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wait {
    Turn,
    Remove,
    /// Ask when it should stop.
    Condition,
}

/// Things panels ask the app to do once the frame's borrows are over.
#[derive(Clone, Debug)]
pub enum Action {
    Run(super::commands::Cmd),
    /// Something with the pane that has the keyboard.
    Panes(panes::Do),
    /// Bring a view up and give it the keyboard.
    Reveal(panes::View),
    /// What the button of a view does: bring it up, or put it away if it can be seen.
    Toggle(panes::View),
    /// Something with a breakpoint that waits for a program.
    Waiting(Breakpoint, Wait),
    /// Something of another view that is to be seen in Classes.
    Classes(super::classes::Go),
    /// Use a layout saved under this name, or remove it.
    Layout(String),
    Unsave(String),
    /// The file map or another view that is shown or not, without the keyboard.
    Shown(panes::View, bool),
    /// The theme that the settings call this.
    Theme(String),
    /// A file is being dragged out of the title bar.
    PullOut(usize),
    /// Move the cursor there, recording history.
    Goto(u64),
    /// Show a place in the disassembly and leave the bytes where they are, with a way back.
    Disassemble(u64),
    /// Open a pane as the tab after the one that asks, which stays at this position and has its own way back.
    InTab(u64),
    /// Go there in such a pane, for whatever goes somewhere. `true`: where both can be seen.
    Apart(Box<Action>, bool),
    /// Select a range and bring it into view.
    Select(Range<u64>),
    CopyText(String, &'static str),
    FindRefs(u64),
    /// Overwrite bytes as one undo step.
    Write(u64, Vec<u8>, &'static str),
    Toast(String),
    Error(String),
    Open(PathBuf),
    CloseTab(usize),
    Activate(usize),
    CompareWith(usize),
    /// Carry out a suggestion from the heuristics.
    Apply(Suggestion),
    /// Name an address. An empty name goes back to the automatic one.
    Rename(u64, String),
    /// Hide the automatic name of an address.
    Unname(u64),
    /// Open the rename dialog for an address.
    AskName(u64),
    /// Say what sits at a file offset: a type expression and a name for it.
    SetType(u64, String, String),
    /// "There is nothing of the kind here": drop the mark at this offset. Again to take that back.
    ClearType(u64),
    /// Remark on a file offset. Empty removes it.
    Note(u64, String),
    /// Replace the user's C declarations.
    SetSource(String),
    /// Something with the classes. Handled by `classes::act`.
    Class(super::classes::Act),
    /// Start debugging what the start dialog described.
    Launch(crate::dbg::Launch),
    Attach(u32),
    /// Look at a running program without debugging it.
    LookAt(u32),
    /// Show the program that the debugger has, wherever one is.
    ShowProgram,
    Debug(crate::dbg::Command),
    /// Show an address of the debugged program in its memory document. Without a program, an
    /// address of the open file.
    GotoAddress(u64),
    /// Show a place of this session, as it was at that moment.
    GotoSpot(Spot, Option<When>),
    /// Look at another moment. Handled by `moment::act`, like the next two.
    Look(When),
    WhereFrom(Want),
    /// Follow these addresses of the program through the recording.
    Input(Range<u64>),
    /// Look at the stack from another call, 0 being the innermost.
    PickCall(usize),
    /// Put a question into the palette.
    Ask(String),
    /// Keep an eye on an expression.
    Keep(String),
    /// Put what was changed in the memory of a program that is gone into the open files.
    KeepEdits(super::change::Edits),
    /// Set breakpoints, or log, at each of these.
    Stop { places: Vec<(Place, Trigger)>, then: Then },
    /// Exchange the breakpoint of this number, or the one that was like the second, or one at the same place, or
    /// else set it.
    SetPoint(Option<u32>, Option<Breakpoint>, Breakpoint),
    /// The C prototype of the function at an address. Empty takes it back.
    SetProto(u64, String),
    /// Name and type of a stack slot, by function and offset from the stack pointer at its entry.
    SetSlot { function: u64, at: i32, name: String, ty: String },
    /// The same for a variable that the pseudocode found somewhere else, by where it is kept.
    SetVar { function: u64, at: Storage, name: String, ty: String },
    /// Where in a function a register points to which type. An empty list takes that back.
    SetHolds { function: u64, register: u8, at: Vec<(Range<u32>, String)> },
    /// Turn something hexed remarked at an address into a note.
    KeepNote(u64, String),
    /// Find out by running the program.
    Probe(Probe),
    /// Leave only results that did this since the last look.
    Narrow(Keep),
    /// Show the text that says what something is. Handled by `source::act`, like the next.
    Definition(source::Of),
    /// Show a line of a source file, named as the PDB does.
    Line { file: String, line: u32 },
    /// Show the strings with this text in the panel for them.
    Strings(String),
    /// Look for a text in the bytes.
    FindText(String),
    /// Ask for a folder to look for PDBs in, or leave out the one with this number.
    SymbolFolders(Option<usize>),
    /// Ask where this file of the PDB is on this computer. The answer goes to `source::found`.
    FindSource(String),
    /// Count offsets from this place in the file, or no longer. Handled by `trail::act`, like the next.
    Base(Option<u64>),
    Trail(trail::Hop),
}

#[derive(Clone, Default)]
pub struct View {
    /// Row at the top of the viewport. f64 keeps pixel precision in multi-GB files.
    pub scroll: f64,
    pub target: f64,
    pub cursor: u64,
    pub anchor: Option<u64>,
    /// The next digit typed replaces the low nibble.
    pub low_nibble: bool,
    /// The generation of the bytes after the digit before that, which it completes if nothing came between.
    pub digit: u64,
    pub pane: Pane,
    pub insert: bool,
    pub cols: u64,
    pub rows_visible: f64,
    /// The most rows there can be, which is when nothing is written between them.
    pub rows_most: f64,
    /// Where the cursor was when the grid last made sure that it is in view.
    pub looked: u64,
    /// Animated caret: x in the hex pane, x in the text pane, row.
    pub caret: Option<[f64; 3]>,
    /// Recently changed ranges and when they changed.
    pub flashes: Vec<(Range<u64>, f64)>,
    /// Target of the last jump, which pulses so the eye can find it.
    pub pulse: Option<(Range<u64>, f64)>,
    pub hover: Option<u64>,
    /// Range emphasised by whatever a panel is hovering.
    pub highlight: Option<Range<u64>>,
    /// Address whose name the pointer is on, which is what F2 renames.
    pub hot_name: Option<u64>,
}

impl View {
    /// The selection, or `None` when only the caret is present.
    pub fn selection(&self, len: u64) -> Option<Range<u64>> {
        let a = self.anchor?;
        let r = a.min(self.cursor)..(a.max(self.cursor) + 1).min(len);
        (r.start < r.end).then_some(r)
    }

    /// The selection, or the byte under the caret.
    pub fn target_range(&self, len: u64) -> Range<u64> {
        self.selection(len).unwrap_or(self.cursor.min(len)..(self.cursor + 1).min(len))
    }

    /// Stay within a file that got shorter in another pane.
    pub fn within(&mut self, len: u64) {
        if self.cursor > len {
            (self.cursor, self.low_nibble) = (len, false);
        }
        self.anchor = self.anchor.map(|a| a.min(len.saturating_sub(1)));
    }

    fn row(&self, pos: u64) -> f64 {
        (pos / self.cols.max(1)) as f64
    }

    pub fn max_scroll(&self, len: u64) -> f64 {
        // What is between the rows differs from place to place, and the end must not move with it.
        (self.row(len) - self.rows_most.max(self.rows_visible) * 0.5).max(0.0)
    }

    pub fn move_to(&mut self, pos: u64, extend: bool, len: u64) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = pos.min(if extend { len.saturating_sub(1) } else { len });
        self.low_nibble = false;
        self.reveal(len, 1.0);
    }

    /// Scroll just enough to show the caret with `margin` rows around it.
    pub fn reveal(&mut self, len: u64, margin: f64) {
        let row = self.row(self.cursor);
        let vis = self.rows_visible.max(4.0);
        let margin = margin.min(vis * 0.4);
        if row < self.target + margin {
            self.target = row - margin;
        } else if row > self.target + vis - 1.5 - margin {
            self.target = (row - vis + 1.5 + margin).ceil();
        }
        self.settle(len);
    }

    fn settle(&mut self, len: u64) {
        self.target = self.target.clamp(0.0, self.max_scroll(len));
        // Crossing megabytes should feel like arriving, not like a blur.
        let far = self.rows_visible.max(8.0) * 1.5;
        let d = self.target - self.scroll;
        if d.abs() > far {
            self.scroll = self.target - d.signum() * 10.0;
        }
    }

    /// Go there without a way back, which `Doc::jump` keeps.
    pub fn jump(&mut self, range: Range<u64>, select: bool, len: u64, now: f64) {
        let start = range.start.min(len);
        self.land(start);
        if select && range.end > range.start + 1 {
            self.anchor = Some(start);
            self.cursor = range.end.min(len).saturating_sub(1).max(start);
        }
        self.show_at(start, len);
        self.pulse = Some((start..range.end.max(start + 1).min(start + 4096), now));
    }

    fn land(&mut self, pos: u64) {
        self.cursor = pos;
        self.anchor = None;
        self.low_nibble = false;
    }

    /// Leave the view alone if `pos` is comfortably visible, else put it in the upper third.
    fn show_at(&mut self, pos: u64, len: u64) {
        let row = self.row(pos);
        if row < self.target + 1.0 || row > self.target + self.rows_visible - 3.0 {
            // On a whole row, so that none is cut in half by the heading.
            self.target = (row - self.rows_visible * 0.3).floor();
        }
        self.settle(len);
    }

    fn revisit(&mut self, p: u64, len: u64, now: f64) {
        let p = p.min(len);
        self.land(p);
        self.show_at(p, len);
        self.pulse = Some((p..p + 1, now));
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Bookmark {
    pub start: u64,
    pub end: u64,
    pub name: String,
}

#[derive(Default)]
pub struct SearchState {
    pub mode: search::Mode,
    pub query: String,
    pub replace: String,
    pub ignore_case: bool,
    pub error: String,
    pub matches: Arc<Vec<Match>>,
    pub job: Option<Job<Vec<Match>>>,
    /// When the query last changed; searching waits for a pause in typing.
    pub dirty_at: Option<f64>,
    pub ran: bool,
    pub focus: bool,
    pub refs: Option<(u64, Vec<Xref>)>,
    pub refs_job: Option<(u64, Job<Vec<Xref>>)>,
    pub show_refs: bool,
}

#[derive(Default)]
pub struct StringsState {
    /// Shared with whoever goes through them away from the frame.
    pub hits: Arc<Vec<Hit>>,
    pub job: Option<Job<Vec<Hit>>>,
    pub generation: Option<u64>,
    pub min: usize,
    pub filter: String,
    pub shown: Vec<u32>,
    pub shown_for: Option<(String, usize)>,
}

impl StringsState {
    /// All of them, once they are read.
    pub fn read(&self) -> Option<Arc<Vec<Hit>>> {
        (self.generation.is_some() && self.job.is_none()).then(|| self.hits.clone())
    }
}

#[derive(Default)]
pub struct SymbolsState {
    pub filter: String,
    pub kind: usize,
    pub source: Option<sym::Source>,
    /// Indices into the symbols of `image`, which may lag behind the document's.
    pub shown: Vec<u32>,
    pub image: Option<Arc<Image>>,
    /// How many names each `Source` gave.
    pub sources: [usize; 5],
    pub shown_for: Option<(String, usize, Option<sym::Source>, u64)>,
    pub job: Option<Job<(Arc<Image>, Vec<u32>, [usize; 5])>>,
}

pub struct TemplateState {
    pub source: String,
    /// The text that it began with, of which nobody in here is the author.
    pub began: String,
    pub base: u64,
    pub nodes: Vec<Node>,
    pub error: String,
    pub applied: Option<(String, u64, u64, bool)>,
    pub follow: bool,
}

#[derive(Default)]
pub struct DisasmState {
    pub anchor: u64,
    /// It begins at the cursor only because nothing told yet where the code around it begins.
    pub unsure: bool,
    pub insns: Vec<Insn>,
    /// Anchor, buffer generation, mode, and `Doc::revision` (0 without an image).
    pub key: Option<(u64, u64, Arch, bool, u64)>,
    pub arch: Option<Arch>,
    pub thumb: bool,
    /// The headers of the file are shown as code, since somebody has asked for that.
    pub headers: bool,
    pub scroll_to: Option<usize>,
    /// The function at the cursor as boxes, while it is shown that way.
    pub graph: Option<super::dock::graph::Kept>,
    pub light: Spotlight,
}

/// The position in the code, beside the one in the data that `View` has. The listing follows the
/// cursor through code, and stays where it is while the cursor is on anything else.
#[derive(Clone, Default)]
pub struct Spotlight {
    pub at: u64,
    /// The instructions a command in the listing is about.
    pub selected: Range<u64>,
    /// Cursor position that keeps `at` where it is.
    held: Option<u64>,
    /// Went somewhere the listing has not scrolled to yet.
    moved: bool,
    last: Last,
    /// Whether there is a listing on screen. One that nobody sees must not take a jump for itself.
    pub drawn: bool,
    /// Where both positions were.
    pub back: Vec<Both>,
    pub forward: Vec<Both>,
}

/// What brought about the newest of the two positions.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Last {
    #[default]
    Grid,
    /// The program took the listing along, while the user was in the grid.
    Went,
    /// The user chose something in the code. When the program goes on, the listing and what
    /// commands are about go along together.
    Chosen,
}

#[derive(Clone, Copy, Debug)]
pub struct Both {
    pub grid: u64,
    pub code: u64,
    /// The user was in the code, and not in the grid.
    pub chosen: bool,
}

/// It is the same place whichever of the two was used last.
impl PartialEq for Both {
    fn eq(&self, o: &Self) -> bool {
        (self.grid, self.code) == (o.grid, o.code)
    }
}

impl Spotlight {
    /// Show `at` for as long as the cursor stays where it is.
    pub fn hold(&mut self, cursor: u64, at: u64) {
        if self.at != at {
            self.moved = true;
            if self.last == Last::Grid {
                self.last = Last::Went;
            }
        }
        (self.at, self.held, self.selected) = (at, Some(cursor), at..at + 1);
    }
    /// The same because the user asked for that place, so commands are about it.
    fn choose(&mut self, cursor: u64, at: u64) {
        self.hold(cursor, at);
        self.last = Last::Chosen;
    }
    /// Follow the cursor again.
    pub fn release(&mut self) {
        self.held = None;
    }
    /// The user picked this in the listing itself, so nothing has to scroll.
    pub fn pick(&mut self, cursor: u64, selected: Range<u64>) {
        (self.at, self.held, self.moved, self.last) = (selected.start, Some(cursor), false, Last::Chosen);
        self.selected = selected;
    }
    /// Everything in the document has moved.
    pub fn map(&mut self, to: impl Fn(u64) -> u64) {
        let len = self.selected.end - self.selected.start;
        (self.at, self.held) = (to(self.at), self.held.map(&to));
        self.selected = to(self.selected.start)..to(self.selected.start) + len;
        for b in self.back.iter_mut().chain(&mut self.forward) {
            *b = Both { grid: to(b.grid), code: to(b.code), ..*b };
        }
    }
    /// The user turned to the grid.
    pub fn leave(&mut self) {
        self.last = Last::Grid;
    }
    /// Where the listing is while it is held away from the cursor.
    pub fn apart(&self, cursor: u64) -> Option<u64> {
        self.held.filter(|c| *c == cursor && self.at != cursor).map(|_| self.at)
    }
    /// Take in where the cursor is, once a frame. `along`: the listing goes there too. Returns
    /// whether it has to scroll.
    pub fn follow(&mut self, cursor: u64, selected: Range<u64>, along: bool) -> bool {
        self.attend(cursor, selected, along);
        std::mem::take(&mut self.moved)
    }
    fn attend(&mut self, cursor: u64, selected: Range<u64>, along: bool) {
        if self.held == Some(cursor) && self.at != cursor {
            return;
        }
        if along {
            self.moved |= self.at != cursor;
            (self.at, self.held, self.selected) = (cursor, None, selected);
        } else {
            (self.held, self.selected) = (Some(cursor), self.at..self.at + 1);
        }
        self.last = Last::Grid;
    }
}

/// A breakpoint, as an offset in the document.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Point {
    pub at: u64,
    /// How many bytes are watched for access. `None` stops when they are executed.
    pub watch: Option<u64>,
    /// Off when disabled or not working.
    pub on: bool,
    pub conditional: bool,
    /// Writes down what goes by and does not stop.
    pub logs: bool,
}

pub struct Doc {
    pub id: u64,
    pub name: String,
    pub buffer: Buffer,
    pub view: View,
    /// The file's structure with every known name. Same as `know.image` once that is ready.
    pub image: Option<Arc<Image>>,
    /// Names, types and what sits where.
    pub know: Arc<Knowledge>,
    /// Goes up whenever `image` or `know` changes, so cached views know to refresh.
    pub revision: u64,
    /// What the user told us. Change it through `edit_project`.
    pub project: Project,
    pub symbols_from: Options,
    /// Types that would fit the bytes at the cursor, best first.
    pub guesses: Vec<Mark>,
    pub(super) guesses_for: Option<(u64, u64, u64)>,
    /// `image` as the headers alone describe it.
    headers: Option<Arc<Image>>,
    facts: Option<Arc<Facts>>,
    facts_job: Option<Job<(Arc<Facts>, Basis, Knowledge)>>,
    know_job: Option<Job<(Basis, Knowledge)>>,
    /// The last knowledge that was put together here, and what its image was made from.
    made: Option<(Basis, Arc<Knowledge>)>,
    /// When to take in what changed in `project` without anybody waiting for it.
    project_due: Option<f64>,
    /// What running this build has shown.
    pub(super) seen: Option<Arc<Digest>>,
    /// The builds, where they begin, and the buffer generation it was last made for. `None`: there is
    /// more by now.
    seen_for: Option<(Vec<(Build, u64)>, u64)>,
    seen_job: Option<Job<Digest>>,
    /// When that was started.
    seen_at: f64,
    pub download: Option<Job<Result<PathBuf, String>>>,
    pub overview: Overview,
    pub little_endian: bool,
    pub bookmarks: Vec<Bookmark>,
    pub search: SearchState,
    pub strings: StringsState,
    pub symbols: SymbolsState,
    pub template: TemplateState,
    pub disasm: DisasmState,
    pub inspect_edit: Option<(Kind, String)>,
    pub digests: Option<Digests>,
    pub digest_job: Option<Job<Digests>>,
    pub findings: Option<Vec<Finding>>,
    pub scan_job: Option<Job<Vec<Finding>>>,
    /// Background survey of the whole file.
    pub model: Option<Arc<FileModel>>,
    model_job: Option<Job<FileModel>>,
    /// What the bytes under the cursor probably are.
    pub insights: Vec<Insight>,
    insights_for: Option<(u64, Option<Range<u64>>, u64, u64, bool, bool, Arch)>,
    pub signature_job: Option<Job<Option<crate::re::sig::Unique>>>,
    analysis_job: Option<Job<(Option<Arc<Image>>, Overview)>>,
    analysed: Option<u64>,
    changed_at: Option<f64>,
    pub opened_at: f64,
    pub disk_warning: bool,
    /// Where the program has put something else than what this file has, sorted. Set by `unpack`.
    pub differs: Vec<Range<u64>>,
    /// Set when this shows a running program's memory instead of a file.
    pub live: Option<super::live::Live>,
    /// The debugged program's next instruction, and breakpoints, inside this document.
    pub next: Option<u64>,
    pub points: Vec<Point>,
    /// The breakpoints that the next program gets, without those of other open files. Empty while one is debugged,
    /// which has its own.
    pub waiting: Vec<Breakpoint>,
    /// What other files remember about this document.
    pub rows: remark::State,
    pub narrow: shape_ui::State,
    pub moving: moving::State,
    pub trail: trail::State,
    pub lines: source::Known,
}

/// What the image of the knowledge was made from. Most of what the user says changes none of it, and then
/// the image can stay, which is most of the work in a large program.
#[derive(Clone)]
struct Basis {
    headers: Option<Arc<Image>>,
    facts: Option<Arc<Facts>>,
    seen: Option<Arc<Digest>>,
    names: BTreeMap<u64, String>,
    modules: BTreeMap<u64, String>,
}

impl Basis {
    fn same(&self, o: &Self) -> bool {
        fn is<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            a.as_ref().map(Arc::as_ptr) == b.as_ref().map(Arc::as_ptr)
        }
        is(&self.headers, &o.headers) && is(&self.facts, &o.facts) && is(&self.seen, &o.seen) && self.names == o.names && self.modules == o.modules
    }
}

/// Seconds without another change of a class before names and types are put together again.
const PAUSE: f64 = 0.35;
/// Above this, analysis of an edited file would mean copying it on every pause.
const REANALYSE_LIMIT: u64 = 128 << 20;
/// Strings of more than this are read only by who asks for them.
const UNASKED: u64 = 1 << 30;
/// Seconds without an edit before anything looks at the bytes again.
const SETTLED: f64 = 0.5;
/// Seconds between two looks at what was seen. A program that runs tells something all the time.
const SHARE: f64 = 1.0;

impl Doc {
    pub fn new(id: u64, buffer: Buffer, now: f64) -> Self {
        let name = buffer.path.as_ref().and_then(|p| p.file_name()).map_or("untitled".into(), |n| n.to_string_lossy().into_owned());
        Self {
            id,
            name,
            buffer,
            view: View { cols: 16, ..Default::default() },
            image: None,
            know: Arc::default(),
            revision: 0,
            project: Project::default(),
            symbols_from: Options::default(),
            guesses: vec![],
            guesses_for: None,
            headers: None,
            facts: None,
            facts_job: None,
            know_job: None,
            made: None,
            project_due: None,
            seen: None,
            seen_for: None,
            seen_job: None,
            seen_at: f64::NEG_INFINITY,
            download: None,
            overview: Overview::default(),
            little_endian: true,
            bookmarks: vec![],
            search: SearchState::default(),
            strings: StringsState { min: 5, ..Default::default() },
            symbols: SymbolsState::default(),
            template: TemplateState { source: template::PRESETS[0].1.into(), began: template::PRESETS[0].1.into(), base: 0, nodes: vec![], error: String::new(), applied: None, follow: true },
            disasm: DisasmState::default(),
            inspect_edit: None,
            digests: None,
            digest_job: None,
            findings: None,
            scan_job: None,
            model: None,
            model_job: None,
            insights: vec![],
            insights_for: None,
            signature_job: None,
            analysis_job: None,
            analysed: None,
            changed_at: None,
            opened_at: now,
            disk_warning: false,
            differs: vec![],
            live: None,
            next: None,
            points: vec![],
            waiting: vec![],
            rows: Default::default(),
            narrow: Default::default(),
            moving: Default::default(),
            trail: Default::default(),
            lines: Default::default(),
        }
    }

    pub fn len(&self) -> u64 {
        self.buffer.len()
    }
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn selected(&self) -> Range<u64> {
        self.view.target_range(self.len())
    }

    /// What a command is about: what is selected in the grid, or marked in the listing, wherever the
    /// user chose something last. The program going on does not lead from one to the other.
    pub fn focus(&self) -> Range<u64> {
        let l = &self.disasm.light;
        if l.last == Last::Chosen && l.apart(self.view.cursor).is_some() { l.selected.clone() } else { self.selected() }
    }

    /// The position that moved last, and whether it is the one in the code. `None` when grid and
    /// listing are at the same place.
    pub fn newest(&self) -> (u64, Option<bool>) {
        let l = &self.disasm.light;
        match l.apart(self.view.cursor) {
            Some(at) if l.last != Last::Grid => (at, Some(true)),
            Some(_) => (self.view.cursor, Some(false)),
            None => (self.view.cursor, None),
        }
    }

    /// Where the listing is.
    pub fn code(&self) -> u64 {
        self.disasm.light.apart(self.view.cursor).unwrap_or(self.view.cursor)
    }

    /// Whether the listing belongs at a position. Where nothing says what is code, all of it may be.
    pub(super) fn runs(&self, pos: u64) -> bool {
        // The image takes a while to learn of memory that was laid out anew.
        if let Some(l) = &self.live {
            return l.layout.region(pos).is_some_and(|r| r.exec);
        }
        self.image.as_ref().is_none_or(|i| i.section_at(pos).is_some_and(|s| s.exec) || !i.sections.iter().any(|s| s.exec))
    }

    /// Whether the listing goes where the cursor is. Once it shows code, data does not take it away.
    fn along(&self) -> bool {
        self.runs(self.view.cursor) || !self.runs(self.disasm.light.at)
    }

    /// Bring the listing's position up to date, once a frame. Returns whether it has to scroll.
    pub fn follow(&mut self) -> bool {
        let (cursor, selected, along) = (self.view.cursor, self.selected(), self.along());
        self.disasm.light.follow(cursor, selected, along)
    }

    /// Both positions as they are now. Whether the listing has to scroll stays to be asked.
    pub(super) fn both(&mut self) -> Both {
        let (cursor, selected, along) = (self.view.cursor, self.selected(), self.along());
        self.disasm.light.attend(cursor, selected, along);
        Both { grid: cursor, code: self.disasm.light.at, chosen: self.disasm.light.last == Last::Chosen }
    }

    /// Go to a place. Data moves only the grid. Code moves the listing, and the grid as well unless
    /// that shows data beside it. Asking again for what the listing has already, or for something to be
    /// selected, is about the grid.
    pub fn jump(&mut self, range: Range<u64>, select: bool, now: f64) {
        let was = self.both();
        let start = range.start.min(self.len());
        if !select && self.disasm.light.drawn && self.image.is_some() && self.runs(start) && !self.runs(was.grid) && self.runs(was.code) && was.code != start {
            self.disasm.light.choose(was.grid, start);
            self.remember(was);
        } else {
            self.show(range, select, now);
        }
    }

    /// The user clicked code in the listing. Only markers move, so there is no way back to keep, and
    /// data in the grid stays there.
    pub fn pick(&mut self, range: Range<u64>) {
        if self.runs(self.view.cursor) || !self.runs(range.start) {
            let len = self.len();
            self.view.move_to(range.start, false, len);
            // The cursor on the first byte, where the patch commands expect it.
            self.view.anchor = (range.end > range.start + 1).then(|| range.end.min(len) - 1);
        }
        self.disasm.light.pick(self.view.cursor, range);
    }

    /// Go to a place in the grid, whatever it shows now.
    pub fn show(&mut self, range: Range<u64>, select: bool, now: f64) {
        let (was, len) = (self.both(), self.len());
        self.view.jump(range, select, len, now);
        self.disasm.light.release();
        self.disasm.light.leave();
        self.remember(was);
    }

    /// A text that stands beside the listing is read here now. The listing and what commands are about go along,
    /// while the grid and the keyboard stay.
    pub fn point(&mut self, at: u64) {
        self.disasm.light.choose(self.view.cursor, at);
    }

    /// The same for somebody who went there, with a way back.
    pub fn read_at(&mut self, at: u64) {
        let was = self.both();
        self.point(at);
        self.remember(was);
    }

    /// Where both positions were before a jump, if it led anywhere else.
    fn remember(&mut self, was: Both) {
        if self.both() != was {
            self.disasm.light.back.push(was);
            self.disasm.light.forward.clear();
        }
    }

    /// Back to where both positions were before the last jump, or forward again.
    pub fn revisit(&mut self, forward: bool, now: f64) {
        let here = self.both();
        let l = &mut self.disasm.light;
        let (from, to) = if forward { (&mut l.forward, &mut l.back) } else { (&mut l.back, &mut l.forward) };
        let Some(b) = from.pop() else { return };
        to.push(here);
        if b.grid != here.grid || b.code == b.grid {
            if b.grid != here.grid {
                let len = self.len();
                self.view.revisit(b.grid, len, now);
            }
            self.disasm.light.hold(b.grid, b.code);
            self.disasm.light.last = if b.chosen { Last::Chosen } else { Last::Grid };
        } else if b.code != here.code {
            self.disasm.light.choose(b.grid, b.code);
        }
    }

    /// Call after any edit so the change is seen and analysis catches up.
    pub fn touched(&mut self, range: Range<u64>, now: f64) {
        self.view.flashes.retain(|f| now - f.1 < 1.0);
        if self.view.flashes.len() < 64 {
            self.view.flashes.push((range, now));
        }
        self.changed_at = Some(now);
    }

    pub fn write(&mut self, at: u64, data: &[u8], join: bool, now: f64) {
        self.buffer.overwrite(at, data, join);
        self.touched(at..at + data.len() as u64, now);
    }

    pub fn undo(&mut self, redo: bool, now: f64) -> bool {
        let r = if redo { self.buffer.redo() } else { self.buffer.undo() };
        let Some(r) = r else { return false };
        let len = self.len();
        self.view.anchor = None;
        self.view.cursor = r.start.min(len);
        self.view.low_nibble = false;
        self.view.reveal(len, 3.0);
        self.touched(r.start..r.end.max(r.start + 1), now);
        true
    }

    /// Architecture used for code, and whether it is a guess.
    pub fn arch(&self) -> (Arch, bool) {
        match (self.disasm.arch, self.image.as_ref().map(|i| i.arch)) {
            (Some(a), _) => (a, false),
            (None, Some(a)) if a != Arch::Other => (a, false),
            _ => (Arch::X64, true),
        }
    }
    pub fn mode(&self) -> Mode {
        Mode { arch: self.arch().0, thumb: self.disasm.thumb }
    }

    /// Whether the debugged program changed this byte since the stop before.
    pub fn changed(&self, at: u64) -> bool {
        self.live.as_ref().is_some_and(|l| l.changed.get(l.changed.partition_point(|r| r.end <= at)).is_some_and(|r| r.contains(&at)))
    }

    /// Whether breakpoints make sense in this document.
    pub fn can_break(&self) -> bool {
        crate::dbg::supported() && (self.live.is_some() || self.image.as_ref().is_some_and(|i| i.format.starts_with("PE") && matches!(i.arch, Arch::X86 | Arch::X64)))
    }

    pub fn va(&self, offset: u64) -> Option<u64> {
        self.image.as_ref()?.offset_to_va(offset)
    }

    /// The instruction containing `pos`, decoded from the current listing if possible.
    pub fn insn_at(&self, pos: u64) -> Option<Insn> {
        let fresh = self.disasm.key.is_some_and(|k| k.1 == self.buffer.generation);
        if let Some(i) = self.disasm.insns.iter().find(|i| fresh && (i.offset..i.offset + i.len).contains(&pos)) {
            return Some(i.clone());
        }
        // Nobody looks at a listing here. One that begins some way before gets into step by itself,
        // and sooner from a place that surely begins an instruction.
        let from = self.image.as_ref().and_then(|i| {
            let s = i.section_at(pos).filter(|s| s.exec)?;
            let named = i.named_before(i.offset_to_va(pos)?).and_then(|n| i.va_to_offset(n.0));
            let sure = named.into_iter().chain(self.next).filter(|&o| s.offset <= o && o <= pos);
            Some(sure.max().unwrap_or(s.offset).max(pos.saturating_sub(0x1000) & !15))
        });
        let from = from.unwrap_or(pos);
        let all = disasm::disassemble(self.buffer.view(), self.image.as_ref(), self.mode(), from, (pos - from) as usize + 1);
        all.into_iter().find(|i| pos < i.offset + i.len)
    }

    /// Where what is said or done about an instruction belongs: where that begins. Other places stay as they are.
    pub fn beginning(&self, at: u64) -> u64 {
        let code = self.image.as_ref().and_then(|i| i.section_at(at)).is_some_and(|s| s.exec);
        // The graph also shows what is reached by a jump into the middle of another instruction.
        let drawn = self.disasm.graph.as_ref().and_then(|g| g.as_ref().ok());
        let shown = drawn.is_some_and(|s| s.graph.find(at).is_some_and(|(b, i)| s.graph.blocks[b].insns[i].offset == at));
        if code && !shown { self.insn_at(at).map_or(at, |i| i.offset) } else { at }
    }

    /// Whether commands are about something that executes, or the file does not say.
    pub fn in_code(&self) -> bool {
        self.image.as_ref().and_then(|i| i.section_at(self.focus().start)).is_none_or(|s| s.exec)
    }

    /// Where "follow" would go: what the instruction here means, else what the number here leads to. Where a
    /// call through a pointer went says more than where the pointer is.
    pub fn follow_target(&self) -> Option<u64> {
        let pos = self.focus().start;
        let map = |va: u64| match &self.image {
            Some(i) => i.va_to_offset(va),
            None => (va < self.len()).then_some(va),
        };
        // What its row names comes first, then where it always went, before the pointer it goes through.
        let seen = |va| self.seen.as_ref()?.targets.get(&va).copied();
        if self.in_code()
            && let Some(i) = self.insn_at(pos)
            && let Some(o) = self.rows.target(i.offset).and_then(map).or_else(|| seen(i.va).and_then(map)).or_else(|| i.target.and_then(map))
        {
            return Some(o);
        }
        links::at(&self.links(), pos).first()?.target
    }

    /// The code that the data at the cursor leads to, such as the function behind an entry of an import table.
    pub fn code_from_data(&self) -> Option<u64> {
        if self.image.is_none() || self.runs(self.focus().start) {
            return None;
        }
        self.follow_target().filter(|&to| self.runs(to))
    }

    /// The innermost type around the cursor that the user has set.
    pub fn own_type(&self) -> Option<&Mark> {
        self.own_type_at(self.focus().start)
    }

    pub fn own_type_at(&self, at: u64) -> Option<&Mark> {
        let said = |m: &&&Mark| m.origin == types::Origin::User && self.project.types.get(&m.range.start).is_some_and(|t| !t.0.is_empty());
        self.know.marks.at(at).iter().rev().find(said).copied()
    }

    /// What links are looked for in, with the place the user counts from.
    pub fn links(&self) -> links::Input<'_> {
        links::Input { env: self.env(), marks: &self.know.marks, here: self.trail.base }
    }

    /// Take over what someone else found out, instead of analysing the bytes.
    pub(super) fn describe(&mut self, ctx: &Context, headers: Arc<Image>, facts: Facts) {
        self.headers = Some(headers);
        self.facts = Some(Arc::new(facts));
        self.reassemble(ctx);
    }

    /// What typed values are read against right now.
    pub fn env(&self) -> Env<'_> {
        Env { snap: self.buffer.view(), types: &self.know.types, image: self.image.as_deref(), big_endian: !self.little_endian }
    }

    /// Gather names and types afresh, such as after choosing another PDB.
    pub fn learn(&mut self, ctx: &Context) {
        let (snap, headers, arch, path) = (self.buffer.snapshot(), self.headers.clone(), self.arch().0, self.buffer.path.clone());
        let (opts, previous, project) = (self.symbols_from.clone(), self.facts.clone(), self.project.clone());
        let (seen, mut basis) = (self.seen.clone(), self.basis());
        (self.know_job, self.project_due) = (None, None);
        self.facts_job = Some(Job::spawn(Self::wake(ctx), move |t| {
            let facts = Arc::new(know::facts(&snap, headers.as_ref(), arch, path.as_deref(), &opts, previous.as_deref(), t));
            let know = know::assemble(snap.len(), headers.as_ref(), arch, &facts, seen.as_deref(), &project);
            basis.facts = Some(facts.clone());
            (facts, basis, know)
        }));
    }

    /// Begin with another template, which counts as written by the user only once it is changed. What was
    /// written before stays with the file until then.
    pub fn start_template(&mut self, source: String) {
        (self.template.began, self.template.source) = (source.clone(), source);
    }

    /// Keep the template with the file. Memory is no file, and is gone when the program ends.
    pub(super) fn keep_template(&mut self) {
        if self.live.is_none() {
            let t = &self.template;
            self.project.template = if t.source == t.began { String::new() } else { t.source.clone() };
        }
    }

    /// Change what the user said and bring every view up to date.
    pub fn edit_project(&mut self, ctx: &Context, change: impl FnOnce(&mut Project)) {
        change(&mut self.project);
        self.reassemble(ctx);
    }

    pub(super) fn reassemble(&mut self, ctx: &Context) {
        let (len, arch, project, basis) = (self.len(), self.arch().0, self.project.clone(), self.basis());
        let old = self.made.as_ref().filter(|m| m.0.same(&basis)).map(|m| m.1.clone());
        self.project_due = None;
        self.know_job = Some(Job::spawn(Self::wake(ctx), move |_| {
            let (headers, facts, seen) = (basis.headers.as_ref(), basis.facts.clone().unwrap_or_default(), basis.seen.as_deref());
            let know = match old {
                Some(old) => know::retype(&old, len, headers, arch, &facts, seen, &project),
                None => know::assemble(len, headers, arch, &facts, seen, &project),
            };
            (basis, know)
        }));
    }

    fn basis(&self) -> Basis {
        Basis { headers: self.headers.clone(), facts: self.facts.clone(), seen: self.seen.clone(), names: self.project.names.clone(), modules: self.project.modules.clone() }
    }

    /// Take in what was changed in `project` once nothing more is changed for a moment. For classes, of
    /// which each view sees the text at once.
    pub(super) fn reassemble_soon(&mut self, ctx: &Context) {
        self.project_due = Some(ctx.input(|i| i.time) + PAUSE);
        ctx.request_repaint_after_secs(PAUSE as f32);
    }

    /// Take in what was seen of this file in other runs, and in this one when it is among `changed`. The
    /// memory of a program shows its `modules`, of which each is a file of its own.
    /// Looks at it again when the bytes are others, since a fact holds only on those it was seen on.
    /// Call once a frame. A description under way is left to finish, however much there is to tell.
    pub fn share_seen(&mut self, ctx: &Context, store: &mut Store, changed: &[Build], modules: &[Module]) {
        let Some(image) = self.image.clone() else { return };
        let builds: Vec<(Build, u64)> = learn::builds(self, modules).map(|(b, base)| (b.clone(), base)).collect();
        if builds.iter().any(|b| changed.contains(&b.0)) {
            self.seen_for = None;
        }
        if !self.describing() && let Some(d) = jobs::take(&mut self.seen_job) {
            self.tell_seen(ctx, d);
        }
        let now_for = Some((builds, self.buffer.generation));
        if self.seen_job.is_some() || self.seen_for == now_for {
            return;
        }
        let builds = now_for.iter().flat_map(|f| &f.0);
        builds.clone().for_each(|b| store.load(&b.0));
        let Some(digest) = store.digest(&builds.cloned().collect::<Vec<_>>()) else {
            self.seen_for = now_for;
            return self.tell_seen(ctx, Digest::default());
        };
        let now = ctx.input(|i| i.time);
        let wait = (self.seen_at + SHARE).max(self.changed_at.map_or(now, |t| t + SETTLED)) - now;
        if wait > 0.0 {
            return ctx.request_repaint_after_secs(wait as f32);
        }
        (self.seen_for, self.seen_at) = (now_for, now);
        let snap = self.buffer.snapshot();
        self.seen_job = Some(Job::spawn(Self::wake(ctx), move |_| digest(&|va, out| evidence::bytes(&image, &snap, va, out))));
    }

    /// Describe the file again if this is news.
    fn tell_seen(&mut self, ctx: &Context, d: Digest) {
        if self.seen.as_deref().map_or(d != Digest::default(), |old| *old != d) {
            self.seen = Some(Arc::new(d));
            self.reassemble(ctx);
        }
    }

    fn accept(&mut self, basis: Basis, mut know: Knowledge) {
        know.locals = source::locals(&self.lines).or(know.locals);
        know.guesses = self.know.guesses.clone();
        self.image = know.image.clone().or(self.headers.clone());
        self.know = Arc::new(know);
        self.made = Some((basis, self.know.clone()));
        self.revision += 1;
    }

    /// The PDB this file asks for, if it is not loaded.
    pub fn missing_pdb(&self) -> Option<&sym::PdbId> {
        match &self.know.debug {
            DebugState::Missing(id) | DebugState::Failed { id: Some(id), .. } => Some(id),
            _ => None,
        }
    }

    pub fn copy(&self, f: Format) -> String {
        let r = self.focus();
        crate::core::export::format(&self.buffer.view().slice(r.clone()), r.start, f)
    }

    pub fn wake(ctx: &Context) -> impl FnOnce() + Send + 'static + use<> {
        let ctx = ctx.clone();
        move || ctx.request_repaint()
    }

    pub fn start_search(&mut self, ctx: &Context) {
        let s = &mut self.search;
        s.dirty_at = None;
        s.job = None;
        s.show_refs = false;
        match Pattern::parse(s.mode, &s.query, s.ignore_case) {
            Err(e) => {
                s.error = e;
                s.matches = Arc::default();
                s.ran = false;
            }
            Ok(p) => {
                s.error.clear();
                let snap = self.buffer.snapshot();
                s.job = Some(Job::spawn(Self::wake(ctx), move |t| search::find_all(&snap, &p, t)));
            }
        }
    }

    /// Next match after (or before) the caret, wrapping around.
    pub fn adjacent_match(&self, forward: bool) -> Option<Match> {
        let m = &self.search.matches;
        let at = self.selected().start;
        let i = if forward { m.partition_point(|m| m.start <= at) } else { m.partition_point(|m| m.start < at).checked_sub(1).unwrap_or(m.len().checked_sub(1)?) };
        m.get(i).or(m.first()).copied()
    }

    pub fn start_strings(&mut self, ctx: &Context) {
        let (snap, min) = (self.buffer.snapshot(), self.strings.min);
        self.strings.generation = Some(self.buffer.generation);
        self.strings.job = Some(Job::spawn(Self::wake(ctx), move |t| crate::re::strings::extract(&snap, min, t)));
    }

    /// Whether the strings can be read without being asked for, as somebody only types.
    pub fn reads_strings(&self) -> bool {
        (1..=UNASKED).contains(&self.len())
    }

    /// The same for somebody who may not want them. A few threads of its own leave the others to what is drawn.
    pub fn start_strings_calmly(&mut self, ctx: &Context) {
        // Those of a program change all the time, and whoever needs them as they are now has the panel.
        let old = self.strings.generation.is_none_or(|g| self.live.is_none() && g != self.buffer.generation);
        if !old || self.strings.job.is_some() || !self.reads_strings() {
            return;
        }
        let (snap, min) = (self.buffer.snapshot(), self.strings.min);
        self.strings.generation = Some(self.buffer.generation);
        self.strings.job = Some(Job::spawn(Self::wake(ctx), move |t| {
            let read = || crate::re::strings::extract(&snap, min, t);
            match rayon::ThreadPoolBuilder::new().num_threads(4).build() {
                Ok(few) => few.install(read),
                Err(_) => read(),
            }
        }));
    }

    /// Advance background work. Returns messages worth telling the user about.
    /// Work out what the bytes at the cursor may be, if that is not known.
    pub fn guess(&mut self) {
        let key = (self.view.cursor, self.buffer.generation, self.revision);
        if self.guesses_for != Some(key) {
            self.guesses = types::recognise::at(&self.env(), self.view.cursor);
            self.guesses_for = Some(key);
        }
    }

    pub fn poll(&mut self, ctx: &Context, store: &Store) -> Vec<Action> {
        let now = ctx.input(|i| i.time);
        let mut out = vec![];

        if let Some((img, ov)) = jobs::take(&mut self.analysis_job) {
            let first = self.image.is_none() && self.analysed.is_some() && self.overview.buckets.is_empty();
            if first && let Some(i) = &img {
                self.little_endian = !i.big_endian;
            }
            let (snap, image) = (self.buffer.snapshot(), img.clone());
            self.model_job = Some(Job::spawn(Self::wake(ctx), move |t| smart::model(&snap, image.as_ref(), t)));
            self.headers = img.clone();
            self.overview = ov;
            // Until the slow part is done, names from before an edit are better than none.
            if self.image.is_none() || img.is_none() {
                self.image = img;
                self.revision += 1;
            }
            self.learn(ctx);
        }
        if let Some(at) = self.project_due {
            if now >= at {
                self.reassemble(ctx);
            } else {
                ctx.request_repaint_after_secs((at - now) as f32);
            }
        }
        if let Some((facts, basis, know)) = jobs::take(&mut self.facts_job) {
            self.facts = Some(facts);
            self.accept(basis, know);
            if self.know_job.is_some() {
                // The user changed something while the facts were gathered.
                self.reassemble(ctx);
            }
        } else if self.facts_job.is_none()
            && let Some((basis, know)) = jobs::take(&mut self.know_job)
        {
            self.accept(basis, know);
        }
        if let Some(r) = jobs::take(&mut self.download) {
            match r {
                Ok(_) => {
                    out.push(Action::Toast("Symbols downloaded".into()));
                    self.facts = None;
                    self.learn(ctx);
                }
                Err(e) => out.push(Action::Error(e)),
            }
        }
        // A running program is described by the debugger, not by its first bytes.
        let stale = self.live.is_none() && self.analysed != Some(self.buffer.generation);
        let settled = self.changed_at.is_none_or(|t| now - t > SETTLED);
        let affordable = self.analysed.is_none() || self.len() < REANALYSE_LIMIT;
        if stale && self.analysis_job.is_none() && affordable {
            if settled {
                self.analysed = Some(self.buffer.generation);
                let snap = self.buffer.snapshot();
                self.analysis_job = Some(Job::spawn(Self::wake(ctx), move |t| {
                    let img = image::parse_with(&snap.all(), t).map(Arc::new);
                    (img, stats::overview(&snap, 1024, t))
                }));
            } else {
                ctx.request_repaint_after_secs(0.55);
            }
        }

        if let Some(m) = jobs::take(&mut self.model_job) {
            self.model = Some(Arc::new(m));
        }
        let sel = self.view.selection(self.len());
        let arch = self.arch().0;
        let key = (self.view.cursor, sel.clone(), self.buffer.generation, self.revision, self.model.is_some(), self.little_endian, arch);
        if self.insights_for.as_ref() != Some(&key) {
            self.insights = smart::live(&smart::Input {
                snap: self.buffer.view(),
                image: self.image.as_ref(),
                model: self.model.as_deref(),
                cursor: self.view.cursor,
                selection: sel,
                little_endian: self.little_endian,
                arch,
                known: Some((&self.know.types, &self.know.marks)),
            });
            self.insights_for = Some(key);
        }
        self.guess();

        if let Some(m) = jobs::take(&mut self.search.job) {
            self.search.matches = Arc::new(m);
            self.search.ran = true;
        }
        if let Some(t) = self.search.dirty_at {
            if now - t > 0.14 {
                self.start_search(ctx);
            } else {
                ctx.request_repaint_after_secs(0.15);
            }
        }
        if let Some((va, job)) = &self.search.refs_job {
            match job.poll() {
                jobs::Poll::Pending => {}
                jobs::Poll::Failed => self.search.refs_job = None,
                jobs::Poll::Ready(r) => {
                    let aim = self.image.as_ref().and_then(|i| {
                        let rva = u32::try_from(va.checked_sub(i.base)?).ok()?;
                        Some(Aim { build: i.build.clone()?, rva: rva..rva.checked_add(1)? })
                    });
                    let r = match (&aim, &self.image) {
                        (Some(a), Some(i)) => xref::merged(r, &self.buffer.snapshot(), i, store, a),
                        _ => r,
                    };
                    self.search.refs = Some((*va, r));
                    self.search.refs_job = None;
                }
            }
        }
        if let Some(h) = jobs::take(&mut self.strings.job) {
            self.strings.hits = Arc::new(h);
            self.strings.shown_for = None;
        }
        if let Some(d) = jobs::take(&mut self.digest_job) {
            self.digests = Some(d);
        }
        if let Some(f) = jobs::take(&mut self.scan_job) {
            self.findings = Some(f);
        }
        if let Some(u) = jobs::take(&mut self.signature_job) {
            out.push(match u {
                Some(u) if u.matches == 1 => Action::CopyText(crate::re::sig::to_string(&u.sig), "Unique signature copied"),
                Some(u) => Action::Error(format!("No unique signature here: {} remain at {}", plural(u.matches as u64, "match", "matches"), plural(u.sig.len() as u64, "byte", "bytes"))),
                None => Action::Error("Could not decode enough code here for a signature".into()),
            });
        }
        out
    }

    /// Progress of whichever job is worth showing in the status bar.
    pub fn activity(&self) -> Option<(&'static str, Option<f32>)> {
        let p = |t: &jobs::Token| t.progress();
        if let Some(j) = &self.search.job {
            return Some(("Searching", p(&j.token)));
        }
        if let Some((_, j)) = &self.search.refs_job {
            return Some(("Finding references", p(&j.token)));
        }
        if let Some(j) = &self.narrow.job {
            return Some(("Narrowing down", p(&j.token)));
        }
        if self.narrow.learning.is_some() {
            return Some(("Comparing objects", None));
        }
        if let Some(j) = &self.strings.job {
            return Some(("Extracting strings", p(&j.token)));
        }
        if let Some(j) = &self.digest_job {
            return Some(("Hashing", p(&j.token)));
        }
        if let Some(j) = &self.scan_job {
            return Some(("Scanning", p(&j.token)));
        }
        if self.signature_job.is_some() {
            return Some(("Building signature", None));
        }
        if let Some(j) = &self.download {
            return Some(("Downloading symbols", p(&j.token)));
        }
        if let Some(j) = &self.facts_job {
            return Some(("Resolving names and types", p(&j.token)));
        }
        (self.analysis_job.is_some() || self.know_job.is_some() || self.project_due.is_some()).then_some(("Analysing", None))
    }

    /// Whether anything about it is still being worked out, also what is not worth showing there.
    pub fn working(&self) -> bool {
        self.activity().is_some() || self.model_job.is_some()
    }

    /// Whether names and types are still being gathered, so that what is shown may be out of date.
    pub fn describing(&self) -> bool {
        self.analysis_job.is_some() || self.facts_job.is_some() || self.know_job.is_some() || self.project_due.is_some()
    }

    /// Stop everything that might hold the file open.
    pub fn cancel_jobs(&mut self) {
        if self.analysis_job.is_some() || self.model_job.is_some() || self.facts_job.is_some() || self.know_job.is_some() {
            // Pick it up again afterwards.
            self.analysed = None;
        }
        self.analysis_job = None;
        self.model_job = None;
        self.facts_job = None;
        self.know_job = None;
        (self.seen_job, self.seen_for) = (None, None);
        // What would not be asked for again counts as not asked for yet.
        if self.search.job.take().is_some() {
            self.search.dirty_at = Some(0.0);
        }
        self.search.refs_job = None;
        if self.strings.job.take().is_some() {
            self.strings.generation = None;
        }
        if self.digest_job.take().is_some() {
            self.digests = None;
        }
        self.scan_job = None;
        self.signature_job = None;
    }

    pub fn step_scroll(&mut self, ctx: &Context) {
        let max = self.view.max_scroll(self.len());
        self.view.target = self.view.target.clamp(0.0, max);
        if anim::scroll(&mut self.view.scroll, self.view.target, anim::dt(ctx), 0.004) {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::{image::Section, seen::Folder};

    fn view() -> View {
        View { cols: 16, rows_visible: 20.0, ..Default::default() }
    }

    #[test]
    fn selection_is_inclusive_and_clamped() {
        let mut v = view();
        assert_eq!(v.selection(100), None);
        v.move_to(5, false, 100);
        v.move_to(2, true, 100);
        assert_eq!(v.selection(100), Some(2..6));
        v.move_to(500, true, 100);
        assert_eq!(v.selection(100), Some(5..100));
        assert_eq!(view().target_range(0), 0..0);
        let beyond = View { cursor: 9, ..view() };
        assert_eq!(beyond.target_range(5), 5..5);
    }

    #[test]
    fn jump_history() {
        let mut d = Doc::new(1, Buffer::from_vec(vec![0; 1 << 16]), 0.0);
        d.jump(0x5000..0x5001, false, 0.0);
        d.jump(0x9000..0x9010, true, 0.0);
        d.jump(0x9000..0x9010, true, 0.0);
        assert_eq!(d.selected(), 0x9000..0x9010);
        d.revisit(false, 0.0);
        assert_eq!(d.view.cursor, 0x5000);
        d.revisit(false, 0.0);
        d.revisit(false, 0.0);
        assert_eq!(d.view.cursor, 0);
        d.revisit(true, 0.0);
        assert_eq!((d.view.cursor, d.newest()), (0x5000, (0x5000, None)));
    }

    /// 0x100 bytes of headers, code from 0x100, data from 0x200.
    fn program() -> Doc {
        let part = |offset, exec| Section { name: if exec { ".text" } else { ".data" }.into(), offset, size: 0x100, va: 0x40_0000 + offset, vsize: 0x100, exec, ..Default::default() };
        let mut d = Doc::new(1, Buffer::from_vec(vec![0x90; 0x300]), 0.0);
        d.image = Some(Arc::new(Image::live(Arch::X64, 0x40_0000, None, vec![part(0x100, true), part(0x200, false)], vec![])));
        d.disasm.light.drawn = true;
        d
    }

    #[test]
    fn code_and_data_each_keep_their_place() {
        let mut d = program();
        let at = |d: &mut Doc| (d.both().grid, d.both().code);
        // A file that was just opened has shown no code yet, so everything goes along.
        d.jump(0x120..0x121, false, 0.0);
        assert_eq!((at(&mut d), d.newest()), ((0x120, 0x120), (0x120, None)));
        d.jump(0x210..0x211, false, 0.0);
        assert_eq!((at(&mut d), d.newest()), ((0x210, 0x120), (0x210, Some(false))));
        // As a click in the grid does it.
        d.view.move_to(0x220, false, 0x300);
        assert_eq!(at(&mut d), (0x220, 0x120));
        d.view.move_to(0x10, false, 0x300);
        assert_eq!(at(&mut d), (0x10, 0x120), "headers are no code either");
        d.jump(0x140..0x141, false, 0.0);
        assert_eq!((at(&mut d), d.newest(), d.focus()), ((0x10, 0x140), (0x140, Some(true)), 0x140..0x141));
        d.jump(0x140..0x141, false, 0.0);
        assert_eq!(at(&mut d), (0x140, 0x140), "asked for again, it comes to the grid too");
        d.revisit(false, 0.0);
        d.jump(0x150..0x154, true, 0.0);
        assert_eq!(at(&mut d), (0x153, 0x153), "a selection is made in the grid");
        let mut seen = vec![];
        for forward in [false, false, false, false, true, true, true, true] {
            d.revisit(forward, 0.0);
            seen.push(at(&mut d));
        }
        assert_eq!(seen, [(0x10, 0x140), (0x10, 0x120), (0x120, 0x120), (0, 0), (0x120, 0x120), (0x10, 0x120), (0x10, 0x140), (0x153, 0x153)]);
    }

    #[test]
    fn a_listing_that_is_not_on_screen_takes_no_jump() {
        let mut d = program();
        d.jump(0x120..0x121, false, 0.0);
        d.jump(0x210..0x211, false, 0.0);
        d.disasm.light.drawn = false;
        d.jump(0x140..0x141, false, 0.0);
        assert_eq!(d.view.cursor, 0x140);
    }

    #[test]
    fn a_file_without_code_behaves_as_ever() {
        let mut d = Doc::new(1, Buffer::from_vec(vec![0; 0x300]), 0.0);
        d.disasm.light.drawn = true;
        for at in [0x100, 0x20, 0x200] {
            d.jump(at..at + 1, false, 0.0);
            assert_eq!(d.both(), Both { grid: at, code: at, chosen: false });
        }
        let data = Section { name: ".data".into(), size: 0x300, va: 0x1000, vsize: 0x300, ..Default::default() };
        d.image = Some(Arc::new(Image::live(Arch::X64, 0x1000, None, vec![data], vec![])));
        d.jump(0x80..0x81, false, 0.0);
        assert_eq!(d.both(), Both { grid: 0x80, code: 0x80, chosen: false });
    }

    #[test]
    fn what_was_seen_is_compared_again_after_an_edit() {
        use crate::dbg::{Batch, Entry, Module, Spot, What};
        let b = Build { stamp: 1, size: 0x1000, sum: 2, debug: None };
        let modules = [Module { name: "a.exe".into(), size: 0x1000, build: Some(b.clone()), ..Default::default() }];
        let folder = Folder { modules: &modules, regions: &[], round: (0, ""), recorded: false, bytes: &|_, _| 0, failed: &|_, _| false, field: &|_| None, block: &|_| None };
        let mut store = Store::default();
        store.fold(&Batch { entries: vec![Entry::of(1, Spot { module: 0, offset: 0x10 }, What::Branch { taken: true })], ..Default::default() }, &folder);
        let mut d = Doc::new(1, Buffer::from_vec(vec![0; 0x1000]), 0.0);
        let mut image = Image::live(Arch::X64, 0, None, vec![], vec![]);
        image.build = Some(b.clone());
        d.image = Some(Arc::new(image));
        let ctx = Context::default();
        // One frame at this time, after which the digest under way is waited for.
        let mut frame = |d: &mut Doc, time: f64, changed: &[Build]| {
            ctx.begin_pass(eframe::egui::RawInput { time: Some(time), ..Default::default() });
            d.share_seen(&ctx, &mut store, changed, &[]);
            ctx.end_pass().textures_delta.clear();
            let started = d.seen_job.is_some();
            let start = std::time::Instant::now();
            while d.seen_job.is_some() && start.elapsed().as_secs() < 10 {
                std::thread::sleep(std::time::Duration::from_millis(1));
                if let Some(s) = jobs::take(&mut d.seen_job) {
                    d.tell_seen(&ctx, s);
                }
            }
            (started, d.seen_for.as_ref().map(|s| s.1) == Some(d.buffer.generation))
        };
        assert_eq!(frame(&mut d, 10.0, &[]), (true, true));
        assert_eq!(frame(&mut d, 20.0, &[]), (false, true), "nothing is new");
        assert_eq!(frame(&mut d, 21.0, std::slice::from_ref(&b)), (true, true));
        assert_eq!(frame(&mut d, 21.5, std::slice::from_ref(&b)), (false, false), "not at every batch");
        assert_eq!(frame(&mut d, 22.1, &[]), (true, true), "but then");
        d.write(0x10, &[0x90], false, 30.0);
        assert_eq!(frame(&mut d, 30.1, &[]), (false, false), "more may be typed");
        assert_eq!(frame(&mut d, 30.6, &[]), (true, true));
        d.undo(false, 40.0);
        assert_eq!(frame(&mut d, 40.6, &[]), (true, true));
    }

    /// Whoever waits for it, waits for the survey of the file too, which is not worth a word on the screen.
    #[test]
    fn a_survey_is_work() {
        let mut d = program();
        assert!(!d.working());
        let (go, wait) = std::sync::mpsc::channel::<()>();
        d.model_job = Some(Job::spawn(|| {}, move |_| {
            _ = wait.recv();
            FileModel::default()
        }));
        assert!(d.working() && d.activity().is_none());
        drop(go);
    }

    #[test]
    fn the_listing_can_stay_behind() {
        let mut l = Spotlight::default();
        assert!(l.follow(5, 5..9, true) && !l.follow(5, 5..9, true));
        assert_eq!((l.at, l.selected.clone()), (5, 5..9));
        l.hold(5, 100);
        assert!(l.follow(5, 5..9, true), "it has to go there once");
        assert!(!l.follow(5, 5..9, true) && l.apart(5) == Some(100));
        assert!(!l.follow(6, 6..7, false) && l.apart(6) == Some(100), "data does not take it away");
        assert!(l.follow(7, 7..8, true), "and it comes back when the cursor moves to code");
        assert_eq!((l.at, l.apart(7)), (7, None));
        l.pick(40, 40..44);
        assert!(!l.follow(40, 40..41, true));
        l.pick(40, 60..64);
        assert!(!l.follow(40, 40..41, true));
        assert_eq!((l.apart(40), l.selected.clone()), (Some(60), 60..64));
    }

    #[test]
    fn reveal_keeps_caret_visible() {
        let mut v = view();
        let len = 1 << 20;
        for pos in [0u64, 0x4000, 0x100, len, 0] {
            v.move_to(pos, false, len);
            let row = (pos / 16) as f64;
            assert!(v.target <= row && row < v.target + v.rows_visible, "{pos:x}");
        }
    }
}
