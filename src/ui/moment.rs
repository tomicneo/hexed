//! Looking at another moment than now: earlier stops, the steps of a recording, and where a value
//! came from.
use super::{app::App, commands::Cmd, doc::{Action, Doc}, look::Look, panes::View as Pane, remark};
use crate::{
    dbg::{
        Command, Group, Memory, Past, Reason, RecordAsk, RegionKind, Register as Shown, Registers, SharedMemory, Status, View,
        moment::{Moment, When},
        recording::{self, FLAGS, MODE, Recording, Then},
        trim,
    },
    re::{
        eval,
        flow::{self, Came, Want},
    },
};
use eframe::egui::Context;
use iced_x86::{Decoder, DecoderOptions, FlowControl, InstructionInfoFactory, OpAccess, Register, UsedRegister};
use std::{collections::VecDeque, ops::Range, sync::Arc};

/// Where a recording ends by itself.
const LIMITS: RecordAsk = RecordAsk { steps: 100_000, bytes: 64 << 20, millis: 5000, own: vec![] };

#[derive(Default)]
pub struct State {
    /// The moment that is shown, as `Told::moment`. `Debugger::look_at` changes both.
    pub when: When,
    /// Every stop so far, oldest first.
    pub stops: VecDeque<Past>,
    /// The way back from the value last asked about, and whether it is exact.
    pub chain: (Vec<Came>, bool),
    /// Bytes to follow through the recording, and the steps they or something made from them reached.
    pub input: Vec<Range<u64>>,
    pub reached: Vec<Range<u32>>,
    /// What was asked before going on from somewhere else, which the same command answers.
    asked: Option<(u64, When, u64)>,
}

impl State {
    /// Take in new stops. Called by `Debugger::observe`.
    pub fn push(&mut self, stops: VecDeque<Past>) {
        self.stops.extend(stops);
        trim(&mut self.stops);
    }

    /// An earlier moment. `now` is the program as it stands and `memory` its memory.
    pub fn moment(&self, when: When, now: &View, memory: &SharedMemory, recording: Option<&Recording>) -> Option<Moment> {
        let n = match when {
            When::Now => return None,
            When::Step(n) => return step(recording?, n, now, memory),
            When::Stop(n) => n,
        };
        let i = self.stops.iter().position(|p| p.stop == n)?;
        let last = self.before(n, self.stops[i].thread).cloned().map(Arc::new);
        Some(Moment::past(&self.stops[i], (self.stops.len() - 1 - i) as u32, now, memory.clone(), last))
    }

    /// The stop before the one that is shown, or the one after it. `None` where there is none.
    pub fn beside(&self, shown: &Moment, ahead: bool) -> Option<When> {
        self.stop_beside(shown.view.stop, ahead)
    }

    fn stop_beside(&self, at: u64, ahead: bool) -> Option<When> {
        let to = if ahead { self.stops.iter().find(|p| p.stop > at) } else { self.stops.iter().rev().find(|p| p.stop < at) };
        to.map(|p| When::Stop(p.stop)).or((ahead && self.when != When::Now).then_some(When::Now))
    }

    /// The same with the steps of a recording in between the stops where it began and where it ended.
    fn next(&self, shown: &Moment, recording: Option<&Recording>, ahead: bool) -> Option<When> {
        let Some(r) = recording.filter(|r| r.stop() > 1 && !r.is_empty()) else { return self.beside(shown, ahead) };
        let (first, end, last) = (r.stop() - 1, r.stop(), r.len() as u32 - 1);
        match shown.when {
            When::Step(n) if ahead && n < last => Some(When::Step(n + 1)),
            When::Step(0) if !ahead => self.stop_beside(first, false),
            When::Step(n) if !ahead => Some(When::Step(n - 1)),
            When::Step(_) => Some(self.end(r)),
            // It begins as that stop was, so the first step is the one after it.
            _ if ahead && shown.view.stop == first && last > 0 => Some(When::Step(1)),
            _ if !ahead && shown.view.stop == end => Some(When::Step(last)),
            _ => self.beside(shown, ahead),
        }
    }

    /// What comes after the last step.
    fn end(&self, r: &Recording) -> When {
        if self.stops.back().is_some_and(|p| p.stop > r.stop()) { When::Stop(r.stop()) } else { When::Now }
    }

