//! Classes over the memory of a program that is made by hand: where a change of them goes, and who sees it.
//! PNGs go to `shots/know-classes-*.png`.
mod dll;
mod window;
use hexed::{
    dbg::{Armed, Breakpoint, Command, Module, Place, Reason, Status, Then, Trigger, View as State},
    re::know::{Object, Project},
    ui::{classes::{self, Act, Home, draw, model::Key as Row}, debug::StandIn},
};
use egui_kittest::kittest::NodeT;
use std::path::{Path, PathBuf};
use window::{game::*, *};

const PLAYER: &str = "struct Player {\n    int64_t table;\n    int id;\n    float speed;\n    int64_t unknown;\n    int health;\n};";

/// As its file would be kept, which there is none of here.
fn kept(h: &H) -> Project {
    h.state().settings.projects.get(Path::new("C:/samples/game.exe")).cloned().unwrap_or_default()
}

fn act(h: &mut H, a: Act) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Class(a));
}

fn append(text: &str) -> Act {
    Act::Append { doc: None, text: text.into() }
}

/// Go on with another view of the program.
fn change(h: &mut H, f: impl FnOnce(&mut State)) {
    let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
    let mut v = (*s.view).clone();
    v.revision += 1;
    f(&mut v);
    s.view = v.into();
}

fn size(h: &H, name: &str) -> Option<u32> {
    doc(h).know.types.get(name).map(|d| d.size)
}

/// A program with one more module, whose file is open.
fn with_library(h: &mut H) -> PathBuf {
    let library = dll::Dll::new("own.dll", 2, 0x7FF0_0000_0000);
    let folder = std::env::temp_dir().join(format!("hexed-classes-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("own.dll");
    std::fs::write(&path, &library.file).unwrap();
    let module = Module { path: path.clone(), ..library.module() };
    change(h, |v| v.modules = v.modules.iter().cloned().chain([module]).collect());
    h.state_mut().add(Buffer::open(&path).unwrap());
    settle(h, 10);
    folder
}

#[test]
fn a_change_goes_where_the_program_keeps_it() {
    let (mut h, _) = program();
    let folder = with_library(&mut h);
    assert_eq!((h.state().active, h.state().docs.len()), (1, 2), "the file of the library is in front");
    let memory = doc(&h).id;
    assert_eq!(classes::subject(h.state()), Some(memory));
    assert_eq!(classes::home(h.state(), memory), Some(Home::File("C:/samples/game.exe".into())));
    act(&mut h, Act::Open { at: format!("{:X}", DATA + 0x10), ty: String::new() });
    act(&mut h, append(PLAYER));
    let made = kept(&h);
    assert!(made.source.contains("int health;"), "{}", made.source);
    assert_eq!(made.objects, [Object { at: "\"game.exe\"+0x3010".into(), ..Default::default() }], "written so that it is found again");
    // Neither its bytes nor what is known of it are another's.
    let file = &h.state().docs[1];
    assert!(file.project.is_empty() && !file.buffer.dirty(), "{:?}", file.project);
    assert_eq!(h.state().active, 1, "and it stays in front");
    settle(&mut h, 5);
    assert!(h.state().docs[1].project.is_empty() && size(&h, "Player") == Some(32));
    // A place on the heap means nothing in another run.
    act(&mut h, Act::Open { at: format!("{:X}", HEAP + 0x100), ty: "Player".into() });
    assert_eq!(kept(&h).objects[1], Object { ty: "Player".into(), at: format!("{:X}", HEAP + 0x100), pid: Some(4242), ..Default::default() });
    // The same once more brings its tab up. One that is not what it was is left alone.
    act(&mut h, Act::Open { at: "\"game.exe\"+0x3010".into(), ty: String::new() });
    assert_eq!((kept(&h).objects.len(), h.state().classes.pane.tab.values().copied().collect::<Vec<_>>()), (2, vec![0]));
    act(&mut h, Act::Object { n: 0, was: Object::default(), now: None });
    assert_eq!(kept(&h).objects.len(), 2);
    let was = kept(&h).objects[0].clone();
    act(&mut h, Act::Object { n: 0, was, now: None });
    assert_eq!(kept(&h).objects.len(), 1);
    assert_eq!(h.state().classes.history.done.len(), 1, "only the class is a step");
    drop(h);
    let _ = std::fs::remove_dir_all(folder);
}

/// A file has the addresses it would like to have, and the program has it somewhere else.
#[test]
fn a_place_in_a_file_is_opened_where_the_program_has_it() {
    let (mut h, _) = program();
    let folder = with_library(&mut h);
    let base = h.state().debug.view().unwrap().modules[1].base;
    let file = &mut h.state_mut().docs[1];
    assert!(file.image.as_ref().unwrap().base != base);
    file.view.cursor = 0x3010;
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::ClassHere);
    assert_eq!(kept(&h).objects, [Object { at: "\"own.dll\"+0x3010".into(), ..Default::default() }]);
    drop(h);
    let _ = std::fs::remove_dir_all(folder);
}

/// A library is debugged through a program that was started for it, and that one is loaded first.
#[test]
fn classes_of_a_library_are_kept_with_it() {
    let (mut h, _) = program();
    let host = Module { name: "host.exe".into(), path: "C:/samples/host.exe".into(), base: 0x7FF6_0000_0000, size: 0x5000, build: None };
    change(&mut h, |v| v.modules = [host].into_iter().chain(v.modules.iter().cloned()).collect());
    settle(&mut h, 10);
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::SetSource("struct Mine {\n    int first;\n};".into()));
    act(&mut h, append(PLAYER));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    let both = |p: &Project| ["Mine", "Player"].map(|n| p.source.contains(n));
    assert_eq!((both(&kept(&h)), both(&doc(&h).project), doc(&h).project.objects.len()), ([true; 2], [true; 2], 1));
    settle(&mut h, 5);
    assert_eq!((size(&h, "Mine"), size(&h, "Player")), (Some(4), Some(32)));
    assert_eq!(h.state().settings.projects.keys().collect::<Vec<_>>(), [Path::new("C:/samples/game.exe")]);
}

