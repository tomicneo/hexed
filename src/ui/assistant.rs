//! The assistant: who it is, the conversation with it, and what it may do. Every call it makes goes through
//! `gate`, whichever service it came from.
//!
//! A message runs on a thread of its own (`ai::Run`) and its calls come here, where the app is. They are
//! carried out one after the other between frames.
pub mod bubble;
mod deeds;
mod looks;
mod pane;
mod places;
mod prompt;
mod setup;
mod text;

pub use pane::{composer_id, draw, enter};
pub use setup::{Setup, show as setup};

use super::{
    app::App,
    commands::{Cmd, NEEDS},
    doc::Action,
    panes::View,
};
use crate::{
    ai::{
        self, Answer, Call, Event, Kind, Order, Reply, Run, Service, Turn, Usage,
        permit::{self, Area, Grants, Lasts, Rule, Rules},
        tools::{self, Tool},
    },
    dbg::moment::When,
};
use deeds::{Deed, Line, Next, Wait};
use eframe::egui::Context;
use serde_json::{Map, Value, json};
use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};

/// What the user has set up.
#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub services: Vec<Service>,
    /// The one that is asked.
    pub pick: usize,
    pub rules: Rules,
    /// Calls for one message. It cannot go on forever at the cost of the user.
    pub limit: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self { services: vec![], pick: 0, rules: Rules::default(), limit: 60 }
    }
}

impl Config {
    /// Whatever cannot be read is left out, and what is left still counts.
    pub fn load(text: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        let services: Vec<Service> = v.get("services").and_then(Value::as_array).into_iter().flatten().filter_map(|s| serde_json::from_value(s.clone()).ok()).collect();
        let number = |n: &str, usual: u64| v.get(n).and_then(Value::as_u64).unwrap_or(usual);
        Self { pick: (number("pick", 0) as usize).min(services.len().saturating_sub(1)), services, rules: v.get("rules").map(Rules::load).unwrap_or_default(), limit: number("limit", 60).clamp(1, 1000) as u32 }
    }
    pub fn save(&self) -> String {
        json!({"services": self.services, "pick": self.pick, "rules": self.rules.save(), "limit": self.limit}).to_string()
    }
    pub fn service(&self) -> Option<&Service> {
        self.services.get(self.pick)
    }
}

/// How a call is going.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fate {
    Waits,
    Asks,
    Runs,
    Done,
    Failed,
    /// By the user or the rules.
    Refused,
    /// The user stopped everything.
    Stopped,
}

/// Something to see in the conversation.
#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    User { text: String, about: String },
    Said(String),
    Thought(String),
    /// A call: what it does in hexed's words, why in those of the assistant, and what came of it.
    Did { title: String, why: String, lines: Vec<Line>, fate: Fate, answer: String },
    Note { text: String, error: bool },
}

/// A call on its way through the gate.
struct Pending {
    item: usize,
    call: Call,
    reply: Reply,
    stage: Stage,
}

enum Stage {
    New,
    /// The window has to catch up with the program first.
    Held(Instant),
    Asks(Deed),
    Runs(Wait),
}

/// What the user said to a question.
#[derive(Clone, PartialEq, Debug)]
pub enum Verdict {
    Yes { lasts: Lasts, whole: bool },
    /// With what it should do instead, which may be empty.
    No(String),
}

#[derive(Default)]
pub struct State {
    pub config: Config,
    /// The conversation as it is shown.
    pub items: Vec<Item>,
    /// And as the services get it.
    turns: Vec<Turn>,
    /// Under which name Claude Code knows it, and how much of it.
    session: Option<(String, usize)>,
    pub grants: Grants,
    run: Option<Run>,
    /// Since when it works on this message.
    since: Option<Instant>,
    queue: VecDeque<Pending>,
    /// Calls of this message.
    calls: u32,
    /// How often it went on after the limit, and at which point of the conversation it last did.
    over: (u32, usize),
    /// What came of the calls of this message, for when the service is not told any more.
    done: Vec<(Call, Answer)>,
    /// What it has said since the last whole turn.
    partial: String,
    pub used: Usage,
    /// Typed and not sent.
    pub draft: String,
    /// Sent while it was still busy with the message before.
    pub next: Option<String>,
    pub ask: bubble::Bubble,
    pub setup: Option<Setup>,
    pane: pane::Pane,
}

