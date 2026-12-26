//! hexed's side: starts helpers, answers what they ask, and ends them when they take too much.
use super::{wire::*, *};
use crate::core::jobs::Token;
use std::{
    io::{self, Read},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Condvar, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::Instant,
};

/// The argument that makes `main` call `serve` and do nothing else.
pub const HELPER: &str = "--decompile-helper";

/// Helpers at work at the same time; whoever comes later waits.
const AT_ONCE: usize = 4;
/// Helpers that wait for work, so that the next function need not wait for one to start.
const KEPT: usize = 2;
/// How often to look whether the work was cancelled.
const TICK: Duration = Duration::from_millis(15);

pub struct Decompiler {
    start: Box<dyn Fn() -> io::Result<Command> + Send + Sync>,
    idle: Mutex<Vec<Helper>>,
    busy: Mutex<usize>,
    free: Condvar,
}

impl Default for Decompiler {
    /// With this very program as the helper.
    fn default() -> Self {
        Self::with(|| {
            let mut command = Command::new(std::env::current_exe()?);
            command.arg(HELPER);
            Ok(command)
        })
    }
}

impl Decompiler {
    /// `start` gives the command that ends up in `serve`.
    pub fn with(start: impl Fn() -> io::Result<Command> + Send + Sync + 'static) -> Self {
        Self { start: Box::new(start), idle: Mutex::default(), busy: Mutex::default(), free: Condvar::new() }
    }

    /// Slow work, for a job. Several may call it at once. The error is a sentence.
    pub fn decompile(&self, context: &dyn Context, function: u64, limits: &Limits, token: &Token) -> Result<Pseudo, String> {
        let _place = self.place(token)?;
        let idle = self.idle.lock().unwrap().pop();
        let mut helper = match idle {
            Some(h) => h,
            None => Helper::start((self.start)().map_err(unstarted)?, token)?,
        };
        let done = helper.work(context, function, limits, token)?;
        let mut idle = self.idle.lock().unwrap();
        if idle.len() < KEPT {
            idle.push(helper);
        }
        done
    }

    /// Ends the helpers that wait for work.
    pub fn rest(&self) {
        self.idle.lock().unwrap().clear();
    }

    fn place(&self, token: &Token) -> Result<Place<'_>, String> {
        let mut busy = self.busy.lock().unwrap();
        while *busy >= AT_ONCE {
            if token.cancelled() {
                return Err(CANCELLED.into());
            }
            busy = self.free.wait_timeout(busy, TICK).unwrap().0;
        }
        *busy += 1;
        Ok(Place(self))
    }
}

struct Place<'a>(&'a Decompiler);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap() -= 1;
        self.0.free.notify_one();
    }
}

const CANCELLED: &str = "Cancelled.";

fn unstarted(e: io::Error) -> String {
    format!("The decompiler could not be started: {e}")
}

