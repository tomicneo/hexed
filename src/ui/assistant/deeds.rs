//! What each tool does. A call is first worked out as a [`Deed`]: which place it means, what is there now
//! and what will be, in hexed's own words. Only then somebody is asked, and only then it is done.
use super::{looks::{self, *}, places::*};
use crate::{
    ai::{Answer, permit::Area, tools::Tool},
    core::jobs::{self, Job, Token},
    dbg::{self, Breakpoint, Command, FirstStop, Launch, Place, Status, Then, Trigger, View},
    re::{
        assemble, call, disasm,
        know::Object,
        patch,
        source::amend::{self, At, Class, Expect, New, Op, Over, Piece, Refusal, What, Yours},
        types::{self, Prim, Type, Types},
    },
    ui::{
        app::App,
        classes::{self, Home, commit::{self, Touched}},
        debug::{self, Origin},
        dialogs::Dialog,
        doc::{Action, Bookmark, Doc},
        look::Look,
        panes::View as Pane,
        session, source,
    },
};
use eframe::egui::Context;
use serde_json::{Map, Value};
use std::{collections::{BTreeMap, HashMap}, hash::{Hash, Hasher}, ops::Range, path::PathBuf, sync::Arc, time::{Duration, Instant}};

/// Something to know about a deed before saying yes.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub label: &'static str,
    /// What is there now, if it goes.
    pub was: Option<String>,
    pub text: String,
}

/// Goes on until there is an answer. Called once a frame.
pub type Wait = Box<dyn FnMut(&mut App, &Context) -> Option<Answer>>;

pub enum Next {
    Done(Answer),
    Wait(Wait),
}

type Act = Box<dyn FnOnce(&mut App, &Context) -> Next>;

pub struct Deed {
    /// As in "Write 2 bytes at check+12".
    pub title: String,
    pub lines: Vec<Line>,
    /// Stands for all that would be done and that the lines may be too short for.
    pub exact: u64,
    pub act: Act,
}

impl Deed {
    fn new(title: impl Into<String>, act: impl FnOnce(&mut App, &Context) -> Next + 'static) -> Self {
        Self { title: title.into(), lines: vec![], exact: 0, act: Box::new(act) }
    }
    /// Told apart from another deed by this as well, however little of it is shown.
    fn exact(mut self, what: impl Hash) -> Self {
        let mut h = std::hash::DefaultHasher::new();
        what.hash(&mut h);
        self.exact = h.finish();
        self
    }
    /// Whether whoever agreed to this has agreed to the other one.
    pub fn is(&self, other: &Deed) -> bool {
        self.title == other.title && self.lines == other.lines && self.exact == other.exact
    }
    /// One that is over at once.
    fn now(title: impl Into<String>, act: impl FnOnce(&mut App, &Context) -> Result<String, String> + 'static) -> Self {
        Self::new(title, |app, ctx| Next::Done(act(app, ctx).into()))
    }
    fn line(mut self, label: &'static str, text: impl Into<String>) -> Self {
        self.lines.push(Line { label, was: None, text: text.into() });
        self
    }
    fn change(mut self, label: &'static str, was: impl Into<String>, text: impl Into<String>) -> Self {
        self.lines.push(Line { label, was: Some(was.into()), text: text.into() });
        self
    }
}

impl From<Result<String, String>> for Answer {
    fn from(r: Result<String, String>) -> Self {
        r.map_or_else(Answer::error, |t| Answer::ok(fit(t)))
    }
}

struct Args<'a>(&'a Map<String, Value>);

impl Args<'_> {
    fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name)?.as_str()
    }
    fn number(&self, name: &str) -> Option<u64> {
        self.0.get(name)?.as_u64()
    }
    fn flag(&self, name: &str) -> Option<bool> {
        self.0.get(name)?.as_bool()
    }
    fn count(&self, usual: u64, most: u64) -> usize {
        self.number("count").unwrap_or(usual).clamp(1, most) as usize
    }
    fn skip(&self) -> usize {
        self.number("skip").unwrap_or(0) as usize
    }
    fn time(&self) -> Duration {
        Duration::from_secs(self.number("seconds").unwrap_or(20).clamp(1, 600))
    }
    fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
}

// ---------------------------------------------------------------- Waiting

/// Look again in a while: what is waited for does not always wake the window.
fn again(ctx: &Context) {
    ctx.request_repaint_after(Duration::from_millis(50));
}

/// Wait for a slow answer.
fn job(ctx: &Context, work: impl FnOnce(&Token) -> Result<String, String> + Send + 'static) -> Next {
    let mut job = Some(Job::spawn(Doc::wake(ctx), work));
    Next::Wait(Box::new(move |_, _| match job.as_ref()?.poll() {
        jobs::Poll::Pending => None,
        jobs::Poll::Ready(r) => {
            job = None;
            Some(r.into())
        }
        jobs::Poll::Failed => Some(Answer::error("hexed could not finish this")),
    }))
}

/// Wait until something holds, but not for long, and then say how it is.
fn until(done: impl Fn(&App) -> bool + 'static, say: impl Fn(&App) -> Result<String, String> + 'static) -> Next {
    let late = Instant::now() + Duration::from_secs(3);
    Next::Wait(Box::new(move |app, ctx| {
        if done(app) || Instant::now() > late {
            return Some(say(app).into());
        }
        again(ctx);
        None
    }))
}

/// Which stop of which program the last one was.
#[derive(Clone)]
struct Mark {
    view: Option<Arc<View>>,
    /// Another program is on its way.
    fresh: bool,
    /// The last thing in the log.
    seq: u64,
}

impl Mark {
    fn of(app: &App) -> Self {
        Self { view: app.debug.view(), fresh: false, seq: app.debug.look().journal.rows().next_back().map_or(0, |e| e.seq) }
    }
    /// Why the debugger does nothing, if the program stands where it stood.
    fn refused(&self, app: &App) -> Option<String> {
        let (now, was) = (app.debug.view()?, self.view.as_ref()?);
        let look = app.debug.look();
        let why = look.journal.rows().rev().take_while(|e| e.seq > self.seq).find_map(|e| if let dbg::What::Remark(t) = &e.what { Some(t.clone()) } else { None });
        why.filter(|_| !self.fresh && now.stopped() && now.stop == was.stop)
    }
    /// The program stands still again, or is over.
    fn passed(&self, app: &App) -> bool {
        // What the rest of the window knows of as well.
        let Some(now) = app.debug.look().now.cloned() else { return false };
        if now.alive() && !now.stopped() {
            return false;
        }
        match &self.view {
            None => true,
            // The debugger has come to a program that was looked at.
            Some(was) if self.fresh && was.looks && !now.looks => true,
            Some(was) if self.fresh => !Arc::ptr_eq(was, &now) && (was.pid != now.pid || matches!(now.status, Status::Failed(_))),
            Some(was) => now.stop > was.stop || !now.alive() || now.pid != was.pid,
        }
    }
}

/// Wait for the next stop, and tell of it.
fn stop(mark: Mark, time: Duration) -> Next {
    let start = Instant::now();
    let mut there: Option<Instant> = None;
    Next::Wait(Box::new(move |app, ctx| {
        if there.is_some() || mark.passed(app) {
            // Names of new code take a moment.
            let since = *there.get_or_insert_with(Instant::now);
            let describing = memory(app).is_some_and(|i| app.docs[i].describing()) || memory(app).is_none() && app.debug.view().is_some_and(|v| v.alive());
            // And why it stopped is found out when the next frame is drawn.
            let told = !app.debug.view().is_some_and(|v| v.stopped()) || app.debug.explained() || since.elapsed() > Duration::from_millis(500);
            if (describing || !told) && since.elapsed() < Duration::from_secs(4) {
                again(ctx);
                return None;
            }
            return Some(Answer::ok(fit(situation(app, mark.fresh))));
        }
        if let Some(why) = mark.refused(app) {
            return Some(Answer::error(why));
        }
        // It is looked at as before.
        if let Some(why) = app.debug.refused.take_if(|_| mark.fresh) {
            return Some(Answer::error(format!("Could not attach. {why}")));
        }
        if start.elapsed() > time {
            let running = app.debug.view().is_some_and(|v| v.alive());
            return Some(if running { Answer::ok(format!("It still runs after {} seconds, and goes on running. Use `wait_for_stop` to wait longer, or `pause`", time.as_secs())) } else { Answer::error("Nothing happened") });
        }
        again(ctx);
        None
    }))
}

/// Something that lets the stopped program go on until the next stop.
fn runs(title: impl Into<String>, time: Duration, command: impl FnOnce() -> Command + 'static) -> Deed {
    Deed::new(title, move |app, _| {
        let mark = Mark::of(app);
        app.send(command());
        stop(mark, time)
    })
}

/// Steps one after the other, with the way they went.
fn steps(how: &'static str, count: usize, time: Duration) -> Deed {
    let title = match (how, count) {
        ("out", 1) => "Run until the function returns".into(),
        ("into", 1) => "Step into".into(),
        (_, 1) => "Step over".into(),
        ("out", n) => format!("Run until {n} functions have returned"),
        (h, n) => format!("Step {n} times{}", if h == "into" { ", into calls" } else { "" }),
    };
    let command = move || match how {
        "into" => Command::StepInto,
        "out" => Command::StepOut,
        _ => Command::StepOver,
    };
    if count == 1 {
        return runs(title, time, command);
    }
    let end = Instant::now() + time;
    Deed::new(title, move |app, _| {
        let mut mark = Mark::of(app);
        let (mut left, mut way) = (count, String::new());
        app.send(command());
        Next::Wait(Box::new(move |app, ctx| {
            let late = Instant::now() > end;
            if !mark.passed(app) {
                if late {
                    return Some(Answer::ok(format!("{way}The last step still runs. Use `wait_for_stop` or `pause`")));
                }
                again(ctx);
                return None;
            }
            left -= 1;
            let v = app.debug.view()?;
            let there = v.ip().and_then(|ip| locate(app, ip));
            if let Some(s) = &there {
                way += &format!("{}\n", listing(app, s, 1).lines().last().unwrap_or_default().trim_start_matches(['>', ' ', '*']));
            }
            let whole = matches!(v.status, Status::Stopped(dbg::Reason::Step));
            if left == 0 || !whole || late {
                return Some(Answer::ok(fit(format!("{} of {count} steps. Came to:\n{way}\n{}", count - left, situation(app, false)))));
            }
            mark = Mark::of(app);
            app.send(command());
            ctx.request_repaint();
            None
        }))
    })
}

// ---------------------------------------------------------------- Bytes

/// The bytes that a call wants to write at a place, and what they are.
fn wanted(app: &App, a: &Args, s: &Spot) -> Result<(Vec<u8>, String), String> {
    let (bytes_, text, code_) = (a.text("bytes"), a.text("text"), a.text("assembly"));
    if [bytes_, text, code_].iter().flatten().count() != 1 {
        return Err("Give exactly one of `bytes`, `text` and `assembly`".into());
    }
    if let Some(t) = bytes_ {
        let digits: String = t.replace("0x", " ").replace(",", " ").split_whitespace().map(|w| if w.len() % 2 == 1 { format!("0{w}") } else { w.into() }).collect();
        let b: Option<Vec<u8>> = digits.is_ascii().then(|| (0..digits.len()).step_by(2).map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok()).collect()).flatten();
        let b = b.filter(|b| !b.is_empty()).ok_or("`bytes` must be hex, such as `90 90`")?;
        return Ok((b, String::new()));
    }
    if let Some(t) = text {
        let b: Vec<u8> = if a.flag("wide") == Some(true) { t.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { t.into() };
        return if b.is_empty() { Err("There is nothing to write".into()) } else { Ok((b, format!("\"{}\"", whole(t)))) };
    }
    let d = &app.docs[s.doc];
    let arch = d.arch().0;
    if !arch.is_x86() {
        return Err(format!("Only x86 and x64 code can be assembled, and this is {}. Give `bytes`", arch.label()));
    }
    let slide = slide(app, s.doc);
    let names = |n: &str| d.image.as_ref().and_then(|i| Some(i.offset_to_va(i.resolve(n)?)?.wrapping_add(slide)));
    let (mut b, start) = (vec![], s.va.unwrap_or(s.at));
    for line in code_.unwrap_or_default().split([';', '\n']).map(str::trim).filter(|l| !l.is_empty()) {
        b.extend(assemble::line(line, start + b.len() as u64, disasm::bitness(arch), &names).map_err(|e| format!("`{line}`: {}", e.text))?);
    }
    if b.is_empty() {
        return Err("There is nothing to write".into());
    }
    // Half an instruction would be left behind it.
    let mut old = 0;
    for i in disasm::disassemble(d.buffer.view(), d.image.as_ref(), d.mode(), s.at, b.len()) {
        if old >= b.len() {
            break;
        }
        old += i.len as usize;
    }
    if old > b.len() {
        b.extend(patch::nops(arch, false, old - b.len()).unwrap_or_default());
    }
    let said = looks::code(app, s, &b);
    Ok((b, said))
}

/// The deed with what is there now and what will be.
fn bytes_changed(d: Deed, app: &App, s: &Spot, old: &[u8], new: &[u8], said: &str, assembly: bool) -> Deed {
    let d = if assembly { d.change("Code", looks::code(app, s, old), said) } else if said.is_empty() { d } else { d.line("Text", said) };
    d.change("Bytes", shown(old), shown(new)).exact(new)
}

// ---------------------------------------------------------------- Breakpoints

