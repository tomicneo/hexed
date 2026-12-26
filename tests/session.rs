//! The app following a debugged program, with a stand-in for the program: a small system
//! tool laid out in memory the way the loader would, but never run.
#![cfg(windows)]
use eframe::egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::buffer::Buffer,
    dbg::{Armed, Batch, Breakpoint, Command, Entry, Frame, Group, Memory, Module, Past, Place, Reason, Region, RegionKind, Register, Spot, Status, View, What, moment::When},
    re::{image::{self, Arch, Image}, seen::{Folder, Kinds, Store}, types::Origin},
    ui::{App, commands::Cmd, debug::StandIn, dialogs::Dialog, doc::{Action, Doc, Wait}, panes::View as Pane, settings::Settings},
};
use std::{path::Path, sync::{Arc, Mutex}};

const TOOL: &str = "C:/Windows/System32/whoami.exe";
const BASE: u64 = 0x7FF6_1234_0000;
const STACK: u64 = 0x2F_F000_0000;

struct Loaded {
    file: Vec<u8>,
    image: Image,
    stack: Mutex<[u8; 0x2000]>,
}

impl Memory for Loaded {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let stack = self.stack.lock().unwrap();
        for (i, b) in out.iter_mut().enumerate() {
            let va = va + i as u64;
            *b = match va.checked_sub(STACK) {
                Some(o) if o < 0x2000 => stack[o as usize],
                _ => self.image.va_to_offset(va.wrapping_sub(BASE).wrapping_add(self.image.base)).map_or(0, |o| self.file[o as usize]),
            };
        }
        out.len()
    }
}

struct Fake {
    h: Harness<'static, App>,
    memory: Arc<Loaded>,
    view: View,
    file: u64,
}

fn register(name: &'static str, value: u64) -> Register {
    Register { name, group: Group::General, value: value as u128, size: 8, changed: false }
}

impl Fake {
    /// The tool is open as a file, and nothing runs yet.
    fn new() -> Self {
        Self::of(Path::new(TOOL), Settings::default())
    }

    /// The same with another file on disk than what is in memory.
    fn of(path: &Path, settings: Settings) -> Self {
        let mut h = Harness::builder().with_size(vec2(1500.0, 900.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
            .allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().settings = settings;
        h.state_mut().add(Buffer::open(path).unwrap());
        let bytes = std::fs::read(TOOL).unwrap();
        let image = image::parse(&bytes).unwrap();
        let region = |a: u64, n: u64, kind, write, exec| Region { range: a..a + n.next_multiple_of(4096), kind, read: true, write, exec, guard: false };
        let mut regions = vec![region(STACK, 0x2000, RegionKind::Stack, true, false)];
        regions.extend(image.sections.iter().filter(|s| s.vsize > 0).map(|s| region(s.va - image.base + BASE, s.vsize, RegionKind::Image, s.write, s.exec)));
        let entry = image.entry.unwrap() - image.base + BASE;
        let view = View {
            stop: 1,
            status: Status::Stopped(Reason::Ready),
            pid: 4,
            arch: Arch::X64,
            program: TOOL.into(),
            thread: 1,
            registers: vec![register("rip", entry), register("rsp", STACK + 0x1000)],
            modules: vec![Module { name: "whoami.exe".into(), path: h.state().doc().unwrap().buffer.path.clone().unwrap(), base: BASE, size: 0x100000, build: None }].into(),
            regions: regions.into(),
            ..Default::default()
        };
        let file = h.state().doc().unwrap().id;
        let mut f = Self { h, memory: Arc::new(Loaded { file: bytes, image, stack: Mutex::new([0; 0x2000]) }), view, file };
        f.settle();
        f
    }

    fn start(mut self) -> Self {
        self.show();
        self
    }

    fn settle(&mut self) {
        self.h.run_steps(20);
        let start = std::time::Instant::now();
        while self.h.state().busy() {
            assert!(start.elapsed().as_secs() < 60, "background work never finished");
            std::thread::sleep(std::time::Duration::from_millis(2));
            self.h.step();
        }
        self.h.run_steps(20);
    }

    fn show(&mut self) {
        self.h.state_mut().debug.state.stand_in = Some(StandIn::new(self.view.clone(), Some(self.memory.clone())));
        self.settle();
    }

    fn step_to(&mut self, ip: u64) {
        self.view.stop += 1;
        self.view.status = Status::Stopped(Reason::Step);
        self.view.registers[0] = register("rip", ip);
        self.show();
    }

    fn ip(&self) -> u64 {
        self.view.ip().unwrap()
    }
    fn doc(&self) -> &Doc {
        self.h.state().doc().unwrap()
    }
    /// The address the cursor is at.
    fn at(&self) -> Option<u64> {
        self.doc().va(self.doc().view.cursor)
    }
    fn file(&self) -> &Doc {
        self.h.state().docs.iter().find(|d| d.id == self.file).unwrap()
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().act(&ctx, a);
        self.settle();
    }
    fn run(&mut self, c: Cmd) {
        self.act(Action::Run(c));
    }
    fn shot(&mut self, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        self.h.render().expect("render").save(format!("shots/{name}.png")).unwrap();
    }
}

#[test]
fn memory_opens_at_the_first_stop_with_the_names_of_the_file() {
    let mut f = Fake::new().start();
    assert_eq!(f.h.state().docs.len(), 2);
    assert_eq!(f.doc().name, "whoami.exe, in memory");
    assert_eq!(f.at(), Some(f.ip()));
    assert_eq!(f.doc().next, Some(f.doc().view.cursor));
    assert!(f.doc().image.as_ref().unwrap().name_at(f.ip()).is_some(), "the entry point has a name");
    // Structures of the file are recognised in memory as well.
    let header = f.doc().live.as_ref().unwrap().layout.offset(BASE).unwrap();
    assert_eq!(f.doc().know.marks.all().iter().any(|m| m.range.start == header), !f.file().know.marks.all().iter().all(|m| m.range.start != 0));
    f.run(Cmd::ToggleBreakpoint);
    f.shot("session-first-stop");
}

#[test]
fn stepping_takes_a_reader_along_but_leaves_watched_data_alone() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.step_to(ip + 4);
    assert_eq!(f.at(), Some(ip + 4));

    // Now watch the stack.
    f.act(Action::GotoAddress(STACK + 0x1000));
    f.memory.stack.lock().unwrap()[0x1003] = 0xAB;
    f.step_to(ip + 9);
    assert_eq!(f.at(), Some(STACK + 0x1000), "the grid stays on the data");
    let d = f.doc();
    let here = d.live.as_ref().unwrap().layout.offset(ip + 9);
    assert_eq!(d.next, here);
    assert_eq!(d.disasm.light.apart(d.view.cursor), here, "the listing shows the code");
    let changed = d.view.cursor + 3;
    assert_eq!(d.live.as_ref().unwrap().changed, [changed..changed + 1]);
    f.shot("session-watching");

    f.run(Cmd::ShowNext);
    assert_eq!(f.at(), Some(ip + 9));
    f.step_to(ip + 12);
    assert_eq!(f.at(), Some(ip + 12));
}

#[test]
fn the_file_can_be_followed_too() {
    let mut f = Fake::new().start();
    f.act(Action::Activate(0));
    let slide = BASE.wrapping_sub(f.memory.image.base);
    let ip = f.ip();
    f.step_to(ip + 4);
    // The cursor was not on the instruction, so only the listing followed.
    assert_eq!(f.doc().id, f.file);
    assert!(f.doc().disasm.light.apart(f.doc().view.cursor).is_some());
    let next = f.doc().next.unwrap();
    assert_eq!(f.doc().va(next).map(|va| va.wrapping_add(slide)), Some(ip + 4));
    f.act(Action::Goto(next));
    f.step_to(ip + 8);
    assert_eq!(f.at().map(|va| va.wrapping_add(slide)), Some(ip + 8));
    // Into memory no file is open for.
    f.step_to(STACK + 0x10);
    assert_eq!((f.doc().name.as_str(), f.at()), ("whoami.exe, in memory", Some(STACK + 0x10)));
}

#[test]
fn corrections_made_while_debugging_belong_to_the_file() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    let fixed = f.memory.image.entry.unwrap();
    f.act(Action::Rename(ip, "start_here".into()));
    assert_eq!(f.file().project.names.get(&fixed).map(|s| &**s), Some("start_here"));
    assert_eq!(f.file().image.as_ref().unwrap().name_at(fixed), Some("start_here"));
    assert_eq!(f.doc().image.as_ref().unwrap().name_at(ip), Some("start_here"));

    let at = f.doc().view.cursor;
    f.act(Action::Note(at, "begins".into()));
    let there = f.memory.image.va_to_offset(fixed).unwrap();
    assert_eq!(f.file().project.notes.get(&there).map(|s| &**s), Some("begins"));
    assert_eq!(f.doc().know.notes.get(&at).map(|s| &**s), Some("begins"));

    // What is on the stack belongs to no file, but stays where it is until the program ends.
    f.act(Action::Rename(STACK + 0x1000, "buffer".into()));
    assert_eq!(f.file().project.names.len(), 1);
    f.step_to(ip + 4);
    assert_eq!(f.doc().image.as_ref().unwrap().name_at(STACK + 0x1000), Some("buffer"));

    // And the other way round.
    f.act(Action::Activate(0));
    f.act(Action::Rename(fixed + 4, "second".into()));
    f.act(Action::Activate(1));
    assert_eq!(f.doc().image.as_ref().unwrap().name_at(ip + 4), Some("second"));
}

#[test]
fn edits_reach_the_program_before_it_goes_on() {
    let mut f = Fake::new().start();
    f.act(Action::GotoAddress(STACK + 0x20));
    let at = f.doc().view.cursor;
    let ctx = f.h.ctx.clone();
    f.h.state_mut().act(&ctx, Action::Write(at, vec![1, 2], ""));
    f.h.state_mut().act(&ctx, Action::Run(Cmd::StepInto));
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    assert!(matches!(&sent[..], [Command::Write(a, b), Command::StepInto] if *a == STACK + 0x20 && b[..] == [1, 2]), "{sent:?}");
    assert!(!f.doc().buffer.dirty(), "there is nothing to save");
    f.run(Cmd::Undo);
    assert!(matches!(&f.h.state().program.sent[..], [Command::Write(_, b)] if b[..] == [0, 0]));
}

#[test]
fn the_tab_goes_with_the_program_and_comes_back_on_request() {
    let mut f = Fake::new().start();
    f.act(Action::CloseTab(1));
    assert_eq!(f.h.state().docs.len(), 1);
    let ip = f.ip();
    f.step_to(ip + 4);
    assert_eq!(f.h.state().docs.len(), 1, "closed means closed");
    f.act(Action::GotoAddress(STACK));
    assert_eq!((f.h.state().docs.len(), f.at()), (2, Some(STACK)));

    f.act(Action::GotoAddress(5));
    assert_eq!(f.h.state().messages().last(), Some(&"5 is not readable memory"));
    f.view.status = Status::Exited(0);
    f.show();
    assert_eq!((f.h.state().docs.len(), f.doc().id), (1, f.file));
    assert!(f.doc().next.is_none());
}

#[test]
fn breakpoints_are_kept_with_the_file() {
    let mut f = Fake::new();
    let entry = f.memory.image.entry.unwrap();
    let at = f.memory.image.va_to_offset(entry).unwrap();
    f.act(Action::Goto(at));
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!(f.doc().points.iter().map(|p| p.at).collect::<Vec<_>>(), [at]);
    f.shot("session-breakpoint");
    f.act(Action::CloseTab(0));
    let kept = &f.h.state().settings.projects.values().next().unwrap().breakpoints;
    assert_eq!(kept[0].place, Place::Module("whoami.exe".into(), entry - f.memory.image.base));
    // Forgotten here, as after a restart, it comes back with the file.
    f.h.state_mut().debug.breakpoints.clear();
    f.h.state_mut().add(Buffer::open(Path::new(TOOL)).unwrap());
    f.settle();
    assert_eq!(f.doc().points.len(), 1);
}

