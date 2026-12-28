//! What hexed makes of a function, in C, beside its instructions. Nobody wrote this text, and the title
//! says so. It is made in the background by `re::decompile`, while the text before it stays.
use super::{
    boxes::Boxed,
    find::Find,
    follow::{Nothing, Stop},
    text::Eye,
    values::Cells,
};
use crate::{
    core::jobs::{Job, Poll},
    re::{
        decompile::{Block, Decompiler, Flow, Kind, Known, Limits, Mark, Means, Pseudo, Statements},
        graph::{MOST, Ways},
        image::{Arch, Image},
        source::{From, Text},
    },
    ui::{app::App, doc::Doc, remark, widgets::commas},
};
use eframe::egui::Context;
use std::{collections::HashMap, ops::Range, sync::Arc};

mod draw;
pub mod keys;
mod values;

pub(super) use draw::{function, show, title, tools};

/// Texts of functions that were left, for the way back.
const KEPT: usize = 24;
/// Seconds before a text that takes long is said to be on its way.
const PATIENCE: f64 = 0.3;

/// Kept as `source::State::pseudo`.
#[derive(Default)]
pub struct State {
    pub decompiler: Arc<Decompiler>,
    /// The user last worked here.
    pub last: bool,
    pub(super) shown: HashMap<(u64, u64), Shown>,
    pages: Vec<Arc<Page>>,
    /// The pane was drawn in this frame, and the helpers may have to work again.
    drawn: bool,
    awake: bool,
    /// A step of the user that waits for the text of the function that this stop is in, and whether it
    /// goes into calls.
    waiting: Option<(u64, bool)>,
}

/// What a text is made from: document, function, the document's revision, the bytes, and
/// how wide it may be.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Key {
    doc: u64,
    function: u64,
    revision: u64,
    code: u64,
    /// Characters that fit into a line.
    columns: u32,
    /// With its blocks. They take as much room again as the text, so they are not made for nothing.
    boxes: bool,
}

impl Key {
    /// Whether what was made for this has all that is wanted now.
    fn serves(&self, wanted: &Key) -> bool {
        Key { boxes: wanted.boxes, ..*self } == *wanted && (self.boxes || !wanted.boxes)
    }
}

/// A function as text, or as blocks with lines in them.
#[derive(Clone)]
pub(super) struct Page {
    pub function: u64,
    pub pseudo: Pseudo,
    pub text: Arc<Text>,
    pub lines: Statements,
    pub flow: Flow,
    /// Which lines are together in a box, and where each leads. Empty where the lines are one text.
    pub blocks: Vec<Block>,
    /// Of a text the same as blocks, or why there can be no picture of them.
    boxes: Option<Result<Arc<Page>, String>>,
    /// The byte that each line begins at.
    starts: Vec<u32>,
    key: Key,
}

impl Page {
    fn new(key: Key, mut pseudo: Pseudo, known: &Known) -> Self {
        let boxes = pseudo.boxes.take().map(|made| {
            let b = made?;
            if b.blocks.len() > MOST {
                return Err(format!("This function has {} blocks, which is too much for a graph", commas(b.blocks.len() as u64)));
            } else if !b.blocks[..].fits() {
                return Err(format!("The {} blocks of this function lead to each other in too many ways for a graph", commas(b.blocks.len() as u64)));
            }
            let all = Pseudo { text: b.text, marks: b.marks, variables: pseudo.variables.clone(), returns: pseudo.returns.clone(), ..Default::default() };
            Ok(Arc::new(Self { blocks: b.blocks, ..Self::written(key, all, known) }))
        });
        Self { boxes, ..Self::written(key, pseudo, known) }
    }

    fn written(key: Key, pseudo: Pseudo, known: &Known) -> Self {
        let end = known.end(key.function);
        let lines = Statements::new(&pseudo, key.function, end, known);
        let flow = Flow::new(&pseudo, key.function, end, known);
        let text = Arc::new(Text::new("Pseudocode", From::Written, pseudo.text.clone()));
        let starts = std::iter::once(0).chain(memchr::memchr_iter(b'\n', pseudo.text.as_bytes()).map(|i| i as u32 + 1)).collect();
        Self { function: key.function, pseudo, text, lines, flow, blocks: vec![], boxes: None, starts, key }
    }

    /// The one that is to be shown of the two forms. Without a picture that is the text.
    pub fn form(self: &Arc<Self>, graph: bool) -> Arc<Page> {
        match &self.boxes {
            Some(Ok(b)) if graph => b.clone(),
            _ => self.clone(),
        }
    }

