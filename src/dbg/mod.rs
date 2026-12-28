//! Debugger for native programs. Nothing in here knows about the UI.
//!
//! A `Session` owns a thread that runs the debug loop. Callers send `Command`s and read
//! immutable `View`s; a new one is published whenever something changes. What happens between two
//! views is a stream of `Entry`s, which `Session::take` hands over.
use crate::{
    core::ask::{Ask, Template},
    re::{
        image::Arch,
        seen::{Build, Kinds},
        source::Kept,
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, ops::Range, path::PathBuf, sync::Arc};

#[cfg_attr(all(windows, target_arch = "x86_64"), path = "windows/mod.rs")]
#[cfg_attr(not(all(windows, target_arch = "x86_64")), path = "unsupported.rs")]
mod backend;
pub mod exports;
pub mod journal;
pub mod live;
pub mod moment;
pub mod recording;
pub mod story;

pub use backend::Session;

/// Where to stop first after starting a program.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum FirstStop {
    /// The program's entry point.
    #[default]
    Entry,
    /// As soon as the loader has set the process up, before TLS callbacks and DLL code.
    Loader,
    /// The first code of the program itself, which may be a TLS callback.
    Code,
    /// Only at breakpoints.
    Never,
    /// The first line of `main`. The window looks that up and stops there with a breakpoint, since the
    /// engine knows nothing of lines.
    Main,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Launch {
    pub program: PathBuf,
    /// Command line after the program name, verbatim.
    pub arguments: String,
    /// The program's own folder when empty.
    pub folder: Option<PathBuf>,
    pub first_stop: FirstStop,
    /// Clear the marks in the PEB that tell a program it is being debugged.
    pub hide: bool,
    /// Without a window for its console, so that tests do not fill the screen with them.
    #[serde(skip)]
    pub windowless: bool,
    /// Edits that are not on disk, put into the modules as they load. From `change::for_launch`.
    #[serde(skip)]
    pub patches: Vec<Patch>,
}

/// Bytes to change in the program once `place` is loaded, if `old` is what is there.
#[derive(Clone, PartialEq, Debug)]
pub struct Patch {
    pub place: Place,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

/// A place that survives relocation: modules load at a different address each time.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum Place {
    Address(u64),
    /// Module file name (case ignored) and offset from its base. Waits until the module loads.
    Module(String, u64),
    /// Module file name and the name of an export. Resolved when the module loads.
    Export(String, String),
    /// The text of an `Ask`. Resolved at the start, when modules load and at every stop.
    Path(String),
    /// For events, which have no address.
    Anywhere,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Trigger {
    /// Software breakpoint: any number of them.
    #[default]
    Execute,
    /// Debug registers: at most four at once, `size` 1, 2, 4 or 8, aligned.
    ExecuteHardware,
    Write(u8),
    ReadWrite(u8),
    /// Any access to a range too large for a debug register, by protecting its pages.
    Touch { write: bool, len: u32 },
    /// An exception with this code. 0 means any.
    Throw(u32),
    /// A module loads.
    Load,
    /// A thread starts.
    Thread,
    /// The program sends debug output.
    Say,
}

/// What a debug register waits for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Execute,
    Write,
    ReadWrite,
}

impl Trigger {
    /// The access and size it needs a debug register for. `None` for everything that does not.
    pub fn slot(self) -> Option<(Access, u8)> {
        match self {
            Trigger::ExecuteHardware => Some((Access::Execute, 1)),
            Trigger::Write(n) => Some((Access::Write, n)),
            Trigger::ReadWrite(n) => Some((Access::ReadWrite, n)),
            _ => None,
        }
    }
    /// Set on an instruction, as opposed to data or events.
    pub fn runs(self) -> bool {
        matches!(self, Trigger::Execute | Trigger::ExecuteHardware)
    }
}

/// What a breakpoint does when it is reached and its condition holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Then {
    #[default]
    Stop,
    /// Write `Breakpoint::log` and go on.
    Log,
    /// Go on without a word: for exceptions the program handles itself.
    Pass,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Breakpoint {
    pub place: Place,
    pub trigger: Trigger,
    pub enabled: bool,
    /// Stop only when this holds, such as `rcx == 5 && [rsp+8] != 0`. Empty means always.
    pub condition: String,
    /// Remove it after the first hit.
    pub once: bool,
    #[serde(default)]
    pub then: Then,
    /// The text of a `Template`. Empty means the call with its arguments, or the value.
    #[serde(default)]
    pub log: String,
    /// For events: part of the module's name or of the text.
    #[serde(default)]
    pub filter: String,
    /// The line of the text it is set on, to find that again when the program is built anew.
    /// `ui::source` keeps `place` where the line is.
    #[serde(default)]
    pub line: Option<Kept>,
    /// That line could not be found again for certain. It is turned off until the user decides.
    #[serde(default)]
    pub lost: bool,
    /// Only counts for the classes. Never kept and never taken for one of the user's.
    #[serde(skip)]
    pub quiet: bool,
    #[serde(skip)]
    pub lowered: Lowered,
    #[serde(skip)]
    pub homes: Homes,
}

/// The files that it is kept with, if its place does not say which one that is. They are known from where it was
/// found or what was open when it was set, and say nothing about whether two are the same.
#[derive(Clone, Debug, Default)]
pub struct Homes(pub Vec<PathBuf>);

impl PartialEq for Homes {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// What the engine evaluates: the user's texts with every symbol looked up. `session::lower` makes
/// it when a breakpoint is sent, and again whenever names change.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Lowered {
    /// Of a `Place::Path`.
    pub place: Option<Ask>,
    pub condition: Option<Ask>,
    pub log: Option<Template>,
}

impl Breakpoint {
    pub fn at(place: Place) -> Self {
        Self { place, trigger: Trigger::Execute, enabled: true, condition: String::new(), once: false, then: Then::Stop, log: String::new(), filter: String::new(), line: None, lost: false, quiet: false, lowered: Lowered::default(), homes: Homes::default() }
    }
}

/// A breakpoint as the running session sees it.
#[derive(Clone, PartialEq, Debug)]
pub struct Armed {
    pub id: u32,
    pub spec: Breakpoint,
    /// Resolved address, once its module is loaded.
    pub address: Option<u64>,
    pub hits: u64,
    /// Why it is not working, such as a bad condition or no free debug register.
    pub error: String,
}

/// Where to stop in a function that is called at this address: at its first line, or not at all.
/// The debug loop asks while the program is held.
#[derive(Clone)]
pub struct Enter(pub Arc<dyn Fn(u64) -> Option<u64> + Send + Sync>);

impl std::fmt::Debug for Enter {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Enter")
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    Continue,
    /// Continue and hand the current exception to the program instead of swallowing it.
    ContinueWithException,
    Pause,
    StepInto,
    StepOver,
    StepOut,
    /// Step the selected thread until it leaves these ranges, which are a line of source, or returns.
    /// Calls are passed over, or looked into where `into` says so.
    StepWithin { ranges: Vec<Range<u64>>, into: Option<Enter> },
    RunTo(u64),
    /// End the program.
    Stop,
    /// Let it run on without the debugger.
    Detach,
    SelectThread(u32),
    SetRegister(String, u128),
    Write(u64, Vec<u8>),
    AddBreakpoint(Breakpoint),
    RemoveBreakpoint(u32),
    ChangeBreakpoint(u32, Breakpoint),
    /// What to watch without stopping. Replaces what was watched before.
    Learn(Learn),
    /// Record the selected thread from here on.
    Record(RecordAsk),
    /// Step the selected thread until this holds.
    RunUntil(Ask),
    /// Run until the selected thread is back in the user's own code.
    RunOut,
    /// Run until code is reached that was not there when the program started.
    RunToNew,
    /// Send the conditional branch at the instruction pointer the other way.
    FlipBranch,
    /// Do not run the instruction at the instruction pointer. For a call: the result it pretends to
    /// have, and how many bytes of arguments to remove.
    Skip { value: Option<u64>, pops: Option<u16> },
    /// Go on from this address instead.
    GoOn(u64),
    /// Back to an earlier step of the recording: put these bytes and registers back.
    Rewind { writes: Vec<(u64, Vec<u8>)>, registers: Vec<(String, u128)> },
    /// Keep a thread from running, or no longer.
    Hold(u32, bool),
}

/// What to learn while the program runs. The UI decides, in `ui/learn.rs`.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Learn {
    pub on: bool,
    pub round: u32,
    /// Functions to mark when they run.
    pub starts: Vec<Place>,
    /// Blocks to mark: the function's start, and offsets from it.
    pub blocks: Vec<(Place, Vec<u32>)>,
    /// Calls whose arguments and result are wanted.
    pub calls: Vec<Place>,
}