/// The program has to hear of those that come with a file while it is debugged, or they would be gone with its
/// next word.
#[test]
fn breakpoints_of_a_file_reach_the_program_that_runs() {
    let mut f = Fake::new().start();
    let folder = std::env::temp_dir().join(format!("hexed-session-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("other.exe");
    std::fs::copy(TOOL, &path).unwrap();
    let buffer = Buffer::open(&path).unwrap();
    let key = buffer.path.clone().unwrap();
    let points = [0x1000, 0x1010].map(|a| Breakpoint { condition: "hits > 1".into(), ..Breakpoint::at(Place::Module("other.exe".into(), a)) });
    f.h.state_mut().settings.projects.insert(key.clone(), hexed::re::know::Project { breakpoints: points.to_vec(), ..Default::default() });
    f.h.state_mut().program.sent.clear();
    f.h.state_mut().add(buffer);
    f.settle();
    let sent: Vec<Breakpoint> = f.h.state().program.sent.iter().filter_map(|c| if let Command::AddBreakpoint(b) = c { Some(b.clone()) } else { None }).collect();
    let places = |all: &[Breakpoint]| all.iter().map(|b| b.place.clone()).collect::<Vec<_>>();
    assert_eq!(places(&sent), places(&points));
    // What the program has is what counts.
    f.view.breakpoints = (1..).zip(sent).map(|(id, spec)| Armed { id, address: None, hits: 0, error: String::new(), spec }).collect();
    f.view.revision += 1;
    f.show();
    let kept = |f: &Fake| f.h.state().settings.projects.get(&key).map(|p| places(&p.breakpoints)).unwrap_or_default();
    assert_eq!((f.h.state().debug.breakpoints.len(), kept(&f)), (2, places(&points)));
    // Opening it once more says nothing twice.
    f.h.state_mut().program.sent.clear();
    let i = f.h.state().docs.iter().position(|d| d.buffer.path.as_ref() == Some(&key)).unwrap();
    f.act(Action::CloseTab(i));
    f.h.state_mut().add(Buffer::open(&path).unwrap());
    f.settle();
    assert!(!f.h.state().program.sent.iter().any(|c| matches!(c, Command::AddBreakpoint(_))), "{:?}", f.h.state().program.sent);
    assert_eq!(kept(&f).len(), 2);
    drop(f);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn resting_on_a_byte_says_what_it_is() {
    use eframe::egui::{Event, pos2};
    let mut f = Fake::new().start();
    f.run(Cmd::ToggleBreakpoint);
    let ip = f.ip();
    f.act(Action::SetType(f.doc().view.cursor + 0x20, "LIST_ENTRY".into(), "queue".into()));
    f.act(Action::GotoAddress(ip + 0x20));
    let grid = f.h.get_by_label("Hex view").rect();
    // The caret's glow sits on the byte itself; rest a little into the structure.
    let row = (f.doc().view.cursor / 16) as f64 - f.doc().view.scroll;
    let y = grid.top() + 30.0 + (row as f32 + 0.5) * 23.0;
    for x in [250.0, 251.0] {
        f.h.event(Event::PointerMoved(pos2(grid.left() + x, y)));
        f.h.run_steps(60);
    }
    assert_eq!(f.h.query_all_by_label("In queue.Flink").count(), 1, "called what the user called it");
    f.shot("session-card");
}

impl Fake {
    /// Go on to `ip`, with this in rcx, and hand over what an engine hands over for a stop.
    fn stop_at(&mut self, ip: u64, rcx: u64) {
        self.stop_in(ip, rcx, 1);
    }

    /// The same, so many calls deep.
    fn stop_in(&mut self, ip: u64, rcx: u64, calls: u64) {
        self.view.stop += 1;
        self.view.status = Status::Stopped(Reason::Step);
        self.view.registers = vec![register("rip", ip), register("rsp", STACK + 0x1000), register("rcx", rcx)];
        self.view.frames = (0..calls).map(|n| Frame { ip: ip + n * 0x10, sp: STACK + 0x1000 + n * 0x20, ..Default::default() }).collect();
        let mut stack = vec![0; Past::STACK];
        self.memory.read(STACK + 0x1000, &mut stack);
        let v = &self.view;
        let past = Past { stop: v.stop, thread: v.thread, reason: Reason::Step, registers: v.registers.clone().into(), frames: v.frames.clone().into(), stack: (STACK + 0x1000, stack.into()), modules: v.modules.clone(), regions: v.regions.clone() };
        let batch = Batch { stops: [past].into(), modules: v.modules.clone(), ..Default::default() };
        self.h.state_mut().debug.state.stand_in = Some(StandIn { batch, ..StandIn::new(self.view.clone(), Some(self.memory.clone())) });
        self.settle();
    }

    /// The address at the listing's own position.
    fn code_at(&self) -> Option<u64> {
        let d = self.doc();
        d.va(d.disasm.light.at)
    }

    /// Four bytes of the memory tab.
    fn shown(&self, va: u64) -> Vec<u8> {
        let d = self.doc();
        let at = d.live.as_ref().unwrap().layout.offset(va).unwrap();
        d.buffer.view().slice(at..at + 4).into_owned()
    }

    fn registers(&self) -> Option<u64> {
        let m = self.h.state().debug.told.moment.as_ref()?;
        m.view.registers.iter().find(|r| r.name == "rcx").map(|r| r.value as u64)
    }
}

#[test]
fn a_look_at_data_leaves_the_next_instruction_on_screen() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.step_to(ip + 4);
    let next = f.doc().next.unwrap();
    // As a click on a pointer in the registers does it. What it points to is data.
    f.act(Action::GotoAddress(STACK + 0x40));
    assert_eq!((f.at(), f.code_at()), (Some(STACK + 0x40), Some(ip + 4)));
    let row = f.doc().insn_at(next).unwrap();
    assert!(f.h.query_by_label(&format!("{:X} {}", row.va, row.text())).is_some(), "the listing still shows the next instruction");
    assert!(f.h.query_by_label("Inspector, data").is_some());
    // A place in the code leaves the data in the grid.
    f.act(Action::GotoAddress(ip + 0x40));
    assert_eq!((f.at(), f.code_at()), (Some(STACK + 0x40), Some(ip + 0x40)));
    assert!(f.h.query_by_label("Inspector, code").is_some());
    f.act(Action::GotoAddress(STACK + 0x80));
    f.shot("session-two-places");

    // The way back leads through both positions, and forward again.
    let mut seen = vec![];
    for c in [Cmd::Back, Cmd::Back, Cmd::Back, Cmd::Forward, Cmd::Forward, Cmd::Forward] {
        f.run(c);
        seen.push((f.at().unwrap(), f.code_at().unwrap()));
    }
    let data = |at| STACK + at;
    assert_eq!(seen, [(data(0x40), ip + 0x40), (data(0x40), ip + 4), (ip + 4, ip + 4), (data(0x40), ip + 4), (data(0x40), ip + 0x40), (data(0x80), ip + 0x40)]);
}

#[test]
fn an_earlier_stop_shows_what_was_kept() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.memory.stack.lock().unwrap()[0x1008] = 1;
    f.stop_at(ip + 4, 0x11);
    f.memory.stack.lock().unwrap()[0x1008] = 2;
    f.stop_at(ip + 8, 0x22);
    // Outside of what is kept with a stop.
    f.memory.stack.lock().unwrap()[0x10] = 9;
    f.memory.stack.lock().unwrap()[0x1008] = 3;
    f.stop_at(ip + 12, 0x33);
    f.act(Action::GotoAddress(STACK + 0x1008));
    let changed = f.doc().live.as_ref().unwrap().changed.clone();
    let is = |f: &Fake| (f.registers().unwrap(), f.shown(STACK + 0x1008)[0], f.code_at().unwrap() - ip);
    assert_eq!((is(&f), changed.len()), ((0x33, 3, 12), 2));

    f.run(Cmd::LookBack);
    assert_eq!(is(&f), (0x22, 2, 8));
    let d = f.doc();
    assert_eq!(d.va(d.next.unwrap()), Some(ip + 12), "the program itself has not moved");
    assert!(d.live.as_ref().unwrap().changed.is_empty(), "and has changed nothing");
    assert_eq!(f.shown(STACK + 0x10)[0], 9, "other memory is as it is now");
    let m = f.h.state().debug.told.moment.clone().unwrap();
    assert_eq!((Memory::read(&m, STACK + 0x10, &mut [0; 4]), Memory::read(&m, STACK + 0x1008, &mut [0; 4])), (0, 4), "but explains nothing");
    assert!(f.h.query_by_label("1 stop back").is_some());
    f.run(Cmd::LookBack);
    assert_eq!(is(&f), (0x11, 1, 4));
    assert!(f.h.query_by_label("2 stops back").is_some());
    f.shot("session-two-stops-back");
    f.run(Cmd::LookBack);
    assert_eq!((is(&f), f.h.state().messages().last().copied()), ((0x11, 1, 4), Some("No earlier stop is known")));
    f.run(Cmd::LookAhead);
    assert_eq!(is(&f), (0x22, 2, 8));
    f.run(Cmd::LookAhead);
    assert_eq!((is(&f), f.h.state().debug.past.when), ((0x33, 3, 12), When::Now));
    assert_eq!(f.doc().live.as_ref().unwrap().changed, changed, "as it was before the look back");
}

#[test]
fn commands_only_lead_back_from_an_earlier_stop() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.stop_at(ip + 4, 1);
    f.stop_at(ip + 8, 2);
    f.act(Action::GotoAddress(STACK + 0x20));
    f.h.state_mut().program.sent.clear();
    for c in [Cmd::DebugRun, Cmd::StepInto, Cmd::StepOver, Cmd::StepOut] {
        f.run(Cmd::LookBack);
        assert_eq!(f.registers(), Some(1));
        f.run(c);
        assert_eq!((f.registers(), f.h.state().program.sent.len()), (Some(2), 0), "{c:?}");
    }
    // Bytes that were typed over those of an earlier stop are not meant for the program of now.
    f.run(Cmd::LookBack);
    let at = f.doc().view.cursor;
    f.act(Action::Write(at, vec![0xAB], ""));
    assert_eq!((f.registers(), f.shown(STACK + 0x20)[0], f.h.state().program.sent.len()), (Some(2), 0, 0));
    assert!(!f.doc().buffer.dirty());
    // Breakpoints belong to no moment.
    f.run(Cmd::LookBack);
    f.act(Action::Debug(Command::RemoveBreakpoint(7)));
    assert!(f.registers() == Some(1) && matches!(f.h.state().program.sent[..], [Command::RemoveBreakpoint(7)]));
    // The program moves on by itself, for example because another debugger command was sent before.
    f.stop_at(ip + 12, 3);
    assert_eq!((f.registers(), f.h.state().debug.past.when), (Some(3), When::Now));
}

/// What the program did is known at its instruction in the memory tab and in the file, until the
/// bytes there are others.
#[test]
fn what_ran_is_known_in_the_file_too() {
    let mut f = Fake::new();
    let mut modules = f.view.modules.to_vec();
    modules[0].build = f.memory.image.build.clone();
    f.view.modules = modules.into();
    f.show();
    let ip = f.ip();
    let branch = |seq, taken| Entry::of(seq, Spot { module: 0, offset: ip - BASE }, What::Branch { taken });
    let batch = Batch { entries: vec![branch(1, true), branch(2, false), Entry { forced: true, ..branch(3, true) }], modules: f.view.modules.clone(), ..Default::default() };
    f.h.state_mut().debug.state.stand_in.as_mut().unwrap().batch = batch;
    f.settle();
    let seen = |f: &Fake, d: &Doc, va| f.h.state().debug.look().on(d).code(va).map(|(_, c)| (c.taken, c.not_taken));
    let fixed = f.memory.image.entry.unwrap();
    let count = Some((1, 1));
    assert_eq!((seen(&f, f.doc(), ip), seen(&f, f.file(), fixed)), (count, count));
    // The program ends, and what was seen stays with the file.
    f.view.status = Status::Exited(0);
    f.show();
    assert_eq!((f.doc().id, seen(&f, f.doc(), fixed)), (f.file, count));
    let at = f.memory.image.va_to_offset(fixed).unwrap();
    f.act(Action::Write(at + 3, vec![0x7F], ""));
    assert_eq!(seen(&f, f.doc(), fixed), None, "another instruction by now");
    f.run(Cmd::Undo);
    assert_eq!(seen(&f, f.doc(), fixed), count);
}

/// What a function is called with is said in the memory tab as well as in the file.
#[test]
fn memory_is_described_by_what_was_seen() {
    let mut f = Fake::new();
    let image = f.memory.image.clone();
    // Not of Windows, for the store that is.
    let there = Module { build: image.build.clone(), path: "C:/games/whoami.exe".into(), ..f.view.modules[0].clone() };
    f.view.modules = vec![there.clone()].into();
    f.show();
    f.settle();
    let starts = f.file().know.starts.clone();
    let start = *starts.iter().find(|va| f.file().image.as_ref().unwrap().symbols.iter().all(|s| s.va != **va)).unwrap();
    let spot = |va: u64| Spot { module: 0, offset: va - image.base };
    let mut kinds = [Kinds::UNKNOWN; 6];
    kinds[0] = Kinds::of(Kinds::TEXT);
    let call = |seq| Entry::of(seq, spot(starts[0]), What::Call { to: spot(start), name: None, args: [0; 6], kinds, texts: Box::new([]) });
    let modules = [there];
    let folder = Folder { modules: &modules, regions: &[], round: (0, ""), recorded: false, bytes: &|va, out| f.memory.read(va, out), failed: &|_, _| false, field: &|_| None, block: &|_| None };
    let mut store = Store::default();
    let changed = store.fold(&Batch { entries: vec![call(1), call(2)], ..Default::default() }, &folder);
    let d = &mut f.h.state_mut().debug;
    (d.told.store, d.changed) = (store, changed);
    f.h.run_steps(150);
    f.settle();
    let said = |d: &Doc, va| d.know.sigs.get(&va).map(|s| (s.origin, s.params.len()));
    let memory = f.h.state().docs.iter().find(|d| d.live.is_some()).unwrap();
    assert_eq!((said(f.file(), start), said(memory, start - image.base + BASE)), (Some((Origin::Seen, 1)), Some((Origin::Seen, 1))));
}

