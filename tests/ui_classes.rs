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
        Some(self.0.clone()).filter(|t| !t.is_empty())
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

const HERO: &str = "struct Player {\n    void **table;\n    int id;\n    float speed; // metres per second\n    BYTE unknown_10[8];\n    int   health;// current hit points\n    int armour;\n    Player *target;\n    BYTE unknown_28[8];\n};";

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
#[track_caller]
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

/// Go to a field by its offset, as one would.
fn goto(h: &mut H, offset: &str) {
    keys(h, "g");
    text(h, offset);
    key(h, Key::Enter);
    assert_eq!(focus(h).trim_end_matches('>'), offset);
}

fn menu(h: &mut H, row: &str) {
    let r = at(h, row, "");
    click_at(h, pos2(r.left() + 60.0, r.center().y), PointerButton::Secondary);
}

fn writes(h: &H) -> Vec<(u64, Vec<u8>)> {
    h.state().program.sent.iter().filter_map(|c| if let Command::Write(va, b) = c { Some((*va, b.clone())) } else { None }).collect()
}

/// What the bytes on screen are at an address.
fn shown(h: &H, va: u64) -> [u8; 4] {
    let d = doc(h);
    let at = d.live.as_ref().unwrap().layout.offset(va).unwrap();
    d.buffer.view().slice(at..at + 4).as_ref().try_into().unwrap()
}

fn steps_done(h: &H) -> usize {
    h.state().classes.history.done.len()
}

fn said(h: &H) -> String {
    h.state().messages().last().map_or(String::new(), |s| s.to_string())
}

/// What is in the way is asked about in the foot, and answered there with the mouse.
#[test]
fn what_is_in_the_way_is_asked_in_the_foot() {
    let (mut h, _) = player();
    let before = kept(&h);
    goto(&mut h, "18");
    keys(&mut h, "f");
    assert!(kept(&h).source.contains("float") && !kept(&h).source.contains("int   health"), "{}", kept(&h).source);
    let one = kept(&h);
    keys(&mut h, "f");
    assert_eq!(kept(&h), one, "nothing is covered unasked");
    says(&h, "This would cover armour at +1C");
    shot(&mut h, "classes-choice");
    // Another key is another wish.
    key(&mut h, Key::ArrowUp);
    assert!(!labels(&h).iter().any(|l| l == "Cover it"));
    key(&mut h, Key::ArrowDown);
    keys(&mut h, "f");
    click(&mut h, "Cover it");
    assert!(kept(&h).source.contains("double health;") && !kept(&h).source.contains("armour"), "{}", kept(&h).source);
    assert_eq!(focus(&h), "18", "and on it goes with the keyboard");
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(kept(&h), before, "to the last byte");
}

/// A value goes into the program at once if it stands, by a command if it runs, and nowhere if it moved.
#[test]
fn a_value_is_typed_into_the_program() {
    let (mut h, memory) = player();
    goto(&mut h, "18");
    h.state_mut().program.sent.clear();
    keys(&mut h, "=");
    shot(&mut h, "classes-value");
    text(&mut h, "7");
    h.event(Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    let n = steps_done(&h);
    (0..3).any(|_| {
        h.step();
        steps_done(&h) > n
    });
    assert_eq!((steps_done(&h), shown(&h, HEAP + 0x118)), (n + 1, [7, 0, 0, 0]), "in the same frame");
    // The program has it, and tells so.
    memory.put(HEAP + 0x118, &[7]);
    change(&mut h, |_| ());
    settle(&mut h, 5);
    says(&h, "health 7");
    assert_eq!(writes(&h), [(HEAP + 0x118, vec![7])]);
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(shown(&h, HEAP + 0x118), [100, 0, 0, 0]);
    memory.put(HEAP + 0x118, &[100]);
    change(&mut h, |_| ());
    // While it runs.
    change(&mut h, |v| v.status = Status::Running);
    settle(&mut h, 10);
    h.state_mut().program.sent.clear();
    assert_eq!(focus(&h), "18");
    keys(&mut h, "=");
    text(&mut h, "7");
    key(&mut h, Key::Enter);
    assert_eq!(writes(&h), [(HEAP + 0x118, vec![7, 0, 0, 0])]);
    memory.put(HEAP + 0x118, &[7]);
    settle(&mut h, 30);
    assert!(!said(&h).contains("again at once"), "{}", said(&h));
    // The object is another one by the time Enter comes.
    keys(&mut h, "=");
    text(&mut h, "9");
    memory.put(DATA + 0x10, &(HEAP + 0x140).to_le_bytes());
    key(&mut h, Key::Enter);
    assert_eq!((writes(&h).len(), said(&h).as_str()), (1, "The object moved. Look again"));
}

/// Somebody types declarations and gives a field its type in the same breath.
#[test]
fn typing_text_and_pressing_a_key_both_survive() {
    let (mut h, _) = player();
    h.state_mut().panes.edit(|l| {
        l.show(View::Types);
        true
    });
    settle(&mut h, 20);
    click(&mut h, "Your types");
    let id = Id::unique(("types-source", doc(&h).id));
    h.ctx.memory_mut(|m| m.request_focus(id));
    h.step();
    let before = steps_done(&h);
    for c in "struct Mine { int a; };\n".chars() {
        h.event(Event::Text(c.into()));
        h.step();
    }
    assert!(doc(&h).describing(), "nobody has read it yet");
    let r = at(&h, "10", "");
    h.hover_at(r.center());
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: r.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    assert!(doc(&h).describing());
    letter(&mut h, 'f');
    settle(&mut h, 5);
    let now = kept(&h).source;
    assert!(now.contains("struct Mine { int a; };") && now.contains("float field_10;"), "{now} {:?}", h.state().messages());
    assert_eq!((steps_done(&h) - before, focus(&h).as_str()), (2, "10"), "twenty letters are one step");
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    let now = kept(&h).source;
    assert!(now.contains("Mine") && !now.contains("field_10"), "{now}");
}

/// Whoever is in the middle of a declaration can still use the others.
#[test]
fn a_broken_line_elsewhere_stops_no_key() {
    let (mut h, _) = player();
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::SetSource(format!("struct Wrong {{\n    NO_SUCH_TYPE x;\n}};\n{HERO}")));
    settle(&mut h, 5);
    says(&h, "Line 2 of your types cannot be read. The rest still works");
    goto(&mut h, "10");
    keys(&mut h, "f");
    let now = kept(&h).source;
    assert!(now.contains("NO_SUCH_TYPE x;") && now.contains("float field_10;"), "{now} {}", said(&h));
}

