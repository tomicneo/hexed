//! The Win32 debug API, for 64-bit programs and 32-bit ones running under WOW64.
//!
//! `engine` holds the debug loop and what each debug event does, `run` decides how the program
//! moves on (stepping, passing breakpoints), the other files each know one thing.
//!
//! What stops: breakpoints, the program's own `int3`, and exceptions, both when they are raised and
//! when nobody has handled them. Exceptions that programs throw in normal operation (C++, .NET,
//! Ctrl+C and the like) are logged and passed on, and only stop when nobody handles them.
//!
//! What other threads do while one is stepped: a single instruction runs alone, everything else
//! stands still, unless it is a system call that takes long, which might be waiting for one of
//! them. Stepping over a call, out of a function and running to an address let every thread run;
//! a breakpoint that another thread hits meanwhile stops there and ends the step.
//!
//! `watch` stands apart from all of this: it looks at a program without debugging it.
use super::*;
use std::{
    sync::{Mutex, atomic::{AtomicUsize, Ordering}, mpsc},
};

mod carry;
mod cpu;
mod engine;
mod events;
mod exception;
mod exports;
mod facts;
mod gates;
mod halt;
mod handles;
mod life;
mod list;
mod marks;
mod memory;
mod moves;
mod pages;
mod points;
mod record;
mod regions;
mod run;
mod scope;
mod sys;
mod taps;
#[cfg(test)]
mod tests;
mod unwind;
mod waits;
mod watch;
mod within;

pub use list::processes;

/// What the debug loop shares with everybody else.
struct Shared {
    view: Mutex<Arc<View>>,
    remote: Arc<memory::Remote>,
    /// What has happened since somebody last asked. Bounded, see `Engine::tell`.
    batch: Mutex<Batch>,
    /// The last one made.
    recording: Mutex<Option<Arc<recording::Recording>>>,
    /// How many writes were sent and are not carried out yet.
    writes: AtomicUsize,
    wake: Box<dyn Fn() + Send + Sync>,
}

enum Message {
    Do(Command),
    /// The session was dropped.
    Quit,
    /// Let a test reach what no command can ask for yet.
    #[cfg(test)]
    With(Box<dyn FnOnce(&mut engine::Engine) + Send>),
}

enum Target {
    Launch(Launch),
    Attach(u32),
}

/// One program that is debugged or looked at. Dropping it ends a program it started and lets go of any other.
pub struct Session {
    shared: Arc<Shared>,
    commands: mpsc::Sender<Message>,
    /// Disconnects when the debug loop has ended.
    ended: Mutex<mpsc::Receiver<()>>,
    handles: handles::Handles,
}

impl Session {
    pub fn launch(what: Launch, breakpoints: Vec<Breakpoint>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::start(Target::Launch(what), breakpoints, Box::new(wake))
    }

    /// Stops the program as soon as it can and shows its main thread.
    pub fn attach(pid: u32, breakpoints: Vec<Breakpoint>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::start(Target::Attach(pid), breakpoints, Box::new(wake))
    }

    /// Reads the memory of a running program without debugging it, and writes to it if Windows allows that.
    /// It never stands still for this. What there is comes once a second, as far as it has changed.
    /// Only `Command::Write` and `Command::Detach` do something. See `View::looks`.
    pub fn look(pid: u32, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let view = View { pid, looks: true, ..Default::default() };
        Self::spawn(view, Box::new(wake), move |shared, inbox| watch::run(pid, shared, inbox))
    }

    fn start(target: Target, breakpoints: Vec<Breakpoint>, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        let points: Vec<_> = breakpoints.into_iter().zip(1..).map(|(b, id)| points::Point::new(id, b)).collect();
        let view = View {
            program: if let Target::Launch(l) = &target { l.program.clone() } else { PathBuf::new() },
            pid: if let Target::Attach(pid) = target { pid } else { 0 },
            breakpoints: points.iter().map(|p| p.armed()).collect(),
            ..Default::default()
        };
        Self::spawn(view, wake, move |shared, inbox| engine::run(target, points, shared, inbox))
    }

