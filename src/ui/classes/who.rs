//! Who writes or uses a field, counted without stopping the program.
//!
//! A question is asked with breakpoints that only log, and are `quiet`: they are no work of the user, so
//! they are never kept, and go as soon as nobody asks any more. Those of the user are never touched. Where
//! one of them tells the same already, none is set beside it.
use super::{
    commit,
    guess::{self, PAD},
    home,
    model::{For, Key, Pane},
    objects,
    subject,
};
use crate::{
    core::ask::Value,
    dbg::{Armed, Breakpoint, Command, Place, Spot, Then, Trigger, View as State, What, Writer, journal::Journal},
    re::{
        know::Object,
        shape,
        source::amend::{self, At, Piece, Yours},
        types::{Def, Field, Kind, Prim, Type, Types, parse},
    },
    ui::{
        anim,
        app::App,
        commands::{Cmd, NEEDS},
        debug::{lists, panel::{cell, child, takes}},
        doc::{Action, Doc},
        look::{Look, Phase},
        panels::types,
        panes::{Stay, View},
        session::{self, Asking},
        theme::{self, *},
        widgets::{galley, icon_button, ph, plural, text_at, text_right},
    },
};
use eframe::egui::{self, Align2, Context, Id, Rect, Response, ScrollArea, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use iced_x86::Register;
use std::{
    borrow::Cow,
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

/// The debug registers that there are.
const REGISTERS: usize = 4;
/// Instructions that are listed. A field that more of them use is not told apart by who does.
const ROWS: usize = 500;
/// How often to look whether the object is still where it was, while the program runs.
const LOOK: Duration = Duration::from_millis(250);

/// A question that is open. Its breakpoints are `quiet`.
#[derive(Clone, PartialEq, Debug)]
pub struct Asked {
    pub class: String,
    pub at: At,
    /// Only who writes it.
    pub write: bool,
    /// What it is asked of: the document, the open object, and the process.
    doc: u64,
    pub(super) object: String,
    pid: u32,
    field: Watched,
    /// The row it was asked in, and what its class and name were read from: the type of the object, the
    /// text, and `Doc::revision`.
    pub(super) key: Key,
    read: (String, Arc<str>, u64),
    /// Where the journal was when it began, and up to where it is read.
    run: u32,
    from: u64,
    dropped: u64,
    points: Vec<Point>,
    /// Every place that was watched for this, since an entry may come after it has moved.
    ranges: Vec<(u64, u64)>,
    rows: Vec<Seen>,
    /// The instruction that was told of last, of which there may be more to come.
    last: Option<Ran>,
    /// The counts are lower bounds.
    least: bool,
    /// The program stops each time, because the user wants that.
    stops: bool,
    /// Where the field is now, if that is not where it is watched.
    moved: Option<u64>,
    looked: Option<(u64, Instant)>,
    /// Said by the strip while it is drawn, and done by `tend`.
    wish: Option<Wish>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Wish {
    Close,
    /// Watch it where it is now.
    Again,
}

/// A field in memory.
#[derive(Clone, PartialEq, Debug)]
struct Watched {
    va: u64,
    len: u32,
    ty: Type,
    /// The object of `class` that it is in.
    base: u64,
    /// An expression that leads to the field again, if it is reached by a chain of pointers.
    way: Option<String>,
}

/// One breakpoint that it takes.
#[derive(Clone, PartialEq, Debug)]
struct Point {
    place: Place,
    trigger: Trigger,
    by: u64,
    len: u64,
    state: Put,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Put {
    /// Not set yet.
    No,
    Sent,
    /// Seen in the program under this number.
    There(u32),
    /// One of the user's tells the same, so there is none.
    Covered,
    /// Taken away by somebody else, who will have had a reason, or there is no room for it.
    Gone,
    /// The user has been asked, and it is his.
    Theirs,
}

/// One time that an instruction ran. Each breakpoint that watches some of the bytes it used tells of it,
/// one after the other.
#[derive(Clone, PartialEq, Debug)]
struct Ran {
    thread: u32,
    at: Spot,
    told: Vec<Told>,
}

#[derive(Clone, PartialEq, Debug)]
struct Told {
    address: u64,
    size: u8,
    write: bool,
    new: u64,
    /// The register that the instruction counts from, and what was in it.
    base: Option<(u8, u64)>,
}

/// An instruction, and what it did.
#[derive(Clone, PartialEq, Debug)]
struct Seen {
    at: Spot,
    times: u64,
    old: Option<u64>,
    new: u64,
    /// Which bytes that was.
    address: u64,
    size: u8,
    base: Option<(u8, i64)>,
    writer: Writer,
}

// ------------------------------------------------------------ the field

/// What the keys are about: a field, or bytes that nobody has named, in an object that is open.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Focus {
    /// As `Object::at` has it.
    pub object: String,
    /// The class that `at` is about. Empty in an object that has none.
    pub class: String,
    pub at: At,
    /// Where the object of that class is, and the field in it.
    pub base: Option<u64>,
    pub va: Option<u64>,
    pub ty: Type,
    /// What becomes one of a class that is made of these bytes, if they have none.
    pub made: Option<For>,
    /// An expression for `va`.
    way: String,
}

/// Something that a part of a key leads to.
struct Here {
    ty: Type,
    va: Option<u64>,
    way: String,
    /// Its members, if it is a structure without a name of its own.
    inner: Vec<Piece>,
}

/// What is known of the classes, for finding one row again.
struct Finder<'a> {
    yours: &'a Yours,
    types: &'a Types,
    widths: &'a dyn Fn(&str) -> Option<u8>,
    read: &'a dyn Fn(u64) -> Option<u64>,
}

fn struct_of<'a>(types: &'a Types, ty: &Type) -> Option<(&'a Def, &'a [Field])> {
    let Type::Named(n) = types.strip(ty) else { return None };
    let d = types.get(n)?;
    if let Kind::Struct(f) | Kind::Union(f) = &d.kind { Some((d, f)) } else { None }
}

impl Finder<'_> {
    fn parts(&self, name: &str) -> Vec<Piece> {
        if let Ok(c) = self.yours.class(name) {
            return c.pieces.clone();
        }
        let Some((_, fields)) = struct_of(self.types, &Type::Named(name.into())) else { return vec![] };
        let piece = |f: &Field| Piece { what: amend::What::Field, offset: f.offset, size: self.types.size_of(&f.ty) as u32, ty: f.ty.clone(), bits: f.bits, name: f.name.to_string(), comment: String::new(), decl: 0..0, inner: vec![], locked: None };
        fields.iter().map(piece).collect()
    }

    /// Follow a key from the object on. Parts of it are `18`, `20>` for a pointer, `[3]` for an element, and
    /// `10:x` where several share a place. All but the last lead on to what they contain.
    fn find(&self, key: &str, object: &Object, va: Option<u64>, way: String) -> Option<Focus> {
        let ptr = self.types.ptr();
        let nobody = object.ty.trim().is_empty();
        let ty = if nobody { Type::Prim(Prim::Void) } else { parse::expr(&object.ty, self.types).ok().filter(|t| self.types.size_of(t) > 0)? };
        let class = struct_of(self.types, &ty).map_or(String::new(), |(d, _)| d.name.to_string());
        // What is no class, such as `Player[2]`, is shown as the only field of one.
        let alone = !nobody && class.is_empty();
        let mut here = Here { ty, va, way: way.clone(), inner: vec![] };
        let at = At { len: self.types.size_of(&here.ty) as u32, ..At::default() };
        let mut out = Focus { object: object.at.clone(), class, at, base: va, va, ty: here.ty.clone(), made: nobody.then(|| For::Object(object.at.clone())), way };
        // Of the structures without a name that are around it: the way there, and where the last one begins.
        let (mut names, mut start) = (String::new(), 0);
        let segments: Vec<&str> = key.split('/').collect();
        let mut len = 0;
        for (i, seg) in segments.iter().enumerate() {
            len += seg.len() + (i > 0) as usize;
            let number = |s: &str, radix| u64::from_str_radix(s.split([':', '>', ']']).next()?, radix).ok();
            if *seg == "=" {
                continue;
            }
            if i == 0 && alone && !seg.starts_with('[') {
                number(seg, 16).filter(|n| *n == 0)?;
            } else if let Some(n) = seg.strip_prefix('[').and_then(|s| number(s, 10)) {
                let inner = std::mem::take(&mut here.inner);
                let each = match self.types.strip(&here.ty) {
                    Type::Array(t, _) | Type::Counted(t, _) => (**t).clone(),
                    t => t.clone(),
                };
                let by = n.checked_mul(Some(self.types.size_of(&each)).filter(|n| *n > 0)?)?;
                here = Here { ty: each, va: here.va.map(|va| va.wrapping_add(by)), way: format!("{} + 0x{by:X}", here.way), inner };
                out.at.len = self.types.size_of(&here.ty) as u32;
            } else {
                let by = u32::try_from(number(seg, 16)?).ok()?;
                if here.inner.is_empty() {
                    let class = if let Type::Named(n) = self.types.strip(&here.ty) { n.to_string() } else { String::new() };
                    let from = std::mem::replace(&mut out.class, class);
                    if i > 0 {
                        out.made = (out.class.is_empty() && !from.is_empty()).then(|| For::Pointer { class: from, at: out.at.clone() });
                    }
                    out.base = here.va;
                    (names, start) = (String::new(), 0);
                }
                let parts = if here.inner.is_empty() { self.parts(&out.class) } else { std::mem::take(&mut here.inner) };
                let offset = start + by;
                let same = |p: &&Piece| seg.split_once(':').is_none_or(|(_, n)| n.trim_end_matches('>') == p.name || n.trim_end_matches('>').strip_prefix('#').is_some_and(|n| n.parse().ok().and_then(|i: usize| parts.get(i)).is_some_and(|q| std::ptr::eq(q, *p))));
                let (at, ty, inner) = match parts.iter().filter(|p| p.offset == offset && !loose(p)).find(same) {
                    Some(p) => {
                        let name = if p.what == amend::What::Field && !p.name.is_empty() { format!("{names}{}", p.name) } else { String::new() };
                        (At { offset, len: p.size, name }, p.ty.clone(), p.inner.clone())
                    }
                    // Unknown bytes, in a row that is as wide as fits or as the user wants it.
                    None => {
                        let end = parts.iter().filter(|p| loose(p)).map(|p| p.offset + p.size).find(|e| *e > offset).or(parts.is_empty().then_some(u32::MAX))?;
                        let fits = |w: &u8| *w <= ptr && by.is_multiple_of(*w as u32) && *w as u32 <= end - offset;
                        let width = (self.widths)(&key[..len]).filter(|w| *w as u32 <= end - offset).or_else(|| [8, 4, 2, 1].into_iter().find(fits))?;
                        (At { offset, len: width as u32, name: String::new() }, Type::Prim(Prim::Hex(width)), vec![])
                    }
                };
                if !inner.is_empty() {
                    (names, start) = (if at.name.is_empty() { names } else { format!("{}.", at.name) }, offset);
                }
                here = Here { ty, va: here.va.map(|va| va.wrapping_add(by as u64)), way: format!("{} + 0x{by:X}", here.way), inner };
                out.at = at;
            }
            if seg.ends_with('>') && i + 1 < segments.len() {
                let Type::Pointer(to) = self.types.strip(&here.ty).clone() else { return None };
                here = Here { ty: *to, va: here.va.and_then(self.read).filter(|v| *v != 0), way: format!("[{}]", here.way), inner: vec![] };
            }
        }
        (out.va, out.ty, out.way) = (here.va, here.ty, here.way);
        Some(out)
    }
}