/// A class is renamed by its menu, and all that speaks of it goes along, here and in what is saved.
#[test]
fn a_renamed_class_is_renamed_everywhere() {
    let (mut h, _, folder) = with_file("rename");
    let kept = |h: &H| h.state().docs[1].project.clone();
    act(&mut h, append(HERO));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    let ctx = h.ctx.clone();
    let image = h.state().docs[1].image.clone().unwrap();
    let (code, table) = (image.base + 0x1000, image.va_to_offset(image.base + 0x3200).unwrap());
    h.state_mut().act(&ctx, Action::SetHolds { function: code, register: 1, at: vec![(0..u32::MAX, "Player".into())] });
    h.state_mut().act(&ctx, Action::SetType(table, "Player *".into(), "first".into()));
    let b = Breakpoint { condition: "[game.exe+3010]:Player.health < 5".into(), ..Breakpoint::at(Place::Module("game.exe".into(), 0x1000)) };
    change(&mut h, |v| v.breakpoints = vec![Armed { id: 1, spec: b, address: None, hits: 0, error: String::new() }]);
    settle(&mut h, 5);
    let before = kept(&h);
    assert!(before.holds.len() == 1 && before.types.len() == 1, "{before:?}");
    h.state_mut().program.sent.clear();
    click(&mut h, "More about the class");
    shot(&mut h, "classes-menu-class");
    click_part(&mut h, "Rename");
    shot(&mut h, "classes-rename");
    text(&mut h, "Hero");
    key(&mut h, Key::Enter);
    let now = kept(&h);
    assert!(now.source.contains("struct Hero {") && now.source.contains("Hero *target;"), "{} {}", now.source, said(&h));
    assert_eq!(now.objects[0].ty, "Hero");
    assert!(!format!("{:?}{:?}{:?}", now.holds, now.types, now.source).contains("Player"), "{now:?}");
    let spec = h.state().program.sent.iter().find_map(|c| if let Command::ChangeBreakpoint(1, b) = c { Some(b.clone()) } else { None }).expect("its condition is another one");
    assert_eq!(spec.condition, "[game.exe+3010]:Hero.health < 5");
    change(&mut h, |v| v.breakpoints[0].spec = spec);
    settle(&mut h, 5);
    // What is on the disk by then says the same.
    let back = saved(&mut h);
    let back = &back.projects[&folder.join("game.exe")];
    assert_eq!((&back.source, &back.objects, &back.holds, &back.types), (&now.source, &now.objects, &now.holds, &now.types));
    assert_eq!(back.breakpoints.iter().map(|b| b.condition.as_str()).collect::<Vec<_>>(), ["[game.exe+3010]:Hero.health < 5"]);
    // A note since then has nothing to do with it.
    h.state_mut().act(&ctx, Action::Note(table, "look here".into()));
    settle(&mut h, 3);
    h.state_mut().program.sent.clear();
    goto(&mut h, "18");
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    let then = kept(&h);
    assert_eq!((&then.source, &then.objects, &then.holds, &then.types), (&before.source, &before.objects, &before.holds, &before.types), "{}", said(&h));
    assert!(!then.notes.is_empty());
    assert!(h.state().program.sent.iter().any(|c| matches!(c, Command::ChangeBreakpoint(1, b) if b.condition.contains("Player"))), "{:?}", h.state().program.sent);
    drop(h);
    let _ = std::fs::remove_dir_all(folder);
}

/// Click what begins with this text.
#[track_caller]
fn click_part(h: &mut H, label: &str) {
    let r = h.query_all_by(|n| n.label().is_some_and(|l| l.starts_with(label))).next().unwrap_or_else(|| panic!("no {label}")).rect();
    click_at(h, r.center(), PointerButton::Primary);
}