    /// See what the input reached in a recording.
    pub fn follow(&mut self, r: &Recording) {
        self.reached = flow::reached(r, &self.input);
    }

    /// The last stop of this thread before `stop`.
    pub fn before(&self, stop: u64, thread: u32) -> Option<&Past> {
        self.stops.iter().rev().find(|p| p.stop < stop && p.thread == thread)
    }
}

// ---- a step of a recording

/// The program as it was before a step. What nobody can know any more is left out.
fn step(r: &Recording, n: u32, now: &View, memory: &SharedMemory) -> Option<Moment> {
    let at = n as usize;
    if at >= r.len() {
        return None;
    }
    let last = at.checked_sub(1).map(|before| Past {
        stop: now.stop,
        thread: r.thread(),
        reason: Reason::Step,
        registers: registers(r, before, now),
        frames: r.frames(before).into(),
        stack: (r.registers(before)[4], [].into()),
        modules: r.modules().clone(),
        regions: now.regions.clone(),
    });
    let mut registers = registers(r, at, now);
    if let Some(p) = &last {
        for x in &mut registers {
            x.changed = p.registers.iter().find(|y| y.name == x.name).is_some_and(|y| y.value != x.value);
        }
    }
    let thread = now.threads.iter().find(|t| t.id == r.thread()).cloned().unwrap_or_default();
    let view = View {
        // Whoever keeps something about a view knows it by this. No published one gets there.
        revision: 1 << 63 | now.revision << 24 | n as u64,
        status: Status::Stopped(Reason::Step),
        arch: r.arch(),
        threads: vec![crate::dbg::Thread { id: r.thread(), ip: r.ip(at), ..thread }],
        thread: r.thread(),
        registers,
        frames: r.frames(at),
        modules: r.modules().clone(),
        ..now.clone()
    };
    // Nothing has run since it ended as long as the program still stands there.
    let then = r.then(at, now.stopped() && now.stop == r.stop());
    let known = then.known().map(|known| with_files(known, now));
    let memory = Arc::new(Before { then, under: memory.clone() });
    Some(Moment { when: When::Step(n), back: 0, view: Arc::new(view), memory, known, frame: 0, last: last.map(Arc::new) })
}