/// Ended when it is dropped.
struct Helper {
    child: Child,
    input: ChildStdin,
    /// What it says. A read cannot be given up, so another thread does the reading.
    heard: Receiver<Vec<u8>>,
    cage: cage::Cage,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Helper {
    fn start(mut command: Command, token: &Token) -> Result<Self, String> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        let mut child = command.spawn().map_err(unstarted)?;
        let (input, mut output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let (say, heard) = mpsc::channel();
        let read = thread::Builder::new().name("decompiler".into()).spawn(move || {
            if greeted(&mut output) && say.send(vec![]).is_ok() {
                while let Ok(message) = receive(&mut output) {
                    if say.send(message).is_err() {
                        break;
                    }
                }
            }
        });
        // It waits for its first order, so nothing has happened outside of the cage yet.
        let cage = cage::Cage::around(&child);
        let mut helper = Helper { child, input, heard, cage: cage.map_err(unstarted)? };
        read.map_err(unstarted)?;
        // A busy machine, or an antivirus that wants to look at the program first, takes its time.
        helper.hear(Instant::now() + Duration::from_secs(30), token).map(|_| helper).map_err(|e| match e {
            Lost::Cancelled => CANCELLED.into(),
            _ => "The decompiler did not start.".into(),
        })
    }

    /// An error out here means that the helper is of no more use.
    fn work(&mut self, context: &dyn Context, function: u64, limits: &Limits, token: &Token) -> Result<Result<Pseudo, String>, String> {
        self.cage.limit(limits.memory);
        let until = Instant::now() + limits.time;
        let done = self.talk(context, function, limits, until, token);
        done.map_err(|lost| match lost {
            Lost::Cancelled => CANCELLED.into(),
            Lost::Late => format!("The function takes the decompiler longer than {} seconds.", limits.time.as_secs_f32()),
            Lost::Ended if self.cage.full(limits.memory) => format!("The function takes the decompiler more than {} MB of memory.", limits.memory >> 20),
            Lost::Ended => match self.child.wait().ok().and_then(|s| s.code()).unwrap_or_default() as u32 {
                0xC000_00FD => "The function is nested too deeply for the decompiler.".into(),
                code => format!("The decompiler ended in the middle of its work ({code:X})."),
            },
        })
    }

    fn talk(&mut self, context: &dyn Context, function: u64, limits: &Limits, until: Instant, token: &Token) -> Result<Result<Pseudo, String>, Lost> {
        let order = Order { layout: context.layout(), function, instructions: limits.instructions, columns: limits.columns.clamp(20, 1000), boxes: limits.boxes };
        tell(&mut self.input, &order)?;
        loop {
            let message = self.hear(until, token)?;
            match serde_json::from_slice(&message).map_err(|_| Lost::Ended)? {
                Say::Bytes(va, len) => {
                    let mut bytes = vec![0; (len as usize).min(1 << 20)];
                    let n = context.bytes(va, &mut bytes);
                    send(&mut self.input, &bytes[..n])?;
                }
                Say::Things(at) => tell(&mut self.input, &at.iter().map(|&va| context.thing(va)).collect::<Vec<_>>())?,
                Say::Called(va) => tell(&mut self.input, &context.called(va))?,
                Say::Shape(name) => tell(&mut self.input, &context.shape(&name))?,
                Say::Frame(va) => tell(&mut self.input, &context.frame(va))?,
                Say::Lead(of, at, any) => tell(&mut self.input, &context.lead(&of, at, any))?,
                Say::Done(done) => return Ok(*done),
            }
        }
    }

    fn hear(&mut self, until: Instant, token: &Token) -> Result<Vec<u8>, Lost> {
        loop {
            match self.heard.recv_timeout(TICK) {
                Ok(message) => return Ok(message),
                Err(RecvTimeoutError::Disconnected) => return Err(Lost::Ended),
                Err(RecvTimeoutError::Timeout) if token.cancelled() => return Err(Lost::Cancelled),
                Err(RecvTimeoutError::Timeout) if Instant::now() > until => return Err(Lost::Late),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

enum Lost {
    Cancelled,
    Late,
    Ended,
}

impl From<io::Error> for Lost {
    fn from(_: io::Error) -> Self {
        Lost::Ended
    }
}

/// Whether the greeting comes, no matter what a test program prints before.
fn greeted(output: &mut dyn Read) -> bool {
    let mut seen = vec![];
    let mut byte = [0];
    while seen.len() < 1000 && output.read_exact(&mut byte).is_ok() {
        seen.push(byte[0]);
        if seen.ends_with(HELLO.as_bytes()) {
            return true;
        }
    }
    false
}

/// Holds a helper to so much memory and one process, and ends it when hexed ends, however that does.
#[cfg(windows)]
mod cage {
    use std::{io, os::windows::io::*, process::Child};
    use windows_sys::Win32::System::JobObjects::*;

    pub struct Cage(OwnedHandle);

    impl Cage {
        pub fn around(child: &Child) -> io::Result<Self> {
            // SAFETY: plain calls. The handle is checked and owned from then on.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let cage = Cage(OwnedHandle::from_raw_handle(job));
                cage.limit(1 << 30);
                match AssignProcessToJobObject(job, child.as_raw_handle()) {
                    0 => Err(io::Error::last_os_error()),
                    _ => Ok(cage),
                }
            }
        }

        pub fn limit(&self, memory: usize) {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION { ProcessMemoryLimit: memory, ..Default::default() };
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
            // SAFETY: the structure belongs to the class asked for, and its size is given.
            unsafe { SetInformationJobObject(self.0.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32) };
        }

        /// Whether it ran into the limit, and not into something else. It ends where it asks for
        /// more than there is, which may be a lot at once.
        pub fn full(&self, memory: usize) -> bool {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            // SAFETY: as above.
            let ok = unsafe { QueryInformationJobObject(self.0.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw mut limits).cast(), size_of_val(&limits) as u32, std::ptr::null_mut()) };
            ok != 0 && limits.PeakProcessMemoryUsed > memory / 2
        }
    }
}

#[cfg(not(windows))]
mod cage {
    pub struct Cage;

    impl Cage {
        pub fn around(_: &std::process::Child) -> std::io::Result<Self> {
            Ok(Cage)
        }
        pub fn limit(&self, _: usize) {}
        pub fn full(&self, _: usize) -> bool {
            false
        }
    }
}