/// The program with its file, which is open and in front.
fn with_file(name: &str) -> (H, Arc<Fake>, PathBuf) {
    let (mut h, memory) = program();
    let folder = std::env::temp_dir().join(format!("hexed-classes-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("game.exe");
    std::fs::write(&path, dll::Dll::new("game.exe", 3, BASE).file).unwrap();
    change(&mut h, |v| {
        v.program = path.clone();
        v.modules = [Module { path: path.clone(), ..v.modules[0].clone() }].into();
    });
    h.state_mut().add(Buffer::open(&path).unwrap());
    settle(&mut h, 10);
    assert_eq!(h.state().active, 1);
    (h, memory, folder)
}

/// The settings as they are found again the next time.
fn saved(h: &mut H) -> Settings {
    let mut saved = Saved::default();
    eframe::App::save(h.state_mut(), &mut saved);
    eframe::get_value(&saved, "").expect("it can be read")
}

/// The file of the program is in front, and all that is done in the pane is about the program all the same.
#[test]
fn the_file_in_front_keeps_its_bytes() {
    let (mut h, memory, folder) = with_file("front");
    let file = std::fs::read(folder.join("game.exe")).unwrap();
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    text(&mut h, "[game.exe+3010]");
    key(&mut h, Key::Enter);
    h.state_mut().program.sent.clear();
    goto(&mut h, "18");
    keys(&mut h, "ni");
    key(&mut h, Key::Enter);
    keys(&mut h, "i;");
    text(&mut h, "life");
    key(&mut h, Key::Enter);
    keys(&mut h, "=");
    text(&mut h, "7");
    key(&mut h, Key::Enter);
    memory.put(HEAP + 0x118, &[7]);
    settle(&mut h, 3);
    assert_eq!(writes(&h), [(HEAP + 0x118, vec![7])], "{:?}", h.state().messages());
    let front = &h.state().docs[1];
    assert!(front.project.source.contains("int i; // life"), "{} {:?}", front.project.source, h.state().messages());
    assert_eq!(front.project.objects.iter().map(|o| (&*o.ty, &*o.at)).collect::<Vec<_>>(), [("Class_1", "[game.exe+3010]")]);
    assert!(!front.buffer.dirty() && front.buffer.view().slice(0..file.len() as u64)[..] == file[..]);
    keys(&mut h, "w");
    let added: Vec<_> = h.state().program.sent.iter().filter_map(|c| if let Command::AddBreakpoint(b) = c { Some((b.quiet, b.trigger)) } else { None }).collect();
    assert_eq!(added, [(true, Trigger::Write(4))]);
    for _ in 0..8 {
        chord(&mut h, Modifiers::COMMAND, Key::Z);
    }
    let front = &h.state().docs[1];
    assert!(front.project.source.is_empty() && !front.buffer.dirty(), "{:?}", front.project);
    assert_eq!(shown(&h, HEAP + 0x118), [100, 0, 0, 0]);
    assert_eq!(h.state().active, 1, "and it stays in front");
    drop(h);
    let _ = std::fs::remove_dir_all(folder);
}

/// Every key once in the whole window: with a row to be about, and with none.
#[test]
fn every_key_does_what_it_says() {
    use hexed::ui::{classes::keys::{Do, Keys, TABLE}, commands::{set_hands, shortcut_for}};
    for hands in [Hands::Hexed, Hands::X64dbg] {
        let send = |h: &mut H, keys: &Keys| -> bool {
            match keys {
                Keys::Letter(c) => letter(h, *c),
                Keys::Key(k) => h.key_press(*k),
                Keys::Shift(Key::Delete) => h.event(Event::Cut),
                Keys::Shift(k) => h.key_press_modifiers(Modifiers::SHIFT, *k),
                Keys::Clip(Key::C) => h.event(Event::Copy),
                Keys::Clip(Key::X) => h.event(Event::Cut),
                Keys::Clip(_) => h.event(Event::Paste("int pasted;".into())),
                Keys::Of(cmd) => match shortcut_for(*cmd) {
                    Some(s) => h.key_press_modifiers(s.modifiers, s.logical_key),
                    None => return false,
                },
            }
            settle(h, 6);
            true
        };
        // ---- With a row ----
        let (mut h, _) = player();
        h.state_mut().settings.hands = hands;
        settle(&mut h, 3);
        set_hands(hands);
        let mut silent = vec![];
        for (what, _, _, keys, _) in TABLE {
            // The second of two objects, with the first one behind it, and a step to take back and one to repeat.
            let row = if matches!(what, Do::Open | Do::Enter | Do::Unfold) { "20>" } else { "18" };
            let look = |h: &H| {
                let (s, a) = (&h.state().classes.pane, h.state());
                (format!("{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}", s.tab, s.open, s.focus, s.selected, s.since, s.editing, s.choice, s.widths), format!("{:?}{:?}", h.ctx.memory(|m| m.focused()), s.who.is_some()), a.messages().len(), format!("{:?}", kept(h)), a.program.sent.len(), a.panes.front(), a.dialog.is_some())
            };
            let id = draw::row_id(&Row(row.into()));
            h.state_mut().classes.pane.focus = Some(Row(row.into()));
            h.ctx.memory_mut(|m| m.request_focus(id));
            settle(&mut h, 3);
            assert_eq!(focus(&h), row, "{what:?}");
            if *what == Do::Escape {
                keys_down(&mut h);
            }
            let before = look(&h);
            if !send(&mut h, keys) {
                continue;
            }
            assert!(!doc(&h).buffer.dirty(), "{hands:?} {keys:?} changed a byte");
            if look(&h) == before && !h.state().panes.is_open(View::Types) {
                silent.push((what, keys));
            }
            // As it was.
            let ctx = h.ctx.clone();
            key(&mut h, Key::Escape);
            key(&mut h, Key::Escape);
            let a = h.state_mut();
            a.dialog = None;
            a.panes.edit(|l| l.close(View::Types.id()) | l.close(View::Disassembly.id()));
            a.classes.pane.who = None;
            a.classes.pane.since = None;
            a.classes.pane.selected.clear();
            a.classes.pane.open.clear();
            a.act(&ctx, Action::SetSource(HERO.into()));
            while kept(&h).objects.len() > 1 {
                let was = kept(&h).objects[1].clone();
                act(&mut h, Act::Object { n: 1, was, now: None });
            }
            act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
            h.state_mut().run(&ctx, Cmd::Classes);
            settle(&mut h, 5);
        }
        // These show elsewhere, or have nothing to do with one object that is folded already.
        silent.retain(|(what, _)| !matches!(what, Do::Fold | Do::Copy | Do::NextSibling | Do::PreviousSibling));
        assert!(silent.is_empty(), "{hands:?}: {silent:?}");
        // ---- With none ----
        let (mut h, _) = begun();
        h.state_mut().settings.hands = hands;
        settle(&mut h, 3);
        set_hands(hands);
        h.ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
        h.state_mut().program.sent.clear();
        let before = kept(&h);
        for keys in TABLE.iter().map(|t| t.3).chain("0123456789".chars().map(Keys::Letter)) {
            send(&mut h, &keys);
            h.ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
            h.state_mut().dialog = None;
            assert!(!doc(&h).buffer.dirty() && writes(&h).is_empty() && kept(&h).source == before.source, "{hands:?} {keys:?}");
            let ctx = h.ctx.clone();
            h.state_mut().run(&ctx, Cmd::Classes);
            settle(&mut h, 2);
            h.ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
        }
        assert!(!h.state().program.sent.iter().any(|c| matches!(c, Command::AddBreakpoint(_))), "{:?}", h.state().program.sent);
    }
    set_hands(Hands::Hexed);
}

fn keys_down(h: &mut H) {
    chord(h, Modifiers::SHIFT, Key::ArrowDown);
}

/// Five rows at once are one thing that was said about them.
#[test]
fn five_rows_are_one_step() {
    for (c, wanted) in [('a', "void *pointer_20;"), ('i', "int field_20;")] {
        let (mut h, _) = opened();
        let before = kept(&h);
        (0..4).for_each(|_| keys_down(&mut h));
        assert_eq!(h.state().classes.pane.selected.len(), 5);
        if c == 'a' {
            shot(&mut h, "classes-selected");
        }
        letter(&mut h, c);
        settle(&mut h, 10);
        let now = kept(&h).source;
        assert_eq!(steps_done(&h), 1, "{now} {:?}", h.state().messages());
        assert!(now.contains(wanted) && now.contains("int field_18;"), "{now}");
        chord(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(kept(&h), before);
    }
}

/// The class is seen in the bytes, and by whoever reads the code once a register is said to have it.
#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn bytes_and_code_know_the_class() {
    use hexed::{re::decompile::Decompiler, ui::source};
    let (mut h, _) = player();
    h.state_mut().source.pseudo.decompiler = Arc::new(Decompiler::with(|| {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command.args(["--exact", "helper", "--nocapture"]).env("HEXED_HELPER", "1");
        Ok(command)
    }));
    let d = doc(&h);
    let at = d.live.as_ref().unwrap().layout.offset(HEAP + 0x100).unwrap();
    let m = d.know.marks.at(at).into_iter().find(|m| m.ty == named("Player")).expect("a mark over the object");
    assert_eq!(m.range, at..at + 0x30);
    // Its fields are one change away from being new there, too.
    goto(&mut h, "10");
    keys(&mut h, "f");
    settle(&mut h, 5);
    assert!(doc(&h).know.types.get("Player").is_some_and(|d| matches!(&d.kind, Kind::Struct(f) if f.iter().any(|f| &*f.name == "field_10"))));
    let ctx = h.ctx.clone();
    let code = doc(&h).live.as_ref().unwrap().layout.offset(CODE).unwrap();
    h.state_mut().act(&ctx, Action::Rename(CODE, "hurt".into()));
    h.state_mut().act(&ctx, Action::SetHolds { function: CODE, register: 1, at: vec![(0..u32::MAX, "Player".into())] });
    go(&mut h, code..code + 1);
    h.state_mut().run(&ctx, Cmd::Pseudocode);
    let text = |h: &H| source::pseudocode(h.state(), View::Pseudo.id()).unwrap_or_default().to_string();
    for _ in 0..2000 {
        h.step();
        if text(&h).contains("health") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(&mut h, 10);
    shot(&mut h, "classes-pseudocode");
    assert!(text(&h).contains("->health"), "{}", text(&h));
}

/// This program as the helper, since hexed itself does not run in tests.
#[test]
fn helper() {
    if std::env::var_os("HEXED_HELPER").is_some() {
        hexed::re::decompile::serve();
    }
}

/// Asking who writes a field that the user stops at changes nothing for him, on screen or on the disk.
#[test]
fn a_stop_stays_one_in_what_is_saved() {
    let (mut h, _, folder) = with_file("stops");
    let own = Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(Place::Module("game.exe".into(), 0x3018)) };
    change(&mut h, |v| v.breakpoints = vec![Armed { id: 1, spec: own.clone(), address: Some(DATA + 0x18), hits: 0, error: String::new() }]);
    act(&mut h, append(HERO));
    act(&mut h, Act::Open { at: "game.exe+3000".into(), ty: "Player".into() });
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    h.state_mut().program.sent.clear();
    goto(&mut h, "18");
    keys(&mut h, "w");
    settle(&mut h, 10);
    shot(&mut h, "classes-who");
    let disk = |h: &mut H| saved(h).projects[&folder.join("game.exe")].breakpoints.clone();
    assert_eq!(disk(&mut h), std::slice::from_ref(&own));
    click(&mut h, "Close, and watch it no longer");
    settle(&mut h, 5);
    assert!(h.state().program.sent.is_empty(), "{:?}", h.state().program.sent);
    assert_eq!(h.state().debug.breakpoints, std::slice::from_ref(&own));
    // A quiet one of its own goes away with the question, and was never kept.
    goto(&mut h, "8");
    keys(&mut h, "w");
    let quiet = h.state().program.sent.iter().find_map(|c| if let Command::AddBreakpoint(b) = c { Some(b.clone()) } else { None }).expect("one that counts");
    assert!(quiet.quiet);
    change(&mut h, |v| v.breakpoints.push(Armed { id: 2, spec: quiet, address: Some(DATA + 8), hits: 0, error: String::new() }));
    settle(&mut h, 5);
    assert_eq!(disk(&mut h), [own]);
    h.state_mut().program.sent.clear();
    click(&mut h, "Close, and watch it no longer");
    settle(&mut h, 5);
    assert!(matches!(h.state().program.sent[..], [Command::RemoveBreakpoint(2)]), "{:?}", h.state().program.sent);
    drop(h);
    let _ = std::fs::remove_dir_all(folder);
}

/// Where nothing can be read nothing is made up, and rows that were there stay.
#[test]
fn what_cannot_be_read_is_no_zero() {
    let (mut h, memory) = player();
    act(&mut h, Act::Open { at: format!("{:X}", HEAP + 0x3FF0), ty: String::new() });
    settle(&mut h, 10);
    let of = |h: &H, k: &str| labels(h).into_iter().find(|l| l.starts_with(k)).unwrap_or_default();
    assert_eq!([of(&h, "8 "), of(&h, "10 ")], ["8 00 00 00 00 00 00 00 00", "10 ?? ?? ?? ?? ?? ?? ?? ??"]);
    // All of it goes away while somebody looks.
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    settle(&mut h, 5);
    says(&h, "health 100");
    let gone = memory.0.lock().unwrap().remove(&HEAP).unwrap();
    change(&mut h, |v| v.stop += 1);
    settle(&mut h, 10);
    says(&h, &format!("The memory at {:X} cannot be read", HEAP + 0x100));
    shot(&mut h, "classes-unreadable");
    assert!(labels(&h).iter().any(|l| l.starts_with("health") && !l.contains('0')), "{:?}", labels(&h));
    memory.0.lock().unwrap().insert(HEAP, gone);
    change(&mut h, |v| v.stop += 1);
    settle(&mut h, 10);
    says(&h, "health 100");
}

/// A file of ReClass is taken in wherever it is let go, and while its dialog is open no key gets past it. The
/// dialog for the way out is no other.
#[test]
fn dialogs_keep_all_keys() {
    #[derive(Debug)]
    struct Dropped(PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    let (mut h, _) = player();
    goto(&mut h, "18");
    let ctx = h.ctx.clone();
    let path = std::env::temp_dir().join(format!("hexed-classes-dropped-{}.rcnet", std::process::id()));
    std::fs::write(&path, "<reclass version=\"65537\" type=\"x64\"><classes><class uuid=\"b\" name=\"Bag\" address=\"0\"><node type=\"Int32Node\" name=\"size\"/></class></classes></reclass>").unwrap();
    for out in [false, true] {
        for import in [true, false] {
            if out && import {
                h.state_mut().act(&ctx, Action::Panes(hexed::ui::panes::Do::Out));
                settle(&mut h, 10);
                assert_eq!(h.state().panes.layout().windows.len(), 1);
            }
            if import {
                h.input_mut().dropped_files.push(Arc::new(Dropped(path.clone())));
            } else {
                h.state_mut().run(&ctx, Cmd::ExportClasses);
            }
            settle(&mut h, 40);
            for _ in 0..600 {
                if h.query_by_label_contains("Reading").is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                h.step();
            }
            settle(&mut h, 20);
            assert!(h.state().classes.share.is_some(), "{out} {import}");
            shot(&mut h, &format!("classes-dialog-{out}-{import}"));
            let (before, docs) = (kept(&h), h.state().docs.len());
            h.state_mut().program.sent.clear();
            for t in hexed::ui::classes::keys::TABLE {
                match t.3 {
                    // It would close it, which it may.
                    hexed::ui::classes::keys::Keys::Key(Key::Escape) => {}
                    hexed::ui::classes::keys::Keys::Letter(c) => letter(&mut h, c),
                    hexed::ui::classes::keys::Keys::Key(k) => h.key_press(k),
                    hexed::ui::classes::keys::Keys::Shift(k) => h.key_press_modifiers(Modifiers::SHIFT, k),
                    hexed::ui::classes::keys::Keys::Clip(_) => [Event::Copy, Event::Cut, Event::Paste("int x;".into())].into_iter().for_each(|e| h.event(e)),
                    hexed::ui::classes::keys::Keys::Of(cmd) => {
                        let s = hexed::ui::commands::shortcut_for(cmd).filter(|s| s.logical_key != Key::Enter);
                        s.into_iter().for_each(|s| h.key_press_modifiers(s.modifiers, s.logical_key));
                    }
                }
                settle(&mut h, 2);
            }
            assert!(h.state().classes.share.is_some() && h.state().program.sent.is_empty() && !doc(&h).buffer.dirty(), "{out} {import}");
            assert_eq!((kept(&h), h.state().docs.len()), (before, docs), "{out} {import}");
            while h.state().classes.share.is_some() {
                key(&mut h, Key::Escape);
            }
        }
    }
    let _ = std::fs::remove_file(path);
}

/// All that the pane can show, for somebody to look at.
#[test]
fn pictures() {
    let (mut h, memory) = player();
    // A table of three functions, and names for what is in it.
    (0..3).for_each(|i| memory.put(DATA + 0x100 + i * 8, &(CODE + i * 0x40).to_le_bytes()));
    memory.put(HEAP + 0x120, &(HEAP + 0x140).to_le_bytes());
    memory.put(HEAP + 0x128, b"Gordon\0\0");
    let ctx = h.ctx.clone();
    for (va, name) in [(CODE, "Player::hurt"), (CODE + 0x40, "Player::turn")] {
        h.state_mut().act(&ctx, Action::Rename(va, name.into()));
    }
    change(&mut h, |v| v.stop += 1);
    settle(&mut h, 20);
    let r = |h: &H, k: &str, part: &str| at(h, k, part).center();
    for k in ["0>", "20>"] {
        let p = r(&h, k, "caret");
        click_at(&mut h, p, PointerButton::Primary);
    }
    shot(&mut h, "classes-open");
    // What is under the pointer says all of itself.
    h.hover_at(r(&h, "20>/28", ""));
    (0..60).for_each(|_| h.step());
    shot(&mut h, "classes-tip");
    for (row, name) in [("28", "unknown"), ("20>", "pointer"), ("18", "field")] {
        menu(&mut h, row);
        settle(&mut h, 20);
        shot(&mut h, &format!("classes-menu-{name}"));
        key(&mut h, Key::Escape);
    }
    let class = h.get_by_label("Class: Player").rect().center();
    click_at(&mut h, class, PointerButton::Primary);
    settle(&mut h, 20);
    shot(&mut h, "classes-picker");
    key(&mut h, Key::Escape);
    let p = r(&h, "20>", "");
    click_at(&mut h, p, PointerButton::Primary);
    keys(&mut h, "t");
    text(&mut h, "Pl");
    shot(&mut h, "classes-types");
    key(&mut h, Key::Escape);
    keys(&mut h, ";");
    text(&mut h, "who it runs after");
    shot(&mut h, "classes-comment");
    key(&mut h, Key::Enter);
    h.state_mut().act(&ctx, Action::Panes(hexed::ui::panes::Do::Fill));
    settle(&mut h, 40);
    shot(&mut h, "classes-wide");
    h.state_mut().settings.theme = "filings".into();
    settle(&mut h, 60);
    shot(&mut h, "classes-wide-light");
    h.state_mut().act(&ctx, Action::Panes(hexed::ui::panes::Do::Fill));
    settle(&mut h, 40);
    shot(&mut h, "classes-open-light");
    h.state_mut().settings.reduce_motion = true;
    h.set_size(vec2(760.0, 600.0));
    settle(&mut h, 60);
    shot(&mut h, "classes-small-light");
}

/// The same with the mouse, and the keyboard is where one goes on after each of it.
#[test]
fn menus_and_fields_give_the_keyboard_back() {
    let (mut h, _) = opened();
    menu(&mut h, "18");
    settle(&mut h, 10);
    click(&mut h, "Take int 100");
    assert!(kept(&h).source.contains("int field_18;"), "{} {}", kept(&h).source, said(&h));
    assert_eq!(focus(&h), "18");
    // What the bytes may be is taken from the foot.
    key(&mut h, Key::ArrowDown);
    click(&mut h, "Read as float: 0");
    assert!(kept(&h).source.contains("float field_1C;"), "{} {}", kept(&h).source, said(&h));
    assert_eq!(focus(&h), "1C");
    // Letters in the filter are no keys of a row, and Escape leads back to it.
    keys(&mut h, "/");
    text(&mut h, "field_18");
    assert_eq!(rows(&h), ["18"]);
    key(&mut h, Key::Escape);
    assert!(rows(&h).len() > 10 && focus(&h) == "1C", "{:?}", rows(&h));
    // Enter goes on with what the filter has left.
    keys(&mut h, "/");
    text(&mut h, "field_18");
    key(&mut h, Key::Enter);
    assert_eq!((focus(&h).as_str(), rows(&h).len()), ("18", 1));
    keys(&mut h, "/");
    key(&mut h, Key::Escape);
    assert!(rows(&h).len() > 10 && focus(&h) == "18", "{:?}", rows(&h));
    // Two keys in one frame are both heard.
    for c in ["u", ";"] {
        h.event(Event::Text(c.into()));
    }
    settle(&mut h, 6);
    text(&mut h, "life");
    key(&mut h, Key::Tab);
    // Behind the comment is the row itself. Another Escape there would lead to the bytes.
    assert!(h.state().classes.pane.editing.is_none());
    assert!(kept(&h).source.contains("unsigned int field_18; // life") || kept(&h).source.contains("uint32_t field_18; // life"), "{} {}", kept(&h).source, said(&h));
    assert_eq!(focus(&h), "18");
    // Escape takes one thing after the other away: the field, the choice of rows, and then the keyboard.
    keys_down(&mut h);
    keys(&mut h, "f");
    let now = kept(&h).source;
    assert!(now.contains("float field_18;") && now.contains("float field_1C;"), "one of them was one already: {now}");
    keys_down(&mut h);
    key(&mut h, Key::Escape);
    assert!(h.state().classes.pane.selected.is_empty());
    focus(&h);
    let pane = |h: &H| h.state().panes.focused().map(|p| p.view);
    assert_eq!(pane(&h), Some(View::Classes));
    key(&mut h, Key::Escape);
    assert_eq!((pane(&h), h.ctx.memory(|m| m.focused())), (Some(View::Bytes), Some(Id::unique("hex-view"))));
    // The address, and a mistake in it.
    click(&mut h, "Address: [game.exe+3010]");
    text(&mut h, "[game.exe+");
    key(&mut h, Key::Enter);
    shot(&mut h, "classes-address-wrong");
    key(&mut h, Key::Escape);
    focus(&h);
    // A new class wants to know where one is.
    click(&mut h, "More about the class");
    click(&mut h, "New class");
    settle(&mut h, 10);
    text(&mut h, "rcx");
    shot(&mut h, "classes-new");
    key(&mut h, Key::Enter);
    assert_eq!(kept(&h).objects.last().map(|o| (&*o.ty, &*o.at)), Some(("Class_2", "rcx")), "{:?} {}", kept(&h).objects, said(&h));
    assert_eq!(focus(&h), "0");
}

// ---------------------------------------------------------------- Without the debugger

const NEEDS: &str = "This needs the debugger. Debug it first";
/// No program has such a number, so nothing real is ever attached to from here.
const NOBODY: u32 = u32::MAX - 3;

fn only_looks(v: &mut State) {
    (v.status, v.looks, v.stop, v.pid) = (Status::Running, true, 0, NOBODY);
    (v.registers, v.frames) = (vec![], vec![]);
}

/// The first player with its class, in a program that is only looked at.
fn looked() -> (H, Arc<Fake>) {
    let (mut h, memory) = with(only_looks);
    act(&mut h, append(HERO));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    (h, memory)
}

/// Wait for the thread that watches what is on screen.
#[track_caller]
fn wait(h: &mut H, what: &str, done: impl Fn(&H) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed().as_secs() < 20, "never happened: {what}: {:?} {:?}", labels(h), h.state().messages());
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
}

fn marked(h: &H, va: u64) -> Option<String> {
    let d = doc(h);
    d.know.marks.innermost(d.live.as_ref()?.layout.offset(va)?).map(|m| hexed::re::types::read::name(&m.ty))
}

/// All that ReClass does with a program that runs is done without the debugger as well.
#[test]
fn a_program_that_is_only_looked_at_is_alive() {
    let (mut h, memory) = looked();
    memory.put(HEAP + 0x120, &(HEAP + 0x180).to_le_bytes());
    memory.put(HEAP + 0x198, &[55]);
    // Values come by themselves, and shine.
    memory.put(HEAP + 0x118, &[77]);
    let calm = |h: &H| h.state().classes.pane.memory.changed(&(HEAP + 0x118..HEAP + 0x11C)).is_none();
    assert!(calm(&h));
    wait(&mut h, "the new value", |h| labels(h).iter().any(|l| l.contains("health 77")));
    assert!(!calm(&h));
    shot(&mut h, "classes-look");
    // Pointers are unfolded, followed, and come back.
    goto(&mut h, "20");
    key(&mut h, Key::ArrowRight);
    assert!(rows(&h).contains(&"20>/18".to_string()), "{:?}", rows(&h));
    wait(&mut h, "what it points to", |h| labels(h).iter().any(|l| l.contains("health 55")));
    keys(&mut h, "o");
    assert_eq!(kept(&h).objects.iter().map(|o| o.at.as_str()).collect::<Vec<_>>(), ["[game.exe+3010]", "[[game.exe+3010]+0x20]"], "{}", said(&h));
    wait(&mut h, "the other player", |h| labels(h).iter().any(|l| l.contains("health 55")));
    // Back again.
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
    settle(&mut h, 10);
    wait(&mut h, "the first player", |h| labels(h).iter().any(|l| l.contains("health 77")));

    // The bytes say what is there, and go with an object that moves.
    assert_eq!([marked(&h, HEAP + 0x100), marked(&h, HEAP + 0x180)], [Some("Player".into()), Some("Player".into())]);
    memory.put(DATA + 0x10, &(HEAP + 0x140).to_le_bytes());
    wait(&mut h, "the object somewhere else", |h| labels(h).iter().any(|l| l.contains("health 100")));
    change(&mut h, |_| ());
    settle(&mut h, 10);
    // That one leads to the first player, so only the third is nobody's any more.
    assert_eq!([marked(&h, HEAP + 0x140), marked(&h, HEAP + 0x100), marked(&h, HEAP + 0x180)], [Some("Player".into()), Some("Player".into()), None]);
    memory.put(DATA + 0x10, &(HEAP + 0x100).to_le_bytes());
    // Its target was the first player, so that one was in sight all the time.
    wait(&mut h, "the first player again", |h| !labels(h).iter().any(|l| l.contains("health 100")));

    // A value is written by a command, and taken back by one.
    goto(&mut h, "18");
    h.state_mut().program.sent.clear();
    keys(&mut h, "=");
    text(&mut h, "7");
    key(&mut h, Key::Enter);
    assert_eq!(writes(&h), [(HEAP + 0x118, vec![7, 0, 0, 0])], "{}", said(&h));
    memory.put(HEAP + 0x118, &[7]);
    settle(&mut h, 30);
    assert_eq!((focus(&h).as_str(), h.state().messages().len()), ("18", 0), "{}", said(&h));
    wait(&mut h, "what was written", |h| labels(h).iter().any(|l| l == "health 7"));
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(writes(&h)[1..], [(HEAP + 0x118, vec![77, 0, 0, 0])]);
    memory.put(HEAP + 0x118, &[77]);
    settle(&mut h, 30);
    assert!(h.state().messages().is_empty(), "{}", said(&h));

    // Changing the class is as ever.
    goto(&mut h, "28");
    keys(&mut h, "i");
    assert!(kept(&h).source.contains("int field_28;"), "{} {}", kept(&h).source, said(&h));
}

/// Who writes a field is known from breakpoints, and only the debugger has those.
#[test]
fn what_needs_the_debugger_says_so_in_the_pane() {
    let (mut h, _) = looked();
    goto(&mut h, "18");
    h.state_mut().program.sent.clear();
    #[track_caller]
    fn heard(h: &mut H, how: &str) {
        settle(h, 5);
        assert_eq!(h.state().messages(), [NEEDS], "{how}");
        assert!(h.query_all_by_label("Debug it").count() == 2, "{how}: {:?}", labels(h));
        assert!(h.state().program.sent.is_empty() && h.state().classes.pane.who.is_none() && h.state().debug.breakpoints.is_empty(), "{how}");
        assert!(!labels(h).iter().any(|l| l.contains("has written it yet")), "{how}");
        // Messages leave after some seconds.
        (0..600).for_each(|_| h.step());
        assert!(h.state().messages().is_empty());
    }
    for c in ["w", "W"] {
        keys(&mut h, c);
        heard(&mut h, c);
        assert_eq!(focus(&h), "18");
    }
    press(&mut h, Key::F9);
    heard(&mut h, "F9");
    let ctx = h.ctx.clone();
    for c in [Cmd::WhoWrites, Cmd::WhoUses, Cmd::ToggleBreakpoint, Cmd::BreakOnWrite, Cmd::BreakOnUse] {
        h.state_mut().run(&ctx, c);
        heard(&mut h, &format!("{c:?}"));
    }
    let dot = at(&h, "18", "dot").center();
    click_at(&mut h, dot, PointerButton::Primary);
    heard(&mut h, "the dot");
    for label in ["Who writes this", "Who uses this", "Stop when it is written"] {
        menu(&mut h, "18");
        settle(&mut h, 10);
        if label == "Who writes this" {
            shot(&mut h, "classes-look-menu");
        }
        click_part(&mut h, label);
        if label == "Who writes this" {
            shot(&mut h, "classes-look-needs");
        }
        heard(&mut h, label);
    }
    // Large and small ones are the same.
    goto(&mut h, "28");
    keys(&mut h, "w");
    heard(&mut h, "bytes");
    // Registers belong to a stop.
    act(&mut h, Act::Open { at: "rcx".into(), ty: "Player".into() });
    settle(&mut h, 10);
    assert!(labels(&h).iter().any(|l| l == NEEDS) && h.query_all_by_label("Debug it").count() == 2, "{:?}", labels(&h));
    shot(&mut h, "classes-look-registers");
    // The debugger has let go of it, and it is looked at from now on: a question that was open is over.
    let (mut h, _) = player();
    goto(&mut h, "18");
    keys(&mut h, "w");
    assert!(h.state().classes.pane.who.is_some());
    change(&mut h, only_looks);
    settle(&mut h, 10);
    assert!(h.state().classes.pane.who.is_none());
}

/// Windows decides whether the program can be written to, and the program where.
#[test]
fn what_cannot_be_written_while_looking_is_said() {
    let (mut h, memory) = looked();
    let one = |h: &mut H| {
        h.state_mut().program.sent.clear();
        let steps = steps_done(h);
        goto(h, "18");
        keys(h, "=");
        text(h, "7");
        key(h, Key::Enter);
        settle(h, 30);
        assert_eq!((writes(h), steps_done(h)), (vec![], steps));
        assert_eq!(focus(h), "18", "and the row has the keyboard again");
        h.state().messages().iter().map(|m| m.to_string()).collect::<Vec<_>>()
    };
    change(&mut h, |v| v.readonly = true);
    settle(&mut h, 5);
    says(&h, "health 100");
    assert_eq!(one(&mut h), ["Windows does not let hexed write there"]);
    shot(&mut h, "classes-look-readonly");
    (0..600).for_each(|_| h.step());
    // A page that is closed to the program is opened by the debugger alone.
    change(&mut h, |v| {
        v.readonly = false;
        let mut all = v.regions.to_vec();
        all[2].write = false;
        v.regions = all.into();
    });
    settle(&mut h, 5);
    assert_eq!(one(&mut h), [format!("The memory at {:X} cannot be written", HEAP + 0x118)]);
    assert_eq!(memory.0.lock().unwrap()[&HEAP][0x118], 100);
}

/// Breakpoints wait for the debugger while the program is only looked at, and speak of its classes all the same.
#[test]
fn a_renamed_class_is_renamed_in_what_waits() {
    let (mut h, _) = looked();
    let ask = "[game.exe+3010]:Player.health < 5";
    let one = |place| Breakpoint { condition: ask.into(), ..Breakpoint::at(place) };
    let all = [one(Place::Module("game.exe".into(), 0x1000)), one(Place::Path("[game.exe+3010]:Player.id".into())), one(Place::Module("other.exe".into(), 0x1000))];
    let conditions = |h: &H| h.state().debug.breakpoints.iter().map(|b| (b.condition.contains("Hero"), matches!(&b.place, Place::Path(p) if p.contains("Hero")))).collect::<Vec<_>>();
    h.state_mut().program.sent.clear();
    // The last program that was started was another one, or this one, or nobody knows.
    let started = |p: &str| hexed::ui::debug::Origin::Launch(hexed::dbg::Launch { program: p.into(), ..Default::default() });
    for (origin, renamed) in [(None, [(true, false), (true, true), (true, false)]), (Some(started("C:/samples/game.exe")), [(true, false), (true, true), (true, false)]), (Some(started("C:/samples/other.exe")), [(true, false), (false, false), (false, false)])] {
        h.state_mut().debug.state.origin = origin;
        h.state_mut().debug.breakpoints = all.to_vec();
        act(&mut h, Act::RenameClass { old: "Player".into(), new: "Hero".into() });
        assert_eq!(conditions(&h), renamed);
        assert!(kept(&h).source.contains("struct Hero {"));
        settle(&mut h, 3);
        goto(&mut h, "18");
        chord(&mut h, Modifiers::COMMAND, Key::Z);
        assert!(kept(&h).source.contains("struct Player {"), "{}", said(&h));
        assert_eq!(h.state().debug.breakpoints, all);
    }
    assert!(h.state().program.sent.is_empty(), "{:?}", h.state().program.sent);
}

/// Click a row where nothing else is, with what is held down meanwhile.
fn click_row(h: &mut H, row: &str, held: Modifiers) {
    let r = at(h, row, "");
    let pos = pos2(r.left() + 60.0, r.center().y);
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event_modifiers(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: held }, held);
        h.step();
    }
    settle(h, 6);
}

