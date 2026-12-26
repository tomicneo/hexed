//! Changing classes and values: what each key does to a row, what goes with it, and how it is taken back.
//! The rows are made by hand here, as the pane would show them. PNGs go to `shots/know-editing-*.png`.
mod dll;
mod window;
use hexed::{
    dbg::{Armed, Batch, Breakpoint, Command, Module, Past, Place, Reason, Status, Then, Trigger, View as State, moment::When},
    re::{
        know::{Object, Project},
        source::amend::{self, At, Op, What, Yours},
    },
    ui::{
        classes::{
            Act, Pane, edit,
            commit::{self, Step},
            keys::{self, Do, Keys, TABLE},
            menu,
            model::{Cell, Choice, For, Key as Way, Part, Pinned},
            rows::{Plan, Row, Shown},
        },
        commands::{set_hands, shortcut_for},
        debug::StandIn,
    },
};
use eframe::egui::{Order, Sense};
use std::path::Path;
use window::{game::*, *};

const FIRST: u64 = HEAP + 0x100;
const PLAYER: &str = "struct Player {\n    int64_t table;\n    int id;\n    float speed; // metres in a second\n    BYTE unknown_10[8];\n    int health;\n    BYTE unknown_1C[4];\n    Player *target;\n    BYTE unknown_28[8];\n};";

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

fn change(h: &mut H, f: impl FnOnce(&mut State)) {
    let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
    let mut v = (*s.view).clone();
    v.revision += 1;
    f(&mut v);
    s.view = v.into();
}

/// A program with a player that is open, by the pointer to it.
fn player() -> (H, Arc<Fake>) {
    let (mut h, memory) = program();
    act(&mut h, append(PLAYER));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    settle(&mut h, 5);
    assert_eq!(kept(&h).objects[0], Object { ty: "Player".into(), at: kept(&h).objects[0].at.clone(), ..Default::default() });
    (h, memory)
}

fn yours(h: &H) -> Yours {
    let d = doc(h);
    Yours::read(&d.project.source, &amend::others(&d.know.types), 8)
}

fn blank_row(key: String, offset: u32, len: u32) -> Row {
    let (key, class) = (Way(key.into()), Arc::from(""));
    Row { key, depth: 0, what: Shown::Unknown, class, at: At { offset, len, name: String::new() }, offset, va: None, ty: Type::Prim(Prim::Hex(len as u8)), bits: None, name: "".into(), comment: "".into(), locked: None, from: None }
}

/// The rows of an object with nothing unfolded.
fn rows(h: &H, class: &str, va: u64) -> Vec<Row> {
    let y = yours(h);
    let types = y.types();
    let mut out = vec![];
    for p in &y.class(class).unwrap().pieces {
        let mut next = p.offset;
        while next < p.offset + p.size {
            // As far as the next place where eight of them are aligned.
            let (at, n) = (next, if p.what == What::Unknown { (8 - next % 8).min(p.offset + p.size - next) } else { p.size });
            next += n;
            let mut r = blank_row(format!("{at:X}"), at, n);
            (r.class, r.va, r.comment, r.locked) = (class.into(), Some(va + at as u64), p.comment.as_str().into(), p.locked);
            if p.what != What::Unknown {
                (r.ty, r.bits, r.name, r.at.name) = (p.ty.clone(), p.bits, p.name.as_str().into(), p.name.clone());
                r.what = match types.strip(&p.ty) {
                    _ if p.what == What::Gap => Shown::Gap,
                    Type::Pointer(t) if **t == Type::Function => Shown::Call,
                    Type::Pointer(_) => Shown::Pointer,
                    Type::Array(t, _) if !matches!(**t, Type::Prim(Prim::Char(_))) => Shown::Group,
                    _ => Shown::Field,
                };
                if r.what == Shown::Pointer {
                    r.key = Way(format!("{at:X}>").into());
                }
            }
            out.push(r);
        }
    }
    out
}

/// Bytes that nobody has said anything about.
fn raw(va: u64, n: u32) -> Vec<Row> {
    (0..n).step_by(8).map(|at| Row { va: Some(va + at as u64), ..blank_row(format!("{at:X}"), at, 8) }).collect()
}

/// Do what a key asks for, on one row.
fn on(h: &mut H, rows: &Vec<Row>, key: &str, what: Do) {
    let ctx = h.ctx.clone();
    h.state_mut().classes.pane.focus = Some(Way(key.into()));
    keys::perform(h.state_mut(), &ctx, rows, what);
}

fn source(h: &H) -> String {
    kept(h).source
}

fn steps(h: &H) -> usize {
    h.state().classes.history.done.len()
}

fn said(h: &H) -> String {
    h.state().messages().last().map_or(String::new(), |s| s.to_string())
}

#[test]
fn a_key_on_unknown_bytes_makes_a_class() {
    let (mut h, _) = program();
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: String::new() });
    let (before, bytes) = (kept(&h), raw(FIRST, 0x80));
    on(&mut h, &bytes, "18", Do::Int);
    let made = kept(&h);
    assert_eq!((made.objects.len(), &*made.objects[0].ty, steps(&h)), (1, "Class_1", 1), "{}", said(&h));
    let c = yours(&h).class("Class_1").unwrap();
    let field = c.pieces.iter().find(|p| p.offset == 0x18).unwrap();
    assert_eq!((c.size, field.what, field.size), (0x80, What::Field, 4), "{}", made.source);
    // Class and object are one step.
    act(&mut h, Act::Undo);
    assert_eq!(kept(&h), before);
    act(&mut h, Act::Redo);
    assert_eq!(kept(&h), made);
    act(&mut h, Act::Redo);
    assert_eq!(said(&h), "Nothing to redo here");

    // A pointer, and once more a class for what it points to.
    settle(&mut h, 3);
    let bytes = rows(&h, "Class_1", FIRST);
    on(&mut h, &bytes, "20", Do::Pointer);
    assert!(source(&h).contains("void *"), "{}", source(&h));
    let (now, before) = (rows(&h, "Class_1", FIRST), kept(&h));
    on(&mut h, &now, "20>", Do::Pointer);
    let y = yours(&h);
    let c = y.class("Class_1").unwrap();
    let ty = &c.pieces.iter().find(|p| p.offset == 0x20).unwrap().ty;
    assert_eq!(*ty, Type::Pointer(Box::new(named("Class_2"))), "{}", source(&h));
    assert_eq!((y.class("Class_2").unwrap().size, steps(&h)), (0x80, 3));
    act(&mut h, Act::Undo);
    assert_eq!(kept(&h), before);
    // What was found by a pointer that is no field of anything yet cannot say so.
    let below = Row { from: Some(("".into(), At::default())), ..blank_row("20>/8".into(), 8, 8) };
    on(&mut h, &vec![below], "20>/8", Do::Int);
    assert_eq!((said(&h).as_str(), steps(&h)), ("Make a class for the bytes around the pointer first", 2));
}

#[test]
fn what_is_in_the_way_is_asked_about() {
    let (mut h, _) = player();
    let before = kept(&h);
    let all = rows(&h, "Player", FIRST);
    let n = steps(&h);
    let wide = |all: &[Row]| {
        let r = all.iter().find(|r| r.offset == 0x10).unwrap();
        Act::Change { class: "Player".into(), ops: vec![Op::Type { at: r.at.clone(), ty: "char[12]".into(), over: amend::Over::Refuse }], expect: Default::default(), say: "" }
    };
    act(&mut h, wide(&all));
    assert_eq!(kept(&h), before);
    let choice = h.state().classes.pane.choice.clone().expect("a choice");
    assert_eq!((choice.text.as_str(), choice.ways.iter().map(|w| w.0).collect::<Vec<_>>()), ("This would cover health at +18", vec!["Cover it", "Move the rest"]));
    on(&mut h, &vec![], "", Do::Escape);
    assert!(h.state().classes.pane.choice.is_none() && kept(&h) == before, "Escape changes nothing");
    act(&mut h, choice.ways[0].1.clone());
    assert!(h.state().classes.pane.choice.is_none() && !source(&h).contains("health"), "{}", source(&h));
    act(&mut h, Act::Undo);
    assert_eq!(kept(&h), before, "to the last byte");
    act(&mut h, choice.ways[1].1.clone());
    let c = yours(&h).class("Player").unwrap();
    assert_eq!(c.pieces.iter().find(|p| p.name == "health").map(|p| p.offset), Some(0x1C), "{}", source(&h));
    assert_eq!(steps(&h), n + 1);
}

#[test]
fn many_rows_are_one_step() {
    let (mut h, _) = player();
    let ctx = h.ctx.clone();
    act(&mut h, append("struct Bag {\n    BYTE unknown_0[32];\n    int last;\n};"));
    let (all, before, n) = (rows(&h, "Bag", FIRST), kept(&h), steps(&h));
    // Nothing is chosen, so an arrow only shows where one is.
    h.state_mut().classes.pane.focus = None;
    keys::perform(h.state_mut(), &ctx, &all, Do::Down);
    assert_eq!(h.state().classes.pane.focus, Some(Way("0".into())));
    keys::perform(h.state_mut(), &ctx, &all, Do::Extend(1));
    keys::perform(h.state_mut(), &ctx, &all, Do::Extend(1));
    assert_eq!(h.state().classes.pane.selected.iter().map(|k| k.0.to_string()).collect::<Vec<_>>(), ["0", "10", "8"]);
    keys::perform(h.state_mut(), &ctx, &all, Do::Float);
    let fields = |h: &H| yours(h).class("Bag").unwrap().pieces.iter().filter(|p| p.what == What::Field).map(|p| (p.offset, p.size)).collect::<Vec<_>>();
    assert_eq!((fields(&h), steps(&h)), (vec![(0, 4), (8, 4), (0x10, 4), (0x20, 4)], n + 1), "{}", source(&h));
    // One name for three of them says nothing.
    keys::perform(h.state_mut(), &ctx, &all, Do::Name);
    assert!(said(&h).starts_with("Only one field can get a name") && h.state().classes.pane.editing.is_none());
    // All of them back, in one go.
    let now = rows(&h, "Bag", FIRST);
    h.state_mut().classes.pane.selected = ["0", "8", "10", "4"].map(|k| Way(k.into())).into();
    on(&mut h, &now, "0", Do::Unknown);
    assert_eq!((fields(&h), steps(&h)), (vec![(0x20, 4)], n + 2), "{}", source(&h));
    act(&mut h, Act::Undo);
    act(&mut h, Act::Undo);
    assert_eq!(kept(&h), before);
    // Fields of two classes are not one change.
    let mut mixed = rows(&h, "Bag", FIRST);
    mixed[0].class = "Player".into();
    h.state_mut().classes.pane.selected = ["0", "8"].map(|k| Way(k.into())).into();
    on(&mut h, &mixed, "0", Do::Int);
    assert_eq!((said(&h).as_str(), steps(&h)), ("These belong to different classes. Choose fields of one", n));
}