    /// A thread for `work`, which begins with this view.
    fn spawn(view: View, wake: Box<dyn Fn() + Send + Sync>, work: impl FnOnce(Arc<Shared>, mpsc::Receiver<Message>) + Send + 'static) -> Self {
        let shared = Arc::new(Shared { view: Mutex::new(Arc::new(view)), remote: Default::default(), batch: Default::default(), recording: Default::default(), writes: Default::default(), wake });
        let (commands, inbox) = mpsc::channel();
        let (alive, ended) = mpsc::channel();
        let theirs = shared.clone();
        let spawned = std::thread::Builder::new().name("debugger".into()).spawn(move || {
            let _alive = alive;
            work(theirs, inbox);
        });
        if spawned.is_err() {
            shared.change(|v| v.status = Status::Failed("The system is out of resources".into()));
        }
        Self { shared, commands, ended: Mutex::new(ended), handles: Default::default() }
    }

    /// The latest state. Cheap.
    ///
    /// Threads, modules and breakpoints are kept up to date while the program runs. Registers,
    /// call stack and memory regions are those of the last stop.
    pub fn view(&self) -> Arc<View> {
        self.shared.view()
    }

    /// Everything that happened since the last call. Cheap when that is nothing.
    pub fn take(&self) -> Batch {
        let mut b = self.shared.batch();
        let modules = b.modules.clone();
        std::mem::replace(&mut *b, Batch { modules, ..Default::default() })
    }

    /// The one recording that is kept.
    pub fn recording(&self) -> Option<Arc<recording::Recording>> {
        self.shared.recording.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// What a handle of the program is, such as the path of a file. Asks Windows, so only for values
    /// that are on screen, while the program is stopped.
    pub fn handle(&self, value: u64) -> Option<String> {
        let v = self.view();
        if v.stopped() { self.handles.name(&self.shared.remote, v.stop, value) } else { None }
    }

    /// Never waits. Stepping commands sent while a step is still under way are done in turn, others
    /// that need a stopped program are ignored while it runs.
    pub fn send(&self, command: Command) {
        if let Command::Write(..) = command {
            self.shared.writes.fetch_add(1, Ordering::SeqCst);
        }
        let _ = self.commands.send(Message::Do(command));
    }

    /// Whether something that was sent is still to be written, so that nobody can tell yet what became of it.
    pub fn writing(&self) -> bool {
        self.shared.writes.load(Ordering::SeqCst) > 0
    }

    /// End it, once it has carried out what it was sent before. Returns the last state.
    pub fn end(self) -> Arc<View> {
        let shared = self.shared.clone();
        drop(self);
        shared.view()
    }

    /// Works from any thread, and stays valid (reading nothing) after the program has ended.
    pub fn memory(&self) -> SharedMemory {
        self.shared.remote.clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.commands.send(Message::Quit);
        // hexed may be about to exit, and must not leave breakpoints behind in the program.
        if let Ok(ended) = self.ended.lock() {
            let _ = ended.recv_timeout(life::LONGEST);
        }
    }
}

impl Shared {
    /// One of the writes that were sent is carried out, or refused.
    fn written(&self) {
        self.writes.fetch_sub(1, Ordering::SeqCst);
    }

    fn batch(&self) -> std::sync::MutexGuard<'_, Batch> {
        self.batch.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn view(&self) -> Arc<View> {
        self.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn publish(&self, view: Arc<View>) {
        *self.view.lock().unwrap_or_else(|e| e.into_inner()) = view;
        (self.wake)();
    }

    fn change(&self, f: impl FnOnce(&mut View)) {
        let mut v = (*self.view()).clone();
        v.revision += 1;
        f(&mut v);
        self.publish(v.into());
    }
}