fn selected(h: &H) -> Vec<String> {
    h.state().classes.pane.selected.iter().map(|k| k.0.to_string()).collect()
}

/// Shift chooses all rows up to the one that is clicked, and Ctrl one more or one less.
#[test]
fn rows_are_chosen_with_the_mouse() {
    let (mut h, _) = opened();
    click_row(&mut h, "10", Modifiers::NONE);
    assert!(selected(&h).is_empty());
    click_row(&mut h, "28", Modifiers::SHIFT);
    assert_eq!((selected(&h), focus(&h).as_str()), (vec!["10".into(), "18".into(), "20".into(), "28".into()], "28"));
    shot(&mut h, "classes-chosen");
    // From the same row on, in the other direction.
    click_row(&mut h, "8", Modifiers::SHIFT);
    assert_eq!(selected(&h), ["10", "8"]);
    click_row(&mut h, "20", Modifiers::NONE);
    assert!(selected(&h).is_empty());
    click_row(&mut h, "30", Modifiers::COMMAND);
    click_row(&mut h, "40", Modifiers::COMMAND);
    assert_eq!((selected(&h), focus(&h).as_str()), (vec!["20".into(), "30".into(), "40".into()], "40"));
    click_row(&mut h, "30", Modifiers::COMMAND);
    assert_eq!((selected(&h), focus(&h).as_str()), (vec!["20".into(), "40".into()], "40"));
    keys(&mut h, "i");
    let now = kept(&h).source;
    assert!(now.contains("int field_20;") && now.contains("int field_40;") && !now.contains("field_30"), "{now}");
    assert_eq!(steps_done(&h), 1);
}