/// Limits of a recording, and the modules counted as the user's own code.
#[derive(Clone, PartialEq, Debug)]
pub struct RecordAsk {
    pub steps: u32,
    pub bytes: u32,
    pub millis: u32,
    pub own: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Reason {
    /// First stop after launching or attaching.
    Ready,
    Step,
    Pause,
    /// Id of the breakpoint.
    Breakpoint(u32),
    /// The program's own `int3`.
    Trap,
    /// Code, readable name, and what happened, such as "reading address 0".
    Exception { code: u32, name: String, detail: String, first_chance: bool },
    /// Code that was not there when the program started is about to run.
    NewCode,
    /// The recording is over.
    Recorded(recording::Ended),
    /// What `Command::RunUntil` waited for has come true.
    Until,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Status {
    #[default]
    Starting,
    Running,
    Stopped(Reason),
    Exited(u32),
    Detached,
    /// Could not start or attach. The text is a plain sentence.
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    General,
    Flags,
    Segment,
    Float,
    Vector,
    Debug,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Register {
    pub name: &'static str,
    pub group: Group,
    pub value: u128,
    /// In bytes. A flag has 0.
    pub size: u8,
    /// Differs from the previous stop of this thread.
    pub changed: bool,
}

pub type Registers = Vec<Register>;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Thread {
    pub id: u32,
    /// From `SetThreadDescription`, else empty.
    pub name: String,
    pub ip: u64,
    pub teb: u64,
    pub suspended: bool,
    /// Kept from running by the user, with `Command::Hold`.
    pub held: bool,
    /// The thread it waits for, when that can be told.
    pub waits: Option<u32>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Module {
    pub name: String,
    pub path: PathBuf,
    pub base: u64,
    pub size: u64,
    /// The same as `Image::build` of its file, unless that is another version.
    pub build: Option<Build>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegionKind {
    Image,
    Mapped,
    Private,
    Stack,
    Heap,
}

/// Committed memory with one protection.
#[derive(Clone, PartialEq, Debug)]
pub struct Region {
    pub range: Range<u64>,
    pub kind: RegionKind,
    pub read: bool,
    pub write: bool,
    pub exec: bool,
    pub guard: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Frame {
    pub ip: u64,
    pub sp: u64,
    /// Where it returns to, 0 for the last one.
    pub ret: u64,
    /// The general registers as this call left them, in the order iced numbers them.
    pub regs: [u64; 16],
    /// One bit for each of `regs` that is known.
    pub sure: u16,
}

/// Everything about the program at one moment.
#[derive(Clone, Debug)]
pub struct View {
    /// Goes up with every published view.
    pub revision: u64,
    /// Goes up with every stop. Memory read under one value belongs together.
    pub stop: u64,
    pub status: Status,
    pub pid: u32,
    pub arch: Arch,
    pub program: PathBuf,
    pub threads: Vec<Thread>,
    /// The selected thread; registers and frames are its.
    pub thread: u32,
    pub registers: Registers,
    pub frames: Vec<Frame>,
    pub modules: Arc<[Module]>,
    /// Sorted by address.
    pub regions: Arc<[Region]>,
    pub breakpoints: Vec<Armed>,
    /// Nobody debugs it, hexed only looks at its memory: see `Session::look`. It is never stopped, so there
    /// are no registers, frames and breakpoints, `stop` stays 0, and `Thread::ip` is where a thread began.
    /// Modules, threads and regions are those of about a second ago.
    pub looks: bool,
    /// Windows lets hexed read it but not write to it. Only known for one that hexed `looks` at.
    pub readonly: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            revision: 0,
            stop: 0,
            status: Status::Starting,
            pid: 0,
            arch: Arch::X64,
            program: PathBuf::new(),
            threads: vec![],
            thread: 0,
            registers: vec![],
            frames: vec![],
            modules: Arc::new([]),
            regions: Arc::new([]),
            breakpoints: vec![],
            looks: false,
            readonly: false,
        }
    }
}

impl View {
    pub fn alive(&self) -> bool {
        matches!(self.status, Status::Starting | Status::Running | Status::Stopped(_))
    }
    /// Whether the debugger has it: it is there, and not only looked at.
    pub fn debugged(&self) -> bool {
        self.alive() && !self.looks
    }
    pub fn stopped(&self) -> bool {
        matches!(self.status, Status::Stopped(_))
    }
    /// Whether nothing can stop at a place, because the program it is in is only looked at. What names no file
    /// can only be about the program that runs.
    pub fn only_looks_at(&self, place: &Place) -> bool {
        let loaded = |n: &str| self.modules.iter().any(|m| m.name.eq_ignore_ascii_case(n));
        self.looks && self.alive() && !matches!(place, Place::Module(n, _) | Place::Export(n, _) if !loaded(n))
    }
    pub fn register(&self, name: &str) -> Option<u64> {
        self.registers.iter().find(|r| r.name.eq_ignore_ascii_case(name)).map(|r| r.value as u64)
    }
    pub fn ip(&self) -> Option<u64> {
        self.register(if self.arch == Arch::X64 { "rip" } else { "eip" })
    }
    pub fn sp(&self) -> Option<u64> {
        self.register(if self.arch == Arch::X64 { "rsp" } else { "esp" })
    }
    /// What is being debugged: the program, or the library that a program of Windows was started for.
    pub fn main(&self) -> Option<&Module> {
        let same = |m: &&Module| m.path.as_os_str().eq_ignore_ascii_case(&self.program);
        self.modules.iter().find(same).or(self.modules.first())
    }
    pub fn module_at(&self, va: u64) -> Option<&Module> {
        self.modules.iter().find(|m| (m.base..m.base + m.size).contains(&va))
    }
    /// `va` in a form that survives a restart.
    pub fn place(&self, va: u64) -> Place {
        self.module_at(va).map_or(Place::Address(va), |m| Place::Module(m.name.to_lowercase(), va - m.base))
    }
    pub fn address(&self, place: &Place) -> Option<u64> {
        match place {
            Place::Address(a) => Some(*a),
            Place::Module(n, rva) => self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(n)).map(|m| m.base + rva),
            // Only the engine looks these up. `Armed::address` has the answer.
            Place::Export(..) | Place::Path(_) | Place::Anywhere => None,
        }
    }
}

// ---- The stream: small facts, each with a place

/// A place in `Batch::modules`, which only grows during a session, so it stays valid after an unload.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Spot {
    /// `Spot::BARE` when `offset` is the address itself.
    pub module: u16,
    pub offset: u64,
}

impl Spot {
    pub const BARE: u16 = u16::MAX;

    pub fn bare(va: u64) -> Self {
        Self { module: Self::BARE, offset: va }
    }
    pub fn module(self, modules: &[Module]) -> Option<&Module> {
        modules.get(self.module as usize)
    }
    /// Where it was in this session.
    pub fn address(self, modules: &[Module]) -> u64 {
        self.module(modules).map_or(self.offset, |m| m.base.wrapping_add(self.offset))
    }
    /// `demo.exe+1234`, or the address.
    pub fn text(self, modules: &[Module]) -> String {
        self.module(modules).map_or_else(|| format!("{:X}", self.offset), |m| format!("{}+{:X}", m.name, self.offset))
    }
}

/// One fact about the run.
#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    /// Goes up by one with every entry of a session.
    pub seq: u64,
    /// Since the start.
    pub micros: u64,
    pub thread: u32,
    /// The stop it belongs to, as in `View::stop`: the one it led to when it happened while the
    /// program ran, or else the one the program stood at.
    pub stop: u64,
    /// The instruction, or the module for loads.
    pub at: Spot,
    /// More than 1 when equal facts were folded.
    pub times: u32,
    /// There were more, which nobody counted.
    pub at_least: bool,
    /// This very outcome was made by the user or by hexed.
    pub forced: bool,
    /// Recorded after something in the program was changed. See `keep`.
    pub changed: bool,
    pub what: What,
}

impl Entry {
    /// An entry that says only what happened, for tests and for whoever fills in the rest.
    pub fn of(seq: u64, at: Spot, what: What) -> Self {
        Self { seq, micros: 0, thread: 0, stop: 0, at, times: 1, at_least: false, forced: false, changed: false, what }
    }