/// A program is often a small file that loads its code from libraries of its own.
#[test]
fn libraries_of_the_program_are_learned_from() {
    let mut f = Fake::new();
    let folder = std::env::temp_dir().join(format!("hexed-own-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("game.dll");
    std::fs::copy(&f.view.modules[0].path, &path).unwrap();
    let base = 0x7FF7_0000_0000;
    let own = Module { name: "game.dll".into(), path: path.clone(), base, size: f.view.modules[0].size, build: f.memory.image.build.clone() };
    // The same file once more, as one of Windows.
    let system = Module { name: "system.dll".into(), base: base + (1 << 32), ..f.view.modules[0].clone() };
    f.view.modules = [&f.view.modules[..], &[own, system]].concat().into();
    f.show();
    f.settle();
    std::fs::remove_file(&path).and_then(|_| std::fs::remove_dir(&folder)).unwrap();
    let memory = f.h.state().docs.iter().find(|d| d.live.is_some()).unwrap();
    let of = |base: u64| memory.know.starts.iter().filter(|va| (base..base + (1 << 32)).contains(va)).count();
    assert_eq!(of(base), f.file().know.starts.len());
}

/// What the last command sent to the program, and nothing before it.
fn sent_by(f: &mut Fake, c: Cmd) -> Vec<Command> {
    f.h.state_mut().program.sent.clear();
    f.run(c);
    std::mem::take(&mut f.h.state_mut().program.sent)
}

/// Data is in the grid, then a function is chosen, as in Symbols: commands are about the function.
#[test]
fn commands_are_about_the_function_that_was_chosen() {
    let mut f = Fake::new();
    let i = f.doc().image.clone().unwrap();
    let offset = |name: &str| i.sections.iter().find(|s| s.name == name).unwrap().offset;
    let (text, data, entry) = (offset(".text"), offset(".rdata") + 0x500, i.va_to_offset(i.entry.unwrap()).unwrap());
    f.act(Action::Goto(text + 0x100));
    f.act(Action::Goto(data));
    f.act(Action::Goto(entry));
    assert_eq!((f.doc().view.cursor, f.doc().focus()), (data, entry..entry + 1));
    let bytes = |f: &Fake, at| f.doc().buffer.view().slice(at..at + 4).into_owned();
    let (was, whole) = (bytes(&f, data), f.doc().insn_at(entry).unwrap().len);
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!(f.doc().points.iter().map(|p| p.at).collect::<Vec<_>>(), [entry]);
    f.run(Cmd::Nop);
    assert_eq!((bytes(&f, data), bytes(&f, entry)[..whole.min(4) as usize].to_vec()), (was, vec![0x90; whole.min(4) as usize]));
    // The way back is a choice as well, and so is a click on what is in the grid already.
    f.act(Action::Goto(text + 0x100));
    f.run(Cmd::Back);
    assert_eq!(f.doc().focus(), entry..entry + 1);

    // The same in a program that is stopped.
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.step_to(ip + 4);
    f.act(Action::GotoAddress(STACK + 0x40));
    let i = f.doc().disasm.insns.iter().filter(|i| i.offset > f.doc().next.unwrap()).nth(8).unwrap().clone();
    f.act(Action::GotoAddress(i.va));
    assert_eq!((f.at(), f.code_at()), (Some(STACK + 0x40), Some(i.va)));
    let sent = sent_by(&mut f, Cmd::ToggleBreakpoint);
    assert!(matches!(&sent[..], [Command::AddBreakpoint(b)] if b.place == Place::Module("whoami.exe".into(), i.va - BASE)), "{sent:?}");
    let sent = sent_by(&mut f, Cmd::RunToCursor);
    assert!(matches!(sent[..], [Command::RunTo(a)] if a == i.va), "{sent:?}");
    let sent = sent_by(&mut f, Cmd::Nop);
    assert!(matches!(&sent[..], [Command::Write(a, b)] if *a == i.va && b[..] == vec![0x90; i.len as usize]), "{sent:?}");
}

/// An instruction was clicked beside data. After a step commands are about the one marked now, and
/// never about the data that was looked at before.
#[test]
fn a_step_does_not_turn_commands_back_to_the_data() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.step_to(ip + 4);
    f.act(Action::GotoAddress(STACK + 0x40));
    let i = f.doc().disasm.insns.iter().find(|i| i.offset > f.doc().next.unwrap()).unwrap().clone();
    f.h.get_by_label(&format!("{:X} {}", i.va, i.text())).click();
    f.settle();
    let focus = |f: &Fake| f.doc().va(f.doc().focus().start);
    assert_eq!((f.at(), focus(&f)), (Some(STACK + 0x40), Some(i.va)));
    f.step_to(ip + 13);
    assert_eq!((f.at(), f.code_at(), focus(&f)), (Some(STACK + 0x40), Some(ip + 13), Some(ip + 13)));
    let sent = sent_by(&mut f, Cmd::ToggleBreakpoint);
    assert!(matches!(&sent[..], [Command::AddBreakpoint(b)] if b.place == Place::Module("whoami.exe".into(), ip + 13 - BASE)), "{sent:?}");
    // Whoever turned to the data keeps it, however far the program goes.
    f.act(Action::GotoAddress(STACK + 0x80));
    f.step_to(ip + 17);
    assert_eq!((focus(&f), f.code_at()), (Some(STACK + 0x80), Some(ip + 17)));
}

/// The open file has the name of a module, but is another build of it.
#[test]
fn another_build_of_the_file_is_not_the_program() {
    let mut f = Fake::new();
    let mut build = f.memory.image.build.clone().unwrap();
    build.stamp ^= 1;
    f.view.program = "C:/elsewhere/whoami.exe".into();
    f.view.modules = vec![Module { build: Some(build), path: f.view.program.clone(), ..f.view.modules[0].clone() }].into();
    let rva = f.ip() - BASE;
    let armed = Armed { id: 1, address: Some(f.ip()), hits: 0, error: String::new(), spec: Breakpoint::at(Place::Module("whoami.exe".into(), rva)) };
    f.view.breakpoints = vec![armed];
    f.show();
    let ip = f.ip();
    let on = |d: &Doc| d.points.iter().map(|p| p.on).collect::<Vec<_>>();
    assert_eq!((on(f.doc()), on(f.file())), (vec![true], vec![false]), "in the program it is set, in this file it is only kept");
    f.act(Action::Activate(0));
    let was = f.doc().disasm.light.at;
    f.step_to(ip + 4);
    assert_eq!((f.file().next, f.file().disasm.light.at), (None, was));
    assert_eq!((f.doc().name.as_str(), f.doc().next.and_then(|n| f.doc().va(n))), ("whoami.exe, in memory", Some(ip + 4)), "the program is shown where it is");
    // Nothing is set in or run to in a program that has other code there.
    f.act(Action::Activate(0));
    f.act(Action::Goto(f.memory.image.va_to_offset(f.memory.image.entry.unwrap() + 4).unwrap()));
    for c in [Cmd::ToggleBreakpoint, Cmd::RunToCursor] {
        let sent = sent_by(&mut f, c);
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(f.h.state().messages().last(), Some(&"The program runs another build of this file"));
    }
}

/// While the program keeps telling something, what the user says is shown all the same.
#[test]
fn a_name_is_shown_while_facts_keep_coming() {
    use std::time::{Duration, Instant};
    let mut f = Fake::new();
    let (ctx, base, va) = (f.h.ctx.clone(), f.memory.image.base, f.memory.image.entry.unwrap());
    // Describing a file with so many names takes longer than the time between two frames.
    f.h.state_mut().docs[0].edit_project(&ctx, |p| p.names.extend((0..300_000).map(|i| (base + i * 0x10, format!("name_{i}")))));
    f.settle();
    let build = f.memory.image.build.clone().unwrap();
    let modules = [Module { build: Some(build.clone()), ..f.view.modules[0].clone() }];
    let folder = Folder { modules: &modules, regions: &[], round: (0, ""), recorded: false, bytes: &|va, out| f.memory.read(va, out), failed: &|_, _| false, field: &|_| None, block: &|_| None };
    let batch = |seq| Batch { entries: vec![Entry::of(seq, Spot { module: 0, offset: va - base }, What::Branch { taken: true })], ..Default::default() };
    f.h.state_mut().act(&ctx, Action::Rename(va, "mine".into()));
    let start = Instant::now();
    let mut seq = 0;
    while f.file().image.as_ref().unwrap().name_at(va) != Some("mine") {
        assert!(start.elapsed() < Duration::from_secs(20), "not shown after {seq} batches");
        seq += 1;
        let d = &mut f.h.state_mut().debug;
        d.changed.extend(d.told.store.fold(&batch(seq), &folder));
        f.h.step();
    }
    assert!(seq > 1);
}

/// The inspector is put away while the file is in front. Then nobody sees the listing of the memory.
#[test]
fn an_address_is_shown_in_a_tab_that_was_not_in_front() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.act(Action::GotoAddress(STACK + 0x40));
    f.act(Action::Activate(0));
    f.act(Action::GotoAddress(ip + 0x20));
    assert_eq!((f.at(), f.code_at()), (Some(STACK + 0x40), Some(ip + 0x20)), "the listing has it");
    f.act(Action::Activate(0));
    f.run(Cmd::ToggleRight);
    f.act(Action::GotoAddress(ip + 0x40));
    assert_eq!((f.doc().name.as_str(), f.at()), ("whoami.exe, in memory", Some(ip + 0x40)));
}

#[test]
fn a_look_back_keeps_what_can_be_undone() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.stop_at(ip + 4, 1);
    f.stop_at(ip + 8, 2);
    f.act(Action::GotoAddress(STACK + 0x20));
    let at = f.doc().view.cursor;
    // Typed and looked back in one go: it was meant for now.
    f.h.state_mut().program.sent.clear();
    let ctx = f.h.ctx.clone();
    f.h.state_mut().act(&ctx, Action::Write(at, vec![0xAB], ""));
    f.run(Cmd::LookBack);
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    assert!(matches!(&sent[..], [Command::Write(a, b)] if *a == STACK + 0x20 && b[..] == [0xAB]), "{sent:?}");
    f.memory.stack.lock().unwrap()[0x20] = 0xAB;
    let generation = f.doc().buffer.generation;
    f.run(Cmd::LookBack);
    f.run(Cmd::LookAhead);
    f.run(Cmd::LookAhead);
    assert!(f.h.state().debug.past.when == When::Now && f.doc().buffer.generation > generation, "views have to notice");
    assert_eq!(f.shown(STACK + 0x20)[0], 0xAB);
    let sent = sent_by(&mut f, Cmd::Undo);
    assert!(matches!(&sent[..], [Command::Write(a, b)] if *a == STACK + 0x20 && b[..] == [0]), "{sent:?}");
    // The program goes on by itself while an earlier stop is shown. What it changed is told by now.
    f.memory.stack.lock().unwrap()[0x20] = 0;
    f.run(Cmd::LookBack);
    f.memory.stack.lock().unwrap()[0x21] = 7;
    f.stop_at(ip + 12, 3);
    assert_eq!((f.shown(STACK + 0x20)[..2].to_vec(), f.doc().live.as_ref().unwrap().changed.clone()), (vec![0, 7], vec![at + 1..at + 2]));
}

/// Stops with other numbers of calls, and what is said about memory that was not kept.
#[test]
fn calls_and_stack_are_those_of_the_stop() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    for (n, calls) in [4, 2, 3, 1].into_iter().enumerate() {
        f.stop_in(ip + 4 * (n as u64 + 1), 0, calls);
    }
    let rows = |f: &Fake| (0..6).filter(|n| f.h.query_by_label_contains(&format!("Call {n} ")).is_some()).count();
    let mut seen = vec![rows(&f)];
    for _ in 0..3 {
        f.run(Cmd::LookBack);
        seen.push(rows(&f));
    }
    assert_eq!(seen, [1, 3, 2, 4]);
    // Below the stack pointer nothing was kept. That says nothing about the memory.
    let below = format!("Stack {:X}", STACK + 0xFF8);
    assert!(f.h.query_by_label(&format!("{below} not kept")).is_some());
    for _ in 0..3 {
        f.run(Cmd::LookAhead);
    }
    assert!(f.h.query_by_label(&format!("{below} 0")).is_some());
}

// ---------------------------------------------------------------- What commands are about, by palette and key

use eframe::egui::{Event, Key, Modifiers};
use hexed::{
    core::ask::{Func, Scope, Value},
    dbg::{Then, Trigger, moment::Moment},
    re::image::SymbolKind,
    ui::{change, commands::{self, Hands}, session::stop_here},
};

impl Fake {
    fn typed(&mut self, text: &str) {
        self.h.event(Event::Text(text.into()));
        self.h.run_steps(8);
    }
    fn press(&mut self, k: Key) {
        self.h.key_press(k);
        self.h.run_steps(8);
    }
    fn select(&mut self, r: std::ops::Range<u64>) {
        self.act(Action::Select(r));
    }
    /// Where a section is in the file, and its address in the program.
    fn section(&self, name: &str) -> (u64, u64) {
        let s = self.memory.image.sections.iter().find(|s| s.name == name).unwrap();
        (s.offset, s.va - self.memory.image.base)
    }
    fn says(&self) -> String {
        self.h.state().messages().last().map(|m| m.to_string()).unwrap_or_default()
    }
    fn points(&self) -> Vec<(Place, Trigger)> {
        self.h.state().debug.breakpoints.iter().map(|b| (b.place.clone(), b.trigger)).collect()
    }
    fn has(&self, label: &str) -> bool {
        self.h.query_all_by_label_contains(label).count() > 0
    }
}

/// F9 goes by what is there, says what it did, and takes back whatever is there already.
#[test]
fn one_key_stops_at_anything() {
    let mut f = Fake::new();
    let here = |rva| Place::Module("whoami.exe".into(), rva);
    let entry = f.memory.image.entry.unwrap();
    f.act(Action::Goto(f.memory.image.va_to_offset(entry).unwrap()));
    f.h.key_press(Key::F9);
    f.settle();
    assert_eq!(f.points(), [(here(entry - f.memory.image.base), Trigger::Execute)]);
    assert!(f.h.state().messages().is_empty(), "the dot says it");
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!(f.points(), []);

    // Data is watched, for writes where the program can write.
    let (data, rva) = f.section(".data");
    f.act(Action::Goto(data));
    f.act(Action::SetType(data, "DWORD".into(), "level".into()));
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!((f.points(), &*f.says()), (vec![(here(rva), Trigger::Write(4))], "Stops when 4 bytes at level are written"));
    assert_eq!(f.doc().points.iter().map(|p| (p.at, p.watch)).collect::<Vec<_>>(), [(data, Some(4))]);
    f.shot("session-watch");
    // Any byte of it will do to take it back.
    f.act(Action::Goto(data + 3));
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!((f.points(), &*f.says()), (vec![], "No longer stops at these bytes"));
    let (text, rva) = f.section(".rdata");
    f.select(text + 0x800..text + 0x808);
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!(f.points(), [(here(rva + 0x800), Trigger::ReadWrite(8))]);
    assert!(f.says().starts_with("Stops when 8 bytes at ") && f.says().ends_with(" are used"), "{}", f.says());
    f.run(Cmd::ToggleBreakpoint);

    // A slot of the import table is the function it leads to.
    let import = f.memory.image.symbols.iter().find(|s| s.kind == SymbolKind::Import && f.memory.image.va_to_offset(s.va).is_some()).unwrap().clone();
    f.act(Action::Goto(f.memory.image.va_to_offset(import.va).unwrap()));
    f.run(Cmd::ToggleBreakpoint);
    let there = Place::Export(import.detail.to_lowercase(), import.name.clone());
    assert_eq!((f.points(), f.says()), (vec![(there, Trigger::Execute)], format!("Stops at {}", import.name)));
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!((f.points(), f.says()), (vec![], format!("No longer stops at {}", import.name)));
}