/// Another file may have a class of that name with the same bytes in it, and nobody asked about that one.
#[test]
fn a_choice_is_about_the_file_it_was_offered_for() {
    let mut h = files();
    let text = "struct Class_1 {\n    int first;\n    BYTE unknown_4[4];\n    int second;\n    BYTE unknown_C[4];\n};";
    for i in [1, 0] {
        h.state_mut().active = i;
        act(&mut h, append(text));
    }
    let wide = Act::Change { class: "Class_1".into(), ops: vec![Op::Type { at: At { offset: 4, len: 4, name: String::new() }, ty: "int64_t".into(), over: amend::Over::Refuse }], expect: Default::default(), say: "" };
    let sources = |h: &H| h.state().docs.iter().map(|d| d.project.source.clone()).collect::<Vec<_>>();
    let before = sources(&h);
    act(&mut h, wide.clone());
    let choice = h.state().classes.pane.choice.clone().expect("a choice");
    // Even if it was clicked in the very frame in which the other file came up.
    h.state_mut().active = 1;
    act(&mut h, choice.ways[0].1.clone());
    assert_eq!((sources(&h) == before, said(&h).as_str()), (true, "That was about another file. Nothing was changed"));
    // It goes away with the file.
    h.state_mut().active = 0;
    act(&mut h, wide.clone());
    settle(&mut h, 3);
    assert!(h.state().classes.pane.choice.is_some(), "nothing has come between");
    h.state_mut().active = 1;
    h.step();
    assert!(h.state().classes.pane.choice.is_none());
    h.state_mut().active = 0;
    act(&mut h, wide);
    let choice = h.state().classes.pane.choice.clone().expect("a choice");
    act(&mut h, choice.ways[0].1.clone());
    let now = sources(&h);
    assert!(!now[0].contains("second") && now[1] == before[1], "{now:?}");
}

/// Pressed again, a key goes on to the next one of its kind.
#[test]
fn a_key_goes_through_its_kinds() {
    let (mut h, _) = player();
    let mut go = |at: u32, what: Do| {
        let all = rows(&h, "Player", FIRST);
        let key = all.iter().find(|r| r.offset == at).unwrap().key.clone();
        on(&mut h, &all, &key.0, what);
        let y = yours(&h);
        let c = y.class("Player").unwrap();
        let p = c.pieces.iter().find(|p| p.offset == at).unwrap();
        if p.what == What::Field { y.source()[p.decl.clone()].split_whitespace().collect::<Vec<_>>().join(" ") } else { "unknown".into() }
    };
    let mut run = |at, what, n: usize| (0..n).map(|_| go(at, what)).collect::<Vec<_>>();
    let is = |got: Vec<String>, want: &[&str]| {
        for (g, w) in got.iter().zip(want) {
            assert!(g.starts_with(w), "{got:?} instead of {want:?}");
        }
        assert_eq!(got.len(), want.len());
    };
    is(run(0x10, Do::Int, 5), &["int ", "int64_t ", "int16_t ", "int8_t ", "int "]);
    is(run(0x10, Do::Unsigned, 2), &["uint32_t ", "uint64_t "]);
    is(run(0x10, Do::Float, 3), &["float ", "double ", "float "]);
    is(run(0x10, Do::Vector, 1), &["float "]);
    is(run(0x10, Do::Hex, 1), &["unknown"]);
    is(run(0x10, Do::Bool, 1), &["bool "]);
    is(run(0x10, Do::Unknown, 1), &["unknown"]);
    is(run(0x28, Do::Text, 3), &["char ", "WCHAR ", "char "]);
}

#[test]
fn a_class_is_renamed_wherever_it_is_said() {
    let (mut h, _) = player();
    act(&mut h, append("struct Team {\n    Player *lead;\n    Player all[2]; // each Player\n};"));
    let ctx = h.ctx.clone();
    let point = Breakpoint { condition: "Player.health > 3".into(), log: "{[game.exe+3010]:Player.health}".into(), ..Breakpoint::at(Place::Module("game.exe".into(), 0x1000)) };
    change(&mut h, |v| v.breakpoints = vec![Armed { id: 1, spec: point.clone(), address: None, hits: 0, error: String::new() }]);
    h.state_mut().act(&ctx, Action::Keep("[game.exe+3010]:Player.health".into()));
    settle(&mut h, 3);
    let (before, n) = (kept(&h), steps(&h));
    h.state_mut().program.sent.clear();
    act(&mut h, Act::RenameClass { old: "Player".into(), new: "Hero".into() });
    let now = kept(&h);
    assert!(now.source.contains("struct Hero {") && now.source.contains("Hero all[2]") && !now.source.contains("Player *"), "{}", now.source);
    assert_eq!((now.objects[0].ty.as_str(), steps(&h)), ("Hero", n + 1));
    assert!(now.kept.iter().any(|k| k.contains("Hero.health")) && !now.kept.iter().any(|k| k.contains("Player")), "{:?}", now.kept);
    assert!(h.state().program.sent.iter().any(|c| format!("{c:?}").contains("Hero.health")), "{:?}", h.state().program.sent);
    // As the program answers.
    let now = h.state().program.sent.iter().find_map(|c| if let Command::ChangeBreakpoint(1, b) = c { Some(b.clone()) } else { None }).expect("the breakpoint is another one");
    change(&mut h, |v| v.breakpoints[0].spec = now);
    act(&mut h, Act::Undo);
    let back = kept(&h);
    assert_eq!((&back.source, &back.objects, &back.kept), (&before.source, &before.objects, &before.kept));
    // A name that is taken is refused, with nothing changed.
    act(&mut h, Act::RenameClass { old: "Player".into(), new: "Team".into() });
    assert_eq!((said(&h).as_str(), source(&h) == before.source), ("There is a Team already", true));
}

/// Two files that have nothing to do with each other.
fn files() -> H {
    let mut h = blank([900.0, 600.0]);
    for name in ["a.exe", "b.exe"] {
        h.state_mut().add(Buffer::from_vec(vec![7; 64]));
        h.state_mut().docs.last_mut().unwrap().name = name.into();
    }
    settle(&mut h, 5);
    h
}

/// Breakpoints are read with the types of the program, or of the file they are in.
#[test]
fn a_breakpoint_about_another_class_of_that_name_is_left_alone() {
    let rename = || Act::RenameClass { old: "Player".into(), new: "Hero".into() };
    let point = |place| Breakpoint { condition: "[rcx]:Player.health > 3".into(), ..Breakpoint::at(place) };
    let (mut h, _) = player();
    change(&mut h, |v| v.breakpoints = vec![Armed { id: 1, spec: point(Place::Module("game.exe".into(), 0x1000)), address: None, hits: 0, error: String::new() }]);
    h.state_mut().add(Buffer::from_vec(vec![7; 64]));
    settle(&mut h, 5);
    assert_eq!(h.state().active, 1, "a file that is no part of the program");
    act(&mut h, append(PLAYER));
    h.state_mut().program.sent.clear();
    act(&mut h, rename());
    assert!(h.state().docs[1].project.source.contains("struct Hero") && source(&h).contains("struct Player"));
    assert!(h.state().program.sent.is_empty(), "{:?}", h.state().program.sent);
    h.state_mut().active = 0;
    act(&mut h, rename());
    assert!(matches!(&h.state().program.sent[..], [Command::ChangeBreakpoint(1, b)] if b.condition.contains("Hero")), "{:?}", h.state().program.sent);

    // Without a program all files share one list.
    let mut h = files();
    let path = Place::Path("[b.exe+10]:Player.next".into());
    h.state_mut().debug.breakpoints = vec![point(Place::Module("a.exe".into(), 0x10)), point(Place::Module("b.exe".into(), 0x10)), point(path.clone())];
    // This one came with its file, and nobody has started that yet.
    h.state_mut().docs[1].project.breakpoints = vec![point(path)];
    let conditions = |h: &H| h.state().debug.breakpoints.iter().map(|b| b.condition.contains("Hero")).collect::<Vec<_>>();
    h.state_mut().active = 0;
    act(&mut h, append(PLAYER));
    act(&mut h, rename());
    assert_eq!(conditions(&h), [true, false, false], "{}", said(&h));
    act(&mut h, Act::Undo);
    assert_eq!(conditions(&h), [false; 3], "{}", said(&h));
    h.state_mut().active = 1;
    act(&mut h, append(PLAYER));
    act(&mut h, rename());
    assert_eq!(conditions(&h), [false, true, true]);
}