    /// Bytes of text in it, for the limits.
    pub fn text(&self) -> usize {
        match &self.what {
            What::Call { texts, .. } => texts.iter().map(|t| t.1.len()).sum(),
            What::Logged { text, .. } | What::Said(text) | What::Remark(text) => text.len(),
            What::Threw { name, detail, .. } => name.len() + detail.len(),
            _ => 0,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum What {
    Branch { taken: bool },
    /// An indirect call or jump, and the export it led to.
    Went { to: Spot, name: Option<Arc<str>> },
    Call { to: Spot, name: Option<Arc<str>>, args: [u64; 6], kinds: [Kinds; 6], texts: Box<[(u8, String)]> },
    /// `call` is the `seq` of the call, `error` the thread's last error, which is always read.
    Return { call: u64, value: u64, kind: Kinds, error: u32 },
    Access {
        write: bool,
        size: u8,
        address: u64,
        to: Option<Spot>,
        /// Register and displacement the address was made from.
        base: Option<(u8, i64)>,
        /// From the stack pointer at the function's entry.
        frame: Option<i32>,
        old: Option<u64>,
        new: u64,
        writer: Writer,
    },
    /// Written by the breakpoint with this id.
    Logged { id: u32, text: String },
    Stopped(Reason),
    Threw { code: u32, name: String, detail: String, first_chance: bool, address: Option<u64> },
    Module { loaded: bool },
    Thread { began: bool, start: u64 },
    /// Debug output of the program.
    Said(String),
    /// A debugger check that hexed answered.
    Answered(&'static str),
    /// hexed about itself.
    Remark(String),
}

/// How sure it is which instruction made an access.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Writer {
    Known,
    /// 32-bit code, whose previous instruction cannot be decoded with certainty.
    JustBefore,
    /// Found changed afterwards, such as by the system.
    Outside,
}

/// What `Session::take` hands over. Only `Debugger::observe` calls it.
#[derive(Clone, Debug)]
pub struct Batch {
    pub entries: Vec<Entry>,
    /// Places where a mark was put, which makes "did not run" mean something. Never dropped.
    pub marked: Vec<Placed>,
    /// The round whose marks have all been put, so that what is not in `ran` did not run.
    pub complete: Option<u32>,
    /// Marks that fired: at most one per mark and round, so never dropped.
    pub ran: Vec<Ran>,
    /// Bytes of text in the entries.
    pub text: usize,
    /// One per stop, made by the engine, so that queued steps are not missed.
    pub stops: VecDeque<Past>,
    /// Every module of this session, unloaded ones too.
    pub modules: Arc<[Module]>,
    /// Entries and stops there was no room for, because nobody came to take them.
    pub dropped: u64,
    pub lost_stops: u64,
}

impl Default for Batch {
    fn default() -> Self {
        Self { entries: vec![], text: 0, marked: vec![], complete: None, ran: vec![], stops: VecDeque::new(), modules: Arc::new([]), dropped: 0, lost_stops: 0 }
    }
}

impl Batch {
    /// Nothing new in it.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.marked.is_empty() && self.complete.is_none() && self.ran.is_empty() && self.stops.is_empty() && self.dropped + self.lost_stops == 0
    }
}

/// A mark that was put into the program.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Placed {
    pub at: Spot,
    pub round: u32,
    /// The start of a function, or else a block inside of one.
    pub start: bool,
}

/// A mark that fired.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ran {
    pub at: Spot,
    pub round: u32,
    pub order: u32,
}

/// A slim record of one stop: at most 15 KB, everything large is shared.
#[derive(Clone, Debug)]
pub struct Past {
    pub stop: u64,
    pub thread: u32,
    pub reason: Reason,
    pub registers: Registers,
    /// The innermost `Past::FRAMES`.
    pub frames: Box<[Frame]>,
    /// Memory from the stack pointer on.
    pub stack: (u64, Arc<[u8]>),
    pub modules: Arc<[Module]>,
    pub regions: Arc<[Region]>,
}

impl Past {
    pub const FRAMES: usize = 64;
    pub const STACK: usize = 4096;

