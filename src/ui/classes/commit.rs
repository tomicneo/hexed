//! Where every change of a class is made: on the text as it is now, all of it or nothing.
use super::{
    home,
    model::{Act, Choice, For, Home},
    objects, rows, subject,
};
use crate::{
    core::{
        ask::{Func, Scope, Value},
        jobs::{Job, Poll},
    },
    dbg::{Breakpoint, Place, moment::When},
    re::{
        decompile::Storage,
        know::{Loose, LooseKind, Object, Project},
        source::amend::{self, Amended, Expect, Op, Over, Refusal, Yours},
        sym::derive::live_rtti,
        types::{Kind, Type, Types, parse},
    },
    ui::{
        app::App,
        chrome::Offer,
        doc::{Action, Doc},
        panels::types,
        panes::View,
        session::{self, Asking},
        source::Of,
    },
};
use eframe::egui::Context;
use std::{collections::VecDeque, ops::Range, sync::Arc};

mod value;
use value::No;

/// From so many bytes of text on, for a class of so many parts and for so many operations at once, a change is
/// worked out in the background. Everything smaller is there in the frame it was asked for.
pub const INLINE: usize = 256 << 10;
const PARTS: usize = 2000;
const OPS: usize = 500;
/// How often it is begun anew because the text has changed meanwhile.
const TRIES: u8 = 3;

/// The most objects that can be open.
const TABS: usize = 64;
/// How many steps can be undone, and how many bytes they may take.
const STEPS: usize = 200;
const ROOM: usize = 16 << 20;
/// Seconds without a letter until typing goes on as another step.
const LETTERS: f64 = 1.0;
const ELSE: &str = "It was changed elsewhere since";

/// One thing the user said, before and after. Nothing else is remembered or compared.
#[derive(Clone, PartialEq, Debug)]
pub enum Touched {
    Source(String, String),
    /// By file offset, or by address where `Home::Own` keeps it.
    Type(u64, Option<(String, String)>, Option<(String, String)>),
    Object(Option<Object>, Option<Object>),
    Hold((u64, u8), Vec<(Range<u32>, String)>, Vec<(Range<u32>, String)>),
    Slot((u64, i32), (String, String), (String, String)),
    Var(u64, Vec<(Storage, String, String)>, Vec<(Storage, String, String)>),
    Proto(u64, String, String),
    Loose(Loose, Loose),
    Kept(String, String),
    /// In the list that counts, which is that of the program while one runs.
    Point(Breakpoint, Breakpoint),
    /// Kept with a file that is not open. Once it is, it is one of the list that counts.
    Saved(Breakpoint, Breakpoint),
}

impl Touched {
    /// Whether names and types have to be put together again for it.
    pub(in crate::ui) fn described(&self) -> bool {
        !matches!(self, Touched::Object(..) | Touched::Kept(..) | Touched::Point(..) | Touched::Saved(..))
    }
}

/// One thing to undo.
#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    Said(Vec<(Home, Touched)>),
    Bytes { pid: u32, va: u64, was: Vec<u8>, is: Vec<u8> },
    File { doc: u64, generation: u64 },
}

impl Step {
    /// About how much it takes to remember.
    fn room(&self) -> usize {
        match self {
            Step::Said(all) => all.iter().map(|(_, t)| if let Touched::Source(a, b) = t { a.len() + b.len() } else { 256 }).sum(),
            Step::Bytes { was, is, .. } => was.len() + is.len(),
            Step::File { .. } => 0,
        }
    }
}

/// What was done with the classes in this session, oldest first.
#[derive(Default)]
pub struct History {
    pub done: VecDeque<Step>,
    pub undone: Vec<Step>,
    /// The last step is typing in the text of this one, at that time.
    typed: Option<(Home, f64)>,
    /// What was asked for while a change is worked out, in that order. The first one is that change.
    waiting: VecDeque<Waiting>,
    /// How many changes were asked for so far, and what came of the last ones by their number.
    count: u64,
    over: VecDeque<(u64, Result<(), String>)>,
    job: Option<Job<(String, Result<Made, Refusal>)>>,
    /// Values that nobody has seen to be there yet.
    written: Vec<value::Written>,
    files: value::Files,
    /// The question in the foot, which says itself only what to do.
    asked: Option<Asked>,
    /// Process, stop and objects that `Live::place` knows of. Without the debugger the view counts for a stop.
    placed: Option<(u32, u64, Vec<Object>)>,
}

/// What `Pane::choice` offers, and where. Another file may have a class of the same name with the same bytes.
struct Asked {
    doc: u64,
    home: Home,
    ways: Vec<Act>,
}

struct Waiting {
    n: u64,
    doc: u64,
    /// Shared with the job, since one of thousands of rows is large.
    act: Arc<Act>,
    tries: u8,
}

