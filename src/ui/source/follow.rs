//! Which text a pane shows: for the position, for the stop of the program, or for what was asked.
use super::{
    Of,
    find::Find,
    keys::Stands,
    known::{self, Defs, File, Pdb},
    near::Search,
    text::Eye,
    values::{self, Cells},
};
use crate::{
    core::{
        buffer::Snapshot,
        jobs::{self, Job, Token},
    },
    dbg::{live::Layout, moment::When},
    re::{
        image::Image,
        know::Knowledge,
        source::{self, Definition, From, Headers, Language, Level, Place, Roots, Text, definition, ground},
        sym::DebugState,
        types::{self, Mark, Type, read},
    },
    ui::doc::Doc,
};
use eframe::egui::Context;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

/// What a pane is asked for.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Goal {
    Of(Of),
    /// The instruction at an address, in one of the functions that are inlined there.
    Level(u64, Stands),
    Line { file: String, line: u32 },
}

#[derive(Clone)]
pub(super) enum Page {
    Nothing(Nothing),
    Shape(Box<Shape>),
    Sheet(Box<Sheet>),
    Plain(Box<Plain>),
}

/// What is missing, in a sentence, and what helps.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Nothing {
    pub title: String,
    pub body: String,
    pub offers: Vec<Offer>,
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Offer {
    Symbols,
    Find(String),
    /// An outer call that has a line, by its number and that line.
    Caller(usize, String),
}

/// A definition, and the bytes that are read as it.
#[derive(Clone)]
pub(super) struct Shape {
    pub def: Arc<Definition>,
    /// The name of the type as hexed knows it.
    pub ty: String,
    pub at: Option<u64>,
    pub row: Option<Row>,
}

/// The array that an instance is in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Row {
    pub start: u64,
    pub each: u64,
    pub count: u64,
    pub nth: u64,
}

/// A source file.
#[derive(Clone)]
pub(super) struct Sheet {
    pub pdb: Arc<Pdb>,
    /// Where the module is, by the addresses of the document.
    pub base: u64,
    pub file: Arc<File>,
    pub text: Arc<Text>,
    /// The instruction it was opened for.
    pub rva: Option<u32>,
    pub levels: Vec<Level>,
    pub level: usize,
    /// The module, if the document has none with this file. It counts from zero then.
    pub away: Option<String>,
    /// The last byte of a call in here, if the code that was asked for has no text, and what is to be
    /// said about that.
    pub caller: Option<(u64, String)>,
}

/// A text that no open PDB names.
#[derive(Clone)]
pub(super) struct Plain {
    pub path: PathBuf,
    pub text: Arc<Text>,
    /// Of the document itself: where its lines begin, and which of its states they are from.
    pub starts: Option<(Arc<Vec<u64>>, u64)>,
    /// Why this line is shown.
    pub why: Option<&'static str>,
}

impl Plain {
    pub fn line(&self, at: u64) -> Option<u32> {
        self.starts.as_ref().map(|(s, _)| (s.partition_point(|x| *x <= at) as u32).max(1))
    }
}

impl Page {
    pub fn text(&self) -> Option<&Arc<Text>> {
        match self {
            Page::Nothing(_) => None,
            Page::Shape(s) => Some(&s.def.text),
            Page::Sheet(s) => Some(&s.text),
            Page::Plain(p) => Some(&p.text),
        }
    }
}

/// The stop and the call that are shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Stop {
    pub when: When,
    pub stop: u64,
    pub thread: u32,
    pub frame: usize,
    /// Its instruction, as the document counts. Of an outer call the last byte of the call.
    pub va: u64,
    pub stands: Stands,
}

/// A text that was left for another one.
pub(super) struct Past {
    goal: Goal,
    caret: (u32, u32),
    /// How many ways back the document had, so that both go back together.
    ways: usize,
    /// The document went somewhere with the same step.
    pub along: bool,
}