/// The registers of another run lead elsewhere, but the user has just asked for them in this one.
#[test]
fn an_object_that_is_opened_again_is_of_this_run() {
    let (mut h, _) = program();
    act(&mut h, append(PLAYER));
    act(&mut h, Act::Open { at: "rcx".into(), ty: "Player".into() });
    let was = kept(&h).objects[0].clone();
    act(&mut h, Act::Object { n: 0, was: was.clone(), now: Some(Object { name: "me".into(), ..was.clone() }) });
    let is = |pid, ty: &str| vec![Object { ty: ty.into(), at: "rcx".into(), name: "me".into(), pid: Some(pid) }];
    assert_eq!(kept(&h).objects, is(4242, "Player"));
    change(&mut h, |v| v.pid = 5000);
    h.step();
    act(&mut h, Act::Open { at: "rcx".into(), ty: String::new() });
    assert_eq!(kept(&h).objects, is(5000, "Player"), "with all that was known of it");
    change(&mut h, |v| v.pid = 6000);
    h.step();
    act(&mut h, Act::Open { at: "rcx".into(), ty: "int".into() });
    assert_eq!(kept(&h).objects, is(6000, "int"));
}

/// A module that nothing told of is known from the user alone.
#[test]
fn a_named_module_outlives_a_change() {
    let (mut h, _) = program();
    let ctx = h.ctx.clone();
    let d = doc_mut(&mut h);
    d.live.as_mut().unwrap().own.modules.insert(HEAP, "hidden".into());
    d.edit_project(&ctx, |p| _ = p.modules.insert(HEAP, "hidden".into()));
    settle(&mut h, 10);
    let there = |h: &H| doc(h).project.modules.contains_key(&HEAP) && doc(h).know.image.as_ref().unwrap().modules.iter().any(|m| m.name == "hidden");
    assert!(there(&h));
    act(&mut h, append(PLAYER));
    // The pause lasts, although the bytes are on screen and look after such modules.
    for _ in 0..10 {
        assert!(there(&h) && doc(&h).describing() && size(&h, "Player").is_none());
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
    settle(&mut h, 5);
    assert!(there(&h) && size(&h, "Player") == Some(32));
}

#[test]
fn every_copy_is_new_at_once_and_the_rest_follows() {
    let (mut h, _) = program();
    act(&mut h, append(PLAYER));
    // No frame has been drawn since.
    assert!(doc(&h).project.source.contains("struct Player"));
    assert_eq!(size(&h, "Player"), None);
    assert!(h.state().busy() && doc(&h).describing() && doc(&h).activity().is_some());
    h.step();
    assert!(h.state().busy(), "it waits for more of them");
    act(&mut h, append("struct Boss {\n    Player self;\n    int rage;\n};"));
    // Both come with one description.
    for _ in 0..2000 {
        if size(&h, "Player").is_some() {
            break;
        }
        assert!(h.state().busy());
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
    assert_eq!((size(&h, "Player"), size(&h, "Boss")), (Some(32), Some(40)));
    settle(&mut h, 1);
    assert!(!h.state().busy() && !doc(&h).describing());
    // What cannot be read is refused as a whole.
    act(&mut h, append("struct Broken {\n    NO_SUCH_TYPE x;\n};"));
    assert!(!doc(&h).project.source.contains("Broken") && !doc(&h).describing());
    assert!(h.state().messages().last().unwrap().contains("NO_SUCH_TYPE"), "{:?}", h.state().messages());
}

#[test]
fn typing_and_changing_a_class_both_survive() {
    let (mut h, _) = program();
    h.state_mut().panes.edit(|l| {
        l.show(View::Types);
        true
    });
    settle(&mut h, 20);
    click(&mut h, "Your types");
    let id = Id::unique(("types-source", doc(&h).id));
    h.ctx.memory_mut(|m| m.request_focus(id));
    h.step();
    let write = |h: &mut H, text: &str| {
        h.event(Event::Text(text.into()));
        h.step();
        h.step();
    };
    write(&mut h, "struct Mine {\n    int first;\n};\n");
    assert!(doc(&h).project.source.contains("Mine") && doc(&h).describing(), "at once, but not read yet");
    act(&mut h, append(PLAYER));
    let both = |h: &H| ["Mine", "Player"].map(|n| doc(h).project.source.contains(n));
    assert_eq!(both(&h), [true; 2]);
    // The field has taken that over, with the caret where it was, so the next letters keep it.
    h.step();
    write(&mut h, "\nstruct Later {");
    for _ in 0..3 {
        assert!(doc(&h).describing(), "nobody has read it yet");
        assert_eq!(both(&h), [true; 2]);
        assert!(doc(&h).project.source.contains("struct Later {"), "it was turned back: {}", doc(&h).project.source);
        h.step();
    }
    write(&mut h, "\n    int x;\n};\n");
    settle(&mut h, 5);
    assert_eq!((doc(&h).know.error.as_str(), size(&h, "Mine"), size(&h, "Player"), size(&h, "Later")), ("", Some(4), Some(32), Some(4)));
    assert_eq!(kept(&h).source, doc(&h).project.source);
    shot(&mut h, "classes-typed");
}

#[test]
fn a_program_without_a_file_keeps_its_classes_while_it_runs() {
    let (mut h, _) = program();
    change(&mut h, |v| v.modules = [Module { path: PathBuf::new(), ..v.modules[0].clone() }].into());
    settle(&mut h, 10);
    let memory = doc(&h).id;
    assert_eq!(classes::home(h.state(), memory), Some(Home::Own(memory)));
    act(&mut h, append(PLAYER));
    act(&mut h, Act::Open { at: "rcx".into(), ty: "Player".into() });
    settle(&mut h, 5);
    assert!(h.state().settings.projects.is_empty());
    // Memory is laid out anew, so everything is described from the beginning.
    let revision = doc(&h).revision;
    change(&mut h, |v| {
        v.stop += 1;
        v.regions = v.regions[..2].iter().cloned().chain([hexed::dbg::Region { range: HEAP..HEAP + 0x3000, ..v.regions[2].clone() }]).collect();
    });
    settle(&mut h, 10);
    let d = doc(&h);
    assert!(d.revision > revision && size(&h, "Player") == Some(32));
    assert_eq!(d.project.objects, [Object { ty: "Player".into(), at: "rcx".into(), pid: Some(4242), ..Default::default() }]);
    assert!(d.live.as_ref().unwrap().own.source == d.project.source);
}

/// One broken line leaves everything else as it was.
#[test]
fn a_mistake_elsewhere_changes_nothing_here() {
    let (mut h, _) = program();
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::SetSource(format!("struct Wrong {{\n    NO_SUCH_TYPE x;\n}};\n{PLAYER}")));
    settle(&mut h, 3);
    assert!(doc(&h).know.error.starts_with("line 2: "), "{}", doc(&h).know.error);
    assert_eq!(size(&h, "Player"), Some(32));
    act(&mut h, append("struct Boss {\n    Player self;\n};"));
    settle(&mut h, 3);
    assert_eq!(size(&h, "Boss"), Some(32));
}

/// A breakpoint that only counts for the classes belongs to nobody else.
#[test]
fn what_only_counts_is_never_taken_for_the_users() {
    let (mut h, _) = program();
    let place = || Place::Module("game.exe".into(), 0x3018);
    let quiet = Breakpoint { quiet: true, trigger: Trigger::Write(4), then: Then::Log, ..Breakpoint::at(place()) };
    let own = Breakpoint::at(Place::Module("game.exe".into(), 0x1040));
    let armed = |id, spec| Armed { id, spec, address: None, hits: 0, error: String::new() };
    change(&mut h, |v| v.breakpoints = vec![armed(1, quiet.clone()), armed(2, own.clone())]);
    settle(&mut h, 5);
    assert_eq!(h.state().debug.breakpoints, std::slice::from_ref(&own), "only the user's is kept");
    // One of the user's at the same place is another one, and taking that away leaves this alone.
    let ctx = h.ctx.clone();
    h.state_mut().program.sent.clear();
    h.state_mut().act(&ctx, Action::Stop { places: vec![(place(), Trigger::Write(4))], then: Then::Stop });
    match &h.state().program.sent[..] {
        [Command::AddBreakpoint(b)] => assert!(!b.quiet && b.then == Then::Stop),
        sent => panic!("{sent:?}"),
    }
    let at = doc(&h).live.as_ref().unwrap().layout.offset(DATA + 0x18).unwrap();
    go(&mut h, at..at + 4);
    h.state_mut().program.sent.clear();
    h.state_mut().run(&ctx, Cmd::ToggleBreakpoint);
    let sent = &h.state().program.sent;
    assert!(!sent.iter().any(|c| matches!(c, Command::RemoveBreakpoint(1) | Command::ChangeBreakpoint(1, _))), "{sent:?}");
    // Nor do the bytes show it, also where only the engine knows the place.
    let way = |quiet, then| Breakpoint { quiet, then, trigger: Trigger::Write(4), ..Breakpoint::at(Place::Path("[game.exe+3010]+18".into())) };
    let points = |h: &mut H, quiet| {
        let b = way(quiet, Then::Log);
        change(h, |v| v.breakpoints = vec![Armed { address: Some(HEAP + 0x118), ..armed(3, b) }]);
        settle(h, 5);
        doc(h).points.len()
    };
    assert_eq!([points(&mut h, true), points(&mut h, false)], [0, 1]);
    // And a value that is kept waits for no change because of it.
    h.state_mut().act(&ctx, Action::Keep("dword [game.exe+3018] as sum".into()));
    let b = Breakpoint { quiet: true, trigger: Trigger::Write(4), then: Then::Log, ..Breakpoint::at(Place::Path("game.exe+3018".into())) };
    change(&mut h, |v| v.breakpoints = vec![armed(4, b)]);
    h.state_mut().panes.reveal(View::Registers);
    settle(&mut h, 20);
    click(&mut h, "sum 0");
    h.state_mut().program.sent.clear();
    press(&mut h, Key::F9);
    match &h.state().program.sent[..] {
        [Command::AddBreakpoint(b)] => assert_eq!((b.quiet, b.then, &b.place), (false, Then::Stop, &Place::Path("game.exe+3018".into()))),
        sent => panic!("{sent:?}"),
    }
    // Even among those that are kept it would not go with the file.
    h.state_mut().debug.breakpoints = vec![quiet, own.clone()];
    let mut saved = Saved::default();
    eframe::App::save(h.state_mut(), &mut saved);
    assert!(!saved.0.contains("Write(4)"), "{}", saved.0);
}

/// What the app would write to the disk.
#[derive(Default)]
struct Saved(String);

impl eframe::Storage for Saved {
    fn get_string(&self, _: &str) -> Option<String> {
        None
    }
    fn set_string(&mut self, _: &str, value: String) {
        self.0 += &value;
    }
    fn remove_string(&mut self, _: &str) {}
    fn flush(&mut self) {}
}

#[test]
fn an_empty_pane_says_how_to_begin() {
    let (mut h, memory) = program();
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Classes);
    settle(&mut h, 30);
    assert_eq!(h.state().panes.keys_in(0).map(|p| p.view), Some(View::Classes));
    let r = h.state().panes.rect(View::Classes.id()).unwrap().1;
    assert!(r.width() > 300.0, "{r}");
    shot(&mut h, "classes-empty");
    // Keys that would change bytes elsewhere change none from here.
    let reads = memory.reads();
    h.state_mut().program.sent.clear();
    for (m, k) in [(Modifiers::COMMAND, Key::Z), (Modifiers::COMMAND, Key::N), (Modifiers::COMMAND, Key::R), (Modifiers::NONE, Key::Delete), (Modifiers::NONE, Key::Num7)] {
        h.key_press_modifiers(m, k);
        settle(&mut h, 3);
    }
    assert!(!doc(&h).buffer.dirty() && h.state().program.sent.is_empty());
    assert!(h.state().messages().contains(&"This is about bytes. Go to them first"), "{:?}", h.state().messages());
    assert_eq!(memory.reads(), reads, "without an object there is nothing to read");
    // And what stands at the cursor of the bytes gets a tab.
    let at = doc(&h).live.as_ref().unwrap().layout.offset(DATA + 0x10).unwrap();
    go(&mut h, at..at + 1);
    h.state_mut().run(&ctx, Cmd::ClassHere);
    assert_eq!(kept(&h).objects.iter().map(|o| o.at.as_str()).collect::<Vec<_>>(), ["\"game.exe\"+0x3010"]);
}