impl History {
    /// Whether a change is still being worked out.
    pub fn busy(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Whether a change is there by now, or why it never will be. `None` as long as it waits or is worked out.
    pub fn came_of(&self, n: u64) -> Option<&Result<(), String>> {
        self.over.iter().find(|o| o.0 == n).map(|o| &o.1)
    }

    fn ended(&mut self, n: u64, how: Result<(), String>) {
        /// Whoever wants to know looks in each frame.
        const LAST: usize = 64;
        self.over.push_back((n, how));
        if self.over.len() > LAST {
            self.over.pop_front();
        }
    }

    /// The same for people, such as "Changing Player".
    pub fn changing(&self) -> Option<String> {
        let first = self.waiting.front()?;
        Some(about(&first.act).map_or("Changing your types".into(), |n| format!("Changing {n}")))
    }

    /// Give up the last thing that waits, or is worked out. Nothing of it is there yet, so that is all it takes
    /// to undo it. What only opens something was never undone.
    fn give_up(&mut self) -> bool {
        let last = self.waiting.iter().rposition(|w| !matches!(*w.act, Act::Open { .. } | Act::Object { .. } | Act::Show(_)));
        let Some(last) = last.filter(|i| *self.waiting[*i].act != Act::Undo) else { return false };
        if let Some(w) = self.waiting.remove(last) {
            self.ended(w.n, Err("The user stopped it. Nothing was changed".into()));
        }
        if last == 0 {
            // Which stops the work as well.
            self.job = None;
        }
        true
    }

    pub fn record(&mut self, step: Step) {
        self.undone.clear();
        self.typed = None;
        self.done.push_back(step);
        let mut room: usize = self.done.iter().map(Step::room).sum();
        while self.done.len() > STEPS || room > ROOM && self.done.len() > 1 {
            room -= self.done.pop_front().map_or(0, |s| s.room());
        }
    }

    /// Typing is one step until it pauses.
    fn letters(&mut self, home: Home, was: String, is: String, now: f64) {
        let goes_on = self.typed.as_ref().is_some_and(|(h, at)| *h == home && now - at < LETTERS);
        if goes_on
            && let Some(Step::Said(all)) = self.done.back_mut()
            && let [(_, Touched::Source(_, last))] = &mut all[..]
            && *last == was
        {
            *last = is;
            self.undone.clear();
        } else {
            self.record(Step::Said(vec![(home.clone(), Touched::Source(was, is))]));
        }
        self.typed = Some((home, now));
    }
}

/// What a change comes to.
pub struct Planned {
    pub touched: Vec<(Home, Touched)>,
    pub said: String,
}

/// A change of the text that is worked out.
#[derive(Clone)]
struct Made {
    yours: Yours,
    /// The class that is new.
    name: String,
    said: String,
}

/// The class an act is about.
fn about(act: &Act) -> Option<&str> {
    match act {
        Act::Change { class, .. } | Act::RemoveClass(class) | Act::Duplicate(class) | Act::RenameClass { old: class, .. } => Some(class),
        Act::Create { name, .. } => Some(name).filter(|n| !n.is_empty()).map(|n| &**n),
        _ => None,
    }
}

/// Do something on the subject, or on the document that the act names. Actions of a message arrive with
/// the active document, so nobody else can say which one is meant.
pub fn act(app: &mut App, ctx: &Context, act: Act) {
    begin(app, ctx, act);
}

/// The same for somebody who has to know what came of it, which `History::came_of` tells by this number.
pub fn begin(app: &mut App, ctx: &Context, act: Act) -> u64 {
    app.classes.history.count += 1;
    let n = app.classes.history.count;
    if let Some(how) = take(app, ctx, act, n) {
        app.classes.history.ended(n, how);
    }
    n
}

/// Say why something is not done.
fn no(app: &mut App, ctx: &Context, why: impl Into<String>) -> Result<(), String> {
    let why = why.into();
    app.say(ctx, why.clone(), true);
    Err(why)
}

/// What came of it, unless it has to wait.
fn take(app: &mut App, ctx: &Context, act: Act, n: u64) -> Option<Result<(), String>> {
    app.classes.pane.choice = None;
    let asked = app.classes.history.asked.take();
    let doc = match &act {
        Act::Append { doc: Some(id), .. } => Some(*id),
        Act::Write(p) => Some(p.doc),
        _ => subject(app),
    };
    let Some(doc) = doc else { return Some(no(app, ctx, "Open a file or start a program first")) };
    if asked.is_some_and(|a| a.ways.contains(&act) && (a.doc != doc || home(app, doc) != Some(a.home))) {
        return Some(no(app, ctx, "That was about another file. Nothing was changed"));
    }
    if let Act::Show(class) = &act {
        show(app, ctx, doc, class);
        return Some(Ok(()));
    }
    if act == Act::Undo && app.classes.history.give_up() {
        app.say(ctx, "Stopped. Nothing was changed", false);
        go_on(app, ctx);
        return Some(Ok(()));
    }
    // One after the other, as they were asked for.
    if app.classes.history.busy() || heavy(app, doc, &act) {
        app.classes.history.waiting.push_back(Waiting { n, doc, act: act.into(), tries: 0 });
        go_on(app, ctx);
        return None;
    }
    Some(at_once(app, ctx, doc, &act))
}

/// Bring the document that the classes are about to the front. What is shown elsewhere is always of the active
/// one, and that may be the file of a library, which knows nothing of them.
pub(super) fn front(app: &mut App, doc: u64) {
    if let Some(i) = app.docs.iter().position(|d| d.id == doc) {
        app.active = i;
        app.keep();
    }
}

/// Show what the user wrote about a class, or all of it.
fn show(app: &mut App, ctx: &Context, doc: u64, class: &str) {
    front(app, doc);
    if !class.is_empty() {
        return app.act(ctx, Action::Definition(Of::Type(class.into())));
    }
    // A type that is being made would be in the way, and is one click away there.
    if let Some(d) = app.doc_mut() {
        d.narrow.page = false;
    }
    types::open(ctx, types::View::Yours);
    app.act(ctx, Action::Reveal(View::Types));
}

fn at_once(app: &mut App, ctx: &Context, doc: u64, act: &Act) -> Result<(), String> {
    match act {
        Act::Undo | Act::Redo => {
            turn(app, ctx, *act == Act::Redo);
            Ok(())
        }
        Act::Write(p) => value::write(app, ctx, p).or_else(|why| no(app, ctx, why)),
        Act::Open { .. } | Act::Object { .. } => match planned(app, doc, act) {
            Ok(p) => carry(app, ctx, doc, act, p, None),
            Err(why) => no(app, ctx, why),
        },
        _ => {
            let made = read(app, doc).ok_or_else(gone).and_then(|y| edited(&y, act, &called(app, doc, act), &|| true));
            finish(app, ctx, doc, act, made)
        }
    }
}

fn gone() -> Refusal {
    Refusal::Said("The file was closed".into())
}

/// Whether an act is too much for one frame.
fn heavy(app: &App, doc: u64, act: &Act) -> bool {
    if matches!(act, Act::Open { .. } | Act::Object { .. } | Act::Write(_) | Act::Show(_) | Act::Undo | Act::Redo) {
        return false;
    }
    let Some(d) = app.docs.iter().find(|d| d.id == doc) else { return false };
    let many = match act {
        Act::Change { ops, .. } | Act::Create { then: ops, .. } => ops.iter().map(|o| if let Op::Fields(all) = o { all.len() } else { 1 }).sum::<usize>() > OPS,
        Act::Append { text, .. } => text.len() > INLINE,
        _ => false,
    };
    let long = || home(app, doc).and_then(|h| app.project_at(&h).map(|p| p.source.len() >= INLINE)).unwrap_or(false);
    let parts = |n: &str| match d.know.types.get(n).map(|d| &d.kind) {
        Some(Kind::Struct(fields) | Kind::Union(fields)) => {
            let mut end = 0;
            let gaps = fields.iter().filter(|f| std::mem::replace(&mut end, f.offset as u64 + d.know.types.size_of(&f.ty)) < f.offset as u64).count();
            fields.len() + gaps
        }
        _ => 0,
    };
    many || long() || about(act).is_some_and(|n| parts(n) > PARTS)
}

/// Work through what waits.
fn go_on(app: &mut App, ctx: &Context) {
    while let Some(first) = app.classes.history.waiting.front() {
        let (n, doc, tries, act) = (first.n, first.doc, first.tries, first.act.clone());
        let source = |app: &App| home(app, doc).and_then(|h| app.project_at(&h).map(|p| p.source.clone()));
        let made = match app.classes.history.job.take() {
            None if heavy(app, doc, &act) => {
                let d = app.docs.iter().find(|d| d.id == doc);
                let (Some(source), Some(d)) = (source(app), d) else {
                    app.classes.history.waiting.pop_front();
                    let how = no(app, ctx, gone().to_string());
                    app.classes.history.ended(n, how);
                    continue;
                };
                let (others, ptr, name) = (amend::others(&d.know.types), d.know.types.ptr(), called(app, doc, &act));
                app.classes.history.job = Some(Job::spawn(Doc::wake(ctx), move |t| {
                    let made = edited(&Yours::read(&source, &others, ptr), &act, &name, &|| !t.cancelled());
                    (source, made)
                }));
                return;
            }
            None => None,
            Some(job) => match job.poll() {
                Poll::Pending => {
                    app.classes.history.job = Some(job);
                    return;
                }
                Poll::Ready((from, made)) if source(app).as_ref() == Some(&from) => Some(made),
                Poll::Ready(_) if tries < TRIES && source(app).is_some() => {
                    app.classes.history.waiting[0].tries += 1;
                    continue;
                }
                Poll::Ready(_) => Some(Err(if source(app).is_some() { Refusal::Stale } else { gone() })),
                Poll::Failed => Some(Err(Refusal::Said("That could not be worked out. Nothing was changed".into()))),
            },
        };
        app.classes.history.waiting.pop_front();
        let how = match made {
            Some(made) => finish(app, ctx, doc, &act, made),
            None => at_once(app, ctx, doc, &act),
        };
        app.classes.history.ended(n, how);
    }
}

fn finish(app: &mut App, ctx: &Context, doc: u64, act: &Act, made: Result<Made, Refusal>) -> Result<(), String> {
    let made = made.and_then(|m| Ok((whole(app, doc, act, &m)?, m)));
    match made {
        Ok((p, m)) => carry(app, ctx, doc, act, p, Some(m.yours)),
        Err(no) => {
            refused(app, ctx, doc, act, &no);
            Err(no.to_string())
        }
    }
}

fn carry(app: &mut App, ctx: &Context, doc: u64, act: &Act, p: Planned, yours: Option<Yours>) -> Result<(), String> {
    let (before, was) = (shown(app, doc), nth(app, doc));
    let named = names(app);
    if !app.edit_classes(ctx, &p.touched, false) {
        return no(app, ctx, Refusal::Stale.to_string());
    }
    let Some(home) = home(app, doc) else { return Ok(()) };
    if let Some(y) = yours {
        app.classes.pane.yours = Some((home.clone(), Arc::new(y)));
    }
    follow(app, named);
    // Opening and closing tabs changes nothing of the classes.
    let step = match act {
        Act::Open { .. } => false,
        Act::Object { was, now, .. } => now.as_ref().is_some_and(|now| Object { pid: was.pid, ..now.clone() } != *was),
        _ => !p.touched.is_empty(),
    };
    if step {
        app.classes.history.record(Step::Said(p.touched));
    }
    let pane = &mut app.classes.pane;
    match act {
        Act::Object { n, now: None, .. } => {
            let tab = pane.tab.entry(home).or_default();
            if *tab > *n {
                *tab -= 1;
            }
        }
        Act::Open { at, ty } => {
            if let Some((home, n)) = tab(app, doc, at, ty) {
                let pane = &mut app.classes.pane;
                pane.tab.insert(home, n);
                pane.rows.wants = Some(rows::Wants::Object);
                if let Some(before) = before.filter(|_| was != Some(n)) {
                    pane.back.push(before);
                    pane.forward.clear();
                }
            }
        }
        _ => {}
    }
    if !p.said.is_empty() {
        app.say(ctx, p.said, false);
    }
    Ok(())
}

/// The tab that is in front, if any is open.
pub(super) fn nth(app: &App, doc: u64) -> Option<usize> {
    let home = home(app, doc)?;
    let n = app.classes.pane.tab.get(&home).copied().unwrap_or(0);
    Some(n.min(app.project_at(&home)?.objects.len().checked_sub(1)?))
}

/// The object whose tab is in front.
pub(super) fn shown(app: &App, doc: u64) -> Option<Object> {
    let n = nth(app, doc)?;
    app.project_at(&home(app, doc)?)?.objects.get(n).cloned()
}

/// The tab that comes up for an object, if there is one. A structure may begin with another one, so one of another
/// type at the same place is another object, unless nobody has said yet what it is, or it is of another run and
/// shows nothing now.
fn open_at(all: &[Object], o: &Object) -> Option<usize> {
    let at = |ok: &dyn Fn(&Object) -> bool| all.iter().position(|x| x.at == o.at && ok(x));
    at(&|x| x.ty == o.ty).or_else(|| at(&|x| o.ty.is_empty() || x.ty.is_empty() || x.pid != o.pid))
}

/// The text of before a change, if the user is at a row whose key has a name in it.
fn names(app: &App) -> Option<Arc<Yours>> {
    rows::named(&app.classes.pane).then(|| read(app, subject(app)?)).flatten()
}

/// Stay at the same rows after a change, whatever they are called by now.
fn follow(app: &mut App, was: Option<Arc<Yours>>) {
    let Some((was, doc)) = was.zip(subject(app)) else { return };
    let Some(is) = read(app, doc).filter(|is| is.source() != was.source()) else { return };
    let object = shown(app, doc);
    rows::follow(&mut app.classes.pane, &was, &is, object.as_ref());
}

/// Say why not, with what can be done about it.
fn refused(app: &mut App, ctx: &Context, doc: u64, act: &Act, no: &Refusal) {
    let text = no.to_string();
    // It may have taken a while, and the foot is that of another file by now.
    let home = home(app, doc).filter(|_| subject(app) == Some(doc));
    if let (Refusal::Covers { .. }, Act::Change { class, ops, expect, say }, Some(home)) = (no, act, home)
        && ops.iter().any(|o| matches!(o, Op::Type { over: Over::Refuse, .. }))
    {
        let with = |to: Over| {
            let ops = ops.iter().map(|o| if let Op::Type { at, ty, over: Over::Refuse } = o { Op::Type { at: at.clone(), ty: ty.clone(), over: to } } else { o.clone() }).collect();
            Act::Change { class: class.clone(), ops, expect: expect.clone(), say }
        };
        let ways = vec![("Cover it", with(Over::Cover)), ("Move the rest", with(Over::Shift))];
        app.classes.history.asked = Some(Asked { doc, home, ways: ways.iter().map(|w| w.1.clone()).collect() });
        app.classes.pane.choice = Some(Choice { text, ways });
        return ctx.request_repaint();
    }
    if !by_hand(no) {
        return app.say(ctx, text, true);
    }
    app.offer(ctx, text, Some(Offer { label: "Show the text", actions: vec![Action::Class(Act::Show(about(act).unwrap_or_default().into()))] }));
}

/// Whether the way on is to change the text by hand.
fn by_hand(no: &Refusal) -> bool {
    let text = no.to_string();
    matches!(no, Refusal::Locked(_)) || ["in the text", "in its text", "would move other fields"].iter().any(|t| text.contains(t))
}

/// Whether there is anything wrong with a change that only another word would put right. Of all else `act`
/// says it, with what can be done about it. Nor is anything said of a change that takes longer than a frame.
pub(super) fn trial(app: &App, act: &Act) -> Result<(), String> {
    let Some(doc) = subject(app).filter(|d| !app.classes.history.busy() && !heavy(app, *d, act)) else { return Ok(()) };
    let made = read(app, doc).ok_or_else(gone).and_then(|y| edited(&y, act, &called(app, doc, act), &|| true));
    match made.and_then(|m| whole(app, doc, act, &m)) {
        Err(no) if !by_hand(&no) && !matches!(no, Refusal::Covers { .. } | Refusal::Stale) => Err(no.to_string()),
        _ => Ok(()),
    }
}

/// The tab of the object with this expression and of this type.
fn tab(app: &App, doc: u64, at: &str, ty: &str) -> Option<(Home, usize)> {
    let (home, o) = (home(app, doc)?, objects::lasting(app, app.docs.iter().find(|d| d.id == doc)?, at).ok()?);
    let n = open_at(&app.project_at(&home)?.objects, &Object { ty: ty.into(), ..o })?;
    Some((home, n))
}

/// What the user wrote for a document, read already if that was needed before.
pub(super) fn read(app: &App, doc: u64) -> Option<Arc<Yours>> {
    let d = app.docs.iter().find(|d| d.id == doc)?;
    let home = home(app, doc)?;
    let p = app.project_at(&home)?;
    let known = app.classes.pane.yours.as_ref().filter(|(key, y)| *key == home && y.is_of(&p.source, &d.know.types));
    Some(known.map_or_else(|| Arc::new(Yours::read(&p.source, &amend::others(&d.know.types), d.know.types.ptr())), |k| k.1.clone()))
}

/// What changes when an object is opened. With `instead` one of another type at the same place, the one in front if
/// there are two, becomes one of this type, and gets no other beside it.
pub(super) fn opened(app: &App, doc: u64, at: &str, ty: &str, instead: bool) -> Result<Vec<(Home, Touched)>, String> {
    let d = app.docs.iter().find(|d| d.id == doc).ok_or_else(|| gone().to_string())?;
    let home = home(app, doc).ok_or_else(|| gone().to_string())?;
    let p = app.project_at(&home).ok_or_else(|| gone().to_string())?;
    let o = Object { ty: ty.into(), ..objects::lasting(app, d, at)? };
    let here = |n: &usize| instead && p.objects.get(*n).is_some_and(|x| x.at == o.at);
    let there = open_at(&p.objects, &o).or_else(|| nth(app, doc).filter(here)).or_else(|| (0..p.objects.len()).find(here));
    Ok(match there.and_then(|n| p.objects.get(n)) {
        Some(x) => {
            // Its tab comes up. What is known of it already is not forgotten, but it is one of this run
            // now. Without a program nobody can say which run that is.
            let now = Object { ty: if ty.is_empty() { x.ty.clone() } else { o.ty }, pid: if d.live.is_some() { o.pid } else { x.pid }, ..x.clone() };
            if now == *x { vec![] } else { vec![(home, Touched::Object(Some(x.clone()), Some(now)))] }
        }
        None if p.objects.len() >= TABS => return Err(format!("{TABS} objects are open. Close one first")),
        None => vec![(home, Touched::Object(None, Some(o)))],
    })
}

/// What an act would change, without doing it: for the assistant and for previews. No side effects.
pub fn planned(app: &App, doc: u64, act: &Act) -> Result<Planned, String> {
    let d = app.docs.iter().find(|d| d.id == doc).ok_or_else(|| gone().to_string())?;
    let home = home(app, doc).ok_or_else(|| gone().to_string())?;
    let p = app.project_at(&home).ok_or_else(|| gone().to_string())?;
    match act {
        Act::Open { at, ty } => Ok(Planned { touched: opened(app, doc, at, ty, false)?, said: String::new() }),
        Act::Object { n, was, now } => {
            if p.objects.get(*n) != Some(was) {
                return Err(Refusal::Stale.to_string());
            }
            let mut touched = vec![(home, Touched::Object(Some(was.clone()), now.clone()))];
            if let Some(now) = now.as_ref().filter(|now| now.ty != was.ty && now.at == was.at) {
                touched.extend(mark(app, d, now, &was.ty, &d.know.types));
            }
            Ok(Planned { touched, said: String::new() })
        }
        Act::Write(p) => value::possible(app, p).map(|_| Planned { touched: vec![], said: String::new() }),
        Act::Show(_) => Ok(Planned { touched: vec![], said: String::new() }),
        Act::Undo | Act::Redo => {
            let h = &app.classes.history;
            match if *act == Act::Undo { h.done.back() } else { h.undone.last() } {
                Some(Step::Said(all)) => Ok(Planned { touched: left(app, all, *act == Act::Redo), said: String::new() }),
                Some(_) => Ok(Planned { touched: vec![], said: String::new() }),
                None => Err(nothing(*act == Act::Redo).into()),
            }
        }
        _ => {
            let y = read(app, doc).ok_or_else(|| gone().to_string())?;
            edited(&y, act, &called(app, doc, act), &|| true).and_then(|m| whole(app, doc, act, &m)).map_err(|e| e.to_string())
        }
    }
}

// ---- In the text

/// Make a change in the text of the user. It asks nobody else, so it can be done anywhere. `called` is how a
/// class without a name is best called. When `go_on` says no, nobody wants it any more.
fn edited(y: &Yours, act: &Act, called: &str, go_on: &dyn Fn() -> bool) -> Result<Made, Refusal> {
    let plain = |a: Amended, said: String| Made { yours: a.new, name: String::new(), said };
    match act {
        Act::Append { text, .. } => amend::append(y, text).map(|a| plain(a, String::new())),
        Act::Change { class, ops, expect, say } => {
            let before = y.class(class)?.size;
            let a = amend::amend_while(y, class, ops, expect, go_on)?;
            let said = if a.size == before { say.to_string() } else { grown(class, before, &a) };
            Ok(plain(a, said))
        }
        Act::Create { name, size, to, then } => {
            let name = if name.trim().is_empty() { amend::free_name(y, if called.is_empty() { "Class_1" } else { called }) } else { name.trim().to_string() };
            let mut a = amend::create(y, &name, *size)?;
            if !then.is_empty() {
                a = amend::amend_while(&a.new, &name, then, &Expect::default(), go_on)?;
            }
            if let For::Pointer { class, at } = to {
                a = amend::amend(&a.new, class, &[Op::Type { at: at.clone(), ty: format!("{name} *"), over: Over::Refuse }], &Expect::default())?;
            }
            let said = if *to == For::Nobody { format!("{name} is one of your types now") } else { String::new() };
            Ok(Made { name, ..plain(a, said) })
        }
        Act::RenameClass { old, new } => amend::rename(y, old, new.trim()).map(|a| plain(a, String::new())),
        Act::RemoveClass(class) => amend::remove(y, class).map(|a| {
            let said = match &a.also[..] {
                [] => format!("{class} is removed"),
                [one] => format!("{class} is removed. {one} still points to it"),
                more => format!("{class} is removed. {} classes still point to it", more.len()),
            };
            plain(a, said)
        }),
        Act::Duplicate(class) => {
            let (a, name) = copied(y, class)?;
            let said = format!("{name} is a copy of {class}");
            Ok(Made { name, ..plain(a, said) })
        }
        _ => Err(Refusal::Said("That is no change of the text".into())),
    }
}

/// How large a class is now, and who else is of another size for it.
fn grown(class: &str, before: u32, a: &Amended) -> String {
    let what = if a.size > before { "grew" } else { "shrank" };
    let also = match &a.also[..] {
        [] => String::new(),
        [one] => format!(". {one} holds it and {what} too"),
        [one, two] => format!(". {one} and {two} hold it and {what} too"),
        more => format!(". {} classes hold it and {what} too", more.len()),
    };
    format!("{class} is 0x{:X} bytes now{also}", a.size)
}

/// Another class with the same fields. Its text is that of the first one, comments and all, and nothing is
/// taken for granted: only if it is read as the same it is one.
fn copied(y: &Yours, class: &str) -> Result<(Amended, String), Refusal> {
    let c = y.class(class)?;
    let cannot = || Refusal::Said(format!("Copy {class} in the text. It is written in a way of its own"));
    let text = &y.source()[c.range.clone()];
    let (open, shut) = text.find('{').zip(text.rfind('}')).filter(|(a, b)| a < b).ok_or_else(cannot)?;
    let (head, body) = (&text[..open], &text[open..=shut]);
    // What it is derived from stands behind a colon that is not one of two.
    let bases = head.replace("::", "  ").rfind(':').map_or("", |i| head[i..].trim_end());
    let name = amend::free_name(y, class);
    let kind = if c.union { "union" } else { "struct" };
    let written = |align: String| if bases.is_empty() { format!("typedef {kind} {align}{name} {body} {name};") } else { format!("{kind} {align}{name} {bases} {body};") };
    let packed = |n: u32| format!("#pragma pack(push, {n})\n{}\n#pragma pack(pop)", written(String::new()));
    let alike = |a: &Amended| {
        let layout = |y: &Yours, n: &str| y.class(n).map(|c| (c.size, c.align, c.pieces.iter().map(|p| (p.what, p.offset, p.size, p.bits, p.name.clone())).collect::<Vec<_>>()));
        layout(&a.new, &name).is_ok_and(|b| Ok(b) == layout(y, class))
    };
    let ways = [written(String::new()), packed(1), packed(2), packed(4), packed(8), written(format!("__declspec(align({})) ", c.align))];
    ways.iter().filter_map(|t| amend::append(y, t).ok()).find(alike).map(|a| (a, name.clone())).ok_or_else(cannot)
}

// ---- What goes with it

/// Everything that a change of the text leads to.
fn whole(app: &App, doc: u64, act: &Act, m: &Made) -> Result<Planned, Refusal> {
    let d = app.docs.iter().find(|d| d.id == doc).ok_or_else(gone)?;
    let home = home(app, doc).ok_or_else(gone)?;
    let p = app.project_at(&home).ok_or_else(gone)?;
    let mut touched = vec![];
    if *p.source != **m.yours.source() {
        touched.push((home.clone(), Touched::Source(p.source.clone(), m.yours.source().to_string())));
    }
    match act {
        Act::Create { to: For::Object(at), .. } => {
            let o = objects::lasting(app, d, at).map_err(Refusal::Said)?;
            // Two of them may begin at the same place, and the one in front is meant.
            let here = |x: &&Object| x.at == o.at || x.at == *at;
            let was = nth(app, doc).and_then(|n| p.objects.get(n)).filter(here).or_else(|| p.objects.iter().find(here));
            if was.is_none() && p.objects.len() >= TABS {
                return Err(Refusal::Said(format!("{TABS} objects are open. Close one first")));
            }
            let now = Object { ty: m.name.clone(), ..was.cloned().unwrap_or(o) };
            touched.extend(mark(app, d, &now, was.map_or("", |w| &w.ty), m.yours.types()));
            touched.push((home, Touched::Object(was.cloned(), Some(now))));
        }
        Act::RenameClass { old, new } if old != new.trim() => {
            for (at, p) in everywhere(app, d, &home, old) {
                touched.extend(renamed(&p, old, new.trim()).into_iter().map(|t| (at.clone(), t)));
                // Those of a file that is open are in the list that counts, and are kept from there.
                if matches!(&at, Home::File(path) if !app.has_open(path)) {
                    touched.extend(p.breakpoints.iter().filter_map(|b| {
                        let now = in_point(b, old, new.trim());
                        (now != *b).then(|| (at.clone(), Touched::Saved(b.clone(), now)))
                    }));
                }
            }
            touched.extend(points(app, d).into_iter().filter_map(|b| {
                let now = in_point(&b, old, new.trim());
                (now != b).then(|| (home.clone(), Touched::Point(b, now)))
            }));
        }
        Act::RemoveClass(class) => {
            // Any other name will do to see who speaks of it.
            let speaks = |ty: &str| amend::renamed(ty, class, "hexed_gone") != ty;
            for o in p.objects.iter().filter(|o| speaks(&o.ty)) {
                touched.push((home.clone(), Touched::Object(Some(o.clone()), Some(Object { ty: String::new(), ..o.clone() }))));
            }
            for (at, p) in everywhere(app, d, &home, class) {
                touched.extend(p.types.iter().filter(|t| t.1.0 == *class).map(|(o, t)| (at.clone(), Touched::Type(*o, Some(t.clone()), None))));
            }
        }
        _ => {}
    }
    Ok(Planned { touched, said: m.said.clone() })
}

/// The projects whose types are those of this home: its own, that of memory without a file, and those of the
/// other modules, unless they say for themselves what that name is.
fn everywhere(app: &App, d: &Doc, home: &Home, class: &str) -> Vec<(Home, Project)> {
    let mut out: Vec<_> = app.project_at(home).map(|p| (home.clone(), p.into_owned())).into_iter().collect();
    let (Some(_), Home::File(main), Some(view)) = (&d.live, home, app.debug.view()) else { return out };
    let own = Home::Own(d.id);
    out.extend(app.project_at(&own).map(|p| (own, p.into_owned())));
    for m in view.modules.iter().filter(|m| m.path != *main && !m.path.as_os_str().is_empty()) {
        let Some(p) = app.project_of(&m.path).filter(|p| !p.is_empty()) else { continue };
        let types = &d.know.types;
        // As an enum or by a `typedef` it is another type as well. One that is only mentioned is ours.
        let declares = p.source.contains(class) && Yours::read(&p.source, &amend::others(types), types.ptr()).types().libs[0].get(class).is_some_and(|d| !matches!(&d.kind, Kind::Alias(Type::Named(n)) if *n == d.name));
        if !declares {
            out.push((Home::File(m.path.clone()), p.clone()));
        }
    }
    out
}

/// What a project says about a class, under its other name. Without the source, which is amended.
fn renamed(p: &Project, old: &str, new: &str) -> Vec<Touched> {
    let ty = |t: &str| amend::renamed(t, old, new);
    let mut out = vec![];
    out.extend(p.types.iter().map(|(at, t)| Touched::Type(*at, Some(t.clone()), Some((ty(&t.0), t.1.clone())))));
    out.extend(p.holds.iter().map(|(at, all)| Touched::Hold(*at, all.clone(), all.iter().map(|(r, t)| (r.clone(), ty(t))).collect())));
    out.extend(p.slots.iter().map(|(at, t)| Touched::Slot(*at, t.clone(), (t.0.clone(), ty(&t.1)))));
    out.extend(p.vars.iter().map(|(at, all)| Touched::Var(*at, all.clone(), all.iter().map(|(s, n, t)| (s.clone(), n.clone(), ty(t))).collect())));
    out.extend(p.protos.iter().map(|(at, t)| Touched::Proto(*at, t.clone(), in_proto(t, old, new))));
    out.extend(p.objects.iter().map(|o| Touched::Object(Some(o.clone()), Some(Object { ty: ty(&o.ty), at: amend::renamed_ask(&o.at, old, new), ..o.clone() }))));
    // One line for the type and one for the name.
    let loose = |l: &Loose| Loose { text: l.text.split_once('\n').map_or_else(|| ty(&l.text), |(t, n)| format!("{}\n{n}", ty(t))), ..l.clone() };
    out.extend(p.loose.iter().filter(|l| l.kind == LooseKind::Type).map(|l| Touched::Loose(l.clone(), loose(l))));
    out.extend(p.kept.iter().map(|k| Touched::Kept(k.clone(), amend::renamed_ask(k, old, new))));
    out.retain(|t| match t {
        Touched::Type(_, a, b) => a != b,
        Touched::Hold(_, a, b) => a != b,
        Touched::Slot(_, a, b) => a != b,
        Touched::Var(_, a, b) => a != b,
        Touched::Proto(_, a, b) => a != b,
        Touched::Object(a, b) => a != b,
        Touched::Loose(a, b) => a != b,
        Touched::Kept(a, b) => a != b,
        _ => false,
    });
    out
}

/// In `int hurt(Player *who, int by)` only types are meant, and neither the function nor what it takes is
/// called after one.
fn in_proto(proto: &str, old: &str, new: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
    // Without its last word, unless that is all there is.
    let but_name = |t: &str| {
        let end = t.trim_end().len();
        let from = t[..end].rfind(|c| !word(c)).map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8));
        if t[..from].trim().is_empty() || from == end { amend::renamed(t, old, new) } else { format!("{}{}", amend::renamed(&t[..from], old, new), &t[from..]) }
    };
    let Some((head, rest)) = proto.split_once('(') else { return but_name(proto) };
    let mut out = but_name(head) + "(";
    let (mut from, mut depth) = (0, 0i32);
    for (i, c) in rest.char_indices() {
        if depth == 0 && matches!(c, ',' | ')') {
            out += &but_name(&rest[from..i]);
            out.push(c);
            from = i + 1;
        }
        depth += matches!(c, '(' | '[' | '<') as i32 - matches!(c, ')' | ']' | '>') as i32;
        if depth < 0 {
            break;
        }
    }
    out + &rest[from..]
}