/// What one pane shows of one document.
pub(super) struct Shown {
    pub goal: Option<Goal>,
    pub page: Page,
    job: Option<Job<Option<Found>>>,
    /// What the page was made with.
    made: (u64, u64),
    /// The page that comes is for something else, and not for the same with more known about it.
    asked: bool,
    /// The user wanted this text, and has not just moved to its place.
    sought: bool,
    /// The position and the stop that the text stands at.
    pub place: Option<u64>,
    stop: Option<Stop>,
    /// What offsets are about, in the memory of a program.
    layout: Option<Arc<Layout>>,
    pub back: Vec<Past>,
    pub forward: Vec<Past>,
    /// How many ways back the document has.
    ways: usize,
    /// The text was asked for by its line, so the other views come there as soon as it is here.
    pub lead: bool,
    /// The text ended here because the code went on to a place that has none.
    pub lost: bool,
    /// The last position that had a text.
    pub text_at: Option<u64>,
    pub find: Option<Find>,
    /// Where to go in the page that comes, if not where that says.
    line: Option<(u32, u32)>,
    pub eye: Eye,
    pub cells: Cells,
    /// The user's own types are being changed.
    pub writing: bool,
    /// The field whose value is being typed, by its offset and size, and what was typed so far.
    pub edit: Option<(u32, u32, String)>,
    /// The value at the caret is to be typed, as asked for by keyboard.
    pub open: bool,
    /// The bytes of a field that was chosen. The keys stay in the text, which is why this is no
    /// `Action::Select`.
    pub chosen: Option<Range<u64>>,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            goal: None,
            page: Page::Nothing(Nothing { title: String::new(), body: String::new(), offers: vec![] }),
            job: None,
            made: (0, 0),
            asked: false,
            sought: false,
            place: None,
            stop: None,
            layout: None,
            back: vec![],
            forward: vec![],
            ways: 0,
            lead: false,
            lost: false,
            text_at: None,
            find: None,
            line: None,
            eye: Eye::default(),
            cells: Cells::default(),
            writing: false,
            edit: None,
            open: false,
            chosen: None,
        }
    }
}

struct Found {
    page: Page,
    /// Where to look, by line and column.
    at: (u32, u32),
}

impl Shown {
    /// The file that the page asks for, if there is one to be found.
    pub fn wants(&self) -> Option<String> {
        let Page::Nothing(n) = &self.page else { return None };
        n.offers.iter().find_map(|o| if let Offer::Find(file) = o { Some(file.clone()) } else { None })
    }