/// A name moves nothing. The types are put together under the new one after a pause, and until then the engine
/// goes on with what it has: read with the old ones, every condition would fail and stop at every hit.
#[test]
fn a_breakpoint_is_understood_while_its_class_gets_another_name() {
    let (mut h, _) = player();
    let ctx = h.ctx.clone();
    let field = |n: &str| format!("[rcx]:{n}.health");
    let all = [
        Breakpoint { condition: field("Player") + " > 3", ..Breakpoint::at(Place::Module("game.exe".into(), 0x1000)) },
        Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(Place::Path("[game.exe+3010]:Player.health".into())) },
        Breakpoint { then: Then::Log, log: format!("now {{{}}}", field("Player")), ..Breakpoint::at(Place::Module("game.exe".into(), 0x1040)) },
    ];
    let understood = |b: &Breakpoint| (b.lowered.condition.is_some(), b.lowered.place.is_some(), b.lowered.log.is_some());
    let kinds = [(true, false, false), (false, true, false), (false, false, true)];
    let sent = |h: &mut H| std::mem::take(&mut h.state_mut().program.sent);
    // What was sent last of each one, as the program answers. Returns how many there were.
    let answer = |h: &mut H, name: &str| {
        let mut all = std::collections::HashSet::new();
        for c in sent(h) {
            let Command::ChangeBreakpoint(id, b) = c else { panic!("{c:?}") };
            assert!(format!("{:?}{}{}", b.place, b.condition, b.log).contains(&format!("{name}.health")), "{b:?}");
            assert_eq!(understood(&b), kinds[id as usize - 1], "{b:?}");
            change(h, |v| v.breakpoints[id as usize - 1].spec = b);
            all.insert(id);
        }
        all.len()
    };
    sent(&mut h);
    for b in &all {
        h.state_mut().act(&ctx, Action::Debug(Command::AddBreakpoint(b.clone())));
    }
    let set: Vec<_> = sent(&mut h).into_iter().map(|c| if let Command::AddBreakpoint(b) = c { b } else { panic!("{c:?}") }).collect();
    assert_eq!(set.iter().map(understood).collect::<Vec<_>>(), kinds);
    change(&mut h, |v| v.breakpoints = set.iter().zip(1..).map(|(b, id)| Armed { id, spec: b.clone(), address: None, hits: 0, error: String::new() }).collect());
    settle(&mut h, 3);
    for (what, name) in [(Act::RenameClass { old: "Player".into(), new: "Hero".into() }, "Hero"), (Act::Undo, "Player"), (Act::Redo, "Hero")] {
        act(&mut h, what);
        assert_eq!(answer(&mut h, name), 3, "{}", said(&h));
        let now: Vec<_> = h.state().debug.view().unwrap().breakpoints.iter().map(|b| b.spec.lowered.clone()).collect();
        assert!(now.iter().zip(&set).all(|(a, b)| *a == b.lowered), "nothing has moved: {now:?}");
        // The types have the other name as well by then, and that is nothing new.
        settle(&mut h, 60);
        assert_eq!(sent(&mut h).len(), 0);
    }
    // A field that moves is looked for where it is now.
    act(&mut h, Act::Change { class: "Hero".into(), ops: vec![Op::Insert { at: 0x10, len: 8 }], expect: Default::default(), say: "" });
    settle(&mut h, 60);
    assert_eq!(answer(&mut h, "Hero"), 3, "{}", said(&h));
    let now: Vec<_> = h.state().debug.view().unwrap().breakpoints.iter().map(|b| b.spec.lowered.clone()).collect();
    assert!(now.iter().zip(&set).all(|(a, b)| *a != b.lowered), "{now:?}");
}

/// Breakpoints are kept with a file that is not open, and nobody would find them broken before it is.
#[test]
fn what_is_kept_with_a_file_that_is_not_open_is_renamed_as_well() {
    let (mut h, _) = player();
    let library = Path::new("C:/samples/engine.dll");
    change(&mut h, |v| v.modules = v.modules.iter().cloned().chain([Module { name: "engine.dll".into(), path: library.into(), base: 0x7FF0_0000_0000, size: 0x5000, build: None }]).collect());
    let point = |of: &str, name: &str| Breakpoint { condition: format!("[rcx]:{name}.health > 3"), log: format!("{{[rcx]:{name}.id}}"), ..Breakpoint::at(Place::Module(of.into(), 0x1000)) };
    let game = Path::new("C:/samples/game.exe");
    let plain = Breakpoint::at(Place::Module("engine.dll".into(), 0x2000));
    h.state_mut().settings.projects.get_mut(game).unwrap().breakpoints = vec![point("game.exe", "Player")];
    h.state_mut().settings.projects.insert(library.into(), Project { breakpoints: vec![plain.clone(), point("engine.dll", "Player")], ..Default::default() });
    settle(&mut h, 3);
    let saved = |h: &H| [game, library].map(|p| h.state().settings.projects.get(p).map_or(vec![], |p| p.breakpoints.clone()));
    let all = |name: &str| [vec![point("game.exe", name)], vec![plain.clone(), point("engine.dll", name)]];
    let rename = || Act::RenameClass { old: "Player".into(), new: "Hero".into() };
    act(&mut h, rename());
    assert_eq!(saved(&h), all("Hero"), "{}", said(&h));
    act(&mut h, Act::Undo);
    assert_eq!(saved(&h), all("Player"), "{}", said(&h));
    act(&mut h, Act::Redo);
    assert_eq!(saved(&h), all("Hero"), "{}", said(&h));
    // One that was taken away meanwhile holds up nothing.
    h.state_mut().settings.projects.get_mut(library).unwrap().breakpoints.pop();
    act(&mut h, Act::Undo);
    assert!(source(&h).contains("struct Player {"), "{}", said(&h));
    assert_eq!(saved(&h), [vec![point("game.exe", "Player")], vec![plain.clone()]]);
}

/// Undo goes through everything that was done, wherever that was. What is not in front is told of.
#[test]
fn what_is_taken_back_elsewhere_is_said() {
    let mut h = files();
    h.state_mut().active = 0;
    act(&mut h, append(PLAYER));
    h.state_mut().active = 1;
    settle(&mut h, 2);
    let text = |h: &H, n: usize| h.state().docs[n].project.source.clone();
    act(&mut h, Act::Undo);
    assert_eq!((text(&h, 0).as_str(), said(&h).as_str()), ("", "Taken back: the classes of a.exe"));
    act(&mut h, Act::Redo);
    assert_eq!((text(&h, 0).as_str(), said(&h).as_str()), (&*(PLAYER.to_string() + "\n"), "Changed again: the classes of a.exe"));
    // What is in front is seen, and nothing is said.
    act(&mut h, append(PLAYER));
    h.state_mut().program.sent.clear();
    let before = h.state().messages().len();
    act(&mut h, Act::Undo);
    assert_eq!((text(&h, 1).as_str(), h.state().messages().len()), ("", before));

    let (mut h, _) = exe(Panel::Structure);
    let (va, at) = entry(&h);
    act(&mut h, append(PLAYER));
    act(&mut h, Act::Open { at: format!("0x{va:X}"), ty: "Player".into() });
    settle(&mut h, 3);
    let all = rows(&h, "Player", va);
    on(&mut h, &all, "18", Do::Value);
    let e = h.state_mut().classes.pane.editing.take().unwrap();
    act(&mut h, Act::Write(Pinned { is: vec![1, 2, 3, 4], ..e.pinned.unwrap() }));
    let name = doc(&h).name.clone();
    h.state_mut().add(Buffer::from_vec(vec![7; 64]));
    settle(&mut h, 2);
    act(&mut h, Act::Undo);
    assert_ne!(h.state().docs[0].buffer.view().slice(at + 0x18..at + 0x1C).into_owned(), [1, 2, 3, 4]);
    assert_eq!(said(&h), format!("Taken back: a value in {name}"));
}

/// What a library says of a name in its own text is what its marks mean, whatever kind of type that is.
#[test]
fn a_library_that_has_a_name_itself_keeps_it() {
    let path = Path::new("C:/samples/engine.dll");
    for (text, follows) in [
        ("enum Player { NONE, SOME };", false),
        ("typedef int Player;", false),
        ("struct Player { int other; };", false),
        ("struct Team {\n    struct Player *lead;\n};", true),
        ("typedef struct Player Player;", true),
        ("// each Player", true),
    ] {
        let (mut h, _) = player();
        change(&mut h, |v| v.modules = v.modules.iter().cloned().chain([Module { name: "engine.dll".into(), path: path.into(), base: 0x7FF0_0000_0000, size: 0x5000, build: None }]).collect());
        h.state_mut().settings.projects.insert(path.into(), Project { source: text.into(), types: [(0x400, ("Player".to_string(), "who".to_string()))].into(), ..Default::default() });
        settle(&mut h, 3);
        act(&mut h, Act::RenameClass { old: "Player".into(), new: "Hero".into() });
        assert!(source(&h).contains("struct Hero {"), "{}", said(&h));
        let p = &h.state().settings.projects[path];
        assert_eq!((p.types[&0x400].0.as_str(), p.source.as_str()), (if follows { "Hero" } else { "Player" }, text));
    }
}

/// Closing a tab is no step, so nothing would ever bring it back. It must not hold up all that came before.
#[test]
fn a_closed_tab_does_not_hold_up_the_others() {
    let (mut h, _) = player();
    let close = |h: &mut H| {
        let was = kept(h).objects[0].clone();
        act(h, Act::Object { n: 0, was, now: None });
        assert!(kept(h).objects.is_empty());
    };
    let rename = |h: &mut H| act(h, Act::RenameClass { old: "Player".into(), new: "Hero".into() });
    let (before, n) = (source(&h), steps(&h));
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Keep("[game.exe+3010]:Player.health".into()));
    rename(&mut h);
    let after = source(&h);
    close(&mut h);
    act(&mut h, Act::Undo);
    assert_eq!((source(&h) == before, steps(&h), kept(&h).objects.len()), (true, n, 0), "{}", said(&h));
    act(&mut h, Act::Redo);
    assert_eq!((source(&h) == after, steps(&h), kept(&h).objects.len()), (true, n + 1, 0), "{}", said(&h));
    act(&mut h, Act::Undo);
    act(&mut h, Act::Undo);
    assert!(!source(&h).contains("Player"), "and what came before as well: {}", said(&h));
    act(&mut h, Act::Redo);

    // An object of another run is the same one, with what is known of this run.
    act(&mut h, Act::Open { at: "rcx".into(), ty: "Player".into() });
    rename(&mut h);
    change(&mut h, |v| v.pid = 5000);
    h.step();
    act(&mut h, Act::Open { at: "rcx".into(), ty: String::new() });
    act(&mut h, Act::Undo);
    let o = |ty: &str| vec![Object { ty: ty.into(), at: "rcx".into(), pid: Some(5000), ..Default::default() }];
    assert_eq!((source(&h) == before, kept(&h).objects), (true, o("Player")), "{}", said(&h));
    act(&mut h, Act::Redo);
    assert_eq!((source(&h) == after, kept(&h).objects), (true, o("Hero")), "{}", said(&h));

    // One that only said something of a tab leaves nothing to take back, so the step before it is next.
    let was = kept(&h).objects[0].clone();
    act(&mut h, Act::Object { n: 0, was: was.clone(), now: Some(Object { name: "me".into(), ..was }) });
    assert_eq!(steps(&h), n + 2);
    close(&mut h);
    act(&mut h, Act::Undo);
    assert_eq!((source(&h) == before, steps(&h)), (true, n), "{}", said(&h));

    // Nor does a breakpoint that was taken away.
    let point = Breakpoint { condition: "[rcx]:Player.health > 3".into(), ..Breakpoint::at(Place::Module("game.exe".into(), 0x1000)) };
    change(&mut h, |v| v.breakpoints = vec![Armed { id: 1, spec: point, address: None, hits: 0, error: String::new() }]);
    settle(&mut h, 3);
    rename(&mut h);
    // The program has not answered yet, so the one there is still the old one. That is no reason to forget it.
    act(&mut h, Act::Undo);
    assert_eq!((source(&h) == after, said(&h).as_str()), (true, "It was changed elsewhere since"));
    change(&mut h, |v| v.breakpoints.clear());
    settle(&mut h, 3);
    act(&mut h, Act::Undo);
    assert!(source(&h) == before, "{}", said(&h));
}

