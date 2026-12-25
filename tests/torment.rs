//! Programs are tormented at random and must not notice. For changes to how the engine runs, steps and
//! lets go: `CHECK_SECONDS=60 cargo test --test torment -- --ignored`, several at once.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::{
    core::ask::Ask,
    dbg::{Breakpoint, Command as Do, Launch, Learn, Place, Reason, RecordAsk, Status, Then, Trigger, View, What, recording},
};
use std::{collections::BTreeMap, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::{CloseHandle, HANDLE, STILL_ACTIVE}, System::{Diagnostics::{Debug::*, ToolHelp::*}, Memory::*, Threading::*}};

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

struct Peer(HANDLE);
impl Peer {
    fn new(pid: u32) -> Self {
        let h = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION | PROCESS_SYNCHRONIZE, 0, pid) };
        assert!(!h.is_null());
        Self(h)
    }
    fn read(&self, at: u64, out: &mut [u8]) -> bool {
        unsafe { ReadProcessMemory(self.0, at as _, out.as_mut_ptr() as _, out.len(), std::ptr::null_mut()) != 0 }
    }
    fn write(&self, at: u64, b: &[u8]) {
        assert!(unsafe { WriteProcessMemory(self.0, at as _, b.as_ptr() as _, b.len(), std::ptr::null_mut()) } != 0);
    }
    /// All code in images, with its protection.
    fn code(&self) -> BTreeMap<u64, (u32, Vec<u8>)> {
        let (mut at, mut all) = (0u64, BTreeMap::new());
        loop {
            let mut m = MEMORY_BASIC_INFORMATION::default();
            if unsafe { VirtualQueryEx(self.0, at as _, &mut m, size_of_val(&m)) } == 0 {
                return all;
            }
            let start = m.BaseAddress as u64;
            if m.State == MEM_COMMIT && m.Type == MEM_IMAGE && m.Protect & 0xF0 != 0 {
                let mut b = vec![0; m.RegionSize];
                if self.read(start, &mut b) {
                    all.insert(start, (m.Protect, b));
                }
            }
            at = start + m.RegionSize as u64;
        }
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Where the threads of a program are, and how often each is suspended.
fn threads_of(pid: u32) -> String {
    #[repr(align(16))]
    struct Aligned(CONTEXT);
    let mut out = String::new();
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        let mut e = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut more = Thread32First(list, &mut e);
        while more != 0 {
            if e.th32OwnerProcessID == pid {
                let h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT, 0, e.th32ThreadID);
                let mut c = Aligned(CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..Default::default() });
                let count = SuspendThread(h);
                GetThreadContext(h, &mut c.0);
                ResumeThread(h);
                CloseHandle(h);
                out += &format!("thread {} suspended {} at {:X} sp {:X} flags {:X} dr7 {:X}\n", e.th32ThreadID, count as i32, c.0.Rip, c.0.Rsp, c.0.EFlags, c.0.Dr7);
            }
            more = Thread32Next(list, &mut e);
        }
        CloseHandle(list);
    }
    out
}

