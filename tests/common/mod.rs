//! The small programs that tests debug, built from `fixtures/` when first needed, and a session
//! that waits for them.
#![allow(dead_code)]
use hexed::dbg::{Breakpoint, Command as Do, FirstStop, Launch, Place, Reason, Session, Status, View, journal::Journal};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};

pub const LIMIT: Duration = Duration::from_secs(40);

/// One build of the fixture, with the offsets of what it exports.
pub struct Fixture {
    pub path: PathBuf,
    pub name: String,
    pub exports: HashMap<String, u64>,
}

impl Fixture {
    pub fn at(&self, name: &str) -> Place {
        self.plus(name, 0)
    }
    pub fn plus(&self, name: &str, by: u64) -> Place {
        Place::Module(self.name.clone(), self.exports[name] + by)
    }
}

pub fn exports(path: &Path) -> HashMap<String, u64> {
    let bytes = std::fs::read(path).unwrap();
    let pe = goblin::pe::PE::parse(&bytes).unwrap();
    pe.exports.iter().filter_map(|e| Some((e.name?.trim_start_matches('_').split('@').next()?.to_string(), e.rva as u64))).collect()
}

/// Hold this while a compiler runs. All of them share one server for debug information, and fail with
/// C1041 when tests start several at once.
pub fn turn() -> std::fs::File {
    let f = std::fs::File::create(std::env::temp_dir().join("hexed-test-compiler.lock")).unwrap();
    f.lock().unwrap();
    f
}

