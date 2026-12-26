//! hexed's window with a program that is only looked at: what can be done with it, what cannot and says so, and
//! that nothing of the user's is lost by it. PNGs go to `shots/know-look-*.png`.
mod service;
mod window;
use hexed::{
    ai::{Kind as Tongue, permit::{Preset, Rules}},
    dbg::{Breakpoint, Command, Module, Place, Process, Region, RegionKind, Status, Then, Trigger, View as State},
    re::image::Arch,
    ui::{assistant::Config, classes::Act, debug::{Origin as Begun, StandIn}},
};
use serde_json::json;
use service::{Say, Service};
use std::path::Path;
use window::{game::*, *};

const NEEDS: &str = "This needs the debugger. Debug it first";
/// No program has such a number, so nothing real is ever attached to from here.
const NOBODY: u32 = u32::MAX - 3;

fn only_looks(v: &mut State) {
    (v.status, v.looks, v.stop, v.pid) = (Status::Running, true, 0, NOBODY);
    (v.registers, v.frames) = (vec![], vec![]);
    v.threads[0].ip = CODE + 0x40;
}

/// The program of `window::game`, looked at from the first moment on.
fn looked() -> (H, Arc<Fake>) {
    let (mut h, memory) = with(only_looks);
    h.state_mut().debug.state.origin = Some(Begun::Look(NOBODY));
    settle(&mut h, 10);
    (h, memory)
}

/// Go on with another view of the program.
fn change(h: &mut H, f: impl FnOnce(&mut State)) {
    let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
    let mut v = (*s.view).clone();
    v.revision += 1;
    f(&mut v);
    s.view = v.into();
    settle(h, 3);
}

fn act(h: &mut H, a: Action) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, a);
    settle(h, 3);
}
fn run(h: &mut H, c: Cmd) {
    act(h, Action::Run(c));
}
/// What was said since the last time.
fn said(h: &mut H) -> Vec<String> {
    let all = h.state().messages().into_iter().map(String::from).collect();
    // Messages leave after some seconds.
    for _ in 0..600 {
        h.step();
    }
    assert!(h.state().messages().is_empty(), "{:?}", h.state().messages());
    all
}
/// Everything that is written on screen.
fn painted(h: &H) -> String {
    fn walk(s: &egui::Shape, clip: Rect, out: &mut String) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            egui::Shape::Text(t) if clip.contains(t.visual_bounding_rect().center()) => *out += &format!("{}\n", t.galley.text()),
            _ => {}
        }
    }
    let mut out = String::new();
    h.output().shapes.iter().for_each(|s| walk(&s.shape, s.clip_rect, &mut out));
    out
}
fn sent(h: &mut H) -> Vec<Command> {
    std::mem::take(&mut h.state_mut().program.sent)
}
fn point(name: &str, rva: u64) -> Breakpoint {
    Breakpoint::at(Place::Module(name.into(), rva))
}