#[test]
fn classes_are_copied_and_removed() {
    let (mut h, _) = player();
    let before = kept(&h);
    act(&mut h, Act::Duplicate("Player".into()));
    let y = yours(&h);
    let shape = |n: &str| y.class(n).unwrap().pieces.iter().map(|p| (p.offset, p.size, p.name.clone(), p.comment.clone())).collect::<Vec<_>>();
    assert_eq!((said(&h).as_str(), shape("Player") == shape("Player_2")), ("Player_2 is a copy of Player", true), "{}", source(&h));
    act(&mut h, Act::Undo);
    assert_eq!(kept(&h), before);
    act(&mut h, append("struct Team {\n    Player lead;\n};"));
    act(&mut h, Act::RemoveClass("Player".into()));
    assert!(said(&h).contains("Team holds it") && source(&h).contains("struct Player"), "{}", said(&h));
    act(&mut h, Act::RemoveClass("Team".into()));
    act(&mut h, Act::RemoveClass("Player".into()));
    assert!(!source(&h).contains("struct"), "{}", source(&h));
    act(&mut h, Act::Undo);
    act(&mut h, Act::Undo);
    act(&mut h, Act::Undo);
    assert_eq!(kept(&h), before);
}

fn writes(h: &H) -> Vec<(u64, Vec<u8>)> {
    h.state().program.sent.iter().filter_map(|c| if let Command::Write(va, b) = c { Some((*va, b.clone())) } else { None }).collect()
}

/// Open the value of a row and say what to write there.
fn pinned(h: &mut H, key: &str, is: &[u8]) -> Pinned {
    let all = rows(h, "Player", FIRST);
    on(h, &all, key, Do::Value);
    let e = h.state_mut().classes.pane.editing.take().unwrap_or_else(|| panic!("{}", said(h)));
    assert_eq!(e.cell, Cell { key: Way(key.into()), what: Part::Value });
    Pinned { is: is.to_vec(), ..e.pinned.unwrap() }
}

#[test]
fn values_go_into_the_program() {
    let (mut h, memory) = player();
    h.state_mut().program.sent.clear();
    let p = pinned(&mut h, "18", &50u32.to_le_bytes());
    assert_eq!((p.va, &p.was[..], p.pid), (FIRST + 0x18, &100u32.to_le_bytes()[..], Some(4242)));
    let n = steps(&h);
    act(&mut h, Act::Write(p.clone()));
    let sent = writes(&h);
    assert!(!sent.is_empty() && sent.iter().all(|(va, _)| (FIRST + 0x18..FIRST + 0x1C).contains(va)), "{sent:?} {}", said(&h));
    assert!(matches!(h.state().classes.history.done.back(), Some(Step::Bytes { pid: 4242, va, .. }) if *va == FIRST + 0x18) && steps(&h) == n + 1);
    memory.put(FIRST + 0x18, &50u32.to_le_bytes());
    act(&mut h, Act::Undo);
    let back = writes(&h);
    assert!(back.len() > sent.len(), "{back:?} {}", said(&h));
    memory.put(FIRST + 0x18, &100u32.to_le_bytes());
    settle(&mut h, 5);

    // The pointer leads elsewhere by now, so nobody knows what was meant.
    let p = pinned(&mut h, "18", &1u32.to_le_bytes());
    memory.put(DATA + 0x10, &(HEAP + 0x140).to_le_bytes());
    let (n, sent) = (steps(&h), writes(&h).len());
    act(&mut h, Act::Write(p));
    assert_eq!((said(&h).as_str(), steps(&h), writes(&h).len()), ("The object moved. Look again", n, sent));
    memory.put(DATA + 0x10, &FIRST.to_le_bytes());

    // While it runs only the program itself is up to date.
    change(&mut h, |v| v.status = Status::Running);
    settle(&mut h, 3);
    let p = pinned(&mut h, "18", &7u32.to_le_bytes());
    act(&mut h, Act::Write(p));
    assert_eq!(writes(&h).last(), Some(&(FIRST + 0x18, 7u32.to_le_bytes().to_vec())), "{}", said(&h));
    // Nothing carries it out here, so it is not there when somebody looks.
    for _ in 0..30 {
        h.step();
    }
    assert_eq!(said(&h), "The program changed it again at once");
    assert_eq!(steps(&h), n, "and there is nothing to take back");
}

/// An earlier moment is only a picture. Nothing can be written there, and nothing is forgotten for having tried.
#[test]
fn a_value_is_taken_back_only_now() {
    let (mut h, memory) = player();
    let p = pinned(&mut h, "18", &50u32.to_le_bytes());
    act(&mut h, Act::Write(p));
    memory.put(FIRST + 0x18, &50u32.to_le_bytes());
    settle(&mut h, 20);
    let v = h.state().debug.view().unwrap();
    let past = Past { stop: 1, thread: 1, reason: Reason::Step, registers: v.registers.clone().into(), frames: v.frames.clone().into(), stack: (0x7_F000, [0; 64].into()), modules: v.modules.clone(), regions: v.regions.clone() };
    h.state_mut().debug.state.stand_in.as_mut().unwrap().batch = Batch { stops: [past].into(), modules: v.modules.clone(), ..Default::default() };
    change(&mut h, |v| v.stop = 2);
    settle(&mut h, 10);
    assert!(h.state_mut().debug.look_at(When::Stop(1)));
    settle(&mut h, 5);
    let (n, sent) = (steps(&h), writes(&h).len());
    act(&mut h, Act::Undo);
    settle(&mut h, 5);
    assert_eq!((said(&h).as_str(), steps(&h), writes(&h).len()), ("Go back to now first", n, sent));
    assert_eq!(h.state().debug.past.when, When::Stop(1), "one goes on looking");
    h.state_mut().debug.look_at(When::Now);
    settle(&mut h, 5);
    act(&mut h, Act::Undo);
    assert_eq!((steps(&h), carried(&h, FIRST + 0x18, &50u32.to_le_bytes())), (n - 1, 100u32.to_le_bytes().to_vec()), "{}", said(&h));
    // The same for doing it again.
    memory.put(FIRST + 0x18, &100u32.to_le_bytes());
    settle(&mut h, 20);
    assert!(h.state_mut().debug.look_at(When::Stop(1)));
    settle(&mut h, 5);
    act(&mut h, Act::Redo);
    assert_eq!((said(&h).as_str(), h.state().classes.history.undone.len()), ("Go back to now first", 1));
}

/// These bytes, after all that was sent to the program.
fn carried(h: &H, at: u64, was: &[u8]) -> Vec<u8> {
    let mut out = was.to_vec();
    for (va, b) in writes(h) {
        for (i, b) in b.iter().enumerate() {
            if let Some(o) = (va + i as u64).checked_sub(at).and_then(|n| out.get_mut(n as usize)) {
                *o = *b;
            }
        }
    }
    out
}

/// Variables and the stack write past the document of the memory, which sends no more than what is new in it.
#[test]
fn a_value_arrives_whatever_others_wrote() {
    let at = FIRST + 0x18;
    let is = |memory: &Fake| memory.0.lock().unwrap()[&HEAP][0x118..0x11C].to_vec();
    // What was sent since the last time gets there.
    let arrive = |h: &mut H, memory: &Fake| {
        for (va, b) in writes(h) {
            memory.put(va, &b);
        }
        h.state_mut().program.sent.clear();
        settle(h, 20);
    };
    let elsewhere = |h: &mut H, memory: &Fake, v: u32| {
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Debug(Command::Write(at, v.to_le_bytes().to_vec())));
        arrive(h, memory);
        assert_eq!(is(memory), v.to_le_bytes());
    };
    let here = |h: &mut H, memory: &Fake, v: u32| {
        let p = pinned(h, "18", &v.to_le_bytes());
        act(h, Act::Write(p));
        arrive(h, memory);
        assert_eq!(is(memory), v.to_le_bytes(), "{}", said(h));
        assert!(h.state().messages().is_empty(), "{}", said(h));
    };
    // The same value again, one that shares a byte with what the page was read with, and the first one again.
    for all in [[50, 60, 50], [100, 0x105, 0x164], [100, 50, 100]] {
        let (mut h, memory) = player();
        let shown = |h: &H| doc(h).buffer.view().slice(doc(h).live.as_ref().map(|l| l.layout.offset(at).unwrap()..l.layout.offset(at).unwrap() + 4).unwrap()).into_owned();
        assert_eq!(shown(&h), 100u32.to_le_bytes(), "it is read");
        if all[0] != 100 {
            here(&mut h, &memory, all[0]);
        }
        elsewhere(&mut h, &memory, all[1]);
        assert_eq!(shown(&h), all[1].to_le_bytes(), "the bytes show it too");
        here(&mut h, &memory, all[2]);
        act(&mut h, Act::Undo);
        arrive(&mut h, &memory);
        assert_eq!(is(&memory), all[1].to_le_bytes(), "{}", said(&h));
        // None of it was the program.
        change(&mut h, |v| v.stop += 1);
        settle(&mut h, 10);
        assert_eq!(doc(&h).live.as_ref().unwrap().changed, []);
        assert_eq!(writes(&h).len(), 0, "and nothing is sent twice");
    }
}

