//! The objects that are open, and how each is found again.
use super::{
    keys,
    memory::{Byte, Pages},
    subject,
};
use crate::{
    core::ask::{Ask, Func, Mistake, Scope, Value},
    dbg::{Memory, Status, moment::When},
    re::{know::Object, types::{Kind, Type}},
    ui::{
        app::App,
        doc::Doc,
        look::{Look, Phase},
        session::{self, Asking},
    },
};
use eframe::egui::Context;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
};

/// Seconds between two places of an object while the program runs.
const MOVES: f64 = 0.25;

/// An object as it is kept: written so that it is found again in the next run if that is possible, and
/// else with the process that it is in.
pub fn lasting(app: &App, doc: &Doc, at: &str) -> Result<Object, String> {
    let look = look(app, doc);
    let asking = Asking::new(doc, &look);
    let (mut text, mut ask) = asking.lasting(at.trim()).map_err(|e| e.text)?;
    // `lasting` leaves a bare number as it is, which in a module is the same place only in this run.
    if let Ok(va) = u64::from_str_radix(text.trim().trim_start_matches("0x"), 16) {
        let module = match look.now.filter(|_| doc.live.is_some()) {
            Some(v) => v.module_at(va).map(|m| (&m.name, m.base)),
            // The heap of a program that has ended lies above it as well, and is no place in the file.
            None => doc.image.as_ref().filter(|i| doc.live.is_none() && i.base > 0 && i.span().is_some_and(|s| (i.base..s.end).contains(&va))).map(|i| (&doc.name, i.base)),
        };
        let within = module.and_then(|(name, base)| asking.lasting(&format!("\"{name}\"+0x{:X}", va - base)).ok());
        if let Some((t, a)) = within.filter(|w| matches!(asking.value(&w.1), Ok(Value::Number { v, .. }) if v == va as u128)) {
            (text, ask) = (t, a);
        }
    }
    if let Ok(Value::Text(_)) = asking.value(&ask) {
        return Err("Type an address".into());
    }
    let pid = look.now.filter(|_| doc.live.is_some() && !session::lasts(&asking, &ask)).map(|v| v.pid);
    Ok(Object { at: text, pid, ..Default::default() })
}

/// The object at a place in a document, with its class if somebody has said so. As an address of the program
/// while that has the file, since the classes are about its memory then.
pub(super) fn here(app: &App, doc: &Doc, at: u64) -> Option<(String, String)> {
    let mark = doc.know.marks.innermost(at).filter(|m| matches!(&m.ty, Type::Named(n) if doc.know.types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_)))));
    let start = mark.map_or(at, |m| m.range.start);
    let ty = mark.map_or(String::new(), |m| if let Type::Named(n) = &m.ty { n.to_string() } else { String::new() });
    Some((address(app, doc, start)?, ty))
}

/// How the pane writes the address of an offset in a document.
pub(super) fn address(app: &App, doc: &Doc, at: u64) -> Option<String> {
    let slide = if subject(app) == Some(doc.id) { 0 } else { app.debug.look().on(doc).slide };
    Some(format!("0x{:X}", doc.va(at)?.wrapping_add(slide)))
}

/// What the classes of a document are looked at with. Those of a file are about its own bytes, whatever
/// has become of a program that had it.
pub(super) fn look<'a>(app: &'a App, doc: &Doc) -> Look<'a> {
    let look = app.debug.look();
    if doc.live.is_some() { look } else { Look { moment: None, now: None, ..look } }
}

/// Why there is no address, or what is to be said of the one there is.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Why {
    Mistake(Mistake),
    /// It takes the registers of a stop.
    Stands,
    /// The memory on the way to it was not kept of the moment that is shown.
    NotThen,
    /// It was an address of another run, which means nothing in this one.
    Earlier,
    Ended,
    /// hexed has let go of the program, which runs on.
    Left,
    Starting,
}

/// The program that was looked at last, if that is over for hexed.
#[derive(Clone, Copy)]
pub(super) struct Gone {
    pid: u32,
    /// It was only let go.
    left: bool,
    /// It was made of the file that is looked at now.
    here: bool,
}

impl Gone {
    pub fn of(last: &Look, doc: &Doc) -> Option<Self> {
        let v = last.now.filter(|_| last.phase == Phase::Ended)?;
        Some(Self { pid: v.pid, left: v.status == Status::Detached, here: doc.live.is_none() && doc.buffer.path.as_ref().is_some_and(|p| session::same_path(p, &v.program)) })
    }
    fn why(self) -> Why {
        if self.left { Why::Left } else { Why::Ended }
    }
}

/// What a question was understood as, and what that depends on.
type Read = (u64, u64, u32, When, u64, usize);

struct Asked {
    read: Read,
    ask: Result<Ask, Mistake>,
    va: Option<u64>,
    /// When it came to be there.
    at: f64,
}

/// Where the objects are. Each question is understood once, and worked out from the pages that were read.
#[derive(Default)]
pub(super) struct Finder {
    /// By the question, of one process.
    asked: HashMap<String, Asked>,
    whose: (u64, u32),
    /// What was read on the way to the last one.
    pub links: Vec<Range<u64>>,
}