impl State {
    pub fn new(settings: &str) -> Self {
        Self { config: Config::load(settings), ..Default::default() }
    }
    pub fn busy(&self) -> bool {
        self.run.is_some()
    }
    /// The question that waits for the user: the tool, what it would do, and how many calls wait behind it.
    pub fn question(&self) -> Option<Question<'_>> {
        let p = self.queue.front()?;
        let Stage::Asks(d) = &p.stage else { return None };
        let why = p.call.args.get(tools::WHY).and_then(Value::as_str).map(places::clean).unwrap_or_default();
        Some(Question { tool: tools::find(&p.call.name)?, deed: d, why, behind: self.queue.len() - 1, item: p.item })
    }
    fn note(&mut self, text: impl Into<String>, error: bool) {
        self.items.push(Item::Note { text: text.into(), error });
    }
}

pub struct Question<'a> {
    pub tool: &'static Tool,
    deed: &'a Deed,
    pub why: String,
    pub behind: usize,
    /// Tells one question from the next.
    pub item: usize,
}

impl Question<'_> {
    pub fn title(&self) -> &str {
        &self.deed.title
    }
}

// ---------------------------------------------------------------- The conversation

/// Send a message, or keep it until the one before is answered. `more` is only for the assistant.
fn send(app: &mut App, ctx: &Context, text: String, more: &str) {
    let text = text.trim().to_string();
    if text.is_empty() {
        return;
    }
    if app.assistant.busy() {
        app.assistant.next = Some(match app.assistant.next.take() {
            Some(before) => format!("{before}\n\n{text}"),
            None => text,
        });
        return;
    }
    let Some(service) = app.assistant.config.service().cloned() else {
        app.assistant.draft = text;
        return open_setup(app);
    };
    if let Some(why) = service.lacks() {
        app.assistant.draft = text;
        app.say(ctx, format!("{} is not ready. {why}", service.name), true);
        return open_setup(app);
    }
    let Some(folder) = folder(&service) else { return app.say(ctx, "There is no folder where Claude Code could run", true) };
    let state = looks::state(app);
    let about = about(app);
    let a = &mut app.assistant;
    let more = if more.is_empty() { String::new() } else { format!("\n{more}") };
    a.turns.push(Turn::User(format!("<state>\n{}{}\n</state>\n\n{text}", tame(&places::visible(&state)), tame(&places::visible(&more)))));
    a.items.push(Item::User { text, about });
    (a.calls, a.over, a.since) = (0, (0, 0), Some(Instant::now()));
    a.done.clear();
    a.partial.clear();
    let rules = &a.config.rules;
    // What it may never do is not even offered.
    let tools = tools::ALL.iter().filter(|t| rules.of(t) != Rule::Never).collect();
    let order = Order { system: prompt::system(service.kind), service, turns: a.turns.clone(), session: a.session.clone(), folder, tools };
    let window = ctx.clone();
    a.run = Some(Run::start(order, move || window.request_repaint()));
    a.pane.follow();
}

/// Text from a program must not end the part it is quoted in.
fn tame(t: &str) -> String {
    t.replace("</state", "<\u{200B}/state")
}

/// Where Claude Code runs. An empty folder, so that nothing of the user's is taken for part of a project.
fn folder(s: &Service) -> Option<PathBuf> {
    if s.kind != Kind::Claude {
        return Some(PathBuf::new());
    }
    let f = eframe::storage_dir("hexed").unwrap_or_else(std::env::temp_dir).join("assistant");
    std::fs::create_dir_all(&f).ok().map(|_| f)
}

/// What goes along with a message, in a few words for the user.
fn about(app: &App) -> String {
    let mut all = vec![];
    if let Some(d) = app.doc() {
        let s = places::spot_of(app, app.active, d.focus().start);
        all.push(places::clean(&d.name));
        all.push(places::called(app, &s));
    }
    if let Some(v) = app.debug.view().filter(|v| v.alive()) {
        all.push(if v.stopped() { "stopped program" } else if v.looks { "program that is looked at" } else { "running program" }.into());
    }
    all.join(", ")
}

/// Stop at once. What it has said and done so far stays in the conversation.
pub fn stop(app: &mut App) {
    stop_for(app, "Stopped", false);
}

fn stop_for(app: &mut App, why: &str, error: bool) {
    let a = &mut app.assistant;
    if a.run.take().is_none() {
        return;
    }
    for p in a.queue.drain(..) {
        if let Some(Item::Did { fate, .. }) = a.items.get_mut(p.item) {
            *fate = Fate::Stopped;
        }
        if matches!(p.stage, Stage::Runs(_)) {
            a.done.push((p.call, Answer::error("This was begun, and then the user stopped you. Look how far it got")));
        }
    }
    let said = std::mem::take(&mut a.partial);
    if !said.trim().is_empty() {
        ai::push(&mut a.turns, Turn::Assistant { text: said, calls: vec![], raw: None });
    }
    ai::mend(&mut a.turns, &a.done);
    a.since = None;
    // What was to come next goes back to where it was typed.
    if let Some(t) = a.next.take() {
        a.draft = if a.draft.is_empty() { t } else { format!("{t}\n\n{}", a.draft) };
    }
    a.note(why, error);
}