/// The program had the file somewhere else. That is over, and the classes are about its own bytes.
#[test]
fn values_go_into_the_file_of_a_program_that_ended() {
    let library = dll::Dll::new("own.dll", 3, 0x7FF0_0000_0000).patched(0x3000, &5u32.to_le_bytes()).patched(0x3010, &(dll::LIKES + 0x3020).to_le_bytes()).patched(0x3024, &6u32.to_le_bytes());
    let folder = std::env::temp_dir().join(format!("hexed-ended-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("own.dll");
    std::fs::write(&path, &library.file).unwrap();
    let (g, memory) = program();
    let view = State { modules: g.state().debug.view().unwrap().modules.iter().cloned().chain([Module { path: path.clone(), ..library.module() }]).collect(), ..(*g.state().debug.view().unwrap()).clone() };
    memory.0.lock().unwrap().insert(library.base, vec![0xEE; dll::SIZE as usize]);
    // It has ended, or it runs on and nobody looks at its memory any more.
    for status in [Status::Exited(0), view.status.clone()] {
        let mut h = blank([1100.0, 860.0]);
        h.state_mut().add(Buffer::open(&path).unwrap());
        settle(&mut h, 10);
        act(&mut h, append("struct In {
    int x;
    int y;
};
struct S {
    int a;
    In in;
    int c;
    S *next;
};"));
        act(&mut h, Act::Open { at: "own.dll+3000".into(), ty: "S".into() });
        let alive = !matches!(status, Status::Exited(_));
        let stand_in = StandIn::new(State { status, ..view.clone() }, Some(memory.clone()).filter(|_| alive).map(|m| m as _));
        h.state_mut().debug.state.stand_in = Some(stand_in);
        let ctx = h.ctx.clone();
        settle(&mut h, 10);
        if alive {
            let i = h.state().docs.iter().position(|d| d.live.is_some()).unwrap();
            h.state_mut().active = i;
            h.state_mut().run(&ctx, Cmd::Close);
        }
        h.state_mut().run(&ctx, Cmd::Classes);
        settle(&mut h, 30);
        assert!(h.state().docs.len() == 1 && h.state().docs[0].live.is_none());
        let on = |h: &mut H, key: &str, what: Do| {
            let plan = h.state().classes.pane.rows.plan.clone();
            assert!(keys::Rows::find(&*plan, &Way(key.into())).is_some(), "no {key}");
            h.state_mut().classes.pane.focus = Some(Way(key.into()));
            keys::perform(h.state_mut(), &ctx, &*plan, what);
        };
        on(&mut h, "0", Do::Value);
        let e = h.state_mut().classes.pane.editing.take().unwrap_or_else(|| panic!("{}", said(&h)));
        let p = e.pinned.unwrap();
        assert_eq!((e.text.as_str(), p.va, p.pid), ("5", dll::LIKES + 0x3000, None));
        let read = |h: &H| h.state().docs[0].buffer.view().slice(0x3000..0x3004).into_owned();
        act(&mut h, Act::Write(Pinned { is: vec![9, 0, 0, 0], ..p }));
        assert_eq!(read(&h), [9, 0, 0, 0], "{}", said(&h));
        act(&mut h, Act::Undo);
        assert_eq!(read(&h), [5, 0, 0, 0], "{}", said(&h));
        // The structure inside, and what is behind the pointer, are found by the file as well.
        on(&mut h, "4", Do::Open);
        settle(&mut h, 5);
        let at = |h: &H| h.state().docs[0].project.objects.last().unwrap().at.clone();
        assert_eq!(at(&h), "(own.dll+3000)+0x4", "{}", said(&h));
        assert!(h.state().classes.pane.rows.plan.len() > 0);
        act(&mut h, Act::Open { at: "own.dll+3000".into(), ty: "S".into() });
        settle(&mut h, 5);
        on(&mut h, "10>", Do::Open);
        settle(&mut h, 5);
        assert_eq!(at(&h), "[(own.dll+3000)+0x10]", "{}", said(&h));
        // The bytes say what they are once there is a class for them.
        act(&mut h, Act::Open { at: "own.dll+3100".into(), ty: String::new() });
        act(&mut h, Act::Create { name: "Made".into(), size: 0x20, to: For::Object("own.dll+3100".into()), then: vec![] });
        assert_eq!(h.state().docs[0].project.types.get(&0x3100).map(|t| t.0.as_str()), Some("Made"), "{}", said(&h));
        // The place of the cursor is an address of the file as well.
        h.state_mut().docs[0].view.cursor = 0x3020;
        h.state_mut().run(&ctx, Cmd::ClassHere);
        settle(&mut h, 5);
        assert_eq!(at(&h), "\"own.dll\"+0x3020", "{}", said(&h));
    }
    drop(g);
    let _ = std::fs::remove_dir_all(folder);
}

/// Bits share their number with others, and those are what they are by then, not what they were.
#[test]
fn the_neighbours_of_bits_stay_as_they_are() {
    let at = HEAP + 0x200;
    let unit = |low: u32, high: u32, rest: u32| (low | high << 3 | rest << 8).to_le_bytes();
    for running in [false, true] {
        let (mut h, memory) = program();
        memory.put(at, &unit(1, 2, 0x123));
        act(&mut h, append("struct Bits {\n    unsigned low : 3;\n    unsigned high : 5;\n    unsigned rest : 24;\n};"));
        act(&mut h, Act::Open { at: format!("{at:X}"), ty: "Bits".into() });
        if running {
            change(&mut h, |v| v.status = Status::Running);
        }
        settle(&mut h, 5);
        let mut all = rows(&h, "Bits", at);
        all.iter_mut().for_each(|r| r.key = Way(format!("0:{}", r.name).into()));
        h.state_mut().program.sent.clear();
        on(&mut h, &all, "0:high", Do::Value);
        let e = h.state_mut().classes.pane.editing.take().unwrap_or_else(|| panic!("{}", said(&h)));
        assert_eq!((e.text.as_str(), e.pinned.as_ref().unwrap().bits), ("2", Some((3, 5))));
        memory.put(at, &unit(6, 2, 0x456));
        act(&mut h, Act::Write(Pinned { is: unit(0, 21, 0).to_vec(), ..e.pinned.unwrap() }));
        assert_eq!(carried(&h, at, &unit(6, 2, 0x456)), unit(6, 21, 0x456), "{} {:?}", said(&h), writes(&h));
        assert_eq!(steps(&h), 2);
    }
}

/// Somebody else has written there since.
#[test]
fn only_what_is_still_there_is_taken_back() {
    let (mut h, memory) = player();
    let p = pinned(&mut h, "18", &50u32.to_le_bytes());
    act(&mut h, Act::Write(p));
    memory.put(FIRST + 0x18, &50u32.to_le_bytes());
    settle(&mut h, 20);
    memory.put(FIRST + 0x18, &3u32.to_le_bytes());
    let sent = writes(&h).len();
    act(&mut h, Act::Undo);
    assert_eq!((said(&h).as_str(), writes(&h).len()), ("It was changed elsewhere since", sent));
    // The same for the text.
    let ctx = h.ctx.clone();
    act(&mut h, append("struct Late {\n    int x;\n};"));
    let mut p = kept(&h);
    p.source += "\n// by hand\n";
    let (doc, text) = (0, p.source.clone());
    commit::typed(h.state_mut(), &ctx, doc, text);
    act(&mut h, Act::Undo);
    assert!(!source(&h).contains("by hand") && source(&h).contains("Late"));
}

#[test]
fn values_go_into_a_file() {
    let (mut h, _) = exe(Panel::Structure);
    let (va, at) = entry(&h);
    act(&mut h, append(PLAYER));
    act(&mut h, Act::Open { at: format!("0x{va:X}"), ty: "Player".into() });
    settle(&mut h, 3);
    let all = rows(&h, "Player", va);
    on(&mut h, &all, "18", Do::Value);
    let e = h.state_mut().classes.pane.editing.take().unwrap_or_else(|| panic!("{}", said(&h)));
    let p = Pinned { is: vec![1, 2, 3, 4], ..e.pinned.unwrap() };
    let read = |h: &H| doc(h).buffer.view().slice(at + 0x18..at + 0x1C).into_owned();
    let was = read(&h);
    assert_eq!((p.was.clone(), p.pid), (was.clone(), None));
    act(&mut h, Act::Write(p));
    assert_eq!(read(&h), [1, 2, 3, 4], "{}", said(&h));
    assert!(matches!(h.state().classes.history.done.back(), Some(Step::File { .. })));
    act(&mut h, Act::Undo);
    assert_eq!(read(&h), was, "{}", said(&h));
    act(&mut h, Act::Redo);
    assert_eq!(read(&h), [1, 2, 3, 4], "{}", said(&h));
    act(&mut h, Act::Undo);
    assert_eq!(read(&h), was);
    // Something else was done to it in between.
    act(&mut h, Act::Redo);
    doc_mut(&mut h).write(at, &[9], false, 0.0);
    act(&mut h, Act::Undo);
    assert_eq!((said(&h).as_str(), read(&h)), ("It was changed elsewhere since", vec![1, 2, 3, 4]));
}

/// Too much for one frame: it is worked out aside, and all that is asked for meanwhile comes after it.
#[test]
fn a_long_text_is_changed_in_the_background() {
    let (mut h, _) = program();
    let ctx = h.ctx.clone();
    let mut text = String::from("struct Player {\n    int health;\n};\n");
    let mut i = 0;
    while text.len() < commit::INLINE {
        text += &format!("struct Filler_{i} {{\n    int first;\n    float second;\n    BYTE unknown_8[24];\n    int64_t last;\n}};\n");
        i += 1;
    }
    h.state_mut().act(&ctx, Action::SetSource(text));
    settle(&mut h, 3);
    let rename = |name: &str, new: &str| Act::Change { class: "Player".into(), ops: vec![Op::Rename { at: At { offset: 0, len: 4, name: name.into() }, name: new.into() }], expect: Default::default(), say: "" };
    act(&mut h, rename("health", "life"));
    act(&mut h, rename("life", "blood"));
    assert!(h.state().classes.history.busy() && source(&h).contains("int health"));
    assert_eq!(h.state().classes.history.changing().as_deref(), Some("Changing Player"));
    let start = Instant::now();
    while h.state().classes.history.busy() {
        assert!(start.elapsed().as_secs() < 60, "it never came to an end");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    assert!(source(&h).contains("int blood"), "{} {}", said(&h), &source(&h)[..60]);
    act(&mut h, Act::Undo);
    act(&mut h, Act::Undo);
    assert!(source(&h).contains("int health"));
}

#[test]
fn a_field_stops_the_program() {
    let (mut h, _) = player();
    let all = rows(&h, "Player", FIRST);
    h.state_mut().program.sent.clear();
    on(&mut h, &all, "18", Do::Stop);
    let b = match &h.state().program.sent[..] {
        [Command::AddBreakpoint(b)] => b.clone(),
        sent => panic!("{sent:?} {}", said(&h)),
    };
    assert_eq!((b.trigger, b.then, b.quiet), (Trigger::Write(4), Then::Stop, false));
    assert!(matches!(&b.place, Place::Path(p) if p.contains("3010") && p.contains("+0x18")), "by the way that holds in the next run: {:?}", b.place);
    change(&mut h, |v| v.breakpoints = vec![Armed { id: 9, spec: b, address: Some(FIRST + 0x18), hits: 0, error: String::new() }]);
    settle(&mut h, 3);
    h.state_mut().program.sent.clear();
    on(&mut h, &all, "18", Do::Stop);
    assert!(matches!(h.state().program.sent[..], [Command::RemoveBreakpoint(9)]), "{:?}", h.state().program.sent);
    change(&mut h, |v| v.breakpoints.clear());
    settle(&mut h, 3);
    h.state_mut().program.sent.clear();
    on(&mut h, &all, "18", Do::StopOnUse);
    assert!(matches!(&h.state().program.sent[..], [Command::AddBreakpoint(b)] if b.trigger == Trigger::ReadWrite(4)), "{:?} {}", h.state().program.sent, said(&h));
}

/// It takes several registers to watch a long one, and all of them are given back.
#[test]
fn a_long_field_stops_the_program_and_no_longer() {
    let (mut h, _) = program();
    act(&mut h, append("struct Player {\n    int64_t table;\n    char title[16];\n};"));
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    settle(&mut h, 5);
    let all = rows(&h, "Player", FIRST);
    h.state_mut().program.sent.clear();
    on(&mut h, &all, "8", Do::Stop);
    let set: Vec<_> = h.state().program.sent.iter().map(|c| if let Command::AddBreakpoint(b) = c { b.clone() } else { panic!("{c:?}") }).collect();
    assert_eq!(set.iter().map(|b| b.trigger).collect::<Vec<_>>(), [Trigger::Write(8); 2], "{set:?}");
    // With addresses, and before the program has worked them out.
    for known in [true, false] {
        let armed = |(i, b): (usize, &Breakpoint)| Armed { id: i as u32 + 1, spec: b.clone(), address: known.then_some(FIRST + 8 + 8 * i as u64), hits: 0, error: String::new() };
        let other = Armed { id: 9, spec: Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(Place::Address(FIRST + 0x18)) }, address: Some(FIRST + 0x18), hits: 0, error: String::new() };
        change(&mut h, |v| v.breakpoints = set.iter().enumerate().map(armed).chain([other]).collect());
        settle(&mut h, 3);
        h.state_mut().program.sent.clear();
        on(&mut h, &all, "8", Do::Stop);
        assert!(matches!(h.state().program.sent[..], [Command::RemoveBreakpoint(1), Command::RemoveBreakpoint(2)]), "{:?}", h.state().program.sent);
        assert_eq!(said(&h), "No longer stops at title");
    }
}

/// The file of a library is in front, but the classes are about the program, and so is all they lead to.
#[test]
fn what_is_shown_elsewhere_is_of_the_program() {
    let (mut h, _) = player();
    let library = dll::Dll::new("own.dll", 2, 0x7FF0_0000_0000);
    let folder = std::env::temp_dir().join(format!("hexed-editing-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("own.dll");
    std::fs::write(&path, &library.file).unwrap();
    change(&mut h, |v| v.modules = v.modules.iter().cloned().chain([Module { path: path.clone(), ..library.module() }]).collect());
    h.state_mut().add(Buffer::open(&path).unwrap());
    settle(&mut h, 10);
    let all = rows(&h, "Player", FIRST);
    for what in [Do::Declaration, Do::Alike] {
        h.state_mut().active = 1;
        on(&mut h, &all, "18", what);
        assert_eq!(h.state().active, 0, "{what:?} {}", said(&h));
        settle(&mut h, 5);
        assert_eq!(h.state().active, 0);
    }
    assert_eq!((doc(&h).search.query.clone(), h.state().docs[1].search.query.as_str()), (format!("0x{:X}", DATA + 0x100), ""));
    drop(h);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn fields_are_copied_and_pasted_as_text() {
    let (mut h, _) = player();
    let all = rows(&h, "Player", FIRST);
    h.state_mut().classes.pane.selected = all.iter().map(|r| r.key.clone()).collect();
    on(&mut h, &all, "8", Do::Copy);
    h.step();
    let text = h.output().platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None }).unwrap_or_default();
    println!("{text}");
    assert!(text.contains("int health; // = 100") && text.contains("float speed; // = 1.5 // metres in a second"), "{text}");
    // The same fields over the unknown bytes of another class.
    act(&mut h, append("struct Other {\n    BYTE unknown_0[8];\n};"));
    h.state_mut().classes.pane.selected.clear();
    let other = rows(&h, "Other", FIRST);
    let ctx = h.ctx.clone();
    ctx.data_mut(|d| d.insert_temp(Id::unique("classes-pasted"), "int id; // = 0\nfloat speed; // = 1.5 // metres in a second\nfloat pos[3];".to_string()));
    on(&mut h, &other, "0", Do::Paste);
    let c = yours(&h).class("Other").unwrap();
    let got: Vec<_> = c.pieces.iter().map(|p| (p.offset, p.name.as_str(), p.comment.as_str())).collect();
    assert_eq!((got, c.size), (vec![(0, "id", ""), (4, "speed", "metres in a second"), (8, "pos", "")], 20), "{} {}", said(&h), source(&h));
}

/// Every one of them does something with a field or says why not, with a program and without one.
#[test]
fn nothing_is_left_without_an_answer() {
    let mut silent = vec![];
    let more = [Do::RenameClass, Do::RemoveClass, Do::Size, Do::Alike, Do::Adopt];
    let (mut h, _) = player();
    let start = h.state().settings.projects.clone();
    for what in TABLE.iter().map(|t| t.0).chain(more) {
        let all = rows(&h, "Player", FIRST);
        let key = if what == Do::Open { "20>" } else { "18" };
        let look = |h: &H| {
            let (s, a) = (&h.state().classes.pane, h.state());
            (format!("{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}", s.tab, s.open, s.focus, s.selected, s.since, s.editing, s.choice, s.widths), a.messages().iter().map(|m| m.to_string()).collect::<Vec<_>>(), a.settings.projects.clone(), a.program.sent.len())
        };
        let pane = &mut h.state_mut().classes.pane;
        (pane.focus, pane.editing) = (Some(Way(key.into())), None);
        pane.selected = if what == Do::Escape { [Way(key.into())].into() } else { Default::default() };
        let before = look(&h);
        on(&mut h, &all, key, what);
        let after = look(&h);
        // The fold of a row on top has nothing to do, and these are seen elsewhere.
        if before == after && !matches!(what, Do::Fold | Do::Copy | Do::Filter | Do::Declaration | Do::WhoWrites | Do::WhoUses | Do::Unfold | Do::Alike) {
            silent.push(what);
        }
        // Each begins with the same.
        h.state_mut().settings.projects = start.clone();
        doc_mut(&mut h).project = start.values().next().unwrap().clone();
        settle(&mut h, 2);
    }
    assert!(silent.is_empty(), "{silent:?}");
    assert_eq!(doc(&h).search.query, format!("0x{:X}", DATA + 0x100), "others with the same table");
    // Without a row nothing is changed, and it is said what is missing.
    let (sent, before) = (h.state().program.sent.len(), kept(&h));
    let ctx = h.ctx.clone();
    for what in TABLE.iter().map(|t| t.0) {
        h.state_mut().classes.pane = Pane::default();
        if !matches!(what, Do::Undo | Do::Redo) {
            keys::perform(h.state_mut(), &ctx, &Vec::<Row>::new(), what);
        }
    }
    assert_eq!((h.state().program.sent.len(), kept(&h) == before), (sent, true));
    assert!(h.state().messages().contains(&"Choose a field in Classes first"), "{:?}", h.state().messages());
}

/// Ctrl+Z in the pane is about classes, and never about bytes.
#[test]
fn undo_without_a_step_touches_no_byte() {
    let mut h = blank([900.0, 600.0]);
    h.state_mut().add(Buffer::from_vec(vec![7; 64]));
    settle(&mut h, 5);
    doc_mut(&mut h).write(3, &[1], false, 0.0);
    let ctx = h.ctx.clone();
    keys::perform(h.state_mut(), &ctx, &Vec::<Row>::new(), Do::Undo);
    assert_eq!((said(&h).as_str(), doc(&h).buffer.view().slice(3..4)[0]), ("Nothing to undo here", 1));
}

// ---------------------------------------------------------------- Keys

#[derive(Default)]
struct Keyboard {
    pane: Pane,
    got: Vec<Do>,
    id: Option<Id>,
}

fn keyboard() -> Harness<'static, Keyboard> {
    let mut h = Harness::builder().with_size(vec2(200.0, 80.0)).build_ui_state(
        |ui, s: &mut Keyboard| {
            let (_, resp) = ui.allocate_exact_size(vec2(100.0, 20.0), Sense::click());
            if s.id.is_none() {
                resp.request_focus();
            }
            s.id = Some(resp.id);
            let got = keys::take(ui, resp.id, &mut s.pane, &Plan::default());
            s.got.extend(got);
        },
        Keyboard::default(),
    );
    h.step();
    h.step();
    h
}

#[test]
fn every_key_is_read_in_both_sets() {
    for hands in [Hands::Hexed, Hands::X64dbg] {
        set_hands(hands);
        let mut h = keyboard();
        let mut heard = vec![];
        for (what, label, _, keys, _) in TABLE {
            match keys {
                Keys::Letter(c) => h.event(Event::Text(c.to_string())),
                Keys::Key(k) => h.key_press(*k),
                // The clipboard has taken this one away from the key.
                Keys::Shift(Key::Delete) => h.key_press_modifiers(Modifiers::SHIFT, Key::Delete),
                Keys::Shift(k) => h.key_press_modifiers(Modifiers::SHIFT, *k),
                Keys::Clip(Key::C) => h.event(Event::Copy),
                Keys::Clip(Key::X) => h.event(Event::Cut),
                Keys::Clip(_) => h.event(Event::Paste("int x;".into())),
                Keys::Of(cmd) => match shortcut_for(*cmd) {
                    Some(s) => h.key_press_modifiers(s.modifiers, s.logical_key),
                    None => continue,
                },
            }
            h.step();
            h.step();
            assert_eq!(std::mem::take(&mut h.state_mut().got), [*what], "{hands:?}: {label} by {keys:?}");
            assert_eq!(h.state().pane.watching, h.state().id, "the row still has the keyboard after {keys:?}");
            heard.push(*what);
        }
        for t in TABLE.iter().filter(|t| !t.1.is_empty()) {
            assert!(heard.contains(&t.0) || t.0 == Do::StopOnUse, "{hands:?} has no key for {}", t.1);
        }
        // Digits are for nobody, and a letter means the same with Shift unless it has a meaning of its own.
        for c in '0'..='9' {
            h.event(Event::Text(c.to_string()));
        }
        h.step();
        assert_eq!(h.state().got, []);
        h.event(Event::Text("I".into()));
        h.event(Event::Text("W".into()));
        h.step();
        assert_eq!(std::mem::take(&mut h.state_mut().got), [Do::Int, Do::WhoUses]);
        // What was typed behind a key that opens a field is not for the row.
        h.input_mut().events.extend(["n", "p"].map(|t| Event::Text(t.into())));
        h.step();
        assert_eq!(std::mem::take(&mut h.state_mut().got), [Do::Name]);
        // Escape leaves the choice to what is done for it, and any other key puts it away at once.
        h.state_mut().pane.choice = Some(Choice { text: "This would cover health at +18".into(), ways: vec![] });
        h.key_press(Key::Escape);
        h.step();
        h.step();
        assert_eq!(std::mem::take(&mut h.state_mut().got), [Do::Escape]);
        assert!(h.state().pane.choice.is_some());
        h.event(Event::Text("i".into()));
        h.step();
        assert_eq!(std::mem::take(&mut h.state_mut().got), [Do::Int]);
        assert!(h.state().pane.choice.is_none());
    }
    set_hands(Hands::Hexed);
}

// ---------------------------------------------------------------- Cells and menus

/// The window, with rows drawn by hand on top of it.
struct Over {
    app: App,
    rows: Vec<Row>,
    /// The menu of the class is shown instead.
    class: Option<String>,
}

impl eframe::App for Over {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
        let ctx = ui.ctx().clone();
        if self.rows.is_empty() {
            return;
        }
        let types = Yours::read(&self.app.docs[0].project.source, &amend::others(&self.app.docs[0].know.types), 8).types().clone();
        let mut pane = std::mem::take(&mut self.app.classes.pane);
        let mut actions = vec![];
        egui::Area::new(Id::unique("over")).order(Order::Middle).fixed_pos(pos2(20.0, 60.0)).show(&ctx, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(620.0, 420.0), Sense::hover());
            ui.painter().rect_filled(all, 8.0, theme::BG());
            if let Some(class) = &self.class {
                let mut u = ui.new_child(UiBuilder::new().max_rect(all.shrink(10.0).with_max_x(all.left() + 280.0)));
                menu::class(&mut u, class, &mut pane, &mut actions);
                return;
            }
            for (i, r) in self.rows.iter().enumerate() {
                let line = Rect::from_min_size(all.min + vec2(8.0, 8.0 + 22.0 * i as f32), vec2(604.0, 22.0));
                let resp = ui.interact(line, Id::unique(("over-row", &*r.key.0)), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Row, true, format!("+{:X} {}", r.offset, r.name)));
                let text = |x: f32, t: &str, c| _ = ui.painter().text(pos2(line.left() + x, line.center().y), egui::Align2::LEFT_CENTER, t, theme::mono(11.5), c);
                text(4.0, &format!("{:02X}", r.offset), theme::FAINT());
                text(40.0, &r.name, theme::TEXT());
                text(420.0, &if r.what == Shown::Unknown { "unknown".into() } else { hexed::re::types::read::name(&r.ty) }, theme::DIM());
                menu::row(&resp, r, &mut pane, &types, Some("float 1.5"));
                let Some(e) = pane.editing.as_ref().filter(|e| e.cell.key == r.key || e.cell.key == Way::default() && i == 0) else { continue };
                let (a, b) = match e.cell.what {
                    Part::Name => (34.0, 170.0),
                    Part::Value => (180.0, 400.0),
                    Part::Type => (414.0, 600.0),
                    Part::Comment => (300.0, 600.0),
                    _ => (34.0, 130.0),
                };
                if !edit::cell(ui, Rect::from_min_max(line.min + vec2(a, 1.0), line.min + vec2(b, 21.0)), r, &mut pane, &types, &mut actions) {
                    pane.editing = None;
                }
            }
        });
        self.app.classes.pane = pane;
        for a in actions {
            self.app.act(&ctx, a);
        }
    }
}