    /// Why there is no picture of it.
    pub fn no_boxes(&self) -> Option<&str> {
        self.boxes.as_ref()?.as_ref().err().map(String::as_str)
    }

    /// The same text once more, which nobody has to look at anew.
    fn again(self, old: &Page) -> Self {
        let same = |a: &Page, b: &Page| a.function == b.function && a.pseudo == b.pseudo && a.blocks == b.blocks;
        let text = if same(&self, old) { old.text.clone() } else { self.text.clone() };
        let boxes = self.boxes.map(|b| b.map(|b| match &old.boxes {
            Some(Ok(o)) if same(&b, o) => Arc::new(Page { text: o.text.clone(), ..Arc::unwrap_or_clone(b) }),
            _ => b,
        }));
        Self { text, boxes, ..self }
    }

    /// Where a caret in another form of the same function would be here: at the same part of the same
    /// instruction, or else at the statement.
    fn place_of(&self, (line, col): (u32, u32), old: &Page) -> (u32, u32) {
        let same = old.at_caret((line, col)).and_then(|m| self.pseudo.marks.iter().find(|n| m.at.is_some() && (n.at, n.kind, &n.means) == (m.at, m.kind, &m.means) && self.word(n) == old.word(m)));
        if let Some(m) = same {
            let (line, cols) = self.place(m);
            return (line, cols.start);
        }
        let entry = old.lines.entry(line).or_else(|| old.lines.entry(old.lines.next(line)?));
        (entry.and_then(|va| self.line(va)).unwrap_or(1), 0)
    }

    /// The part of the text at a line and column.
    pub fn mark(&self, line: u32, col: u32) -> Option<&Mark> {
        let start = *self.starts.get(line.wrapping_sub(1) as usize)?;
        self.pseudo.mark(start.checked_add(col)? as usize).filter(|m| m.range.start >= start && self.line_of(m) == line)
    }

    /// The one that a caret is in or behind.
    pub fn at_caret(&self, (line, col): (u32, u32)) -> Option<&Mark> {
        let near = |col: Option<u32>| self.mark(line, col?).filter(|m| m.kind != Kind::Sign);
        near(Some(col)).or_else(|| near(col.checked_sub(1))).or_else(|| self.mark(line, col))
    }

    pub fn line_of(&self, m: &Mark) -> u32 {
        self.starts.partition_point(|s| *s <= m.range.start) as u32
    }

    /// Line and columns.
    pub fn place(&self, m: &Mark) -> (u32, Range<u32>) {
        let line = self.line_of(m);
        let start = self.starts[line as usize - 1];
        (line, m.range.start - start..m.range.end - start)
    }

    /// The function as one declares it, and the lines where that stands.
    pub fn head(&self) -> Option<(String, Range<u32>)> {
        let text = &self.pseudo.text;
        let m = self.pseudo.marks.iter().find(|m| m.kind == Kind::Function && m.means == Means::Function(self.function))?;
        let from = text[..m.range.start as usize].rfind("*/\n").map_or(0, |i| i + 3);
        // Among blocks no bracket follows, but an empty line.
        let to = ["\n{", "\n\n"].iter().filter_map(|end| text[from..].find(end)).min().map_or(text.trim_end().len(), |n| n + from);
        Some((text[from..to].split_whitespace().collect::<Vec<_>>().join(" "), from as u32..to as u32))
    }

    pub fn on(&self, line: u32) -> &[Mark] {
        let from = self.starts.get(line.wrapping_sub(1) as usize).copied().unwrap_or(u32::MAX);
        let to = self.starts.get(line as usize).copied().unwrap_or(u32::MAX);
        let all = &self.pseudo.marks;
        &all[all.partition_point(|m| m.range.start < from)..all.partition_point(|m| m.range.start < to)]
    }

    pub fn word(&self, m: &Mark) -> &str {
        &self.pseudo.text[m.range.start as usize..m.range.end as usize]
    }

    /// The line of an instruction. One between two parts belongs with the part before it.
    pub fn line(&self, va: u64) -> Option<u32> {
        self.lines.line(va)
    }