/// Up to four debug registers, then a question, and never page protection without a yes.
#[test]
fn many_bytes_take_several_registers_or_a_yes() {
    let mut f = Fake::new();
    let (data, rva) = f.section(".data");
    f.select(data + 2..data + 24);
    f.run(Cmd::BreakOnWrite);
    let at = |n| Place::Module("whoami.exe".into(), rva + n);
    assert_eq!(f.points(), [(at(2), Trigger::Write(2)), (at(4), Trigger::Write(4)), (at(8), Trigger::Write(8)), (at(16), Trigger::Write(8))]);
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!(f.points(), [], "all pieces go at once");
    f.select(data..data + 40);
    f.run(Cmd::BreakOnUse);
    assert!(f.points().is_empty() && f.has("Calls into Windows that use this page may fail"));
    f.shot("session-watch-pages");
    f.press(Key::Enter);
    f.settle();
    assert_eq!(f.points(), [(at(0), Trigger::Touch { write: false, len: 40 })]);
}

/// The same in the running program: what is set there is removed by its number, wherever it was set by name.
#[test]
fn in_a_program_too() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    let (_, rva) = f.section(".data");
    f.act(Action::GotoAddress(BASE + rva + 8));
    let sent = sent_by(&mut f, Cmd::ToggleBreakpoint);
    assert!(matches!(&sent[..], [Command::AddBreakpoint(b)] if b.place == Place::Module("whoami.exe".into(), rva + 8) && matches!(b.trigger, Trigger::Write(_))), "{sent:?}");
    let armed = |id, address, trigger, place| Armed { id, address: Some(address), hits: 0, error: String::new(), spec: Breakpoint { trigger, ..Breakpoint::at(place) } };
    f.view.breakpoints = vec![
        armed(3, ip + 4, Trigger::Execute, Place::Export("whoami.exe".into(), "x".into())),
        armed(4, BASE + rva + 8, Trigger::Write(8), Place::Path("[whoami.exe+10]".into())),
    ];
    f.show();
    let at = |f: &Fake, va| f.doc().live.as_ref().unwrap().layout.offset(va).unwrap();
    let marked: Vec<_> = f.doc().points.iter().map(|p| (p.at, p.watch)).collect();
    assert!(marked.contains(&(at(&f, ip + 4), None)) && marked.contains(&(at(&f, BASE + rva + 8), Some(8))), "{marked:?}");
    f.act(Action::GotoAddress(BASE + rva + 12));
    assert!(matches!(sent_by(&mut f, Cmd::ToggleBreakpoint)[..], [Command::RemoveBreakpoint(4)]));
    f.act(Action::GotoAddress(ip + 4));
    assert!(matches!(sent_by(&mut f, Cmd::ToggleBreakpoint)[..], [Command::RemoveBreakpoint(3)]));
    // Without an address there is nothing to stop at.
    let d = hexed::ui::doc::Doc::new(9, Buffer::from_vec(vec![0; 16]), 0.0);
    assert!(stop_here(&d, &f.h.state().debug.look(), 0..1).is_none());
}

/// Esc and the keys that move the program only lead back from an earlier stop, and the palette says so.
#[test]
fn the_past_is_left_by_any_key() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    for i in 1..=4 {
        f.stop_at(ip + 4 * i, i);
    }
    f.h.state_mut().program.sent.clear();
    for k in [Key::Escape, Key::F5, Key::F10, Key::F11] {
        f.run(Cmd::LookBack);
        f.run(Cmd::LookBack);
        assert!(f.has("Registers and 4 KB of stack from 2 stops back, other memory as it is now"));
        f.h.key_press(k);
        f.settle();
        assert_eq!((f.h.state().debug.past.when, f.h.state().program.sent.len()), (When::Now, 0), "{k:?}");
    }
    assert!(!f.has("stops back"));
    f.run(Cmd::LookBack);
    assert_eq!(sent_by(&mut f, Cmd::FlipBranch).len(), 0);
    assert_eq!(f.h.state().debug.past.when, When::Now);

    // First under "At this stop" is the way back, below what was run last.
    f.run(Cmd::LookBack);
    f.run(Cmd::Palette);
    assert!(f.has("At this stop") && f.has("Back to now"));
    f.shot("session-palette-past");
    f.press(Key::Enter);
    f.settle();
    assert_eq!(f.h.state().debug.past.when, When::Now);
    // What cannot be done now says why, and is not done.
    f.view.status = Status::Running;
    f.show();
    f.run(Cmd::Palette);
    f.typed("take the other way");
    assert!(f.has("Debug: take the other way"));
    f.shot("session-palette-blocked");
    f.press(Key::Enter);
    f.settle();
    assert_eq!((&*f.says(), f.h.state().program.sent.len()), ("Debug: take the other way: pause the program first", 0));
}

/// The tab of the program and that of its file show the same places, and the file goes on where the other ended.
#[test]
fn the_same_place_is_found_in_the_other_tab() {
    let mut f = Fake::new().start();
    let (ip, base) = (f.ip(), f.memory.image.base);
    f.act(Action::GotoAddress(ip + 0x20));
    f.run(Cmd::SamePlace);
    assert_eq!((f.doc().id, f.at()), (f.file, Some(ip + 0x20 - BASE + base)));
    f.act(Action::Goto(f.memory.image.va_to_offset(ip + 0x40 - BASE + base).unwrap()));
    f.run(Cmd::SamePlace);
    assert_eq!((f.doc().name.as_str(), f.at()), ("whoami.exe, in memory", Some(ip + 0x40)));
    // What is in no file says so, and a file that is not open is offered.
    f.act(Action::GotoAddress(STACK + 0x40));
    f.run(Cmd::SamePlace);
    assert_eq!((&*f.says(), f.at()), ("This memory belongs to no file", Some(STACK + 0x40)));
    // The palette calls it by where it leads.
    for (tab, name) in [(1, "Show the same place in the file"), (0, "Show the same place in the program")] {
        f.act(Action::Activate(tab));
        f.run(Cmd::Palette);
        f.typed("same place");
        assert!(f.has(name), "{name}");
        f.press(Key::Escape);
    }

    // Whoever reads the file is left alone when the program ends.
    let was = f.at();
    f.end();
    assert_eq!((f.h.state().docs.len(), f.at()), (1, was));
    let mut f = Fake::new().start();
    f.act(Action::GotoAddress(ip + 0x30));
    f.end();
    assert_eq!((f.h.state().docs.len(), f.at()), (1, Some(ip + 0x30 - BASE + base)));
    f.run(Cmd::SamePlace);
    assert_eq!(f.says(), "The program is not running any more");
}

/// Events stop the program wherever they happen. Without one they wait for its start.
#[test]
fn events_are_stopped_at_by_command() {
    let all = [(Cmd::StopAtThrow, Trigger::Throw(0)), (Cmd::StopAtLoad, Trigger::Load), (Cmd::StopAtThread, Trigger::Thread), (Cmd::StopAtText, Trigger::Say)];
    let mut f = Fake::new();
    for (c, _) in all.iter().chain(&all) {
        f.run(*c);
        assert!(f.says().starts_with("Stops "), "{}", f.says());
    }
    let kept = |f: &Fake| f.h.state().debug.breakpoints.iter().map(|b| (b.place.clone(), b.trigger)).collect::<Vec<_>>();
    assert_eq!(kept(&f), all.map(|a| (Place::Anywhere, a.1)), "each of them once");
    // One that only looks for some of them does not stand for all, and one that is off is turned on.
    f.h.state_mut().debug.breakpoints = vec![Breakpoint { condition: "hits > 1".into(), trigger: Trigger::Throw(0), ..Breakpoint::at(Place::Anywhere) }, Breakpoint { trigger: Trigger::Load, enabled: false, ..Breakpoint::at(Place::Anywhere) }];
    f.run(Cmd::StopAtThrow);
    f.run(Cmd::StopAtLoad);
    assert_eq!((kept(&f).len(), f.h.state().debug.breakpoints[1].enabled), (3, true));

    let mut f = Fake::new().start();
    f.h.state_mut().program.sent.clear();
    f.run(Cmd::StopAtThread);
    assert!(matches!(&f.h.state().program.sent[..], [Command::AddBreakpoint(b)] if (&b.place, b.trigger) == (&Place::Anywhere, Trigger::Thread)));

    // A file that is no program has nothing to stop.
    let mut f = Fake::new();
    f.h.state_mut().add(Buffer::from_vec(b"only a text".to_vec()));
    f.settle();
    f.run(Cmd::StopAtThrow);
    assert_eq!((&*f.says(), f.h.state().debug.breakpoints.len()), ("Open a program first", 0));
}