fn set_breakpoint(app: &App, a: &Args) -> Result<Deed, String> {
    let (at, kind) = (a.text("at").unwrap_or_default(), a.text("kind").unwrap_or("execute"));
    let look = app.debug.look();
    let view = app.debug.view().filter(|v| v.alive());
    let found = spot(app, Some(at));
    let own = found.as_ref().map(|s| s.doc).or_else(|_| memory(app).map_or_else(|| file(app), Ok));
    let (place, trigger) = if matches!(kind, "write" | "access") {
        let va = found.as_ref().ok().and_then(|s| s.va).map_or_else(|| address(app, at), Ok)?;
        let place = match (&view, &found) {
            (Some(v), _) => v.place(va),
            (None, Ok(s)) => session::place_at(&app.docs[s.doc], &look, s.at).ok_or("This file has no addresses to watch")?,
            (None, Err(e)) => return Err(e.clone()),
        };
        let len = a.number("size").unwrap_or(4).clamp(1, 32);
        if session::pieces(va, len).is_none() {
            return Err("So many bytes at this address need more than the four debug registers. Watch fewer, or start at an address that can be divided by 8".into());
        }
        (place, session::watch(kind == "write", va, len))
    } else {
        let place = match &found {
            Ok(s) => match session::stop_here(&app.docs[s.doc], &look, s.at..s.at + 1) {
                Some((place, Trigger::Execute, _)) => place,
                Some(_) => return Err(format!("There is data at {}, which is never executed. To see who uses it, take kind `access` or `write`", called(app, s))),
                None => return Err("The program runs another build of this file, or the file has no addresses".into()),
            },
            // A library that is not loaded yet.
            Err(e) => match at.trim().trim_matches('"').split_once('!') {
                Some((m, n)) if !m.is_empty() && !n.is_empty() && !n.contains([' ', '+', '[']) => Place::Export(if m.contains('.') { m.to_lowercase() } else { format!("{}.dll", m.to_lowercase()) }, n.into()),
                _ => return Err(e.clone()),
            },
        };
        (place, if kind == "hardware" { Trigger::ExecuteHardware } else { Trigger::Execute })
    };
    let log = a.text("log");
    let b = Breakpoint {
        trigger,
        condition: a.text("condition").unwrap_or_default().trim().into(),
        once: a.flag("once").unwrap_or_default(),
        then: if log.is_some() { Then::Log } else { Then::Stop },
        log: log.filter(|l| !l.trim().eq_ignore_ascii_case("auto")).unwrap_or_default().into(),
        ..Breakpoint::at(place)
    };
    looks::reachable(app, &b.place)?;
    check(app, &b, own?)?;
    // That of the user would be gone, with its condition and its text.
    if let Some((n, old)) = session::would_replace(app, &b) {
        return Err(if old == b { "This breakpoint is there already".into() } else { format!("There is another breakpoint at this place already: {}. Use `change_breakpoint`, or remove it first", point(app, n, &old, None)) });
    }
    let what = match kind {
        "write" => format!("Watch for writes to {}", placed(app, &b.place)),
        "access" => format!("Watch for access to {}", placed(app, &b.place)),
        _ if log.is_some() => format!("Log at {}", placed(app, &b.place)),
        _ => format!("Stop at {}", placed(app, &b.place)),
    };
    let mut d = {
        let b = b.clone();
        Deed::new(what, move |app, ctx| {
            let before = app.dialog.take();
            app.act(ctx, Action::SetPoint(None, None, b.clone()));
            let asks = matches!(app.dialog, Some(Dialog::ConfirmTouch { .. }));
            app.dialog = before;
            if asks {
                return Next::Done(Answer::error("All debug registers are in use. Remove a breakpoint of kind `write`, `access` or `hardware` first"));
            }
            armed(b)
        })
    };
    if matches!(kind, "write" | "access") {
        d = d.line("Size", format!("{} bytes", a.number("size").unwrap_or(4).clamp(1, 32)));
    }
    if !b.condition.is_empty() {
        d = d.line("When", whole(&b.condition));
    }
    if b.then == Then::Log {
        d = d.line("Writes", if b.log.is_empty() { "the call with its arguments".into() } else { whole(&b.log) });
    }
    Ok(if b.once { d.line("Then", "it is removed") } else { d })
}

/// Whether its condition and its text can be read.
fn check(app: &App, b: &Breakpoint, doc: usize) -> Result<(), String> {
    let (d, look) = (&app.docs[doc], app.debug.look());
    session::lower(&mut b.clone(), &look.on(d), d).map_err(|e| format!("The condition or text cannot be read: {}", e.text))
}

/// Wait until the program has a breakpoint, and tell how it is now.
fn armed(b: Breakpoint) -> Next {
    let mine = move |app: &App| -> Vec<String> {
        let same = |x: &Breakpoint| x.trigger.runs() == b.trigger.runs() && x.condition == b.condition && x.then == b.then && (x.place == b.place || !b.trigger.runs() && near(&x.place, &b.place));
        points(app).iter().filter(|(_, x, _)| same(x)).map(|(n, x, a)| point(app, *n, x, a.as_ref())).collect()
    };
    let done = mine.clone();
    until(move |app| !done(app).is_empty(), move |app| {
        let all = mine(app);
        if all.is_empty() { Ok("It is set. `breakpoints` lists it".into()) } else { Ok(format!("Set:\n{}", all.join("\n"))) }
    })
}

/// Whether a place is within what a watch of up to 32 bytes takes.
fn near(x: &Place, from: &Place) -> bool {
    match (x, from) {
        (Place::Address(a), Place::Address(b)) => (*b..*b + 32).contains(a),
        (Place::Module(m, a), Place::Module(n, b)) => m == n && (*b..*b + 32).contains(a),
        _ => false,
    }
}

fn numbered(app: &App, a: &Args) -> Result<(u32, Breakpoint), String> {
    let n = a.number("number").unwrap_or_default();
    points(app).into_iter().find(|p| p.0 as u64 == n).map(|p| (p.0, p.1)).ok_or(format!("There is no breakpoint {n}. `breakpoints` lists them"))
}

// ---------------------------------------------------------------- Starting

fn starts(app: &App, title: String, action: Action, time: Duration) -> Deed {
    let ends = app.debug.view().filter(|v| v.debugged()).and_then(|v| v.program.file_name().map(|n| clean(&n.to_string_lossy())));
    let d = Deed::new(title, move |app, ctx| {
        let mark = Mark { fresh: true, ..Mark::of(app) };
        app.act(ctx, action);
        stop(mark, time)
    });
    match ends {
        Some(n) => d.line("Ends", format!("{n}, which is being debugged now")),
        None => d,
    }
}

fn launch(app: &App, a: &Args) -> Result<Deed, String> {
    if !dbg::supported() {
        return Err("hexed cannot debug programs on this computer".into());
    }
    let i = file(app)?;
    let d = &app.docs[i];
    let path = d.buffer.path.clone().filter(|_| d.live.is_none()).ok_or("This file is not on the disk, so it cannot run. The user has to save it first")?;
    debug::can_run(&d.buffer.view().slice(0..d.len().min(1 << 16)))?;
    let mut l: Launch = app.settings.launches.get(&path).cloned().unwrap_or_default();
    l.program = path.clone();
    if let Some(t) = a.text("arguments") {
        l.arguments = t.into();
    }
    let (first, where_) = match a.text("stop_at") {
        Some("main") if source::has_main(d) => (FirstStop::Main, "at main"),
        Some("main") => return Err("hexed does not know where main is in this file. Leave `stop_at` out, or set a breakpoint and use `never`".into()),
        Some("loader") => (FirstStop::Loader, "before any of its code"),
        Some("never") => (FirstStop::Never, "only at breakpoints"),
        _ => (FirstStop::Entry, "at its entry point"),
    };
    l.first_stop = first;
    let (arguments, arguments_) = (whole(&l.arguments), l.arguments.clone());
    let mut deed = starts(app, format!("Run {}", clean(&d.name)), Action::Launch(l), a.time()).exact(&arguments_).line("Program", whole(&path.display().to_string()));
    if !arguments.is_empty() {
        deed = deed.line("With", arguments);
    }
    if d.buffer.dirty() {
        deed = deed.line("Also", "your unsaved changes are put into it");
    }
    Ok(deed.line("Stops", where_))
}

/// Whether a path is one that hexed opens for the assistant: a whole one on a drive of this computer. Asking
/// for a file on another one already tells that who is asking. Whether there is such a file is not looked up
/// here, since nobody has agreed to anything yet.
fn on_disk(path: &str) -> Result<PathBuf, String> {
    let p = unpath(path.trim().trim_matches('"'));
    let path = p.to_str().unwrap_or_default();
    let b = path.as_bytes();
    let whole = if cfg!(windows) { b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') && !path[2..].contains(':') } else { path.starts_with('/') };
    if !whole {
        Err("Give the whole path on a drive of this computer".into())
    } else if !is_here(b[0]) {
        Err("This drive is not one of this computer".into())
    } else {
        Ok(p)
    }
}

/// Whether a drive is there and not on another computer.
#[cfg(windows)]
fn is_here(drive: u8) -> bool {
    use windows_sys::Win32::{Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_REMOTE};
    // SAFETY: the name ends with a zero.
    let kind = unsafe { GetDriveTypeW([drive as u16, b':' as u16, b'\\' as u16, 0].as_ptr()) };
    // 0 is not known, and 1 is no drive.
    kind > 1 && kind != DRIVE_REMOTE
}
#[cfg(not(windows))]
fn is_here(_: u8) -> bool {
    true
}

// ---------------------------------------------------------------- Classes

/// Why a part of a class is left to its text.
const IN_TEXT: &str = "Bits, unions and structures written out inside are only changed in the text. `file_info` shows all of that, and `declare_types` with `replace` exchanges it";
/// How much text may be read again for one call. Each line that needs a look of its own reads all of it.
const READING: usize = 16 << 20;

/// One line of what `edit_class` is to change.
#[derive(Clone, PartialEq, Debug)]
enum Edit {
    /// What is not said stays as it is.
    Field { at: u32, ty: Option<Said>, name: Option<String>, note: Option<String> },
    /// Without a length, all of the field that is there.
    Unknown { at: u32, len: Option<u32>, note: Option<String> },
    Insert { at: u32, len: u32 },
    Remove { at: u32, len: u32 },
}

/// A type in the words of the assistant, and what they mean.
#[derive(Clone, PartialEq, Debug)]
struct Said {
    text: String,
    ty: Type,
    size: u32,
    align: u32,
}

/// Hexadecimal like every number in hexed, unless it says otherwise.
fn hexed(t: &str) -> Option<u32> {
    match t.strip_prefix("0n") {
        Some(t) => t.parse().ok(),
        None => u32::from_str_radix(t.strip_prefix("0x").or(t.strip_prefix("0X")).unwrap_or(t), 16).ok().filter(|_| !t.starts_with('+')),
    }
}

/// `char name[16]` as the type around the name, and the name. Without one it is only a type.
fn declarator(text: &str, types: &Types) -> Result<(Said, Option<String>), String> {
    if text.contains(['{', '}', ';', '#', '"', '\'', '\\', '/']) || text.contains(char::is_control) {
        return Err(IN_TEXT.into());
    }
    let said = |text: String, ty: Type| Said { size: types.size_of(&ty).min(u32::MAX as u64) as u32, align: align(types, &ty), text, ty };
    let probe = Yours::read(&format!("struct hexed_probe {{ {text}; }};"), types, types.ptr());
    let c = probe.class("hexed_probe").ok().filter(|_| probe.problems().is_empty());
    let fields: Vec<_> = c.iter().flat_map(|c| &c.pieces).filter(|p| !p.name.is_empty()).collect();
    if let [p, more @ ..] = &fields[..] {
        if p.bits.is_some() {
            return Err(IN_TEXT.into());
        }
        if !more.is_empty() {
            return Err("One field in each line".into());
        }
        // The name is where the same type is left without it.
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let own = text.rmatch_indices(&*p.name).filter(|(i, n)| !word(text[..*i].chars().next_back()) && !word(text[i + n.len()..].chars().next()));
        let mut around = own.map(|(i, n)| format!("{}{}", &text[..i], text[i + n.len()..].trim_start()).trim().to_string());
        let same = |t: &str| types::parse::expr(t, types).map(|t| alike(types, &t, &p.ty));
        if let Some(ty) = around.find(|t| same(t) == Ok(true)) {
            let ty = said(ty, p.ty.clone());
            kept_whole(text, &ty, Some(&p.name), types)?;
            return Ok((ty, Some(p.name.clone())));
        }
        // C knows a pointer to something it has never heard of. Here that is a mistake. All else is a type
        // with more to it than its name says, and nothing of that may be lost without a word.
        let plain = types::read::name(&p.ty);
        return Err(same(&plain).map_or_else(|e| e, |_| more_than(&plain)));
    }
    match types::parse::expr(text, types) {
        Ok(ty) => {
            let ty = said(text.into(), ty);
            kept_whole(text, &ty, None, types)?;
            Ok((ty, None))
        }
        // Of several words the last is a name, so what C says of them tells more.
        Err(e) => Err(probe.problems().first().filter(|_| text.contains([' ', '*'])).map_or(e, |p| p.split_once(": ").filter(|p| p.0.starts_with("line ")).map_or(p.clone(), |p| p.1.into()))),
    }
}

/// Why something that C can read is no line for `edit_class`.
fn more_than(kept: &str) -> String {
    format!("Of this only `{}` could be written down here. Leave the rest out, or write the whole class with `declare_types`", clean(kept))
}

/// The words and signs of a declaration, without what is between them.
fn words(text: &str) -> Vec<&str> {
    let (mut out, mut rest) = (vec![], text.trim_start());
    while let Some(c) = rest.chars().next() {
        let word = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        let (w, r) = rest.split_at(word.max(c.len_utf8()));
        out.push(w);
        rest = r.trim_start();
    }
    out
}

/// The same without the name that is declared, which is the last of its kind, and without the end.
fn without_name(text: &str, name: &str) -> Vec<String> {
    let mut all = words(text.trim_end().trim_end_matches(';'));
    if let Some(i) = all.iter().rposition(|w| *w == name) {
        all.remove(i);
    }
    all.into_iter().map(String::from).collect()
}

/// Whether every word of a line gets into the text of a class. C allows more around a name than belongs to
/// its type, such as a value or an alignment, and that would be gone without anybody knowing.
fn kept_whole(text: &str, t: &Said, name: Option<&str>, types: &Types) -> Result<(), String> {
    let probe = Yours::read(&format!("struct hexed_probe {{ BYTE unknown_0[{}]; }};", t.size.max(1)), types, types.ptr());
    let new = New { offset: 0, ty: t.text.clone(), name: name.unwrap_or("hexed_name").into(), comment: String::new() };
    // What else is wrong with it is told when it is its turn.
    let Ok(new) = amend::amend(&probe, "hexed_probe", &[Op::Fields(vec![new])], &Expect::default()) else { return Ok(()) };
    let Some(p) = new.new.class("hexed_probe").ok().and_then(|c| c.pieces.iter().find(|p| p.what == What::Field).cloned()) else { return Ok(()) };
    let is = &new.new.source()[p.decl];
    let said = name.map_or_else(|| without_name(text, ";"), |n| without_name(text, n));
    if without_name(is, &p.name) == said { Ok(()) } else { Err(more_than(&if name.is_some() { is.trim_end_matches(';').to_string() } else { without_name(is, &p.name).join(" ") })) }
}

/// Whether there is a function in a type, of which the type itself says no more than that.
fn calls(ty: &Type) -> bool {
    match ty {
        Type::Function => true,
        Type::Pointer(t) | Type::Array(t, _) | Type::Counted(t, _) | Type::Offset(_, _, t) => calls(t),
        _ => false,
    }
}

/// Whether two types are the same one. In C some names stand for a number that a type by itself keeps the name of.
fn alike(types: &Types, a: &Type, b: &Type) -> bool {
    match (types.strip(a), types.strip(b)) {
        (Type::Pointer(x), Type::Pointer(y)) => alike(types, x, y),
        (Type::Array(x, n), Type::Array(y, m)) => n == m && alike(types, x, y),
        (Type::Counted(x, n), Type::Counted(y, m)) => n == m && alike(types, x, y),
        (Type::Offset(k, n, x), Type::Offset(l, m, y)) => (k, n) == (l, m) && alike(types, x, y),
        (x, y) => x == y,
    }
}

/// At which offsets C puts a type.
fn align(types: &Types, ty: &Type) -> u32 {
    match ty {
        Type::Prim(Prim::Guid) => 4,
        Type::Prim(p) => p.size().max(1) as u32,
        Type::Pointer(_) | Type::List(..) => types.ptr() as u32,
        Type::Array(t, _) | Type::Counted(t, _) => align(types, t),
        Type::Offset(_, size, _) => *size as u32,
        Type::Named(n) => types.get(n).map_or(1, |d| d.align.max(1)),
        Type::Function => 1,
    }
}

/// What one line says.
fn edit(line: &str, types: &Types) -> Result<Edit, String> {
    const HOW: &str = "Begin with an offset such as `+18`, with `insert` or with `remove`";
    let (line, note) = line.split_once("//").map_or((line, None), |(l, n)| (l, Some(n)));
    let note = note.map(named).transpose()?;
    let line = line.trim().trim_end_matches(';').trim_end();
    let (first, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(f, r)| (f, r.trim()));
    let whole = |t: &str| hexed(t).ok_or(format!("`{}` is not a hexadecimal number", clean(t)));
    if matches!(first, "insert" | "remove") {
        let mut words = rest.split_whitespace();
        let (Some(at), Some(len), None) = (words.next(), words.next(), words.next()) else { return Err(format!("Write it like `{first} +30 8`")) };
        let (at, len) = (whole(at.trim_start_matches('+'))?, whole(len)?);
        if len == 0 || note.is_some() {
            return Err(if len == 0 { "0 bytes are no change" } else { "There is nothing here that a comment could be about" }.into());
        }
        return Ok(if first == "insert" { Edit::Insert { at, len } } else { Edit::Remove { at, len } });
    }
    let at = whole(first.strip_prefix('+').ok_or(HOW)?)?;
    if let Some(len) = rest.strip_prefix("unknown").filter(|r| r.is_empty() || r.starts_with(char::is_whitespace)) {
        let len = Some(len.trim()).filter(|l| !l.is_empty()).map(whole).transpose()?;
        return if len == Some(0) { Err("0 bytes are no change".into()) } else { Ok(Edit::Unknown { at, len, note }) };
    }
    if rest.is_empty() {
        return if note.is_some() { Ok(Edit::Field { at, ty: None, name: None, note }) } else { Err("Say what is there, such as `+18 int health`".into()) };
    }
    let (ty, name) = declarator(rest, types)?;
    Ok(Edit::Field { at, ty: Some(ty), name, note })
}

/// Every line with its number. Empty ones are passed over.
fn edits<'a>(text: &'a str, types: &Types) -> Result<Vec<(usize, &'a str, Edit)>, String> {
    let lines = text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())).filter(|l| !l.1.is_empty());
    lines.map(|(i, l)| edit(l, types).map(|e| (i, l, e)).map_err(|e| in_line(i, l, e))).collect()
}