fn loose(p: &Piece) -> bool {
    matches!(p.what, amend::What::Unknown | amend::What::Gap)
}

/// A row, and what its class and name were read from. See `Asked`.
type Asker = (Key, (String, Arc<str>, u64));

/// The document, and the row that the keys are about, with the addresses that the pane shows.
pub(super) fn focused(app: &App) -> Result<(u64, Focus), String> {
    sought(app, |d| objects::look(app, d)).map(|(d, f, _)| (d.id, f))
}

fn sought<'a>(app: &'a App, look: impl Fn(&Doc) -> Look<'a>) -> Result<(&'a Doc, Focus, Asker), String> {
    let none = || "Choose a field in Classes first".to_string();
    let id = subject(app).ok_or_else(none)?;
    let (d, home) = app.docs.iter().find(|d| d.id == id).zip(home(app, id)).ok_or_else(none)?;
    let (pane, p) = (&app.classes.pane, app.project_at(&home).ok_or_else(none)?);
    let key = pane.focus.as_ref().ok_or_else(none)?;
    let object = p.objects.get(pane.tab.get(&home).copied().unwrap_or(0)).or(p.objects.first()).ok_or_else(none)?;
    let (found, source) = row(app, d, &look(d), &p.source, object, key);
    Ok((d, found.ok_or_else(none)?, (key.clone(), (object.ty.clone(), source, d.revision))))
}