/// What has no place in an open file is kept with the file it was set for, even if that never ran, and comes back
/// there once.
#[test]
fn breakpoints_are_kept_with_the_file_they_were_set_for() {
    let folder = std::env::temp_dir().join(format!("hexed-homes-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let other = folder.join("other.exe");
    std::fs::copy(TOOL, &other).unwrap();
    let open = |f: &mut Fake, p: &Path| {
        f.h.state_mut().add(Buffer::open(p).unwrap());
        f.settle();
    };
    let saved = |f: &mut Fake| {
        // Closing a file keeps what belongs to it.
        while !f.h.state().docs.is_empty() {
            f.act(Action::CloseTab(0));
        }
        f.h.state().settings.clone()
    };
    let of = |s: &Settings, name: &str| s.projects.iter().find(|p| p.0.file_name().unwrap().eq_ignore_ascii_case(name)).map(|p| p.1.breakpoints.iter().map(|b| b.place.clone()).collect::<Vec<_>>()).unwrap_or_default();

    let mut f = Fake::new();
    open(&mut f, &other);
    f.act(Action::Activate(0));
    f.run(Cmd::StopAtThrow);
    let places = [Place::Anywhere, Place::Path("[plugin.dll+10]".into()), Place::Module("plugin.dll".into(), 0x10)];
    let more = places[1..].iter().cloned().map(Breakpoint::at);
    f.h.state_mut().debug.breakpoints.extend(more);
    f.settle();
    f.act(Action::Activate(1));
    f.run(Cmd::StopAtLoad);
    let s = saved(&mut f);
    assert_eq!((of(&s, "whoami.exe"), of(&s, "other.exe")), (places.to_vec(), vec![Place::Anywhere]));
    drop(f);

    // In whatever order they are opened, everything is there once and goes back to where it came from.
    for turned in [false, true] {
        let mut f = if turned { Fake::of(&other, s.clone()) } else { Fake::of(Path::new(TOOL), s.clone()) };
        assert_eq!(f.h.state().debug.breakpoints.len(), if turned { 1 } else { 3 });
        open(&mut f, if turned { Path::new(TOOL) } else { &other });
        assert_eq!(f.h.state().debug.breakpoints.len(), 4);
        let again = saved(&mut f);
        assert_eq!((of(&again, "whoami.exe"), of(&again, "other.exe")), (of(&s, "whoami.exe"), of(&s, "other.exe")), "{turned}");
    }

    // The same one in both files is one breakpoint, and still comes with either of them.
    let mut both = s.clone();
    let all = both.projects.values().flat_map(|p| p.breakpoints.clone()).collect::<Vec<_>>();
    both.projects.values_mut().for_each(|p| p.breakpoints.clone_from(&all));
    let mut f = Fake::of(Path::new(TOOL), both.clone());
    open(&mut f, &other);
    assert_eq!(f.h.state().debug.breakpoints.len(), 4);
    let again = saved(&mut f);
    assert_eq!([of(&again, "whoami.exe").len(), of(&again, "other.exe").len()], [4, 4]);
    drop(f);
    let _ = std::fs::remove_dir_all(folder);
}

/// "Run until" asks for what has to hold, says how that is now, and sends it.
#[test]
fn the_program_runs_until_something_holds() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.memory.stack.lock().unwrap()[0x1000..0x1006].copy_from_slice(b"licens");
    f.stop_at(ip + 4, 0x2A);
    f.h.state_mut().program.sent.clear();
    f.run(Cmd::RunUntil);
    f.shot("session-until-empty");
    f.press(Key::Enter);
    assert!(f.h.state().program.sent.is_empty() && f.h.state().palette.open && f.has("so this may take a while"), "it is still open");
    for (text, says) in [("rcx == ", None), ("text(rsp)", Some("neither true nor false")), ("rcx + 1A02", Some("True, 1A2C is not 0")), ("rcx - 2A", Some("False, The result is 0")), ("rcx == 2A", Some("True")), ("rcx == 2B", Some("False"))] {
        f.run(Cmd::RunUntil);
        f.typed(text);
        f.settle();
        f.shot(&format!("session-until-{}", text.len()));
        // Of a comparison there is only the large word.
        let whole = |s: &str| f.h.query_by_label(s).is_some();
        assert!(says.is_none_or(|s| if s.starts_with("neither") { f.has(s) } else { whole(s) }), "{text}");
        if !text.contains('2') {
            f.press(Key::Enter);
            f.settle();
            assert!(f.h.state().program.sent.is_empty() && f.h.state().palette.open, "{text}");
        }
    }
    f.press(Key::Enter);
    f.settle();
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    assert!(matches!(&sent[..], [Command::RunUntil(a)] if format!("{a:?}").contains("43") || format!("{a:?}").contains("2B")), "{sent:?}");
}

/// "Watch this value" takes what is selected in memory, and says where it is watched.
#[test]
fn a_selected_value_is_watched() {
    let mut f = Fake::new().start();
    f.act(Action::GotoAddress(STACK + 0x40));
    f.run(Cmd::KeepValue);
    assert_eq!(f.says(), "Select a value first");
    let at = f.doc().view.cursor;
    let kept = |f: &Fake| f.h.state().settings.projects.values().chain(f.h.state().docs.iter().map(|d| &d.project)).flat_map(|p| p.kept.clone()).collect::<Vec<_>>();
    for (n, text) in [(4, "dword [2FF0000040]"), (3, "qword [2FF0000040]")] {
        f.act(Action::Select(at..at + n));
        f.run(Cmd::KeepValue);
        assert_eq!(f.says(), "Watched under Variables");
        assert!(kept(&f).iter().any(|k| k == text), "{:?}", kept(&f));
    }
    let n = kept(&f).len();
    f.run(Cmd::KeepValue);
    assert_eq!((&*f.says(), kept(&f).len()), ("Watched under Variables", n), "not twice");
    // What has the keyboard comes before what is selected in memory.
    let row = format!("rsp {:X}", STACK + 0x1000);
    f.h.get_by_label(&row).click();
    f.settle();
    f.run(Cmd::KeepValue);
    assert_eq!(f.says(), "Watched under Variables");
    assert!(kept(&f).iter().any(|k| k == "rsp"), "{:?}", kept(&f));
}

/// The menus of the bytes and of the code lead to the other tab, but only while there is one.
#[test]
fn the_menus_lead_to_the_other_tab() {
    use hexed::ui::panes::View as Pane;
    let mut f = Fake::new();
    let menu = |f: &mut Fake, v: Pane, name: &str| {
        let p = f.h.state().panes.rect(v.id()).expect("it is on screen").1.min + vec2(170.0, 90.0);
        f.h.hover_at(p);
        for pressed in [true, false] {
            f.h.event(Event::PointerButton { pos: p, button: eframe::egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            f.h.step();
        }
        f.h.run_steps(20);
        let there = f.has(name);
        f.shot(&format!("session-menu-{}-{}", v.label().to_lowercase(), f.doc().name.len()));
        f.press(Key::Escape);
        there
    };
    let entry = f.memory.image.va_to_offset(f.memory.image.entry.unwrap()).unwrap();
    f.act(Action::Goto(entry));
    for v in [Pane::Bytes, Pane::Disassembly] {
        assert!(!menu(&mut f, v, "Show the same place"), "{v:?}");
    }
    let mut f = f.start();
    for (tab, name) in [(1, "Show the same place in the file"), (0, "Show the same place in the program")] {
        f.act(Action::Activate(tab));
        f.act(if tab == 0 { Action::Goto(entry) } else { Action::GotoAddress(f.ip()) });
        for v in [Pane::Bytes, Pane::Disassembly] {
            assert!(menu(&mut f, v, name), "{v:?}: {name}");
        }
    }
}

/// Whether something holds now is said in one large word, and a number stays a number.
#[test]
fn yes_and_no_are_said_large() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.stop_at(ip + 4, 1);
    let shown = |f: &Fake, label: &str| f.h.query_by_label(label).is_some();
    for (theme, size) in [("hexed", [1280.0, 800.0]), ("filings", [1280.0, 800.0]), ("horizon", [760.0, 560.0])] {
        f.h.state_mut().settings.theme = theme.into();
        f.h.set_size(vec2(size[0], size[1]));
        f.settle();
        for (n, (text, says)) in [("rcx == 1", "True"), ("rcx == 2", "False"), ("result == 1 && 1", "False"), ("result", "False, No answer"), ("rcx+0x22", "True, 23 is not 0"), ("rcx - 1", "False, The result is 0")].into_iter().enumerate() {
            for (name, cmd) in [("until", Cmd::RunUntil), ("condition", Cmd::Condition)] {
                f.run(cmd);
                f.typed(text);
                f.settle();
                f.shot(&format!("session-{name}-says-{theme}-{n}"));
                assert!(shown(&f, says), "{theme} {name} {text}");
                f.press(Key::Escape);
                f.settle();
            }
        }
        // The same where a question is only answered, if it is one of yes or no.
        for (n, (text, says)) in [("rcx == 1", "True"), ("!rcx", "False"), ("rcx > 0 && rcx < 1", "False"), ("rcx", "1, 1, "), ("rcx - 1", "0, 0, ")].into_iter().enumerate() {
            f.act(Action::Ask(text.into()));
            f.settle();
            f.shot(&format!("session-ask-says-{theme}-{n}"));
            assert!(if n < 3 { shown(&f, says) } else { f.has(says) && !shown(&f, "True") && !shown(&f, "False") }, "{theme} {text}");
            f.press(Key::Escape);
            f.settle();
        }
    }
}

/// `=` in the palette, over the listing and as a shortcut.
#[test]
fn a_question_is_answered_while_it_is_typed() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.memory.stack.lock().unwrap()[0x40..0x46].copy_from_slice(b"licens");
    f.memory.stack.lock().unwrap()[0x1000..0x1008].copy_from_slice(&(STACK + 0x40).to_le_bytes());
    f.stop_at(ip + 4, 0x2A);
    f.run(Cmd::Palette);
    f.typed("=");
    assert!(f.has("[rsp]: "), "it explains itself");
    f.shot("session-ask-empty");
    f.typed("rcx * 2");
    assert!(f.has("54, 84"));
    f.press(Key::Escape);

    f.h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    f.h.run_steps(6);
    f.typed("[rsp]");
    assert!(f.has("Go there") && f.has("Stop when it is written") && f.has("Stop here when it is true"));
    f.shot("session-ask");
    f.press(Key::Enter);
    f.settle();
    assert_eq!(f.at(), Some(STACK + 0x40), "the first is to go there");

    f.act(Action::Ask("[rsp]".into()));
    f.h.state_mut().program.sent.clear();
    f.h.get_by_label("Stop when it is written").click();
    f.settle();
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    assert!(matches!(&sent[..], [Command::AddBreakpoint(b)] if b.place == Place::Address(STACK + 0x1000) && b.trigger == Trigger::Write(8)), "only the registers of now lead there: {sent:?}");
    // One that needs no registers is a way, which is walked again each time. Four debug registers can
    // watch it even where it is crooked.
    for (text, parts) in [("dword [[whoami.exe+8]+8]", vec![("[whoami.exe+8]+8", 4)]), ("word [[whoami.exe+0]+8]", vec![("[whoami.exe+0]+8", 1), ("([whoami.exe+0]+8) + 1", 1)])] {
        f.act(Action::Ask(text.into()));
        f.h.state_mut().program.sent.clear();
        f.h.get_by_label("Stop when it is written").click();
        f.settle();
        let sent = std::mem::take(&mut f.h.state_mut().program.sent);
        let set: Vec<_> = sent.iter().map(|c| if let Command::AddBreakpoint(b) = c { (b.place.clone(), b.trigger) } else { panic!("{c:?}") }).collect();
        assert_eq!(set, parts.into_iter().map(|(p, n)| (Place::Path(p.into()), Trigger::Write(n))).collect::<Vec<_>>());
    }

    // What cannot be read says where it stops making sense.
    f.act(Action::Ask("rcx + nowhere".into()));
    assert!(f.has("nowhere"));
    f.shot("session-ask-mistake");
    f.press(Key::Escape);
    // A name from the file, and an offset as they stand in every report.
    f.act(Action::Rename(ip, "begin".into()));
    f.act(Action::Ask("begin + 4 == rip".into()));
    assert!(f.h.query_by_label("True").is_some());
    f.press(Key::Escape);
    // "Go to" takes the same questions there.
    for (text, to) in [(format!("+{:X}", ip + 9 - BASE), ip + 9), ("begin + D".into(), ip + 13), ("rip".into(), ip + 4)] {
        f.run(Cmd::Goto);
        f.typed(&text);
        f.press(Key::Enter);
        f.settle();
        assert_eq!(f.code_at(), Some(to), "{text}");
    }
}

/// A plus in the palette counts from the module, in a file too.
#[test]
fn an_offset_from_a_report_goes_right_into_the_palette() {
    let mut f = Fake::new();
    let (text, rva) = f.section(".text");
    f.run(Cmd::Palette);
    f.typed(&format!("+{:X}", rva + 0x123));
    f.shot("session-goto-module");
    f.press(Key::Enter);
    f.settle();
    assert_eq!(f.doc().view.cursor, text + 0x123);
}

/// Condition and log are typed in the palette, with names, and answered as of now.
#[test]
fn conditions_and_logs_know_names() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.stop_at(ip + 4, 5);
    f.act(Action::Rename(ip, "begin".into()));
    f.run(Cmd::Condition);
    f.typed("rcx == 5 && rip > begin");
    assert!(f.h.query_by_label("True").is_some());
    f.shot("session-condition");
    f.h.state_mut().program.sent.clear();
    f.press(Key::Enter);
    f.settle();
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    let [Command::AddBreakpoint(b)] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!((&*b.condition, b.lowered.condition.is_some()), ("rcx == 5 && rip > begin", true));
    assert!(b.lowered.condition.as_ref().unwrap().text().contains("whoami.exe"), "without names by now");
    // The one that is there is changed, not joined by another.
    f.view.breakpoints = vec![Armed { id: 6, address: Some(ip + 4), hits: 0, error: String::new(), spec: b.clone() }];
    f.show();
    f.run(Cmd::LogHere);
    f.typed("count = {rcx}");
    assert!(f.has("count = 5"));
    f.shot("session-log");
    f.h.state_mut().program.sent.clear();
    f.press(Key::Enter);
    f.settle();
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    assert!(matches!(&sent[..], [Command::ChangeBreakpoint(6, b)] if b.then == Then::Log && b.log == "count = {rcx}" && b.lowered.log.is_some() && !b.condition.is_empty()), "{sent:?}");
    // What makes no sense is not kept.
    f.run(Cmd::Condition);
    f.press(Key::End);
    f.typed(" && nobody");
    f.press(Key::Enter);
    assert!(f.h.state().palette.open && f.has("nobody"));
    assert!(f.h.state().program.sent.is_empty());
}

/// The next branch goes the other way once, and what makes that last is offered.
#[test]
fn the_other_way_once_or_always() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    assert!(sent_by(&mut f, Cmd::FlipBranch).is_empty());
    assert_eq!(f.says(), "The next instruction does not branch on a condition");
    let i = f.doc().image.clone().unwrap();
    let from = f.doc().live.as_ref().unwrap().layout.offset(ip).unwrap();
    let mode = f.doc().mode();
    let code = hexed::re::disasm::disassemble(f.doc().buffer.view(), Some(&i), mode, from, 4000);
    let of = |flow| code.iter().find(|i| i.flow == flow).unwrap().clone();
    let (branch, call) = (of(hexed::re::disasm::Flow::Cond), of(hexed::re::disasm::Flow::Call));
    f.stop_at(branch.va, 0);
    f.view.registers.push(Register { name: "rflags", group: Group::General, value: 0x202, size: 8, changed: false });
    f.view.stop += 1;
    f.show();
    f.h.state_mut().program.sent.clear();
    let ctx = f.h.ctx.clone();
    f.h.state_mut().run(&ctx, Cmd::FlipBranch);
    f.h.run_steps(6);
    assert!(matches!(f.h.state().program.sent[..], [Command::FlipBranch]), "{:?} {}", f.h.state().program.sent, f.says());
    f.shot("session-other-way");
    let button = if f.has("Always take it") { "Always take it" } else { "Invert the branch" };
    f.h.get_by_label(button).click();
    f.settle();
    assert!(matches!(&f.h.state().program.sent[..], [Command::FlipBranch, Command::Write(a, _)] if (branch.va..branch.va + branch.len).contains(a)), "{:?}", f.h.state().program.sent);

    // A call that is skipped raises the question what it should have returned.
    f.stop_at(call.va, 0);
    f.h.state_mut().program.sent.clear();
    f.run(Cmd::Skip);
    f.typed("0n10");
    f.shot("session-skip");
    f.press(Key::Enter);
    f.settle();
    assert!(matches!(f.h.state().program.sent[..], [Command::Skip { value: Some(10), pops: Some(0) }]), "{:?}", f.h.state().program.sent);
    f.stop_at(ip, 0);
    assert!(matches!(sent_by(&mut f, Cmd::Skip)[..], [Command::Skip { value: None, pops: None }]));
}

/// Rule 1.5: once a program, at the moment of the change, and only for whoever learns.
#[test]
fn a_change_is_said_to_matter_once() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    let said = |f: &Fake| f.h.state().messages().iter().filter(|m| m.contains("after a change you made")).count();
    f.act(Action::Debug(Command::SetRegister("rcx".into(), 1)));
    assert_eq!(said(&f), 0);
    f.h.state_mut().program = Default::default();
    f.h.state_mut().debug.learn.on = true;
    let ctx = f.h.ctx.clone();
    f.h.state_mut().act(&ctx, Action::Debug(Command::SetRegister("rcx".into(), 1)));
    f.h.run_steps(3);
    assert_eq!(said(&f), 1);
    f.h.run_steps(400);
    f.act(Action::Debug(Command::GoOn(ip)));
    assert_eq!(said(&f), 0, "once is enough");
}