fn in_line(n: usize, line: &str, why: impl std::fmt::Display) -> String {
    unchanged(format!("Line {n}, `{}`: {why}", clean(line)))
}

/// Some of the reasons say so themselves.
fn unchanged(why: String) -> String {
    const SO: &str = ". Nothing was changed";
    if why.ends_with(SO) { why } else { why + SO }
}

/// What a line comes to in the class as those before it leave it, with the text that has it. `moved`: they
/// have moved something.
fn steps_of(e: &Edit, c: &Class, source: &str, moved: bool) -> Result<Vec<Op>, String> {
    let loose = |p: &&Piece| matches!(p.what, What::Unknown | What::Gap);
    let ends = || format!("{} ends at +{:X}", clean(&c.name), c.size);
    let there = |at: u32| match c.pieces.iter().filter(|p| !loose(p)).find(|p| p.offset == at || (p.offset..p.offset.saturating_add(p.size)).contains(&at)) {
        Some(p) if p.offset != at => Err(format!("That is in the middle of {} at +{:X}", clean(&p.name), p.offset)),
        Some(p) if p.locked.is_some() || p.bits.is_some() || c.union => Err(IN_TEXT.to_string()),
        p => Ok(p),
    };
    let taken = |name: &str| c.pieces.iter().any(|p| p.name == name || p.name.is_empty() && p.inner.iter().any(|p| p.name == name));
    let ops = match e {
        Edit::Insert { at, .. } if *at > c.size => return Err(ends()),
        Edit::Insert { at, len } => vec![Op::Insert { at: *at, len: *len }],
        Edit::Remove { at, len } if at.checked_add(*len).is_none_or(|end| end > c.size) => return Err(ends()),
        Edit::Remove { at, len } => vec![Op::Remove { from: *at, len: *len }],
        Edit::Unknown { at, len, note } => {
            let Some(len) = len.or(there(*at)?.map(|p| p.size)) else { return Err("Say how many bytes, such as `+20 unknown 8`".into()) };
            if at.checked_add(len).is_none_or(|end| end > c.size) {
                return Err(ends());
            }
            let note = note.iter().map(|n| Op::Comment { at: At { offset: *at, len, name: String::new() }, text: n.clone() });
            std::iter::once(Op::Unknown { from: *at, len }).chain(note).collect()
        }
        Edit::Field { at, ty, name, note } => {
            let old = there(*at)?;
            if let Some(n) = name.as_ref().filter(|n| taken(n) && old.is_none_or(|p| p.name != **n)) {
                return Err(format!("There is a {} already", clean(n)));
            }
            match (old, ty) {
                (None, None) if *at >= c.size => return Err(ends()),
                (None, None) => vec![Op::Comment { at: At { offset: *at, len: 0, name: String::new() }, text: note.clone().unwrap_or_default() }],
                (None, Some(t)) => field(c, vec![(New { offset: *at, ty: t.text.clone(), name: name.clone().unwrap_or_default(), comment: note.clone().unwrap_or_default() }, t)]),
                // Its name follows its offset, and which one it has halfway through nobody can say. So it is made anew.
                (Some(p), _) if moved && amend::automatic(&p.name, p.offset) => {
                    let new = New { offset: *at, ty: ty.as_ref().map_or_else(|| types::read::name(&p.ty), |t| t.text.clone()), name: name.clone().unwrap_or_default(), comment: note.clone().unwrap_or(p.comment.clone()) };
                    vec![Op::Unknown { from: *at, len: p.size }, Op::Fields(vec![new])]
                }
                (Some(p), _) => {
                    // The type comes last, as one without a name of its own is called by its type.
                    let mut called = At { offset: *at, len: p.size, name: p.name.clone() };
                    let mut all = vec![];
                    if let Some(n) = name.as_ref().filter(|n| **n != p.name) {
                        all.push(Op::Rename { at: called.clone(), name: n.clone() });
                        called.name = n.clone();
                    }
                    if let Some(n) = note.as_ref().filter(|n| **n != p.comment) {
                        all.push(Op::Comment { at: called.clone(), text: n.clone() });
                    }
                    let other = |t: &&Said| t.ty != p.ty || calls(&t.ty) && without_name(&t.text, ";") != without_name(&source[p.decl.clone()], &p.name);
                    if let Some(t) = ty.as_ref().filter(other) {
                        all.push(Op::Type { at: called, ty: t.text.clone(), over: Over::Refuse });
                    }
                    all
                }
            }
        }
    };
    Ok(ops)
}

/// New fields over unknown bytes. Behind the end the class grows by itself, but only up to where the last of
/// them asks it to end, so one that asks for more is given room first.
fn field(c: &Class, all: Vec<(New, &Said)>) -> Vec<Op> {
    let end = all.iter().map(|(n, t)| n.offset as u64 + t.size as u64).max().unwrap_or(0);
    let most = all.iter().map(|a| a.1.align).max().unwrap_or(1).max(c.align).max(1) as u64;
    let last = all.last().map_or(1, |a| a.1.align).max(c.align).max(1) as u64;
    let room = (end > c.size as u64 && !c.packed && end.next_multiple_of(most) != end.next_multiple_of(last)).then(|| u32::try_from(end.next_multiple_of(most)).ok()).flatten();
    room.map(Op::Resize).into_iter().chain([Op::Fields(all.into_iter().map(|a| a.0).collect())]).collect()
}

/// What somebody can tell of a class: its size, and all that has a name or a comment.
fn outline(c: &Class) -> (u32, Vec<(What, u32, u32, &Type, Option<(u8, u8)>, &str, &str)>) {
    let speaks = |p: &&Piece| !matches!(p.what, What::Unknown | What::Gap) || !p.comment.is_empty() || !p.name.is_empty() && !amend::automatic(&p.name, p.offset);
    (c.size, c.pieces.iter().filter(speaks).map(|p| (p.what, p.offset, p.size, &p.ty, p.bits, &*p.name, &*p.comment)).collect())
}

/// Work through the lines one after the other, so that a mistake is told with its line.
fn work_through(first: Yours, class: &str, all: &[(usize, &str, Edit)], size: Option<u32>) -> Result<Vec<Op>, String> {
    let (mut now, mut ops): (Yours, Vec<Op>) = (first.clone(), vec![]);
    let (mut i, mut alone, mut read) = (0, 0, 0);
    let refused = |e: Refusal| match e {
        Refusal::Locked(_) => IN_TEXT.to_string(),
        Refusal::Covers { .. } => format!("{e}. Make that unknown first, or insert room"),
        e => e.to_string(),
    };
    while i < all.len() {
        let c = now.class(class).map_err(refused)?;
        read += now.source().len();
        if read > READING {
            return Err("These are too many changes at once for so much text. Send fewer lines. Nothing was changed".into());
        }
        // New fields in a row need only one look, unless there is something wrong with one.
        let mut run: Vec<(New, &Said)> = vec![];
        for (_, _, e) in all[i..].iter().take(if i < alone { 0 } else { usize::MAX }) {
            let Edit::Field { at, ty: Some(t), name, note } = e else { break };
            let end = at.saturating_add(t.size);
            let free = |p: &Piece| matches!(p.what, What::Unknown | What::Gap) || p.offset >= end || p.offset.saturating_add(p.size.max(1)) <= *at;
            let apart = run.last().is_none_or(|(n, t)| n.offset.saturating_add(t.size) <= *at);
            let own = name.as_ref().is_none_or(|n| !run.iter().any(|(r, _)| r.name == *n) && !c.pieces.iter().any(|p| p.name == *n || p.inner.iter().any(|p| p.name == *n)));
            // One where C would not put it packs the class, and that ends elsewhere from then on.
            let packed = end > c.size && run.iter().any(|(n, t)| !n.offset.is_multiple_of(t.align.max(1)));
            if t.size == 0 || !apart || !own || packed || !c.pieces.iter().all(free) {
                break;
            }
            run.push((New { offset: *at, ty: t.text.clone(), name: name.clone().unwrap_or_default(), comment: note.clone().unwrap_or_default() }, t));
        }
        if run.len() > 1 {
            let n = run.len();
            let these = field(&c, run);
            if let Ok(new) = amend::amend(&now, class, &these, &Expect::default()) {
                ops.extend(these);
                (now, i) = (new.new, i + n);
                continue;
            }
            alone = i + n;
        }
        let (n, line, e) = &all[i];
        let moved = ops.iter().any(|o| matches!(o, Op::Insert { .. } | Op::Remove { .. }));
        let these = steps_of(e, &c, now.source(), moved).map_err(|e| in_line(*n, line, e))?;
        if !these.is_empty() {
            now = amend::amend(&now, class, &these, &Expect::default()).map_err(|e| in_line(*n, line, refused(e)))?.new;
            ops.extend(these);
        }
        i += 1;
    }
    if let Some(size) = size {
        // Also if it is so large by now: in one go it might not be.
        let these = [Op::Resize(size)];
        now = amend::amend(&now, class, &these, &Expect::default()).map_err(|e| unchanged(format!("The size 0x{size:X}: {}", refused(e))))?.new;
        ops.extend(these);
    }
    if ops.is_empty() {
        return Ok(ops);
    }
    // Everything is done in one go, and there a class can end elsewhere: what is packed only halfway through
    // ends where its last field does. What each line was read against is what counts.
    let want = now.class(class).map_err(refused)?;
    let same = |ops: &[Op]| amend::amend(&first, class, ops, &Expect::default()).ok().and_then(|a| a.new.class(class).ok()).is_some_and(|c| outline(&c) == outline(&want));
    if !same(&ops) {
        ops.push(Op::Resize(want.size));
        if !same(&ops) {
            return Err("Together these lines come to something else than one after the other. Send them in several calls. Nothing was changed".into());
        }
    }
    Ok(ops)
}