    /// Whether the program has not gone on since the page was made.
    pub fn same_stop(&self, stop: Option<Stop>) -> bool {
        stop.is_none() || self.goal.as_ref().is_some_and(|g| !matches!(g, Goal::Level(..)))
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Show something else, with a way back. Returns whether there is one.
    pub fn go(&mut self, goal: Goal) -> bool {
        let mut left = false;
        if let Some(was) = self.goal.replace(goal)
            && !matches!(self.page, Page::Nothing(_))
            && Some(&was) != self.goal.as_ref()
        {
            self.back.push(Past { goal: was, caret: self.eye.caret, ways: self.ways, along: false });
            self.forward.clear();
            left = true;
        }
        (self.job, self.made, self.line, self.writing, self.edit) = (None, (0, 0), None, false, None);
        self.sought = true;
        left
    }

    /// Show something that belongs to the same, which needs no way back.
    pub fn turn(&mut self, goal: Goal) {
        self.aim(goal);
        self.asked = true;
    }

    /// The bytes at `at` are read as the type that is shown.
    pub fn instance(&mut self, ty: &str, at: u64) {
        self.turn(Goal::Of(Of::Field { ty: ty.into(), path: String::new(), at }));
    }

    /// Back to what was shown before the last definition that was asked for, or forward again.
    /// The document goes with it where it had come along, and alone where only that went somewhere.
    pub fn revisit(&mut self, forward: bool, doc: &mut Doc, now: f64) {
        let ways = doc.disasm.light.back.len();
        let (from, to) = if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        // What was gone back over in another view is no way of this one any more.
        let gone = |p: &Past| if forward { p.ways < ways } else { p.ways > ways || p.along && p.ways == ways };
        while from.last().is_some_and(gone) {
            from.pop();
        }
        let next = |p: &Past| if !forward && p.along { p.ways + 1 == ways } else { p.ways == ways };
        let text = from.pop_if(|p| next(p));
        if text.as_ref().is_none_or(|p| p.along) {
            doc.revisit(forward, now);
        }
        if let Some(Past { goal, caret, ways, along }) = text {
            to.extend(self.goal.replace(goal).map(|goal| Past { goal, caret: self.eye.caret, ways, along }));
            (self.job, self.made, self.line, self.asked) = (None, (0, 0), Some(caret), true);
            self.place = Some(doc.newest().0);
        }
        self.ways = doc.disasm.light.back.len();
    }

    /// The document has gone where the text is, or is about to be. `left`: the text has a new way back, which is one of
    /// both if the document has one more as well.
    pub fn along(&mut self, doc: &Doc, left: bool) {
        let ways = doc.disasm.light.back.len();
        if let Some(p) = self.back.last_mut().filter(|_| left) {
            p.along = ways > self.ways;
        }
        (self.ways, self.place) = (ways, Some(doc.newest().0));
    }

    /// The same as in another pane, to begin with.
    pub fn like(other: &Shown) -> Self {
        Self { goal: other.goal.clone(), asked: true, stop: other.stop, layout: other.layout.clone(), ..Self::default() }
    }

    /// Bring it in line with the position, the stop that is shown and what is known. `calls` are
    /// those of that stop. A pinned pane has a position of its own, and does not go to the stop.
    pub fn follow(&mut self, ctx: &Context, doc: &Doc, pinned: bool, stop: Option<Stop>, calls: &Calls, headers: &Arc<OnceLock<Headers>>, search: impl FnOnce() -> Search) {
        self.settle(doc);
        self.ways = doc.disasm.light.back.len();
        let place = doc.newest().0;
        if self.page.text().is_some() && self.job.is_none() {
            self.text_at = self.place;
        }
        // Without a position it was told what to show, and has yet to learn where it stands.
        let moved = self.place.replace(place).map_or(self.goal.is_none(), |was| was != place);
        if let Some(stop) = stop.filter(|s| !pinned && self.stop != Some(*s)) {
            self.stop = Some(stop);
            let goal = Goal::Level(stop.va, stop.stands);
            // The same line again, as in a loop, may be out of sight by now.
            if self.goal.as_ref() == Some(&goal) {
                self.made = (0, 0);
            }
            self.aim(goal);
        } else if let Some(at) = self.within(doc, place).filter(|_| moved) {
            self.look(at, false);
        } else if moved {
            let va = doc.va(place).filter(|_| doc.image.as_ref().and_then(|i| i.section_at(place)).is_some_and(|s| s.exec));
            self.aim(Goal::Of(va.map_or(Of::Bytes(place), Of::Insn)));
        }
        // A better answer may be possible as soon as more is known.
        let now = (doc.revision + 1, doc.lines.version + 1);
        if let Some(goal) = self.goal.clone().filter(|_| self.made != now) {
            self.asked |= self.made == (0, 0);
            self.made = now;
            let own = if let Page::Plain(p) = &self.page { p.starts.is_some().then(|| p.clone()) } else { None };
            let with = With { own, ..With::new(doc, calls, headers, search()) };
            self.job = Some(Job::spawn(Doc::wake(ctx), move |t| with.answer(&goal, t)));
        }
    }

    /// Show what was asked for once it is there, also while nobody sees the pane.
    pub fn arrive(&mut self, doc: Option<&Doc>) {
        if let Some(Some(found)) = jobs::take(&mut self.job) {
            // Nobody knows what most of a program's memory is, and then the line where it stands says
            // more. Who asks for the text of such bytes is told that there is none.
            let wandered = !self.sought && doc.is_some_and(|d| d.live.is_some()) && matches!(self.goal, Some(Goal::Of(Of::Bytes(_))));
            if !(wandered && matches!(found.page, Page::Nothing(_)) && self.page.text().is_some()) {
                self.take(found);
            }
        }
    }

    /// Look for the position and the stop once more.
    pub fn return_to(&mut self) {
        (self.place, self.stop, self.goal) = (None, None, None);
    }

    /// What was asked for holds until the position or the stop is another one than this.
    pub fn stands(&mut self, place: u64, stop: Option<Stop>) {
        (self.place, self.stop) = (Some(place), stop);
    }

    /// Where a place that this knows is in the document now.
    pub fn now(&self, doc: &Doc, at: u64) -> u64 {
        let there = self.layout.as_ref().zip(doc.live.as_ref()).and_then(|(was, l)| l.layout.offset(was.address(at)?));
        there.unwrap_or(at)
    }

    /// Stay on the same addresses when the memory of the program is laid out anew.
    fn settle(&mut self, doc: &Doc) {
        let now = doc.live.as_ref().map(|l| l.layout.clone());
        if let (Some(was), Some(now)) = (&self.layout, &now)
            && was != now
        {
            let to = |at: u64| was.address(at).and_then(|va| now.offset(va));
            let of = |g: &mut Goal| match g {
                Goal::Of(Of::Field { ty, at, .. }) => match to(*at) {
                    Some(new) => *at = new,
                    // That memory is gone, and what the type is stays.
                    None => *g = Goal::Of(Of::Type(std::mem::take(ty))),
                },
                Goal::Of(Of::Bytes(at)) => *at = to(*at).unwrap_or(*at),
                _ => {}
            };
            self.goal.iter_mut().chain(self.back.iter_mut().chain(&mut self.forward).map(|b| &mut b.goal)).for_each(of);
            self.place = self.place.map(|at| to(at).unwrap_or(at.min(doc.len())));
            if let Page::Shape(s) = &mut self.page {
                s.at = s.at.and_then(to);
                s.row = s.row.and_then(|r| Some(Row { start: to(r.start)?, ..r }));
            }
            // An answer that is on its way is about the old places.
            if self.made != (0, 0) {
                self.made = (0, 1);
            }
        }
        self.layout = now;
    }

    /// The field at a place that is in what was asked for by its type, which may be known here only.
    fn within(&self, doc: &Doc, place: u64) -> Option<(u32, u32)> {
        let (Some(Goal::Of(Of::Field { .. })), Page::Shape(s)) = (&self.goal, &self.page) else { return None };
        let at = s.at.filter(|at| (*at..*at + s.def.size as u64).contains(&place))?;
        let field = read::place(&doc.know.types, &Type::Named(s.ty.as_str().into()), at, place).and_then(|p| s.def.field(&p.path, (place - at) as u32));
        field.map(|f| (f.at.line, f.at.cols.start))
    }

    /// Bring a place of the same text into view. A caret that is on the line already stays, since that is
    /// where the user has put it.
    fn look(&mut self, at: (u32, u32), other: bool) {
        if self.eye.caret.0 != at.0 || other { self.eye.go(at, other) } else { self.eye.again() }
    }

    /// As with `go`, but nobody asked for it.
    fn aim(&mut self, goal: Goal) {
        if self.goal.as_ref() != Some(&goal) {
            self.goal = Some(goal);
            self.sought = false;
            (self.job, self.made, self.line, self.writing, self.edit) = (None, (0, 0), None, false, None);
        }
    }

    fn take(&mut self, found: Found) {
        let same = match (&self.page, &found.page) {
            (Page::Nothing(_), Page::Nothing(_)) => true,
            (a, b) => a.text().zip(b.text()).is_some_and(|(a, b)| Arc::ptr_eq(a, b) || a.from == b.from && a.name == b.name && a.count() == b.count()),
        };
        // What became known about the same thing does not move it under the reader.
        let asked = std::mem::take(&mut self.asked);
        self.lost = !self.sought && self.page.text().is_some() && matches!(found.page, Page::Nothing(_));
        if !same {
            self.eye.go(self.line.take().unwrap_or(found.at), true);
        } else if asked {
            let at = self.line.take().unwrap_or(found.at);
            let begins = |p: &Page| if let Page::Shape(s) = p { Some(s.def.at.line) } else { None };
            self.look(at, begins(&self.page) != begins(&found.page));
        }
        self.cells.forget();
        self.page = found.page;
    }
}

/// The calls of the stop that is shown.
#[derive(Clone, Default)]
pub(super) struct Calls {
    /// Where each of them is.
    pub ips: Vec<u64>,
    /// Which one is to blame for an exception, if that is known.
    pub blame: Option<usize>,
    /// The instruction at the top as the document counts, unless an outer call was chosen, and what is
    /// to be said of its callers.
    pub top: Option<(u64, String)>,
    /// The variable of the chosen one whose bytes the position is in.
    pub lying: Option<Mark>,
}

/// All that an answer is made from, for a job.
struct With {
    know: Arc<Knowledge>,
    image: Option<Arc<Image>>,
    project: String,
    guesses: Vec<Mark>,
    modules: Vec<known::Of>,
    /// Modules whose PDB is still being opened, and those where that failed.
    opening: Vec<Range<u64>>,
    failed: Vec<(Range<u64>, String)>,
    /// The program itself, in a document of its memory.
    main: Option<Range<u64>>,
    calls: Calls,
    search: Search,
    /// The bytes of the document if it is a text itself, where it lies, and which state it is in.
    text: Option<(Snapshot, PathBuf, u64)>,
    /// The page that was made from them before.
    own: Option<Box<Plain>>,
    defs: Arc<Defs>,
    headers: Arc<OnceLock<Headers>>,
}

impl With {
    fn new(doc: &Doc, calls: &Calls, headers: &Arc<OnceLock<Headers>>, search: Search) -> Self {
        let range = |m: &known::Module| m.base..m.base + m.size;
        let of = |f: &dyn Fn(&known::State) -> bool| doc.lines.modules.iter().filter(|m| f(&m.state)).map(range).collect();
        Self {
            know: doc.know.clone(),
            image: doc.image.clone(),
            project: doc.project.source.clone(),
            guesses: crate::ui::panels::types::guesses(doc).into_iter().chain(calls.lying.clone()).collect(),
            modules: doc.lines.open(),
            opening: of(&|s| matches!(s, known::State::Waiting | known::State::Opening(_))),
            failed: doc.lines.modules.iter().filter_map(|m| if let known::State::Failed(why) = &m.state { Some((range(m), why.clone())) } else { None }).collect(),
            main: doc.live.as_ref().and_then(|_| doc.lines.main.clone()),
            calls: calls.clone(),
            search,
            text: doc.buffer.path.as_ref().filter(|p| doc.live.is_none() && doc.image.is_none() && p.extension().is_some() && Language::of(&p.to_string_lossy()) != Language::Plain).map(|p| (doc.buffer.snapshot(), p.clone(), doc.buffer.generation)),
            own: None,
            defs: doc.lines.defs.clone(),
            headers: headers.clone(),
        }
    }