/// What an object begins with is at its address as well, and is an object of its own.
#[test]
fn what_begins_at_the_same_place_is_another_object() {
    for (source, first) in [("struct Base {\n    int a;\n    int b;\n};\nstruct Derived : Base {\n    int c;\n};", "0"), ("struct Base {\n    int a;\n    int b;\n};\nstruct Derived {\n    Base base;\n    int c;\n};", "0")] {
        let (mut h, _) = program();
        act(&mut h, append(source));
        act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Derived".into() });
        chord(&mut h, Modifiers::COMMAND, Key::M);
        settle(&mut h, 30);
        let tabs = |h: &H| kept(h).objects.iter().map(|o| (o.at.clone(), o.ty.clone())).collect::<Vec<_>>();
        let both = ["Derived", "Base"].map(|ty| ("[game.exe+3010]".to_string(), ty.to_string()));
        assert_eq!(tabs(&h), both[..1]);
        key(&mut h, Key::Home);
        assert_eq!(focus(&h), first);
        // Unfolded, as it is to be found again.
        key(&mut h, Key::ArrowRight);
        let whole = rows(&h);
        keys(&mut h, "o");
        assert_eq!(tabs(&h), both, "{}", said(&h));
        assert_eq!((rows(&h), focus(&h).as_str()), (vec!["0".to_string(), "4".into()], "0"));
        chord(&mut h, Modifiers::ALT, Key::ArrowLeft);
        assert_eq!((rows(&h), focus(&h).as_str()), (whole.clone(), "0"));
        assert!(h.state().classes.pane.open.contains(&Row("0".into())));
        chord(&mut h, Modifiers::ALT, Key::ArrowRight);
        assert_eq!(rows(&h).len(), 2);
        chord(&mut h, Modifiers::ALT, Key::ArrowLeft);
        // The same again only brings its tab up.
        keys(&mut h, "o");
        assert_eq!((tabs(&h).len(), rows(&h).len()), (2, 2));
        shot(&mut h, "classes-same-place");
        // The change is made in the one that is in front, and seen in both.
        keys(&mut h, "n");
        text(&mut h, "first");
        key(&mut h, Key::Enter);
        assert!(kept(&h).source.contains("int first;"), "{}", kept(&h).source);
        // Renamed, it is still found where it was.
        act(&mut h, Act::RenameClass { old: "Base".into(), new: "Root".into() });
        settle(&mut h, 5);
        chord(&mut h, Modifiers::ALT, Key::ArrowLeft);
        assert_eq!(rows(&h), whole);
        chord(&mut h, Modifiers::ALT, Key::ArrowRight);
        assert_eq!((rows(&h).len(), focus(&h).as_str()), (2, "0"));
    }
}