/// What is loaded from a file and cannot be written is as it always was.
fn with_files(mut known: Vec<Range<u64>>, now: &View) -> Vec<Range<u64>> {
    known.extend(now.regions.iter().filter(|r| r.kind == RegionKind::Image && !r.write && r.read).map(|r| r.range.clone()));
    known.sort_by_key(|r| r.start);
    let mut out: Vec<Range<u64>> = vec![];
    for r in known {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

struct Before {
    then: Then,
    under: SharedMemory,
}

impl Memory for Before {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.then.read(va, out, &*self.under)
    }
}

/// Every register that is known before a step, in the order the program's are listed.
fn registers(r: &Recording, step: usize, now: &View) -> Registers {
    let (all, wide) = (r.registers(step), r.arch().ptr_size() == 8);
    let size = r.arch().ptr_size() as u8;
    let mut out: Registers = vec![];
    for i in (0..18).filter(|i| !recording::name(*i, wide).is_empty()) {
        out.push(Shown { name: recording::name(i, wide), group: if i == FLAGS { Group::Flags } else { Group::General }, value: all[i].into(), size, changed: false });
    }
    let place = |name: &str| now.registers.iter().position(|r| r.name == name).unwrap_or(usize::MAX);
    for x in &now.registers {
        let numbered = |prefix: &str, end: &str| x.name.strip_prefix(prefix)?.strip_suffix(end)?.parse::<u32>().ok();
        let register = || Some(match x.group {
            Group::Float => Register::ST0 + numbered("st", "")?,
            _ => numbered("xmm", "").map(|n| Register::XMM0 + n).or_else(|| Some(Register::YMM0 + numbered("ymm", "h")?))?,
        });
        let value = match x.group {
            Group::General => None,
            // A flag by itself.
            Group::Flags if x.size == 0 => FLAG.iter().find(|f| f.0 == x.name).map(|f| (all[FLAGS] >> f.1 & 1).into()),
            Group::Flags => None,
            Group::Segment => Some(x.value),
            Group::Float | Group::Vector => match MODE.iter().position(|m| *m == x.name) {
                Some(i) => r.mode_at(step).map(|m| m[i].into()),
                None => register().and_then(|w| r.wide(step, w)),
            },
            _ => None,
        };
        out.extend(value.map(|value| Shown { value, changed: false, ..x.clone() }));
    }
    out.sort_by_key(|r| place(r.name));
    out
}

/// Where each flag is.
const FLAG: [(&str, u32); 9] = [("cf", 0), ("pf", 2), ("af", 4), ("zf", 6), ("sf", 7), ("tf", 8), ("if", 9), ("df", 10), ("of", 11)];

/// Where a step key leads from a step of a recording. `row` is the address of the cursor's row, `stops`
/// those of the breakpoints. `None` is the end of it.
fn walk_to(r: &Recording, n: usize, cmd: Cmd, row: Option<u64>, stops: &[u64]) -> Option<usize> {
    let (from, ip) = (r.registers(n), r.ip(n));
    let mut later = n + 1..r.len();
    match cmd {
        Cmd::StepOver => {
            let i = r.instruction(n);
            match i.map(|i| (i.flow_control(), i.has_rep_prefix() || i.has_repne_prefix(), i.next_ip())) {
                Some((FlowControl::Call | FlowControl::IndirectCall, _, next)) => later.find(|m| r.ip(*m) == next && r.registers(*m)[4] >= from[4]),
                Some((_, true, _)) => later.find(|m| r.ip(*m) != ip),
                _ => later.next(),
            }
        }
        Cmd::StepOut => {
            let up = r.frames(n).get(1)?.sp;
            later.find(|m| r.registers(*m)[4] >= up)
        }
        Cmd::RunToCursor => r.at(row?).iter().map(|s| *s as usize).find(|m| *m > n),
        // To the last step first, and then to where the program stands.
        Cmd::DebugRun => later.clone().find(|m| stops.contains(&r.ip(*m))).or(later.last()),
        _ => later.next(),
    }
}

/// While a step of a recording is shown, the step keys walk in it. Called before anything else takes them.
pub fn walk(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    let When::Step(n) = app.debug.past.when else { return false };
    if !matches!(cmd, Cmd::StepInto | Cmd::StepOver | Cmd::StepOut | Cmd::RunToCursor | Cmd::DebugRun) {
        return false;
    }
    let Some(r) = app.debug.told.recording.clone() else { return false };
    let row = app.selected_live().map(|r| r.start);
    let stops: Vec<u64> = app.debug.view().map_or(vec![], |v| v.breakpoints.iter().filter(|b| b.spec.enabled && b.spec.trigger.runs()).filter_map(|b| b.address).collect());
    let when = match walk_to(&r, n as usize, cmd, row, &stops) {
        Some(m) => When::Step(m as u32),
        None if cmd == Cmd::RunToCursor => {
            app.say(ctx, "This row does not run again in the recording", true);
            return true;
        }
        None => app.debug.past.end(&r),
    };
    act(app, ctx, Action::Look(when));
    true
}

/// How an instruction is marked for what happened to it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Tint {
    /// Whether it ran. `None`: nobody watched.
    pub ran: Option<bool>,
    pub times: u32,
    /// It worked with the input.
    pub input: bool,
}

/// Called for every row of the listing. `va` counts as the document does.
pub fn tint(look: &Look, doc: &Doc, va: u64) -> Tint {
    let ev = look.on(doc);
    let ran = ev.marked(va).map(|(_, m)| m.ran != 0);
    let Some(r) = ev.recording else { return Tint { ran, ..Default::default() } };
    let steps = r.at(va.wrapping_add(ev.slide));
    let ran = match look.past.when {
        // Of a function that was recorded it is known what did not run.
        When::Step(_) if steps.is_empty() => {
            let function = ev.image.and_then(|i| i.named_before(va).map(|n| n.0..i.named_from(va + 1).next().unwrap_or(u64::MAX)));
            function.filter(|f| r.ran(f.start.wrapping_add(ev.slide)..f.end.saturating_add(ev.slide))).map(|_| false).or(ran)
        }
        _ => if steps.is_empty() { ran } else { Some(true) },
    };
    let reached = |s: &u32| {
        let i = look.past.reached.partition_point(|r| r.end <= *s);
        look.past.reached.get(i).is_some_and(|r| r.contains(s))
    };
    Tint { ran, times: steps.len() as u32, input: steps.iter().any(reached) }
}

const NO_ADDRESS: &str = "This place has no address in the program";

pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    match cmd {
        Cmd::LookBack | Cmd::LookAhead => {
            let d = &app.debug;
            match d.told.moment.as_ref().and_then(|m| d.past.next(m, d.told.recording.as_deref(), cmd == Cmd::LookAhead)) {
                Some(when) => act(app, ctx, Action::Look(when)),
                None if cmd == Cmd::LookBack => app.say(ctx, "No earlier stop is known", true),
                None => app.say(ctx, "This is the last stop", false),
            }
        }
        // The same key ends it, like the others that end whatever runs.
        Cmd::Record if app.debug.view().is_some_and(|v| v.status == Status::Running) => app.send(Command::Pause),
        Cmd::Record => {
            let own = app.debug.view().map_or(vec![], |v| recording::own(&v.modules));
            app.send(Command::Record(RecordAsk { own, ..LIMITS }));
        }
        Cmd::WhereFrom => {
            match wanted(app) {
                Some(want) => act(app, ctx, Action::WhereFrom(want)),
                None => app.say(ctx, NO_ADDRESS, true),
            }
        }
        Cmd::ThisIsInput => {
            match app.selected_live() {
                Some(r) => act(app, ctx, Action::Input(r)),
                None => app.say(ctx, NO_ADDRESS, true),
            }
        }
        Cmd::GoOnHere => go_on(app, ctx),
        // The question is asked where every other one is. Below its answer there is what to do with it.
        Cmd::RunUntil => app.act(ctx, Action::Ask(String::new())),
        _ => return false,
    }
    true
}

/// What the cursor is on: bytes, or what an instruction is given, which are looked at before it runs.
fn wanted(app: &mut App) -> Option<Want> {
    let bytes = app.selected_live()?;
    let d = app.doc()?;
    let row = d.in_code().then(|| d.insn_at(d.focus().start)).flatten();
    let look = app.debug.look();
    let ev = look.on(d);
    let m = ev.moment.filter(|m| row.as_ref().is_some_and(|i| m.view.ip() == Some(i.va.wrapping_add(ev.slide))));
    let Some((m, row)) = m.zip(row) else { return Some(Want::Memory(bytes)) };
    let m = m.innermost();
    let mut code = [0; 15];
    let n = crate::re::evidence::bytes(ev.image?, ev.snap, row.va, &mut code);
    let read = eval::read(&code[..n], m.view.ip()?, ev.bits(), &m, &ev)?;
    // The last operand is what it takes. The first may be only where that goes.
    let i = Decoder::with_ip(ev.bits(), &code[..n], m.view.ip()?, DecoderOptions::NONE).decode();
    // Where nothing can be read, the question is who came up with that address.
    let base = [i.memory_base(), i.memory_index()].into_iter().find(|r| r.is_gpr());
    let memory = read.reads.first().map(|r| match base {
        Some(b) if m.memory.read(r.0, &mut [0]) == 0 => Want::Register(b.number() as u8),
        _ => Want::Memory(r.0..r.0 + r.1 as u64),
    });
    let register = || {
        let mut info = InstructionInfoFactory::new();
        let taken = |r: &&UsedRegister| r.register().is_gpr() && r.register().full_register() != Register::RSP && !matches!(r.access(), OpAccess::Write | OpAccess::CondWrite);
        let all: Vec<Register> = info.info(&i).used_registers().iter().filter(taken).map(|r| r.register().full_register()).collect();
        let r = (0..i.op_count()).rev().map(|k| i.op_register(k).full_register()).find(|r| all.contains(r)).or(all.first().copied())?;
        Some(Want::Register(r.number() as u8))
    };
    memory.or_else(register).or(Some(Want::Memory(bytes)))
}

/// Go on from the cursor, or from the step of the recording that is shown, which goes back for real.
fn go_on(app: &mut App, ctx: &Context) {
    let when = app.debug.past.when;
    let Some(view) = app.debug.view() else { return };
    let recording = app.debug.told.recording.clone();
    if let (When::Step(n), Some(r)) = (when, recording) {
        if r.stop() != view.stop || !view.stopped() {
            return app.say(ctx, "The program has gone on since this was recorded", true);
        }
        let key = (view.stop, when, 0);
        let whole = r.goes_back(n as usize, true);
        if let Err(why) = &whole {
            if r.goes_back(n as usize, false).is_err() {
                return app.say(ctx, format!("It cannot go on from here: {why}"), true);
            }
            if app.debug.past.asked != Some(key) {
                app.debug.past.asked = Some(key);
                return app.say(ctx, format!("Memory cannot go back: {why}. Do it again to put back only the registers"), true);
            }
        }
        app.debug.past.asked = None;
        app.debug.look_at(When::Now);
        return app.send(r.rewind(n as usize, whole.is_ok()));
    }
    match app.selected_live().map(|r| r.start) {
        Some(at) => go_to(app, ctx, at),
        None => app.say(ctx, NO_ADDRESS, true),
    }
}