/// The row with this key in an object, and the text that says so. The classes are those of the text, which
/// is newer than what is known of the document while somebody types.
fn row(app: &App, d: &Doc, look: &Look, source: &str, object: &Object, key: &Key) -> (Option<Focus>, Arc<str>) {
    let (va, way) = origin(d, look, &object.at);
    let yours = commit::read(app, d.id).filter(|y| **y.source() == *source).unwrap_or_else(|| Arc::new(Yours::read(source, &amend::others(&d.know.types), d.know.types.ptr())));
    let types = yours.types();
    let memory = app.debug.memory().filter(|_| d.live.is_some());
    let read = |va: u64| {
        let (mut b, n) = ([0; 8], types.ptr() as usize);
        (memory.as_ref()?.read(va, &mut b[..n]) == n).then(|| u64::from_le_bytes(b))
    };
    let widths = |k: &str| app.classes.pane.widths.get(&Key(k.into())).copied();
    let found = Finder { yours: &yours, types, widths: &widths, read: &read }.find(&key.0, object, va, way);
    (found, yours.source().clone())
}

/// Where an object is, and how that is written to be found again: the way there if it needs no registers,
/// else the address.
fn origin(d: &Doc, look: &Look, at: &str) -> (Option<u64>, String) {
    let asking = Asking::new(d, look);
    let Ok(ask) = asking.read(at) else { return (None, String::new()) };
    let va = if let Ok(Value::Number { v, .. }) = asking.value(&ask) { u64::try_from(v).ok() } else { None };
    let way = if session::lasts(&asking, &ask) { format!("({at})") } else { va.map_or(String::new(), |va| format!("0x{va:X}")) };
    (va, way)
}

// ------------------------------------------------------------ asking

/// Ask it of the focused field.
pub(super) fn ask(app: &mut App, ctx: &Context, write: bool) {
    let made = begin(app, write).and_then(|(a, touch)| touch.map_or(Ok(()), |b| protect(app, b)).map(|()| a));
    match made {
        Ok(a) => {
            app.classes.pane.who = Some(a);
            tend(app, ctx);
        }
        Err(why) => app.say(ctx, why, true),
    }
}

/// Protecting pages slows the program down, so that is the user's to decide, and his from then on. One that
/// he has there already is never changed for it.
fn protect(app: &mut App, b: Breakpoint) -> Result<(), String> {
    if let Some((id, old)) = session::would_replace(app, &b) {
        let error = app.debug.view().and_then(|v| v.breakpoints.iter().find(|b| b.id == id).map(|b| b.error.clone())).unwrap_or_default();
        return Err(match () {
            _ if !old.enabled => "Your breakpoint for it is turned off. Turn it on first".into(),
            _ if old.once => "Your breakpoint for it goes after one time. Let it stay first".into(),
            _ if error.is_empty() => "Your breakpoint for it is not in place yet".into(),
            _ => format!("Your breakpoint for it does not work. {error}"),
        });
    }
    session::put(app, vec![b]);
    Ok(())
}

/// The question, and a breakpoint that the user has to say yes to if there is no other way.
fn begin(app: &App, write: bool) -> Result<(Asked, Option<Breakpoint>), String> {
    // It takes breakpoints, and those only the debugger has.
    if super::only_looks(app) {
        return Err(NEEDS.into());
    }
    // The program is asked, which has a file at another address than the file itself.
    let (d, f, (key, read)) = sought(app, |_| app.debug.look())?;
    let view = app.debug.view().filter(|v| v.debugged()).ok_or("Start the program first")?;
    let va = f.va.ok_or("It is nowhere in memory now")?;
    if f.at.len == 0 {
        return Err("There are no bytes to watch".into());
    }
    let j = app.debug.look().journal;
    let field = Watched { va, len: f.at.len, base: f.base.unwrap_or(va), way: Some(f.way).filter(|w| w.contains('[')), ty: f.ty };
    let mut a = Asked {
        class: f.class,
        at: f.at,
        write,
        doc: d.id,
        object: f.object,
        pid: view.pid,
        key,
        read,
        run: j.run,
        from: j.rows().next_back().map_or(0, |e| e.seq + 1),
        dropped: j.dropped,
        points: points(&view, &field, write),
        field,
        ranges: vec![],
        rows: vec![],
        last: None,
        least: false,
        stops: false,
        moved: None,
        looked: None,
        wish: None,
    };
    let touch = a.settle(&view)?;
    Ok((a, touch))
}

/// The breakpoints that a field takes. More than there are registers for are one, which protects its pages.
fn points(view: &State, f: &Watched, write: bool) -> Vec<Point> {
    let Some(pieces) = session::pieces(f.va, f.len as u64) else {
        return vec![Point { place: view.place(f.va), trigger: Trigger::Touch { write, len: f.len }, by: 0, len: f.len as u64, state: Put::No }];
    };
    let one = |(by, n): (u64, u8)| {
        let place = match &f.way {
            Some(way) if by == 0 => Place::Path(way.clone()),
            Some(way) => Place::Path(format!("({way}) + 0x{by:X}")),
            None => view.place(f.va + by),
        };
        Point { place, trigger: if write { Trigger::Write(n) } else { Trigger::ReadWrite(n) }, by, len: n as u64, state: Put::No }
    };
    pieces.into_iter().map(one).collect()
}

/// Where a breakpoint is.
fn address(view: &State, b: &Armed) -> Option<u64> {
    b.address.or_else(|| view.address(&b.spec.place))
}

/// Whether one of the user's tells all that this one would. An access is told before the condition is asked.
fn covers(view: &State, b: &Armed, va: u64, len: u64, write: bool) -> bool {
    let bytes = match b.spec.trigger {
        Trigger::Write(n) if write => n as u64,
        Trigger::ReadWrite(n) => n as u64,
        Trigger::Touch { write: only, len } if write || !only => len as u64,
        _ => return false,
    };
    let always = b.spec.enabled && !b.spec.quiet && !b.spec.once && b.error.is_empty();
    always && address(view, b).is_some_and(|at| at <= va && va + len <= at + bytes)
}

/// How many breakpoints tell of an access to exactly these bytes, and how many more may do.
fn tellers(view: &State, at: u64, size: u8, write: bool) -> (usize, usize) {
    let (mut sure, mut more) = (0, 0);
    for b in view.breakpoints.iter().filter(|b| b.spec.enabled) {
        let Some(place) = address(view, b) else { continue };
        match b.spec.trigger {
            Trigger::Write(n) | Trigger::ReadWrite(n) if (place, n) == (at, size) && (write || matches!(b.spec.trigger, Trigger::ReadWrite(_))) => {
                // With a mistake in its condition it still watches, and without a register it does not.
                *if b.error.is_empty() { &mut sure } else { &mut more } += 1;
            }
            // Protected pages tell what the instruction used, once for all of them.
            Trigger::Touch { write: only, len } if (write || !only) && at < place + len as u64 && place < at + size as u64 => more = more.max(1),
            _ => {}
        }
    }
    (sure.max(1), more)
}