    /// `None` as long as a better answer is on its way.
    fn answer(&self, goal: &Goal, token: &Token) -> Option<Found> {
        match goal {
            Goal::Level(va, stands) => self.insn(*va, *stands),
            // Many files keep structures between their code, and packed ones have everything there.
            Goal::Of(Of::Insn(va)) => {
                let at = self.image.as_ref().and_then(|i| i.va_to_offset(*va)).unwrap_or(u64::MAX);
                let read = |m: &Mark| self.inside(&m.ty, m.range.start, at);
                let coded = || self.modules.iter().any(|m| m.rva(*va).is_some_and(|r| m.pdb.lines.at(r).is_some()));
                if let Some(found) = self.know.marks.at(at).into_iter().rev().find_map(read) {
                    return Some(found);
                }
                let found = self.insn(*va, Stands::Call)?;
                // A guess counts only where nobody says that it is code.
                let guess = self.guesses.iter().filter(|m| m.range.contains(&at)).find_map(read).filter(|_| !coded());
                Some(guess.unwrap_or(found))
            }
            Goal::Of(Of::Bytes(at)) => Some(self.bytes(*at)),
            Goal::Of(Of::Type(name)) => Some(self.named(name, None)),
            Goal::Of(Of::Field { ty, path, at }) => {
                let whole = Type::Named(ty.as_str().into());
                let offset = values::offset_of(&self.know.types, &whole, path).unwrap_or(0);
                let found = if path.is_empty() { None } else { self.inside(&whole, *at, at + offset) };
                Some(found.unwrap_or_else(|| self.named(ty, Some(*at))))
            }
            Goal::Of(Of::Variable { name, at }) => {
                let of = self.modules.iter().find_map(|m| Some((m, m.rva(*at)?)));
                let var = of.and_then(|(m, rva)| {
                    let levels = m.pdb.lines.at(rva)?.levels.len();
                    (0..levels).find_map(|l| m.pdb.lines.meant(&self.know.types, rva, l, name))
                });
                let ty = var.and_then(|(v, way)| values::through(&self.know.types, &v.ty, &way)).and_then(|t| values::shape(&t));
                Some(match ty {
                    Some(ty) => self.named(&ty, None),
                    None => nothing("No definition", format!("{name} has no type with fields")),
                })
            }
            Goal::Line { file, line } => {
                if let Some((m, id)) = self.modules.iter().find_map(|m| Some((m, m.pdb.lines.file(file)?))) {
                    return Some(self.sheet(m, m.pdb.file(id), *line, None));
                }
                if !self.opening.is_empty() {
                    return None;
                }
                if let Some((_, m, id)) = self.search.with(file, Some(Path::new(file)), token).into_iter().next() {
                    let mut found = self.sheet(&m, m.pdb.file(id), *line, None);
                    if let Page::Sheet(s) = &mut found.page {
                        s.away = Some(m.name);
                    }
                    return Some(found);
                }
                Some(match source::text(Path::new(file)) {
                    Place::Right(text) => Found { page: Page::Plain(Box::new(Plain { path: file.into(), text, starts: None, why: None })), at: (*line, 0) },
                    Place::Unusable(why) => nothing("No text for this", why),
                    _ => nothing("No such file", format!("{} is not among the files of this program", short(file))),
                })
            }
        }
    }