/// Go on from an instruction of the program, once the user knows what may come of that.
pub(super) fn go_to(app: &mut App, ctx: &Context, at: u64) {
    let Some(view) = app.debug.view() else { return };
    let when = app.debug.past.when;
    let start = |d: &Doc, slide: u64, va: u64| d.image.as_ref().and_then(|i| i.named_before(va.wrapping_sub(slide)).map(|n| n.0));
    let elsewhere = app.doc().zip(view.ip()).is_some_and(|(d, ip)| {
        let slide = app.debug.look().on(d).slide;
        start(d, slide, ip) != start(d, slide, at)
    });
    let key = (view.stop, when, at);
    let why = if elsewhere { Some("That is in another function, which will return with the stack of this one") } else { loses(app, &view, at) };
    if let Some(why) = why.filter(|_| app.debug.past.asked != Some(key)) {
        app.debug.past.asked = Some(key);
        return app.say(ctx, format!("{why}. Do it again to go on from there"), true);
    }
    app.debug.past.asked = None;
    app.send(Command::GoOn(at));
}

/// Why the return address may not be where the function looks for it when it goes on from `at`, as far as its
/// code tells. It is elsewhere between what it pushes at its start, for example.
fn loses(app: &App, view: &View, at: u64) -> Option<&'static str> {
    let look = app.debug.look();
    let ev = look.on(app.doc()?);
    let f = view.frames.first().filter(|f| f.ret != 0)?;
    let Some(height) = remark::height(&ev, at.wrapping_sub(ev.slide)) else {
        return Some("hexed cannot tell whether the stack is as it was there. If not, this function will not find its way back");
    };
    let mut b = [0; 8];
    let n = ev.bits() as usize / 8;
    let there = ev.moment?.memory.read(f.sp.wrapping_sub(height as i64 as u64), &mut b[..n]) == n;
    (there && u64::from_le_bytes(b) != f.ret).then_some("The stack is not as it was there, so this function will not find its way back")
}