/// Whether the registers that the user has left are enough.
fn room(view: &State, need: usize) -> Result<(), String> {
    // Those of the question before go with it.
    let others: Vec<Armed> = view.breakpoints.iter().filter(|b| !b.spec.quiet).cloned().collect();
    let free = REGISTERS.saturating_sub(others.iter().filter(|b| b.spec.enabled && b.spec.trigger.slot().is_some()).count());
    if need > 0 {
        lists::free_register(&others)?;
    }
    if free < need {
        return Err(format!("This takes {need} hardware breakpoints, and only {free} of the {REGISTERS} {} free", if free == 1 { "is" } else { "are" }));
    }
    Ok(())
}

impl Asked {
    fn theirs<'a>(&self, view: &'a State, p: &Point) -> Option<&'a Armed> {
        view.breakpoints.iter().find(|b| covers(view, b, self.field.va + p.by, p.len, self.write))
    }

    /// Whether there is room for all that has yet to be set. Returns what has to be asked for.
    fn settle(&mut self, view: &State) -> Result<Option<Breakpoint>, String> {
        let need: Vec<usize> = (0..self.points.len()).filter(|i| self.theirs(view, &self.points[*i]).is_none()).collect();
        if let [i] = need[..]
            && matches!(self.points[i].trigger, Trigger::Touch { .. })
        {
            self.points[i].state = Put::Theirs;
            let p = &self.points[i];
            return Ok(Some(Breakpoint { trigger: p.trigger, then: Then::Log, ..Breakpoint::at(p.place.clone()) }));
        }
        room(view, need.len()).map(|()| None)
    }

    /// Watch nothing until the user asks for it again. Half of a field would tell half of the truth.
    fn give_up(&mut self) {
        self.points.iter_mut().filter(|p| p.state != Put::Covered).for_each(|p| p.state = Put::Gone);
    }

    /// Go on with another place, keeping what was counted. What was done there before has been missed.
    fn again(&mut self, view: &State, look: &Look, d: &Doc) -> Result<Option<Breakpoint>, String> {
        if let Some(va) = self.now(look, d) {
            self.field.base = self.field.base.wrapping_add(va.wrapping_sub(self.field.va));
            self.field.va = va;
        }
        (self.points, self.moved, self.least) = (points(view, &self.field, self.write), None, true);
        self.settle(view)
    }

    /// Where the field is now, by the way that leads to it.
    fn now(&self, look: &Look, d: &Doc) -> Option<u64> {
        let asking = Asking::new(d, look);
        match asking.value(&asking.read(self.field.way.as_ref()?).ok()?) {
            Ok(Value::Number { v, .. }) => u64::try_from(v).ok().filter(|v| *v >= 0x1_0000),
            _ => None,
        }
    }

    /// Compare what is watched with where the field is. The engine finds a way again only when it stops.
    fn follow(&mut self, view: &State, look: &Look, d: &Doc) {
        if self.field.way.is_none() || self.looked.is_some_and(|(stop, t)| stop == view.stop && t.elapsed() < LOOK) {
            return;
        }
        self.looked = Some((view.stop, Instant::now()));
        let watched = self.points.first().and_then(|p| if let Put::There(id) = p.state { view.breakpoints.iter().find(|b| b.id == id)?.address } else { None });
        if let Some(at) = watched {
            // At a stop it has moved with the object, which was somewhere else for a while by then.
            self.least |= at != self.field.va;
            self.field.base = self.field.base.wrapping_add(at.wrapping_sub(self.field.va));
            self.field.va = at;
        }
        self.moved = self.now(look, d).filter(|va| *va != self.field.va);
        self.least |= self.moved.is_some();
    }

    /// Follow what the class and the field are called by now. It is still the same bytes that are watched.
    fn reread(&mut self, app: &App, d: &Doc) {
        let Some(p) = home(app, self.doc).and_then(|h| app.project_at(&h)) else { return };
        // Two of them may begin at the same place.
        let here = |o: &&Object| o.at == self.object;
        let Some(o) = p.objects.iter().find(|o| here(o) && o.ty == self.read.0).or_else(|| p.objects.iter().find(here)) else { return };
        if self.read.0 == o.ty && *self.read.1 == *p.source && self.read.2 == d.revision {
            return;
        }
        let (found, source) = row(app, d, &app.debug.look(), &p.source, o, &self.key);
        self.read = (o.ty.clone(), source, d.revision);
        let found = found.filter(|f| f.at.offset == self.at.offset);
        // A field of another size is another one, and what has no class has no name either.
        let same = found.as_ref().filter(|f| f.at.len == self.at.len);
        self.at.name = same.map_or(String::new(), |f| f.at.name.clone());
        if let Some(f) = same {
            self.field.ty = f.ty.clone();
        }
        self.class = found.map_or(String::new(), |f| f.class);
    }

    /// Whether this is told of the same time that an instruction ran as what was told last, and whether that
    /// is certain. A loop that goes through the parts of a field looks much the same.
    fn again_told(&self, view: &State, thread: u32, at: Spot, new: &Told) -> Option<bool> {
        let last = self.last.as_ref().filter(|l| l.thread == thread && l.at == at)?;
        let same: Vec<&Told> = last.told.iter().filter(|t| (t.address, t.size) == (new.address, new.size)).collect();
        if let Some(t) = same.first() {
            let (sure, more) = tellers(view, new.address, new.size, new.write || t.write);
            return (t.new == new.new && same.len() < sure + more).then_some(more == 0);
        }
        match (last.told[0].base, new.base) {
            (Some(a), Some(b)) => (a == b).then_some(true),
            _ => Some(false),
        }
    }

    /// Count what the program has told since.
    fn count(&mut self, view: &State, j: &Journal) {
        self.least |= j.dropped > self.dropped;
        for e in j.since(self.from) {
            self.from = e.seq + 1;
            let What::Access { write, size, address, base, old, new, writer, .. } = e.what else {
                // A breakpoint may write its log between two that tell of the same.
                if !matches!(e.what, What::Logged { .. }) {
                    self.last = None;
                }
                continue;
            };
            if self.write && !write || !self.ranges.iter().any(|(at, len)| address < at + len && *at < address.saturating_add(size as u64)) {
                continue;
            }
            self.least |= e.at_least;
            let row = self.rows.iter().position(|r| r.at == e.at);
            let told = Told { address, size, write, new, base: base.map(|(r, by)| (r, address.wrapping_sub(by as u64))) };
            if e.times <= 1
                && let Some(sure) = self.again_told(view, e.thread, e.at, &told)
            {
                self.least |= !sure;
                if let Some(r) = row.map(|i| &mut self.rows[i]) {
                    (r.old, r.base) = (r.old.or(old), r.base.or(base));
                }
                self.last.iter_mut().for_each(|l| l.told.push(told.clone()));
                continue;
            }
            self.last = Some(Ran { thread: e.thread, at: e.at, told: vec![told] });
            let new = Seen { at: e.at, times: e.times.max(1) as u64, old, new, address, size, base, writer };
            match row {
                Some(i) => self.rows[i] = Seen { times: self.rows[i].times + new.times, base: new.base.or(self.rows[i].base), ..new },
                None if self.rows.len() < ROWS => self.rows.push(new),
                None => self.least = true,
            }
        }
    }
}