/// Move what was built to where others look for it, unless they were faster. The compiler's server may
/// hold on to the files a little longer.
pub fn into_place(work: &Path, dir: &Path) {
    let start = Instant::now();
    while !dir.exists() && std::fs::rename(work, dir).is_err() {
        assert!(start.elapsed() < LIMIT, "cannot move {}", work.display());
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(work);
}

/// The program `fixtures/<what>.cpp` for x64 or x86. `None` without a compiler for it. Others than
/// `debuggee` want a `LazyLock` in the test file that uses them.
pub fn build(what: &str, bits: u32) -> Option<Fixture> {
    let target = if bits == 64 { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" };
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(what).with_extension("cpp");
    let hash = crc32fast::hash(&std::fs::read(&source).unwrap());
    // Unit tests are not told the place.
    let temporary = option_env!("CARGO_TARGET_TMPDIR").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/target/tmp"));
    let dir = Path::new(temporary).join(format!("{what}-{hash:08x}-{bits}"));
    let path = dir.join(format!("{what}{bits}.exe"));
    let turn = (!path.exists()).then(turn);
    // Somebody may have built it before it was our turn.
    if !path.exists() {
        let Some(mut cl) = cc::windows_registry::find(target, "cl.exe") else {
            eprintln!("cannot build {what}: no cl.exe for {target}");
            return None;
        };
        // Built elsewhere and moved into place, so that a half-written program is never run.
        let work = dir.with_extension(std::process::id().to_string());
        std::fs::create_dir_all(&work).unwrap();
        cl.current_dir(&work).args(["/nologo", "/O2", "/Ob1", "/Oy", "/GS-", "/EHsc", "/MT", "/std:c++17", "/Zi"]).arg(&source);
        cl.arg(format!("/Fe:{what}{bits}.exe")).args(["/link", "/SUBSYSTEM:WINDOWS", "/ENTRY:mainCRTStartup", "/INCREMENTAL:NO", "/OPT:NOICF"]);
        let out = cl.output().unwrap_or_else(|e| panic!("cl.exe for {what}: {e}, in {}", work.display()));
        if !out.status.success() {
            eprintln!("cannot build {what} for {bits} bits: {}", String::from_utf8_lossy(&out.stdout));
            return None;
        }
        into_place(&work, &dir);
    }
    drop(turn);
    Some(Fixture { name: format!("{what}{bits}.exe"), exports: exports(&path), path })
}

pub static WIDE: LazyLock<Fixture> = LazyLock::new(|| build("debuggee", 64).expect("the x64 compiler"));
pub static NARROW: LazyLock<Option<Fixture>> = LazyLock::new(|| {
    let f = build("debuggee", 32);
    if f.is_none() {
        eprintln!("NOT TESTED: 32-bit programs, because there is no x86 compiler");
    }
    f
});

/// Run a check on both kinds of program.
pub fn both(check: impl Fn(&Fixture)) {
    check(&WIDE);
    if let Some(f) = &*NARROW {
        check(f);
    }
}

/// A child that does not outlive its test.
pub struct Guard(pub Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Start the fixture without a debugger and wait until it says that it is ready.
pub fn undebugged(f: &Fixture, argument: &str) -> Guard {
    let g = Guard(Command::new(&f.path).arg(argument).spawn().unwrap());
    use windows_sys::Win32::System::Threading::{OpenEventW, PROCESS_SYNCHRONIZE};
    let name: Vec<u16> = format!("Local\\hexed-ready-{}\0", g.0.id()).encode_utf16().collect();
    let start = Instant::now();
    loop {
        // An event is waited for with the same right as a process.
        let h = unsafe { OpenEventW(PROCESS_SYNCHRONIZE, 0, name.as_ptr()) };
        if !h.is_null() {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(h) };
            return g;
        }
        assert!(start.elapsed() < LIMIT, "the program never got ready");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A session that knows how to wait, and fails instead of hanging.
pub struct Run {
    pub session: Session,
    signal: Arc<(Mutex<u64>, Condvar)>,
    said: Mutex<Journal>,
}

pub fn launch(f: &Fixture, arguments: &str) -> Launch {
    Launch { program: f.path.clone(), arguments: arguments.into(), first_stop: FirstStop::Never, windowless: true, ..Default::default() }
}

pub fn waker() -> (Arc<(Mutex<u64>, Condvar)>, impl Fn() + Send + Sync + 'static) {
    let signal = Arc::new((Mutex::new(0), Condvar::new()));
    let theirs = signal.clone();
    (signal, move || {
        // A test that fails while it waits must not take the debug loop down with it.
        *theirs.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        theirs.1.notify_all();
    })
}

impl Run {
    pub fn start(what: Launch, points: Vec<Breakpoint>) -> Self {
        let (signal, wake) = waker();
        Self { session: Session::launch(what, points, wake), signal, said: Mutex::default() }
    }
    pub fn attach(pid: u32, points: Vec<Breakpoint>) -> Self {
        let (signal, wake) = waker();
        Self { session: Session::attach(pid, points, wake), signal, said: Mutex::default() }
    }
    pub fn new(f: &Fixture, arguments: &str, points: Vec<Breakpoint>) -> Self {
        Self::start(launch(f, arguments), points)
    }

    #[track_caller]
    pub fn until(&self, what: &str, done: impl Fn(&View) -> bool) -> Arc<View> {
        let start = Instant::now();
        let mut count = self.signal.0.lock().unwrap();
        loop {
            let v = self.session.view();
            if done(&v) {
                return v;
            }
            // Only wake calls may be needed to see a change.
            let before = *count;
            while *count == before {
                let left = LIMIT.saturating_sub(start.elapsed());
                assert!(!left.is_zero(), "never happened: {what}\nstatus {:?}, stop {}\n{:#?}\n{:#?}", v.status, v.stop, v.breakpoints, self.log());
                count = self.signal.1.wait_timeout(count, left).unwrap().0;
            }
        }
    }

    /// The next time it stands still or is over.
    #[track_caller]
    pub fn next(&self, c: Do) -> Arc<View> {
        let stop = self.session.view().stop;
        self.session.send(c);
        self.until("the next stop", |v| v.stop > stop || !v.alive())
    }
    #[track_caller]
    pub fn first(&self) -> Arc<View> {
        self.until("the first stop", |v| v.stop > 0 || !v.alive())
    }
    #[track_caller]
    pub fn end(&self) -> u32 {
        match self.until("the end", |v| !v.alive()).status {
            Status::Exited(code) => code,
            ref s => panic!("{s:?}"),
        }
    }
    #[track_caller]
    pub fn finish(&self) -> u32 {
        self.session.send(Do::Continue);
        self.end()
    }
    /// Send, and wait until the view shows it.
    #[track_caller]
    pub fn set(&self, c: Do) -> Arc<View> {
        let before = self.session.view().revision;
        self.session.send(c);
        self.until("a new view", |v| v.revision > before)
    }
    /// Until the program has set a variable, which nothing tells us.
    pub fn wait_for_flag(&self, f: &Fixture, name: &str) {
        let at = address(&self.until("the program is loaded", |v| !v.modules.is_empty()), &f.at(name));
        let start = Instant::now();
        while self.read::<1>(at) == [0] {
            assert!(start.elapsed() < LIMIT, "{name} was never set");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// Everything told so far.
    pub fn journal(&self) -> MutexGuard<'_, Journal> {
        let mut j = self.said.lock().unwrap();
        j.push(&self.session.take());
        j
    }
    /// The same as the lines of the log.
    pub fn log(&self) -> Vec<String> {
        let j = self.journal();
        j.rows().map(|e| j.line(e)).collect()
    }
    pub fn read<const N: usize>(&self, va: u64) -> [u8; N] {
        let mut b = [0; N];
        assert_eq!(self.session.memory().read(va, &mut b), N, "reading {va:X}");
        b
    }
}

pub fn hit(v: &View) -> Option<u32> {
    if let Status::Stopped(Reason::Breakpoint(id)) = v.status { Some(id) } else { None }
}

pub fn address(v: &View, p: &Place) -> u64 {
    v.address(p).expect("module is loaded")
}

pub fn open(pid: u32) -> std::os::windows::io::OwnedHandle {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        assert!(!h.is_null());
        std::os::windows::io::OwnedHandle::from_raw_handle(h)
    }
}

/// Wait for a program to end; end it if it hangs.
pub fn exit_code(h: std::os::windows::io::OwnedHandle) -> u32 {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Threading::*;
    let mut code = 0;
    unsafe {
        if WaitForSingleObject(h.as_raw_handle(), LIMIT.as_millis() as u32) != 0 {
            TerminateProcess(h.as_raw_handle(), 99);
            panic!("the program is stuck");
        }
        GetExitCodeProcess(h.as_raw_handle(), &mut code);
    }
    code
}