/// What `edit_class` means, with the title for it.
fn edit_class(w: &Written, a: &Args) -> Result<(String, classes::Act), String> {
    let (name, text) = (a.text("class").unwrap_or_default().trim(), a.text("changes").unwrap_or_default());
    let size = a.number("size").map(|n| u32::try_from(n).ok().filter(|n| *n > 0).ok_or("This cannot be its size")).transpose()?;
    if text.trim().is_empty() && size.is_none() {
        return Err("Give `changes`, `size` or both".into());
    }
    let y = &w.yours;
    let own = |n: &str| y.names().any(|x| x == n);
    if let Ok(c) = y.class(name) {
        if c.locked.is_some() {
            return Err(format!("{} can only be changed as a whole. `file_info` shows the text, and `declare_types` with `replace` exchanges it", clean(name)));
        }
        let then = work_through(y.clone(), &c.name, &edits(text, y.types())?, size)?;
        // It is about what was seen, also if it has to wait for its turn.
        let expect = Expect { size: Some(c.size), pieces: c.pieces.iter().map(|p| (p.offset, p.size, p.name.clone())).collect() };
        return Ok((format!("Change the class {}", clean(&c.name)), classes::Act::Change { class: c.name.clone(), ops: then, expect, say: "" }));
    }
    if own(name) {
        return Err(y.class(name).err().map_or(String::new(), |e| format!("{} cannot be read: {e}", clean(name))));
    }
    if let Some(l) = y.types().libs.iter().find(|l| l.get(name).is_some_and(|d| d.size > 0)) {
        return Err(format!("{} is a type of {}{}. Make one with another name", clean(name), clean(&l.name), if l.name == "Yours" { ", and no class" } else { "" }));
    }
    // It may have pointers to itself, so it has to be there before its lines can be read.
    let mut first = amend::create(y, name, 1).map_err(|e| e.to_string())?.new;
    let all = edits(text, first.types())?;
    let least = size.unwrap_or_else(|| all.iter().map(|(_, _, e)| if let Edit::Unknown { at, len, .. } = e { at.saturating_add(len.unwrap_or(0)) } else { 0 }).max().unwrap_or(0).max(1));
    if least > 1 {
        first = amend::create(y, name, least).map_err(|e| e.to_string())?.new;
    }
    let then = work_through(first, name, &all, size)?;
    Ok((format!("Make the class {}", clean(name)), classes::Act::Create { name: name.into(), size: least, to: classes::For::Nobody, then }))
}

/// Pieces of two texts that differ: which lines go, and which come in their place.
fn hunks(a: &[&str], b: &[&str]) -> Vec<(Range<usize>, Range<usize>)> {
    let mut same = vec![];
    staying(a, b, (0, 0), 0, &mut same);
    let (mut out, mut i, mut j) = (vec![], 0, 0);
    for (p, q) in same.into_iter().chain([(a.len(), b.len())]) {
        if p > i || q > j {
            out.push((i..p, j..q));
        }
        (i, j) = (p + 1, q + 1);
    }
    out
}