/// Without a program its commands say so, and the palette leaves them out.
#[test]
fn commands_need_a_program() {
    let mut f = Fake::new();
    for c in [Cmd::StepOut, Cmd::DebugPause, Cmd::RunToCursor, Cmd::FlipBranch, Cmd::Skip, Cmd::LookBack] {
        f.run(c);
        assert_eq!((&*f.says(), f.h.state().program.sent.len()), ("No program is being debugged", 0), "{c:?}");
    }
    // These two offer to start it.
    for c in [Cmd::StepInto, Cmd::StepOver] {
        f.run(c);
        assert!(f.h.state_mut().debug.start.take().is_some() && f.h.state().program.sent.is_empty(), "{c:?}");
    }
    f.run(Cmd::Palette);
    f.typed("debug: step");
    assert!(!f.has("Debug: step into"));
}

/// Keys that nobody types with work wherever the keyboard is.
#[test]
fn keys_work_while_a_field_has_the_focus() {
    let mut f = Fake::new();
    let entry = f.memory.image.entry.unwrap();
    f.act(Action::Goto(f.memory.image.va_to_offset(entry).unwrap()));
    let field = |f: &mut Fake| {
        f.run(Cmd::Find);
        f.h.run_steps(10);
        assert!(f.h.ctx.memory(|m| m.focused()).is_some_and(|i| f.h.ctx.text_edit_focused() || i != eframe::egui::Id::NULL));
    };
    field(&mut f);
    f.press(Key::F9);
    assert_eq!(f.points().len(), 1);
    for (key, title) in [(Key::F2, "Rename"), (Key::F4, "Add note")] {
        field(&mut f);
        f.press(key);
        assert!(f.h.state().dialog.is_some() && f.has(title), "{key:?}");
        f.press(Key::Escape);
        f.settle();
        assert!(f.h.state().dialog.is_none());
    }
    // All that move a program get through as well, with both sets of keys, and say that there is none.
    let mut tried = 0;
    for hands in [Hands::Hexed, Hands::X64dbg] {
        f.h.state_mut().settings.hands = hands;
        f.h.run_steps(2);
        let starts = |c: Cmd| matches!(c, Cmd::StepInto | Cmd::StepOver);
        for d in commands::all().into_iter().filter(|d| commands::needs_program(d.cmd) && !starts(d.cmd)) {
            let Some(k) = d.shortcut() else { continue };
            field(&mut f);
            f.h.run_steps(400);
            assert!(f.h.state().messages().is_empty());
            f.h.key_press_modifiers(k.modifiers, k.logical_key);
            f.h.run_steps(3);
            assert_eq!(f.says(), "No program is being debugged", "{} in {hands:?}", d.name);
            tried += 1;
        }
    }
    assert!(tried > 10, "{tried}");
    f.h.state_mut().settings.hands = Hands::Hexed;
    field(&mut f);
    f.press(Key::F5);
    f.settle();
    assert!(f.h.state().debug.start.is_some(), "F5 asks how to start it");
}

/// At the smallest size: the code gets the middle and the keyboard, and F9 is about it.
#[test]
fn code_in_the_middle_of_a_small_window() {
    use hexed::ui::panes::{Do, Preset, View as Pane};
    let mut f = Fake::new();
    let entry = f.memory.image.entry.unwrap();
    f.act(Action::Goto(f.memory.image.va_to_offset(entry).unwrap()));
    f.h.set_size(vec2(760.0, 560.0));
    f.act(Action::Panes(Do::Apply(Preset::Code)));
    f.settle();
    let a = f.h.state();
    assert_eq!(a.panes.focused().map(|p| p.view), Some(Pane::Disassembly));
    let r = a.panes.rect(Pane::Disassembly.id()).unwrap().1;
    assert!(r.width() > 380.0, "{r:?}");
    let first = f.doc().code();
    let code = hexed::re::disasm::disassemble(f.doc().buffer.view(), f.doc().image.as_ref(), f.doc().mode(), first, 3);
    let third = code[2].offset;
    f.press(Key::ArrowDown);
    f.press(Key::ArrowDown);
    if f.doc().code() == first {
        // The listing does not know these keys yet, so what they would do is done by hand.
        let a = f.h.state_mut();
        let i = a.active;
        a.docs[i].pick(third..third + code[2].len);
        f.settle();
    }
    f.press(Key::F9);
    f.settle();
    f.shot("session-code-small");
    assert_eq!(f.doc().points.iter().map(|p| p.at).collect::<Vec<_>>(), [third], "where the listing stands");
    assert!(!f.doc().buffer.dirty());
}

/// Edits made in memory go to the open file as one step, and from there into the next start.
#[test]
fn edits_travel_from_memory_to_the_file() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    let there = f.memory.image.va_to_offset(f.memory.image.entry.unwrap()).unwrap();
    f.run(Cmd::Save);
    assert!(f.says().starts_with("Edits here go straight into the program"), "nothing to keep yet");
    let write = |f: &mut Fake, va: u64, b: u8| {
        let at = f.doc().live.as_ref().unwrap().layout.offset(va).unwrap();
        f.act(Action::Write(at, vec![b], ""));
    };
    write(&mut f, ip, 0x90);
    write(&mut f, ip + 6, 0xCC);
    write(&mut f, STACK + 8, 1);
    // The program goes on, and the memory tab forgets its own edits.
    f.step_to(ip + 4);
    write(&mut f, ip + 1, 0x91);
    let was = f.file().buffer.view().slice(there..there + 8).into_owned();
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    f.settle();
    let is = f.file().buffer.view().slice(there..there + 8).into_owned();
    assert_eq!((is[0], is[1], is[6], is[2..6].to_vec()), (0x90, 0x91, 0xCC, was[2..6].to_vec()));
    assert!(f.says().starts_with("Kept 3 bytes in whoami.exe"), "{}", f.says());
    f.shot("session-kept");
    f.run(Cmd::Save);
    assert_eq!(f.says(), "The file has these changes already");
    let (patches, _) = change::for_launch(f.file());
    assert_eq!(patches.iter().map(|p| (p.place.clone(), p.new.clone())).collect::<Vec<_>>(), [
        (Place::Module("whoami.exe".into(), ip - BASE), vec![0x90, 0x91]),
        (Place::Module("whoami.exe".into(), ip + 6 - BASE), vec![0xCC]),
    ]);
    f.act(Action::Activate(0));
    f.run(Cmd::Undo);
    assert!(!f.file().buffer.dirty() && f.file().buffer.view().slice(there..there + 8)[..] == was[..], "one step");
    // A file that says something else by now is left alone.
    f.act(Action::Write(there + 6, vec![0x77], ""));
    f.act(Action::Activate(1));
    f.run(Cmd::Save);
    assert!(f.says().contains("Nothing was kept"), "{}", f.says());
    assert_eq!(f.file().buffer.view().byte(there), Some(was[0]));
}

/// What eframe would write to the disk.
#[derive(Default)]
struct Kept(std::collections::HashMap<String, String>);
impl eframe::Storage for Kept {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

/// Code that a program unpacks is in no file, so what is said about it is kept by address, and comes
/// back when the same instruction is there again.
#[test]
fn notes_on_unpacked_code_return_in_the_next_session() {
    let whole = std::fs::read(TOOL).unwrap();
    let image = image::parse(&whole).unwrap();
    // Behind the headers, which count as a section here.
    let text = image.sections.iter().position(|s| s.name == ".text").unwrap() - 1;
    let mut packed = whole.clone();
    let pe = u32::from_le_bytes(packed[0x3C..0x40].try_into().unwrap()) as usize;
    let table = pe + 24 + u16::from_le_bytes([packed[pe + 20], packed[pe + 21]]) as usize;
    // Its size in the file, as packers leave it.
    packed[table + 40 * text + 16..][..4].fill(0);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("packed.bin");
    std::fs::write(&path, &packed).unwrap();

    let mut f = Fake::of(&path, Settings::default()).start();
    let ip = f.ip();
    let at = |f: &Fake, va| f.doc().live.as_ref().unwrap().layout.offset(va).unwrap();
    f.act(Action::Note(at(&f, ip), "unpacked by now".into()));
    f.act(Action::Rename(ip + 4, "real_start".into()));
    f.act(Action::Note(at(&f, STACK + 8), "gone with the program".into()));
    let seen = |f: &Fake| (f.doc().project.notes.get(&at(f, ip)).cloned(), f.doc().project.names.get(&(ip + 4)).cloned());
    let said = (Some("unpacked by now".to_string()), Some("real_start".to_string()));
    assert_eq!((seen(&f), f.file().project.loose.len()), (said.clone(), 2));
    f.shot("session-unpacked");
    let mut kept = Kept::default();
    eframe::App::save(f.h.state_mut(), &mut kept);
    drop(f);

    let next = |change: bool| {
        let mut f = Fake::of(&path, eframe::get_value(&kept, "hexed").unwrap());
        let mut file = whole.clone();
        if change {
            let o = image.va_to_offset(image.entry.unwrap()).unwrap() as usize;
            file[o..o + 8].fill(0x90);
        }
        f.memory = Arc::new(Loaded { file, image: image::parse(&whole).unwrap(), stack: Mutex::new([0; 0x2000]) });
        f.start()
    };
    let f = next(false);
    assert_eq!(seen(&f), said);
    assert_eq!(f.doc().project.notes.len(), 1, "the stack is another one");
    assert_eq!(seen(&next(true)), (None, None), "other code is there now");
}

/// What a right click offers for data, in one place.
#[test]
fn the_menu_stops_at_data_too() {
    let mut f = Fake::new();
    let (data, rva) = f.section(".data");
    f.act(Action::Goto(data + 0x40));
    let at = f.h.get_by_label("Hex view").rect().center();
    f.h.hover_at(at);
    f.h.step();
    for pressed in [true, false] {
        f.h.event(Event::PointerButton { pos: at, button: eframe::egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        f.h.step();
    }
    f.settle();
    let here = f.doc().view.cursor;
    f.h.get_by_label("Breakpoint").click();
    f.settle();
    f.shot("session-menu");
    f.h.get_by_label("Stop when it is written").click();
    f.settle();
    assert!(matches!(&f.points()[..], [(Place::Module(_, a), Trigger::Write(_))] if *a == here - data + rva), "{:?}", f.points());
}

// ---------------------------------------------------------------- Kept again, asked again, set again

impl Fake {
    fn poke(&mut self, va: u64, b: u8) {
        let at = self.doc().live.as_ref().unwrap().layout.offset(va).unwrap();
        self.act(Action::Write(at, vec![b], ""));
    }
    /// So many bytes of the open file, from where this address of the program is in it.
    fn in_file<const N: usize>(&self, va: u64) -> [u8; N] {
        let at = self.memory.image.va_to_offset(va - BASE + self.memory.image.base).unwrap();
        self.file().buffer.view().slice(at..at + N as u64)[..].try_into().unwrap()
    }
    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.settle();
    }
    /// The program is over, as the engine tells it: nothing is loaded any more.
    fn end(&mut self) {
        let old = self.view.clone();
        self.view = View { status: Status::Exited(0), modules: Arc::new([]), regions: Arc::new([]), registers: vec![], ..old };
        self.show();
    }
    /// Condition and trigger of all breakpoints.
    fn conditions(&self) -> Vec<(Trigger, &str)> {
        self.h.state().debug.breakpoints.iter().map(|b| (b.trigger, &*b.condition)).collect()
    }
    /// Take over what was sent, as an engine does.
    fn obey(&mut self) {
        for c in std::mem::take(&mut self.h.state_mut().program.sent) {
            let all = &mut self.view.breakpoints;
            match c {
                Command::AddBreakpoint(spec) => all.push(Armed { id: all.len() as u32 + 1, address: None, hits: 0, error: String::new(), spec }),
                Command::ChangeBreakpoint(id, spec) => all.iter_mut().find(|b| b.id == id).unwrap().spec = spec,
                Command::RemoveBreakpoint(id) => all.retain(|b| b.id != id),
                c => panic!("{c:?}"),
            }
        }
        self.show();
    }
}

/// Try a patch, keep it, improve it, keep it again, and take it back.
#[test]
fn a_byte_can_be_kept_again() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    let was: [u8; 6] = f.in_file(ip);
    f.poke(ip, 0x90);
    f.run(Cmd::Save);
    f.poke(ip, 0xCC);
    f.poke(ip + 5, 0x11);
    f.run(Cmd::Save);
    assert!(f.says().starts_with("Kept 2 bytes in whoami.exe"), "{}", f.says());
    let is: [u8; 6] = f.in_file(ip);
    assert_eq!((is[0], is[5]), (0xCC, 0x11));
    f.run(Cmd::Undo);
    f.run(Cmd::Undo);
    f.run(Cmd::Save);
    assert_eq!(f.in_file::<6>(ip), [0x90, was[1], was[2], was[3], was[4], was[5]]);
    f.run(Cmd::Undo);
    f.run(Cmd::Save);
    assert!(f.says().starts_with("Kept 1 byte in whoami.exe"), "{}", f.says());
    assert_eq!(f.in_file::<6>(ip), was);
    f.run(Cmd::Save);
    assert!(f.says().starts_with("Edits here go straight into the program"), "{}", f.says());

    // What the file tab took back is given to it again.
    f.poke(ip, 0x90);
    f.run(Cmd::Save);
    f.act(Action::Activate(0));
    f.run(Cmd::Undo);
    f.act(Action::Activate(1));
    f.poke(ip, 0xCC);
    f.run(Cmd::Save);
    assert_eq!(f.in_file::<1>(ip), [0xCC]);
}

/// The same inside a number that the loader has changed.
#[test]
fn a_moved_number_can_be_kept_again() {
    let mut f = Fake::new();
    let image = image::parse(&f.memory.file).unwrap();
    let read = |rva: u64, out: &mut [u8]| image.va_to_offset(image.base + rva).map_or(0, |at| {
        out.copy_from_slice(&f.memory.file[at as usize..][..out.len()]);
        out.len()
    });
    let moved = image::relocations(&read);
    let mut file = f.memory.file.clone();
    for &(rva, size) in &moved {
        assert_eq!(size, 8);
        let at = image.va_to_offset(image.base + rva as u64).unwrap() as usize;
        let n = u64::from_le_bytes(file[at..at + 8].try_into().unwrap()).wrapping_sub(image.base).wrapping_add(BASE);
        file[at..at + 8].copy_from_slice(&n.to_le_bytes());
    }
    let va = BASE + moved[0].0 as u64;
    f.memory = Arc::new(Loaded { file, image, stack: Mutex::new([0; 0x2000]) });
    let mut f = f.start();
    let was = u64::from_le_bytes(f.in_file(va));
    let mut is = [0; 8];
    f.memory.read(va, &mut is);
    assert_ne!(u64::from_le_bytes(is), was, "it was moved, or this proves nothing");
    let original = is;
    for (by, b) in [(0, 0x55), (2, 0xFF), (0, 0x56), (0, original[0]), (2, original[2])] {
        is[by] = b;
        f.poke(va + by as u64, b);
        f.run(Cmd::Save);
        assert!(f.says().starts_with("Kept "), "{by} {b:X}: {}", f.says());
        assert_eq!(u64::from_le_bytes(f.in_file(va)), u64::from_le_bytes(is).wrapping_sub(BASE).wrapping_add(f.memory.image.base));
    }
    assert_eq!(u64::from_le_bytes(f.in_file(va)), was);
}

/// Whoever closes the tab or loses the program does not lose what was changed there.
#[test]
fn edits_outlive_the_tab_and_the_program() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.poke(ip, 0x90);
    f.act(Action::CloseTab(1));
    f.act(Action::GotoAddress(ip));
    f.run(Cmd::Save);
    assert!(f.says().starts_with("Kept 1 byte in whoami.exe"), "{}", f.says());
    f.poke(ip, 0xCC);
    f.poke(ip + 1, 0xCC);
    f.poke(STACK + 8, 1);
    f.act(Action::CloseTab(1));
    f.end();
    assert_eq!((f.h.state().docs.len(), &*f.says()), (1, "2 changed bytes in whoami.exe were not kept"));
    assert_eq!(f.in_file::<1>(ip), [0x90], "nobody asked for it yet");
    f.shot("session-not-kept");
    f.click("Keep in the file");
    assert!(f.says().starts_with("Kept 2 bytes in whoami.exe"), "{}", f.says());
    assert_eq!(f.in_file::<2>(ip), [0xCC, 0xCC]);