    // ---- Text of code

    fn insn(&self, va: u64, stands: Stands) -> Option<Found> {
        if self.opening.iter().any(|r| r.contains(&va)) {
            return None;
        }
        let line = |va: u64| {
            let (m, rva) = self.modules.iter().find_map(|m| Some((m, m.rva(va)?)))?;
            Some((m, rva, m.pdb.lines.at(rva)?))
        };
        let Some((m, rva, at)) = line(va) else {
            if let Some(found) = self.caller(va).or_else(|| self.named_there(va)) {
                return Some(found);
            }
            let mut page = self.no_line(va);
            page.offers.splice(0..0, self.callers(false).next().map(|c| c.offer()));
            return Some(Found { page: Page::Nothing(page), at: (1, 0) });
        };
        // Headers of the compiler are often missing where the program's own files are not.
        let there = |l: &usize| m.pdb.file(at.levels[*l].file).text().is_some();
        let level = stands.level(&at, m.pdb.lines.function(rva).map_or(rva, |f| f.1.start));
        let level = (level..at.levels.len()).find(there).unwrap_or(level);
        let l = &at.levels[level];
        let (file, line) = (m.pdb.file(l.file), l.line);
        if file.text().is_none()
            && let Some(found) = self.caller(va)
        {
            return Some(found);
        }
        Some(self.sheet(m, file, line, Some((rva, at.levels, level))))
    }