/// Which lines stay, as pairs in their order. `at` is where the two begin.
fn staying(a: &[&str], b: &[&str], at: (usize, usize), deep: usize, out: &mut Vec<(usize, usize)>) {
    let front = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let back = a[front..].iter().rev().zip(b[front..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[front..a.len() - back], &b[front..b.len() - back]);
    let (n, m, at) = (x.len(), y.len(), (at.0 + front, at.1 + front));
    out.extend((0..front).rev().map(|i| (at.0 - i - 1, at.1 - i - 1)));
    if n * m <= 1 << 20 {
        // The longest row of lines that both have.
        let mut long = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                long[i * (m + 1) + j] = if x[i] == y[j] { long[(i + 1) * (m + 1) + j + 1] + 1 } else { long[(i + 1) * (m + 1) + j].max(long[i * (m + 1) + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if x[i] == y[j] {
                out.push((at.0 + i, at.1 + j));
                (i, j) = (i + 1, j + 1);
            } else if long[(i + 1) * (m + 1) + j] >= long[i * (m + 1) + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        // Too many for that at once, so it is done between lines that surely belong together. A class has
        // plenty of them, as no two of its fields have the same name.
        let firm = if deep < 16 { anchors(x, y) } else { vec![] };
        if firm.is_empty() && n == m {
            out.extend((0..n).filter(|&i| x[i] == y[i]).map(|i| (at.0 + i, at.1 + i)));
        } else if !firm.is_empty() {
            let (mut i, mut j) = (0, 0);
            for (p, q) in firm.into_iter().chain([(n, m)]) {
                staying(&x[i..p], &y[j..q], (at.0 + i, at.1 + j), deep + 1, out);
                if p < n {
                    out.push((at.0 + p, at.1 + q));
                }
                (i, j) = (p + 1, q + 1);
            }
        }
    }
    out.extend((0..back).map(|i| (at.0 + n + i, at.1 + m + i)));
}

/// Lines that are as often in one text as in the other, each with its like, as far as they are in the same order.
fn anchors(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let mut places: HashMap<&str, [Vec<usize>; 2]> = HashMap::new();
    for (side, text) in [a, b].into_iter().enumerate() {
        text.iter().enumerate().for_each(|(i, l)| places.entry(l).or_default()[side].push(i));
    }
    let mut all: Vec<(usize, usize)> = places.values().filter(|[p, q]| p.len() == q.len()).flat_map(|[p, q]| p.iter().copied().zip(q.iter().copied())).collect();
    all.sort_unstable();
    // For each length the row that ends soonest, by its last pair, and which pair comes before each.
    let (mut ends, mut before): (Vec<usize>, Vec<Option<usize>>) = (vec![], vec![]);
    for (i, (_, q)) in all.iter().enumerate() {
        let n = ends.partition_point(|&e| all[e].1 < *q);
        before.push(n.checked_sub(1).map(|n| ends[n]));
        if n == ends.len() { ends.push(i) } else { ends[n] = i }
    }
    let mut row: Vec<_> = std::iter::successors(ends.last().copied(), |&i| before[i]).map(|i| all[i]).collect();
    row.reverse();
    row
}

/// The lines of a text as they are shown: with the offset of what stands on them, if they are of this class.
fn numbered_lines(y: &Yours, class: &str) -> Vec<String> {
    fn go(pieces: &[Piece], at: &mut BTreeMap<usize, u32>) {
        for p in pieces.iter().filter(|p| !p.decl.is_empty()) {
            at.entry(p.decl.start).or_insert(p.offset);
            go(&p.inner, at);
        }
    }
    let mut at = BTreeMap::new();
    if let Ok(c) = y.class(class) {
        go(&c.pieces, &mut at);
    }
    let mut from = 0;
    let line = |l: &str| {
        let first = at.range(from..from + l.len()).next().map(|(_, o)| format!("+{o:X} ")).unwrap_or_default();
        from += l.len();
        format!("{first}{}", l.trim().replace('\t', " "))
    };
    y.source().split_inclusive('\n').map(line).collect()
}

/// How a text of declarations changes. `names`: what the class is called before and after.
fn text_changed(mut d: Deed, old: &Yours, new: &Yours, names: (&str, &str)) -> Deed {
    /// More than that is told in one.
    const MOST: usize = 40;
    let (a, b): (Vec<&str>, Vec<&str>) = (old.source().lines().collect(), new.source().lines().collect());
    let (x, y) = (numbered_lines(old, names.0), numbered_lines(new, names.1));
    let some = |all: &[String], r: &Range<usize>| all[r.clone()].iter().filter(|l| !l.is_empty()).cloned().collect::<Vec<_>>().join("\n");
    let mut all: Vec<(String, String)> = hunks(&a, &b).iter().map(|(p, q)| (some(&x, p), some(&y, q))).filter(|c| c.0 != c.1).collect();
    if all.len() > MOST {
        let rest = all.split_off(MOST - 1);
        let joined = |f: fn(&(String, String)) -> &String| rest.iter().map(f).filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join("\n");
        all.push((joined(|c| &c.0), joined(|c| &c.1)));
    }
    for (was, is) in all {
        d = d.change("In C", whole(&was), whole(&is));
    }
    d
}

/// Fields that are elsewhere afterwards although nobody spoke of them.
fn moves(old: &Class, new: &Class) -> String {
    /// `from`: where that begins which they move with.
    fn go(pieces: &[Piece], path: &str, from: u32, out: &mut Vec<(String, u32, u32)>) {
        for p in pieces.iter().filter(|p| !matches!(p.what, What::Unknown | What::Gap)) {
            if p.name.is_empty() {
                go(&p.inner, path, from, out);
                continue;
            }
            let name = format!("{path}{}", p.name);
            let inside = format!("{name}.");
            out.push((name, p.offset, from));
            go(&p.inner, &inside, p.offset, out);
        }
    }
    let (mut a, mut b) = (vec![], vec![]);
    go(&old.pieces, "", 0, &mut a);
    go(&new.pieces, "", 0, &mut b);
    let b: HashMap<&str, (u32, u32)> = b.iter().map(|(n, o, from)| (&**n, (*o, *from))).collect();
    let moved = a.iter().filter_map(|(n, o, from)| Some((&**n, *o, *from, *b.get(&**n)?))).filter(|(_, was, from, is)| *was != is.0 && was.wrapping_sub(*from) != is.0.wrapping_sub(is.1));
    // Those that move together are told together.
    let mut all: Vec<(&str, u32, u32, usize)> = vec![];
    for (name, was, is) in moved.map(|(n, was, _, is)| (n, was, is.0)) {
        match all.last_mut().filter(|l| is.wrapping_sub(was) == l.2.wrapping_sub(l.1)) {
            Some(l) => l.3 += 1,
            None => all.push((name, was, is, 0)),
        }
    }
    let row = |(name, was, is, more): &(&str, u32, u32, usize)| format!("{} from +{was:X} to +{is:X}{}", clean(name), if *more > 0 { format!(", and {more} more behind it just as far") } else { String::new() });
    all.iter().map(row).collect::<Vec<_>>().join("\n")
}

/// What becomes of the other classes, which nobody spoke of: those that hold this one.
fn elsewhere(old: &Yours, new: &Yours, class: &str) -> Vec<String> {
    let mut out = vec![];
    for n in new.names().filter(|n| *n != class) {
        let size = |y: &Yours| y.types().get(n).map(|d| d.size);
        if let (Some(a), Some(b)) = (size(old), size(new)) && a != b {
            out.push(format!("{} from 0x{a:X} to 0x{b:X} bytes", clean(n)));
        }
        // One that had room behind it is as large as before, and still not the same.
        if let (Ok(a), Ok(b)) = (old.class(n), new.class(n)) {
            out.extend(moves(&a, &b).lines().map(|l| format!("{}: {l}", clean(n))));
        }
    }
    out
}

/// Anything but the text itself that changes with a class, as a label with what was and what is.
fn said_of(app: &App, t: &Touched) -> Option<(&'static str, String, String)> {
    let two = |a: &str, b: &str| if b.is_empty() { a.to_string() } else { format!("{a} {b}") };
    let object = |o: &Option<Object>| o.as_ref().map_or(String::new(), |o| format!("{} at {}", if o.ty.is_empty() { "something" } else { &o.ty }, o.at));
    let held = |all: &[(Range<u32>, String)]| all.iter().map(|h| h.1.as_str()).collect::<Vec<_>>().join(", ");
    let point = |b: &Breakpoint| [placed(app, &b.place), if b.condition.is_empty() { String::new() } else { format!("when {}", b.condition) }, b.log.clone()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
    Some(match t {
        Touched::Source(..) => return None,
        Touched::Type(at, a, b) => {
            let say = |t: &Option<(String, String)>| t.as_ref().map_or(String::new(), |t| format!("0x{at:X}: {}", two(&t.0, &t.1)));
            ("Marks", say(a), say(b))
        }
        Touched::Object(a, b) => ("Objects", object(a), object(b)),
        Touched::Hold((f, _), a, b) => ("Registers", format!("0x{f:X}: {}", held(a)), format!("0x{f:X}: {}", held(b))),
        Touched::Slot((f, _), a, b) => ("Variables", format!("0x{f:X}: {}", two(&a.1, &a.0)), format!("0x{f:X}: {}", two(&b.1, &b.0))),
        Touched::Var(f, a, b) => {
            let say = |all: &[(_, String, String)]| format!("0x{f:X}: {}", all.iter().map(|v| two(&v.2, &v.1)).collect::<Vec<_>>().join(", "));
            ("Variables", say(a), say(b))
        }
        Touched::Proto(f, a, b) => ("Functions", format!("0x{f:X}: {a}"), format!("0x{f:X}: {b}")),
        Touched::Loose(a, b) => ("Marks", a.text.replace('\n', " "), b.text.replace('\n', " ")),
        Touched::Kept(a, b) => ("Watched", a.clone(), b.clone()),
        Touched::Point(a, b) | Touched::Saved(a, b) => ("Stops", point(a), point(b)),
    })
}

/// What a change of the classes says once it is there, and while names and types are still being put together.
const DONE: &str = "Done. It shows everywhere";
const SOON: &str = "It is changed. Names and types are still being put together, so other views and tools may not know of it yet";

/// What to say of a change of the classes, once there is something to say. `made`: it is in the text. `busy`: names
/// and types are still being put together. `late`: nobody waits any longer.
fn ended(made: bool, busy: bool, late: bool) -> Option<Result<&'static str, &'static str>> {
    match (made, busy) {
        (true, false) => Some(Ok(DONE)),
        (true, true) if late => Some(Ok(SOON)),
        (false, _) if late => Some(Err("This is still being worked out, so it is not there yet. It will be there or be refused later. Look again before you go on")),
        _ => None,
    }
}

/// Nobody waits longer than that for a change of the classes.
const LONG: Duration = Duration::from_secs(20);

/// Change the classes, and answer once it is known what came of it. In a long text, or behind another change, it is
/// only worked out later, and until then nobody may be told that it is done, nor that it is not. `ready` is asked
/// when nothing else is being changed any more: whether it can begin, or the answer if it must not. `no` puts a
/// refusal into words, and `done` what is there afterwards.
fn carried(app: &mut App, ctx: &Context, id: u64, act: classes::Act, ready: impl Fn(&App) -> Option<Result<(), String>> + 'static, no: impl Fn(String) -> String + 'static, done: impl Fn(&App, &'static str) -> String + 'static) -> Next {
    let (mut start, mut act, mut n) = (Instant::now(), Some(act), 0);
    let mut go = move |app: &mut App, ctx: &Context| {
        if act.is_some() {
            if app.classes.history.busy() {
                again(ctx);
                return (start.elapsed() > LONG).then(|| Answer::error(unchanged("Another change of the classes is still being worked out. Try again later".into())));
            }
            match ready(app) {
                None => {
                    again(ctx);
                    return None;
                }
                Some(Err(why)) => return Some(Answer::error(why)),
                Some(Ok(())) => (n, start) = (commit::begin(app, ctx, act.take()?), Instant::now()),
            }
        }
        let made = match app.classes.history.came_of(n) {
            Some(Err(why)) => return Some(Answer::error(no(why.clone()))),
            how => how.is_some(),
        };
        let busy = app.docs.iter().any(|d| d.id == id && d.describing());
        let Some(end) = ended(made, busy, start.elapsed() > LONG) else {
            again(ctx);
            return None;
        };
        Some(end.map(|t| done(app, t)).map_err(String::from).into())
    };
    match go(app, ctx) {
        Some(a) => Next::Done(a),
        None => Next::Wait(Box::new(go)),
    }
}

/// A change of the classes, with everything that it touches. `names`: what the class is called before and after.
fn classed(app: &App, w: &Written, title: String, names: (&str, &str), act: classes::Act) -> Result<Deed, String> {
    let p = commit::planned(app, w.id, &act)?;
    let sources: Vec<(Home, String, String)> = p.touched.iter().filter_map(|(h, t)| if let Touched::Source(a, b) = t { Some((h.clone(), a.clone(), b.clone())) } else { None }).filter(|s| s.1 != s.2).collect();
    if sources.is_empty() {
        return Err("There is nothing to change, all of this is so already".into());
    }
    let (id, said, after, seen) = (w.id, p.said.clone(), names.1.to_string(), sources.clone());
    let mut d = Deed::new(title, move |app, ctx| {
        // What was asked for before may have come in between, and then this is not what was agreed to.
        let same = move |app: &App| seen.iter().all(|(h, was, _)| app.project_at(h).is_some_and(|p| p.source == *was));
        let ready = move |app: &App| Some(if same(app) { Ok(()) } else { Err(unchanged("The classes were changed meanwhile. Look again".into())) });
        let done = move |app: &App, t: &str| {
            let is = looks::written_in(app, id).ok().and_then(|w| looks::layout(&w.yours, &after).ok()).unwrap_or_default();
            [t, &*said, &*is].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
        };
        carried(app, ctx, id, act, ready, unchanged, done)
    });
    let read = |source: &str| Yours::read(source, &amend::others(w.yours.types()), w.yours.types().ptr());
    let mut also = vec![];
    for (home, was, is) in &sources {
        let (old, new) = (read(was), read(is));
        d = text_changed(d, &old, &new, names);
        if *home != w.home {
            continue;
        }
        match (old.class(names.0), new.class(names.1)) {
            (Ok(a), Ok(b)) => {
                if a.size != b.size {
                    d = d.change("Size", format!("0x{:X} bytes", a.size), format!("0x{:X} bytes", b.size));
                }
                let moved = moves(&a, &b);
                if !moved.is_empty() {
                    d = d.line("Moves", moved);
                }
            }
            (_, Ok(b)) => d = d.line("Size", format!("0x{:X} bytes", b.size)),
            _ => {}
        }
        also.extend(elsewhere(&old, &new, names.1));
    }
    if !also.is_empty() {
        d = d.line("Also", also.join("\n"));
    }
    let mut homes = vec![&w.home];
    for (h, _) in &p.touched {
        if !homes.contains(&h) {
            homes.push(h);
        }
    }
    let kept = |h: &Home| match h {
        // Two files can be called the same.
        Home::File(path) if homes.iter().filter(|x| kept_with(app, x) == kept_with(app, h)).count() > 1 => self::path(path),
        h => kept_with(app, h),
    };
    // What is said elsewhere about the class, one line for each kind. Notes of other files are named after theirs,
    // since each file has a place of the same number.
    let mut more: Vec<(&'static str, Vec<String>, Vec<String>)> = vec![];
    for (label, was, is) in p.touched.iter().filter_map(|(h, t)| said_of(app, t).map(|s| (h, s))).map(|(h, (label, was, is))| {
        let front = match h {
            h if *h == w.home => String::new(),
            Home::Own(_) => "memory of no file, ".into(),
            h => format!("{}, ", kept(h)),
        };
        let named = |t: String| if t.is_empty() { t } else { format!("{front}{t}") };
        (label, named(was), named(is))
    }) {
        match more.iter_mut().find(|m| m.0 == label) {
            Some(m) => _ = (m.1.push(was), m.2.push(is)),
            None => more.push((label, vec![was], vec![is])),
        }
    }
    for (label, was, is) in more {
        let one = |all: Vec<String>| whole(&all.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n"));
        d = d.change(label, one(was), one(is));
    }
    let all: Vec<String> = homes.iter().map(|h| kept(h)).collect();
    // `Touched` is said in full by its fields, whatever of it is shown.
    Ok(d.line("Kept with", all.join(", ")).exact(format!("{:?}", p.touched)))
}

/// Open an object among the classes.
fn add_object(app: &App, a: &Args) -> Result<Deed, String> {
    let w = looks::written(app)?;
    let (at, ty) = (a.text("at").unwrap_or_default().trim().to_string(), named(a.text("class").unwrap_or_default())?);
    if !ty.is_empty() {
        let t = types::parse::expr(&ty, w.yours.types()).map_err(|e| format!("{e}. `edit_class` makes a class"))?;
        if w.yours.types().size_of(&t) == 0 {
            return Err(format!("{} has no size, so there is nothing to show", clean(&ty)));
        }
    }
    let act = classes::Act::Open { at: at.clone(), ty: ty.clone() };
    let p = commit::planned(app, w.id, &act)?;
    // In the document it is opened in, which is not that of the program if another file is in front.
    let there = w.address(app, &at).ok().map(|va| looks::place_in(app, w.doc, va));
    let (before, now) = match p.touched.first() {
        Some((_, Touched::Object(was, is))) => (was.clone(), is.clone()),
        _ => (None, None),
    };
    let id = w.id;
    let title = if ty.is_empty() { "Open an object in Classes".into() } else { format!("Open {} in Classes", clean(&ty)) };
    let d = Deed::new(title, move |app, ctx| {
        let done = |_: &App, _: &str| "It is open in Classes. `read_class` reads it, and `show_view` brings the view up".into();
        carried(app, ctx, id, act, |_| Some(Ok(())), |why| format!("It was not opened: {why}"), done)
    })
    .line("At", whole(&at));
    let d = d.line("Now", there.unwrap_or("nowhere, as this cannot be worked out now".into()));
    let d = match now.as_ref().filter(|o| o.at != at) {
        Some(o) => d.line("Kept as", whole(&o.at)),
        None => d,
    };
    let d = match before.filter(|o| Some(&o.ty) != now.as_ref().map(|n| &n.ty)) {
        Some(o) => d.change("Class", whole(&o.ty), ty),
        None if ty.is_empty() => d,
        None => d.line("Class", ty),
    };
    Ok(d.line("Kept with", kept_with(app, &w.home)).exact(format!("{:?}", p.touched)))
}

// ---------------------------------------------------------------- Every tool

/// Work out what a call means. Nothing is done yet. `Err` is for the assistant.
pub fn plan(app: &App, tool: &Tool, args: &Map<String, Value>) -> Result<Deed, String> {
    let a = Args(args);
    let owned = |n: &str| a.text(n).map(String::from);
    let at = owned("at");
    // Reading: the title says what is read, for the row in the conversation.
    let looks = |title: String, f: Box<dyn FnOnce(&App) -> Result<String, String>>| Ok(Deed::now(title, move |app, _| f(app)));
    let place = |t: &Option<String>| spot(app, t.as_deref()).map_or_else(|_| t.as_deref().map(clean).unwrap_or_default(), |s| called(app, &s));
    let slow = |title: String, work: looks::Work| Ok(Deed::new(title, move |_, ctx| job(ctx, work)));
    let filtered = |what: &str| a.text("filter").map_or(what.to_string(), |f| format!("{what} with {:?}", clean(f)));
    match tool.name {
        // ---- Look
        "state" => looks("Look at what is going on".into(), Box::new(|app| Ok(state(app)))),
        "file_info" => looks("Read the headers".into(), Box::new(file_info)),
        "read_memory" => {
            let n = a.count(256, 4096);
            looks(format!("Read 0x{n:X} bytes at {}", place(&at)), Box::new(move |app| read_memory(app, at.as_deref(), n)))
        }
        "read_type" => {
            let ty = owned("type").unwrap_or_default();
            looks(format!("Read {} as {}", place(&at), clean(&ty)), Box::new(move |app| read_type(app, at.as_deref().unwrap_or_default(), &ty)))
        }
        "evaluate" => {
            let t = owned("expression").unwrap_or_default();
            looks(format!("Work out {}", clean(&t)), Box::new(move |app| evaluate(app, &t)))
        }
        "disassemble" => {
            let (n, whole) = (a.count(40, 300), a.flag("function") == Some(true));
            looks(format!("Read the code at {}", place(&at)), Box::new(move |app| disassemble(app, at.as_deref(), n, whole)))
        }
        "decompile" => {
            let s = function(app, &spot(app, at.as_deref())?)?;
            let va = app.docs[s.doc].va(s.at).ok_or("There is no code here")?;
            let (title, slide) = (called(app, &s), slide(app, s.doc));
            Ok(Deed::new(format!("Read {title} as C"), move |app, ctx| {
                let Some(mut j) = source::written(app, ctx, s.doc, va).map(Some) else { return Next::Done(Answer::error("There is no code here")) };
                Next::Wait(Box::new(move |_, _| match j.as_ref()?.poll() {
                    jobs::Poll::Pending => None,
                    jobs::Poll::Ready(r) => {
                        j = None;
                        Some(r.map(|p| format!("{title}, with the address that each line begins at\n{}", pseudocode(&p, slide))).map_err(|e| format!("{e} Use `disassemble`")).into())
                    }
                    jobs::Poll::Failed => Some(Answer::error("The decompiler failed. Use `disassemble`")),
                }))
            }))
        }
        "symbols" => {
            let (f, kind, skip) = (owned("filter"), owned("kind").unwrap_or("any".into()), a.skip());
            slow(filtered("List names"), symbols(app, f, kind, skip)?)
        }
        "strings" => slow(filtered("List texts"), strings(app, a.text("filter"), a.skip())?),
        "search" => {
            let (p, live) = (a.text("pattern").unwrap_or_default(), a.text("in") == Some("memory"));
            slow(format!("Search {} for {}", if live { "the memory" } else { "the file" }, clean(p)), search(app, p, a.text("as").unwrap_or("hex"), live, a.skip())?)
        }
        "references" => slow(format!("Find what refers to {}", place(&at)), references(app, a.text("at"))?),
        "registers" => {
            let all = a.flag("all") == Some(true);
            looks("Read the registers".into(), Box::new(move |app| registers(app, all)))
        }
        "stack" => {
            let n = a.count(24, 256);
            looks("Read the stack".into(), Box::new(move |app| stack(app, n)))
        }
        "threads" => looks("List the threads".into(), Box::new(threads)),
        "modules" => {
            let f = owned("filter");
            looks(filtered("List modules"), Box::new(move |app| modules(app, f.as_deref())))
        }
        "memory_map" => {
            let (f, skip) = (owned("filter").unwrap_or_default(), a.skip());
            looks("Read the memory map".into(), Box::new(move |app| memory_map(app, &f, skip)))
        }
        "breakpoints" => looks("List the breakpoints".into(), Box::new(|app| Ok(breakpoints(app)))),
        "log" => {
            let (f, n) = (owned("filter"), a.count(60, 400));
            looks("Read the log".into(), Box::new(move |app| Ok(log(app, n, f.as_deref()))))
        }
        "list_classes" => {
            let (f, skip) = (owned("filter"), a.skip());
            looks(filtered("List classes"), Box::new(move |app| list_classes(app, f.as_deref(), skip)))
        }
        "read_class" => {
            let (class, skip) = (owned("class").unwrap_or_default(), a.skip());
            let there = at.as_deref().map(|t| looks::written(app).and_then(|w| w.place(app, t)).map_or_else(|_| clean(t), |(doc, va)| looks::place_in(app, doc, va)));
            let title = format!("Read the class {}{}", clean(&class), there.map_or(String::new(), |t| format!(" at {t}")));
            looks(title, Box::new(move |app| read_class(app, &class, at.as_deref(), skip)))
        }
        "wait_for_stop" => {
            debugged(app)?;
            let time = a.time();
            Ok(Deed::new("Wait for the program to stop", move |app, _| {
                if app.debug.view().is_some_and(|v| v.stopped()) {
                    return Next::Done(Answer::ok(fit(situation(app, false))));
                }
                stop(Mark::of(app), time)
            }))
        }

        // ---- Show
        "go_to" => {
            let (s, n) = (spot(app, a.text("at"))?, a.number("count").unwrap_or(1));
            Ok(Deed::now(format!("Go to {}", called(app, &s)), move |app, ctx| {
                let now = ctx.input(|i| i.time);
                app.active = s.doc;
                let len = app.docs[s.doc].len();
                app.docs[s.doc].jump(s.at..s.at.saturating_add(n.max(1)).min(len), n > 1, now);
                Ok(format!("The user sees {} now", called(app, &s)))
            }))
        }
        "show_view" => {
            let name = owned("view").unwrap_or_default();
            let v = view(&name).ok_or(format!("There is no view {}", clean(&name)))?;
            Ok(Deed::now(format!("Show {}", v.label()), move |app, _| {
                app.may_show(v)?;
                // The keyboard stays where the user has it.
                app.arrange(move |p, _| p.present(v));
                Ok(format!("{} is shown", v.label()))
            }))
        }
        "switch_file" => {
            let t = a.text("file").unwrap_or_default().trim();
            let i = t.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < app.docs.len());
            let i = i.or_else(|| app.docs.iter().position(|d| d.name.eq_ignore_ascii_case(t))).ok_or(format!("There is no open file `{t}`. `state` lists them"))?;
            Ok(Deed::now(format!("Switch to {}", clean(&app.docs[i].name)), move |app, ctx| {
                app.act(ctx, Action::Activate(i));
                Ok(state(app))
            }))
        }

        // ---- Note
        "rename" | "set_prototype" => {
            let proto = tool.name == "set_prototype";
            let mut s = spot(app, a.text("at"))?;
            if proto {
                s = function(app, &s)?;
            }
            let d = &app.docs[s.doc];
            let va = d.va(s.at).ok_or("Only addresses in a program can be named. Use `bookmark`")?;
            let text = named(a.text(if proto { "prototype" } else { "name" }).unwrap_or_default())?;
            if proto && !text.is_empty() {
                call::parse(&text, &d.know.types, d.arch().0.ptr_size() as u32 * 8)?;
            }
            let what = if proto { "prototype" } else { "name" };
            let title = if text.is_empty() { format!("Take back the {what} of {}", called(app, &s)) } else if proto { format!("Set the prototype of {}", called(app, &s)) } else { format!("Name {}", called(app, &s)) };
            let action = if proto { Action::SetProto(va, text.clone()) } else { Action::Rename(va, text.clone()) };
            let deed = noted(title, s.doc, action);
            Ok(if text.is_empty() { deed } else { deed.line(if proto { "Prototype" } else { "Name" }, text) })
        }
        "comment" => {
            let s = spot(app, a.text("at"))?;
            let text: String = a.text("text").unwrap_or_default().chars().filter(|c| *c == '\n' || !c.is_control()).take(2000).collect();
            let deed = noted(if text.is_empty() { format!("Remove the comment at {}", called(app, &s)) } else { format!("Comment {}", called(app, &s)) }, s.doc, Action::Note(s.at, text.clone()));
            Ok(match app.docs[s.doc].know.notes.get(&s.at) {
                Some(old) => deed.change("Comment", whole(old), whole(&text)),
                None => deed.line("Comment", whole(&text)),
            })
        }
        "set_type" => {
            let s = spot(app, a.text("at"))?;
            let (ty, name) = (named(a.text("type").unwrap_or_default())?, named(a.text("name").unwrap_or_default())?);
            types::parse::expr(&ty, &app.docs[s.doc].know.types)?;
            let deed = noted(format!("Say what is at {}", called(app, &s)), s.doc, Action::SetType(s.at, ty.clone(), name.clone())).line("Type", ty);
            Ok(if name.is_empty() { deed } else { deed.line("Name", name) })
        }
        "declare_types" => {
            // They are kept with the classes, so that both speak of the same types. While a program runs that is
            // its main module, whichever of its files is in front.
            let id = classes::subject(app).ok_or("No file is open")?;
            let home = classes::home(app, id).ok_or("The file was closed")?;
            let source = |app: &App, home: &Home| app.project_at(home).map(|p| p.source.clone()).unwrap_or_default();
            let (new, replace) = (a.text("source").unwrap_or_default().trim().to_string(), a.flag("replace") == Some(true));
            let was = Some(source(app, &home)).filter(|s| replace && !s.trim().is_empty());
            let (lost, kept, agreed) = (was.is_some(), kept_with(app, &home), was.clone());
            let exact = (new.clone(), was, format!("{home:?}"));
            let (title, shown) = (if replace { "Replace the declared types" } else { "Declare types" }, whole(&new));
            let unread = |why: String| format!("Not declared, since they cannot be read: {why}");
            let deed = Deed::new(title, move |app, ctx| {
                if !replace {
                    let act = classes::Act::Append { doc: Some(id), text: new };
                    let trial = act.clone();
                    // They are read at once, and may stand on types of Windows or a PDB that are only there now.
                    let ready = move |app: &App| match app.docs.iter().find(|d| d.id == id) {
                        Some(d) if d.describing() => None,
                        Some(_) => Some(commit::planned(app, id, &trial).map(|_| ()).map_err(&unread)),
                        None => Some(Err("The file was closed".into())),
                    };
                    let done = |_: &App, t: &str| format!("Declared. Use them with `read_type`, `set_type` and `edit_class`{}", if t == SOON { ". Names and types are still being put together, so not every tool may know them yet" } else { "" });
                    return carried(app, ctx, id, act, ready, |why| format!("Not declared: {why}"), done);
                }
                let (start, mut old) = (Instant::now(), None);
                Next::Wait(Box::new(move |app, ctx| {
                    // Another one may have its place by now.
                    let Some(i) = app.docs.iter().position(|d| d.id == id) else { return Some(Answer::error("The file was closed")) };
                    if old.is_none() {
                        // A change that is on its way would be lost, or come into the new ones.
                        if app.classes.history.busy() {
                            again(ctx);
                            return (start.elapsed() > LONG).then(|| Answer::error(unchanged("Another change of the classes is still being worked out. Try again later".into())));
                        }
                        let now = source(app, &home);
                        if agreed.as_ref().is_some_and(|a| *a != now) || agreed.is_none() && !now.trim().is_empty() {
                            return Some(Answer::error(unchanged("The declarations were changed meanwhile. Look again".into())));
                        }
                        old = Some(now);
                        app.correct_in(i, ctx, Action::SetSource(new.clone()));
                        return None;
                    }
                    if app.docs[i].describing() {
                        return None;
                    }
                    let why = app.docs[i].know.error.clone();
                    if why.is_empty() {
                        return Some(Answer::ok("Declared. Use them with `read_type`, `set_type` and `edit_class`"));
                    }
                    // Those that worked before are worth more than those that do not, unless somebody has
                    // changed them since.
                    if source(app, &home) == new {
                        app.correct_in(i, ctx, Action::SetSource(old.take().unwrap_or_default()));
                    }
                    Some(Answer::error(unread(why)))
                }))
            });
            let deed = deed.line("In C", shown);
            Ok(if lost { deed.line("Also", "removes those you have declared before") } else { deed }.line("Kept with", kept).exact(exact))
        }
        "bookmark" => {
            let (s, name, n) = (spot(app, a.text("at"))?, named(a.text("name").unwrap_or_default())?, a.number("count").unwrap_or(1).max(1));
            let d = &app.docs[s.doc];
            let b = Bookmark { start: s.at, end: s.at.saturating_add(n).min(d.len()), name: name.clone() };
            let old = d.bookmarks.iter().find(|x| x.start == b.start).map(|x| clean(&x.name));
            let deed = Deed::now(format!("Bookmark {}", called(app, &s)), move |app, _| {
                let all = &mut app.docs[s.doc].bookmarks;
                all.retain(|x| x.start != b.start);
                all.push(b);
                all.sort_by_key(|b| b.start);
                Ok("Bookmarked".into())
            });
            Ok(match old {
                Some(old) => deed.change("Name", old, name),
                None => deed.line("Name", name),
            })
        }

        "edit_class" => {
            let w = looks::written(app)?;
            let (title, act) = edit_class(&w, &a)?;
            let class = match &act {
                classes::Act::Change { class, .. } => class.clone(),
                _ => a.text("class").unwrap_or_default().trim().into(),
            };
            classed(app, &w, title, (&class, &class), act)
        }
        "rename_class" | "remove_class" => {
            let w = looks::written(app)?;
            let class = w.yours.class(a.text("class").unwrap_or_default().trim()).map_err(|e| e.to_string())?.name.clone();
            if tool.name == "remove_class" {
                let d = classed(app, &w, format!("Remove the class {}", clean(&class)), (&class, &class), classes::Act::RemoveClass(class.clone()))?;
                // Those keep pointers to something that nobody knows any more.
                let left = amend::remove(&w.yours, &class).map_or(vec![], |r| r.also);
                return Ok(if left.is_empty() { d } else { d.line("Left", format!("{} still point{} to it", left.iter().map(|n| clean(n)).collect::<Vec<_>>().join(", "), if left.len() == 1 { "s" } else { "" })) });
            }
            let new = a.text("name").unwrap_or_default().trim().to_string();
            classed(app, &w, format!("Rename the class {} to {}", clean(&class), clean(&new)), (&class, &new), classes::Act::RenameClass { old: class.clone(), new: new.clone() })
        }
        "add_object" => add_object(app, &a),

        // ---- Points
        "set_breakpoint" => set_breakpoint(app, &a),
        "change_breakpoint" => {
            let (n, old) = numbered(app, &a)?;
            looks::reachable(app, &old.place)?;
            let mut b = old.clone();
            b.enabled = a.flag("enabled").unwrap_or(b.enabled);
            b.condition = a.text("condition").map_or(b.condition, |c| c.trim().into());
            if b == old {
                return Err("There is nothing to change. Give `enabled` or `condition`".into());
            }
            check(app, &b, memory(app).map_or_else(|| file(app), Ok)?)?;
            let deed = {
                let b = b.clone();
                Deed::new(format!("Change breakpoint {n} at {}", placed(app, &old.place)), move |app, _| {
                    let armed = app.debug.debugged();
                    session::exchange(app, if armed { n as usize } else { n as usize - 1 }, b.clone());
                    let same = move |app: &App| points(app).into_iter().find(|p| p.0 == n).filter(|p| p.1.enabled == b.enabled && p.1.condition == b.condition);
                    let done = same.clone();
                    until(move |app| done(app).is_some(), move |app| same(app).map(|(n, x, a)| point(app, n, &x, a.as_ref())).ok_or("It was not changed".into()))
                })
            };
            let deed = if b.enabled != old.enabled { deed.line("Turns", if b.enabled { "on" } else { "off" }) } else { deed };
            Ok(if b.condition != old.condition { deed.change("When", whole(&old.condition), whole(&b.condition)) } else { deed })
        }
        "remove_breakpoint" => {
            let (n, b) = numbered(app, &a)?;
            looks::reachable(app, &b.place)?;
            let (when, log) = (whole(&b.condition), whole(&b.log));
            let deed = Deed::now(format!("Remove breakpoint {n} at {}", placed(app, &b.place)), move |app, _| {
                if app.debug.debugged() {
                    app.send(Command::RemoveBreakpoint(n));
                } else if app.debug.breakpoints.get(n as usize - 1) == Some(&b) {
                    app.debug.breakpoints.remove(n as usize - 1);
                }
                Ok("Removed. The numbers of others may have changed".into())
            });
            let deed = if when.is_empty() { deed } else { deed.line("When", when) };
            Ok(if log.is_empty() { deed } else { deed.line("Writes", log) })
        }

        // ---- Run
        "continue" => {
            stopped(app)?;
            let pass = a.flag("pass_exception") == Some(true);
            let d = runs("Continue the program", a.time(), move || if pass { Command::ContinueWithException } else { Command::Continue });
            Ok(if pass { d.line("Also", "gives the exception to the program") } else { d })
        }
        "pause" => {
            if debugged(app)?.stopped() {
                return Err("The program is stopped already".into());
            }
            Ok(runs("Pause the program", Duration::from_secs(5), || Command::Pause))
        }
        "step" => {
            stopped(app)?;
            let how = match a.text("how") {
                Some("into") => "into",
                Some("out") => "out",
                _ => "over",
            };
            Ok(steps(how, a.count(1, 200), a.time()))
        }
        "run_to" => {
            let v = stopped(app)?;
            let va = address_in(app, a.text("at"))?;
            if v.ip() == Some(va) {
                return Err("The program is there already. To get there once more, set a breakpoint and continue".into());
            }
            Ok(runs(format!("Run to {}", place(&at)), a.time(), move || Command::RunTo(va)))
        }
        "run_until" => {
            stopped(app)?;
            let text = a.text("expression").unwrap_or_default();
            let i = memory(app).ok_or("The memory of the program was not shown yet. Try again")?;
            let look: Look = app.debug.look();
            let asking = session::Asking::new(&app.docs[i], &look);
            let ask = asking.read(text).map_err(|e| format!("`{text}`: {}", e.text))?;
            Ok(runs(format!("Run until {}", clean(text)), a.time(), move || Command::RunUntil(ask)).line("Until", whole(text)))
        }
        "run_to_own_code" => {
            stopped(app)?;
            Ok(runs("Run back to the program's own code", a.time(), || Command::RunOut))
        }
        "select_thread" => {
            let n = a.number("thread").unwrap_or_default() as u32;
            let v = debugged(app)?;
            v.threads.iter().find(|t| t.id == n).ok_or(format!("There is no thread {n}. `threads` lists them"))?;
            Ok(Deed::new(format!("Select thread {n}"), move |app, _| {
                app.send(Command::SelectThread(n));
                until(move |app| app.debug.look().now.is_some_and(|v| v.thread == n), |app| Ok(situation(app, true)))
            }))
        }

        // ---- Change
        "set_register" => {
            let v = stopped(app)?;
            let (name, text) = (a.text("register").unwrap_or_default().trim(), a.text("value").unwrap_or_default());
            let r = v.registers.iter().find(|r| r.name.eq_ignore_ascii_case(name)).ok_or(format!("There is no register `{name}`. Parts such as eax are set through the whole one"))?;
            let (name, new, old, size) = (r.name, number(app, text)?, r.value, r.size);
            let bits = if size == 0 { 1 } else { size as u32 * 8 };
            if bits < 128 && new >> bits != 0 {
                return Err(format!("0x{new:X} is too large for {name}"));
            }
            Ok(Deed::new(format!("Set {name} to {new:X}"), move |app, _| {
                app.send(Command::SetRegister(name.into(), new));
                let now = move |app: &App| app.debug.look().now.and_then(|v| v.registers.iter().find(|r| r.name == name).map(|r| r.value));
                until(move |app| now(app) == Some(new), move |app| if now(app) == Some(new) { Ok(format!("{name} is {new:X} now")) } else { Err(format!("{name} did not take this value. It is {:X}", now(app).unwrap_or_default())) })
            })
            .change("Value", format!("{old:X}{}", meaning(app, old as u64)), format!("{new:X}{}", meaning(app, new as u64))))
        }
        "write_memory" => {
            if alive(app)?.readonly {
                return Err("Windows does not let hexed write to this program".into());
            }
            let s = spot(app, a.text("at"))?;
            let va = s.va.ok_or("This place has no address in the program")?;
            let m = app.debug.memory().ok_or("The memory of the program cannot be read")?;
            let (new, said) = wanted(app, &a, &s)?;
            let old = read(&*m, va, new.len());
            if old.len() < new.len() {
                return Err(format!("Only 0x{:X} bytes at 0x{va:X} belong to the program", old.len()));
            }
            let n = new.len();
            let d = {
                let new = new.clone();
                Deed::new(format!("Write {n} byte{} at {}", if n == 1 { "" } else { "s" }, called(app, &s)), move |app, ctx| {
                    let now = ctx.input(|i| i.time);
                    match app.docs.get_mut(s.doc).filter(|d| d.live.is_some()) {
                        // As if typed there, so that the user can take it back.
                        Some(d) => {
                            d.write(s.at, &new, false, now);
                            app.flush_writes();
                        }
                        None => app.send(Command::Write(va, new.clone())),
                    }
                    let there = move |app: &App| app.debug.memory().is_some_and(|m| read(&*m, va, new.len()) == new);
                    let done = there.clone();
                    until(done, move |app| if there(app) { Ok(format!("Written. {n} bytes at 0x{va:X} are as you wanted")) } else { Err(format!("The memory at 0x{va:X} did not take this. It may be protected, or the program changed it at once")) })
                })
            };
            Ok(bytes_changed(d, app, &s, &old, &new, &said, a.has("assembly")))
        }
        "go_on_from" => {
            let v = stopped(app)?;
            let va = address_in(app, a.text("at"))?;
            if !v.regions.iter().any(|r| r.exec && r.range.contains(&va)) {
                return Err(format!("There is no code at 0x{va:X}"));
            }
            let from = v.ip().and_then(|ip| locate(app, ip)).map_or(String::new(), |s| called(app, &s));
            Ok(Deed::new(format!("Go on from {}", place(&at)), move |app, _| {
                app.send(Command::GoOn(va));
                until(move |app| app.debug.look().now.and_then(|v| v.ip()) == Some(va), |app| Ok(situation(app, false)))
            })
            .change("Next", from, place(&at)))
        }
        "skip_instruction" => {
            let v = stopped(app)?;
            let (ip, pops) = (v.ip().ok_or("Where the program stands is not known")?, session::call_next(app));
            let value = a.text("value").filter(|t| !t.trim().is_empty()).map(|t| address(app, t)).transpose()?;
            let s = locate(app, ip).ok_or("Where the program stands cannot be read")?;
            let text = app.docs[s.doc].insn_at(s.at).map_or(String::new(), |i| i.text());
            if value.is_some() && pops.is_none() {
                return Err(format!("`{text}` is no call, so there is nothing it could return. Leave `value` out"));
            }
            let d = Deed::new(format!("Skip {}", clean(&text)), move |app, _| {
                app.send(Command::Skip { value, pops: pops.flatten() });
                until(move |app| app.debug.look().now.and_then(|v| v.ip()) != Some(ip), |app| Ok(situation(app, false)))
            });
            Ok(match value {
                Some(v) => d.line("Returns", format!("{v:X}")),
                None => d,
            })
        }

        // ---- Edit
        "patch_file" => {
            let mut s = spot(app, a.text("at"))?;
            if app.docs[s.doc].live.is_some() {
                let i = file(app)?;
                let there = s.va.filter(|_| app.docs[i].live.is_none()).and_then(|va| app.docs[i].image.as_ref()?.va_to_offset(va.wrapping_sub(slide(app, i))));
                s = spot_of(app, i, there.ok_or("This address is not in an open file. To change the running program, use `write_memory`")?);
            }
            let (new, said) = wanted(app, &a, &s)?;
            let old = bytes(app, &s, new.len());
            if old.len() < new.len() {
                return Err("The file ends before that. It cannot be made longer".into());
            }
            if old == new {
                return Err("These bytes are there already".into());
            }
            let (n, name) = (new.len(), clean(&app.docs[s.doc].name));
            let d = {
                let (new, id) = (new.clone(), app.docs[s.doc].id);
                Deed::now(format!("Change {n} byte{} of {name} at {}", if n == 1 { "" } else { "s" }, called(app, &s)), move |app, ctx| {
                    let now = ctx.input(|i| i.time);
                    let d = app.docs.iter_mut().find(|d| d.id == id).ok_or("The file was closed")?;
                    d.write(s.at, &new, false, now);
                    let running = app.debug.view().is_some_and(|v| v.alive());
                    Ok(format!("Changed. The file on the disk stays as it is until the user saves{}", if running { ", and so does the running program" } else { "" }))
                })
            };
            Ok(bytes_changed(d, app, &s, &old, &new, &said, a.has("assembly")))
        }
        "undo_patch" => {
            let i = file(app)?;
            let d = &app.docs[i];
            if d.live.is_some() || !d.buffer.can_undo() {
                return Err("There is no change to take back".into());
            }
            let (id, now) = (d.id, d.buffer.last_change());
            let range = now.as_ref().map_or(0..0, |c| c.0.clone());
            let there = d.buffer.view().slice(range.start..range.end.min(range.start + 4096)).to_vec();
            Ok(Deed::now(format!("Take back the last change to {}", clean(&d.name)), move |app, ctx| {
                let now = ctx.input(|i| i.time);
                let d = app.docs.iter_mut().find(|d| d.id == id).ok_or("The file was closed")?;
                d.undo(false, now);
                Ok(format!("Taken back, at offset 0x{:X}", d.view.cursor))
            })
            .line("At", format!("offset 0x{:X}, {} bytes", range.start, range.end - range.start))
            .line("Goes", shown(&there))
            .exact(now))
        }

        // ---- Start
        "launch" => launch(app, &a),
        "restart" => {
            let action = app.debug.again().filter(|_| matches!(app.debug.state.origin, Some(Origin::Launch(_)))).ok_or("hexed has not started a program yet. Use `launch`")?;
            let Action::Launch(l) = &action else { return Err("Use `launch`".into()) };
            let (path, arguments, exact) = (whole(&l.program.display().to_string()), whole(&l.arguments), l.arguments.clone());
            let d = starts(app, "Start the program again".into(), action, a.time()).exact(exact).line("Program", path);
            Ok(if arguments.is_empty() { d } else { d.line("With", arguments) })
        }
        "stop_program" | "detach" => {
            let v = alive(app)?;
            let name = v.program.file_name().map_or("the program".into(), |n| clean(&n.to_string_lossy()));
            let end = tool.name == "stop_program";
            if end && v.looks {
                return Err("The program is only looked at, and hexed does not end what it has not got. `detach` stops looking".into());
            }
            Ok(Deed::new(if end { format!("End {name}") } else if v.looks { format!("Stop looking at {name}") } else { format!("Let {name} go") }, move |app, _| {
                app.send(if end { Command::Stop } else { Command::Detach });
                until(|app| app.debug.view().is_none_or(|v| !v.alive()), |app| Ok(situation(app, false)))
            }))
        }
        "processes" => {
            let f = owned("filter");
            slow(
                filtered("List running programs"),
                Box::new(move |_| {
                    let all: Vec<String> = dbg::processes().iter().filter(|p| matches(&p.name, f.as_deref())).map(|p| format!("{}  {}  {}", p.pid, clean(&p.name), p.arch.label())).collect();
                    Ok(page(&all, 0, "running programs"))
                }),
            )
        }
        "attach" => {
            let pid = a.number("process").unwrap_or_default() as u32;
            if pid == std::process::id() {
                return Err("That is hexed itself".into());
            }
            let p = dbg::processes().into_iter().find(|p| p.pid == pid).ok_or(format!("There is no program {pid}. `processes` lists them"))?;
            let d = starts(app, format!("Attach to {}", clean(&p.name)), Action::Attach(pid), a.time());
            Ok(if p.path.as_os_str().is_empty() { d } else { d.line("Program", whole(&p.path.display().to_string())) }.line("Process", pid.to_string()))
        }

        // ---- Open
        "open_file" => {
            let p = on_disk(a.text("path").unwrap_or_default())?;
            let shown = whole(&p.display().to_string());
            Ok(Deed::new(format!("Open {}", p.file_name().map_or(shown.clone(), |n| clean(&n.to_string_lossy()))), move |app, ctx| {
                if !p.is_file() {
                    return Next::Done(Answer::error("There is no such file"));
                }
                app.open(ctx, p.clone());
                Next::Wait(Box::new(move |app, ctx| {
                    let there = app.docs.iter().find(|d| d.buffer.path.as_ref().is_some_and(|q| session::same_path(&p, q)));
                    match there {
                        Some(d) if d.describing() || d.working() && d.image.is_none() => {}
                        Some(_) => return Some(file_info(app).into()),
                        None if !app.is_opening(&p) => return Some(Answer::error("The file could not be opened")),
                        None => {}
                    }
                    again(ctx);
                    None
                }))
            })
            .line("Path", shown))
        }
        _ => Err(format!("There is no tool {}", tool.name)),
    }
}

/// The view that `show_view` means by a name.
fn view(name: &str) -> Option<Pane> {
    Some(match name {
        "bytes" => Pane::Bytes,
        "disassembly" => Pane::Disassembly,
        "pseudocode" => Pane::Pseudo,
        "inspector" => Pane::Inspector,
        "structure" => Pane::Structure,
        "symbols" => Pane::Symbols,
        "strings" => Pane::Strings,
        "search" => Pane::Search,
        // The other word is from before those were one.
        "types" | "insights" => Pane::Types,
        "registers" => Pane::Registers,
        "stack" => Pane::Stack,
        "calls" => Pane::Calls,
        "breakpoints" => Pane::Breakpoints,
        "threads" => Pane::Threads,
        "modules" => Pane::Modules,
        "memory" => Pane::Memory,
        "log" => Pane::Log,
        "variables" => Pane::Variables,
        "classes" => Pane::Classes,
        _ => return None,
    })
}

/// A correction to what is known of a document, and time for everything to learn of it.
fn noted(title: String, doc: usize, action: Action) -> Deed {
    Deed::new(title, move |app, ctx| {
        app.correct_in(doc, ctx, action);
        until(move |app| app.docs.get(doc).is_none_or(|d| !d.describing()), |_| Ok("Done. It shows everywhere".into()))
    })
}

/// An address of the running program.
fn address_in(app: &App, text: Option<&str>) -> Result<u64, String> {
    spot(app, text).map_or_else(|e| address(app, text.unwrap_or_default()).map_err(|_| e), |s| s.va.ok_or("This place has no address in the program".into()))
}

/// Whether a tool is about the program as it is now, and not about an earlier stop that is shown.
pub fn about_now(t: &Tool) -> bool {
    matches!(t.area, Area::Run | Area::Change | Area::Points | Area::Start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_paths_on_a_drive() {
        let own = std::env::current_exe().unwrap();
        assert!(on_disk(own.to_str().unwrap()).is_ok());
        assert_eq!(on_disk(&path(&own)), Ok(own));
        for bad in ["\\\\server\\share\\x.exe", "//server/share/x.exe", "x.exe", "..\\x.exe", "\\\\.\\PhysicalDrive0", "\\\\?\\C:\\x", "C:x.exe", "C:\\Windows\\win.ini:x", ""] {
            assert!(on_disk(bad).is_err(), "{bad}");
        }
    }

    const TYPES: &str = "typedef struct Player {
    void *table;
    int id;
    float speed; // steps in a second
    BYTE unknown_10[8];
    int health;
    BYTE unknown_1C[4];
    struct Player *target;
    BYTE unknown_28[8];
} Player;

struct Party {
    Player all[2];
    union { int x; float y; } u;
};
";

    fn yours(text: &str) -> Yours {
        Yours::read(text, &Types { libs: vec![types::win32::lib(8).into()] }, 8)
    }

    /// Every line that `edit_class` takes, in all the ways it may be written.
    #[test]
    fn each_line_says_one_change() {
        let y = yours(TYPES);
        let one = |t: &str| edits(t, y.types()).map(|mut e| e.remove(0).2);
        let field = |t: &str| match one(t) {
            Ok(Edit::Field { at, ty, name, note }) => (at, ty.map_or(String::new(), |t| format!("{} {}", t.text, t.size)), name.unwrap_or_default(), note),
            e => panic!("{t}: {e:?}"),
        };
        let some = |t: &str| Some(t.to_string());
        for (text, at, ty, name, note) in [
            ("+18 int health // current hit points", 0x18, "int 4", "health", some("current hit points")),
            ("  +0x18  int health; //", 0x18, "int 4", "health", some("")),
            ("+0n24 int", 0x18, "int 4", "", None),
            ("+18 // hit points", 0x18, "", "", some("hit points")),
            ("+20 Player *target", 0x20, "Player * 8", "target", None),
            ("+20 Player* target", 0x20, "Player* 8", "target", None),
            ("+20 struct Player **target", 0x20, "struct Player ** 8", "target", None),
            ("+20 Player *", 0x20, "Player * 8", "", None),
            ("+30 Player Player", 0x30, "Player 48", "Player", None),
            ("+10 char name[0x10]", 0x10, "char [0x10] 16", "name", None),
            ("+10 char name[10]", 0x10, "char [10] 10", "name", None),
            ("+10 char[16]", 0x10, "char[16] 16", "", None),
            ("+10 float pos[2][3]", 0x10, "float [2][3] 24", "pos", None),
            ("+10 unsigned int flags", 0x10, "unsigned int 4", "flags", None),
            ("+10 unsigned long long", 0x10, "unsigned long long 8", "", None),
            ("+10 LIST_ENTRY links", 0x10, "LIST_ENTRY 16", "links", None),
            ("+10 int64_t money", 0x10, "int64_t 8", "money", None),
            ("+10 const DWORD *flags[2]", 0x10, "const DWORD *[2] 16", "flags", None),
            ("+10 LIST_ENTRY(Player, target) next", 0x10, "LIST_ENTRY(Player, target) 16", "next", None),
            ("+10 http://x y", 0, "", "", None),
        ] {
            if at == 0 {
                assert!(one(text).is_err());
                continue;
            }
            let (a, t, n, c) = field(text);
            assert_eq!((a, t.replace(' ', ""), &*n, &c), (at, ty.replace(' ', ""), name, &note), "{text}");
        }
        // Functions, whatever the way around the name looks like.
        let (_, t, n, _) = field("+8 void (*call)(int, char *)");
        assert!(t.ends_with(" 8") && n == "call", "{t}");
        assert_eq!(field("+8 BOOL (*call)(HWND w)").1, "BOOL (*)(HWND w) 8");
        assert_eq!(one("+20 unknown 8"), Ok(Edit::Unknown { at: 0x20, len: Some(8), note: None }));
        assert_eq!(one("+20 unknown 10 // flags?"), Ok(Edit::Unknown { at: 0x20, len: Some(16), note: some("flags?") }));
        assert_eq!(one("+20 unknown"), Ok(Edit::Unknown { at: 0x20, len: None, note: None }));
        assert_eq!(one("insert +30 8"), Ok(Edit::Insert { at: 0x30, len: 8 }));
        assert_eq!(one("remove 30 0x10"), Ok(Edit::Remove { at: 0x30, len: 16 }));
        for (bad, why) in [
            ("18 int health", "Begin with"),
            ("int health", "Begin with"),
            ("+xyz int health", "not a hexadecimal"),
            ("++18 int health", "not a hexadecimal"),
            ("+18", "Say what is there"),
            ("+18 Enemy *next", "nknown type"),
            ("+18 Enemy", "nknown type"),
            ("+18 Enemy next", "nknown type"),
            ("+18 int a, b", "One field"),
            ("+18 int a : 3", "in the text"),
            ("+18 int a; int b", "in the text"),
            ("+18 struct { int x; } pos", "in the text"),
            ("+18 int health; } Evil; struct Other { int y", "in the text"),
            ("+30 int x = 5", "Of this only `"),
            ("+30 __declspec(align(16)) int x", "Of this only `"),
            ("+30 alignas(16) int x", "Of this only `"),
            ("+30 BOOL (__stdcall *cb)(HWND w)", "Of this only `"),
            ("+18 unknown many", "not a hexadecimal"),
            ("+18 unknown 0", "0 bytes"),
            ("insert +30", "insert +30 8"),
            ("insert +30 8 bytes", "insert +30 8"),
            ("remove +30 FFFFFFFFF", "not a hexadecimal"),
        ] {
            let e = edits(&format!("\n+0 void *table\n{bad}"), y.types()).unwrap_err();
            assert!(e.starts_with("Line 3, `") && e.contains(why) && e.ends_with("Nothing was changed"), "{bad}: {e}");
        }
    }

    /// The steps to `changes`, and the text that all of them together make.
    fn done(text: &str, changes: &str, size: Option<u32>) -> Result<String, String> {
        let y = yours(text);
        let ops = work_through(y.clone(), "Player", &edits(changes, y.types())?, size)?;
        Ok(amend::amend(&y, "Player", &ops, &Expect::default()).unwrap_or_else(|e| panic!("{changes}: together: {e}")).new.source().to_string())
    }

    #[test]
    fn lines_are_carried_out_one_after_the_other() {
        let has = |changes: &str, size, all: &[&str]| {
            let t = done(TYPES, changes, size).unwrap_or_else(|e| panic!("{changes}: {e}"));
            all.iter().for_each(|x| assert!(t.contains(x), "{changes}: no `{x}` in\n{t}"));
            assert!(yours(&t).problems().is_empty(), "{t}");
            t
        };
        has("+10 int armor // new\n+14 float weight", None, &["    int armor; // new\n    float weight;\n    int health;"]);
        has("+18 int hp\n+18 // hit points\n+18 float", None, &["    float hp; // hit points\n"]);
        has("+C float speed //", None, &["    float speed;\n"]);
        has("+18 unknown\n+18 int64_t money", None, &["    BYTE unknown_10[8];\n    int64_t money;\n    struct Player *target;"]);
        // What comes later is where the lines before have put it.
        has("insert +10 8\n+20 float health\n+10 double wealth", None, &["    double wealth;\n    BYTE unknown_18[8];\n    float health;"]);
        has("+28 int\n+2C int\ninsert +10 4\ninsert +10 4\n+30 float // was field_28\n+34 float mine", None, &["float field_30; // was field_28\n    float mine;"]);
        has("remove +10 8\n+10 int hp", Some(0x30), &["    int hp;"]);
        let grown = has("+30 int64_t a\n+38 char b", None, &["    int64_t a;\n    char b;"]);
        assert!(!grown.contains("pragma") && yours(&grown).class("Player").unwrap().size == 0x40, "{grown}");
        assert_eq!(done(TYPES, "+0 void *table\n+20 struct Player *target", Some(0x30)).unwrap(), TYPES, "nothing new");
        for (bad, why) in [
            ("+10 int64_t a\n+14 int b", "Line 2, `+14 int b`: That is in the middle of a at +10"),
            ("+10 int a\n+14 int64_t b", "Line 2, `+14 int64_t b`: This would cover health at +18. Make that unknown first"),
            ("+10 int a\n+14 int health", "Line 2, `+14 int health`: There is a health already"),
            ("+10 int a\n+14 int a", "Line 2, `+14 int a`: There is a a already"),
            ("+1A int a", "in the middle of health at +18"),
            ("remove +1A 2", "in the middle of health"),
            ("+100 unknown 8", "Player ends at +30"),
            ("insert +31 8", "Player ends at +30"),
            ("remove +2C 8", "Player ends at +30"),
            ("+10 Player other", "Player cannot hold itself"),
            ("+10 int while", "Line 1"),
        ] {
            let e = done(TYPES, bad, None).unwrap_err();
            assert!(e.contains(why) && e.ends_with("Nothing was changed"), "{bad}: {e}");
        }
        // Of a function only the text says what it takes.
        let call = has("+8 unknown\n+C unknown\n+8 void (*call)()", None, &["    void (*call)();"]);
        assert!(done(&call, "+8 void (*call)(int, char *)", None).unwrap().contains("    void (*call)(int, char *);"));
        assert_eq!(done(&call, "+8 void (*call)()", None).unwrap(), call);
        // In one go it would end elsewhere than line by line, and so it would miss the size.
        let size = |t: &str| yours(t).class("Player").unwrap().size;
        assert_eq!(size(&done(TYPES, "remove +18 4\n+38 char last", Some(57)).unwrap()), 57);
        assert_eq!(size(&done(TYPES, "remove +18 4\n+38 char last", None).unwrap()), 57);
        assert!(done(TYPES, "", Some(0x20)).unwrap_err().contains("target at +20 would be lost"));
    }

    /// Whatever somebody writes there, it is read or refused, and says the same each time.
    #[test]
    fn no_line_does_harm() {
        let words = ["+18", "+0", "+30", "int", "Player", "*", "health", "[4]", "//", "unknown", "insert", "remove", "8", "FFFFFFFF", "}", "(", ")", ",", "\n", "\n", "é", "\u{202E}", "/*", "#define", "::", "<", "[", "0n"];
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut fine = 0;
        for _ in 0..1500 {
            let text = (0..1 + next(9)).map(|_| words[next(words.len())]).collect::<Vec<_>>().join(" ");
            let r = done(TYPES, &text, None);
            assert_eq!(r, done(TYPES, &text, None));
            if let Ok(t) = r {
                fine += 1;
                assert!(t.ends_with(&TYPES[TYPES.find("struct Party").unwrap()..]) && yours(&t).problems().is_empty(), "{text}: {t}");
            }
        }
        assert!(fine > 5, "{fine}");
    }

    /// Many lines in one call come to the same as a call for each.
    #[test]
    fn one_call_is_as_good_as_many() {
        const ROOM: &str = "typedef struct Player {\n    void *table;\n    BYTE unknown_8[0x10];\n    int health; // hit points\n    BYTE unknown_1C[0x24];\n} Player;\n";
        let mut seed = 11u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let types = ["int", "char", "double", "int64_t", "Player *", "short", "LIST_ENTRY", "float"];
        let (mut fine, mut refused, mut odd) = (0, 0, vec![]);
        for _ in 0..4000 {
            let lines: Vec<String> = (0..2 + next(4)).map(|i| {
                let at = next(0x3C) & if next(3) == 0 { !0 } else { !3 };
                match next(6) {
                    0 => format!("insert +{at:X} {:X}", 1 + next(8)),
                    1 => format!("remove +{at:X} {:X}", [4, 8, 1 + next(8)][next(3)]),
                    2 => format!("+{at:X} unknown"),
                    3 => format!("+{at:X} {}", types[next(types.len())]),
                    _ => format!("+{at:X} {} name_{i} // {i}", types[next(types.len())]),
                }
            }).collect();
            let all = lines.join("\n");
            let size = (next(4) == 0).then(|| 0x30 + next(0x20) as u32);
            let one = match done(ROOM, &all, size) {
                Ok(t) => t,
                Err(e) if e.starts_with("Together") => {
                    odd.push(all);
                    continue;
                }
                Err(e) => {
                    assert!(e.starts_with("Line ") || e.starts_with("The size"), "{all}: {e}");
                    refused += 1;
                    continue;
                }
            };
            fine += 1;
            let mut many = ROOM.to_string();
            for (i, l) in lines.iter().enumerate() {
                many = done(&many, l, size.filter(|_| i + 1 == lines.len())).unwrap_or_else(|e| panic!("{all}: {e}"));
            }
            let (one, many) = (yours(&one).class("Player").unwrap(), yours(&many).class("Player").unwrap());
            let plain = |c: &Class| (c.size, c.pieces.iter().filter(|p| p.what == What::Field).map(|p| (p.offset, p.size, p.ty.clone(), p.comment.clone())).collect::<Vec<_>>());
            assert_eq!(plain(&one), plain(&many), "{all} {size:?}");
            assert!(size.is_none_or(|s| one.size == s), "{all} {size:?}");
        }
        println!("{fine} done, {refused} refused, {} only one by one: {odd:#?}", odd.len());
        assert!(fine > 1000 && odd.len() < 10, "{fine} {refused} {odd:#?}");
    }

    #[test]
    fn a_change_of_a_text_is_shown_in_pieces() {
        let lines = |t: &'static str| t.split(' ').collect::<Vec<_>>();
        assert_eq!(hunks(&lines("a b c d e"), &lines("a x c d y e")), [(1..2, 1..2), (4..4, 4..5)]);
        assert_eq!(hunks(&lines("a b"), &lines("a b")), []);
        assert_eq!(hunks(&[], &lines("a b")), [(0..0, 0..2)]);
        assert_eq!(hunks(&lines("a b c"), &lines("c")), [(0..2, 0..0)]);
        // As many lines as before, too many to look for the best way.
        let (mut a, b) = (vec!["x"; 3000], vec!["x"; 3000]);
        (a[0], a[1500], a[2999]) = ("a", "b", "c");
        assert_eq!(hunks(&a, &b), [(0..1, 0..1), (1500..1501, 1500..1501), (2999..3000, 2999..3000)]);
        // Two small changes far apart in a long class, and one of them adds a line.
        let long: Vec<String> = (0..1500).flat_map(|i| [format!("    int field_{:X};", i * 8), "    // the same everywhere".into()]).collect();
        let a: Vec<&str> = long.iter().map(|l| &**l).collect();
        let mut b = a.clone();
        b[10] = "    int health;";
        b.insert(11, "    BYTE unknown_2C[4];");
        b[2901] = "    float speed;";
        assert_eq!(hunks(&a, &b), [(10..11, 10..12), (2900..2901, 2901..2902)]);
        // Whatever the texts are like, what is left of both is the same.
        let mut seed = 3u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for kinds in [3, 40, 5000] {
            let words: Vec<String> = (0..kinds).map(|i| i.to_string()).collect();
            let a: Vec<&str> = (0..2500).map(|_| &*words[next(kinds)]).collect();
            let mut b = a.clone();
            for _ in 0..30 {
                let (i, w) = (next(b.len()), &*words[next(kinds)]);
                match next(3) {
                    0 => b[i] = w,
                    1 => b.insert(i, w),
                    _ => _ = b.remove(i),
                }
            }
            let (mut i, mut j) = (0, 0);
            for (p, q) in hunks(&a, &b).into_iter().chain([(a.len()..a.len(), b.len()..b.len())]) {
                assert_eq!(a[i..p.start], b[j..q.start]);
                (i, j) = (p.end, q.end);
            }
        }
    }

    #[test]
    fn everything_that_changes_is_in_the_question() {
        let (old, new) = (yours(TYPES), yours(&done(TYPES, "insert +10 8\n+20 float hp", None).unwrap()));
        let d = text_changed(Deed::now("", |_, _| Ok(String::new())), &old, &new, ("Player", "Player"));
        let said: Vec<_> = d.lines.iter().map(|l| (l.was.as_deref().unwrap_or_default(), &*l.text)).collect();
        assert_eq!(said[0], ("+10 BYTE unknown_10[8];\n+18 int health;\n+1C BYTE unknown_1C[4];", "+10 BYTE unknown_10[0x10];\n+20 float hp;\n+24 BYTE unknown_24[4];"), "{said:#?}");
        let c = |y: &Yours| y.class("Player").unwrap();
        assert_eq!(moves(&c(&old), &c(&new)), "target from +20 to +28");
        let new = yours(&done(TYPES, "insert +8 8", None).unwrap());
        assert_eq!(moves(&c(&old), &c(&new)), "id from +8 to +10, and 3 more behind it just as far");
        // What cannot be seen is made visible.
        let odd = yours(&TYPES.replace("steps in", "a\u{202E}b"));
        let d = text_changed(Deed::now("", |_, _| Ok(String::new())), &old, &odd, ("Player", "Player"));
        assert!(d.lines[0].text.contains("a\\u{202E}b"), "{:?}", d.lines);
    }

    /// A class that holds the changed one can be as large as before while its own fields are elsewhere.
    #[test]
    fn the_classes_around_it_are_in_the_question() {
        let old = yours("struct Small { char a; };\nstruct Holder { double d; Small s; char after; };\nstruct Far { struct { Small s; char x; } in; int64_t last; };\nstruct Large { Small s[8]; int n; };\nstruct Other { Small *s; char c; };\n");
        let ops = work_through(old.clone(), "Small", &edits("+1 char b", old.types()).unwrap(), None).unwrap();
        let new = amend::amend(&old, "Small", &ops, &Expect::default()).unwrap().new;
        assert_eq!(elsewhere(&old, &new, "Small"), ["Holder: after from +9 to +A", "Far: in.x from +1 to +2", "Large from 0xC to 0x14 bytes", "Large: n from +8 to +10"]);
    }

    #[test]
    fn done_is_said_when_it_is() {
        assert!([ended(false, false, false), ended(false, true, false), ended(true, true, false)].iter().all(Option::is_none));
        assert_eq!(ended(true, false, false), Some(Ok("Done. It shows everywhere")));
        assert!(ended(true, true, true).unwrap().unwrap().contains("still being put together"));
        assert!(ended(false, false, true).unwrap().is_err() && ended(false, true, true).unwrap().is_err());
    }

    #[test]
    fn every_view_can_be_shown() {
        let t = crate::ai::tools::find("show_view").unwrap();
        let crate::ai::tools::Type::OneOf(all) = t.params[0].ty else { panic!() };
        let views: Vec<Pane> = all.iter().map(|n| view(n).unwrap_or_else(|| panic!("{n}"))).collect();
        assert!(views.iter().enumerate().all(|(i, v)| !views[..i].contains(v)), "{views:?}");
        assert!(views.contains(&Pane::Classes) && view("nothing").is_none());
    }

    #[test]
    fn what_can_be_watched_in_pieces() {
        assert!(near(&Place::Address(0x108), &Place::Address(0x100)) && !near(&Place::Address(0x120), &Place::Address(0x100)));
    }
}
