//! The debug loop. Everything here runs on the one thread that Windows ties the session to.
use super::{
    Message, Shared, Target,
    cpu::{Cpu, Exchange, Gateway, Part, TOLD},
    exports::Exports,
    facts::{Called, Stepped},
    gates::Gates,
    pages::Pages,
    points::{self, Point, Slot},
    record::Recorder,
    regions::Regions,
    run::{Goal, Temp, Window, calls},
    sys::{self, Owned},
    taps::Taps,
    unwind::Unwinder,
};
use crate::{
    dbg::{Command, Entry, Launch, Module, Past, Reason, Spot, Status, Then, Thread as Shown, View, What, recording::Ended, trim},
    re::image::Arch,
};
use iced_x86::{Decoder, DecoderOptions};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        Diagnostics::Debug::*,
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::*,
    },
};

/// Entries kept until somebody takes them, and bytes of text in them.
const ENTRIES: usize = 1 << 16;
const TEXT: usize = 16 << 20;
pub const LINE: usize = 2000;
/// How often breakpoint counters and the like reach the view while the program runs.
const REFRESH: Duration = Duration::from_millis(50);
/// By then a thread that has a trap on its way will have told of it, however crowded the computer is.
const SETTLED: Duration = Duration::from_secs(1);
/// A step that takes longer than this shows as running.
pub const PATIENCE: Duration = Duration::from_millis(40);

pub struct Thread {
    pub id: u32,
    /// Belongs to Windows, which closes it after the thread or the session has ended.
    pub handle: HANDLE,
    pub start: u64,
    /// The 64-bit one, and the one that matches the program.
    pub native_teb: u64,
    pub teb: u64,
    pub stacks: [Range<u64>; 2],
    pub name: String,
    /// Made by Windows to break in when attaching.
    pub helper: bool,
    pub frozen: bool,
    pub suspended: bool,
    /// Registers now. Only kept while the thread cannot run.
    pub live: Option<Rc<Cpu>>,
    /// Of those, what Windows gets before the thread runs again. Each time costs as much as all the
    /// rest of a hit, so changes are collected.
    pub unsaved: Option<Part>,
    /// Registers at the last stop and the one before.
    pub shown: Option<Rc<Cpu>>,
    pub before: Option<Rc<Cpu>>,
    /// The breakpoint at this address has had its say and must let the thread go on.
    pub passed: Option<u64>,
    /// It stands at a breakpoint that it was stopped just short of hitting.
    pub unmet: Option<u64>,
    /// It was put back to this `int3`, and a debug register at the same place has had its say already.
    pub fired: Option<u64>,
    /// What `dr6` said about a trap that has yet to be told. Windows forgets it when registers change.
    pub traps: u64,
    /// Reaching this address again is the same hit as before.
    pub owed: Option<u64>,
    /// We have set the trap flag, and the trap has not come yet.
    pub trap: bool,
    /// A trap that we no longer wait for may still come.
    pub stray: bool,
    /// The same for a trap of a debug register that has been taken away.
    pub late: bool,
    /// Its debug registers were changed when it may just have run into one of them. Windows forgets then
    /// that it did, and `dr6` stays empty.
    pub hazy: bool,
    /// Where it was when one of these two was set. Once it is elsewhere no such trap can come any more.
    pub stood: u64,
    /// Since when it has been free to run.
    pub since: Instant,
    /// Its last stop, for questions that compare.
    pub kept: Option<(Rc<Cpu>, u64, Arc<[u8]>)>,
    /// It has not been at its first instruction since we know it. While it seems to stand there, Windows
    /// may still be preparing it.
    pub unborn: bool,
    /// A step begins once it gets to this address, where it seemed to be when it was asked for.
    pub awaited: Option<u64>,
    /// Where the user sent it while it had yet to tell of a breakpoint. That comes with a wrong place then.
    pub sent: Option<u64>,
    /// Its registers when its last event was answered. As long as it has these, that is no news.
    pub told: [u64; 18],
    /// Where it stood when it was given an exception back. While it still does, Windows has yet to bring
    /// that to its handlers.
    pub threw: Option<u64>,
    /// How many it was given back since hexed began to let go.
    pub thrown: u32,
    /// It was stepped before that, so the registers it starts with may have the trap flag.
    pub early: bool,
    /// Version of the debug registers it has.
    pub slots: u64,
    /// Windows has yet to start it properly, which resets its debug registers.
    pub fresh: bool,
    /// The user keeps it from running. It is frozen whenever others run.
    pub held: bool,
    /// The thread it waited for when the program was paused.
    pub waits: Option<u32>,
}

/// What to do after a debug event.
pub enum Next {
    Go(NTSTATUS),
    Later,
    Halt(Reason, u32),
}

pub const GO: Next = Next::Go(DBG_CONTINUE);
pub const PASS: Next = Next::Go(DBG_EXCEPTION_NOT_HANDLED);