pub fn act(app: &mut App, ctx: &Context, action: Action) {
    match action {
        // Documents follow with the next frame, as they do when the program stops.
        Action::Look(when) => {
            // What was typed just now was not meant for the other moment.
            app.flush_writes();
            if !app.debug.look_at(when) {
                app.say(ctx, if matches!(when, When::Step(_)) { "That step is no longer known" } else { "That stop is no longer known" }, true);
            }
        }
        Action::WhereFrom(want) => {
            let look = app.debug.look();
            let chain = app.doc().map(|d| flow::origin(&look.on(d), &want)).unwrap_or_default();
            let found = !chain.0.is_empty();
            app.debug.past.chain = chain;
            if !found {
                return app.say(ctx, "Nothing is known about where this came from. Record the function to see it", true);
            }
            let active = app.active;
            app.docs[active].search.show_refs = true;
            app.keep();
            app.arrange(|p, _| p.present(Pane::Search));
        }
        Action::Input(r) => {
            app.debug.past.input = vec![r];
            match app.debug.told.recording.clone() {
                Some(r) => app.debug.past.follow(&r),
                None => app.say(ctx, "Record a function to see what this reaches", false),
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::buffer::Buffer,
        dbg::{Reason, Region, RegionKind, recording::{Ended, StepOf}},
        re::image::Arch,
    };

    fn past(stop: u64, regions: &Arc<[Region]>) -> Past {
        Past { stop, thread: (stop % 2) as u32, reason: Reason::Step, registers: Default::default(), frames: Box::new([]), stack: (0, [].into()), modules: [].into(), regions: regions.clone() }
    }

    #[test]
    fn old_stops_go_first() {
        let mut s = State::default();
        s.push((0..503).map(|i| past(i, &[].into())).collect());
        assert_eq!((s.stops.len(), s.stops[0].stop), (500, 3));
        assert_eq!(s.before(502, 0).map(|p| p.stop), Some(500));
        assert!(s.before(3, 1).is_none());
    }

    /// Every stop may bring another map of the memory, which is by far the largest part.
    #[test]
    fn stops_are_limited_by_size_too() {
        let map = |n: u64| -> Arc<[Region]> { (0..20_000).map(|i| Region { range: i * n..i * n + 1, kind: RegionKind::Private, read: true, write: true, exec: false, guard: false }).collect() };
        let mut s = State::default();
        s.push((0..100).map(|i| past(i, &map(i + 1))).collect());
        let bytes = s.stops.len() * size_of_val(&*s.stops[0].regions);
        assert!((24 << 20..=32 << 20).contains(&bytes) && s.stops.back().unwrap().stop == 99, "{} stops, {bytes} bytes", s.stops.len());
        // One map for all of them counts once.
        let same = map(1);
        let mut s = State::default();
        s.push((0..100).map(|i| past(i, &same)).collect());
        assert_eq!(s.stops.len(), 100);
    }

    #[test]
    fn rows_that_worked_with_the_input_are_marked() {
        let d = Doc::new(1, Buffer::from_vec(vec![0; 16]), 0.0);
        let steps = [5, 6, 5].map(|ip| StepOf { ip, ..Default::default() });
        let r = Recording::of(Arch::X64, [].into(), 1, steps.into(), Ended::Asked);
        let past = State { reached: vec![2..3], ..Default::default() };
        let look = Look { recording: Some(&r), past: &past, ..Look::empty() };
        assert_eq!([5, 6, 7].map(|va| tint(&look, &d, va).input), [true, false, false]);
    }

    /// 100 call 200; 105 mov [cursor]; 107 jmp 100, twice, where 200 is a function of two instructions.
    fn twice() -> Recording {
        let mut r = Recording::begin(Arch::X64, 1);
        let mut step = |ip: u64, sp: u64, code: &[u8], writes: Vec<(u64, Box<[u8]>, Box<[u8]>)>| {
            let mut registers = [0; 18];
            (registers[4], registers[16]) = (sp, ip);
            r.push(StepOf { ip, registers, writes, ..Default::default() }, code);
        };
        for n in 0..2u8 {
            step(0x100, 0x800, &[0xE8, 0xFB, 0, 0, 0], vec![(0x7F8, [0; 8].into(), [5, 1, 0, 0, 0, 0, 0, 0].into())]);
            step(0x200, 0x7F8, &[0x90], vec![]);
            step(0x201, 0x7F8, &[0xC3], vec![]);
            step(0x105, 0x800, &[0x89, 0x03], vec![(0x9000, [n; 4].into(), [n + 1; 4].into())]);
            step(0x107, 0x800, &[0xEB, 0xF7], vec![]);
        }
        let mut registers = [0; 18];
        (registers[4], registers[16]) = (0x800, 0x100);
        r.leave(registers, vec![], [], 9);
        r.end([].into(), Ended::Breakpoint(1, 1));
        r
    }

    #[test]
    fn the_step_keys_walk_in_a_recording() {
        let r = twice();
        let go = |n, cmd, row, stops: &[u64]| walk_to(&r, n, cmd, row, stops);
        assert_eq!([0, 8, 9].map(|n| go(n, Cmd::StepInto, None, &[])), [Some(1), Some(9), None]);
        // Over the call, and out of it.
        assert_eq!([0, 3, 5].map(|n| go(n, Cmd::StepOver, None, &[])), [Some(3), Some(4), Some(8)]);
        assert_eq!([1, 7].map(|n| go(n, Cmd::StepOut, None, &[])), [Some(3), Some(8)]);
        // The next time the row ran.
        assert_eq!([0, 3, 8].map(|n| go(n, Cmd::RunToCursor, Some(0x105), &[])), [Some(3), Some(8), None]);
        assert_eq!(go(0, Cmd::RunToCursor, None, &[]), None);
        // To the next breakpoint, or the last step, and from there to the end.
        assert_eq!([0, 2, 7, 9].map(|n| go(n, Cmd::DebugRun, None, &[0x200])), [Some(1), Some(6), Some(9), None]);
    }

    /// Stop 8, the ten steps that led to stop 9, and what came after that.
    #[test]
    fn steps_lie_between_the_stops() {
        let r = twice();
        let mut s = State::default();
        s.push([7, 8, 9].map(|n| past(n, &[].into())).into());
        let now = View { stop: 9, status: Status::Stopped(Reason::Step), ..Default::default() };
        let memory: SharedMemory = Arc::new(());
        let mut shown = Moment::now(Arc::new(now.clone()), memory.clone());
        let mut way = vec![];
        while let Some(when) = s.next(&shown, Some(&r), false) {
            way.push(when);
            s.when = when;
            shown = s.moment(when, &now, &memory, Some(&r)).unwrap();
        }
        let all: Vec<When> = (0..10).rev().map(When::Step).chain([When::Stop(7)]).collect();
        assert_eq!(way, all);
        // And back again. The recording begins where stop 8 was, which is shown by its first step.
        let mut way = vec![];
        while let Some(when) = s.next(&shown, Some(&r), true) {
            way.push(when);
            s.when = when;
            let Some(m) = s.moment(when, &now, &memory, Some(&r)) else { break };
            shown = m;
        }
        let ahead: Vec<When> = [When::Stop(8)].into_iter().chain((1..10).map(When::Step)).chain([When::Now]).collect();
        assert_eq!(way, ahead);
        // Once the program has gone on, its end is a stop like others.
        s.push([past(10, &[].into())].into());
        assert_eq!(s.end(&r), When::Stop(9));
    }

    #[test]
    fn a_step_shows_what_was_there() {
        struct Now;
        impl Memory for Now {
            fn read(&self, _: u64, out: &mut [u8]) -> usize {
                out.fill(2);
                out.len()
            }
        }
        let r = twice();
        let now = View { stop: 9, thread: 1, arch: Arch::X64, status: Status::Stopped(Reason::Step), ..Default::default() };
        let memory: SharedMemory = Arc::new(Now);
        let at = |n: u32, now: &View| State::default().moment(When::Step(n), now, &memory, Some(&r)).unwrap();
        let byte = |m: &Moment, va: u64| {
            let mut b = [0];
            (Memory::read(m, va, &mut b) == 1).then_some(b[0])
        };
        assert_eq!([3, 4, 9].map(|n| byte(&at(n, &now), 0x9000)), [Some(0), Some(1), Some(2)]);
        assert_eq!(at(1, &now).view.ip(), Some(0x200));
        assert_eq!(at(1, &now).view.registers.iter().filter(|r| r.changed).map(|r| r.name).collect::<Vec<_>>(), ["rsp", "rip"]);
        // Whoever keeps something about a view must not take one step for another.
        assert_ne!(at(1, &now).view.revision, at(2, &now).view.revision);
        // Nothing else has run, so all of it is known. Later only what the recording saw is.
        assert_eq!(byte(&at(3, &now), 0x4000), Some(2));
        let later = View { stop: 10, ..now.clone() };
        assert_eq!([0x4000, 0x9000].map(|va| byte(&at(3, &later), va)), [None, Some(0)]);
        assert!(State::default().moment(When::Step(10), &now, &memory, Some(&r)).is_none());
    }

    /// How fractions are calculated is a register like others, and unknown if nobody wrote it down.
    #[test]
    fn a_step_shows_how_fractions_are_calculated() {
        let shown = Shown { name: "mxcsr", group: Group::Vector, value: 0x3F80, size: 4, changed: false };
        let now = View { stop: 9, registers: vec![shown].into(), ..Default::default() };
        let at = |r: &Recording| registers(r, 0, &now).iter().find(|x| x.name == "mxcsr").map(|x| x.value);
        assert_eq!(at(&twice()), None);
        let mut r = Recording::begin(Arch::X64, 1);
        r.mode([0x1F80, 0x27F, 0, 0]);
        r.push(StepOf::default(), &[]);
        r.end([].into(), Ended::Asked);
        assert_eq!(at(&r), Some(0x1F80));
    }

    #[test]
    fn rows_know_how_often_they_ran() {
        let d = Doc::new(1, Buffer::from_vec(vec![0; 16]), 0.0);
        let r = twice();
        let past = State { when: When::Step(3), ..Default::default() };
        let look = Look { recording: Some(&r), past: &past, ..Look::empty() };
        assert_eq!([0x105, 0x106].map(|va| (tint(&look, &d, va).ran, tint(&look, &d, va).times)), [(Some(true), 2), (None, 0)]);
    }
}