/// Reads through the pages, and remembers what was needed.
struct Through<'a> {
    here: &'a dyn Scope,
    pages: &'a Pages,
    links: RefCell<Vec<Range<u64>>>,
    /// Something was asked for that only a stop can tell.
    stands: Cell<bool>,
    waits: Cell<bool>,
}

impl Scope for Through<'_> {
    fn name(&self, name: &str) -> Option<Value> {
        // Only modules have a dot in their name.
        self.stands.set(self.stands.get() || !name.contains('.'));
        self.here.name(name)
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let r = va..va.saturating_add(out.len() as u64);
        self.waits.set(self.waits.get() || !self.pages.there(&r));
        self.links.borrow_mut().push(r);
        Memory::read(self.pages, va, out)
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        self.stands.set(true);
        self.here.call(what, x)
    }
}

impl Finder {
    /// Where an object is now. Without a reason and without an address it is about to be known.
    pub fn find(&mut self, ctx: &Context, doc: &Doc, look: &Look, over: Option<Gone>, o: &Object, pages: &Pages) -> (Option<u64>, Option<Why>) {
        self.links.clear();
        let pid = look.now.map_or(0, |v| v.pid);
        if doc.live.is_none() && o.pid.is_some() {
            return (None, Some(over.filter(|x| Some(x.pid) == o.pid).map_or(Why::Earlier, Gone::why)));
        }
        if doc.live.is_some() && o.pid.is_some_and(|p| p != pid) {
            return (None, Some(Why::Earlier));
        }
        if doc.live.is_some() && look.moment.is_none() {
            return (None, Some(if look.phase == Phase::Ended { Why::Ended } else { Why::Starting }));
        }
        if self.whose != (doc.id, pid) {
            (self.asked, self.whose) = (HashMap::new(), (doc.id, pid));
        }
        let read = look.moment.map_or((doc.revision, 0, 0, When::Now, 0, 0), |m| (doc.revision, m.view.revision, m.view.thread, m.when, m.view.stop, m.frame));
        let asking = Asking::new(doc, look);
        let was = self.asked.get(&o.at);
        if was.is_none_or(|a| a.read != read) {
            let new = Asked { read, ask: asking.read(&o.at), va: was.and_then(|a| a.va), at: was.map_or(f64::NEG_INFINITY, |a| a.at) };
            self.asked.insert(o.at.clone(), new);
        }
        let a = self.asked.get_mut(&o.at).unwrap();
        let ask = match &a.ask {
            Ok(ask) => ask,
            Err(e) => return (None, Some(Why::Mistake(e.clone()))),
        };
        let here = asking.here();
        let through = Through { here: &here, pages, links: RefCell::default(), stands: Cell::new(false), waits: Cell::new(false) };
        let value = ask.value(&through);
        let running = look.phase == Phase::Running;
        if running && through.stands.get() {
            // The registers are those of the last stop, and memory has gone on since.
            return (a.va, Some(Why::Stands));
        }
        self.links = through.links.take();
        if through.waits.get() {
            return (a.va, None);
        }
        let mistake = |text: String| Some(Why::Mistake(Mistake { at: 0..o.at.len(), text }));
        // A way through pointers that the program had set leads nowhere in its file, which is nobody's mistake.
        let over = over.filter(|x| x.here && !self.links.is_empty());
        match value {
            Ok(Value::Number { v, .. }) if over.is_some() && doc.image.as_ref().is_none_or(|i| i.va_to_offset(v as u64).is_none()) => (None, over.map(Gone::why)),
            Err(_) if over.is_some() => (None, over.map(Gone::why)),
            Ok(Value::Number { v, .. }) => {
                let now = ctx.input(|i| i.time);
                let left = a.at + MOVES - now;
                // Something that jumps about could not be read, and each time everything below it would be new.
                if running && a.va.is_some_and(|va| va != v as u64) && left > 0.0 {
                    ctx.request_repaint_after_secs(left as f32 + 0.01);
                } else if a.va != Some(v as u64) {
                    (a.va, a.at) = (Some(v as u64), now);
                }
                (a.va, None)
            }
            Ok(_) => (None, mistake("Type an address".into())),
            Err(e) => {
                a.va = None;
                let lost = self.links.iter().any(|r| pages.bytes(r.start, (r.end - r.start) as usize).contains(&Byte::NotThen));
                (None, if lost { Some(Why::NotThen) } else { mistake(e) })
            }
        }
    }
}

/// Once a frame, before anything is drawn: do what was asked for while the pane was, since the app was only
/// lent out for reading then.
pub(super) fn tend(app: &mut App, ctx: &Context) {
    // Whoever has stopped looking at what is on screen does not look at the rest either.
    if app.classes.pane.watch.is_none() {
        app.classes.pane.memory.rest();
    }
    let mut todo = std::mem::take(&mut app.classes.pane.rows.todo).into_iter();
    for what in todo.by_ref() {
        keys::carry_out(app, ctx, what);
        if !keys::stays(what) {
            break;
        }
    }
    if todo.len() > 0 {
        app.classes.pane.rows.todo = todo.collect();
        ctx.request_repaint();
    }
}