    /// Bytes it holds by itself: a map of the memory is shared with the stop before as long as it
    /// stays the same.
    fn size(&self, before: Option<&Past>) -> usize {
        let map = if before.is_some_and(|b| Arc::ptr_eq(&b.regions, &self.regions)) { 0 } else { size_of_val(&*self.regions) };
        size_of::<Self>() + size_of_val(&self.registers[..]) + size_of_val(&*self.frames) + self.stack.1.len() + map
    }
}

/// Drop the oldest stops beyond the last 500 or 32 MB. Returns how many went.
pub fn trim(stops: &mut VecDeque<Past>) -> usize {
    const STOPS: usize = 500;
    const BYTES: usize = 32 << 20;
    let mut bytes = 0;
    let kept = (0..stops.len()).rev().take(STOPS).take_while(|&i| {
        bytes += stops[i].size(i.checked_sub(1).map(|i| &stops[i]));
        // The newest one stays, however large.
        bytes <= BYTES || i + 1 == stops.len()
    });
    let over = stops.len() - kept.count();
    stops.drain(..over);
    over
}

/// How much of a fact may be kept with the file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keepable {
    All,
    /// Where something went and what it was, but not how often a branch was taken.
    Places,
    Nothing,
}

/// The one rule about facts after a change. An entry is `changed` after a register, memory, a branch,
/// a skip, a rewind, the instruction pointer or a swallowed exception was changed, or with
/// `Launch::patches`, but not after an answer to a debugger check or a breakpoint of hexed's own.
pub fn keep(e: &Entry) -> Keepable {
    match (e.forced, e.changed) {
        (true, _) => Keepable::Nothing,
        (_, true) => Keepable::Places,
        _ => Keepable::All,
    }
}

/// A program that could be attached to.
#[derive(Clone, PartialEq, Debug)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    /// Empty when we may not look.
    pub path: PathBuf,
    pub title: String,
    pub arch: Arch,
}

/// Reads another program's memory. Shared with live documents and background jobs.
pub trait Memory: Send + Sync {
    /// Fill `out` from `va` on. Returns how many leading bytes could be read.
    /// Software breakpoints are hidden: the original bytes come back.
    fn read(&self, va: u64, out: &mut [u8]) -> usize;
    /// What memory there is right now, also while the program runs, without what it is used for.
    /// `None` if only `View::regions` tells.
    fn map(&self) -> Option<Vec<Region>> {
        None
    }
}

/// Nothing can be read, such as in tests that show no memory.
impl Memory for () {
    fn read(&self, _: u64, _: &mut [u8]) -> usize {
        0
    }
}

pub type SharedMemory = Arc<dyn Memory>;

/// Programs the user could attach to, by name.
pub fn processes() -> Vec<Process> {
    backend::processes()
}

/// Whether this build can debug at all.
pub fn supported() -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
}