/// Begin anew. What was allowed for this conversation is over as well.
pub fn anew(app: &mut App) {
    stop(app);
    let a = &mut app.assistant;
    a.items.clear();
    a.turns.clear();
    (a.session, a.next, a.used, a.grants) = (None, None, Usage::default(), Grants::default());
    a.pane.reset();
}

/// Keep what was set up with the settings.
pub fn keep(app: &mut App) {
    app.settings.assistant = app.assistant.config.save();
}

pub fn open_setup(app: &mut App) {
    if app.assistant.setup.is_none() {
        app.assistant.setup = Some(Setup::new(&app.assistant.config));
    }
}

/// The user answers the question that is open.
pub fn answer(app: &mut App, ctx: &Context, v: Verdict) {
    let Some(q) = app.assistant.question() else { return };
    let tool = q.tool;
    let Some(mut p) = app.assistant.queue.pop_front() else { return };
    match v {
        Verdict::No(what) => {
            let what = what.trim();
            let said = if what.is_empty() { "The user said no. Do not try to get the same done in another way. If you cannot go on without it, say so".into() } else { format!("The user said no: {what}") };
            finish(app, p, Answer::error(said), Fate::Refused);
        }
        Verdict::Yes { lasts, whole } => {
            let a = &mut app.assistant;
            permit::allow(&mut a.config.rules, &mut a.grants, tool, lasts, whole);
            if lasts == Lasts::Always {
                keep(app);
            }
            // Meanwhile the place may have become another one.
            match plan(app, tool, &p.call) {
                Err(e) => return finish(app, p, Answer::error(e), Fate::Failed),
                Ok(d) if !matches!(&p.stage, Stage::Asks(old) if old.is(&d)) => {
                    show(app, p.item, &d, Fate::Asks);
                    p.stage = Stage::Asks(d);
                }
                Ok(d) => {
                    show(app, p.item, &d, Fate::Runs);
                    return begin(app, ctx, p, d);
                }
            }
            app.assistant.queue.push_front(p);
        }
    }
    ctx.request_repaint();
}

// ---------------------------------------------------------------- The gate

/// Take in what the assistant says and carry out what it asks for. Once a frame.
pub fn poll(app: &mut App, ctx: &Context) {
    while let Some(e) = app.assistant.run.as_ref().and_then(Run::next) {
        take(app, ctx, e);
    }
    // One call after the other. A few of them per frame, since most are over at once.
    for _ in 0..8 {
        let Some(p) = app.assistant.queue.pop_front() else { break };
        if !gate(app, ctx, p) {
            break;
        }
    }
    if !app.assistant.busy() && let Some(text) = app.assistant.next.take() {
        send(app, ctx, text, "");
    }
}

fn take(app: &mut App, ctx: &Context, e: Event) {
    let a = &mut app.assistant;
    match e {
        Event::Text(t) => {
            a.partial.push_str(&t);
            match a.items.last_mut() {
                Some(Item::Said(all)) => all.push_str(&t),
                _ if t.trim().is_empty() => {}
                _ => a.items.push(Item::Said(t.trim_start().into())),
            }
        }
        Event::Thought(t) => match a.items.last_mut() {
            Some(Item::Thought(all)) => all.push_str(&t),
            _ if t.trim().is_empty() => {}
            _ => a.items.push(Item::Thought(t.trim_start().into())),
        },
        Event::Call(call, reply) => {
            let tool = tools::find(&call.name);
            let title = tool.map_or(format!("Unknown tool {}", places::clean(&call.name)), |t| upper(t.label));
            let why = call.args.get(tools::WHY).and_then(Value::as_str).map(places::clean).unwrap_or_default();
            a.items.push(Item::Did { title, why, lines: vec![], fate: Fate::Waits, answer: String::new() });
            a.calls += 1;
            a.queue.push_back(Pending { item: a.items.len() - 1, call, reply, stage: Stage::New });
        }
        Event::Turn(t) => {
            if matches!(t, Turn::Assistant { .. }) {
                a.partial.clear();
            }
            ai::push(&mut a.turns, t);
        }
        Event::Usage(u) => a.used += u,
        Event::Note(t) => a.note(t, false),
        Event::Session(id) => a.session = Some((id, a.turns.len())),
        Event::Done(r) => {
            (a.run, a.since) = (None, None);
            a.partial.clear();
            for p in a.queue.drain(..) {
                if let Some(Item::Did { fate, .. }) = a.items.get_mut(p.item) {
                    *fate = Fate::Stopped;
                }
            }
            ai::mend(&mut a.turns, &a.done);
            let known = a.turns.len();
            match r {
                Ok(()) => a.session.iter_mut().for_each(|s| s.1 = known),
                Err(e) => {
                    // The next message brings the whole conversation along again.
                    a.session = None;
                    a.note(e, true);
                }
            }
            if !ctx.input(|i| i.focused) || !app.panes.is_open(View::Assistant) {
                app.say(ctx, "The assistant is done", false);
            }
        }
    }
}