pub struct Engine {
    pub shared: Arc<Shared>,
    pub inbox: mpsc::Receiver<Message>,
    /// Taken from there already, and not wanted yet.
    ahead: Option<Message>,
    /// Commands that wait for the current step to end.
    pub deferred: VecDeque<Command>,
    pub view: View,
    /// The view needs publishing, but not at once.
    pub stale: bool,
    pub published: Instant,
    /// When paths were followed last while the program ran.
    pub followed: Instant,
    pub exchange: Exchange,
    pub launched: Option<Launch>,
    pub process: HANDLE,
    pub _process: Option<Owned>,
    pub threads: Vec<Thread>,
    pub main: u32,
    /// The program's own breakpoint that Windows places before it starts has not come yet.
    pub booting: bool,
    /// When attaching: when to stop waiting for the break-in.
    pub deadline: Option<Instant>,
    pub points: Vec<Point>,
    pub next_id: u32,
    pub slots: [Option<Slot>; 4],
    pub slots_version: u64,
    pub temps: Vec<Temp>,
    /// The set of `int3`s wanted may have changed.
    pub dirty: bool,
    /// Every address that ever had an `int3` of ours, to recognise hits that arrive late.
    pub placed: HashSet<u64>,
    /// Every address that ever was in a debug register. Windows writes those down in many places, and
    /// may load them again long after they were changed.
    pub watched: HashSet<u64>,
    /// Addresses taken out of the debug registers just now, whose trap may still be on its way.
    pub outgoing: Vec<u64>,
    pub window: Option<Window>,
    pub goal: Goal,
    /// Thread of the debug event that has not been answered.
    pub pending: Option<u32>,
    pub pending_exception: bool,
    /// The program gets the exception that has stopped it however the user goes on, because only a row of
    /// the breakpoints list has made it stop.
    pub passes: bool,
    /// When the event under way came in.
    pub event_came: Instant,
    /// The text that it is about, for `said`.
    pub said: Option<String>,
    /// No thread runs, and commands can be served.
    pub still: bool,
    pub pausing: bool,
    /// When to admit that a step has turned into running.
    pub announce: Option<Instant>,
    /// When to see whether debug registers changed on running threads have taken.
    pub recheck: Option<Instant>,
    /// Threads other than the stepped one have run, or memory may have been remapped.
    pub ran_free: bool,
    /// Breakpoints are going away for good.
    pub leaving: bool,
    /// While it does: a thread has a trap or a debug register of ours on its way.
    pub owing: bool,
    pub ending: bool,
    pub over: bool,
    /// Threads whose debug trap has to be waited for before letting go.
    pub due: Vec<u32>,
    /// Threads that may have run into an `int3` just before it was removed.
    pub unsure: Vec<u32>,
    /// Names given to threads that have not shown up yet.
    pub names: Vec<(u32, String)>,
    pub regions: Regions,
    pub unwinder: Unwinder,
    /// Where threads begin and where exceptions come in, in the ntdll of the program's kind.
    pub thread_start: Option<u64>,
    pub dispatcher: Option<u64>,
    /// Where `wow64cpu.dll` is.
    pub gateway: Range<u64>,
    /// By the base of the module, as far as they were asked for.
    pub exports: HashMap<u64, Rc<Exports>>,
    /// The instruction or call under way, for what it gives away.
    pub stepped: Option<Stepped>,
    pub called: Option<Called>,
    pub began: Instant,
    /// Number of the next entry.
    pub seq: u64,
    /// Something in the program was changed, so later facts are marked. See `dbg::keep`.
    pub changed: bool,
    /// Every module of this session, which spots point into, and those that are loaded, by base.
    pub known: Vec<Module>,
    pub loaded: BTreeMap<u64, u16>,
    /// What other files keep for their hooks.
    pub recorder: Option<Recorder>,
    pub within: Option<super::within::Within>,
    pub pages: Pages,
    pub gates: Gates,
    pub taps: Taps,
    /// The functions of 64-bit modules by the module's base, as far as they were asked for.
    pub functions: HashMap<u64, Rc<[[u32; 3]]>>,
    /// Whether the processor keeps a second stack of return addresses for the program.
    pub shadow: OnceCell<bool>,
}

pub fn run(target: Target, points: Vec<Point>, shared: Arc<Shared>, inbox: mpsc::Receiver<Message>) {
    let mut e = Engine {
        view: (*shared.view()).clone(),
        shared,
        inbox,
        ahead: None,
        deferred: VecDeque::new(),
        stale: false,
        published: Instant::now(),
        followed: Instant::now(),
        exchange: Exchange::new(),
        launched: None,
        process: std::ptr::null_mut(),
        _process: None,
        threads: vec![],
        main: 0,
        booting: true,
        deadline: None,
        next_id: points.len() as u32 + 1,
        points,
        slots: [None; 4],
        slots_version: 0,
        temps: vec![],
        dirty: true,
        placed: HashSet::new(),
        watched: HashSet::new(),
        outgoing: vec![],
        window: None,
        goal: Goal::Run,
        pending: None,
        pending_exception: false,
        passes: false,
        event_came: Instant::now(),
        said: None,
        still: false,
        pausing: false,
        announce: None,
        recheck: None,
        ran_free: true,
        leaving: false,
        owing: false,
        ending: false,
        over: false,
        due: vec![],
        unsure: vec![],
        names: vec![],
        regions: Regions::default(),
        unwinder: Unwinder::default(),
        thread_start: None,
        dispatcher: None,
        gateway: 0..0,
        exports: HashMap::new(),
        stepped: None,
        called: None,
        began: Instant::now(),
        seq: 0,
        changed: false,
        known: vec![],
        loaded: BTreeMap::new(),
        recorder: None,
        within: None,
        pages: Pages::default(),
        gates: Gates::default(),
        taps: Taps::default(),
        functions: HashMap::new(),
        shadow: OnceCell::new(),
    };
    if let Err(text) = e.start(target) {
        e.view.status = Status::Failed(text);
        return e.publish();
    }
    if catch_unwind(AssertUnwindSafe(|| e.work())).is_err() {
        // Never leave the program frozen because of a mistake of ours.
        let _ = catch_unwind(AssertUnwindSafe(|| e.let_go()));
        e.view.status = Status::Failed("The debugger failed. This is a mistake in hexed".into());
        e.publish();
    }
}