/// The user's breakpoints that speak of the classes of this document, in the list that counts. Those of a program
/// are read with its types, and a file that is no part of it has others. Without one all files share a list.
fn points(app: &App, d: &Doc) -> Vec<Breakpoint> {
    let view = app.debug.view().filter(|v| v.alive());
    if let Some(v) = view.as_ref().filter(|v| v.debugged()) {
        return v.breakpoints.iter().map(|b| b.spec.clone()).filter(|b| d.live.is_some() && !b.quiet).collect();
    }
    if let Some(v) = view.filter(|_| d.live.is_some()) {
        // It is only looked at, and they wait for the debugger. Those that are in none of its modules are still
        // about the program that was started, which may be another one, or about a file that is open.
        let other = app.debug.state.launched().is_some_and(|p| v.main().is_none_or(|m| !session::same_path(&m.path, p)));
        let loaded = |n: &str| v.modules.iter().any(|m| m.name.eq_ignore_ascii_case(n));
        let open = |n: &str| app.docs.iter().any(|d| d.buffer.path.is_some() && d.name.eq_ignore_ascii_case(n));
        let ours = |b: &&Breakpoint| match &b.place {
            Place::Module(n, _) | Place::Export(n, _) => loaded(n) || !other && !open(n),
            _ => !other,
        };
        return app.debug.breakpoints.iter().filter(|b| !b.quiet).filter(ours).cloned().collect();
    }
    let mut out = app.breakpoints_of(d);
    // A path says nothing of a file until that was started, but it came with this one.
    let others = app.debug.breakpoints.iter().filter(|b| !b.quiet && matches!(b.place, Place::Path(_)) && d.project.breakpoints.iter().any(|x| x.place == b.place));
    let more: Vec<_> = others.filter(|b| !out.contains(b)).cloned().collect();
    out.extend(more);
    out
}