    /// For each line the one in an older text that it was: by the instructions, or by what it says.
    fn was(&self, old: &Page) -> Vec<Option<u32>> {
        let first = |p: &Page| -> HashMap<u32, u64> {
            let mut out = HashMap::new();
            p.pseudo.lines().into_iter().for_each(|(va, l)| l.into_iter().for_each(|l| _ = out.entry(l + 1).or_insert(va)));
            out
        };
        let (new, mut before) = (first(self), HashMap::new());
        first(old).into_iter().for_each(|(line, va)| _ = before.entry(va).and_modify(|l: &mut u32| *l = line.min(*l)).or_insert(line));
        let mut last = 0;
        (1..=self.text.count()).map(|n| {
            let same = |l: &u32| old.text.line(*l) == self.text.line(n);
            let it = new.get(&n).and_then(|va| before.get(va)).copied().or_else(|| (last + 1..(last + 12).min(old.text.count() + 1)).find(same));
            last = it.filter(|l| *l > last).unwrap_or(last);
            it
        }).collect()
    }
}

/// What one pane shows of one document.
#[derive(Default)]
pub(super) struct Shown {
    /// In the form that is shown.
    pub page: Option<Arc<Page>>,
    /// The same as text.
    pub whole: Option<Arc<Page>>,
    pub boxed: Boxed,
    /// The function that is wanted, and the instruction in it to look at.
    function: Option<u64>,
    aim: Option<u64>,
    /// The instruction that the function was looked for from, as of a revision, and whether nothing else
    /// begins between the two.
    from: Option<(u64, u64, bool)>,
    /// What the text was made from or is being made from.
    made: Option<Key>,
    /// The bytes of the function, as of a generation of the document.
    code: Option<(u64, u64, u64)>,
    job: Option<(Key, f64, Job<Result<Page, String>>)>,
    why: Option<String>,
    pub eye: Eye,
    pub cells: Cells,
    pub place: Option<u64>,
    stop: Option<Stop>,
    pub edit: Option<Edit>,
    pub find: Option<Find>,
}

/// A name or type that is being typed over.
pub(super) struct Edit {
    pub what: Over,
    pub text: String,
    /// The field has the keyboard.
    pub open: bool,
}

/// What it is of.
#[derive(Clone)]
pub(super) enum Over {
    /// The variable of this number: its name, or its type with its name.
    Name(u32),
    Type(u32),
    /// The whole of what the function takes and returns.
    Head,
}

impl Shown {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The same function as another pane shows, to begin with.
    pub fn like(other: &Shown) -> Self {
        Self { page: other.page.clone(), whole: other.whole.clone(), function: other.function, made: other.made, ..Default::default() }
    }

    /// Look for the position and the stop once more.
    pub fn return_to(&mut self) {
        (self.place, self.stop) = (None, None);
    }

    /// Whether to say that something takes its time.
    fn late(&self, ctx: &Context) -> bool {
        let Some((_, since, _)) = &self.job else { return false };
        let left = since + PATIENCE - ctx.input(|i| i.time);
        if left > 0.0 {
            ctx.request_repaint_after_secs(left as f32);
        }
        left <= 0.0
    }

    /// Show the other form of the same function, if it is there, with the same instruction in sight.
    fn turn(&mut self, graph: bool) {
        let Some(new) = self.whole.as_ref().map(|w| w.form(graph)) else { return };
        let Some(old) = self.page.as_ref().filter(|p| !Arc::ptr_eq(p, &new)) else { return };
        let caret = new.place_of(self.eye.caret, old);
        self.eye.go(caret, true);
        self.edit = None;
        self.cells.forget();
        self.page = Some(new);
    }