impl Engine {
    pub fn wow(&self) -> bool {
        self.view.arch == Arch::X86
    }
    pub fn pointer(&self) -> usize {
        self.view.arch.ptr_size()
    }

    fn work(&mut self) {
        while !self.over {
            // What waited for a step to end is done first, whether the program stands still by then or not.
            if !self.still && self.announce.is_none() && let Some(c) = self.deferred.pop_front() {
                self.command_while_running(c);
                continue;
            }
            if self.still {
                match self.deferred.pop_front().map(Message::Do).or_else(|| self.ahead.take()).map(Ok).unwrap_or_else(|| self.inbox.recv_timeout(Duration::from_millis(250))) {
                    Ok(Message::Do(c)) => self.command(c),
                    #[cfg(test)]
                    Ok(Message::With(f)) => f(self),
                    Err(mpsc::RecvTimeoutError::Timeout) => self.check_alive(),
                    Ok(Message::Quit) | Err(_) => self.let_go(),
                }
                continue;
            }
            match self.ahead.take().map_or_else(|| self.inbox.try_recv(), Ok) {
                Ok(Message::Do(c)) => {
                    self.command_while_running(c);
                    continue;
                }
                #[cfg(test)]
                Ok(Message::With(f)) => {
                    f(self);
                    continue;
                }
                Ok(Message::Quit) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.let_go();
                    continue;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if self.pausing && self.window.is_none() && !self.threads.is_empty() {
                self.pause();
                continue;
            }
            let hurry = self.window.is_some() || self.announce.is_some() || self.stale;
            let brief = self.window.as_ref().map_or(self.taps.marks.wait(), |w| w.brief());
            let event = wait(if brief { 0 } else if hurry { 1 } else { 10 });
            if let Some(e) = &event {
                self.event(e);
            }
            if !self.still && !self.over {
                self.tick();
            }
        }
    }

    /// Things that depend on time, while the program runs.
    fn tick(&mut self) {
        if self.window.is_some() {
            self.check_window(self.pausing);
        }
        if self.announce.is_some_and(|t| Instant::now() >= t) {
            self.announce_running();
        }
        if self.stale && self.announce.is_none() && self.published.elapsed() >= REFRESH {
            self.publish();
        }
        if self.window.is_none() && self.recheck.take_if(|t| Instant::now() >= *t).is_some() {
            let good = self.check_debug_registers();
            for t in self.threads.iter_mut().filter(|t| !t.frozen && t.since.elapsed() > SETTLED) {
                (t.late, t.hazy) = (false, false);
            }
            if good && !self.threads.iter().any(|t| t.late || t.hazy) {
                self.outgoing.clear();
            } else {
                self.recheck = Some(Instant::now() + REFRESH);
            }
        }
        if self.window.is_none() && self.followed.elapsed() >= REFRESH {
            self.follow_pointers();
        }
        self.pages_tick();
        self.end_rests();
        if self.taps.marks.wait() {
            self.go_on_marking();
        }
        if self.deadline.is_some_and(|t| Instant::now() >= t) {
            // The break-in never came: the program may be suspended as a whole.
            self.pausing = true;
        }
    }

    fn announce_running(&mut self) {
        self.announce = None;
        self.view.status = Status::Running;
        self.publish();
    }

    pub fn publish(&mut self) {
        self.stale = false;
        self.published = Instant::now();
        self.view.revision += 1;
        self.view.breakpoints = self.points.iter().map(Point::armed).collect();
        self.shared.publish(Arc::new(self.view.clone()));
    }

    // ---- the stream

    /// Put a fact into the stream. `at` is a live address, 0 for none. Page watches make system calls fail
    /// once, so what is told meanwhile counts as forced.
    pub(super) fn tell(&mut self, tid: u32, at: u64, what: What) {
        self.tell_as(tid, at, what, self.pages.watching(), false);
    }

    /// The same for one that the user has forced, or before which others were left out. Returns its number.
    pub(super) fn tell_as(&mut self, tid: u32, at: u64, what: What, forced: bool, at_least: bool) -> u64 {
        // What happens on the way belongs to the stop it leads to.
        let stop = self.view.stop + !self.still as u64;
        let e = Entry { micros: self.began.elapsed().as_micros() as u64, thread: tid, stop, forced, at_least, changed: self.changed, ..Entry::of(self.seq, self.spot(at), what) };
        self.seq += 1;
        let count = {
            let mut b = self.shared.batch();
            if b.entries.len() >= ENTRIES || b.text >= TEXT {
                // Nobody has come for a while. The plentiful kinds go first, then the oldest.
                let plenty = |e: &Entry| matches!(e.what, What::Branch { .. } | What::Access { .. });
                let share = b.entries.len() / 8;
                let mut left = share;
                b.entries.retain(|e| {
                    let go = left > 0 && plenty(e);
                    left -= go as usize;
                    !go
                });
                b.entries.drain(..left);
                b.dropped += share as u64;
                b.complete = None;
                self.taps.marks.spoil();
                b.text = b.entries.iter().map(Entry::text).sum();
            }
            b.text += e.text();
            b.entries.push(e);
            b.entries.len()
        };
        self.stale = true;
        if count == ENTRIES / 2 {
            (self.shared.wake)();
        }
        self.seq - 1
    }

    /// hexed about itself.
    pub fn remark(&mut self, text: String) {
        self.tell(self.view.thread, 0, What::Remark(text));
    }

    pub fn spot(&self, va: u64) -> Spot {
        let near = self.loaded.range(..=va).next_back().map(|(base, i)| (*i, va - base));
        near.filter(|(i, d)| *d < self.known[*i as usize].size).map_or(Spot::bare(va), |(module, offset)| Spot { module, offset })
    }

    /// Remember this stop for looking back.
    pub fn keep_stop(&mut self, p: Past) {
        let mut b = self.shared.batch();
        b.stops.push_back(p);
        b.lost_stops += trim(&mut b.stops) as u64;
    }

    // ---- commands

    fn command(&mut self, c: Command) {
        if is_run(&c) {
            self.within = None;
        }
        if is_step(&c) && self.threads.iter().any(|t| t.id == self.view.thread && t.held) {
            self.remark("This thread is held. Let it go to step it".into());
            return self.publish();
        }
        match c {
            Command::Continue => self.go(Goal::Run, false),
            Command::ContinueWithException => self.go(Goal::Run, true),
            Command::StepInto => {
                let thread = self.view.thread;
                let from = self.cpu(thread).map(|c| c.ip());
                self.go(Goal::Into { thread, begun: false, from }, false);
            }
            Command::StepOver => self.step_over(),
            Command::StepOut => self.step_out(),
            Command::StepWithin { ranges, into } => self.step_within(ranges, into),
            Command::RunTo(at) => self.run_to(at),
            Command::Pause => {}
            Command::Stop => self.end(),
            Command::Detach => {
                self.detach();
                self.finish(Status::Detached);
            }
            Command::SelectThread(id) => {
                if self.threads.iter().any(|t| t.id == id && !t.helper) {
                    self.view.thread = id;
                    self.look_at_selected();
                    self.publish();
                }
            }
            Command::SetRegister(name, value) => self.set_register(&name.trim().to_ascii_lowercase(), value),
            Command::Record(ask) => {
                if let Err(e) = self.record_begin(self.view.thread, &ask) {
                    self.remark(format!("Nothing can be recorded here: {e}"));
                    self.publish();
                }
            }
            Command::RunUntil(ask) => self.run_until(ask),
            Command::Rewind { writes, registers } => {
                if let Err(e) = self.rewind(&writes, &registers) {
                    self.remark(format!("It cannot go on from there: {e}"));
                }
                self.publish();
            }
            Command::RunOut => self.run_out(),
            Command::RunToNew => self.run_to_new(),
            Command::FlipBranch => self.flip_branch(),
            Command::Skip { value, pops } => self.skip(value, pops),
            Command::GoOn(at) => self.go_on(at),
            Command::Learn(_) | Command::Hold(..) | Command::Write(..) | Command::AddBreakpoint(_) | Command::RemoveBreakpoint(_) | Command::ChangeBreakpoint(..) => self.change(c),
        }
    }

    fn command_while_running(&mut self, c: Command) {
        match c {
            _ if self.ending => {}
            Command::Pause => {
                self.deferred.retain(|c| !is_run(c));
                self.pausing = true;
            }
            Command::Stop => self.end(),
            Command::Detach => {
                self.detach();
                self.finish(Status::Detached);
            }
            Command::Learn(_) | Command::Hold(..) | Command::Write(..) | Command::AddBreakpoint(_) | Command::RemoveBreakpoint(_) | Command::ChangeBreakpoint(..) if self.announce.is_none() || self.deferred.is_empty() => self.change(c),
            // The step under way will most likely be done in a moment.
            _ if self.announce.is_some() => self.deferred.push_back(c),
            Command::SelectThread(id) if self.threads.iter().any(|t| t.id == id && !t.helper) => {
                self.view.thread = id;
                self.publish();
            }
            _ => {}
        }
    }

    /// Commands that work whether the program runs or not.
    fn change(&mut self, c: Command) {
        match c {
            Command::Learn(l) => self.learn(&l),
            Command::Hold(id, on) => self.hold(id, on),
            Command::Write(va, data) => {
                let n = self.shared.remote.write(va, &data);
                self.shared.written();
                self.changed |= n > 0;
                if n < data.len() {
                    self.remark(format!("The memory at {:X} cannot be written", va + n as u64));
                }
                self.unwinder.forget();
                self.learn_watched();
                if self.still {
                    self.look_at_selected();
                }
            }
            c => {
                // There can be thousands, and putting them in place goes through all of them.
                let mut next = Some(c);
                while let Some(c) = next {
                    self.change_point(c);
                    next = self.next_point();
                }
                self.points_changed();
            }
        }
        self.publish();
    }

    /// The command that comes next, if it is about a breakpoint too.
    fn next_point(&mut self) -> Option<Command> {
        let of_it = |c: &Command| matches!(c, Command::AddBreakpoint(_) | Command::RemoveBreakpoint(_) | Command::ChangeBreakpoint(..));
        if !self.deferred.is_empty() {
            return self.deferred.pop_front_if(|c| of_it(c));
        }
        self.ahead = self.ahead.take().or_else(|| self.inbox.try_recv().ok());
        match self.ahead.take_if(|m| matches!(m, Message::Do(c) if of_it(c))) {
            Some(Message::Do(c)) => Some(c),
            _ => None,
        }
    }

    /// Write down what is wanted. `points_changed` does it.
    fn change_point(&mut self, c: Command) {
        match c {
            Command::AddBreakpoint(b) => {
                let mut p = Point::new(self.next_id, b);
                self.next_id += 1;
                p.compile(self.view.arch);
                self.points.push(p);
            }
            Command::RemoveBreakpoint(id) => self.points.retain(|p| p.id != id),
            Command::ChangeBreakpoint(id, b) => {
                if let Some(p) = self.points.iter_mut().find(|p| p.id == id) {
                    if (&p.spec.place, p.spec.trigger) != (&b.place, b.trigger) {
                        p.hits = 0;
                        p.trouble.clear();
                    }
                    p.spec = b;
                    p.compile(self.view.arch);
                }
            }
            _ => {}
        }
    }

    fn set_register(&mut self, name: &str, value: u128) {
        let id = self.view.thread;
        if name.ends_with("ip") {
            self.sends(id, value as u64);
        }
        // Breakpoints own the debug registers.
        let done = self.edit(id, |cpu| cpu.set(name, value)) && self.save(id);
        if done {
            self.changed = true;
            if name.ends_with("ip") {
                self.moved(id);
            }
        } else {
            self.remark(format!("The register {name} cannot be changed"));
        }
        self.look_again();
    }

    // ---- breakpoints

    pub fn points_changed(&mut self) {
        // Modules that load while everything is taken out must not bring it back.
        if self.closing() {
            return;
        }
        for i in 0..self.points.len() {
            let (address, trouble) = self.place_of(i);
            let p = &mut self.points[i];
            (p.address, p.trouble) = (address, trouble);
        }
        self.points_moved();
    }

    /// Whoever stands at a place of `points` has to be told of another one.
    pub fn points_moved(&mut self) {
        self.learn_watched();
        self.taps.tidy();
        self.assign_slots();
        self.dirty = true;
        self.sync();
        self.hand_out_slots();
        self.stale = true;
    }

    /// Threads get the debug registers that are theirs now, and are looked at again a little later.
    pub fn hand_out_slots(&mut self) {
        if !self.still {
            self.give_debug_registers();
        }
        self.recheck = Some(Instant::now() + REFRESH);
    }

    /// Hand out the debug registers. Whoever rests keeps its own, but the threads do not get it. Returns
    /// whether they need others now.
    pub fn assign_slots(&mut self) -> bool {
        let mut slots = points::assign(&mut self.points);
        for s in &mut slots {
            s.take_if(|s| self.taps.rests(s.address) && self.points.iter().any(|p| p.id == s.id && p.quiet()));
        }
        if slots == self.slots {
            return false;
        }
        self.outgoing.extend(self.slots.iter().flatten().filter(|s| !slots.contains(&Some(**s))).map(|s| s.address));
        self.watched.extend(slots.iter().flatten().map(|s| s.address));
        self.slots = slots;
        self.slots_version += 1;
        true
    }

    /// Whether the window under way has the place open.
    pub fn lifted(&self, at: u64) -> bool {
        self.window.as_ref().is_some_and(|w| w.lifted && w.at == at)
    }

    /// Whether an `int3` of ours belongs there now.
    pub fn wanted(&self, at: u64) -> bool {
        // Most places have nothing but a tap.
        let here = self.taps.stand(at) || self.temps.iter().any(|t| t.at == at) || self.points.iter().any(|p| p.address == Some(at) && self.stands(p));
        here && !self.leaving && !self.lifted(at)
    }

    /// Look after `int3`s that the program has overwritten. Those of breakpoints go back in. Others are at a
    /// call and where it returns to, which other code may have in the middle of an instruction.
    pub fn mend(&mut self) {
        let gone = self.shared.remote.mend(|at, code| self.asked(at) || self.taps.at.contains_key(&at) && self.is_call(at, code));
        self.replaced(&gone);
    }

    /// Whether an `int3` there is not only for a tap.
    fn asked(&self, at: u64) -> bool {
        self.temps.iter().any(|t| t.at == at) || self.points.iter().any(|p| p.address == Some(at) && p.software())
    }

    fn is_call(&self, at: u64, code: &[u8]) -> bool {
        let i = Decoder::with_ip(self.pointer() as u32 * 8, code, at, DecoderOptions::NONE).decode();
        !i.is_invalid() && calls(&i)
    }

    /// Whether a breakpoint needs its `int3` now.
    fn stands(&self, p: &Point) -> bool {
        p.software() && !(p.quiet() && p.address.is_some_and(|at| self.taps.rests(at)))
    }

    /// The same as `sync` for one place, which is all that most stops and hits change.
    pub fn settle(&mut self, at: u64) {
        if !self.wanted(at) {
            self.clear(at);
        } else if self.shared.remote.patch(at).is_ok() {
            self.placed.insert(at);
        } else {
            // `sync` tells whose trouble that is.
            self.dirty = true;
        }
    }

    /// Take an `int3` out, unless a mark waits there as well.
    fn clear(&self, at: u64) {
        if self.taps.marks.at(at) {
            self.shared.remote.leave_mark(at);
        } else {
            self.shared.remote.unpatch(at);
        }
    }

    /// Put many `int3`s in place, which are sorted. Learned calls that are none any more are left out and
    /// returned.
    pub fn put(&mut self, places: &[u64]) -> Vec<u64> {
        let fits = |at, code: &[u8]| self.taps.at.get(&at) != Some(&true) || self.is_call(at, code) || self.asked(at);
        let gone = self.shared.remote.patch_all(places, fits);
        self.replaced(&gone);
        gone
    }

    /// Bring the `int3`s in memory in line with what is wanted.
    pub fn sync(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let lifted = self.window.as_ref().filter(|w| w.lifted).map(|w| w.at);
        let mut wanted: Vec<u64> = self.points.iter().filter(|p| self.stands(p)).filter_map(|p| p.address).collect();
        wanted.extend(self.temps.iter().map(|t| t.at));
        wanted.extend(self.taps.all());
        wanted.retain(|a| Some(*a) != lifted && !self.leaving);
        wanted.sort_unstable();
        wanted.dedup();
        let remote = &self.shared.remote;
        let placed = remote.placed();
        let (marked, gone): (Vec<u64>, Vec<u64>) = placed.iter().filter(|a| wanted.binary_search(a).is_err()).partition(|a| self.taps.marks.at(**a));
        marked.into_iter().for_each(|a| remote.leave_mark(a));
        remote.unpatch_all(&gone);
        let mut new = wanted.clone();
        new.retain(|a| placed.binary_search(a).is_err());
        let left = self.put(&new);
        new.retain(|a| left.binary_search(a).is_err());
        let troubles: HashMap<u64, &str> = new.iter().filter_map(|a| Some((*a, self.shared.remote.patch(*a).err()?))).collect();
        self.placed.extend(new);
        for p in self.points.iter_mut().filter(|p| p.software()) {
            if let Some(a) = p.address.filter(|a| wanted.binary_search(a).is_ok()) {
                p.trouble = troubles.get(&a).copied().unwrap_or_default().into();
            }
        }
        self.pages_sync();
        self.gates_sync();
    }

    /// Set the debug registers of every thread that has old ones.
    pub fn give_debug_registers(&mut self) {
        let version = self.slots_version;
        let values = points::registers(&self.slots);
        let late: Vec<u32> = self.threads.iter().filter(|t| t.slots != version).map(|t| t.id).collect();
        for id in late {
            self.holding(id, |e| {
                e.expect_late(id);
                let done = e.edit(id, |cpu| {
                    let mut values = values;
                    // What has just happened is still to be told.
                    values[4] = points::told(&cpu.debug(), &values);
                    cpu.set_debug(values);
                    Some(Part::Debug)
                });
                let traps = e.cpu(id).filter(|_| e.pending != Some(id)).map_or(0, |c| c.debug()[4] & TOLD);
                if let Some(t) = e.thread(id).filter(|_| done) {
                    (t.slots, t.traps) = (version, traps);
                }
            });
        }
    }

    /// Notice a thread that has run into a debug register whose breakpoint is gone, before its new
    /// ones make Windows forget why it traps. Only here can that be told from a trap of the program.
    fn expect_late(&mut self, id: u32) {
        let Some(cpu) = self.cpu(id) else { return };
        let (told, there) = (cpu.debug()[4] & 0xF != 0 && !self.outgoing.is_empty(), self.outgoing.contains(&cpu.ip()));
        // One that has an event waiting has told what it ran into.
        let hazy = cpu.debug()[5] & 0xFF != 0 && self.pending != Some(id);
        if let Some(t) = self.thread(id) {
            t.hazy |= hazy;
            // One that has stopped there is through with it.
            t.late |= told || there && t.passed != Some(cpu.ip());
            t.stood = cpu.ip();
        }
    }

    /// Whether every thread has the debug registers it should have, and none has run into one that
    /// is gone. If not, set them again.
    pub fn check_debug_registers(&mut self) -> bool {
        let want = points::registers(&self.slots);
        let all: Vec<u32> = self.threads.iter().map(|t| t.id).collect();
        let mut good = true;
        for id in all {
            let cpu = self.holding(id, |e| e.cpu(id));
            let debug = cpu.as_ref().map(|c| c.debug());
            if let (Some(cpu), Some(t)) = (cpu, self.thread(id))
                && t.stood != cpu.ip()
            {
                (t.late, t.hazy) = (false, false);
            }
            if debug.is_some_and(|d| !points::same(&d, &want)) {
                good = false;
                if let Some(t) = self.thread(id) {
                    t.slots = u64::MAX;
                }
            }
            good &= self.outgoing.is_empty() || debug.is_none_or(|d| d[4] & 0xF == 0);
        }
        if !good {
            self.give_debug_registers();
        }
        good
    }

    /// A breakpoint was reached: count it, do what it asks for, and say whether to stop.
    pub fn reached(&mut self, id: u32, tid: u32) -> bool {
        let Some(then) = self.applies(id, tid) else { return false };
        if then == Then::Log {
            self.write_log(id, tid);
        }
        self.spent(id);
        then == Then::Stop
    }

    /// Count a hit and say what is to be done, if anything. A condition that cannot be answered stops,
    /// so that somebody learns of it.
    pub fn applies(&mut self, id: u32, tid: u32) -> Option<Then> {
        let p = self.points.iter_mut().find(|p| p.id == id)?;
        p.hits += 1;
        self.stale = true;
        let (hits, then, condition) = (p.hits, p.spec.then, p.condition().cloned());
        match condition.and_then(|a| self.ask(tid, Some(hits), |s| a.holds(s))) {
            Some(Err(e)) => {
                if let Some(p) = self.points.iter_mut().find(|p| p.id == id) {
                    p.misread = e;
                }
                Some(Then::Stop)
            }
            Some(Ok(false)) => None,
            _ => Some(then),
        }
    }

    /// One that is for a single hit has had it.
    pub fn spent(&mut self, id: u32) {
        if self.points.iter().any(|p| p.id == id && p.spec.once) {
            self.points.retain(|p| p.id != id);
            self.points_changed();
        }
    }

    /// Write what a breakpoint is to write. `tid` is at its place, or has just touched what it watches.
    pub fn write_log(&mut self, id: u32, tid: u32) {
        let Some(p) = self.points.iter().find(|p| p.id == id) else { return };
        let (hits, runs, quiet, template, place) = (p.hits, p.spec.trigger.runs(), p.quiet(), p.template().cloned(), p.address);
        let Some(at) = self.cpu(tid).map(|c| c.ip()) else { return };
        let place = place.unwrap_or(at);
        if quiet {
            self.charge(place);
        }
        let short = self.fell_short(place);
        let text = match template {
            Some(t) => self.ask(tid, Some(hits), |s| t.write(s)).unwrap_or_default(),
            // What was accessed is told already, and so is what a tap at the same place knows.
            None if !runs || self.taps.learns(at) || self.log_call(tid, at, short) => return,
            None => self.values_here(tid, at),
        };
        self.tell_as(tid, at, What::Logged { id, text }, false, short);
    }

    // ---- threads

    pub fn thread(&mut self, id: u32) -> Option<&mut Thread> {
        self.threads.iter_mut().find(|t| t.id == id)
    }

    /// Registers of a thread that stands still. There are none of one that runs: they would be kept,
    /// and be old the next moment.
    pub fn cpu(&mut self, id: u32) -> Option<Rc<Cpu>> {
        let gateway = self.wow().then(|| Gateway { range: self.gateway.clone(), remote: &self.shared.remote });
        let t = self.threads.iter_mut().find(|t| t.id == id && (t.frozen || self.pending.is_some()))?;
        if t.live.is_none() {
            t.live = self.exchange.get(t.handle, gateway.as_ref()).map(|mut cpu| {
                let mut debug = cpu.debug();
                if t.traps != 0 {
                    debug[4] = debug[4] & !TOLD | t.traps;
                    cpu.set_debug(debug);
                }
                Rc::new(cpu)
            });
        }
        t.live.clone()
    }

    /// Change registers of a thread that stands still. `false` if that did not work, which `save` tells
    /// for the general ones.
    pub fn edit(&mut self, id: u32, f: impl FnOnce(&mut Cpu) -> Option<Part>) -> bool {
        let Some(mut cpu) = self.cpu(id) else { return false };
        let Some(part) = f(Rc::make_mut(&mut cpu)) else { return false };
        let Some(t) = self.threads.iter_mut().find(|t| t.id == id) else { return false };
        if matches!(part, Part::Control | Part::General) {
            t.live = Some(cpu);
            t.unsaved = if t.unsaved == Some(Part::General) { t.unsaved } else { Some(part) };
            return true;
        }
        let done = self.exchange.set(t.handle, &cpu, part);
        if done {
            t.live = Some(cpu);
        } else {
            // What Windows did not take is read back.
            self.save(id);
            self.thread(id).map(|t| t.live = None);
        }
        done
    }

    /// Hand changed registers to Windows. `false` if it does not take them.
    pub fn save(&mut self, id: u32) -> bool {
        let Some(t) = self.threads.iter_mut().find(|t| t.id == id) else { return false };
        let (Some(part), Some(cpu)) = (t.unsaved.take(), &t.live) else { return true };
        if self.pending != Some(id) {
            t.traps = cpu.debug()[4] & TOLD;
        }
        let done = self.exchange.set(t.handle, cpu, part);
        if !done {
            t.live = None;
        }
        done
    }

    pub fn freeze(&mut self, id: u32) {
        if let Some(t) = self.thread(id).filter(|t| !t.frozen) {
            t.frozen = unsafe { SuspendThread(t.handle) } != u32::MAX;
        }
    }

    pub fn thaw(&mut self, id: u32) {
        let closing = self.closing();
        if self.threads.iter().any(|t| t.id == id && t.frozen && (closing || !t.held)) {
            self.save(id);
        }
        if let Some(t) = self.thread(id).filter(|t| t.frozen && (closing || !t.held)) {
            unsafe { ResumeThread(t.handle) };
            t.frozen = false;
            t.live = None;
            t.since = Instant::now();
        }
    }

    /// Do something for which a thread has to stand still, whether the program runs or not.
    pub fn holding<T>(&mut self, id: u32, f: impl FnOnce(&mut Self) -> T) -> T {
        let runs = self.pending.is_none() && !self.thread(id).is_some_and(|t| t.frozen);
        if runs {
            self.freeze(id);
        }
        let done = f(self);
        if runs {
            self.thaw(id);
        }
        done
    }

    /// How often others than us have suspended a thread.
    pub fn suspend_count(t: &Thread) -> u32 {
        let before = unsafe { SuspendThread(t.handle) };
        if before == u32::MAX {
            return 0;
        }
        unsafe { ResumeThread(t.handle) };
        before.saturating_sub(t.frozen as u32)
    }

    pub fn add_thread(&mut self, id: u32, handle: HANDLE, teb: u64, start: u64) {
        let helper = self.launched.is_none() && start != 0 && start == own_function(c"DbgUiRemoteBreakin");
        self.threads.retain(|t| t.id != id);
        let known = self.names.iter().position(|n| n.0 == id);
        let name = known.map_or_else(String::new, |i| self.names.swap_remove(i).1);
        self.threads.push(Thread {
            id,
            handle,
            start,
            native_teb: teb,
            teb,
            stacks: [0..0, 0..0],
            name,
            helper,
            frozen: false,
            suspended: false,
            live: None,
            unsaved: None,
            shown: None,
            before: None,
            passed: None,
            unmet: None,
            traps: 0,
            owed: None,
            awaited: None,
            sent: None,
            told: [0; 18],
            fired: None,
            threw: None,
            thrown: 0,
            kept: None,
            trap: false,
            stray: false,
            unborn: true,
            late: false,
            hazy: false,
            stood: 0,
            since: Instant::now(),
            early: false,
            slots: 0,
            fresh: self.launched.is_some() || self.view.stop > 0,
            held: false,
            waits: None,
        });
        if self.window.is_some() || self.pausing {
            self.freeze(id);
        }
        self.show_threads();
    }

    pub fn remove_thread(&mut self, id: u32) {
        if self.recorder.as_ref().is_some_and(|r| r.thread == id) {
            self.record_end(Ended::Lost("The thread has ended".into()));
        }
        self.threads.retain(|t| t.id != id);
        self.forget_calls(id);
        self.forget_gates(id);
        self.unplant(|t| t.thread == Some(id));
        if self.window.as_ref().is_some_and(|w| w.thread == id) {
            self.close_window();
        }
        if self.goal.thread() == Some(id) {
            self.within = None;
            self.goal = Goal::Run;
        }
        if self.view.thread == id {
            self.view.thread = self.threads.iter().find(|t| t.id == self.main).or(self.threads.iter().find(|t| !t.helper)).map_or(0, |t| t.id);
        }
        self.show_threads();
    }

    pub fn show_threads(&mut self) {
        let ip = |t: &Thread| t.shown.as_ref().map_or(t.start, |c| c.ip());
        let shown = |t: &Thread| Shown { id: t.id, name: t.name.clone(), ip: ip(t), teb: t.teb, suspended: t.suspended, held: t.held, waits: t.waits };
        self.view.threads = self.threads.iter().filter(|t| !t.helper).map(shown).collect();
        self.stale = true;
    }

    /// Where a thread keeps its data and its stacks. The 32-bit side appears a little later.
    pub fn place_thread(&mut self, i: usize) {
        let (wow, remote) = (self.wow(), &self.shared.remote);
        let t = &mut self.threads[i];
        let teb = t.native_teb;
        if t.stacks[0].is_empty()
            && let (Some(top), Some(bottom)) = (remote.u64(teb + 8), remote.u64(teb + 0x1478))
        {
            t.stacks[0] = bottom..top;
        }
        if wow && t.stacks[1].is_empty() {
            let teb32 = teb.wrapping_add_signed(remote.u32(teb + 0x180C).filter(|o| *o != 0).map_or(0x2000, |o| o as i32) as i64);
            if remote.u32(teb32 + 0x18) == Some(teb32 as u32) {
                t.teb = teb32;
                if let (Some(top), Some(bottom)) = (remote.u32(teb32 + 4), remote.u32(teb32 + 0xE0C)) {
                    t.stacks[1] = bottom as u64..top as u64;
                }
            }
        }
    }

    /// No new windows and no stops: it is about to be over.
    pub fn closing(&self) -> bool {
        self.ending || self.leaving
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Readers must not lift guards any more.
        self.shared.remote.set_still(false);
    }
}

pub fn is_run(c: &Command) -> bool {
    use Command::*;
    matches!(c, Continue | ContinueWithException | StepInto | StepOver | StepOut | StepWithin { .. } | RunTo(_) | Record(_) | RunUntil(_) | RunOut | RunToNew)
}

/// The same for the selected thread alone.
fn is_step(c: &Command) -> bool {
    use Command::*;
    matches!(c, StepInto | StepOver | StepOut | StepWithin { .. } | Record(_) | RunUntil(_) | RunOut)
}

pub fn wait(ms: u32) -> Option<DEBUG_EVENT> {
    let mut e = DEBUG_EVENT::default();
    (unsafe { WaitForDebugEventEx(&mut e, ms) } != 0).then_some(e)
}

/// Address of a function in ntdll, which Windows loads at one address for all programs.
pub fn own_function(name: &std::ffi::CStr) -> u64 {
    unsafe {
        let ntdll = GetModuleHandleW(sys::wide(Path::new("ntdll.dll")).as_ptr());
        if ntdll.is_null() { 0 } else { GetProcAddress(ntdll, name.as_ptr() as _).map_or(0, |f| f as usize as u64) }
    }
}