/// Whether somebody has made another breakpoint of a quiet one, which was `was`.
fn changed(b: &Breakpoint) -> bool {
    let plain = Breakpoint { quiet: true, then: Then::Log, trigger: b.trigger, lowered: b.lowered.clone(), ..Breakpoint::at(b.place.clone()) };
    *b != plain || b.trigger.slot().is_none()
}

/// Numbers of breakpoints that were taken away or given to the user. The program tells of it only later.
/// They begin again with every session, even with the same process.
#[derive(Clone, PartialEq, Default)]
struct Sent {
    session: (u32, u32),
    ids: HashSet<u32>,
}

/// Once a frame: set what an open question needs, and take away what none needs any more.
pub(super) fn tend(app: &mut App, ctx: &Context) {
    guess::tend(app, ctx);
    let mut asked = app.classes.pane.who.take();
    let view = app.debug.view().filter(|v| v.debugged());
    let Some(view) = view else { return };
    let id = Id::unique("classes-quiet");
    let session = (view.pid, app.debug.look().journal.run);
    let known = ctx.data(|d| d.get_temp::<Sent>(id));
    let mut sent = known.clone().filter(|s| s.session == session).unwrap_or(Sent { session, ids: HashSet::new() });
    sent.ids.retain(|id| view.breakpoints.iter().any(|b| b.id == *id));
    if asked.is_none() && !view.breakpoints.iter().any(|b| b.spec.quiet) {
        return;
    }
    // What the user has changed is his.
    let mut out = vec![];
    for b in view.breakpoints.iter().filter(|b| b.spec.quiet && changed(&b.spec)) {
        if sent.ids.insert(b.id) {
            out.push(Command::ChangeBreakpoint(b.id, Breakpoint { quiet: false, ..b.spec.clone() }));
        }
    }
    let mut ask_for = None;
    let mut trouble = None;
    if !asked.as_ref().is_some_and(|a| a.wish != Some(Wish::Close) && (a.pid, a.run) == session && open(app, a)) {
        asked = None;
    }
    if let Some((a, d)) = asked.as_mut().and_then(|a| app.docs.iter().find(|d| d.id == a.doc).map(|d| (a, d))) {
        let look = app.debug.look();
        if a.wish.take() == Some(Wish::Again) {
            // A way is followed when a breakpoint is set, so those that are there make room for new ones.
            for b in view.breakpoints.iter().filter(|b| b.spec.quiet) {
                if sent.ids.insert(b.id) {
                    out.push(Command::RemoveBreakpoint(b.id));
                }
            }
            match a.again(&view, &look, d) {
                Ok(touch) => ask_for = touch,
                Err(why) => {
                    a.give_up();
                    trouble = Some(why);
                }
            }
        }
        a.reread(app, d);
        a.stops = false;
        let mut wait = vec![];
        for i in 0..a.points.len() {
            let theirs = a.theirs(&view, &a.points[i]);
            if let Some(b) = theirs {
                a.stops |= b.spec.then == Then::Stop && b.spec.condition.trim().is_empty();
                a.ranges.extend(address(&view, b).map(|_| (a.field.va + a.points[i].by, a.points[i].len)));
            }
            let there = theirs.is_some();
            let p = &mut a.points[i];
            let own = view.breakpoints.iter().find(|b| b.spec.quiet && !sent.ids.contains(&b.id) && b.spec.place == p.place && b.spec.trigger == p.trigger);
            match (own, p.state) {
                (_, Put::Theirs) => {}
                // This leaves the quiet one to be taken away below.
                _ if there => p.state = Put::Covered,
                (_, Put::Gone) => {}
                (Some(b), _) => {
                    p.state = Put::There(b.id);
                    a.ranges.extend(b.address.map(|at| (at, p.len)));
                }
                (None, Put::There(_)) => p.state = Put::Gone,
                (None, Put::No | Put::Covered) => {
                    // The user's has gone, and until there is another one nothing is seen.
                    a.least |= p.state == Put::Covered && look.phase == Phase::Running;
                    p.state = Put::No;
                    wait.push(i);
                }
                (None, Put::Sent) => {}
            }
        }
        let need = a.points.iter().filter(|p| p.state != Put::Covered).count();
        if wait.iter().any(|i| matches!(a.points[*i].trigger, Trigger::Touch { .. })) {
            // Only the user protects pages, so he is offered to.
            a.give_up();
        } else if let Err(why) = room(&view, if wait.is_empty() { 0 } else { need }) {
            a.give_up();
            trouble = trouble.or(Some(why));
        } else {
            for i in wait {
                let p = &mut a.points[i];
                out.push(Command::AddBreakpoint(Breakpoint { quiet: true, trigger: p.trigger, then: Then::Log, ..Breakpoint::at(p.place.clone()) }));
                p.state = Put::Sent;
            }
        }
        a.ranges.sort_unstable();
        a.ranges.dedup();
        a.count(&view, look.journal);
        a.follow(&view, &look, d);
        if look.phase == Phase::Running && a.field.way.is_some() {
            ctx.request_repaint_after(LOOK);
        }
    }
    for b in view.breakpoints.iter().filter(|b| b.spec.quiet) {
        let needed = asked.as_ref().is_some_and(|a| a.points.iter().any(|p| p.state == Put::There(b.id)));
        if !needed && sent.ids.insert(b.id) {
            out.push(Command::RemoveBreakpoint(b.id));
        }
    }
    if known.as_ref() != Some(&sent) {
        ctx.data_mut(|d| d.insert_temp(id, sent));
    }
    app.classes.pane.who = asked;
    // First what is taken away, since there are only so many registers.
    out.sort_by_key(|c| matches!(c, Command::AddBreakpoint(_)));
    out.into_iter().for_each(|c| app.send(c));
    if let Some(b) = ask_for
        && let Err(why) = protect(app, b)
    {
        app.classes.pane.who.iter_mut().for_each(Asked::give_up);
        trouble = Some(why);
    }
    if let Some(why) = trouble {
        app.say(ctx, why, true);
    }
}

/// Whether the pane and the object that it was asked in are still there.
fn open(app: &App, a: &Asked) -> bool {
    let objects = || home(app, a.doc).and_then(|h| Some(app.project_at(&h)?.objects.iter().any(|o| o.at == a.object)));
    // Behind another tab it still counts. Closed, it only keeps its place.
    app.panes.layout().pane(View::Classes.id()).is_some_and(|p| p.stay == Stay::Here) && objects().unwrap_or(false)
}