/// A file with a class laid over its code, and its rows on top of the window.
fn over() -> (Harness<'static, Over>, u64) {
    let mut h: Harness<'static, Over> = Harness::builder().with_size(vec2(900.0, 640.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| Over { app: App::new(cc), rows: vec![], class: None });
    h.state_mut().app.add(own());
    (0..20).for_each(|_| h.step());
    let start = Instant::now();
    while h.state().app.busy() || h.state().app.docs[0].image.is_none() {
        assert!(start.elapsed().as_secs() < 90);
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
    let va = h.state().app.docs[0].image.as_ref().unwrap().entry.unwrap();
    let ctx = h.ctx.clone();
    for a in [append(PLAYER), Act::Open { at: format!("0x{va:X}"), ty: "Player".into() }] {
        h.state_mut().app.act(&ctx, Action::Class(a));
    }
    refresh(&mut h, va);
    (h, va)
}

fn refresh(h: &mut Harness<'static, Over>, va: u64) {
    let d = &h.state().app.docs[0];
    let y = Yours::read(&d.project.source, &amend::others(&d.know.types), 8);
    let rows: Vec<Row> = y.class("Player").unwrap().pieces.iter().map(|p| {
        let mut r = blank_row(format!("{:X}", p.offset), p.offset, p.size);
        (r.class, r.va, r.comment, r.ty) = ("Player".into(), Some(va + p.offset as u64), p.comment.as_str().into(), p.ty.clone());
        if p.what != What::Unknown {
            (r.what, r.name, r.at.name) = (if matches!(p.ty, Type::Pointer(_)) { Shown::Pointer } else { Shown::Field }, p.name.as_str().into(), p.name.clone());
        }
        r
    }).collect();
    h.state_mut().rows = rows;
    (0..4).for_each(|_| h.step());
}

fn ask(h: &mut Harness<'static, Over>, key: &str, what: Do) {
    let (ctx, rows) = (h.ctx.clone(), h.state().rows.clone());
    h.state_mut().app.classes.pane.focus = Some(Way(key.into()));
    keys::perform(&mut h.state_mut().app, &ctx, &rows, what);
    (0..3).for_each(|_| h.step());
}

fn letters(h: &mut Harness<'static, Over>, text: &str) {
    for c in text.chars() {
        h.event(Event::Text(c.to_string()));
        h.step();
    }
    h.step();
}

fn text(h: &Harness<'static, Over>) -> Option<(Part, String)> {
    h.state().app.classes.pane.editing.as_ref().map(|e| (e.cell.what, e.text.clone()))
}

fn enter(h: &mut Harness<'static, Over>, k: Key) {
    h.key_press(k);
    (0..5).for_each(|_| h.step());
}

#[test]
fn what_is_typed_is_taken_at_enter_and_tab() {
    let (mut h, va) = over();
    let has = |h: &Harness<'static, Over>, what: &str| h.state().app.docs[0].project.source.contains(what);
    ask(&mut h, "18", Do::Name);
    assert_eq!(text(&h), Some((Part::Name, "health".into())));
    // A name that is taken: the field stays, and says so.
    letters(&mut h, "speed");
    enter(&mut h, Key::Enter);
    assert_eq!(text(&h), Some((Part::Name, "speed".into())));
    assert!(has(&h, "int health;"));
    shot(&mut h, "editing-name");
    // All of it is still there to be put right.
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    letters(&mut h, "life");
    enter(&mut h, Key::Tab);
    assert!(has(&h, "int life;"), "{}", h.state().app.docs[0].project.source);
    let v = text(&h).expect("the value is next");
    assert_eq!(v.0, Part::Value);
    // Escape writes nothing.
    let before = h.state().app.docs[0].buffer.generation;
    letters(&mut h, "77");
    enter(&mut h, Key::Escape);
    assert_eq!((text(&h), h.state().app.docs[0].buffer.generation), (None, before));
    refresh(&mut h, va);
    // Nor does a click elsewhere.
    ask(&mut h, "18", Do::Value);
    letters(&mut h, "78");
    let away = pos2(860.0, 600.0);
    h.hover_at(away);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: away, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    (0..3).for_each(|_| h.step());
    assert_eq!((text(&h), h.state().app.docs[0].buffer.generation), (None, before));
    // Enter does.
    ask(&mut h, "18", Do::Value);
    letters(&mut h, "x");
    shot(&mut h, "editing-value");
    enter(&mut h, Key::Enter);
    assert_eq!((text(&h), h.state().app.docs[0].buffer.generation), (Some((Part::Value, "x".into())), before), "that is no number");
    h.key_press(Key::Backspace);
    h.step();
    letters(&mut h, "1234");
    enter(&mut h, Key::Enter);
    let d = &h.state().app.docs[0];
    let at = d.image.as_ref().unwrap().va_to_offset(va + 0x18).unwrap();
    assert_eq!((text(&h), d.buffer.view().slice(at..at + 4).into_owned()), (None, 1234u32.to_le_bytes().to_vec()), "{:?}", h.state().app.messages());
    // Unknown bytes take as many as there are.
    ask(&mut h, "28", Do::Value);
    letters(&mut h, "01 02 03 04");
    enter(&mut h, Key::Enter);
    assert!(text(&h).is_some());
    letters(&mut h, "05060708");
    enter(&mut h, Key::Enter);
    let d = &h.state().app.docs[0];
    assert_eq!((text(&h), d.buffer.view().slice(at + 0x10..at + 0x18).into_owned()), (None, vec![1, 2, 3, 4, 5, 6, 7, 8]));
}

#[test]
fn types_are_offered_while_one_types() {
    let (mut h, va) = over();
    let has = |h: &Harness<'static, Over>, what: &str| h.state().app.docs[0].project.source.contains(what);
    ask(&mut h, "10", Do::Type);
    shot(&mut h, "editing-types");
    letters(&mut h, "play");
    shot(&mut h, "editing-types-typed");
    // `play` is no type, so Enter takes the first of them.
    h.key_press(Key::ArrowDown);
    h.step();
    enter(&mut h, Key::Enter);
    let at_10 = h.state().app.docs[0].project.source.lines().nth(4).unwrap_or_default().trim().to_string();
    assert_eq!((text(&h), at_10.as_str()), (None, "Player *pointer_10;"), "{}", h.state().app.docs[0].project.source);
    refresh(&mut h, va);
    // Only the number is selected.
    ask(&mut h, "28", Do::Array);
    assert_eq!(text(&h), Some((Part::Type, "int[2]".into())));
    letters(&mut h, "1");
    assert_eq!(text(&h), Some((Part::Type, "int[1]".into())));
    enter(&mut h, Key::Enter);
    assert!(text(&h).is_none() && has(&h, "[1]"), "{:?} {}", h.state().app.messages(), h.state().app.docs[0].project.source);
    refresh(&mut h, va);
    // The class and its size have cells of their own.
    ask(&mut h, "0", Do::Size);
    assert_eq!(text(&h), Some((Part::Size, "0x30".into())));
    letters(&mut h, "0x40");
    enter(&mut h, Key::Enter);
    assert_eq!((text(&h), h.state().app.messages().last().copied()), (None, Some("Player is 0x40 bytes now")));
    refresh(&mut h, va);
    ask(&mut h, "0", Do::RenameClass);
    letters(&mut h, "Hero");
    enter(&mut h, Key::Enter);
    assert!(text(&h).is_none() && has(&h, "struct Hero {"), "{:?}", h.state().app.messages());
}

/// What the file or the program has at an address now.
fn there(h: &Harness<'static, Over>, va: u64, n: u64) -> Vec<u8> {
    let d = &h.state().app.docs[0];
    let at = d.image.as_ref().unwrap().va_to_offset(va).unwrap();
    d.buffer.view().slice(at..at + n).into_owned()
}

/// Tab goes through all cells of a row, and one that nobody typed into is as good as passed over. That its text
/// would make other bytes says nothing: there are many that read as `true`, and as many that are no number.
#[test]
fn a_value_nobody_changed_is_not_written() {
    let (mut h, va) = over();
    let ctx = h.ctx.clone();
    h.state_mut().app.act(&ctx, Action::SetSource(PLAYER.replace("BYTE unknown_10[8];", "bool alive; BYTE unknown_11[7];")));
    let d = &mut h.state_mut().app.docs[0];
    let at = d.image.as_ref().unwrap().va_to_offset(va).unwrap();
    d.write(at + 0xC, &0x7FC0_0001u32.to_le_bytes(), false, 0.0);
    d.write(at + 0x10, &[2], false, 0.0);
    refresh(&mut h, va);
    let state = |h: &Harness<'static, Over>| (h.state().app.docs[0].buffer.generation, h.state().app.classes.history.done.len(), there(h, va, 0x30));
    let before = state(&h);
    for (key, shown) in [("C", "NaN"), ("10", "true"), ("18", ""), ("28", "")] {
        for k in [Key::Tab, Key::Enter] {
            ask(&mut h, key, Do::Value);
            let t = text(&h).unwrap_or_else(|| panic!("{key}: {:?}", h.state().app.messages()));
            assert!(t.0 == Part::Value && (shown.is_empty() || t.1 == shown), "{t:?}");
            enter(&mut h, k);
            assert_eq!(text(&h).map(|t| t.0), (k == Key::Tab).then_some(Part::Type), "{:?}", h.state().app.messages());
            assert!(state(&h) == before, "{key} by {k:?}");
        }
    }
    enter(&mut h, Key::Escape);
    // Typed, it is meant.
    ask(&mut h, "10", Do::Value);
    letters(&mut h, "false");
    enter(&mut h, Key::Enter);
    assert_eq!((there(&h, va + 0x10, 1), state(&h).1), (vec![0], before.1 + 1));
}

/// The program went on writing there while the field was open, and what it wrote is not turned back.
#[test]
fn a_value_that_moves_is_not_turned_back() {
    let (first, memory) = program();
    let view = first.state().debug.view().unwrap();
    drop(first);
    let mut h: Harness<'static, Over> = Harness::builder().with_size(vec2(900.0, 640.0)).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().build_eframe(|cc| Over { app: App::new(cc), rows: vec![], class: None });
    h.state_mut().app.debug.state.stand_in = Some(StandIn::new((*view).clone(), Some(memory.clone())));
    (0..20).for_each(|_| h.step());
    let ctx = h.ctx.clone();
    for a in [append(PLAYER), Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() }] {
        h.state_mut().app.act(&ctx, Action::Class(a));
    }
    h.state_mut().app.debug.state.stand_in = Some(StandIn::new(State { status: Status::Running, revision: 5, ..(*view).clone() }, Some(memory.clone())));
    refresh(&mut h, FIRST);
    let sent = |h: &Harness<'static, Over>| h.state().app.program.sent.iter().filter(|c| matches!(c, Command::Write(..))).count();
    let n = h.state().app.classes.history.done.len();
    ask(&mut h, "18", Do::Value);
    assert_eq!(text(&h), Some((Part::Value, "100".into())), "{:?}", h.state().app.messages());
    memory.put(FIRST + 0x18, &95u32.to_le_bytes());
    enter(&mut h, Key::Tab);
    assert_eq!((text(&h).map(|t| t.0), sent(&h), h.state().app.classes.history.done.len()), (Some(Part::Type), 0, n));
    ask(&mut h, "18", Do::Value);
    letters(&mut h, "50");
    enter(&mut h, Key::Tab);
    assert_eq!((sent(&h), h.state().app.classes.history.done.len()), (1, n + 1), "{:?}", h.state().app.messages());
}