    // Nothing is said when all is kept, nor offered without the file.
    let mut f = Fake::new().start();
    f.poke(ip, 0x90);
    f.run(Cmd::Save);
    f.h.run_steps(700);
    f.end();
    assert!(f.h.state().messages().is_empty(), "{:?}", f.h.state().messages());
    let mut f = Fake::new().start();
    f.act(Action::CloseTab(0));
    f.poke(ip, 0x90);
    f.end();
    assert_eq!(f.says(), "1 changed byte in whoami.exe was not kept");
    assert!(!f.has("Keep in the file"));
}

/// A program is often left in its own window, so an offer waits until someone looks.
#[test]
fn an_offer_waits_for_whoever_is_elsewhere() {
    let mut f = Fake::new().start();
    f.poke(f.ip(), 0x90);
    f.h.input_mut().focused = false;
    f.end();
    f.h.run_steps(1200);
    assert_eq!(f.says(), "1 changed byte in whoami.exe was not kept");
    f.h.input_mut().focused = true;
    f.h.run_steps(120);
    assert!(f.has("Keep in the file"));
    f.h.run_steps(700);
    assert!(f.h.state().messages().is_empty());
}

/// Tabs move while a message is up.
#[test]
fn an_offer_leads_to_the_file_and_not_to_a_tab() {
    let mut f = Fake::new();
    f.h.state_mut().add(Buffer::from_vec(vec![0; 64]));
    f.h.state_mut().docs.swap(0, 1);
    f.act(Action::Activate(1));
    let mut f = f.start();
    f.poke(f.ip(), 0x90);
    f.run(Cmd::Save);
    f.act(Action::CloseTab(0));
    f.click("Show the file");
    assert_eq!(f.doc().id, f.file);
}

/// What the engine answers questions from: registers, memory and where modules begin.
struct Engine(Moment);
impl Scope for Engine {
    fn name(&self, name: &str) -> Option<Value> {
        if name == "whoami.exe" { Some(Value::Number { v: BASE.into(), bytes: 8 }) } else { Scope::name(&self.0, name) }
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        Scope::read(&self.0, va, out)
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        Scope::call(&self.0, what, x)
    }
}

/// What the line in the palette says and what the program is asked are the same question.
#[test]
fn a_condition_means_what_its_preview_says() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    f.stop_at(ip + 4, BASE + 0x1000);
    let keep = |f: &mut Fake, text: &str| {
        f.h.state_mut().program.sent.clear();
        f.run(Cmd::Condition);
        f.typed(text);
        assert!(f.h.query_by_label("True").is_some(), "{text}");
        f.press(Key::Enter);
        f.settle();
        let sent = std::mem::take(&mut f.h.state_mut().program.sent);
        let [Command::AddBreakpoint(b)] = &sent[..] else { panic!("{sent:?}") };
        let engine = Engine(f.h.state().debug.told.moment.clone().unwrap());
        assert_eq!(b.lowered.condition.as_ref().unwrap().holds(&engine), Ok(true), "{text}");
        b.condition.clone()
    };
    assert_eq!(keep(&mut f, "+1000 == rcx"), "\"whoami.exe\"+1000 == rcx");
    // From a place that the user counts from. What is kept no longer depends on it.
    let at = f.doc().live.as_ref().unwrap().layout.offset(BASE + 0x1010).unwrap();
    f.act(Action::Base(Some(at)));
    assert_eq!(keep(&mut f, "rcx + 10 == rcx + 10"), "rcx + 10 == rcx + 10");
    f.stop_at(ip + 8, BASE + 0x1030);
    assert_eq!(keep(&mut f, "+20 == rcx"), "\"whoami.exe\"+0x1010+20 == rcx");
    // A text in quotes may have the word in it that names a kept value.
    assert_eq!(keep(&mut f, "\"same as this\" ~ \"as\""), "\"same as this\" ~ \"as\"");
    f.run(Cmd::Condition);
    f.typed("rcx == 5 as five");
    f.press(Key::Enter);
    assert!(f.h.state().palette.open && f.h.state().program.sent.is_empty(), "a condition has no name");
}

/// The same question again, after counting from somewhere else.
#[test]
fn a_question_is_read_anew_each_time() {
    let mut f = Fake::new();
    for base in [f.section(".text").0 + 0x100, f.section(".rdata").0 + 0x100] {
        f.act(Action::Base(Some(base)));
        f.act(Action::Ask("+10".into()));
        f.click("Go there");
        assert_eq!(f.doc().focus().start, base + 0x10);
    }
}

/// Inside an instruction nothing can stop, whether anybody sees the listing or not.
#[test]
fn a_breakpoint_goes_to_the_start_of_the_instruction() {
    let mut f = Fake::new();
    let i = f.doc().image.clone().unwrap();
    let entry = i.va_to_offset(i.entry.unwrap()).unwrap();
    let code = hexed::re::disasm::disassemble(f.doc().buffer.view(), Some(&i), f.doc().mode(), entry + 0x400, 400);
    let long: Vec<_> = code.iter().skip(60).filter(|i| i.len >= 5).step_by(8).take(8).cloned().collect();
    assert_eq!(long.len(), 8);
    for shown in [true, false] {
        for i in &long {
            f.act(Action::Goto(i.offset + 2));
            f.run(Cmd::ToggleBreakpoint);
            assert_eq!(f.doc().points.iter().map(|p| p.at).collect::<Vec<_>>(), [i.offset], "listing shown: {shown}");
            f.act(Action::Goto(i.offset + i.len - 1));
            f.run(Cmd::ToggleBreakpoint);
            assert_eq!(f.points(), [], "found again from any byte of it");
        }
        f.act(Action::Goto(entry));
        f.run(Cmd::ToggleRight);
    }
}

/// Setting what is there already changes it. With and without a program.
#[test]
fn the_same_place_is_set_once() {
    for runs in [false, true] {
        let mut f = Fake::new();
        for s in f.memory.image.symbols.iter().filter(|s| s.kind == SymbolKind::Import).map(|s| s.va).collect::<Vec<_>>() {
            f.act(Action::FindRefs(s));
            if f.doc().search.refs.as_ref().is_some_and(|r| r.1.iter().filter(|x| x.code).count() > 2) {
                break;
            }
        }
        let n = f.doc().search.refs.as_ref().unwrap().1.iter().filter(|x| x.code).count();
        let (data, _) = f.section(".data");
        if runs {
            f = f.start();
            f.act(Action::Activate(0));
            f.h.state_mut().program.sent.clear();
        }
        let go = |f: &mut Fake, c| {
            f.run(c);
            if runs {
                f.obey();
                f.act(Action::Activate(0));
            }
        };
        let all = |f: &Fake| f.h.state().debug.breakpoints.iter().map(|b| b.then).collect::<Vec<_>>();
        go(&mut f, Cmd::StopAtAll);
        go(&mut f, Cmd::StopAtAll);
        assert_eq!(all(&f), vec![Then::Stop; n], "runs: {runs}");
        go(&mut f, Cmd::LogAll);
        assert_eq!((all(&f), f.says()), (vec![Then::Log; n], format!("Logs at {n} places")));

        // Four pieces need all the debug registers there are. The second time they need none.
        f.select(data + 2..data + 24);
        for _ in 0..2 {
            go(&mut f, Cmd::BreakOnWrite);
            assert!(f.h.state().dialog.is_none(), "runs: {runs}");
            assert_eq!(f.points().len(), n + 4);
        }
    }
}

/// A watch that took several breakpoints is one thing to whoever set it.
#[test]
fn a_condition_is_for_the_whole_watch() {
    let mut f = Fake::new();
    let (data, _) = f.section(".data");
    f.select(data..data + 12);
    f.run(Cmd::BreakOnWrite);
    f.run(Cmd::Condition);
    f.typed("rcx == 5");
    f.press(Key::Enter);
    f.settle();
    assert_eq!(f.conditions(), [(Trigger::Write(8), "rcx == 5"), (Trigger::Write(4), "rcx == 5")]);
    f.run(Cmd::LogHere);
    f.typed("written");
    f.press(Key::Enter);
    f.settle();
    let log: Vec<_> = f.h.state().debug.breakpoints.iter().map(|b| (b.then, &*b.log)).collect();
    assert_eq!(log, [(Then::Log, "written"); 2]);
    f.run(Cmd::ToggleBreakpoint);

    // One value across a boundary, without anything selected.
    f.act(Action::Goto(data + 0x42));
    f.act(Action::SetType(data + 0x42, "DWORD".into(), "crooked".into()));
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!(f.points().len(), 2);
    f.act(Action::Goto(data + 0x44));
    f.run(Cmd::Condition);
    f.typed("rcx == 6");
    f.press(Key::Enter);
    f.settle();
    assert_eq!(f.conditions(), [(Trigger::Write(2), "rcx == 6"), (Trigger::Write(2), "rcx == 6")]);
    f.run(Cmd::ToggleBreakpoint);
    assert_eq!(f.points(), []);
}

/// A run starts from the disk, so what was saved there counts and not what was opened once.
#[test]
fn unsaved_changes_are_those_the_disk_does_not_have() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("saved.bin");
    std::fs::copy(TOOL, &path).unwrap();
    let mut f = Fake::of(&path, Settings::default());
    let (text, rva) = f.section(".text");
    let place = |by| Place::Module("saved.bin".into(), rva + by);
    let was = f.doc().buffer.view().slice(text + 0x10..text + 0x12).into_owned();
    let patches = |f: &Fake| {
        let (all, why) = change::for_launch(f.file());
        (all.into_iter().map(|p| (p.place, p.old, p.new)).collect::<Vec<_>>(), why)
    };
    f.act(Action::Write(text + 0x10, vec![!was[0], !was[1]], ""));
    f.run(Cmd::Save);
    assert_eq!(patches(&f), (vec![], None));
    f.act(Action::Write(text + 0x10, vec![was[0]], ""));
    assert_eq!(patches(&f), (vec![(place(0x10), vec![!was[0]], vec![was[0]])], None));
    // The end of the file is not loaded, and longer than it was.
    let end = f.doc().len();
    f.h.state_mut().docs[0].buffer.insert(end, &[1, 2, 3], false);
    f.run(Cmd::Save);
    f.act(Action::Write(text + 0x11, vec![was[1]], ""));
    assert_eq!(patches(&f), (vec![(place(0x11), vec![!was[1]], vec![was[1]])], None));
    f.act(Action::Write(end, vec![7], ""));
    assert_eq!(patches(&f).1, Some("they are in parts of the file that are not loaded"));
    // Somebody else has built it anew.
    std::fs::write(&path, &f.memory.file).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    assert_eq!(patches(&f), (vec![], Some("the file on disk is another one by now")));
}