fn in_point(b: &Breakpoint, old: &str, new: &str) -> Breakpoint {
    let ask = |t: &str| amend::renamed_ask(t, old, new);
    let place = if let Place::Path(p) = &b.place { Place::Path(ask(p)) } else { b.place.clone() };
    Breakpoint { place, condition: ask(&b.condition), log: in_braces(&b.log, &ask), ..b.clone() }
}

/// Change the questions in the text of a log, which stand in braces. `{{` is one brace of the text.
fn in_braces(text: &str, change: &dyn Fn(&str) -> String) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.find('{') {
        out += &rest[..=i];
        rest = &rest[i + 1..];
        if let Some(more) = rest.strip_prefix('{') {
            out.push('{');
            rest = more;
            continue;
        }
        let end = rest.find('}').unwrap_or(rest.len());
        out += &change(&rest[..end]);
        rest = &rest[end..];
    }
    out + rest
}

// ---- Where objects are

/// The address that an expression leads to now.
pub(super) fn address(app: &App, d: &Doc, at: &str) -> Option<u64> {
    let look = objects::look(app, d);
    let asking = Asking::new(d, &look);
    number(asking.value(&asking.read(at).ok()?).ok()?)
}

fn number(v: Value) -> Option<u64> {
    if let Value::Number { v, .. } = v { u64::try_from(v).ok() } else { None }
}

