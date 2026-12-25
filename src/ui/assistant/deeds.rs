//! What each tool does. A call is first worked out as a [`Deed`]: which place it means, what is there now
//! and what will be, in hexed's own words. Only then somebody is asked, and only then it is done.
use super::{looks::{self, *}, places::*};
use crate::{
    ai::{Answer, permit::Area, tools::Tool},
    core::jobs::{self, Job, Token},
    dbg::{self, Breakpoint, Command, FirstStop, Launch, Place, Status, Then, Trigger, View},
    re::{assemble, call, disasm, patch, types},
    ui::{
        app::App,
        classes::{self, commit},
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
use std::{hash::{Hash, Hasher}, path::PathBuf, sync::Arc, time::{Duration, Instant}};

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
            app.act(ctx, Action::SetPoint(None, b.clone()));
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
    let ends = app.debug.view().filter(|v| v.alive()).and_then(|v| v.program.file_name().map(|n| clean(&n.to_string_lossy())));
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
        "wait_for_stop" => {
            alive(app)?;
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
            let v = match &*name {
                "disassembly" => Pane::Disassembly,
                "pseudocode" => Pane::Pseudo,
                "inspector" => Pane::Inspector,
                "structure" => Pane::Structure,
                "symbols" => Pane::Symbols,
                "strings" => Pane::Strings,
                "search" => Pane::Search,
                "types" => Pane::Types,
                "insights" => Pane::Insights,
                "registers" => Pane::Registers,
                "stack" => Pane::Stack,
                "calls" => Pane::Calls,
                "breakpoints" => Pane::Breakpoints,
                "threads" => Pane::Threads,
                "modules" => Pane::Modules,
                "memory" => Pane::Memory,
                "log" => Pane::Log,
                "variables" => Pane::Variables,
                _ => Pane::Bytes,
            };
            Ok(Deed::now(format!("Show {}", v.label()), move |app, _| {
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
            let (i, new) = (file(app)?, a.text("source").unwrap_or_default().trim().to_string());
            let (id, replace) = (app.docs[i].id, a.flag("replace") == Some(true));
            let lost = replace && !app.docs[i].project.source.trim().is_empty();
            let (title, shown) = (if replace { "Replace the declared types" } else { "Declare types" }, whole(&new));
            let unread = |why: &str| Answer::error(format!("Not declared, since they cannot be read: {why}"));
            let deed = Deed::new(title, move |app, ctx| {
                // Another one may have its place by now.
                let Some(i) = app.docs.iter().position(|d| d.id == id) else { return Next::Done(Answer::error("The file was closed")) };
                let mut old = Some(app.docs[i].project.source.clone());
                let mut more = (!replace).then(|| classes::Act::Append { doc: Some(id), text: new.clone() });
                if replace {
                    app.correct_in(i, ctx, Action::SetSource(new.clone()));
                }
                Next::Wait(Box::new(move |app, ctx| {
                    let Some(i) = app.docs.iter().position(|d| d.id == id) else { return Some(Answer::error("The file was closed")) };
                    if app.docs[i].describing() {
                        return None;
                    }
                    // They are read at once, and may stand on types of Windows or a PDB that are only there now.
                    if let Some(more) = more.take() {
                        if let Err(why) = commit::planned(app, id, &more) {
                            return Some(unread(&why));
                        }
                        commit::act(app, ctx, more);
                        return None;
                    }
                    let why = app.docs[i].know.error.clone();
                    // What was added has been read already, and the rest is no fault of it.
                    if why.is_empty() || !replace {
                        return Some(Answer::ok("Declared. Use them with `read_type` and `set_type`"));
                    }
                    // Those that worked before are worth more than those that do not, unless somebody has
                    // changed them since.
                    if app.docs[i].project.source == new {
                        app.correct_in(i, ctx, Action::SetSource(old.take().unwrap_or_default()));
                    }
                    Some(unread(&why))
                }))
            });
            let deed = deed.line("In C", shown);
            Ok(if lost { deed.line("Also", "removes those you have declared before") } else { deed })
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

        // ---- Points
        "set_breakpoint" => set_breakpoint(app, &a),
        "change_breakpoint" => {
            let (n, old) = numbered(app, &a)?;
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
                    let alive = app.debug.view().is_some_and(|v| v.alive());
                    session::exchange(app, if alive { n as usize } else { n as usize - 1 }, b.clone());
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
            let (when, log) = (whole(&b.condition), whole(&b.log));
            let deed = Deed::now(format!("Remove breakpoint {n} at {}", placed(app, &b.place)), move |app, _| {
                if app.debug.view().is_some_and(|v| v.alive()) {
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
            if alive(app)?.stopped() {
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
            let v = alive(app)?;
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
            alive(app)?;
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
            Ok(Deed::new(if end { format!("End {name}") } else { format!("Let {name} go") }, move |app, _| {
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

    #[test]
    fn what_can_be_watched_in_pieces() {
        assert!(near(&Place::Address(0x108), &Place::Address(0x100)) && !near(&Place::Address(0x120), &Place::Address(0x100)));
    }
}