fn upper(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn show(app: &mut App, item: usize, d: &Deed, now: Fate) {
    if let Some(Item::Did { title, lines, fate, .. }) = app.assistant.items.get_mut(item) {
        (*title, *lines, *fate) = (d.title.clone(), d.lines.clone(), now);
    }
}

/// The call is over. Everything that is told of files and programs goes through here. What the user says to it
/// is no such thing.
fn finish(app: &mut App, p: Pending, mut a: Answer, fate: Fate) {
    if fate != Fate::Refused {
        a.text = places::fit(places::visible(&a.text));
    }
    if let Some(Item::Did { fate: f, answer, .. }) = app.assistant.items.get_mut(p.item) {
        *f = if a.error && fate == Fate::Done { Fate::Failed } else { fate };
        *answer = a.text.clone();
    }
    app.assistant.done.push((p.call, a.clone()));
    p.reply.send(a);
}

/// Work out what a call means, once its arguments are sound.
fn plan(app: &App, tool: &'static Tool, call: &Call) -> Result<Deed, String> {
    let args: Map<String, Value> = tool.check(&call.args)?;
    deeds::plan(app, tool, &args)
}

/// Carry it out, or start to.
fn begin(app: &mut App, ctx: &Context, mut p: Pending, d: Deed) {
    match (d.act)(app, ctx) {
        Next::Done(a) => finish(app, p, a, Fate::Done),
        Next::Wait(w) => {
            p.stage = Stage::Runs(w);
            app.assistant.queue.push_front(p);
            ctx.request_repaint();
        }
    }
}

/// Take a call one step on. Returns whether the next one can go on in the same frame. This is the only way
/// to anything the assistant can do.
fn gate(app: &mut App, ctx: &Context, mut p: Pending) -> bool {
    if p.reply.is_gone() {
        if let Some(Item::Did { fate, .. }) = app.assistant.items.get_mut(p.item) {
            *fate = Fate::Stopped;
        }
        return true;
    }
    let since = match p.stage {
        Stage::New => Instant::now(),
        Stage::Held(t) => t,
        Stage::Asks(_) => {
            app.assistant.queue.push_front(p);
            return false;
        }
        Stage::Runs(ref mut w) => {
            return match w(app, ctx) {
                Some(a) => {
                    finish(app, p, a, Fate::Done);
                    true
                }
                None => {
                    app.assistant.queue.push_front(p);
                    false
                }
            };
        }
    };
    let Some(tool) = tools::find(&p.call.name) else {
        let text = format!("There is no tool {}", p.call.name);
        finish(app, p, Answer::error(text), Fate::Failed);
        return true;
    };
    let a = &app.assistant;
    if a.calls > a.config.limit {
        let text = format!("The limit of {} calls for one message is reached. Say what you have found so far and what is left to do. The user can write to go on", a.config.limit);
        // It is told so and may finish what it began to say. But each time it goes on costs the user.
        let a = &mut app.assistant;
        if a.over.0 == 0 || a.over.1 != a.turns.len() {
            a.over = (a.over.0 + 1, a.turns.len());
        }
        if a.over.0 > 2 {
            app.assistant.queue.push_front(p);
            stop_for(app, "Stopped, since it did not end at the limit of calls for one message", true);
        } else {
            finish(app, p, Answer::error(text), Fate::Refused);
        }
        return true;
    }
    let rule = permit::decide(&a.config.rules, &a.grants, tool);
    if rule == Rule::Never {
        finish(app, p, Answer::error("The user has switched this off for you. Go on without it"), Fate::Refused);
        return true;
    }
    // What is shown may be an earlier stop, and names of a place that was just reached come a little later.
    // So does a change of the classes in a long text, and whatever is worked out before it is about the old ones.
    let past = app.debug.past.when != When::Now && deeds::about_now(tool);
    let describing = tool.area != Area::Start && (app.classes.history.busy() || app.docs.iter().enumerate().any(|(i, d)| (i == app.active || d.live.is_some()) && d.describing()));
    if (past || describing) && since.elapsed() < Duration::from_secs(10) {
        if past {
            app.debug.look_at(When::Now);
        }
        p.stage = Stage::Held(since);
        app.assistant.queue.push_front(p);
        ctx.request_repaint_after(Duration::from_millis(30));
        return false;
    }
    match plan(app, tool, &p.call) {
        // What cannot work is no question for the user.
        Err(e) => {
            finish(app, p, Answer::error(e), Fate::Failed);
            true
        }
        Ok(d) if rule == Rule::Ask => {
            show(app, p.item, &d, Fate::Asks);
            p.stage = Stage::Asks(d);
            app.assistant.queue.push_front(p);
            ctx.request_repaint();
            false
        }
        Ok(d) => {
            show(app, p.item, &d, Fate::Runs);
            begin(app, ctx, p, d);
            // What changes something is seen by the rest of the window before the next one.
            matches!(tool.area, Area::Look)
        }
    }
}

// ---------------------------------------------------------------- Commands

/// The commands of the assistant.
pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    match cmd {
        Cmd::Assistant => {
            app.act(ctx, Action::Reveal(View::Assistant));
            enter(app);
        }
        Cmd::AssistantSetup => open_setup(app),
        Cmd::Explain => explain(app, ctx),
        Cmd::WhyStopped => {
            app.act(ctx, Action::Reveal(View::Assistant));
            let more = around(app);
            send(app, ctx, "Why did the program stop here? Find the cause, not only the place, and explain it.".into(), &more);
        }
        Cmd::AllowOnce if app.assistant.ask.ready(ctx) => answer(app, ctx, Verdict::Yes { lasts: Lasts::Once, whole: false }),
        Cmd::Deny if app.assistant.ask.ready(ctx) => answer(app, ctx, Verdict::No(String::new())),
        Cmd::AllowOnce | Cmd::Deny => {}
        _ => return false,
    }
    true
}