/// The address, if that is the same in every run: it takes neither a register nor memory to find it.
fn fixed(app: &App, d: &Doc, at: &str) -> Option<u64> {
    struct Bare<'a>(&'a dyn Scope);
    impl Scope for Bare<'_> {
        fn name(&self, name: &str) -> Option<Value> {
            // Modules are all that keeps its name.
            name.contains('.').then(|| self.0.name(name)).flatten()
        }
        fn read(&self, _: u64, _: &mut [u8]) -> usize {
            0
        }
        fn call(&self, _: &Func, _: &Value) -> Option<Value> {
            None
        }
    }
    let look = objects::look(app, d);
    let asking = Asking::new(d, &look);
    let ask = asking.read(at).ok()?;
    number(ask.value(&Bare(&asking.here())).ok()?)
}

/// Say of the bytes of an object what they are now, in the file that has them. Nothing for the heap and for what
/// starts as zero, which `Live::place` shows, and nothing where somebody has said something else.
fn mark(app: &App, d: &Doc, o: &Object, was: &str, types: &Types) -> Option<(Home, Touched)> {
    let va = fixed(app, d, &o.at)?;
    let (home, offset, here) = match &d.live {
        None => {
            let image = d.image.as_ref()?;
            let offset = image.va_to_offset(va.wrapping_sub(objects::look(app, d).on(d).slide))?;
            (Home::Doc(d.id), offset, offset)
        }
        Some(l) => {
            let view = app.debug.view()?;
            let (m, file) = l.files(&view).find(|(m, _)| (m.base..m.base + m.size).contains(&va) && !m.path.as_os_str().is_empty())?;
            let in_file = va - m.base + file.image.base;
            // Code is often unpacked, and then the file has something else there.
            if file.image.section_of(in_file).is_none_or(|s| s.exec) {
                return None;
            }
            (Home::File(m.path.clone()), file.image.va_to_offset(in_file)?, l.layout.offset(va)?)
        }
    };
    let old = app.project_at(&home)?.types.get(&offset).cloned();
    if old.as_ref().is_some_and(|(ty, _)| !ty.is_empty() && ty != was) {
        return None;
    }
    let new = (!o.ty.is_empty()).then(|| (o.ty.clone(), if o.name.is_empty() { old.as_ref().map_or(String::new(), |t| t.1.clone()) } else { o.name.clone() }));
    if new.is_some() {
        // One that cuts across another would be dropped without a word.
        let range = here..here + types.size_of(&parse::expr(&o.ty, types).ok()?);
        let crosses = |r: &Range<u64>| r.start < range.end && range.start < r.end && !(r.start <= range.start && range.end <= r.end) && !(range.start <= r.start && r.end <= range.end);
        if d.know.marks.all().iter().any(|m| crosses(&m.range)) {
            return None;
        }
    }
    (new != old).then_some((home, Touched::Type(offset, old, new)))
}