    /// The outer calls that have a text, from the nearest on. `own`: only those in code of the user.
    fn callers(&self, own: bool) -> impl Iterator<Item = Caller<'_>> {
        self.calls.ips.iter().enumerate().skip(1).filter_map(move |(n, ip)| {
            let va = ip.wrapping_sub(1);
            let (m, rva) = self.modules.iter().find_map(|m| Some((m, m.rva(va)?)))?;
            let at = m.pdb.lines.at(rva)?;
            let level = (0..at.levels.len()).find(|l| {
                let file = m.pdb.file(at.levels[*l].file);
                file.text().is_some() && !(own && ground::whose(&file.source.path).is_some())
            })?;
            Some(Caller { n, va, m, rva, levels: at.levels, level })
        })
    }

    /// Code without a text at the top of a stop: whoever called it in the user's own code is shown.
    fn caller(&self, va: u64) -> Option<Found> {
        let (_, said) = self.calls.top.as_ref().filter(|t| t.0 == va)?;
        let c = self.callers(true).find(|c| Some(c.n) == self.calls.blame).or_else(|| self.callers(true).next())?;
        let (file, line) = (c.m.pdb.file(c.levels[c.level].file), c.levels[c.level].line);
        let mut found = self.sheet(c.m, file, line, Some((c.rva, c.levels, c.level)));
        if let Page::Sheet(s) = &mut found.page {
            s.caller = Some((c.va, said.clone()));
        }
        Some(found)
    }

    /// Rust writes the places that can panic into the program, which is as good as a line where there is
    /// no PDB. The instructions that use one have a remark that says so.
    fn named_there(&self, va: u64) -> Option<Found> {
        let note = self.know.notes.get(&self.image.as_ref()?.va_to_offset(va)?)?;
        let mut parts = note.lines().next()?.rsplitn(3, ':');
        let (_, line, file) = (parts.next()?.parse::<u32>().ok()?, parts.next()?.parse().ok()?, parts.next().filter(|f| f.ends_with(".rs"))?);
        let at = self.search.files(file).into_iter().next()?;
        let Place::Right(text) = source::text(&at) else { return None };
        Some(Found { page: Page::Plain(Box::new(Plain { path: at, text, starts: None, why: Some("This line is named by the program itself, there is no PDB") })), at: (line, 0) })
    }

    /// The document itself, if it is a text.
    fn written(&self, at: u64) -> Option<Found> {
        let (snap, path, state) = self.text.as_ref()?;
        let plain = match &self.own {
            Some(p) if p.starts.as_ref().is_some_and(|s| s.1 == *state) => p.clone(),
            _ => {
                let bytes = snap.all();
                let from = From::File { path: path.clone(), changed: false };
                let text = Text::new(path.file_name()?.to_string_lossy(), from, Text::decode(&bytes).ok()?);
                Box::new(Plain { path: path.clone(), text: Arc::new(text), starts: Some((Arc::new(Text::starts(&bytes)), *state)), why: None })
            }
        };
        let line = plain.line(at)?.min(plain.text.count().max(1));
        Some(Found { page: Page::Plain(plain), at: (line, 0) })
    }