/// Whether a command has anything to do now.
pub fn possible(app: &App, cmd: Cmd) -> Result<(), &'static str> {
    match cmd {
        Cmd::Assistant | Cmd::Explain | Cmd::WhyStopped if app.docs.is_empty() => Err("Open a file first"),
        Cmd::Explain if app.doc().is_none_or(|d| d.is_empty()) => Err("There is nothing here to explain"),
        Cmd::AllowOnce | Cmd::Deny if app.assistant.question().is_none() => Err("The assistant asks nothing"),
        Cmd::WhyStopped if app.debug.looks() => Err(NEEDS),
        Cmd::WhyStopped if app.debug.view().is_none_or(|v| v.alive() && !v.stopped()) => Err("The program is not stopped"),
        _ => Ok(()),
    }
}

/// The selected bytes, or the function or place at the cursor.
fn explain(app: &mut App, ctx: &Context) {
    let Some(d) = app.doc().filter(|d| !d.is_empty()) else { return };
    let (r, code) = (d.focus(), d.in_code() && d.arch().0 != crate::re::image::Arch::Other);
    let s = places::spot_of(app, app.active, r.start);
    let n = r.end - r.start;
    let text = if code {
        match looks::function(app, &s) {
            Ok(f) if n <= 16 => format!("Explain what the function {} does, and what the instruction at the cursor has to do with it.", places::called(app, &f)),
            _ => format!("Explain the code at {}.", places::called(app, &s)),
        }
    } else if n > 1 {
        format!("Explain the 0x{n:X} selected bytes at {}: what they are, what they mean, and what uses them.", places::called(app, &s))
    } else {
        format!("Explain what is at {}, what it means, and what uses it.", places::called(app, &s))
    };
    let more = around(app);
    app.act(ctx, Action::Reveal(View::Assistant));
    send(app, ctx, text, &more);
}

/// What is around the cursor, or around where the program stands, to save the first few calls.
fn around(app: &App) -> String {
    let Some(d) = app.doc() else { return String::new() };
    let code = d.in_code() && d.arch().0 != crate::re::image::Arch::Other;
    let r = if code { looks::disassemble(app, None, 80, true).or_else(|_| looks::disassemble(app, None, 40, false)) } else { looks::read_memory(app, None, (d.focus().end - d.focus().start).clamp(256, 2048) as usize) };
    r.unwrap_or_default()
}
