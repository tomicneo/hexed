//! Changing classes and values: what each key does to a row, what goes with it, and how it is taken back.
//! The rows are made by hand here, as the pane would show them. PNGs go to `shots/know-editing-*.png`.
mod window;
use hexed::{
    dbg::{Armed, Breakpoint, Command, Place, Status, Then, Trigger, View as State},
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
            model::{Cell, Choice, Key as Way, Part, Pinned},
            rows::{Plan, Row, Shown},
        },
        commands::{set_hands, shortcut_for},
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
                menu::row(&resp, r, &mut pane, &types, &mut actions);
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
    assert!(text(&h).is_none() && has(&h, "Player *field_10") || has(&h, "Player *"), "{:?} {}", text(&h), h.state().app.docs[0].project.source);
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