/// The document and the program end, and with them the memory that the classes were about.
#[test]
fn without_the_program_it_is_about_the_file() {
    let mut h = blank([1100.0, 860.0]);
    assert_eq!(classes::subject(h.state()), None);
    act(&mut h, append(PLAYER));
    assert_eq!(h.state().messages(), ["Open a file or start a program first"]);
    h.state_mut().add(Buffer::from_vec(vec![0; 64]));
    settle(&mut h, 10);
    let id = doc(&h).id;
    assert_eq!((classes::subject(h.state()), classes::home(h.state(), id)), (Some(id), Some(Home::Doc(id))));
    act(&mut h, append(PLAYER));
    settle(&mut h, 3);
    assert_eq!(size(&h, "Player"), Some(32));
    // While a program runs that has nothing to do with it, it is still about the file.
    let (g, _) = program();
    let view = State { status: Status::Stopped(Reason::Step), ..(*g.state().debug.view().unwrap()).clone() };
    h.state_mut().debug.state.stand_in = Some(StandIn::new(view, Some(Arc::new(()))));
    settle(&mut h, 5);
    h.state_mut().active = 0;
    assert_eq!(classes::subject(h.state()), Some(id));
}

// ---------------------------------------------------------------- With the keyboard and the mouse

/// The pane as somebody finds it who has pressed its key, with nothing open yet.
fn begun() -> (H, Arc<Fake>) {
    let (mut h, memory) = program();
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    (h, memory)
}