/// What the object is called that a new class is made for, if the table it begins with says so.
fn called(app: &App, doc: u64, act: &Act) -> String {
    let Act::Create { name, to, .. } = act else { return String::new() };
    let named = || {
        let d = app.docs.iter().find(|d| d.id == doc).filter(|_| name.trim().is_empty())?;
        let look = objects::look(app, d);
        let asking = Asking::new(d, &look);
        let read = |va: u64, out: &mut [u8]| asking.here().read(va, out);
        let ptr = d.know.types.ptr();
        let pointer = |va: u64| {
            let mut b = [0; 8];
            (read(va, &mut b[..ptr as usize]) == ptr as usize).then(|| u64::from_le_bytes(b))
        };
        let start = match to {
            For::Nobody => return None,
            For::Object(at) => address(app, d, at)?,
            For::Pointer { class, at } => {
                let o = shown(app, doc).filter(|o| o.ty == *class)?;
                pointer(address(app, d, &o.at)?.wrapping_add(at.offset as u64))?
            }
        };
        let table = pointer(start)?;
        let ev = look.on(d);
        let said = d.image.as_ref().and_then(|i| i.name_at(table.wrapping_sub(ev.slide))).and_then(|n| {
            let n = n.replace(['`', '\''], "");
            Some(n.strip_suffix("vftable").or(n.strip_suffix("vtable"))?.strip_suffix("::")?.to_string())
        });
        said.or_else(|| {
            let m = ev.modules.iter().find(|m| (m.base..m.base + m.size).contains(&table))?;
            live_rtti::class(&read, table, m.base, m.size, ptr)
        })
    };
    named().map(|n| amend::c_name(&n)).unwrap_or_default()
}