    #[expect(clippy::too_many_arguments)]
    fn follow(&mut self, ctx: &Context, doc: &Doc, pinned: bool, (stop, runs): (Option<Stop>, bool), (columns, graph): (u32, bool), decompiler: &Arc<Decompiler>, pages: &mut Vec<Arc<Page>>) {
        let now = ctx.input(|i| i.time);
        self.turn(graph);
        let place = doc.newest().0;
        let moved = self.place.replace(place) != Some(place);
        // Once the program has ended one reads on where one was, and not where it stopped last.
        let to = if let Some(s) = stop.filter(|s| !pinned && (runs || s.when != crate::dbg::moment::When::Now) && self.stop != Some(*s)) {
            self.stop = Some(s);
            Some(s.va)
        } else {
            doc.va(place).filter(|_| moved)
        };
        // What has become known since, such as the names of a program that has just stopped, may say that
        // it begins elsewhere, or that there is one at all.
        let other = |f: u64| begin(doc, f) != Some(f) || self.from.is_some_and(|(va, _, own)| own && begin(doc, va) != Some(f));
        let stale = self.from.is_some_and(|f| f.1 != doc.revision) && self.function.is_none_or(other);
        let to = to.or(self.from.filter(|_| stale).map(|f| f.0));
        if let Some(va) = to {
            let here = self.page.as_ref().filter(|p| Some(p.function) == self.function && !stale).and_then(|p| p.line(va));
            if let Some(line) = here {
                // Whoever has put the caret on this line stays there.
                let whole = self.page.as_ref().unwrap().lines.whole(line);
                if whole.contains(&self.eye.caret.0) { self.eye.again() } else { self.eye.go((line, 0), false) }
            } else if let Some(f) = begin(doc, va) {
                (self.function, self.aim) = (Some(f), Some(va));
            }
        }
        self.from = to.map(|va| (va, doc.revision, begin(doc, va) == self.function)).or(self.from.map(|f| (f.0, doc.revision, f.2)));
        let Some((function, image)) = self.function.zip(doc.image.clone()) else { return };
        let code = match self.code {
            Some((g, f, code)) if (g, f) == (doc.buffer.generation, function) => code,
            _ => {
                let code = print(doc, &image, function);
                self.code = Some((doc.buffer.generation, function, code));
                code
            }
        };
        let key = Key { doc: doc.id, function, revision: doc.revision, code, columns, boxes: graph };
        if self.made.is_none_or(|m| !m.serves(&key)) {
            self.made = Some(key);
            if let Some(p) = pages.iter().find(|p| p.key.serves(&key)).cloned() {
                self.job = None;
                self.take(Ok(p), graph, now);
            } else {
                self.job = Some((key, now, make(ctx, doc, image, key, decompiler.clone())));
            }
        }
        if let Some((key, since, job)) = self.job.take() {
            match job.poll() {
                Poll::Pending => self.job = Some((key, since, job)),
                Poll::Ready(Ok(p)) => {
                    let p = Arc::new(p);
                    pages.retain(|o| (o.key.doc, o.function) != (p.key.doc, p.function));
                    pages.truncate(KEPT - 1);
                    pages.insert(0, p.clone());
                    if doc.know.guesses.write().unwrap().learn(p.function, Some((&p.pseudo, &p.flow))) {
                        ctx.request_repaint();
                    }
                    self.take(Ok(p), graph, now);
                }
                Poll::Ready(Err(why)) => self.take(Err(why), graph, now),
                Poll::Failed => self.take(Err("Something went wrong here".into()), graph, now),
            }
        }
    }

    fn take(&mut self, new: Result<Arc<Page>, String>, graph: bool, now: f64) {
        let aim = self.aim.take();
        let new = match new {
            Ok(p) => p,
            Err(why) => {
                // Another function was asked for, so its text would be the wrong one.
                self.why = Some(why);
                if self.page.as_ref().map(|p| p.function) != self.function {
                    (self.page, self.whole) = (None, None);
                }
                return;
            }
        };
        self.why = None;
        self.cells.forget();
        // The places of statements may be others in a text that is the same, for which there is nothing to see.
        let whole = match &self.whole {
            Some(old) if old.function == new.function => Arc::new(Arc::unwrap_or_clone(new).again(old)),
            _ => new,
        };
        let new = whole.form(graph);
        self.whole = Some(whole);
        match self.page.take() {
            Some(old) if Arc::ptr_eq(&old.text, &new.text) => self.page = Some(new),
            Some(old) if old.function == new.function && old.blocks.is_empty() == new.blocks.is_empty() => {
                self.eye.remade(&new.was(&old), now);
                self.edit = None;
                self.page = Some(new);
            }
            Some(old) if old.function == new.function => {
                let caret = new.place_of(self.eye.caret, &old);
                self.eye.go(caret, true);
                self.edit = None;
                self.page = Some(new);
            }
            _ => {
                let line = aim.and_then(|va| new.line(va)).or_else(|| new.line(new.function)).unwrap_or(1);
                self.edit = None;
                self.eye.go((line, 0), true);
                self.page = Some(new);
            }
        }
    }
}