    fn sheet(&self, m: &known::Of, file: Arc<File>, line: u32, at: Option<(u32, Vec<Level>, usize)>) -> Found {
        let Some(text) = file.text().cloned() else {
            let path = file.source.path.clone();
            let (body, offer) = match &file.place {
                Place::Refused => (format!("{path}\nThis path leads away from this computer or to a device, so it is opened only if you pick the file."), true),
                Place::Unusable(why) => (format!("{path}\n{why}"), false),
                _ if m.pdb.lines.served => (format!("{path}\nThe PDB says that its files lie on a server. hexed fetches nothing from there."), true),
                _ => (format!("{path}\nThis file is not where the PDB says it is."), true),
            };
            // Nobody has the files of Microsoft's build machines, so that is no question for the user.
            let page = match ground::whose(&path).filter(|_| matches!(file.place, Place::Missing | Place::Refused)) {
                Some(whose) => Nothing { title: super::short(&path, line), body: format!("This is code of {}, and its text is not on this computer.", whose.label()), offers: self.callers(false).next().map(|c| c.offer()).into_iter().collect() },
                None => Nothing { title: super::short(&path, line), body, offers: offer.then_some(Offer::Find(path)).into_iter().collect() },
            };
            return Found { page: Page::Nothing(page), at: (1, 0) };
        };
        let (rva, levels, level) = at.map_or((None, vec![], 0), |(rva, levels, level)| (Some(rva), levels, level));
        Found { page: Page::Sheet(Box::new(Sheet { pdb: m.pdb.clone(), base: m.base, file, text, rva, levels, level, away: None, caller: None })), at: (line, 0) }
    }

    /// Why an instruction has no line.
    fn no_line(&self, va: u64) -> Nothing {
        let say = |body: String, offers: Vec<Offer>| Nothing { title: "No source for this code".into(), body, offers };
        if let Some(m) = self.modules.iter().find(|m| m.rva(va).is_some()) {
            return say(
                match m.pdb.lines.problem() {
                    Some(why) => why,
                    None if m.pdb.lines.files().is_empty() => format!("The PDB of {} has names only, and no lines.", m.name),
                    None => "The compiler or a library made it, and the PDB knows no line for it.".into(),
                },
                vec![],
            );
        }
        if let Some((_, why)) = self.failed.iter().find(|(r, _)| r.contains(&va)) {
            return say(why.clone(), vec![Offer::Symbols]);
        }
        if self.main.as_ref().is_some_and(|m| !m.contains(&va)) {
            return say("No PDB is known for this module.".into(), vec![]);
        }
        match &self.know.debug {
            DebugState::Missing(id) => say(format!("Its PDB, {}, is not on this computer.", id.name), vec![Offer::Symbols]),
            DebugState::Failed { why, .. } => say(why.clone(), vec![Offer::Symbols]),
            _ => say("The file names no PDB, which would say what it was made from.".into(), vec![Offer::Symbols]),
        }
    }

    // ---- Text of bytes

    fn bytes(&self, at: u64) -> Found {
        if let Some(found) = self.written(at) {
            return found;
        }
        let mut marks: Vec<&Mark> = self.know.marks.at(at);
        marks.extend(self.guesses.iter().filter(|m| m.range.contains(&at)));
        marks.sort_by_key(|m| (std::cmp::Reverse(m.range.end - m.range.start), m.origin));
        if let Some(found) = marks.iter().rev().find_map(|m| self.inside(&m.ty, m.range.start, at)) {
            return found;
        }
        match marks.last() {
            Some(m) => nothing("No definition", format!("These bytes are read as {}, which has no fields.", read::name(&m.ty))),
            None => nothing("No text for this", "Nothing is known about these bytes. Give them a type, and its definition stands here.".into()),
        }
    }

    /// The best text for the byte at `at` of something that begins at `base`, with the field in it.
    fn inside(&self, ty: &Type, base: u64, at: u64) -> Option<Found> {
        let types = &self.know.types;
        let place = read::place(types, ty, base, at)?;
        let mut best: Option<(u8, Found)> = None;
        for (name, start) in place.owners.iter().rev() {
            let Some(def) = self.define(name) else { continue };
            let within = read::place(types, &Type::Named(name.clone()), *start, at);
            let plain = within.as_ref().map(|p| p.path.split('[').map(|s| s.split_once(']').map_or(s, |x| x.1)).collect::<String>()).unwrap_or_default();
            let spelled = plain.is_empty() || def.fields.iter().any(|f| f.path == plain);
            let score = 2 * spelled as u8 + (def.text.from != From::Written) as u8;
            if best.as_ref().is_some_and(|b| b.0 >= score) {
                continue;
            }
            let field = within.filter(|_| at != *start || !plain.is_empty()).and_then(|p| def.field(&p.path, (p.range.start - start) as u32).map(|f| (f.at.line, f.at.cols.start)));
            let caret = field.unwrap_or((def.at.line, def.at.cols.start));
            let row = row(types, ty, base, *start).or_else(|| self.run(name, *start, def.size as u64));
            best = Some((score, Found { page: Page::Shape(Box::new(Shape { def, ty: name.to_string(), at: Some(*start), row })), at: caret }));
        }
        let mut best = best.map(|b| b.1);
        // An enumeration has no fields, but its names say what the number is.
        if let Type::Named(n) = &place.ty
            && (best.is_none() || place.owners.is_empty())
            && let Some(def) = self.define(n)
        {
            let at = (def.at.line, def.at.cols.start);
            best = Some(Found { page: Page::Shape(Box::new(Shape { def, ty: n.to_string(), at: Some(place.range.start), row: row(types, ty, base, place.range.start) })), at });
        }
        best
    }