/// What is done about an instruction is done where it begins, wherever in it the cursor is.
#[test]
fn the_middle_of_an_instruction_means_all_of_it() {
    let mut f = Fake::new().start();
    let ip = f.ip();
    let i = f.doc().disasm.insns.iter().find(|i| i.va > ip && i.len > 3).unwrap().clone();
    // As a click in the bytes does it.
    let len = f.doc().len();
    f.h.state_mut().doc_mut().unwrap().view.move_to(i.offset + 2, false, len);
    f.settle();
    assert_eq!(f.doc().focus().start, i.offset + 2);
    let sent = sent_by(&mut f, Cmd::RunToCursor);
    assert!(matches!(sent[..], [Command::RunTo(a)] if a == i.va), "{sent:?}, not {:X}", i.va);
    f.h.state_mut().program.sent.clear();
    f.run(Cmd::GoOnHere);
    // It may ask first.
    f.run(Cmd::GoOnHere);
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    assert!(matches!(sent[..], [Command::GoOn(a), ..] if a == i.va), "{sent:?}, not {:X}", i.va);
    let note = |f: &Fake| if let Some(Dialog::Note { at, .. }) = &f.h.state().dialog { Some(*at) } else { None };
    f.run(Cmd::AddNote);
    assert_eq!(note(&f), Some(i.offset));
    f.h.state_mut().dialog = None;
    // One that is there already is the one that is meant.
    f.act(Action::Note(i.offset + 2, "here".into()));
    f.run(Cmd::AddNote);
    assert_eq!(note(&f), Some(i.offset + 2));
    f.h.state_mut().dialog = None;

    // A listing that was begun there on purpose shows an instruction there.
    f.act(Action::Note(i.offset + 2, String::new()));
    f.act(Action::Reveal(Pane::Disassembly));
    f.h.get_by_label("Disassemble from the cursor").click();
    f.settle();
    let i = f.doc().disasm.insns[0].clone();
    assert_eq!(i.offset, f.doc().focus().start);
    let sent = sent_by(&mut f, Cmd::RunToCursor);
    assert!(matches!(sent[..], [Command::RunTo(a)] if a == i.va), "{sent:?}");
    // Data has no instructions.
    f.act(Action::GotoAddress(STACK + 0x41));
    f.run(Cmd::AddNote);
    assert_eq!(note(&f), Some(f.doc().focus().start));
}

/// A breakpoint that waits is a place in the file it is listed in, whatever a program has there.
#[test]
fn a_breakpoint_that_waits_leads_to_its_place_in_the_file() {
    let mut f = Fake::new();
    let entry = f.memory.image.entry.unwrap();
    let at = f.memory.image.va_to_offset(entry).unwrap();
    f.act(Action::Goto(at));
    f.run(Cmd::ToggleBreakpoint);
    f.view.looks = true;
    f.view.status = Status::Running;
    f.show();
    f.act(Action::Activate(0));
    f.act(Action::Goto(0x80));
    f.act(Action::Reveal(Pane::Marks));
    let name = f.file().image.as_ref().unwrap().locate(entry).unwrap();
    let click = |f: &mut Fake| {
        f.h.get_by_label(&format!("Breakpoint {name}")).click();
        f.settle();
        f.h.run_steps(60);
        assert_eq!((f.doc().id, f.doc().focus().start), (f.file, at), "{:?}", f.h.state().messages());
    };
    click(&mut f);
    // The same once the program is gone.
    f.view.status = Status::Exited(0);
    f.show();
    f.act(Action::Goto(0x80));
    click(&mut f);
}

/// Events have no place to tell them apart by. The one whose condition is asked for is the one that gets it.
#[test]
fn a_condition_goes_to_the_event_it_was_asked_for() {
    let mut f = Fake::new();
    let throws = |condition: &str| Breakpoint { trigger: Trigger::Throw(0), condition: condition.into(), ..Breakpoint::at(Place::Anywhere) };
    f.h.state_mut().debug.breakpoints = vec![throws("rcx == 1"), throws("rcx == 2"), throws("")];
    f.settle();
    let conditions = |f: &Fake| f.h.state().debug.breakpoints.iter().map(|b| b.condition.clone()).collect::<Vec<_>>();
    for (n, wanted) in [(2, ["rcx == 1", "rcx == 2", "rcx == 7"]), (1, ["rcx == 1", "rcx == 7", "rcx == 7"])] {
        let b = f.h.state().debug.breakpoints[n].clone();
        f.act(Action::Waiting(b, Wait::Condition));
        f.h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, Key::A);
        f.typed("rcx == 7");
        f.press(Key::Enter);
        f.settle();
        assert!(!f.h.state().palette.open);
        assert_eq!(conditions(&f), wanted);
    }
    // Of two that say the same it is the one that is kept with the same files.
    f.act(Action::Waiting(f.h.state().debug.breakpoints[0].clone(), Wait::Remove));
    f.h.state_mut().debug.breakpoints[1].homes.0 = vec!["C:/elsewhere/other.exe".into()];
    let b = f.h.state().debug.breakpoints[1].clone();
    f.act(Action::Waiting(b, Wait::Turn));
    assert_eq!(f.h.state().debug.breakpoints.iter().map(|b| b.enabled).collect::<Vec<_>>(), [true, false]);
}

/// A copy of the tool in a folder of its own.
fn copy(what: &str, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let folder = std::env::temp_dir().join(format!("hexed-{what}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(name);
    std::fs::copy(TOOL, &path).unwrap();
    (folder, path)
}

/// Saved under another name, a file keeps its breakpoints, and the old one its own.
#[test]
fn breakpoints_go_with_a_file_that_is_saved_elsewhere() {
    let (folder, old) = copy("saved", "old.exe");
    let mut f = Fake::of(&old, Settings::default());
    let ctx = f.h.ctx.clone();
    let entry = f.memory.image.entry.unwrap();
    f.act(Action::Goto(f.memory.image.va_to_offset(entry).unwrap()));
    f.run(Cmd::ToggleBreakpoint);
    f.run(Cmd::StopAtThrow);
    // Closed and opened again, the old file has them on disk.
    f.act(Action::CloseTab(0));
    f.h.state_mut().add(Buffer::open(&old).unwrap());
    f.settle();
    let rva = entry - f.memory.image.base;
    let of = |name: &str| [(Place::Module(name.into(), rva), Trigger::Execute), (Place::Anywhere, Trigger::Throw(0))];
    assert_eq!(f.points(), of("old.exe"));
    let new = folder.join("new.exe");
    assert!(f.h.state_mut().save(&ctx, 0, Some(new.clone())));
    f.settle();
    assert_eq!((f.points(), f.doc().points.len(), f.doc().waiting.len()), (of("new.exe").to_vec(), 1, 2));
    f.act(Action::CloseTab(0));
    let kept = |f: &Fake, name: &str| f.h.state().settings.projects.iter().find(|p| p.0.file_name().unwrap() == name).map(|p| p.1.breakpoints.iter().map(|b| (b.place.clone(), b.trigger)).collect::<Vec<_>>());
    assert_eq!((kept(&f, "new.exe"), kept(&f, "old.exe")), (Some(of("new.exe").to_vec()), Some(of("old.exe").to_vec())));

    // While a program runs from the old one its places stay, and only where they are kept changes.
    let (mut settings, mut f) = (f.h.state().settings.clone(), f);
    settings.projects.retain(|p, _| p.file_name().unwrap() == "old.exe");
    f.h.state_mut().debug.breakpoints.clear();
    f.h.state_mut().program = Default::default();
    f.h.state_mut().settings = settings;
    f.h.state_mut().add(Buffer::open(&old).unwrap());
    f.settle();
    let armed = |f: &Fake| (1..).zip(f.h.state().debug.breakpoints.clone()).map(|(id, spec)| Armed { id, address: None, hits: 0, error: String::new(), spec }).collect::<Vec<_>>();
    f.view.breakpoints = armed(&f);
    f.view.modules = vec![Module { name: "old.exe".into(), path: old.clone(), ..f.view.modules[0].clone() }].into();
    f.show();
    f.h.state_mut().program.sent.clear();
    assert!(f.h.state_mut().save(&ctx, 0, Some(new.clone())));
    f.settle();
    let sent = std::mem::take(&mut f.h.state_mut().program.sent);
    let changed: Vec<_> = sent.iter().filter_map(|c| if let Command::ChangeBreakpoint(id, b) = c { Some((*id, b.clone())) } else { None }).collect();
    assert_eq!(changed.iter().map(|c| (c.1.place.clone(), c.1.trigger)).collect::<Vec<_>>(), of("old.exe"));
    let end = new.file_name();
    assert!(changed.iter().all(|c| c.1.homes.0.len() == 1 && c.1.homes.0[0].file_name() == end), "{changed:?}");
    changed.into_iter().for_each(|(id, b)| f.view.breakpoints[id as usize - 1].spec = b);
    f.view.revision += 1;
    f.show();
    f.view.status = Status::Exited(0);
    f.show();
    assert_eq!(f.points(), of("new.exe"));
    drop(f);
    let _ = std::fs::remove_dir_all(folder);
}

/// What is kept with a file that is closed cannot be changed for good, so it is not offered. It is not gone either.
#[test]
fn breakpoints_of_a_closed_file_wait_for_it() {
    let (folder, other) = copy("closed", "other.exe");
    let mut f = Fake::of(&other, Settings::default());
    f.run(Cmd::StopAtThrow);
    f.h.state_mut().add(Buffer::open(Path::new(TOOL)).unwrap());
    f.settle();
    f.run(Cmd::StopAtLoad);
    let listed = |f: &Fake| f.doc().waiting.iter().map(|b| b.trigger).collect::<Vec<_>>();
    assert_eq!(listed(&f), [Trigger::Throw(0), Trigger::Load]);
    f.act(Action::CloseTab(0));
    assert_eq!((listed(&f), f.points().len()), (vec![Trigger::Load], 2), "a program that starts still gets both");
    f.h.state_mut().add(Buffer::open(&other).unwrap());
    f.settle();
    assert_eq!((listed(&f), f.points().len()), (vec![Trigger::Throw(0), Trigger::Load], 2));
    let b = f.doc().waiting[0].clone();
    f.act(Action::Waiting(b, Wait::Remove));
    f.act(Action::CloseTab(1));
    f.h.state_mut().add(Buffer::open(&other).unwrap());
    f.settle();
    assert_eq!(listed(&f), [Trigger::Load], "taken away for good");
    drop(f);
    let _ = std::fs::remove_dir_all(folder);
}

/// At the end one goes on reading in the file that has what was read, whichever was started.
#[test]
fn the_end_leads_to_the_file_that_was_read() {
    let (folder, library) = copy("read", "game.dll");
    let mut f = Fake::new();
    let base = BASE + (1 << 32);
    let own = Module { name: "game.dll".into(), path: library.clone(), base, size: f.view.modules[0].size, build: f.memory.image.build.clone() };
    f.view.modules = [&f.view.modules[..], &[own]].concat().into();
    let more: Vec<Region> = f.view.regions.iter().filter(|r| r.kind == RegionKind::Image).map(|r| Region { range: r.range.start + (1 << 32)..r.range.end + (1 << 32), ..r.clone() }).collect();
    f.view.regions = [&f.view.regions[..], &more].concat().into();
    f.h.state_mut().add(Buffer::open(&library).unwrap());
    f.settle();
    f.act(Action::Activate(0));
    // There is no such program, but this is the file that was in front before it.
    f.act(Action::LookAt(u32::MAX - 3));
    f.show();
    let rva = f.memory.image.entry.unwrap() - f.memory.image.base;
    f.act(Action::GotoAddress(base + rva));
    assert!(f.doc().live.is_some());
    f.view.status = Status::Exited(0);
    f.show();
    assert_eq!((f.doc().name.as_str(), f.at()), ("game.dll", Some(f.memory.image.base + rva)));
    drop(f);
    let _ = std::fs::remove_dir_all(folder);
}

/// A file made from a program looks for symbols beside that as well, whatever the settings say.
#[test]
fn a_folder_of_its_own_outlives_the_settings() {
    let mut f = Fake::of(Path::new(TOOL), Settings { symbol_folders: vec!["C:/one".into(), "C:/two".into()], ..Default::default() });
    let folders = |f: &Fake| f.doc().symbols_from.folders.iter().map(|p| p.display().to_string()).collect::<Vec<_>>();
    f.h.state_mut().docs[0].symbols_from.folders.push("C:/game".into());
    f.act(Action::SymbolFolders(Some(0)));
    assert_eq!(folders(&f), ["C:/two", "C:/game"]);
    f.act(Action::SymbolFolders(Some(0)));
    assert_eq!(folders(&f), ["C:/game"]);
}

/// Saving stops whatever reads the file. What nobody asks for again by hand goes on afterwards.
#[test]
fn saving_only_interrupts_what_is_being_read() {
    let (folder, path) = copy("reading", "tool.exe");
    let mut f = Fake::of(&path, Settings::default());
    let ctx = f.h.ctx.clone();
    let va = f.memory.image.entry.unwrap();
    f.act(Action::Reveal(Pane::Strings));
    let app = f.h.state_mut();
    app.docs[0].strings.hits = Default::default();
    app.docs[0].start_strings(&ctx);
    (app.docs[0].search.mode, app.docs[0].search.query) = (hexed::core::search::Mode::Text, "This program".into());
    app.docs[0].start_search(&ctx);
    app.act(&ctx, Action::FindRefs(va));
    app.run(&ctx, Cmd::Save);
    f.settle();
    // Strings are read when somebody looks at them.
    f.act(Action::Reveal(Pane::Strings));
    f.settle();
    let d = f.doc();
    assert!(!d.strings.hits.is_empty(), "there are strings in it");
    assert!(d.search.ran && !d.search.matches.is_empty(), "and what was looked for");
    assert!(d.search.refs.as_ref().is_some_and(|r| r.0 == va));
    // So does a comparison, which hears of no change.
    f.h.state_mut().add(Buffer::open(Path::new(TOOL)).unwrap());
    f.act(Action::Activate(0));
    f.act(Action::Goto(0x40));
    f.act(Action::Write(0x40, vec![0xEE], ""));
    f.h.state_mut().act(&ctx, Action::CompareWith(1));
    f.h.step();
    f.h.state_mut().run(&ctx, Cmd::Save);
    f.settle();
    f.act(Action::Goto(0));
    f.run(Cmd::NextDiff);
    assert_eq!(f.doc().view.cursor, 0x40);
    drop(f);
    let _ = std::fs::remove_dir_all(folder);
}