/// What shares its place with others is told from them by its name. With another one it is still the same row.
#[test]
fn a_renamed_alternative_keeps_the_keyboard() {
    let (mut h, _) = program();
    act(&mut h, append("struct Mixed {\n    union {\n        int i;\n        double f;\n        char c[8];\n    } u;\n    int x : 3;\n    int y : 5;\n    int z : 8;\n    union {\n        int one;\n        int many[2];\n    };\n};"));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Mixed".into() });
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    key(&mut h, Key::Home);
    key(&mut h, Key::ArrowRight);
    assert_eq!(rows(&h)[..4], ["0", "0/0:i", "0/0:f", "0/0:c"].map(String::from), "{:?}", rows(&h));
    let second = |h: &mut H, key: &str| click_row(h, key, Modifiers::NONE);

    for (from, to, declared) in [("0/0:f", "0/0:ratio", "double ratio;"), ("8:y", "8:other", "int other : 5;")] {
        let before = (kept(&h).source, rows(&h));
        second(&mut h, from);
        keys(&mut h, "n");
        text(&mut h, to.rsplit(':').next().unwrap());
        key(&mut h, Key::Enter);
        assert!(kept(&h).source.contains(declared), "{}", kept(&h).source);
        assert_eq!((focus(&h).as_str(), rows(&h).len()), (to, before.1.len()));
        chord(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!((kept(&h).source == before.0, focus(&h).as_str()), (true, from));
        chord(&mut h, Modifiers::COMMAND, Key::Y);
        assert_eq!(focus(&h), to);
        // Tab goes on in the same field, to its value and then to its type.
        keys(&mut h, "n");
        text(&mut h, "last");
        key(&mut h, Key::Tab);
        key(&mut h, Key::Tab);
        let e = h.state().classes.pane.editing.clone().unwrap_or_else(|| panic!("nothing is open: {}", said(&h)));
        assert_eq!((e.cell.what, &*e.cell.key.0), (classes::model::Part::Type, &*format!("{}:last", from.split(':').next().unwrap())));
        key(&mut h, Key::Escape);
        assert_eq!(focus(&h), &*e.cell.key.0);
    }
    shot(&mut h, "classes-alternatives");
    // A pointer has another key as well.
    second(&mut h, "0/0:last");
    keys(&mut h, "t");
    text(&mut h, "Mixed *");
    key(&mut h, Key::Enter);
    assert_eq!(focus(&h), "0/0:last>", "{} {}", kept(&h).source, said(&h));
}

/// Whoever takes what is said of bytes gets just that, and no other type.
#[test]
fn what_is_taken_is_what_was_said() {
    let (mut h, memory) = begun();
    memory.put(HEAP + 0x108, &[1, 0, 0, 0, 0, 0, 0xC0, 0x3F]);
    memory.put(HEAP + 0x128, b"Hello, world\0");
    text(&mut h, "[game.exe+3010]");
    key(&mut h, Key::Enter);
    goto(&mut h, "8");
    shot(&mut h, "classes-two-numbers");
    // Of eight bytes the foot reads the first four as a whole number.
    for (label, ty) in [("Read as int: 1", "int32_t field_8;"), ("Read as uint: 1", "uint32_t field_8;")] {
        click(&mut h, label);
        let now = kept(&h).source;
        assert!(now.contains(&format!(" {ty}")), "{now} {}", said(&h));
        chord(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!((kept(&h).source.as_str(), focus(&h).as_str()), ("", "8"));
    }
    goto(&mut h, "28");
    click(&mut h, "Read as text: \"Hello, world\"");
    assert!(kept(&h).source.contains("char text_28[13];") || kept(&h).source.contains("char field_28[13];"), "{} {}", kept(&h).source, said(&h));
    chord(&mut h, Modifiers::COMMAND, Key::Z);

    // Two numbers are two fields, by the menu and by the key, and one step.
    menu(&mut h, "8");
    settle(&mut h, 10);
    shot(&mut h, "classes-two-numbers-menu");
    click(&mut h, "Take int 1, float 1.5");
    let two = kept(&h).source;
    assert!(two.contains(" int field_8;") && two.contains("float field_C;"), "{two} {}", said(&h));
    assert_eq!((steps_done(&h), focus(&h).as_str()), (1, "8"));
    says(&h, "field_C 1.5");
    chord(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(kept(&h).source, "");
    keys(&mut h, "a");
    assert_eq!(kept(&h).source, two);
}

/// The functions of a table are no fields, but they have names, which every other view knows as well.
#[test]
fn a_virtual_function_gets_a_name() {
    let (mut h, memory) = program();
    memory.put(DATA + 0x100, &CODE.to_le_bytes());
    memory.put(DATA + 0x108, &(CODE + 0x40).to_le_bytes());
    act(&mut h, append(HERO));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 30);
    key(&mut h, Key::Home);
    key(&mut h, Key::ArrowRight);
    settle(&mut h, 10);
    let all: Vec<_> = rows(&h).into_iter().filter(|k| k.starts_with("0>/")).collect();
    assert_eq!(all.len(), 2, "{:?}", rows(&h));
    click_row(&mut h, &all[1], Modifiers::NONE);
    let before = kept(&h);
    keys(&mut h, "t");
    assert_eq!(said(&h), "Only the name of the function can be changed here");
    keys(&mut h, "n");
    text(&mut h, "strike");
    shot(&mut h, "classes-function");
    key(&mut h, Key::Enter);
    settle(&mut h, 60);
    assert_eq!((focus(&h), &kept(&h).source), (all[1].clone(), &before.source), "it is no part of the class");
    let image = doc(&h).image.clone().unwrap();
    assert_eq!(image.name_at(CODE + 0x40), Some("strike"), "{:?} {}", kept(&h), said(&h));
    assert!(labels(&h).iter().any(|l| l.contains("strike")), "{:?}", labels(&h));
    shot(&mut h, "classes-function-named");
    // The menu has it too, with the name to begin with, and an empty one gives the old one back.
    menu(&mut h, &all[1]);
    settle(&mut h, 10);
    click_part(&mut h, "Name the function");
    assert_eq!(h.state().classes.pane.editing.as_ref().map(|e| e.text.as_str()), Some("strike"), "{}", said(&h));
    chord(&mut h, Modifiers::COMMAND, Key::A);
    key(&mut h, Key::Backspace);
    key(&mut h, Key::Enter);
    settle(&mut h, 60);
    assert_ne!(doc(&h).image.as_ref().unwrap().name_at(CODE + 0x40), Some("strike"));
}

/// Three keys open the same small field in the head, which says what it is for.
#[test]
fn a_field_in_the_head_says_what_it_is_for() {
    let (mut h, _) = player();
    goto(&mut h, "18");
    let field = |h: &H, what: &str, name: &str| {
        says(h, what);
        let r = |id: Id| h.ctx.read_response(id).unwrap().rect;
        let (label, field) = (h.get_by_label(what).rect(), r(Id::unique("classes-cell")));
        assert!(label.contains_rect(field.shrink(1.0)) && field.left() - label.left() > 30.0, "{name}: {label:?} {field:?}");
    };
    keys(&mut h, "g");
    field(&h, "Go to", "goto");
    shot(&mut h, "classes-box-goto");
    key(&mut h, Key::Escape);
    key(&mut h, Key::Insert);
    field(&h, "Insert bytes at 18", "insert");
    shot(&mut h, "classes-box-insert");
    // Offsets are hex and this is not, so it says what the digits mean, either way.
    let form = |h: &H| labels(h).into_iter().find(|l| l.starts_with("= "));
    assert_eq!(form(&h), None, "8 is 8");
    for (typed, means) in [("10", Some("= 0xA")), ("0x10", Some("= 16")), ("0x", None)] {
        chord(&mut h, Modifiers::COMMAND, Key::A);
        text(&mut h, typed);
        assert_eq!(form(&h).as_deref(), means, "{typed}");
        field(&h, "Insert bytes at 18", "insert");
        shot(&mut h, &format!("classes-box-insert-{typed}"));
    }
    key(&mut h, Key::Escape);
    click(&mut h, "More about the class");
    click_part(&mut h, "Size…");
    settle(&mut h, 6);
    field(&h, "Class size", "size");
    assert_eq!(form(&h).as_deref(), Some("= 48"));
    shot(&mut h, "classes-box-size");
    key(&mut h, Key::Escape);
    assert_eq!(focus(&h), "18");
}

/// In a window without room for a column of its own the pane slides over the others, or it fills the window. Escape
/// is for the field with the keyboard first, and only then for the pane.
#[test]
fn escape_is_for_the_field_and_then_for_the_pane() {
    // With a column of its own it stays where it is.
    for (width, filled) in [(1100.0, false), (1100.0, true), (1440.0, false)] {
        let mut h = blank([width, 860.0]);
        h.state_mut().add(Buffer::from_vec((0..=255).collect()));
        settle(&mut h, 10);
        chord(&mut h, Modifiers::COMMAND, Key::M);
        settle(&mut h, 30);
        text(&mut h, "10");
        key(&mut h, Key::Enter);
        if filled {
            let ctx = h.ctx.clone();
            h.state_mut().act(&ctx, Action::Panes(hexed::ui::panes::Do::Fill));
        }
        settle(&mut h, 40);
        let wide = |h: &H| h.state().panes.rect(View::Classes.id()).map(|r| r.1.width());
        let was = wide(&h).unwrap();
        assert!(filled == (was > 800.0) && was > 250.0, "{was}");
        let row = focus(&h);
        // A name, which has all keys for itself, the filter, which has not, and going to an offset.
        for k in ["n", "/", "g"] {
            keys(&mut h, k);
            text(&mut h, "ab");
            if k == "n" {
                shot(&mut h, &format!("classes-escape-{width}{}", if filled { "-filled" } else { "" }));
            }
            key(&mut h, Key::Escape);
            settle(&mut h, 40);
            assert_eq!((wide(&h), focus(&h), h.state().classes.pane.editing.is_none()), (Some(was), row.clone(), true), "{k}, {width}, filled: {filled}");
            assert_eq!(h.state().panes.focused().map(|p| p.view), Some(View::Classes), "{k}, {width}, filled: {filled}");
        }
        assert!(h.state().docs[0].project.source.is_empty() && !h.state().docs[0].buffer.dirty());
        key(&mut h, Key::Escape);
        settle(&mut h, 40);
        assert_eq!(wide(&h).is_none_or(|w| w < was - 100.0), width < 1200.0, "the next one is for the pane: {:?} of {was}", wide(&h));
        assert!(!h.state().docs[0].buffer.dirty());
    }
}

/// The menu of the class and what it opens take the keyboard, and it comes back to the row.
#[test]
fn the_menu_of_the_class_gives_the_keyboard_back() {
    let (mut h, _) = player();
    goto(&mut h, "18");
    let choose = |h: &mut H, what: &str| {
        click(h, "More about the class");
        settle(h, 6);
        click_part(h, what);
        settle(h, 10);
    };
    for what in ["Work out its fields", "Show addresses", "Duplicate"] {
        choose(&mut h, what);
        assert_eq!(focus(&h), "18", "after {what}");
        keys(&mut h, "n");
        assert!(h.state().classes.pane.editing.is_some(), "the next key is one of the row, after {what}");
        key(&mut h, Key::Escape);
    }
    // Nothing was chosen.
    click(&mut h, "More about the class");
    key(&mut h, Key::Escape);
    settle(&mut h, 10);
    assert_eq!(focus(&h), "18");
    click(&mut h, "Class: Player");
    key(&mut h, Key::Escape);
    settle(&mut h, 10);
    assert_eq!(focus(&h), "18");
    // What was chosen leads to another pane, and the next key is for that one.
    choose(&mut h, "Find objects like it");
    settle(&mut h, 20);
    let pane = |h: &H| h.state().panes.focused().map(|p| p.view);
    assert_eq!(pane(&h), Some(View::Search), "{}", said(&h));
    key(&mut h, Key::ArrowDown);
    assert_eq!((h.state().classes.pane.focus.clone(), h.ctx.memory(|m| m.has_focus(draw::row_id(&Row("18".into()))))), (Some(Row("18".into())), false));
    chord(&mut h, Modifiers::COMMAND, Key::M);
    settle(&mut h, 10);
    assert_eq!((pane(&h), focus(&h)), (Some(View::Classes), "18".into()));
    // The dialog has all keys while it is there.
    choose(&mut h, "Export");
    assert!(h.state().classes.share.is_some(), "{}", said(&h));
    let before = kept(&h);
    keys(&mut h, "f");
    assert_eq!(kept(&h), before);
    key(&mut h, Key::Escape);
    settle(&mut h, 30);
    assert!(h.state().classes.share.is_none());
    assert_eq!(focus(&h), "18");
    // What opens a field of its own keeps the keyboard there.
    choose(&mut h, "Rename the class");
    text(&mut h, "Hero");
    key(&mut h, Key::Enter);
    assert!(kept(&h).source.contains("struct Hero"), "{}", kept(&h).source);
    assert_eq!(focus(&h), "18");
}
