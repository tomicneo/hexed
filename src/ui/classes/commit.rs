//! Where every change of a class is made: on the text as it is now, all of it or nothing.
use super::{
    home,
    model::{Act, Home},
    objects, subject,
};
use crate::{
    dbg::Breakpoint,
    re::{
        decompile::Storage,
        know::{Loose, Object, Project},
        source::amend::{self, Amended, Refusal, Yours},
    },
    ui::{app::App, doc::Doc},
};
use eframe::egui::Context;
use std::{collections::VecDeque, ops::Range};

/// The most objects that can be open.
const TABS: usize = 64;
/// How many steps can be undone, and how many bytes they may take.
const STEPS: usize = 200;
const ROOM: usize = 16 << 20;
/// Seconds without a letter until typing goes on as another step.
const LETTERS: f64 = 1.0;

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
}

impl Touched {
    /// Whether names and types have to be put together again for it.
    pub(in crate::ui) fn described(&self) -> bool {
        !matches!(self, Touched::Object(..) | Touched::Kept(..) | Touched::Point(..))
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
}

impl History {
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

/// Do something on the subject, or on the document that the act names. Actions of a message arrive with
/// the active document, so nobody else can say which one is meant.
pub fn act(app: &mut App, ctx: &Context, act: Act) {
    let doc = if let Act::Append { doc: Some(id), .. } = act { Some(id) } else { subject(app) };
    let Some(doc) = doc else { return app.say(ctx, "Open a file or start a program first", true) };
    let p = match planned(app, doc, &act) {
        Ok(p) => p,
        Err(why) => return app.say(ctx, why, true),
    };
    if !app.edit_classes(ctx, &p.touched, false) {
        return app.say(ctx, Refusal::Stale.to_string(), true);
    }
    // Opening and closing tabs changes nothing of the classes.
    if !p.touched.is_empty() && !matches!(act, Act::Open { .. } | Act::Object { .. }) {
        app.classes.history.record(Step::Said(p.touched));
    }
    if let Act::Open { at, .. } = &act
        && let Some((home, n)) = tab(app, doc, at)
    {
        app.classes.pane.tab.insert(home, n);
    }
    if !p.said.is_empty() {
        app.say(ctx, p.said, false);
    }
}

/// The tab of the object with this expression.
fn tab(app: &App, doc: u64, at: &str) -> Option<(Home, usize)> {
    let (home, o) = (home(app, doc)?, objects::lasting(app, app.docs.iter().find(|d| d.id == doc)?, at).ok()?);
    let n = app.project_at(&home)?.objects.iter().position(|x| x.at == o.at)?;
    Some((home, n))
}

/// What an act would change, without doing it: for the assistant and for previews. No side effects.
pub fn planned(app: &App, doc: u64, act: &Act) -> Result<Planned, String> {
    let gone = || "The file was closed".to_string();
    let d = app.docs.iter().find(|d| d.id == doc).ok_or_else(gone)?;
    let home = home(app, doc).ok_or_else(gone)?;
    let p = app.project_at(&home).ok_or_else(gone)?;
    match act {
        Act::Append { text, .. } => changed(d, home, &p, "", |y| amend::append(y, text)),
        Act::Change { class, ops, expect, say } => changed(d, home, &p, say, |y| amend::amend(y, class, ops, expect)),
        Act::Open { at, ty } => {
            let o = Object { ty: ty.clone(), ..objects::lasting(app, d, at)? };
            let touched = match p.objects.iter().find(|x| x.at == o.at) {
                Some(x) => {
                    // Its tab comes up. What is known of it already is not forgotten, but it is one of this run
                    // now. Without a program nobody can say which run that is.
                    let now = Object { ty: if ty.is_empty() { x.ty.clone() } else { o.ty }, pid: if d.live.is_some() { o.pid } else { x.pid }, ..x.clone() };
                    if now == *x { vec![] } else { vec![(home, Touched::Object(Some(x.clone()), Some(now)))] }
                }
                None if p.objects.len() >= TABS => return Err(format!("{TABS} objects are open. Close one first")),
                None => vec![(home, Touched::Object(None, Some(o)))],
            };
            Ok(Planned { touched, said: String::new() })
        }
        Act::Object { n, was, now } => {
            if p.objects.get(*n) != Some(was) {
                return Err(Refusal::Stale.to_string());
            }
            Ok(Planned { touched: vec![(home, Touched::Object(Some(was.clone()), now.clone()))], said: String::new() })
        }
        Act::Undo | Act::Redo => Err("Nothing to undo here".into()),
        Act::Create { .. } | Act::RenameClass { .. } | Act::RemoveClass(_) | Act::Duplicate(_) | Act::Write(_) => Err("Not there yet".into()),
    }
}

/// The text of a home with one change made to it.
fn changed(d: &Doc, home: Home, p: &Project, said: &str, change: impl FnOnce(&Yours) -> Result<Amended, Refusal>) -> Result<Planned, String> {
    let types = &d.know.types;
    let new = change(&Yours::read(&p.source, &amend::others(types), types.ptr())).map_err(|e| e.to_string())?.new;
    Ok(Planned { touched: vec![(home, Touched::Source(p.source.clone(), new.source().to_string()))], said: said.into() })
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
pub(super) fn tend(_app: &mut App, _ctx: &Context) {}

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
}