/// Show in the bytes what the objects are that no file has, or that only a chain of pointers leads to. A program
/// that is only looked at never stands, so there it is seen after them whenever there is something new to tell of it.
fn place(app: &mut App, ctx: &Context) {
    let Some(view) = app.debug.view().filter(|v| v.stopped() || v.looks && v.alive()) else { return };
    let when = if view.looks { view.revision } else { view.stop };
    let Some(i) = app.docs.iter().position(|d| Some(d.id) == app.debug.memory_doc).filter(|_| app.debug.past.when == When::Now) else { return };
    let d = &app.docs[i];
    let Some(p) = home(app, d.id).and_then(|h| app.project_at(&h)) else { return };
    if app.classes.history.placed.as_ref().is_some_and(|(pid, stop, all)| (*pid, *stop) == (view.pid, when) && *all == p.objects) {
        return;
    }
    let mut all: Vec<_> = p.objects.iter().filter(|o| !o.ty.is_empty() && o.pid.is_none_or(|p| p == view.pid)).filter_map(|o| Some((address(app, d, &o.at)?, o.ty.clone(), o.name.clone()))).collect();
    // Of two that begin at the same place the larger one has the other in it.
    let size = |ty: &str| parse::expr(ty, &d.know.types).map_or(0, |t| d.know.types.size_of(&t));
    all.sort_by_cached_key(|o| (o.0, std::cmp::Reverse(size(&o.1)), o.1.clone(), o.2.clone()));
    all.dedup_by_key(|o| o.0);
    let key = (view.pid, when, p.objects.clone());
    app.classes.history.placed = Some(key);
    if app.docs[i].live.as_mut().is_some_and(|l| l.place(all)) {
        app.copy_corrections(ctx, true);
    }
}

// ---- Back and forth

fn nothing(redo: bool) -> &'static str {
    if redo { "Nothing to redo here" } else { "Nothing to undo here" }
}

/// What of a step can still be taken back, or be done again. Closing a tab is no step, nor is taking away a
/// breakpoint or something kept, so nothing would ever bring them back, and they cannot be a reason to hold up
/// all that came before. An object that was opened again in another run is the same one.
fn left(app: &App, all: &[(Home, Touched)], redo: bool) -> Vec<(Home, Touched)> {
    let fits = |(home, t): &(Home, Touched)| {
        let t = match t {
            Touched::Object(was, is) => {
                let (from, to) = if redo { (was, is) } else { (is, was) };
                let p = app.project_at(home)?;
                let ends = |from, to| if redo { Touched::Object(from, to) } else { Touched::Object(to, from) };
                match from {
                    Some(o) if !p.objects.contains(o) => {
                        let now = p.objects.iter().find(|x| Object { pid: o.pid, ..(*x).clone() } == *o)?;
                        let to = to.as_ref().map(|t| Object { pid: if t.pid == o.pid { now.pid } else { t.pid }, ..t.clone() });
                        ends(Some(now.clone()), to)
                    }
                    // Somebody has opened it meanwhile, and one tab is enough.
                    None if to.as_ref().is_some_and(|t| p.objects.iter().any(|x| x.at == t.at && (x.ty == t.ty || x.ty.is_empty()))) => return None,
                    _ => t.clone(),
                }
            }
            Touched::Kept(was, is) => {
                let p = app.project_at(home)?;
                p.kept.contains(if redo { was } else { is }).then(|| t.clone())?
            }
            Touched::Saved(was, is) if !matches!(home, Home::File(path) if app.has_open(path)) => {
                app.project_at(home)?.breakpoints.contains(if redo { was } else { is }).then(|| t.clone())?
            }
            Touched::Point(was, is) | Touched::Saved(was, is) => {
                // While the program has not answered yet the old one is still there. That one is not gone.
                let there = |b: &Breakpoint| session::would_replace(app, b).is_some();
                (there(was) || there(is)).then(|| t.clone())?
            }
            _ => t.clone(),
        };
        Some((home.clone(), t))
    };
    // Where the text itself is gone nothing is left out, and that is what is said.
    if all.iter().any(|(h, _)| app.project_at(h).is_none()) { all.to_vec() } else { all.iter().filter_map(fits).collect() }
}

/// Where a step was, unless that is what the user has in front: nothing on the screen tells of it then.
fn elsewhere(app: &App, step: &Step) -> Option<String> {
    let doc = |id: u64| app.docs.iter().find(|d| d.id == id);
    // One file may be there by itself and as that of the program.
    let one = |h: &Home| match h {
        Home::File(path) => app.docs.iter().find(|d| d.buffer.path.as_ref().is_some_and(|p| session::same_path(p, path))).map_or_else(|| h.clone(), |d| Home::Doc(d.id)),
        h => h.clone(),
    };
    let name = |h: &Home| match h {
        Home::Doc(id) | Home::Own(id) => doc(*id).map_or("another file".into(), |d| d.name.clone()),
        Home::File(path) => path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(),
    };
    let here = subject(app);
    match step {
        Step::Said(all) => {
            let front = here.and_then(|id| home(app, id)).map(|h| one(&h));
            let own = here.map(Home::Own);
            let other = |h: &Home| Some(h) != front.as_ref() && Some(h) != own.as_ref();
            let first = one(&all.first()?.0);
            all.iter().all(|(h, _)| other(&one(h))).then(|| format!("the classes of {}", name(&first)))
        }
        Step::Bytes { .. } => (here != app.debug.memory_doc).then(|| "a value in the program".into()),
        Step::File { doc: id, .. } => (here != Some(*id)).then(|| format!("a value in {}", name(&Home::Doc(*id)))),
    }
}