/// What the settings would have on disk.
#[derive(Default)]
struct Disk(std::collections::HashMap<String, String>);
impl eframe::Storage for Disk {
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

fn processes() -> Vec<Process> {
    let one = |pid, name: &str, title: &str| Process { pid, name: name.into(), path: format!("C:/samples/{name}").into(), title: title.into(), arch: Arch::X64 };
    vec![one(NOBODY, "game.exe", "The game"), one(NOBODY - 4, "notepad.exe", "Notes.txt - Notepad"), one(NOBODY - 8, "server.exe", "")]
}

// ---------------------------------------------------------------- Beginning and ending

#[test]
fn the_dialog_offers_both_ways() {
    let mut h = blank([1000.0, 760.0]);
    h.state_mut().debug.list_from(processes);
    let ask = |h: &mut H| {
        run(h, Cmd::DebugAttach);
        settle(h, 40);
        typed(h, "game");
    };
    ask(&mut h);
    let (first, other) = (h.get_by_label("Debug it").rect(), h.get_by_label("Look at it").rect());
    assert!(first.left() > other.right(), "the first choice is on the right: {first} {other}");
    // What each of them does is said once, above.
    h.hover_at(other.center());
    settle(&mut h, 60);
    assert_eq!(h.query_all_by_label_contains("not notice a debugger").count(), 1);
    shot(&mut h, "look-dialog");

    // Enter is the first choice.
    press(&mut h, Key::Enter);
    assert!(matches!(h.state().debug.state.origin, Some(Begun::Attach(NOBODY))), "{:?}", h.state().debug.state.origin);
    ask(&mut h);
    click(&mut h, "Look at it");
    assert!(matches!(h.state().debug.state.origin, Some(Begun::Look(NOBODY))) && h.state().debug.start.is_none());
    let start = Instant::now();
    while !matches!(h.state().debug.view().unwrap().status, Status::Failed(_)) {
        assert!(start.elapsed().as_secs() < 20, "{:?}", h.state().debug.view());
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    settle(&mut h, 40);
    let all = painted(&h);
    assert!(all.contains("Could not look at it") && all.contains("This program is not running any more"), "{all}");
    shot(&mut h, "look-failed");
}

#[test]
fn nothing_claims_that_it_is_debugged() {
    let (mut h, _) = looked();
    assert!(doc(&h).live.is_some(), "its memory is shown");
    settle(&mut h, 60);
    assert!(h.query_by_label_contains("Looking at game.exe").is_some());
    for label in ["Pause", "Continue", "Step into", "Step over", "Step out", "Restart", "Detach", "Stop"] {
        assert!(h.query_by_label(label).is_none(), "{label} is offered");
    }
    shot(&mut h, "look-window");
    // What only the debugger knows is not there at all, and whoever asks for it hears why.
    for v in [View::Registers, View::Variables, View::Stack, View::Calls, View::Breakpoints, View::Log] {
        h.state_mut().panes.reveal(v);
        settle(&mut h, 40);
        assert!(h.state().panes.rect(v.id()).is_none(), "{v:?} is drawn");
        act(&mut h, Action::Reveal(v));
        assert_eq!(h.state().messages(), [NEEDS], "{v:?}");
        said(&mut h);
    }
    shot(&mut h, "look-without");
    // A thread leads to where it began, and is not chosen.
    h.state_mut().panes.reveal(View::Threads);
    settle(&mut h, 40);
    shot(&mut h, "look-threads");
    let row = h.get_by_label("Thread 1").rect();
    click_at(&mut h, pos2(row.left() + 40.0, row.center().y), PointerButton::Primary);
    let d = h.state().doc().unwrap();
    assert_eq!(d.va(d.view.cursor), Some(CODE + 0x40));
    assert!(sent(&mut h).is_empty());

    // Its end is that of the look, whichever key was pressed.
    click(&mut h, "Stop looking");
    assert!(matches!(sent(&mut h)[..], [Command::Detach]));
    run(&mut h, Cmd::DebugStop);
    assert!(matches!(sent(&mut h)[..], [Command::Detach]), "it is never ended");
    change(&mut h, |v| v.status = Status::Detached);
    settle(&mut h, 40);
    assert!(h.query_by_label_contains("No longer looking. The program runs on by itself").is_some());
    assert!(h.state().docs.is_empty(), "its memory cannot be read any more");
    shot(&mut h, "look-over");
}

#[test]
fn what_needs_the_debugger_offers_it() {
    let (mut h, _) = looked();
    let all = [Cmd::DebugRun, Cmd::DebugPause, Cmd::StepInto, Cmd::StepOver, Cmd::StepOut, Cmd::RunToCursor, Cmd::RunUntil, Cmd::ToggleBreakpoint, Cmd::BreakOnWrite, Cmd::BreakOnUse, Cmd::Condition, Cmd::LogHere, Cmd::Record, Cmd::Learn, Cmd::NewRound, Cmd::FlipBranch, Cmd::Skip, Cmd::Hold, Cmd::GoOnHere, Cmd::ShowNext, Cmd::WhyStopped, Cmd::StopAtThrow, Cmd::StopAtLoad, Cmd::StopAtThread, Cmd::StopAtText];
    for c in all {
        run(&mut h, c);
        assert_eq!(h.state().messages(), [NEEDS], "{c:?}");
        assert!(h.state().debug.start.is_none() && sent(&mut h).is_empty() && h.state().debug.breakpoints.is_empty(), "{c:?}");
    }
    // Whoever has no way to say anything is heard all the same.
    said(&mut h);
    for a in [Command::Pause, Command::Continue, Command::Hold(1, true), Command::SetRegister("rax".into(), 1), Command::AddBreakpoint(point("game.exe", 0x1000))] {
        act(&mut h, Action::Debug(a));
        assert_eq!((said(&mut h), sent(&mut h).len()), (vec![NEEDS.to_string()], 0));
    }
    act(&mut h, Action::Stop { places: vec![(Place::Address(HEAP), Trigger::Write(4))], then: Then::Stop });
    settle(&mut h, 30);
    assert!(h.state().debug.breakpoints.is_empty());
    shot(&mut h, "look-needs");
    // The button stands on the message, whose ground is another one in every theme.
    let theme = h.state().settings.theme.clone();
    for w in hexed::ui::themes::ALL {
        h.state_mut().settings.theme = w.spec().key.into();
        act(&mut h, Action::Debug(Command::Pause));
        settle(&mut h, 30);
        shot(&mut h, &format!("look-needs-{}", w.spec().key));
    }
    h.state_mut().settings.theme = theme;
    settle(&mut h, 10);

    // It is offered with the message. There is nobody to attach to here, so it is looked at as before.
    let revision = doc(&h).revision;
    // The bar has the same button, so this is the lower one.
    let of_message = h.get_all_by_label("Debug it").max_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap();
    assert!(of_message.rect().top() > 400.0);
    of_message.click();
    settle(&mut h, 2);
    let start = Instant::now();
    while !h.state().messages().iter().any(|m| m.starts_with("Could not attach. ")) {
        assert!(start.elapsed().as_secs() < 20, "{:?}", h.state().messages());
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    assert!(h.state().debug.looks() && matches!(h.state().debug.state.origin, Some(Begun::Look(NOBODY))));
    assert!(doc(&h).live.is_some() && doc(&h).revision == revision);
}

/// The debugger's views that can be shown come and go together, and the palette says why the others cannot.
#[test]
fn only_what_can_be_seen_is_shown_and_put_away() {
    let (mut h, _) = looked();
    // Its layout is what a debugged program would have, registers and all.
    let open = |h: &H| [View::Registers, View::Stack, View::Threads, View::Modules, View::Memory].map(|v| h.state().panes.is_open(v));
    run(&mut h, Cmd::FocusDebugPanel);
    let there = open(&h);
    assert!(there[2..].contains(&true) && h.state().messages().is_empty(), "{there:?}");
    run(&mut h, Cmd::ToggleDebugPanel);
    assert_eq!((&open(&h)[..2], &open(&h)[2..]), (&there[..2], &[false; 3][..]), "what cannot be seen stays as it was");
    run(&mut h, Cmd::ToggleDebugPanel);
    assert_eq!(open(&h), there);

    run(&mut h, Cmd::Palette);
    typed(&mut h, "registers");
    settle(&mut h, 10);
    shot(&mut h, "look-palette");
    press(&mut h, Key::Enter);
    settle(&mut h, 3);
    let said = said(&mut h);
    assert!(said.len() == 1 && said[0].to_lowercase().contains("needs the debugger"), "{said:?}");
    h.set_size(vec2(760.0, 560.0));
    settle(&mut h, 30);
    shot(&mut h, "look-small");
}

/// What the keys start is the file in front, unless that is part of the program that is looked at.
#[test]
fn another_file_can_still_be_started() {
    let (mut h, _) = looked();
    let keys = [Key::F5, Key::F10, Key::F11];
    for k in keys {
        press(&mut h, k);
        assert_eq!((said(&mut h), h.state().debug.start.is_some()), (vec![NEEDS.to_string()], false), "its memory, {k:?}");
    }
    h.state_mut().add(own());
    settle(&mut h, 20);
    for k in keys {
        press(&mut h, k);
        settle(&mut h, 20);
        assert!(h.state().debug.start.is_some() && h.state().messages().is_empty(), "{k:?}: {:?}", h.state().messages());
        press(&mut h, Key::Escape);
        settle(&mut h, 20);
        assert!(h.state().debug.start.is_none() && h.state().debug.looks());
    }
    // The same file as a module of that program.
    let path = h.state().doc().unwrap().buffer.path.clone().unwrap();
    change(&mut h, |v| v.modules = v.modules.iter().cloned().chain([Module { name: path.file_name().unwrap().to_string_lossy().into_owned(), path: path.clone(), base: 0x7FF0_0000_0000, size: 0x100000, build: None }]).collect());
    for k in keys {
        press(&mut h, k);
        assert_eq!((said(&mut h), h.state().debug.start.is_some()), (vec![NEEDS.to_string()], false), "its library, {k:?}");
    }
    assert!(sent(&mut h).is_empty());
}

// ---------------------------------------------------------------- What stays

#[test]
fn breakpoints_are_not_touched() {
    let mut h = blank([1100.0, 860.0]);
    // Two files, of which the first was started before.
    let path = std::env::current_exe().unwrap();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    h.state_mut().add(own());
    settle(&mut h, 20);
    let anywhere = Breakpoint { condition: "eax == 1".into(), ..Breakpoint::at(Place::Path("[plugin.dll+10]".into())) };
    let quiet = Breakpoint { quiet: true, ..point("game.exe", 0x1010) };
    let before = vec![point("game.exe", 0x1000), Breakpoint { trigger: Trigger::Write(4), enabled: false, ..point("game.exe", 0x3010) }, anywhere, point(&name, 0x1234), quiet];
    let keep = |h: &mut H| {
        eframe::App::save(h.state_mut(), &mut Disk::default());
        h.state().settings.projects.get(&path).map(|p| p.breakpoints.clone()).unwrap_or_default()
    };
    h.state_mut().debug.state.origin = Some(Begun::Launch(hexed::dbg::Launch { program: path.clone(), ..Default::default() }));
    h.state_mut().debug.breakpoints = before;
    settle(&mut h, 20);
    // By now hexed has noted the line of the one in its own file.
    let before = h.state().debug.breakpoints.clone();
    let kept = keep(&mut h);
    assert_eq!(kept, before[..4], "all go with the program that was started, but none of hexed's own");

    // Now another one is looked at. No number belongs to anybody, so that fails, which changes nothing either.
    act(&mut h, Action::LookAt(NOBODY));
    let (other, memory) = with(only_looks);
    let view = other.state().debug.view().unwrap();
    h.state_mut().debug.session = None;
    h.state_mut().debug.state.stand_in = Some(StandIn::new((*view).clone(), Some(memory)));
    settle(&mut h, 20);
    assert!(h.state().debug.looks() && h.state().doc().unwrap().live.is_some());
    assert_eq!((keep(&mut h), &h.state().debug.breakpoints), (kept.clone(), &before));

    // They are drawn where they will be, as something that waits, and no key takes them away.
    let d = h.state().doc().unwrap();
    let marks: Vec<_> = d.points.iter().map(|p| (d.va(p.at).unwrap(), p.on)).collect();
    assert_eq!(marks, [(CODE, false), (DATA + 0x10, false)]);
    act(&mut h, Action::GotoAddress(CODE));
    for c in [Cmd::ToggleBreakpoint, Cmd::LogHere, Cmd::Condition] {
        run(&mut h, c);
        assert_eq!(said(&mut h), [NEEDS], "{c:?}");
    }
    // Marks lists them, and there they can be changed, since nothing of the program is touched by that.
    act(&mut h, Action::Reveal(View::Marks));
    settle(&mut h, 40);
    shot(&mut h, "look-marks");
    h.get_by_label("Nothing stops a program that is only looked at.");
    ["140001000", "140003010", "[plugin.dll+10]"].iter().for_each(|l| assert!(h.query_all_by_label(&format!("Breakpoint {l}")).count() > 0, "{l}"));
    assert_eq!((keep(&mut h), &h.state().debug.breakpoints), (kept.clone(), &before));
    click(&mut h, "Enable [plugin.dll+10]");
    assert!(!h.state().debug.breakpoints[2].enabled && h.query_by_label("Condition…").is_none());
    click(&mut h, "Enable [plugin.dll+10]");
    assert!(sent(&mut h).is_empty() && said(&mut h).is_empty());
    assert_eq!((keep(&mut h), &h.state().debug.breakpoints), (kept.clone(), &before));

    // A file that has nothing to do with this program is as it is without one.
    let at = h.state().docs.iter().position(|d| d.buffer.path.as_ref() == Some(&path)).unwrap();
    act(&mut h, Action::Activate(at));
    let code = h.state().docs[at].image.as_ref().unwrap().sections.iter().find(|s| s.exec).unwrap().va;
    let to = h.state().docs[at].image.as_ref().unwrap().va_to_offset(code + 0x40).unwrap();
    act(&mut h, Action::Goto(to));
    run(&mut h, Cmd::ToggleBreakpoint);
    assert_eq!(h.state().debug.breakpoints.len(), 6, "{:?}", h.state().messages());
    run(&mut h, Cmd::ToggleBreakpoint);
    assert_eq!((sent(&mut h).len(), &h.state().debug.breakpoints), (0, &before));

    // Afterwards, however it ends.
    for status in [Status::Exited(3), Status::Detached] {
        change(&mut h, |v| v.status = status);
        assert_eq!((keep(&mut h), &h.state().debug.breakpoints), (kept.clone(), &before));
        change(&mut h, |v| v.status = Status::Running);
    }
    run(&mut h, Cmd::DebugStop);
    change(&mut h, |v| v.status = Status::Detached);
    run(&mut h, Cmd::DebugStop);
    settle(&mut h, 60);
    assert!(h.state().debug.view().is_none());
    assert_eq!((keep(&mut h), &h.state().debug.breakpoints), (kept, &before));
}

/// In a busy program some memory comes and goes every second.
#[test]
fn nothing_is_put_together_for_nothing() {
    let (mut h, memory) = looked();
    settle(&mut h, 60);
    act(&mut h, Action::GotoAddress(HEAP + 0x100));
    let state = |h: &H| (doc(h).revision, doc(h).buffer.generation, doc(h).view.cursor, doc(h).id);
    let before = state(&h);
    for i in 0..5u64 {
        change(&mut h, |v| {
            let more = Region { range: 0x5_0000_0000 + i * 0x1_0000..0x5_0000_2000 + i * 0x1_0000, kind: RegionKind::Private, read: true, write: true, exec: false, guard: false };
            v.regions = v.regions.iter().filter(|r| r.range.start < 0x5_0000_0000 || r.range.start > 0x6_0000_0000).cloned().chain([more]).collect();
            Arc::get_mut(&mut v.regions).unwrap().sort_by_key(|r| r.range.start);
        });
        assert_eq!(state(&h), before);
    }
    // What is new is there as soon as somebody wants to go to it.
    memory.0.lock().unwrap().insert(0x5_0004_0000, vec![7; 0x2000]);
    act(&mut h, Action::GotoAddress(0x5_0004_0010));
    let d = doc(&h);
    assert_eq!((d.va(d.view.cursor), d.buffer.view().byte(d.view.cursor)), (Some(0x5_0004_0010), Some(7)));
    // A new library is worth the work, and one stays where one was.
    let library = Module { name: "late.dll".into(), path: "C:/samples/late.dll".into(), base: 0x7_0000_0000, size: 0x1000, build: None };
    let was = doc(&h).buffer.generation;
    change(&mut h, |v| v.modules = v.modules.iter().cloned().chain([library]).collect());
    let d = doc(&h);
    assert!(d.buffer.generation != was);
    assert_eq!(d.va(d.view.cursor), Some(0x5_0004_0010));

    // Values are looked at again now and then, and nothing else asks for a frame.
    // The picture in the background comes to rest first.
    for _ in 0..1500 {
        h.step();
    }
    for _ in 0..10 {
        h.step();
        let wait = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
        assert!(wait >= Duration::from_millis(100), "{wait:?} {:?}", h.ctx.repaint_causes());
    }
}

#[test]
fn what_is_typed_goes_into_the_program_if_windows_lets_it() {
    let (mut h, _) = looked();
    act(&mut h, Action::GotoAddress(HEAP + 0x118));
    let at = doc(&h).view.cursor;
    doc_mut(&mut h).buffer.replace(at, 1, &[0x63], false);
    settle(&mut h, 3);
    assert!(matches!(&sent(&mut h)[..], [Command::Write(a, b)] if *a == HEAP + 0x118 && b[..] == [0x63]));
    assert!(h.state().messages().is_empty());

    change(&mut h, |v| v.readonly = true);
    settle(&mut h, 30);
    assert!(h.query_by_label_contains("Windows does not let hexed write to it").is_some());
    shot(&mut h, "look-readonly");
    doc_mut(&mut h).buffer.replace(at + 1, 1, &[0x64], false);
    settle(&mut h, 3);
    assert_eq!((sent(&mut h).len(), doc(&h).buffer.view().byte(at + 1)), (0, Some(0)), "the bytes of the program are shown again");
    assert_eq!(said(&mut h), ["Windows does not let hexed write there"]);
    act(&mut h, Action::Debug(Command::Write(HEAP, vec![1])));
    assert_eq!((sent(&mut h).len(), said(&mut h)), (0, vec!["Windows does not let hexed write there".to_string()]));
}

/// The palette, the title and Discord.
#[test]
fn its_names_are_right_everywhere() {
    let (mut h, _) = looked();
    run(&mut h, Cmd::Palette);
    typed(&mut h, "debug:");
    settle(&mut h, 20);
    assert!(h.query_all_by_label_contains("Debug: stop looking").next().is_some());
    assert!(h.query_all_by_label_contains("Debug: detach").next().is_none() && h.query_all_by_label_contains("Debug: stop looking").count() == 1);
    shot(&mut h, "look-palette");
}

/// What is said and asked about the program before it is debugged.
#[test]
fn the_assistant_knows_the_difference() {
    let says = vec![
        Say::Do("", vec![("threads", json!({})), ("registers", json!({})), ("pause", json!({})), ("stop_program", json!({})), ("breakpoints", json!({}))]),
        Say::Do("", vec![("set_breakpoint", json!({"at": "0x140001000"})), ("read_memory", json!({"at": "0x21B60A40100", "count": 16})), ("write_memory", json!({"at": "0x21B60A40108", "bytes": "07"})), ("wait_for_stop", json!({}))]),
        Say::Do("", vec![("show_view", json!({"view": "registers"})), ("show_view", json!({"view": "modules"}))]),
        Say::Do("", vec![("detach", json!({}))]),
        Say::Text("Done."),
    ];
    let s = Service::new(says);
    let (mut h, _) = looked();
    h.state_mut().debug.breakpoints = vec![point("game.exe", 0x1000)];
    let one = hexed::ai::Service { name: "Test".into(), kind: Tongue::Chat, url: s.url.clone(), model: "test-1".into(), ..Default::default() };
    h.state_mut().assistant.config = Config { services: vec![one], rules: Rules::from(Preset::Everything), ..Default::default() };
    run(&mut h, Cmd::Assistant);
    settle(&mut h, 20);
    typed(&mut h, "What does it do?");
    h.key_press(Key::Enter);
    let start = Instant::now();
    h.run_steps(3);
    while h.state().assistant.busy() {
        assert!(start.elapsed().as_secs() < 60, "{:#?}", s.results());
        if h.state().program.sent.iter().any(|c| matches!(c, Command::Detach)) && h.state().debug.looks() {
            change(&mut h, |v| v.status = Status::Detached);
        }
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    let r = s.results();
    println!("{r:#?}");
    let asked = s.asked.lock().unwrap()[0]["messages"].to_string();
    assert!(asked.contains("It is not debugged, so it cannot be paused"), "{asked}");
    let only = format!("The program is only looked at, not debugged. Use `attach` with process {NOBODY} first");
    assert!(r[0].contains("where it began") && r[0].contains("Main thread"), "{}", r[0]);
    assert!([1, 2, 5, 8].iter().all(|&i| r[i].contains(&only)), "{r:#?}");
    assert!(r[3].contains("`detach` stops looking"), "{}", r[3]);
    assert!(r[4].contains("None of them does anything"), "{}", r[4]);
    // It opens no more than people can.
    assert!(r[9].contains(NEEDS) && !r[10].contains(NEEDS), "{r:#?}");
    assert!(h.state().panes.is_open(View::Modules));
    assert!(r[6].contains("01 40 00") || r[6].contains("31 00 40"), "{}", r[6]);
    let done = sent(&mut h);
    assert!(matches!(&done[..], [Command::Write(a, b), Command::Detach] if *a == HEAP + 0x108 && b[..] == [7]), "{done:?}");
    assert_eq!(h.state().debug.breakpoints, [point("game.exe", 0x1000)]);
}

/// Classes and their objects show what a program that runs has.
#[test]
fn classes_are_shown_while_looking() {
    let (mut h, memory) = looked();
    act(&mut h, Action::Class(Act::Append { doc: None, text: "struct Player {\n    void *vtable;\n    int id;\n    float speed;\n    int unknown_10[2];\n    int health;\n};".into() }));
    act(&mut h, Action::Class(Act::Open { at: format!("{:X}", HEAP + 0x100), ty: "Player".into() }));
    run(&mut h, Cmd::Classes);
    settle(&mut h, 40);
    assert!(h.query_all_by_label_contains("health").next().is_some());
    memory.put(HEAP + 0x118, &77u32.to_le_bytes());
    let start = Instant::now();
    while h.query_all_by_label_contains("77").next().is_none() {
        assert!(start.elapsed().as_secs() < 20, "the new value never came");
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    shot(&mut h, "look-classes");
    assert!(h.state().settings.projects.contains_key(Path::new("C:/samples/game.exe")));
}