// ------------------------------------------------------------ the strip

const ROW: f32 = 22.0;
const HEAD: f32 = 30.0;
const LOW: f32 = 24.0;

/// The strip below the class: who does it, or else what was found by `work_out`. It takes the bottom of
/// `rect`, which is all the room there is below the head of the pane, and returns how much of it.
pub fn strip(ui: &mut Ui, rect: Rect, s: &mut Pane, look: &Look, doc: &Doc, actions: &mut Vec<Action>) -> f32 {
    let found = guess::preview(ui, rect, &mut s.hints, actions);
    if found > 0.0 {
        return found;
    }
    let Some(a) = s.who.as_mut().filter(|a| a.doc == doc.id) else { return 0.0 };
    let Some(view) = look.now else { return 0.0 };
    let says = a.says(view, look);
    let offer = a.offer(doc, look);
    // A pane beside the bytes is narrow, and a sentence that is cut says little.
    let says = says.map(|(text, more, color)| (ui.painter().layout(text, theme::ui(12.0), color, rect.width() - 2.0 * PAD), more));
    let said = says.as_ref().map_or(0.0, |s| s.0.size().y.max(LOW - 8.0) + 8.0);
    let whole = HEAD + said + if offer.is_some() { LOW } else { 0.0 } + a.rows.len().min(6) as f32 * ROW + 6.0;
    let rect = rect.with_min_y((rect.bottom() - whole).max(rect.top()));
    let mut u = child(ui, rect, rect.intersect(ui.clip_rect()), "class-who");
    let ui = &mut u;
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, LINE()));
    let y = rect.top() + HEAD / 2.0;
    let mut close = child(ui, Rect::from_center_size(pos2(rect.right() - PAD - 8.0, y), vec2(22.0, 22.0)), rect, "class-who-close");
    if icon_button(&mut close, ph::X, "Close, and watch it no longer", 22.0).clicked() {
        a.wish = Some(Wish::Close);
        ui.ctx().request_repaint();
    }
    let name = if a.at.name.is_empty() { format!("+{:X}", a.at.offset) } else { a.at.name.clone() };
    let title = format!("Who {} {name}", if a.write { "writes" } else { "uses" });
    let watched = a.points.first().and_then(|p| if let Put::There(id) = p.state { view.breakpoints.iter().find(|b| b.id == id)?.address } else { None }).unwrap_or(a.field.va);
    let gone = a.points.iter().any(|p| p.state == Put::Gone);
    let edge = rect.right() - PAD - 26.0;
    let edge = if gone { edge } else { text_right(ui, pos2(edge, y), &format!("at {watched:X}"), mono(11.0), FAINT()) };
    let x = text_at(ui, pos2(rect.left() + PAD, y), &title, medium(12.5), TEXT(), edge - rect.left() - PAD - 8.0);
    let total: u64 = a.rows.iter().map(|r| r.times).sum();
    let r = Rect::from_x_y_ranges(rect.left() + PAD..=x, y - 8.0..=y + 8.0);
    ui.interact(r, ui.scope_id().with("title"), Sense::hover()).widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &title));
    // A number that is cut is a wrong one, and the rows have theirs.
    let times = ui.painter().layout_no_wrap(a.times(total), theme::ui(12.0), FAINT());
    if total > 0 && x + 18.0 + times.size().x < edge {
        ui.painter().galley(Align2::LEFT_CENTER.anchor_size(pos2(x + 10.0, y), times.size()).min, times, FAINT());
    }
    let mut top = rect.top() + HEAD;
    if let Some((text, more)) = says {
        let r = Align2::LEFT_CENTER.anchor_size(pos2(rect.left() + PAD, top + said / 2.0), text.size());
        let (words, end) = (text.text().to_string(), text.rows.last().map_or(r.right(), |l| r.left() + l.rect().right()));
        ui.interact(r, ui.scope_id().with("says"), Sense::hover()).widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &words));
        ui.painter().galley(r.min, text, TEXT());
        if let Some((label, does)) = more
            && link(ui, pos2(end + 10.0, r.bottom() - 8.0), label, "", rect.right() - PAD)
        {
            match does {
                Does::Again => a.wish = Some(Wish::Again),
                Does::Run => actions.push(Action::Run(Cmd::DebugRun)),
            }
            ui.ctx().request_repaint();
        }
        top += said;
    }
    if let Some((text, i)) = offer {
        if link(ui, pos2(rect.left() + PAD, top + LOW / 2.0), &text, "Say so, and the code there names its fields", rect.right() - PAD) {
            actions.extend(a.holds(doc, look, i));
        }
        top += LOW;
    }
    a.list(ui, rect.with_min_y(top), look, doc, actions);
    rect.height()
}

enum Does {
    Again,
    Run,
}

/// Something in a line of text that can be clicked.
fn link(ui: &Ui, left: egui::Pos2, label: &str, tip: &str, end: f32) -> bool {
    let g = galley(ui, label, theme::ui(12.0), LINK(), (end - left.x).max(0.0));
    let r = Align2::LEFT_CENTER.anchor_size(left, g.size());
    let id = ui.scope_id().with(("link", label));
    let resp: Response = ui.interact(r.expand2(vec2(3.0, 4.0)), id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Link, true, label));
    // Not every theme has a colour for what can be clicked.
    let on = anim::toggle(ui.ctx(), id.with("on"), resp.hovered() || resp.has_focus(), 0.12);
    ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, mix(FAINT(), LINK(), on)));
    ui.painter().galley(r.min, g, LINK());
    let clicked = resp.clicked();
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
    clicked
}

fn register(r: u8, wide: bool) -> String {
    format!("{:?}", if wide { Register::RAX } else { Register::EAX } + r as u32).to_lowercase()
}

impl Asked {
    fn times(&self, n: u64) -> String {
        format!("{}{}", if self.least { "at least " } else { "" }, plural(n, "time", "times"))
    }