/// Some types cannot be typed again, such as a pointer to a class that is gone. Nobody asked for another one.
#[test]
fn a_type_nobody_changed_stays() {
    let (mut h, va) = over();
    let ctx = h.ctx.clone();
    let source = |h: &Harness<'static, Over>| h.state().app.docs[0].project.source.clone();
    let check = |h: &mut Harness<'static, Over>, shown: &str| {
        refresh(h, va);
        let before = (source(h), h.state().app.classes.history.done.len());
        for k in [Key::Tab, Key::Enter] {
            ask(h, "10", Do::Type);
            assert_eq!(text(h), Some((Part::Type, shown.into())));
            enter(h, k);
            assert_eq!(text(h).map(|t| t.0), (k == Key::Tab).then_some(Part::Comment), "{:?}", h.state().app.messages());
            assert_eq!((source(h), h.state().app.classes.history.done.len()), before);
        }
        // Typed away and back again it is still the same.
        ask(h, "10", Do::Type);
        h.key_press(Key::End);
        h.step();
        letters(h, "*");
        h.key_press(Key::Backspace);
        h.step();
        h.step();
        assert_eq!(text(h), Some((Part::Type, shown.into())));
        enter(h, Key::Enter);
        assert_eq!((text(h), source(h)), (None, before.0));
    };
    let first = format!("struct Able {{\n    int x;\n}};\n{}", PLAYER.replace("BYTE unknown_10[8];", "struct Gone *far_;"));
    h.state_mut().app.act(&ctx, Action::SetSource(first.clone()));
    check(&mut h, "Gone *");
    // The same for one that was removed.
    h.state_mut().app.act(&ctx, Action::SetSource(first.replace("struct Gone *far_;", "Foe *far_;") + "\nstruct Foe {\n    int y;\n};"));
    (0..3).for_each(|_| h.step());
    h.state_mut().app.act(&ctx, Action::Class(Act::RemoveClass("Foe".into())));
    assert!(!source(&h).contains("struct Foe {"), "{:?}", h.state().app.messages());
    check(&mut h, "Foe *");
    // One of the list is taken when it is chosen.
    ask(&mut h, "10", Do::Type);
    h.key_press(Key::ArrowDown);
    h.step();
    enter(&mut h, Key::Enter);
    assert!(text(&h).is_none() || h.state().app.classes.pane.choice.is_some());
    assert!(!source(&h).contains("Foe *far_"), "{}", source(&h));
}