fn seconds() -> Duration {
    Duration::from_secs(std::env::var("CHECK_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(15))
}
fn seed() -> u64 {
    std::env::var("CHECK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1
}

fn points(f: &Fixture, rng: &mut Rng) -> Vec<Breakpoint> {
    let never = |b: Breakpoint| Breakpoint { condition: "hits == 0".into(), ..b };
    let hw = |b: Breakpoint| Breakpoint { trigger: Trigger::ExecuteHardware, ..b };
    let all = [
        never(Breakpoint::at(f.at("storm"))),
        never(hw(Breakpoint::at(f.at("quiet_storm")))),
        never(Breakpoint::at(Place::Export("version.dll".into(), "GetFileVersionInfoSizeW".into()))),
        never(Breakpoint::at(f.at("bad_read"))),
        never(Breakpoint::at(Place::Export("ntdll.dll".into(), "NtSetEvent".into()))),
        never(Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(f.at("beats")) }),
        Breakpoint::at(f.at("sequence")),
        never(hw(Breakpoint::at(f.plus("sequence", 9)))),
        Breakpoint::at(f.at("handled_fault")),
        never(Breakpoint::at(f.plus("sequence", 0x11))),
        log(f.at("storm"), ""),
        log(f.at("chain_a"), "{hits} {ecx}"),
        Breakpoint { condition: "hits > 0".into(), ..log(f.plus("sequence", 4), "") },
        Breakpoint { trigger: Trigger::Write(4), ..log(f.at("beats"), "") },
        Breakpoint { trigger: Trigger::Load, filter: "version".into(), ..log(Place::Anywhere, "{said}") },
        Breakpoint { trigger: Trigger::Throw(0), then: Then::Pass, ..Breakpoint::at(Place::Anywhere) },
        Breakpoint { trigger: Trigger::Throw(0xC000_0005), then: Then::Log, ..Breakpoint::at(Place::Anywhere) },
        never(touch(f.plus("paged", 0x40), true, 0x40)),
        never(touch(f.at("paged"), false, 0x1000)),
        Breakpoint { condition: "hits < 3".into(), ..touch(f.plus("paged", 0x100), true, 4) },
        Breakpoint { then: Then::Log, ..touch(f.plus("paged", 0x200), rng.below(2) == 0, 16) },
    ];
    let hardware = std::env::var("CHECK_HW").as_deref() != Ok("0");
    all.into_iter().filter(|b| rng.below(2) == 0 && (hardware || b.trigger == Trigger::Execute)).collect()
}

fn log(place: Place, text: &str) -> Breakpoint {
    Breakpoint { then: Then::Log, log: text.into(), ..Breakpoint::at(place) }
}

fn touch(place: Place, write: bool, len: u32) -> Breakpoint {
    Breakpoint { trigger: Trigger::Touch { write, len }, ..Breakpoint::at(place) }
}

/// Something that takes many steps or changes how pages are protected.
fn long(v: &View, rng: &mut Rng) -> Do {
    let bits = if v.registers.iter().any(|r| r.name == "rax") { 64 } else { 32 };
    let own = if rng.below(4) == 0 { vec![] } else { recording::own(&v.modules) };
    match rng.below(6) {
        0 | 1 => Do::RunToNew,
        2 => Do::RunUntil(Ask::parse(["1 == 2", "eax == 5", "zf == 1"][rng.below(3) as usize], bits).unwrap()),
        _ => Do::Record(RecordAsk { steps: 1 + rng.below(3000) as u32, bytes: 1 << 20, millis: 300, own }),
    }
}

/// Marks at every function and at parts of one, and calls to tell about, or an end to all of it.
fn learn(f: &Fixture, rng: &mut Rng) -> Do {
    let some = |rng: &mut Rng| f.exports.keys().filter(|_| rng.below(3) > 0).map(|n| f.at(n)).collect();
    let calls = ["storm", "quiet_storm", "sequence", "counted", "chain_a"].iter().filter(|_| rng.below(3) == 0).filter(|n| f.exports.contains_key(**n)).map(|n| f.at(n)).collect();
    let blocks = vec![(f.at("sequence"), vec![2, 4, 9, 0x11])];
    let version = Place::Export("version.dll".into(), "GetFileVersionInfoSizeW".into());
    let starts: Vec<Place> = some(rng);
    Do::Learn(Learn { on: rng.below(5) > 0, round: rng.below(4) as u32, starts: starts.into_iter().chain([version]).collect(), blocks, calls })
}

/// The view once everything that was asked for is done and the program stands still, or `None`.
fn at_rest(r: &Run) -> Option<std::sync::Arc<View>> {
    // Only a program that stands still has an answer to this.
    let answers = || r.journal().rows().filter(|e| matches!(&e.what, What::Remark(t) if t.contains("register nonsense"))).count();
    let before = answers();
    r.session.send(Do::SetRegister("nonsense".into(), 0));
    let start = Instant::now();
    while answers() == before {
        if start.elapsed() > Duration::from_millis(60) {
            return None;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    Some(r.session.view()).filter(|v| v.stopped())
}

/// Send the thread another way and back, which it must not notice.
fn there_and_back(r: &Run, rng: &mut Rng, history: &mut Vec<String>) {
    let Some(v) = at_rest(r).filter(|v| matches!(v.status, Status::Stopped(Reason::Breakpoint(_) | Reason::Step | Reason::Pause))) else { return };
    let Some(ip) = v.ip() else { return };
    // Whether it is counted there is settled by where it stood before.
    if v.breakpoints.iter().any(|b| b.address == Some(ip)) {
        return;
    }
    let away = [Do::FlipBranch, Do::Skip { value: None, pops: Some(0) }, Do::GoOn(ip)][rng.below(3) as usize].clone();
    history.push(format!("{:?} {away:?} and back to {ip:X}", v.status));
    r.session.send(away);
    r.session.send(Do::GoOn(ip));
}

/// Go back in what was just recorded, as far as nobody else can have seen what happened since.
fn back(r: &Run, rng: &mut Rng, history: &mut Vec<String>) {
    let Some(v) = at_rest(r) else { return };
    let Some(made) = r.session.recording().filter(|m| m.stop() == v.stop && m.thread() == v.thread) else { return };
    let mut to = made.len();
    let harmless = |n: usize| {
        let near = |at: u64| at.abs_diff(made.registers(n)[4]) < 0x8000;
        // What was counted there was counted once.
        made.writes(n..n + 1).iter().all(|w| near(w.at)) && !v.breakpoints.iter().any(|b| b.address == Some(made.ip(n)))
    };
    let most = rng.below(60) as usize;
    while to > 0 && made.len() - to < most && harmless(to - 1) && made.goes_back(to - 1, true).is_ok() {
        to -= 1;
    }
    if to < made.len() && !v.breakpoints.iter().any(|b| b.address.is_some() && b.address == v.ip()) {
        history.push(format!("{:?} back from {:X?} to {:X} by {}", v.status, v.ip(), made.ip(to), made.len() - to));
        r.session.send(made.rewind(to, true));
    }
}

/// Whatever is done to it and whenever it is let go: the program is as before and lives on.
fn torment(f: &Fixture, rng: &mut Rng) -> (Duration, u64) {
    let mut child = undebugged(f, "restless");
    let peer = Peer::new(child.0.id());
    let before = peer.code();
    let start = points(f, rng);
    let mut history = vec![format!("begins with {start:?}")];
    let r = Run::attach(child.0.id(), start);
    let v = r.first();
    let [beats, go_on, total, mishaps] = ["beats", "go_on", "total", "mishaps"].map(|n| address(&v, &f.at(n)));
    let ops = rng.below(60);
    for _ in 0..ops {
        let v = r.session.view();
        let ids: Vec<u32> = v.breakpoints.iter().map(|b| b.id).collect();
        let some = |rng: &mut Rng, ids: &[u32]| (!ids.is_empty()).then(|| ids[rng.below(ids.len() as u64) as usize]);
        let c = match rng.below(25) {
            0..=2 => Do::Continue,
            3 => Do::Pause,
            4 => Do::StepInto,
            5 => Do::StepOver,
            6 => Do::StepOut,
            7 | 8 => points(f, rng).pop().map_or(Do::Pause, Do::AddBreakpoint),
            9 | 10 => some(rng, &ids).map_or(Do::Continue, Do::RemoveBreakpoint),
            11 => some(rng, &ids).map_or(Do::Continue, |id| {
                let mut b = v.breakpoints.iter().find(|b| b.id == id).unwrap().spec.clone();
                b.enabled = !b.enabled;
                Do::ChangeBreakpoint(id, b)
            }),
            12 => some(rng, &v.threads.iter().map(|t| t.id).collect::<Vec<_>>()).map_or(Do::Continue, Do::SelectThread),
            13 => Do::RunTo(address(&v, &f.at("storm"))),
            14 | 15 => learn(f, rng),
            16 | 17 => some(rng, &v.threads.iter().map(|t| t.id).collect::<Vec<_>>()).map_or(Do::Continue, |id| Do::Hold(id, rng.below(2) == 0)),
            18 if rng.below(2) == 0 => {
                there_and_back(&r, rng, &mut history);
                Do::Continue
            }
            18 => Do::RunOut,
            19..=21 => long(&v, rng),
            22 | 23 => {
                back(&r, rng, &mut history);
                Do::Continue
            }
            _ => Do::AddBreakpoint(Breakpoint { condition: "hits == 0".into(), ..Breakpoint::at(Place::Path(format!("{:X}", address(&v, &f.at("chain_a"))))) }),
        };
        history.push(format!("{:?} {c:?}", v.status));
        r.session.send(c);
        match rng.below(4) {
            0 => {}
            1 => std::thread::sleep(Duration::from_millis(rng.below(6))),
            _ => std::thread::yield_now(),
        }
    }
    let stops = r.session.view().stop;
    let start = Instant::now();
    let bad = |r: &Run| { let mut b = [0; 4]; r.session.memory().read(mishaps, &mut b); u32::from_le_bytes(b) };
    history.push(format!("mishaps before {:X}, {:?}", bad(&r), r.session.view().status));
    if rng.below(2) == 0 {
        history.push("detached".into());
        r.session.send(Do::Detach);
        r.until("detached", |v| !v.alive());
    }
    drop(r);
    let took = start.elapsed();
    history.push(format!("let go in {took:?}"));
    let pid = child.0.id();
    let tell = || format!("{} {pid}\n{}", f.name, history.join("\n"));
    let after = peer.code();
    for (at, (protect, bytes)) in &before {
        // One library comes and goes.
        if let Some((p, b)) = after.get(at) && b.len() == bytes.len() {
            assert_eq!(p, protect, "{at:X} {}", tell());
            let bad: Vec<_> = b.iter().zip(bytes).enumerate().filter(|(_, (a, b))| a != b).take(8).map(|(i, (a, b))| format!("{:X}: {b:02X} is {a:02X}", at + i as u64)).collect();
            assert!(bad.is_empty(), "{bad:?} {}", tell());
        }
    }
    let read = |at| {
        let mut b = [0; 4];
        if !peer.read(at, &mut b) {
            let mut code = 0;
            unsafe { GetExitCodeProcess(peer.0, &mut code) };
            panic!("it has died: {code:X} {}", tell());
        }
        u32::from_le_bytes(b)
    };
    if let Ok(Some(s)) = child.0.try_wait() {
        panic!("it has died: {s:X?} {}", tell());
    }
    let (a, b) = (read(beats), read(total));
    let start = Instant::now();
    while read(beats) < a + 50 || read(total) == b {
        assert!(start.elapsed() < Duration::from_secs(20) && child.0.try_wait().unwrap().is_none(), "it does not go on {}\n{}", threads_of(pid), tell());
        std::thread::sleep(Duration::from_millis(1));
    }
    peer.write(go_on, &[1]);
    let bad = read(mishaps);
    let start = Instant::now();
    let code = loop {
        if let Some(s) = child.0.try_wait().unwrap() {
            break s.code();
        }
        assert!(start.elapsed() < Duration::from_secs(20), "it does not end {}\n{}", threads_of(pid), tell());
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(code, Some(1), "mishaps {bad:X} {}", tell());
    (took, stops)
}

#[test]
#[ignore = "random and long: run it after changes to the engine"]
fn everything_at_once() {
    let mut rng = Rng(seed());
    let start = Instant::now();
    let (mut n, mut slowest, mut stops) = (0, Duration::ZERO, 0);
    while start.elapsed() < seconds() {
        for f in [Some(&*WIDE), NARROW.as_ref()].into_iter().flatten() {
            let (took, s) = torment(f, &mut rng);
            slowest = slowest.max(took);
            stops += s;
            n += 1;
        }
    }
    println!("CHECK {n} programs, {stops} stops, let go within {slowest:?}");
}

/// Programs that end by themselves, whatever is asked of them until then. Every hit is counted once.
#[test]
#[ignore = "random and long: run it after changes to the engine"]
fn short_lives() {
    let mut rng = Rng(seed() ^ 0x1234_5678);
    let rng = &mut rng;
    let begin = Instant::now();
    let (mut n, mut stops) = (0, 0);
    while begin.elapsed() < seconds() {
        for f in [Some(&*WIDE), NARROW.as_ref()].into_iter().flatten() {
            for (what, code, place, expected) in [("threads", 1, "storm", 2400), ("threads", 1, "quiet_storm", 2400), ("births", 77, "write_watched", 60), ("reload", 5, "marker", 0), ("many", 3, "counted", 3000), ("steps", 5, "sequence", 1), ("end_thread", 8, "marker", 1)] {
                if std::env::var("CHECK_WHAT").is_ok_and(|w| !w.split(',').any(|w| w == what)) {
                    continue;
                }
                let hardware = std::env::var("CHECK_HW").as_deref() != Ok("0") && rng.below(2) == 0;
                let first = Breakpoint { condition: "hits == 0".into(), trigger: if hardware { Trigger::ExecuteHardware } else { Trigger::Execute }, ..Breakpoint::at(f.at(place)) };
                let hide = rng.below(2) == 0;
                let r = Run::start(Launch { hide, ..launch(f, what) }, vec![first, Breakpoint::at(Place::Export("version.dll".into(), "GetFileVersionInfoSizeW".into()))]);
                let mut history = vec![format!("hide {hide}")];
                let mut peer = None;
                let mut ops = rng.below(80);
                // Thousands of stops take their time on a crowded computer. Stuck is what no longer moves.
                let (mut moved, mut seen) = (Instant::now(), (0, 0));
                loop {
                    let v = r.session.view();
                    if !v.alive() {
                        break;
                    }
                    if peer.is_none() && !v.modules.is_empty() {
                        peer = Some(Peer::new(v.pid));
                    }
                    let now = (v.stop, v.breakpoints.iter().map(|b| b.hits).sum::<u64>());
                    if now != seen {
                        (moved, seen) = (Instant::now(), now);
                    }
                    let tell = || format!("{} {what} hardware {hardware}\n{}\n{:#?}", f.name, history.join("\n"), v.breakpoints);
                    assert!(moved.elapsed() < Duration::from_secs(40), "stuck {:?} {:?} {}\n{:#?}", v.status, v.threads, tell(), r.log().iter().rev().take(30).collect::<Vec<_>>());
                    // Nor does any of them make code.
                    if let Status::Stopped(Reason::Exception { .. } | Reason::Trap | Reason::NewCode) = &v.status {
                        panic!("{:?} {}", v.status, tell());
                    }
                    if ops == 0 {
                        for t in v.threads.iter().filter(|t| t.held) {
                            r.session.send(Do::Hold(t.id, false));
                        }
                        if v.stopped() {
                            r.session.send(Do::Continue);
                        }
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    ops -= 1;
                    // Not every step of the rest, and seldom every stop.
                    if ops == 0 {
                        r.session.send(Do::Pause);
                        let all = v.breakpoints.iter().map(|b| b.id).filter(|i| *i > 1 && rng.below(4) > 0);
                        all.for_each(|id| r.session.send(Do::RemoveBreakpoint(id)));
                        if rng.below(8) == 0 {
                            history.push("detached".into());
                            r.session.send(Do::Detach);
                            break;
                        }
                        continue;
                    }
                    let others: Vec<u32> = v.breakpoints.iter().map(|b| b.id).filter(|i| *i > 1).collect();
                    let c = match rng.below(25) {
                        0..=3 => Do::Continue,
                        4 => Do::Pause,
                        5 | 6 => Do::StepInto,
                        7 | 8 => Do::StepOver,
                        9 => Do::StepOut,
                        10 | 11 if !v.modules.is_empty() => Do::AddBreakpoint(Breakpoint { once: rng.below(2) == 0, ..Breakpoint::at(f.at(["storm", "quiet_storm", "counted", "marker", "write_watched"][rng.below(5) as usize])) }),
                        12 if !others.is_empty() => Do::RemoveBreakpoint(others[rng.below(others.len() as u64) as usize]),
                        13 if !v.threads.is_empty() => Do::SelectThread(v.threads[rng.below(v.threads.len() as u64) as usize].id),
                        14 | 15 => learn(f, rng),
                        16 | 17 if !v.threads.is_empty() => Do::Hold(v.threads[rng.below(v.threads.len() as u64) as usize].id, rng.below(3) > 0),
                        18 if !v.modules.is_empty() => Do::AddBreakpoint(log(f.at(["storm", "counted", "write_watched"][rng.below(3) as usize]), ["", "{hits}"][rng.below(2) as usize])),
                        19 if rng.below(3) == 0 => {
                            there_and_back(&r, rng, &mut history);
                            Do::Continue
                        }
                        20 | 21 if !v.modules.is_empty() => long(&v, rng),
                        22 => {
                            back(&r, rng, &mut history);
                            Do::Continue
                        }
                        23 if !v.modules.is_empty() => Do::AddBreakpoint(Breakpoint { condition: "hits == 0".into(), ..touch(f.at("watched"), rng.below(2) == 0, 4) }),
                        _ => Do::Continue,
                    };
                    history.push(format!("{:?} {c:?}", v.status));
                    r.session.send(c);
                    if rng.below(3) == 0 {
                        std::thread::sleep(Duration::from_millis(rng.below(4)));
                    }
                }
                if history.last().is_some_and(|h| h == "detached") {
                    r.until("detached", |v| !v.alive());
                    if let Some(p) = &peer {
                        let start = Instant::now();
                        let mut now = STILL_ACTIVE as u32;
                        while now == STILL_ACTIVE as u32 {
                            assert!(start.elapsed() < Duration::from_secs(20), "it does not end {} {what}\n{}", f.name, history.join("\n"));
                            std::thread::sleep(Duration::from_millis(1));
                            unsafe { GetExitCodeProcess(p.0, &mut now) };
                        }
                        assert_eq!(now, code, "{:X} {} {what} hardware {hardware}\n{}", now, f.name, history.join("\n"));
                        n += 1;
                    }
                    continue;
                }
                let v = r.session.view();
                assert_eq!(v.status, Status::Exited(code), "{} {what}\n{}\n{:#?}", f.name, history.join("\n"), r.log());
                assert_eq!(v.breakpoints[0].hits, expected, "{} {what} hardware {hardware}\n{}\n{:#?}", f.name, history.join("\n"), v.breakpoints);
                stops += v.stop;
                n += 1;
            }
        }
    }
    println!("CHECK {n} lives, {stops} stops");
}

/// Let go before it has stopped even once, or just then.
#[test]
#[ignore = "random and long: run it after changes to the engine"]
fn let_go_at_once() {
    let mut rng = Rng(seed() ^ 0x55AA);
    let begin = Instant::now();
    let (mut n, mut slowest) = (0, Duration::ZERO);
    while begin.elapsed() < seconds() {
        for f in [Some(&*WIDE), NARROW.as_ref()].into_iter().flatten() {
            let mut child = undebugged(f, "restless");
            let peer = Peer::new(child.0.id());
            let before = peer.code();
            for _ in 0..4 {
                let r = Run::attach(child.0.id(), points(f, &mut rng));
                if rng.below(2) == 0 {
                    r.session.send(learn(f, &mut rng));
                    r.session.send(Do::Continue);
                }
                std::thread::sleep(Duration::from_micros(rng.below(40_000)));
                let start = Instant::now();
                drop(r);
                slowest = slowest.max(start.elapsed());
                n += 1;
                std::thread::sleep(Duration::from_millis(30));
                assert!(child.0.try_wait().unwrap().is_none(), "{} has died", f.name);
            }
            let after = peer.code();
            for (at, (protect, bytes)) in &before {
                if let Some((p, b)) = after.get(at) && b.len() == bytes.len() {
                    assert!(p == protect && b == bytes, "{at:X} differs in {}", f.name);
                }
            }
            let r = Run::attach(child.0.id(), vec![]);
            let v = r.first();
            r.session.send(Do::Write(address(&v, &f.at("go_on")), vec![1]));
            let mut v = r.next(Do::Continue);
            while v.alive() {
                v = r.next(Do::ContinueWithException);
            }
            assert_eq!(v.status, Status::Exited(1), "{}", f.name);
        }
    }
    println!("CHECK let go {n} times, within {slowest:?}");
}