    /// The one thing there is to say, and what can be done about it.
    fn says(&self, view: &State, look: &Look) -> Option<(String, Option<(&'static str, Does)>, egui::Color32)> {
        let armed = |p: &Point| if let Put::There(id) = p.state { view.breakpoints.iter().find(|b| b.id == id) } else { None };
        if let Some(b) = self.points.iter().filter_map(armed).find(|b| !b.error.is_empty()) {
            return Some((b.error.clone(), None, WARN()));
        }
        if self.moved.is_some() {
            return Some(("It watches the old place".into(), Some(("Watch the new place", Does::Again)), WARN()));
        }
        if self.points.iter().any(|p| matches!(p.state, Put::Gone | Put::Theirs) && self.theirs(view, p).is_none()) {
            return Some(("Nothing watches it now".into(), Some(("Watch it", Does::Again)), WARN()));
        }
        if self.stops {
            let how = if self.write { "changes" } else { "is used" };
            return Some((format!("The program stops each time, because you stop when it {how}"), None, DIM()));
        }
        let run = (look.phase == Phase::Stopped).then_some(("Let the program run", Does::Run));
        // After a time in which nothing watched it, nobody can say more than this.
        let text = match (self.least, self.write) {
            (false, true) => "Nothing has written it yet",
            (false, false) => "Nothing has used it yet",
            (true, true) => "Nothing was seen writing it yet",
            (true, false) => "Nothing was seen using it yet",
        };
        self.rows.is_empty().then(|| (text.into(), run, DIM()))
    }

    /// The first who has the object in a register that nobody has said anything about: how that would be
    /// said, and which row it is.
    fn offer(&self, d: &Doc, look: &Look) -> Option<(String, usize)> {
        let image = d.image.as_ref().filter(|i| i.arch.is_x86() && struct_of(&d.know.types, &Type::Named(self.class.as_str().into())).is_some())?;
        self.rows.iter().enumerate().find_map(|(i, r)| {
            let (reg, _) = r.base.filter(|(_, by)| r.address.wrapping_sub(*by as u64) == self.field.base && r.writer == Writer::Known)?;
            let ip = r.at.address(&look.journal.modules);
            let (_, function) = image.named_before(ip).filter(|_| d.know.held(ip, reg).is_none())?;
            let a = if self.class.starts_with(['A', 'E', 'I', 'O', 'a', 'e', 'i', 'o']) { "an" } else { "a" };
            Some((format!("{} is {a} {} in {function}", register(reg, image.arch.ptr_size() == 8), self.class), i))
        })
    }

    /// Say it, for as far as the pointer is certainly the same one.
    fn holds(&self, d: &Doc, look: &Look, row: usize) -> Vec<Action> {
        let known = struct_of(&d.know.types, &Type::Named(self.class.as_str().into())).is_some();
        let Some((image, (reg, _))) = d.image.as_ref().filter(|_| known).zip(self.rows.get(row).and_then(|r| r.base)) else { return vec![] };
        let ip = self.rows[row].at.address(&look.journal.modules);
        let (touches, held) = shape::around(&d.buffer.snapshot(), image, ip, reg);
        let certain = shape::certain(&touches, &held);
        let mut out: Vec<Action> = held.into_iter().filter(|((f, _), _)| certain.contains(f)).map(|((function, register), at)| {
            // What was said about other places of it stays.
            let mut all = d.know.holds.get(&(function, register)).cloned().unwrap_or_default();
            all.retain(|(r, _)| !at.iter().any(|p| p.start < r.end && r.start < p.end));
            all.extend(at.into_iter().map(|p| (p, self.class.clone())));
            all.sort_by_key(|(r, _)| r.start);
            Action::SetHolds { function, register, at: all }
        }).collect();
        if out.is_empty() {
            out.push(Action::Error("Where else the register has it cannot be told".into()));
        }
        out
    }

    /// A value as the field shows it, if all of it was accessed.
    fn value(&self, types: &Types, r: &Seen, v: u64) -> String {
        let whole = r.size as u32 == self.field.len && self.ranges.iter().any(|x| x.0 == r.address);
        let known = match types.strip(&self.field.ty) {
            Type::Prim(Prim::Float(4)) => Some(f32::from_bits(v as u32).to_string()),
            Type::Prim(Prim::Float(8)) => Some(f64::from_bits(v).to_string()),
            ty => types::spelled(types, ty, v),
        };
        known.filter(|_| whole).unwrap_or_else(|| format!("0x{v:X}"))
    }

    fn list(&self, ui: &mut Ui, rect: Rect, look: &Look, d: &Doc, actions: &mut Vec<Action>) {
        if self.rows.is_empty() {
            return;
        }
        let mut order: Vec<&Seen> = self.rows.iter().collect();
        order.sort_by_key(|r| std::cmp::Reverse(r.times));
        let mut u = child(ui, rect, rect.intersect(ui.clip_rect()), "class-who-rows");
        ScrollArea::vertical().auto_shrink(false).show_rows(&mut u, ROW, order.len(), |ui, range| {
            for r in range.map(|i| order[i]) {
                let (q, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let va = r.at.address(&look.journal.modules);
                let name: Cow<str> = d.image.as_ref().and_then(|i| i.locate(va)).map_or_else(|| r.at.text(&look.journal.modules).into(), Cow::from);
                let code = d.live.as_ref().and_then(|l| l.layout.offset(va)).and_then(|at| d.insn_at(at)).map_or(String::new(), |i| i.text());
                let times = self.times(r.times);
                let id = ui.scope_id().with((r.at.module, r.at.offset));
                let resp = cell(ui, q, id, false, format!("{name} {times}"));
                let y = q.center().y;
                let edge = text_right(ui, pos2(q.right() - PAD, y), &times, theme::ui(12.0), DIM()) - 12.0;
                let is = self.value(&d.know.types, r, r.new);
                let value = match r.old.filter(|old| *old != r.new).map(|old| self.value(&d.know.types, r, old)) {
                    Some(was) => format!("{was} → {is}"),
                    None => is,
                };
                let edge = if q.width() > 300.0 { text_right(ui, pos2(edge, y), &value, mono(11.5), MOVED()) - 12.0 } else { edge };
                let left = q.left() + PAD;
                let room = (edge - left).max(0.0);
                let x = text_at(ui, pos2(left, y), &name, mono(11.5), NAME(), if room > 260.0 { room * 0.5 } else { room });
                if room > 260.0 {
                    let x = x.max(left + q.width() * 0.24) + 12.0;
                    text_at(ui, pos2(x, y), &code, mono(11.5), DIM(), (edge - x).max(0.0));
                }
                let doubt = match r.writer {
                    Writer::Known => "",
                    Writer::JustBefore => "\nIt may be the instruction before this one",
                    Writer::Outside => "\nIt was found changed afterwards, such as by Windows",
                };
                let resp = resp.on_hover_text(format!("{va:X}  {code}\n{value}{doubt}"));
                if resp.clicked() || takes(ui, id, egui::Key::Enter) {
                    actions.push(Action::GotoSpot(r.at, None));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::re::types::win32;

    const SOURCE: &str = "struct Item { int kind; int count; };\nstruct Boss { void *table; int rage; };\nstruct Player {\n    void *table;\n    struct { float x; float y; } pos;\n    Boss *target;\n    BYTE unknown_18[0x10];\n    Item bag[4];\n    union { int whole; float part; } either;\n    struct { int a; int b; } slots[3];\n    Boss own;\n};\n";

    /// Keys as the rows spell them.
    #[test]
    fn a_row_is_found_by_its_key() {
        let types = Types { libs: vec![win32::lib(8)], ..Default::default() };
        let yours = Yours::read(SOURCE, &types, 8);
        assert!(yours.problems().is_empty(), "{:?}", yours.problems());
        let read = |va| [(0x1010, 0x5000)].into_iter().find(|x| x.0 == va).map(|x| x.1);
        let widths = |k: &str| (k == "20").then_some(4);
        let of = |ty: &str, key: &str| {
            let o = Object { at: "[game.exe+10]".into(), ty: ty.into(), ..Default::default() };
            let f = Finder { yours: &yours, types: yours.types(), widths: &widths, read: &read }.find(key, &o, Some(0x1000), "([game.exe+10])".into())?;
            Some((f.class, f.at.offset, f.at.len, f.at.name, f.va, f.way))
        };
        let made = |ty: &str, key: &str| {
            let o = Object { at: "[game.exe+10]".into(), ty: ty.into(), ..Default::default() };
            Finder { yours: &yours, types: yours.types(), widths: &widths, read: &read }.find(key, &o, Some(0x1000), "([game.exe+10])".into())?.made
        };
        let row = |class: &str, offset, len, name: &str, va, way: &str| Some((class.to_string(), offset, len, name.to_string(), Some(va), way.replace('@', "([game.exe+10])")));
        assert_eq!(of("Player", "0>"), row("Player", 0, 8, "table", 0x1000, "@ + 0x0"));
        assert_eq!(of("Player", "8/4"), row("Player", 0xC, 4, "pos.y", 0x100C, "@ + 0x8 + 0x4"));
        assert_eq!(of("Player", "10>"), row("Player", 0x10, 8, "target", 0x1010, "@ + 0x10"));
        assert_eq!(of("Player", "10>/8"), row("Boss", 8, 4, "rage", 0x5008, "[@ + 0x10] + 0x8"));
        assert_eq!(of("Player", "10>/=/8"), row("Boss", 8, 4, "rage", 0x5008, "[@ + 0x10] + 0x8"));
        assert_eq!(of("Player", "18"), row("Player", 0x18, 8, "", 0x1018, "@ + 0x18"));
        assert_eq!(of("Player", "20"), row("Player", 0x20, 4, "", 0x1020, "@ + 0x20"), "as wide as the user wants it");
        assert_eq!(of("Player", "24"), row("Player", 0x24, 4, "", 0x1024, "@ + 0x24"));
        assert_eq!(of("Player", "28/[2]/4"), row("Item", 4, 4, "count", 0x103C, "@ + 0x28 + 0x10 + 0x4"));
        assert_eq!(of("Player", "48/0:part"), row("Player", 0x48, 4, "either.part", 0x1048, "@ + 0x48 + 0x0"));
        assert_eq!(of("Player", "4C/[1]/4"), row("Player", 0x50, 4, "slots.b", 0x1058, "@ + 0x4C + 0x8 + 0x4"));
        assert_eq!(of("Player", "68/8"), row("Boss", 8, 4, "rage", 0x1070, "@ + 0x68 + 0x8"));
        // Nobody has named what the object is.
        assert_eq!(of("", "10"), row("", 0x10, 8, "", 0x1010, "@ + 0x10"));
        assert_eq!([of("Player", "10>/8/3"), of("Player", "zz"), of("Player", ""), of("Player", "0>/900"), of("Player", "700")].map(|f| f.is_some()), [true, false, false, true, false]);
        // A pointer that leads nowhere still says which field it is.
        let f = of("Player", "10>/8").unwrap();
        assert_eq!(f.4, Some(0x5008));
        // The type of an object is an expression. What is no class is shown as the only field of one.
        assert_eq!(of("struct Player", "8/4"), of("Player", "8/4"));
        assert_eq!(of("Item[2]", "0/[1]/4"), row("Item", 4, 4, "count", 0x100C, "@ + 0x8 + 0x4"));
        assert_eq!(of("Item[2]", "[1]/4"), of("Item[2]", "0/[1]/4"));
        assert_eq!(of("Item[2]", "0"), row("", 0, 16, "", 0x1000, "@"));
        assert_eq!(of("int[4]", "0/[3]"), row("", 0, 4, "", 0x100C, "@ + 0xC"));
        assert_eq!(of("Item *", "0>"), row("", 0, 8, "", 0x1000, "@"));
        assert_eq!([of("Monster", "0"), of("Item[2]", "4"), of("Item[0]", "0/[0]/4")], [const { None }; 3], "nothing is said to be somewhere that is not");
        // Bytes that have no class yet: whose class would be made of them.
        assert_eq!(made("", "10"), Some(For::Object("[game.exe+10]".into())));
        assert_eq!(made("Player", "10>/8"), None);
        assert_eq!(made("Player", "0>/8"), Some(For::Pointer { class: "Player".into(), at: At { offset: 0, len: 8, name: "table".into() } }));
        assert_eq!([made("Player", "18"), made("int[4]", "0/[3]")], [const { None }; 2]);
    }

    #[test]
    fn only_one_that_tells_everything_is_enough() {
        let view = State::default();
        let armed = |trigger, spec: fn(&mut Breakpoint)| {
            let mut b = Breakpoint { trigger, ..Breakpoint::at(Place::Address(0x1000)) };
            spec(&mut b);
            Armed { id: 1, spec: b, address: None, hits: 0, error: String::new() }
        };
        let plain = |t| armed(t, |_| {});
        let does = |b: &Armed, write| covers(&view, b, 0x1000, 4, write);
        assert_eq!([Trigger::Write(4), Trigger::ReadWrite(4), Trigger::Write(8), Trigger::Write(2), Trigger::Execute].map(|t| does(&plain(t), true)), [true, true, true, false, false]);
        assert_eq!([Trigger::Write(4), Trigger::ReadWrite(4), Trigger::Touch { write: true, len: 64 }, Trigger::Touch { write: false, len: 64 }].map(|t| does(&plain(t), false)), [false, true, false, true]);
        let limits: [fn(&mut Breakpoint); 3] = [|b| b.enabled = false, |b| b.quiet = true, |b| b.once = true];
        assert_eq!(limits.map(|f| does(&armed(Trigger::Write(4), f), true)), [false; 3]);
        assert!(does(&armed(Trigger::Write(4), |b| b.condition = "rax == 1".into()), true), "told before it is asked");
        assert!(!does(&Armed { error: "All four debug registers are in use".into(), ..plain(Trigger::Write(4)) }, true));
        assert!(!covers(&view, &plain(Trigger::Write(4)), 0x1002, 4, true));
    }
}