/// Where the function around an instruction begins.
pub(in crate::ui) fn begin(doc: &Doc, va: u64) -> Option<u64> {
    let image = doc.image.as_ref()?;
    let section = image.section_of(va).filter(|s| s.exec)?;
    let known = doc.know.starts.get(doc.know.starts.partition_point(|s| *s <= va).wrapping_sub(1)).copied();
    if let Some(at) = known.max(remark::began(image, va)).filter(|at| *at >= section.va) {
        return Some(at);
    }
    // Code that nothing tells of, such as what a program made for itself. It begins behind what fills
    // the room between functions, or with the memory.
    let from = section.va.max(va.saturating_sub(0x4000));
    let mut bytes = vec![0; (va - from) as usize];
    let n = crate::re::evidence::bytes(image, &doc.buffer.snapshot(), from, &mut bytes);
    let filler = |i: usize| matches!(bytes[i], 0xCC | 0x90 | 0) && matches!(bytes[i - 1], 0xCC | 0x90 | 0 | 0xC3);
    let gap = (1..n).rev().find(|&i| filler(i) && (from + i as u64 + 1).is_multiple_of(16));
    Some(gap.map_or(section.va, |i| from + i as u64 + 1))
}

/// Tells the bytes of a function from others.
fn print(doc: &Doc, image: &Image, function: u64) -> u64 {
    use std::hash::Hasher;
    let next = doc.know.starts.get(doc.know.starts.partition_point(|s| *s <= function)).copied().unwrap_or(u64::MAX);
    let mut bytes = vec![0; (next - function).min(0x8000) as usize];
    let n = crate::re::evidence::bytes(image, &doc.buffer.snapshot(), function, &mut bytes);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write_u8(doc.mode().thumb as u8);
    h.write(&bytes[..n]);
    h.finish()
}

fn make(ctx: &Context, doc: &Doc, image: Arc<Image>, key: Key, decompiler: Arc<Decompiler>) -> Job<Result<Page, String>> {
    let (snap, know, notes, seen) = (doc.buffer.snapshot(), doc.know.clone(), doc.know.notes.clone(), doc.seen.clone());
    let thumb = doc.mode().thumb;
    Job::spawn(Doc::wake(ctx), move |token| {
        let nothing = Default::default();
        let known = Known { image: &image, snap: &snap, know: &know, notes: &notes, thumb, went: seen.as_ref().map_or(&nothing, |s| &s.targets) };
        let pseudo = decompiler.decompile(&known, key.function, &Limits { columns: key.columns, boxes: key.boxes, ..Default::default() }, token)?;
        Ok(Page::new(key, pseudo, &known))
    })
}

/// The function that begins at an address as C, for somebody who does not look at the pane.
pub(in crate::ui) fn written(app: &mut App, ctx: &Context, doc: usize, function: u64) -> Option<Job<Result<Pseudo, String>>> {
    let s = &mut app.source.pseudo;
    // Once nobody looks at the pane, its helpers go.
    s.awake = true;
    let (doc, decompiler) = (app.docs.get(doc)?, s.decompiler.clone());
    let (image, snap, know, seen, thumb) = (doc.image.clone()?, doc.buffer.snapshot(), doc.know.clone(), doc.seen.clone(), doc.mode().thumb);
    Some(Job::spawn(Doc::wake(ctx), move |token| {
        let nothing = Default::default();
        let known = Known { image: &image, snap: &snap, know: &know, notes: &know.notes, thumb, went: seen.as_ref().map_or(&nothing, |s| &s.targets) };
        decompiler.decompile(&known, function, &Limits { columns: 110, ..Default::default() }, token)
    }))
}

/// Whether a document has code that this can be made of.
pub fn can(doc: &Doc) -> bool {
    doc.image.as_ref().is_some_and(|i| i.arch != Arch::Other) && doc.va(doc.newest().0).and_then(|va| begin(doc, va)).is_some()
}

/// Once a frame. The helpers go when nobody looks any more.
pub(super) fn poll(app: &mut App) {
    keys::poll(app);
    let docs = &app.docs;
    let s = &mut app.source.pseudo;
    s.shown.retain(|(_, id), _| docs.iter().any(|d| d.id == *id));
    s.pages.retain(|p| docs.iter().any(|d| d.id == p.key.doc));
    if !std::mem::take(&mut s.drawn) && std::mem::take(&mut s.awake) {
        s.decompiler.rest();
        // What is still being made is wanted no longer.
        for s in s.shown.values_mut().filter(|s| s.job.is_some()) {
            (s.job, s.made) = (None, None);
        }
    }
}

fn nothing(s: &Shown) -> Nothing {
    let (title, body) = match (&s.why, s.busy()) {
        (Some(why), false) => ("No pseudocode for this function".into(), why.clone()),
        (_, true) => (String::new(), String::new()),
        _ => ("No code here".into(), "Go to an instruction, and the function around it is shown as C".into()),
    };
    Nothing { title, body, offers: vec![] }
}