    /// Bytes that are read as the same type directly before and behind, such as the headers of sections.
    fn run(&self, name: &str, start: u64, each: u64) -> Option<Row> {
        let there = |at: u64| each > 0 && self.know.marks.at(at).iter().any(|m| m.range == (at..at + each) && matches!(&m.ty, Type::Named(n) if **n == *name));
        const MOST: u64 = 4096;
        let before = (1..MOST).take_while(|n| start.checked_sub(n * each).is_some_and(there)).count() as u64;
        let behind = (1..MOST).take_while(|n| there(start + n * each)).count() as u64;
        (before + behind > 0 && there(start)).then_some(Row { start: start - before * each, each, count: before + behind + 1, nth: before })
    }

    fn named(&self, name: &str, at: Option<u64>) -> Found {
        match self.define(name) {
            Some(def) => {
                let caret = (def.at.line, def.at.cols.start);
                let row = at.and_then(|at| {
                    let of = |m: &&Mark| row(&self.know.types, &m.ty, m.range.start, at);
                    self.know.marks.at(at).iter().find_map(of).or_else(|| self.run(name, at, def.size as u64))
                });
                Found { page: Page::Shape(Box::new(Shape { def, ty: name.into(), at, row })), at: caret }
            }
            None => nothing("No definition", format!("hexed knows no type called {name}.")),
        }
    }

    fn define(&self, name: &str) -> Option<Arc<Definition>> {
        if let Some(d) = self.defs.lock().unwrap().get(name) {
            return d.clone();
        }
        let types = &self.know.types;
        let of = self.modules.iter().find(|m| m.pdb.lines.definition(name).is_some()).or(self.modules.first());
        let none = Roots::default();
        let get = |headers: &Headers| definition(types, name, &self.project, of.map(|m| &*m.pdb.lines), of.map_or(&none, |m| &m.pdb.roots), headers);
        // The index of the headers takes a while, so it is made only when nothing else has the text.
        let found = get(&Headers::default()).filter(|d| d.text.from != From::Written).or_else(|| get(self.headers.get_or_init(Headers::here)));
        let found = found.map(Arc::new);
        self.defs.lock().unwrap().insert(name.into(), found.clone());
        found
    }
}

/// An outer call with a text.
struct Caller<'a> {
    n: usize,
    /// The last byte of the call.
    va: u64,
    m: &'a known::Of,
    rva: u32,
    levels: Vec<Level>,
    level: usize,
}

impl Caller<'_> {
    fn offer(&self) -> Offer {
        let l = &self.levels[self.level];
        Offer::Caller(self.n, super::short(&self.m.pdb.lines.files()[l.file as usize], l.line))
    }
}

fn nothing(title: &str, body: String) -> Found {
    Found { page: Page::Nothing(Nothing { title: title.into(), body, offers: vec![] }), at: (1, 0) }
}

fn short(path: &str) -> &str {
    Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path)
}

/// The array inside of a `ty` at `base` that has an element at `at`.
fn row(types: &types::Types, ty: &Type, base: u64, at: u64) -> Option<Row> {
    let (mut ty, mut base) = (ty.clone(), base);
    let mut found = None;
    for _ in 0..32 {
        let inside = |b: u64, t: &Type| at >= b && at < b + types.size_of(t).max(1);
        (ty, base) = match types.strip(&ty) {
            Type::Array(each, count) => {
                let size = types.size_of(each).max(1);
                let nth = at.checked_sub(base)? / size;
                let here = base + nth * size;
                if here == at && matches!(types.strip(each), Type::Named(_)) {
                    found = Some(Row { start: base, each: size, count: *count as u64, nth });
                }
                ((**each).clone(), here)
            }
            Type::Named(n) => {
                let (types::Kind::Struct(fields) | types::Kind::Union(fields)) = &types.get(n)?.kind else { return found };
                let Some(f) = fields.iter().find(|f| inside(base + f.offset as u64, &f.ty)) else { return found };
                (f.ty.clone(), base + f.offset as u64)
            }
            _ => return found,
        };
    }
    found
}