/// A field belongs to the object it was opened in.
#[test]
fn a_field_does_not_go_along_to_another_file() {
    let (mut h, va) = over();
    h.state_mut().app.add(Buffer::from_vec(vec![7; 64]));
    h.state_mut().app.active = 0;
    (0..5).for_each(|_| h.step());
    refresh(&mut h, va);
    ask(&mut h, "18", Do::Name);
    letters(&mut h, "life");
    assert!(text(&h).is_some());
    h.state_mut().app.active = 1;
    enter(&mut h, Key::Enter);
    assert!(text(&h).is_none() && h.state().app.docs.iter().all(|d| !d.project.source.contains("life")));
}

#[test]
fn menus_say_what_can_be_done() {
    let (mut h, _) = over();
    let r = h.get_by_label("+18 health").rect();
    h.hover_at(r.center());
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: r.center(), button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    (0..20).for_each(|_| h.step());
    shot(&mut h, "editing-menu");
    assert_eq!(h.state().app.classes.pane.focus, Some(Way("18".into())));
    h.get_by_label("Say what it is").click();
    (0..20).for_each(|_| h.step());
    shot(&mut h, "editing-menu-types");
    // What is asked for there is done in the next frame. The pane itself is not on screen, so it knows of no
    // rows, and that is what it says.
    h.get_by_label("Duplicate the class").click();
    (0..5).for_each(|_| h.step());
    assert_eq!(h.state().app.messages(), ["Choose a field in Classes first"]);
    h.state_mut().class = Some("Player".into());
    (0..10).for_each(|_| h.step());
    shot(&mut h, "editing-class-menu");
    h.get_by_label("Remove the class").click();
    (0..5).for_each(|_| h.step());
    assert!(!h.state().app.docs[0].project.source.contains("struct Player {"), "{:?}", h.state().app.messages());
}