/// The same with the first player open, of which nothing is known.
fn opened() -> (H, Arc<Fake>) {
    let (mut h, memory) = begun();
    text(&mut h, "[game.exe+3010]");
    key(&mut h, Key::Enter);
    (h, memory)
}

/// The same with a class for it.
fn player() -> (H, Arc<Fake>) {
    let (mut h, memory) = program();
    act(&mut h, append(HERO));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    (h, memory)
}

const HERO: &str = "struct Player {\n    void **table;\n    int id;\n    float speed; // metres per second\n    BYTE unknown_10[8];\n    int health; // current hit points\n    BYTE unknown_1C[4];\n    Player *target;\n    BYTE unknown_28[8];\n};";

fn chord(h: &mut H, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    settle(h, 6);
}

fn key(h: &mut H, k: Key) {
    chord(h, Modifiers::NONE, k);
}

/// A letter as a keyboard sends it: its key, and then what that writes.
fn letter(h: &mut H, c: char) {
    let name = c.to_uppercase().to_string();
    let named = match c {
        '=' => Some(Key::Equals),
        '[' => Some(Key::OpenBracket),
        '/' => Some(Key::Slash),
        ';' => Some(Key::Semicolon),
        '+' => Some(Key::Plus),
        _ => Key::from_name(&name),
    };
    let modifiers = if c.is_uppercase() { Modifiers::SHIFT } else { Modifiers::NONE };
    let press = |pressed| named.map(|key| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    press(true).into_iter().for_each(|e| h.event(e));
    h.event(Event::Text(c.to_string()));
    h.step();
    press(false).into_iter().for_each(|e| h.event(e));
    h.step();
}

fn text(h: &mut H, s: &str) {
    s.chars().for_each(|c| letter(h, c));
    settle(h, 6);
}

/// Keys that a row takes, one after the other.
fn keys(h: &mut H, s: &str) {
    s.chars().for_each(|c| {
        letter(h, c);
        settle(h, 6);
    });
}

fn at(h: &H, k: &str, part: &str) -> Rect {
    let id = draw::row_id(&Row(k.into()));
    h.ctx.read_response(if part.is_empty() { id } else { id.with(part) }).unwrap_or_else(|| panic!("no {k} on screen: {:?}", rows(h))).rect
}

/// The rows by their keys.
fn rows(h: &H) -> Vec<String> {
    let p = &h.state().classes.pane.rows.plan;
    (0..p.len()).map(|i| p.row(i).key.0.to_string()).collect()
}

/// Which row has the keyboard.
fn focus(h: &H) -> String {
    let k = h.state().classes.pane.focus.clone().unwrap_or_default();
    assert!(h.ctx.memory(|m| m.has_focus(draw::row_id(&k))), "{k:?} has not got it: {:?}", h.ctx.memory(|m| m.focused()));
    k.0.to_string()
}

/// Everything in the pane that has a name.
fn labels(h: &H) -> Vec<String> {
    let r = h.state().panes.rect(View::Classes.id()).unwrap().1.expand(1.0);
    let name = |n: egui_kittest::Node| n.accesskit_node().label().or(n.accesskit_node().value());
    h.query_all_by(|n| n.label().is_some() || n.value().is_some()).filter(|n| r.contains(n.rect().center())).filter_map(name).collect()
}

#[track_caller]
fn says(h: &H, text: &str) {
    let all = labels(h);
    assert!(all.iter().any(|l| l == text), "no {text:?} in {all:?}, said {:?}", h.state().messages());
}

/// A little session: an address, a class made of it by keys, another one behind a pointer, and all of it back.
#[test]
fn a_class_is_made_from_an_address() {
    let (mut h, _) = begun();
    let types = doc(&h).know.types.clone();
    text(&mut h, "[game.exe+3010]");
    key(&mut h, Key::Enter);
    assert_eq!(focus(&h), "0", "the rows have the keyboard at once");
    assert_eq!(rows(&h).len(), 16);
    says(&h, "No class yet. Name or type a field and one is made");
    assert_eq!(kept(&h), Project { objects: vec![Object { at: "[game.exe+3010]".into(), ..Default::default() }], ..Default::default() });
    assert!(Arc::ptr_eq(&doc(&h).know.types.libs[0], &types.libs[0]) && doc(&h).know.types.libs.len() == types.libs.len());
    shot(&mut h, "classes-session-1");

    // ---- A name, and what it is ----
    (0..3).for_each(|_| key(&mut h, Key::ArrowDown));
    assert_eq!(focus(&h), "18");
    keys(&mut h, "n");
    shot(&mut h, "classes-session-2");
    text(&mut h, "health");
    key(&mut h, Key::Enter);
    keys(&mut h, "i");
    assert_eq!(focus(&h), "18");
    says(&h, "health 100");
    assert_eq!(kept(&h).objects[0].ty, "Class_1");
    assert!(kept(&h).source.contains("\n    int health;\n"), "{}", kept(&h).source);

    // ---- Four bytes in the second half of a row, once the first half is taken ----
    keys(&mut h, "g");
    text(&mut h, "8");
    shot(&mut h, "classes-session-3");
    key(&mut h, Key::Enter);
    assert_eq!(focus(&h), "8");
    keys(&mut h, "i");
    key(&mut h, Key::ArrowDown);
    assert_eq!(focus(&h), "C");
    keys(&mut h, "f");
    says(&h, "field_C 1.5");

    // ---- A pointer, and a class behind it ----
    keys(&mut h, "g");
    text(&mut h, "0x20");
    key(&mut h, Key::Enter);
    keys(&mut h, "p");
    assert!(kept(&h).source.contains("void *pointer_20;"), "{}", kept(&h).source);
    assert_eq!(focus(&h), "20>");
    key(&mut h, Key::ArrowRight);
    assert_eq!(rows(&h).iter().filter(|k| k.starts_with("20>/")).count(), 16, "{:?}", rows(&h));
    shot(&mut h, "classes-session-4");
    key(&mut h, Key::ArrowRight);
    assert_eq!(focus(&h), "20>/0");
    key(&mut h, Key::ArrowDown);
    let (before, steps) = (kept(&h), h.state().classes.history.done.len());
    keys(&mut h, "n");
    text(&mut h, "id");
    key(&mut h, Key::Enter);
    let after = kept(&h);
    assert!(after.source.contains("Class_2 *pointer_20;") && after.source.contains("struct Class_2 {\n    BYTE unknown_0[8];\n    hex64 id;\n"), "{}", after.source);
    assert_eq!((h.state().classes.history.done.len(), focus(&h).as_str()), (steps + 1, "20>/8"));
    shot(&mut h, "classes-session-5");
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!((kept(&h), focus(&h).as_str()), (before, "20>/8"));
    chord(&mut h, Modifiers::COMMAND, Key::Y);
    assert_eq!(kept(&h).source, after.source);

    // ---- To where it points, and back ----
    key(&mut h, Key::ArrowLeft);
    assert_eq!(focus(&h), "20>");
    key(&mut h, Key::ArrowLeft);
    assert!(!rows(&h).iter().any(|k| k.starts_with("20>/")));
    keys(&mut h, "o");
    assert_eq!(kept(&h).objects[1], Object { ty: "Class_2".into(), at: "[[game.exe+3010]+0x20]".into(), ..Default::default() });
    assert_eq!((focus(&h).as_str(), h.state().classes.pane.back.len()), ("0", 1));
    shot(&mut h, "classes-session-6");
    chord(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(focus(&h), "20>");
    says(&h, "health 100");
    chord(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(focus(&h), "0");

    // ---- All of it back ----
    for _ in 0..20 {
        chord(&mut h, Modifiers::COMMAND, Key::Z);
    }
    assert_eq!((kept(&h).source.as_str(), kept(&h).objects[0].ty.as_str()), ("", ""));
    assert!(h.state().classes.history.done.is_empty() && !doc(&h).buffer.can_undo(), "it is the classes that Ctrl Z is about here");
}