/// Undo the last step, or do the one again that was undone last.
fn turn(app: &mut App, ctx: &Context, redo: bool) {
    app.classes.history.typed = None;
    loop {
        let h = &mut app.classes.history;
        let Some(mut step) = (if redo { h.undone.pop() } else { h.done.pop_back() }) else { return app.say(ctx, nothing(redo), true) };
        let done = match &mut step {
            Step::Said(all) => {
                let now = left(app, all, redo);
                if now.is_empty() {
                    continue;
                }
                let named = names(app);
                if app.edit_classes(ctx, &now, !redo) {
                    // Whoever is at a row stays there, and does not see for a moment how it was before.
                    if let Some((doc, y)) = subject(app).and_then(|d| Some((d, read(app, d)?))) {
                        app.classes.pane.yours = home(app, doc).map(|h| (h, y));
                    }
                    follow(app, named);
                    // Only that much of it is there to be turned the other way.
                    *all = now;
                    Ok(())
                } else if all.iter().any(|(h, _)| app.project_at(h).is_none()) {
                    Err(No::Lost("The file was closed"))
                } else {
                    // It may be possible again once that is taken back as well.
                    Err(No::Wait(ELSE))
                }
            }
            Step::Bytes { pid, va, was, is } => {
                let (from, to) = if redo { (was, is) } else { (is, was) };
                value::back(app, ctx, *pid, *va, from, to)
            }
            Step::File { doc, generation } => value::file(app, ctx, *doc, *generation, redo),
        };
        let far = done.is_ok().then(|| elsewhere(app, &step)).flatten();
        let h = &mut app.classes.history;
        match &done {
            Err(No::Lost(_)) => {}
            // To the other side if it was turned, and else back to where it was.
            _ if redo == done.is_ok() => h.done.push_back(step),
            _ => h.undone.push(step),
        }
        if let Err(No::Lost(why) | No::Wait(why)) = done {
            app.say(ctx, why, true);
        }
        if let Some(what) = far {
            app.say(ctx, format!("{} {what}", if redo { "Changed again:" } else { "Taken back:" }), false);
        }
        return;
    }
}

/// The text of `yours`, as it is typed.
pub fn typed(app: &mut App, ctx: &Context, doc: usize, source: String) {
    let Some(home) = app.docs.get(doc).map(|d| d.id).and_then(|id| home(app, id)) else { return };
    let Some(was) = app.project_at(&home).map(|p| p.source.clone()).filter(|s| *s != source) else { return };
    if app.edit_classes(ctx, &[(home.clone(), Touched::Source(was.clone(), source.clone()))], false) {
        app.classes.history.letters(home, was, source, ctx.input(|i| i.time));
    }
}

/// Once a frame.
pub(super) fn tend(app: &mut App, ctx: &Context) {
    go_on(app, ctx);
    if app.classes.history.asked.as_ref().is_some_and(|a| subject(app) != Some(a.doc) || home(app, a.doc).as_ref() != Some(&a.home)) {
        app.classes.pane.choice = None;
    }
    value::tend(app, ctx);
    place(app, ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_one_step_until_it_pauses() {
        let mut h = History::default();
        let mut letter = |was: &str, is: &str, now| {
            h.letters(Home::Doc(1), was.into(), is.into(), now);
            h.done.len()
        };
        assert_eq!([letter("", "a", 0.0), letter("a", "ab", 0.5), letter("ab", "abc", 1.4)], [1, 1, 1]);
        assert_eq!(letter("abc", "abcd", 3.0), 2, "that was a pause");
        assert_eq!(letter("else", "abcde", 3.1), 3, "somebody else changed it in between");
        assert_eq!(h.done[0], Step::Said(vec![(Home::Doc(1), Touched::Source("".into(), "abc".into()))]));
        h.letters(Home::Doc(2), "abcde".into(), "x".into(), 3.2);
        assert_eq!(h.done.len(), 4, "another text");
    }

    #[test]
    fn the_history_has_an_end() {
        let mut h = History::default();
        (0..STEPS + 5).for_each(|i| h.record(Step::File { doc: 1, generation: i as u64 }));
        assert_eq!((h.done.len(), &h.done[0]), (STEPS, &Step::File { doc: 1, generation: 5 }));
        (0..3).for_each(|_| h.record(Step::Bytes { pid: 1, va: 0, was: vec![0; ROOM / 4], is: vec![0; ROOM / 4] }));
        assert_eq!(h.done.len(), 2);
    }

    #[test]
    fn a_name_is_changed_where_a_type_is_meant() {
        let proto = |t: &str| in_proto(t, "Player", "Hero");
        assert_eq!(proto("int hurt(Player *who, int by)"), "int hurt(Hero *who, int by)");
        assert_eq!(proto("Player *Player(int Player, const Player *, Player)"), "Hero *Player(int Player, const Hero *, Hero)", "nobody is called after it");
        assert_eq!(proto("void each(void (*f)(Player *), Player all[2])"), "void each(void (*f)(Hero *), Hero all[2])");
        let log = |t: &str| in_braces(t, &|q| q.replace("Player", "Hero"));
        assert_eq!(log("Player {x:Player.health} {{Player}} {y"), "Player {x:Hero.health} {{Player}} {y");
        assert_eq!(log("{Player"), "{Hero");
        let b = Breakpoint { condition: "[rcx]:Player.health > 3".into(), log: "Player {rcx:Player.id}".into(), ..Breakpoint::at(Place::Path("[rcx]:Player.next".into())) };
        let now = in_point(&b, "Player", "Hero");
        assert_eq!((now.condition.as_str(), now.log.as_str(), now.place), ("[rcx]:Hero.health > 3", "Player {rcx:Hero.id}", Place::Path("[rcx]:Hero.next".into())));
    }

    #[test]
    fn a_copy_is_laid_out_the_same() {
        let y = Yours::read("#pragma pack(push, 1)\nstruct Tight {\n    char a; // one\n    int b;\n};\n#pragma pack(pop)\nstruct Base {\n    int x;\n};\nstruct Derived : Base {\n    float y;\n};\nunion Either {\n    int a;\n    float b;\n};", &Types::default(), 8);
        for n in ["Tight", "Base", "Derived", "Either"] {
            let (a, name) = copied(&y, n).unwrap_or_else(|e| panic!("{n}: {e}"));
            let shape = |n: &str| a.new.class(n).map(|c| (c.size, c.align, c.union, c.pieces.iter().map(|p| (p.what, p.offset, p.comment.clone())).collect::<Vec<_>>())).unwrap();
            assert_eq!((name.as_str(), shape(n)), (format!("{n}_2").as_str(), shape(&name)), "{}", a.new.source());
        }
    }
}
