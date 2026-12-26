//! The pane "Classes" over the memory of a program that is made by hand: its rows, what it says where there
//! are none, and what it costs. PNGs go to `shots/know-classes-pane-*.png`.
mod window;
use hexed::{
    dbg::{Armed, Batch, Breakpoint, Past, Place, Reason, Status, Then, Trigger, View as State, moment::When},
    re::know::Project,
    ui::classes::{Act, commit, draw, keys, model::Key as Row, rows::Wants},
    ui::{debug::StandIn, panes::Do},
};
use egui_kittest::kittest::NodeT;
use std::path::Path;
use window::{game::*, *};

const PLAYER: &str = "struct Item {\n    int id;\n    float weight; // in kilos\n};\nstruct Player {\n    void **__vfptr;\n    int id;\n    float speed; // metres per second\n    uint8_t unknown_10[8];\n    int health; // current hit points\n    Player *target;\n    Item bag[300];\n    void *raw;\n    int a : 3;\n    int b : 5;\n    const char *title;\n};";

fn kept(h: &H) -> Project {
    h.state().settings.projects.get(Path::new("C:/samples/game.exe")).cloned().unwrap_or_default()
}

fn act(h: &mut H, a: Act) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Class(a));
}

/// Go on with another view of the program.
fn change(h: &mut H, f: impl FnOnce(&mut State)) {
    let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
    let mut v = (*s.view).clone();
    v.revision += 1;
    f(&mut v);
    s.view = v.into();
}

/// The pane with these objects open, and what the user wrote.
fn pane(source: &str, objects: &[(&str, &str)]) -> (H, Arc<Fake>) {
    let (mut h, memory) = program();
    if !source.is_empty() {
        act(&mut h, Act::Append { doc: None, text: source.into() });
    }
    for (at, ty) in objects {
        act(&mut h, Act::Open { at: (*at).into(), ty: (*ty).into() });
    }
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Classes);
    settle(&mut h, 30);
    // Away from it and back, which gives the keyboard to something in it.
    for d in [Do::Next, Do::Previous] {
        h.state_mut().act(&ctx, Action::Panes(d));
        settle(&mut h, 3);
    }
    (h, memory)
}

fn rect(h: &H) -> Rect {
    h.state().panes.rect(View::Classes.id()).unwrap().1
}

fn fill(h: &mut H) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Panes(Do::Fill));
    settle(h, 40);
}

/// Where something of a row is, by its key.
fn at(h: &H, key: &str, part: &str) -> Rect {
    let id = draw::row_id(&Row(key.into()));
    h.ctx.read_response(if part.is_empty() { id } else { id.with(part) }).unwrap_or_else(|| panic!("no {key} on screen")).rect
}

/// Unfold a row, or fold it.
fn flip(h: &mut H, key: &str) {
    let r = at(h, key, "caret");
    click_at(h, r.center(), PointerButton::Primary);
}

/// Click a row, which gives it the keyboard.
fn pick(h: &mut H, key: &str) {
    let r = at(h, key, "");
    click_at(h, r.center(), PointerButton::Primary);
}

fn keys(h: &H) -> Vec<String> {
    let p = &h.state().classes.pane.rows.plan;
    (0..p.len()).map(|i| p.row(i).key.0.to_string()).collect()
}

/// Everything in the pane that has a name.
fn labels(h: &H) -> Vec<String> {
    let r = rect(h).expand(1.0);
    let name = |n: egui_kittest::Node| n.accesskit_node().label().or(n.accesskit_node().value());
    h.query_all_by(|n| n.label().is_some() || n.value().is_some()).filter(|n| r.contains(n.rect().center())).filter_map(name).collect()
}

#[track_caller]
fn says(h: &H, text: &str) {
    let all = labels(h);
    assert!(all.iter().any(|l| l == text), "no {text:?} in {all:?}");
}

/// Steps until nothing asks for another frame.
#[track_caller]
fn rest(h: &mut H) {
    assert!(h.try_run().is_ok(), "{:?}", h.ctx.repaint_causes());
}

fn run(v: &mut State) {
    v.status = Status::Running;
}

/// Whether the pane asks for frames. The bar goes on counting the seconds, and asks for some of its own.
fn ours(h: &H) -> bool {
    h.ctx.repaint_causes().iter().any(|c| c.file.contains("classes") || c.file.ends_with("anim.rs") || c.file.contains("moving"))
}

/// Steps for a second at least, until this is so.
fn waited(h: &mut H, what: &dyn Fn(&H) -> bool) -> bool {
    (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(5));
        h.step();
        what(h)
    })
}

/// Another stop of the program, and time to look at it.
fn stop(h: &mut H) {
    change(h, |v| (v.stop, v.status) = (v.stop + 1, Status::Stopped(hexed::dbg::Reason::Step)));
    settle(h, 10);
}

fn write(h: &mut H, source: &str) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::SetSource(source.into()));
    settle(h, 10);
}

fn filter(h: &mut H, text: &str) {
    h.ctx.memory_mut(|m| m.request_focus(Id::unique("classes-filter")));
    typed(h, text);
}

#[test]
fn an_object_shows_its_fields() {
    let (mut h, memory) = pane(PLAYER, &[("game.exe+3010", ""), ("rcx", "Player")]);
    for label in ["id 0", "speed 1.5", "health 100", "padding", "raw 0", "bag 300 items", "10 00 00 00 00 00 00 00 00"] {
        says(&h, label);
    }
    assert_eq!(keys(&h)[..5], ["0>", "8", "C", "10", "18"]);
    // Another stop, and what it changed.
    memory.put(HEAP + 0x100 + 0x988, &(HEAP + 0x2000).to_le_bytes());
    memory.put(HEAP + 0x100 + 0x998, &(DATA + 0x200).to_le_bytes());
    memory.put(DATA + 0x200, b"King of the hill\0");
    memory.put(HEAP + 0x110, &1069547520u32.to_le_bytes());
    memory.put(HEAP + 0x118, &93u32.to_le_bytes());
    change(&mut h, |v| v.stop += 1);
    settle(&mut h, 10);
    says(&h, "health 93");
    says(&h, "title \"King of the hill\"");
    pick(&mut h, "10");
    assert_eq!(h.state().classes.pane.focus, Some(Row("10".into())));
    rest(&mut h);
    shot(&mut h, "classes-pane-one");
    for key in ["20>", "28", "28/[1]"] {
        flip(&mut h, key);
    }
    says(&h, "weight 0");
    shot(&mut h, "classes-pane-open");
    fill(&mut h);
    shot(&mut h, "classes-pane-wide");
    h.state_mut().settings.theme = "filings".into();
    settle(&mut h, 60);
    rest(&mut h);
    shot(&mut h, "classes-pane-light");
    // Folded again it is as before.
    for key in ["28", "20>"] {
        flip(&mut h, key);
    }
    assert!(keys(&h).iter().all(|k| !k.contains('/')), "{:?}", keys(&h));
}

/// Bytes that nobody has named are shown, unfolded and walked through without making a class of them.
#[test]
fn an_address_alone_changes_nothing() {
    let (mut h, memory) = pane("", &[("rcx", "")]);
    let was = (kept(&h).source, doc(&h).know.types.libs.len());
    says(&h, "No class yet. Name or type a field and one is made");
    assert_eq!(keys(&h).len(), 16);
    pick(&mut h, "8");
    h.state_mut().classes.pane.focus = Some(Row("78".into()));
    settle(&mut h, 5);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(draw::row_id(&Row("78".into()))), "the keyboard goes along");
    h.state_mut().classes.pane.widths.insert(Row("78".into()), 4);
    settle(&mut h, 5);
    assert_eq!(keys(&h).len(), 17);
    assert_eq!((kept(&h).source, doc(&h).know.types.libs.len()), was);
    assert!(!doc(&h).buffer.dirty() && h.state().classes.history.done.is_empty());
    // Where nothing can be read there are no zeroes.
    act(&mut h, Act::Open { at: format!("{:X}", HEAP + 0x3FC0), ty: String::new() });
    act(&mut h, Act::Open { at: "5000".into(), ty: String::new() });
    settle(&mut h, 10);
    says(&h, "The memory at 5000 cannot be read");
    rest(&mut h);
    shot(&mut h, "classes-pane-unreadable");
    let reads = memory.reads();
    (0..30).for_each(|_| h.step());
    assert_eq!(memory.reads(), reads);
}

/// While nothing changes nothing is drawn and nothing is read. What does change shines, and goes out again.
#[test]
fn at_rest_nothing_is_read() {
    let (mut h, memory) = pane(PLAYER, &[("[game.exe+3010]", "Player")]);
    // The bytes read what they show in every frame, and are out of the way so.
    fill(&mut h);
    change(&mut h, run);
    settle(&mut h, 30);
    let (reads, start) = (memory.reads(), Instant::now());
    while start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
        assert!(!ours(&h), "{:?}", h.ctx.repaint_causes());
    }
    assert_eq!(memory.reads(), reads);
    // The program writes, and the row says so without anything being read here.
    memory.put(HEAP + 0x118, &77u32.to_le_bytes());
    assert!(waited(&mut h, &|h| labels(h).iter().any(|l| l == "health 77")));
    assert_eq!(memory.reads(), reads);
    shot(&mut h, "classes-pane-glow");
    // What asked for a frame is known in the next one, and this one may have come from elsewhere.
    h.step();
    assert!(ours(&h), "it goes out over time");
    (0..120).for_each(|_| h.step());
    assert!(!ours(&h), "{:?}", h.ctx.repaint_causes());
    // The pointer that leads here changes, and the object is somewhere else.
    memory.put(DATA + 0x10, &(HEAP + 0x140).to_le_bytes());
    assert!(waited(&mut h, &|h| labels(h).iter().any(|l| l == "id 1")), "{:?}", labels(&h));
    assert!(h.state().classes.pane.memory.changed(&(DATA + 0x10..DATA + 0x18)).is_some());
}

/// A program that runs gets memory of which its last stop knows nothing. What leads there is a pointer all the same.
#[test]
fn memory_that_came_since_the_stop_is_known() {
    let new = 0x30_0000_0000u64;
    let (mut h, memory) = program();
    memory.put(HEAP + 0x2000, &[0; 0x20]);
    memory.put(HEAP + 0x2000, &new.to_le_bytes());
    act(&mut h, Act::Open { at: format!("{:X}", HEAP + 0x2000), ty: String::new() });
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Classes);
    change(&mut h, run);
    fill(&mut h);
    pick(&mut h, "0");
    settle(&mut h, 20);
    says(&h, "Read as pointer: -");
    let map: Vec<_> = h.state().debug.view().unwrap().regions.to_vec();
    let region = hexed::dbg::Region { range: new..new + 0x1000, kind: hexed::dbg::RegionKind::Private, ..map.last().unwrap().clone() };
    let i = map.partition_point(|r| r.range.start < new);
    *memory.3.lock().unwrap() = Some([&map[..i], &[region], &map[i..]].concat());
    memory.0.lock().unwrap().insert(new, [&b"Hello new text\0"[..], &[0; 0xFF1]].concat());
    // The map is asked for once a second.
    let told = |h: &H| labels(h).iter().any(|l| l == "Read as pointer: \"Hello new text\"");
    assert!((0..5).any(|_| waited(&mut h, &told)), "{:?}", labels(&h));
    shot(&mut h, "classes-pane-grown");
    // As often as it comes, one that is the same is none.
    let map = h.state().classes.pane.memory.regions().clone();
    waited(&mut h, &|_| false);
    waited(&mut h, &|_| false);
    assert!(std::sync::Arc::ptr_eq(&map, h.state().classes.pane.memory.regions()));
    // What the row may be is taken as such, too.
    pick(&mut h, "0");
    let rows = h.state().classes.pane.rows.plan.clone();
    keys::perform(h.state_mut(), &ctx, &*rows, keys::Do::Take);
    settle(&mut h, 10);
    assert!(kept(&h).source.contains("char *"), "{} {:?}", kept(&h).source, h.state().messages());
}

/// A pointer that leads nowhere keeps the rows below it, and so does one that leads elsewhere.
#[test]
fn rows_stay_while_a_pointer_goes_to_nothing() {
    let (mut h, memory) = pane(PLAYER, &[("rcx", "Player")]);
    memory.put(HEAP + 0x120, &(HEAP + 0x140).to_le_bytes());
    change(&mut h, |v| v.stop += 1);
    settle(&mut h, 10);
    flip(&mut h, "20>");
    let rows = keys(&h);
    assert!(rows.contains(&"20>/18".into()));
    says(&h, "id 1");
    let to = |h: &mut H, va: u64| {
        memory.put(HEAP + 0x120, &va.to_le_bytes());
        change(h, |v| v.stop += 1);
        settle(h, 10);
        assert_eq!(keys(h), rows, "{va:X}");
    };
    to(&mut h, 0);
    says(&h, "target 0");
    says(&h, "id nothing there");
    shot(&mut h, "classes-pane-null");
    to(&mut h, 0x5000);
    says(&h, "id cannot be read");
    to(&mut h, HEAP + 0x180);
    says(&h, "id 2");
}

/// What needs registers is known at a stop, and what was left of an earlier run is said to be that.
#[test]
fn every_state_has_its_words() {
    let (mut h, _) = pane(PLAYER, &[("rcx", "Player")]);
    change(&mut h, run);
    settle(&mut h, 10);
    says(&h, "Known only while the program stands");
    says(&h, "health 100");
    // Another run of it.
    change(&mut h, |v| (v.pid, v.stop) = (5000, 9));
    settle(&mut h, 10);
    says(&h, "This address was of an earlier run");
    says(&h, "health");
    shot(&mut h, "classes-pane-earlier");
    click(&mut h, "Look anyway");
    assert_eq!(kept(&h).objects[0].pid, Some(5000));
    // A question that cannot be read, and a class that cannot be taken apart.
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::SetSource(format!("struct Wrong {{\n    NO_SUCH_TYPE x;\n}};\n{PLAYER}")));
    settle(&mut h, 10);
    says(&h, "Line 2 of your types cannot be read. The rest still works");
    shot(&mut h, "classes-pane-mistake");
    act(&mut h, Act::Open { at: "game.exe+3010".into(), ty: "Gone".into() });
    settle(&mut h, 5);
    says(&h, "Nothing is called Gone any more");
}

/// An address is typed into a new tab, and what is wrong with it is said there.
#[test]
fn an_address_opens_an_object() {
    let (mut h, _) = pane(PLAYER, &[]);
    shot(&mut h, "classes-pane-none");
    let field = Id::unique("classes-address");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(field), "without a row the keyboard is there");
    typed(&mut h, "nonsense+");
    press(&mut h, Key::Enter);
    assert!(kept(&h).objects.is_empty());
    shot(&mut h, "classes-pane-wrong");
    h.ctx.memory_mut(|m| m.request_focus(field));
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "[game.exe+3010]");
    press(&mut h, Key::Enter);
    assert_eq!(kept(&h).objects.iter().map(|o| o.at.as_str()).collect::<Vec<_>>(), ["[game.exe+3010]"]);
    // Its class comes from the list of all of them.
    click(&mut h, "Class: No class");
    settle(&mut h, 20);
    shot(&mut h, "classes-pane-picker");
    click(&mut h, "Class Player");
    settle(&mut h, 10);
    assert_eq!(kept(&h).objects[0].ty, "Player");
    says(&h, "health 100");
    // Another one, and back. How the first was left is not forgotten.
    flip(&mut h, "20>");
    let rows = keys(&h).len();
    click(&mut h, "Another object");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(field));
    typed(&mut h, "rcx");
    shot(&mut h, "classes-pane-another");
    press(&mut h, Key::Enter);
    settle(&mut h, 10);
    assert_eq!((kept(&h).objects.len(), keys(&h).len()), (2, 16));
    click(&mut h, "Object Player");
    assert_eq!(keys(&h).len(), rows);
    // Closing a tab forgets the object and not the class.
    click(&mut h, "Close Player");
    assert_eq!((kept(&h).objects.len(), kept(&h).source.contains("struct Player")), (1, true));
}

#[test]
fn a_filter_and_what_changed_leave_the_rest_out() {
    let (mut h, memory) = pane(PLAYER, &[("[game.exe+3010]", "Player")]);
    let all = keys(&h).len();
    h.ctx.memory_mut(|m| m.request_focus(Id::unique("classes-filter")));
    typed(&mut h, "hit po");
    assert_eq!(keys(&h), ["18"], "by its comment");
    shot(&mut h, "classes-pane-filter");
    press(&mut h, Key::Escape);
    assert_eq!(keys(&h).len(), all);
    click(&mut h, "Only what changed");
    assert_eq!(keys(&h).len(), 0);
    memory.put(HEAP + 0x10C, &2.5f32.to_le_bytes());
    change(&mut h, |v| v.stop += 1);
    settle(&mut h, 10);
    assert_eq!(keys(&h), ["C"]);
    says(&h, "speed 2.5");
    click(&mut h, "Only what changed");
    assert_eq!(keys(&h).len(), all);
}

/// A breakpoint that is there shows, and the field with the focus is what its key is about.
#[test]
fn a_field_that_is_watched_has_a_dot() {
    let (mut h, _) = pane(PLAYER, &[("rcx", "Player")]);
    let b = Breakpoint { trigger: Trigger::Write(4), then: Then::Stop, ..Breakpoint::at(Place::Address(HEAP + 0x118)) };
    change(&mut h, |v| v.breakpoints = vec![Armed { id: 1, spec: b, address: Some(HEAP + 0x118), hits: 0, error: String::new() }]);
    settle(&mut h, 10);
    pick(&mut h, "18");
    assert_eq!(h.state().classes.pane.watching, Some(draw::row_id(&Row("18".into()))));
    shot(&mut h, "classes-pane-dot");
}

/// A class of two hundred thousand rows costs what is on screen.
#[test]
fn a_huge_class_costs_what_is_seen() {
    let (mut h, memory) = pane("struct Huge {\n    int first;\n    uint8_t unknown_4[0x180000];\n    int last;\n};", &[("rcx", "Huge")]);
    let n = keys(&h).len();
    assert!(n > 190_000);
    rest(&mut h);
    let (reads, start) = (memory.reads(), Instant::now());
    (0..60).for_each(|_| h.step());
    let each = start.elapsed() / 60;
    assert_eq!(memory.reads(), reads);
    assert!(each < Duration::from_millis(60), "{each:?} for a frame");
    // The last one comes on screen when it gets the focus.
    pick(&mut h, "0");
    let p = h.state().classes.pane.rows.plan.clone();
    let last = p.row(n - 1).key;
    h.state_mut().classes.pane.focus = Some(last.clone());
    settle(&mut h, 10);
    let (all, one) = (rect(&h), at(&h, &last.0, ""));
    assert!(all.expand(1.0).contains_rect(one), "{one} in {all}");
    assert!(memory.reads() - reads <= 16, "{} reads", memory.reads() - reads);
}

/// As small as a pane gets, and as it is given to a file without a program.
#[test]
fn small_and_without_a_program() {
    let mut h = blank([900.0, 700.0]);
    h.state_mut().add(Buffer::from_vec((0..=255).collect()));
    settle(&mut h, 10);
    act(&mut h, Act::Append { doc: None, text: "struct Head {\n    uint32_t magic;\n    uint16_t parts[4];\n    float ratio;\n    uint8_t unknown_10[0x10];\n};".into() });
    act(&mut h, Act::Open { at: "10".into(), ty: "Head".into() });
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Classes);
    settle(&mut h, 30);
    says(&h, "magic 319951120");
    flip(&mut h, "4");
    says(&h, "[1] 5910");
    rest(&mut h);
    shot(&mut h, "classes-pane-file");
    let kept: Vec<_> = h.state().docs[0].project.objects.iter().map(|o| o.at.clone()).collect();
    assert_eq!(kept, ["10"]);
}

/// Without motion a change is still seen, and goes out at once instead of fading.
#[test]
fn without_motion_a_change_is_still_seen() {
    let (mut h, memory) = pane(PLAYER, &[("[game.exe+3010]", "Player")]);
    h.state_mut().settings.reduce_motion = true;
    change(&mut h, run);
    settle(&mut h, 30);
    memory.put(HEAP + 0x118, &77u32.to_le_bytes());
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(5));
        h.step();
        if labels(&h).iter().any(|l| l == "health 77") {
            break;
        }
    }
    says(&h, "health 77");
    shot(&mut h, "classes-pane-steady");
    let picture = |h: &mut H| {
        let (r, by) = (at(h, "18", ""), h.ctx.pixels_per_point());
        let image = h.render().unwrap();
        image.get_pixel(((r.left() + 5.0) * by) as u32, (r.center().y * by) as u32).0
    };
    let bright = picture(&mut h);
    (0..120).for_each(|_| h.step());
    assert_ne!(picture(&mut h), bright, "it goes out");
}

/// In a small window, light as well, the names and values are what is left.
#[test]
fn a_narrow_pane_keeps_names_and_values() {
    let (mut h, _) = pane(PLAYER, &[("[game.exe+3010]", "Player"), ("rcx", ""), ("game.exe+3000", "Item"), ("140003100", "")]);
    fill(&mut h);
    h.set_size(egui::vec2(360.0, 460.0));
    settle(&mut h, 20);
    act(&mut h, Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() });
    settle(&mut h, 20);
    says(&h, "health 100");
    shot(&mut h, "classes-pane-narrow");
    h.state_mut().settings.theme = "filings".into();
    settle(&mut h, 60);
    rest(&mut h);
    shot(&mut h, "classes-pane-narrow-light");
}

/// Beside a file, an address of a program that is gone says that, and nothing of the file is shown for it.
#[test]
fn an_ended_program_says_so() {
    let mut h = blank([1100.0, 860.0]);
    h.state_mut().add(Buffer::from_vec((0..=255).collect()));
    settle(&mut h, 10);
    act(&mut h, Act::Append { doc: None, text: PLAYER.into() });
    act(&mut h, Act::Open { at: "10".into(), ty: "Item".into() });
    h.state_mut().docs[0].project.objects[0].pid = Some(4242);
    let (g, _) = program();
    let view = State { status: Status::Exited(0), ..(*g.state().debug.view().unwrap()).clone() };
    h.state_mut().debug.state.stand_in = Some(StandIn::new(view, None));
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Classes);
    settle(&mut h, 30);
    says(&h, "The program has ended");
    says(&h, "id");
    rest(&mut h);
    shot(&mut h, "classes-pane-ended");
    h.state_mut().debug.state.stand_in = None;
    settle(&mut h, 10);
    says(&h, "This address was of an earlier run");
}

/// Of an earlier stop only little memory is kept. That is nobody's mistake, and no memory that cannot be read.
#[test]
fn what_was_not_kept_of_a_moment_is_said_so() {
    let (mut h, _) = pane(PLAYER, &[(&format!("{:X}", HEAP + 0x100), "Player"), ("[game.exe+3010]", "Player")]);
    fill(&mut h);
    settle(&mut h, 10);
    says(&h, "health 100");
    let v = h.state().debug.view().unwrap();
    let past = Past { stop: 1, thread: 1, reason: Reason::Step, registers: v.registers.clone().into(), frames: v.frames.clone().into(), stack: (0x7_F000, [0; 64].into()), modules: v.modules.clone(), regions: v.regions.clone() };
    h.state_mut().debug.state.stand_in.as_mut().unwrap().batch = Batch { stops: [past].into(), modules: v.modules.clone(), ..Default::default() };
    change(&mut h, |v| v.stop = 2);
    settle(&mut h, 10);
    assert!(h.state_mut().debug.look_at(When::Stop(1)));
    settle(&mut h, 10);
    says(&h, "Where it was is not known for this moment");
    says(&h, "health not known for this moment");
    says(&h, "padding");
    assert!(labels(&h).iter().all(|l| !l.contains("cannot be read") && !l.contains("nothing there")), "{:?}", labels(&h));
    rest(&mut h);
    shot(&mut h, "classes-pane-not-kept");
    // Where it is is known here, and what its pointers led to is not.
    act(&mut h, Act::Open { at: format!("{:X}", HEAP + 0x100), ty: "Player".into() });
    settle(&mut h, 10);
    flip(&mut h, "20>");
    settle(&mut h, 5);
    assert!(keys(&h).iter().any(|k| k == "20>/18"));
    assert!(labels(&h).iter().filter(|l| *l == "health not known for this moment").count() == 2, "{:?}", labels(&h));
    assert!(labels(&h).iter().all(|l| !l.contains("nothing there")), "{:?}", labels(&h));
    // What is wrong with an address is wrong at any time.
    act(&mut h, Act::Open { at: "[no_such.exe]".into(), ty: "Player".into() });
    settle(&mut h, 5);
    assert!(labels(&h).iter().all(|l| l != "Where it was is not known for this moment"), "{:?}", labels(&h));
}

/// The size of the block behind a pointer is asked for aside. Who folds the row before that is there, or whose
/// pointer leads nowhere by then, waits for nothing any more.
#[test]
fn an_answer_nobody_waits_for_costs_no_frames() {
    let (first, second) = (HEAP + 0x100, HEAP + 0x140);
    for what in ["folded", "null", "ended"] {
        let (mut h, memory) = pane(PLAYER, &[("rcx", "Player")]);
        memory.put(first + 0x988, &second.to_le_bytes());
        change(&mut h, |v| v.stop += 1);
        fill(&mut h);
        rest(&mut h);
        // Whoever asks from elsewhere waits a while for each answer.
        memory.1.store(true, std::sync::atomic::Ordering::Relaxed);
        let caret = at(&h, "988>", "caret").center();
        h.hover_at(caret);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: caret, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        (0..2).for_each(|_| h.step());
        assert!(keys(&h).iter().any(|k| k == "988>/0") && h.state().classes.pane.more.is_empty(), "it is open, and asks");
        match what {
            "folded" => h.state_mut().classes.pane.open.clear(),
            "null" => {
                memory.put(first + 0x988, &[0; 8]);
                change(&mut h, |v| v.stop += 1);
            }
            _ => change(&mut h, |v| v.status = Status::Exited(0)),
        }
        // Far longer than any answer takes.
        (0..60).for_each(|_| {
            std::thread::sleep(Duration::from_millis(10));
            h.step();
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(400) {
            std::thread::sleep(Duration::from_millis(20));
            h.step();
            assert!(!ours(&h), "{what}: {:?}", h.ctx.repaint_causes());
        }
    }
}

/// The text is read once for each change of it, and not again when names and types have followed. A long one is
/// read aside, while the rows are still those of before.
#[test]
fn a_long_text_is_read_aside() {
    let filler: String = (0..commit::INLINE / 90).map(|i| format!("struct Filler_{i} {{\n    int first;\n    float second;\n    BYTE unknown_8[24];\n    int64_t last;\n}};\n")).collect();
    let text = |name: &str| format!("struct Player {{\n    int {name};\n}};\n{filler}");
    let (mut h, _) = pane(&text("health"), &[("rcx", "Player")]);
    settle(&mut h, 30);
    let ctx = h.ctx.clone();
    let yours = |h: &H| h.state().classes.pane.yours.as_ref().unwrap().1.clone();
    let revision = |h: &H| h.state().docs[h.state().active].revision;
    for (was, name) in [("health", "life"), ("life", "blood")] {
        let (before, old) = (revision(&h), yours(&h));
        let shown = |h: &H, name: &str| labels(h).iter().any(|l| l.starts_with(name));
        assert!(shown(&h, was) && **old.source() == *text(was));
        h.state_mut().act(&ctx, Action::SetSource(text(name)));
        h.step();
        assert!(Arc::ptr_eq(&old, &yours(&h)) && shown(&h, was), "nobody waited for it");
        assert!(waited(&mut h, &|h| **yours(h).source() == *text(name)));
        let new = yours(&h);
        assert!(waited(&mut h, &|h| revision(h) != before), "names and types follow");
        settle(&mut h, 30);
        assert!(Arc::ptr_eq(&new, &yours(&h)) && shown(&h, name), "it is the same text, {:?}", labels(&h));
    }
    rest(&mut h);
}

/// What is asked for waits while a long text is worked out, and the pane is empty until then. The field for an
/// address goes away with the first object, and the keyboard goes on to its rows.
#[test]
fn an_object_that_comes_late_gets_the_keyboard() {
    let filler: String = (0..commit::INLINE / 60).map(|i| format!("struct Filler_{i} {{\n    int first;\n    float second;\n    BYTE unknown_8[24];\n    int64_t last;\n}};\n")).collect();
    let (mut h, _) = program();
    act(&mut h, Act::Append { doc: None, text: format!("struct Player {{\n    int health;\n    int armour;\n}};\n{filler}") });
    act(&mut h, Act::Open { at: "rcx".into(), ty: "Player".into() });
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    let focused = |h: &H| h.ctx.memory(|m| m.focused());
    for _ in 0..5 {
        h.step();
    }
    assert_eq!((kept(&h).objects.len(), focused(&h)), (0, Some(Id::unique("classes-address"))), "too late to see it wait");
    assert!(waited(&mut h, &|h| !kept(h).objects.is_empty()));
    settle(&mut h, 10);
    assert_eq!(focused(&h), Some(draw::row_id(&Row("0".into()))));
    h.event(Event::Text("g".into()));
    settle(&mut h, 5);
    assert!(h.state().classes.pane.editing.is_some(), "{:?}", h.state().messages());
}

/// All rows of a large class are changed by one key. Nothing of that holds up the window, neither the change itself
/// nor finding all of them again, and it can be stopped for as long as it is worked out.
#[test]
fn thousands_of_rows_are_changed_at_once() {
    const N: usize = 8000;
    let (mut h, _) = pane(&format!("struct Large {{\n    BYTE unknown_0[{}];\n}};", N * 8), &[(&format!("{HEAP:X}"), "Large")]);
    fill(&mut h);
    pick(&mut h, "0");
    let ctx = h.ctx.clone();
    let key = |h: &mut H, what: keys::Do| {
        let rows = h.state().classes.pane.rows.plan.clone();
        keys::perform(h.state_mut(), &ctx, &*rows, what);
    };
    let settled = |h: &mut H| {
        let (start, mut slowest) = (Instant::now(), Duration::ZERO);
        let mut quiet = 0;
        while quiet < 5 {
            assert!(start.elapsed().as_secs() < 60, "it never came to an end");
            let frame = Instant::now();
            h.step();
            slowest = slowest.max(frame.elapsed());
            quiet = if h.state().classes.history.busy() { 0 } else { quiet + 1 };
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("{:?}, and {slowest:?} for one frame", start.elapsed());
        slowest
    };
    key(&mut h, keys::Do::SelectAll);
    settled(&mut h);
    assert_eq!(h.state().classes.pane.selected.len(), N);
    // Nobody waits for one that is taken back, and nothing is left of it.
    let before = kept(&h).source;
    key(&mut h, keys::Do::Int);
    assert!(h.state().classes.history.busy());
    h.step();
    says(&h, "Changing Large");
    shot(&mut h, "classes-pane-changing");
    if h.state().classes.history.busy() {
        key(&mut h, keys::Do::Undo);
        assert!(!h.state().classes.history.busy());
        settled(&mut h);
        assert_eq!(kept(&h).source, before);
    }
    for (what, ty, rows) in [(keys::Do::Int, "int field", 2 * N), (keys::Do::Float, "float field", 2 * N), (keys::Do::Hex, "field", N)] {
        key(&mut h, what);
        let slowest = settled(&mut h);
        assert!(slowest < Duration::from_millis(300), "{slowest:?}");
        assert_eq!((keys(&h).len(), h.state().classes.pane.selected.len()), (rows, N), "{what:?}");
        assert_eq!(kept(&h).source.matches(ty).count(), if what == keys::Do::Hex { 0 } else { N });
    }
    (0..3).for_each(|_| {
        act(&mut h, Act::Undo);
        settled(&mut h);
    });
    assert_eq!(kept(&h).source, before);
}

/// Memory ends in the middle of a field. As much of a text as there is is shown, and of the rest why it is not.
#[test]
fn a_field_across_the_end_of_memory_says_so() {
    let end = HEAP + 0x4000;
    let (mut h, memory) = pane("struct Pair {\n    char16_t wide[40];\n};\nstruct Edge {\n    int first;\n    char text[64];\n    int many[40];\n    Pair pair;\n};\nstruct Late {\n    char most[128];\n    char none[8];\n};", &[(&format!("{:X}", end - 16), "Edge")]);
    memory.put(end - 16, &7u32.to_le_bytes());
    memory.put(end - 12, b"Hello world!");
    change(&mut h, |v| v.stop += 1);
    fill(&mut h);
    says(&h, "first 7");
    says(&h, "text \"Hello world!…\"");
    says(&h, "many cannot be read");
    says(&h, "pair cannot be read");
    shot(&mut h, "classes-pane-edge");
    // One that ends before that is whole.
    memory.put(end - 12, b"Hello\0");
    change(&mut h, |v| v.stop += 1);
    settle(&mut h, 10);
    says(&h, "text \"Hello\"");
    // The first 64 bytes of it are there.
    memory.put(end - 100, &[b'a'; 100]);
    change(&mut h, |v| v.stop += 1);
    act(&mut h, Act::Open { at: format!("{:X}", end - 100), ty: "Late".into() });
    settle(&mut h, 10);
    says(&h, &format!("most \"{}…\"", "a".repeat(100)));
    act(&mut h, Act::Open { at: format!("{:X}", end - 80), ty: "Pair[2]".into() });
    settle(&mut h, 10);
    assert!(labels(&h).iter().all(|l| l != "[1] "), "{:?}", labels(&h));
    rest(&mut h);
}

/// What is opened from elsewhere is what is to be seen, whatever the pane has asked for until then.
#[test]
fn an_object_from_elsewhere_comes_up() {
    let (mut h, _) = pane(PLAYER, &[]);
    assert_eq!(keys(&h).len(), 0);
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::ClassHere);
    settle(&mut h, 10);
    assert_eq!((kept(&h).objects.len(), keys(&h).len()), (1, 16));
    says(&h, "No class yet. Name or type a field and one is made");
    shot(&mut h, "classes-pane-here");
    // Also while the address of another one is typed.
    click(&mut h, "Another object");
    typed(&mut h, "rd");
    act(&mut h, Act::Open { at: "rcx".into(), ty: "Player".into() });
    settle(&mut h, 10);
    says(&h, "health 100");
    // One that is open already is no news to the pane, so it has to be told.
    click(&mut h, "Another object");
    says(&h, "Address of the object");
    act(&mut h, Act::Open { at: "rcx".into(), ty: "Player".into() });
    h.state_mut().classes.pane.rows.wants = Some(Wants::Object);
    settle(&mut h, 10);
    says(&h, "health 100");
}

/// Below a pointer is what it is one to by now, whatever was there when it was unfolded.
#[test]
fn a_pointer_to_something_else_has_other_rows() {
    let source = |ty: &str| format!("struct Item {{\n    int id;\n    float weight;\n}};\nstruct Holder {{\n    {ty} *it;\n}};");
    let (mut h, _) = pane(&source("void"), &[("rcx", "Holder")]);
    flip(&mut h, "0>");
    assert_eq!(keys(&h).len(), 17);
    for (ty, n) in [("Item", 3), ("void", 17), ("int", 2), ("Item", 3)] {
        write(&mut h, &source(ty));
        assert_eq!(keys(&h).len(), n, "{ty}: {:?}", keys(&h));
    }
    says(&h, "weight 0");
}

/// While the program runs, what a pointer leads to is as new as the pointer.
#[test]
fn what_a_pointer_leads_to_is_as_it_is_now() {
    let (mut h, memory) = pane("struct Sign {\n    const char *title;\n    int id;\n};", &[("[game.exe+3010]", "Sign")]);
    fill(&mut h);
    change(&mut h, run);
    settle(&mut h, 30);
    says(&h, "title \"\"");
    // Its page was read long ago.
    memory.put(HEAP + 0xC00, b"Boss\0");
    std::thread::sleep(Duration::from_millis(250));
    settle(&mut h, 30);
    memory.put(HEAP + 0x100, &(HEAP + 0xC00).to_le_bytes());
    let title = |text: &'static str| move |h: &H| labels(h).iter().any(|l| *l == format!("title \"{text}\""));
    assert!(waited(&mut h, &title("Boss")), "{:?}", labels(&h));
    // Another text at the same place.
    (0..120).for_each(|_| h.step());
    let reads = memory.reads();
    memory.put(HEAP + 0xC00, b"Bess\0");
    assert!(waited(&mut h, &title("Bess")), "{:?}", labels(&h));
    (0..120).for_each(|_| h.step());
    assert!(!ours(&h) && memory.reads() == reads, "{:?}, {} reads", h.ctx.repaint_causes(), memory.reads() - reads);
}

/// Rows below a pointer move with it, also while that is not on screen itself.
#[test]
fn a_pointer_off_screen_is_looked_after() {
    let source = format!("{PLAYER}\nstruct Holder {{\n    Player *it;\n}};");
    let (mut h, memory) = pane(&source, &[("game.exe+3010", "Holder")]);
    for key in ["0>", "0>/28"] {
        flip(&mut h, key);
    }
    h.state_mut().classes.pane.focus = Some(Row("0>/28/[90]".into()));
    settle(&mut h, 10);
    assert!(h.ctx.read_response(draw::row_id(&Row("0>".into()))).is_none(), "it is off screen");
    change(&mut h, run);
    settle(&mut h, 30);
    let place = |h: &H| {
        let p = &h.state().classes.pane.rows.plan;
        p.row(p.find(&Row("0>/28/[90]".into())).unwrap()).va
    };
    assert_eq!(place(&h), Some(HEAP + 0x128 + 90 * 8));
    memory.put(DATA + 0x10, &(HEAP + 0x200).to_le_bytes());
    assert!(waited(&mut h, &|h| place(h) == Some(HEAP + 0x228 + 90 * 8)));
}

/// What has changed is found wherever it is in the object, and only what has since it was asked for.
#[test]
fn what_changed_is_found_off_screen() {
    let (mut h, memory) = pane("struct Long {\n    int a;\n    uint8_t unknown_4[0x17fc];\n    int tail;\n    int end;\n};", &[("[game.exe+3010]", "Long")]);
    fill(&mut h);
    let (tail, end) = (HEAP + 0x100 + 0x1800, HEAP + 0x100 + 0x1804);
    // It has been on screen, and has changed since.
    h.state_mut().classes.pane.focus = Some(Row("1804".into()));
    settle(&mut h, 10);
    h.state_mut().classes.pane.focus = Some(Row("0".into()));
    settle(&mut h, 10);
    memory.put(end, &5u32.to_le_bytes());
    stop(&mut h);
    click(&mut h, "Only what changed");
    assert_eq!(keys(&h), [""; 0], "that was before");
    memory.put(tail, &7u32.to_le_bytes());
    stop(&mut h);
    assert_eq!(keys(&h), ["1800"]);
    says(&h, "tail 7");
    // The same while it runs, without anything being read here.
    change(&mut h, run);
    settle(&mut h, 30);
    let reads = memory.reads();
    memory.put(end, &6u32.to_le_bytes());
    assert!(waited(&mut h, &|h| keys(h) == ["1800", "1804"]), "{:?}", keys(&h));
    says(&h, "end 6");
    shot(&mut h, "classes-pane-changed");
    assert!(memory.reads() <= reads + 1, "only the row that came to be there");
    (0..120).for_each(|_| h.step());
    let (reads, start) = (memory.reads(), Instant::now());
    while start.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
        assert!(!ours(&h), "{:?}", h.ctx.repaint_causes());
    }
    assert_eq!(memory.reads(), reads);
    // Turned on while it runs it begins anew, with what is there then.
    click(&mut h, "Only what changed");
    memory.put(tail, &8u32.to_le_bytes());
    std::thread::sleep(Duration::from_millis(250));
    click(&mut h, "Only what changed");
    assert!(!waited(&mut h, &|h| !keys(h).is_empty()), "{:?}", keys(&h));
    memory.put(tail, &9u32.to_le_bytes());
    assert!(waited(&mut h, &|h| keys(h) == ["1800"]), "{:?}", keys(&h));
}

/// There is an end to what is looked at, and it says so.
#[test]
fn more_than_can_be_looked_at_for_changes() {
    let (mut h, _) = pane("struct Vast {\n    int first;\n    uint8_t much[0x300000];\n};", &[("rcx", "Vast")]);
    let text = "Only the first 2 MB are looked at for changes";
    assert!(!labels(&h).iter().any(|l| l == text));
    click(&mut h, "Only what changed");
    says(&h, text);
    rest(&mut h);
    shot(&mut h, "classes-pane-vast");
}

/// A table of functions is as long as it is, wherever a page ends.
#[test]
fn a_table_across_two_pages() {
    let (mut h, memory) = pane("struct Thing {\n    void **__vfptr;\n};", &[("rcx", "Thing")]);
    (0..6).for_each(|i| memory.put(HEAP + 0x2FF0 + i * 8, &(CODE + i * 0x10).to_le_bytes()));
    memory.put(HEAP + 0x100, &(HEAP + 0x2FF0).to_le_bytes());
    stop(&mut h);
    flip(&mut h, "0>");
    settle(&mut h, 10);
    assert_eq!(keys(&h).len(), 7, "{:?}", keys(&h));
}

/// The focus goes along with its field, also where a filter leaves only some.
#[test]
fn a_filter_keeps_up_with_the_text() {
    let source = "struct Player {\n    int64_t first;\n    int64_t aim;\n    int health;\n    int mana;\n};";
    let (mut h, _) = pane(source, &[("rcx", "Player")]);
    filter(&mut h, "aim");
    pick(&mut h, "8");
    write(&mut h, &source.replace("int64_t aim", "void *aim"));
    let on = |h: &H| (h.state().classes.pane.focus.clone().unwrap().0.to_string(), h.ctx.memory(|m| m.focused()) == h.state().classes.pane.focus.as_ref().map(draw::row_id));
    assert_eq!((keys(&h), on(&h)), (vec!["8>".into()], ("8>".into(), true)));
    // What is only hidden keeps the focus, whatever it is by now.
    write(&mut h, &source.replace("int64_t aim", "void *other"));
    assert_eq!((keys(&h).len(), on(&h)), (0, ("8>".into(), true)));
    write(&mut h, &source.replace("int64_t aim", "int64_t other"));
    assert_eq!((keys(&h).len(), on(&h)), (0, ("8".into(), true)));
    // Names that change places.
    h.ctx.memory_mut(|m| m.request_focus(Id::unique("classes-filter")));
    press(&mut h, Key::Escape);
    filter(&mut h, "health");
    assert_eq!(keys(&h), ["10"]);
    write(&mut h, &source.replace("health", "hp").replace("mana", "health"));
    assert_eq!(keys(&h), ["14"]);
    // The selection goes along as well.
    h.ctx.memory_mut(|m| m.request_focus(Id::unique("classes-filter")));
    press(&mut h, Key::Escape);
    h.state_mut().classes.pane.selected = ["0", "8", "10/4", "14"].map(|k| Row(k.into())).into();
    settle(&mut h, 3);
    write(&mut h, "struct Player {\n    void *first;\n    void *aim;\n    int health;\n};");
    assert_eq!(h.state().classes.pane.selected.iter().map(|k| &*k.0).collect::<Vec<_>>(), ["0>", "14", "8>"], "by now one is padding, and one is gone");
}

/// All rows of a huge class can be selected, and a frame still costs what is on screen.
#[test]
fn a_huge_selection_costs_nothing() {
    let (mut h, _) = pane("struct Huge {\n    int first;\n    uint8_t unknown_4[0x180000];\n    int last;\n};", &[("rcx", "Huge")]);
    let each = |h: &mut H| {
        let start = Instant::now();
        (0..60).for_each(|_| h.step());
        start.elapsed() / 60
    };
    let without = each(&mut h);
    let p = h.state().classes.pane.rows.plan.clone();
    h.state_mut().classes.pane.selected = (0..p.len()).map(|i| p.row(i).key).collect();
    settle(&mut h, 3);
    let with = each(&mut h);
    println!("a frame takes {without:?}, and {with:?} with all of it selected");
    assert_eq!(h.state().classes.pane.selected.len(), p.len());
    assert!(with < without * 3 + Duration::from_millis(10), "{with:?} instead of {without:?}");
}

/// A file has nothing to do with a program that is over, unless its object was in that one.
#[test]
fn a_file_beside_another_program() {
    let mut h = blank([1100.0, 860.0]);
    h.state_mut().add(Buffer::from_vec((0..=255).collect()));
    settle(&mut h, 10);
    act(&mut h, Act::Open { at: "10".into(), ty: String::new() });
    let (g, _) = program();
    let view = (*g.state().debug.view().unwrap()).clone();
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Classes);
    for (pid, status, text) in [(77, view.status.clone(), "This address was of an earlier run"), (77, Status::Exited(0), "This address was of an earlier run"), (4242, Status::Exited(0), "The program has ended")] {
        h.state_mut().docs[0].project.objects[0].pid = Some(pid);
        h.state_mut().debug.state.stand_in = Some(StandIn::new(State { status, ..view.clone() }, None));
        h.state_mut().active = 0;
        settle(&mut h, 10);
        assert!(h.state().doc().is_some_and(|d| d.live.is_none()));
        says(&h, text);
    }
}

/// The keyboard is in the field for the address again once the class is chosen.
#[test]
fn a_class_is_chosen_for_a_new_object() {
    let (mut h, _) = pane(PLAYER, &[("rcx", "")]);
    for wide in [false, true] {
        if wide {
            fill(&mut h);
        }
        click(&mut h, "Another object");
        typed(&mut h, if wide { "[game.exe+3010]" } else { "game.exe+3010" });
        if !wide {
            click(&mut h, "Class: No class");
            settle(&mut h, 10);
        }
        click(&mut h, "Class Player");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(Id::unique("classes-address")));
        press(&mut h, Key::Enter);
        settle(&mut h, 10);
        let last = kept(&h).objects.last().cloned().unwrap();
        assert_eq!((kept(&h).objects.len(), &*last.ty), (2 + wide as usize, "Player"), "{last:?}");
    }
    says(&h, "health 100");
}

fn shown(h: &H) -> (usize, usize) {
    let p = &h.state().classes.pane;
    (p.tab.values().copied().next().unwrap_or(0), kept(h).objects.len())
}

/// A class of the list leads to its object if one is open, to the next one with every click, and else to the field
/// for where one is. Only its menu and the class in the head change what is shown.
#[test]
fn the_list_leads_to_an_object_that_is_open() {
    let source = format!("{PLAYER}\nstruct Other {{\n    int a;\n}};");
    let (mut h, _) = pane(&source, &[("rcx", "Item"), ("[game.exe+3010]", "Player"), ("rcx+100", "Player")]);
    fill(&mut h);
    click(&mut h, "Object Item");
    settle(&mut h, 10);
    let before = kept(&h);
    assert_eq!(shown(&h), (0, 3));
    for wanted in [1, 2, 1] {
        click(&mut h, "Class Player");
        settle(&mut h, 10);
        assert_eq!((shown(&h), kept(&h)), ((wanted, 3), before.clone()), "nothing is changed");
        // The keyboard goes along.
        assert!(h.ctx.memory(|m| m.focused()).is_some_and(|f| h.state().classes.pane.focus.as_ref().is_some_and(|k| f == draw::row_id(k))));
    }
    shot(&mut h, "classes-pane-list");
    click(&mut h, "Class Other");
    settle(&mut h, 10);
    assert_eq!(kept(&h), before, "nothing is changed");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(Id::unique("classes-address")));
    says(&h, "Class: Other");
    shot(&mut h, "classes-pane-list-place");
    typed(&mut h, "rcx+200");
    press(&mut h, Key::Enter);
    settle(&mut h, 10);
    assert_eq!((shown(&h), &*kept(&h).objects[3].ty), ((3, 4), "Other"));
    click(&mut h, "Close Other");
    settle(&mut h, 10);
    click(&mut h, "Class Player");
    settle(&mut h, 10);
    let at = shown(&h).0;
    let r = h.get_by_label("Class Other").rect();
    click_at(&mut h, r.center(), PointerButton::Secondary);
    settle(&mut h, 10);
    shot(&mut h, "classes-pane-list-menu");
    click(&mut h, "Show this object as one");
    settle(&mut h, 10);
    assert_eq!((shown(&h), &*kept(&h).objects[at].ty), ((at, 3), "Other"));
    // In the head it is what this object is.
    click(&mut h, "Class: Other");
    settle(&mut h, 10);
    let r = h.query_all_by(|n| n.label().is_some_and(|l| l == "Class Item")).map(|n| n.rect()).max_by(|a, b| a.left().total_cmp(&b.left())).unwrap();
    click_at(&mut h, r.center(), PointerButton::Primary);
    settle(&mut h, 10);
    assert_eq!((shown(&h), &*kept(&h).objects[at].ty), ((at, 3), "Item"));
}

/// Types and Classes are about the same declarations, and what is seen elsewhere can be opened here.
#[test]
fn other_views_lead_here() {
    let (mut h, _) = pane(PLAYER, &[]);
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Reveal(View::Types));
    settle(&mut h, 20);
    click(&mut h, "Your types");
    settle(&mut h, 20);
    h.get_by_label("The same types are in Classes, where they can be drawn over memory");
    shot(&mut h, "classes-pane-from-types");
    // Nobody has said where one is, so that comes next.
    click(&mut h, "Open Player in Classes");
    settle(&mut h, 10);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(Id::unique("classes-address")));
    typed(&mut h, "rcx");
    press(&mut h, Key::Enter);
    settle(&mut h, 10);
    let one = kept(&h);
    assert_eq!((one.objects.len(), &*one.objects[0].ty), (1, "Player"));
    // By now there is one to show.
    click(&mut h, "Open Item in Classes");
    settle(&mut h, 10);
    click(&mut h, "Open Player in Classes");
    settle(&mut h, 10);
    assert_eq!(kept(&h), one);
    says(&h, "health 100");
    // The card of what is at the cursor.
    let at = doc(&h).live.as_ref().unwrap().layout.offset(HEAP + 0x2000).unwrap();
    h.state_mut().act(&ctx, Action::SetType(at, "Player".into(), String::new()));
    h.state_mut().act(&ctx, Action::Goto(at + 4));
    click(&mut h, "At cursor");
    settle(&mut h, 30);
    shot(&mut h, "classes-pane-from-cursor");
    click(&mut h, "Open in Classes");
    settle(&mut h, 10);
    let two = kept(&h);
    assert_eq!((two.objects.len(), &*two.objects[1].at, &*two.objects[1].ty), (2, &*format!("0x{:X}", HEAP + 0x2000), "Player"));
}

/// A value that is found through the program's own memory opens by the way to it, which holds in the next run.
#[test]
fn a_watched_value_opens_by_its_way() {
    let (mut h, _) = pane(PLAYER, &[]);
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Keep("[game.exe+3010]".into()));
    for (view, row, wanted) in [(View::Variables, "[game.exe+3010]", "[game.exe+3010]".to_string()), (View::Registers, "rcx 21B60A40100", format!("0x{:X}", HEAP + 0x100))] {
        h.state_mut().act(&ctx, Action::Reveal(view));
        settle(&mut h, 30);
        let all: Vec<_> = h.query_all_by(|n| n.label().is_some_and(|l| l.starts_with(row))).map(|n| n.rect()).collect();
        assert!(!all.is_empty(), "{row}");
        click_at(&mut h, all[0].center(), PointerButton::Secondary);
        settle(&mut h, 10);
        shot(&mut h, "classes-pane-from-value");
        click(&mut h, "Open what it points to as a class");
        settle(&mut h, 10);
        assert_eq!(kept(&h).objects.last().unwrap().at, wanted);
    }
}

/// Several objects of one class are told apart by where they are, or by a name of their own.
#[test]
fn tabs_of_one_class_are_told_apart() {
    let (mut h, _) = pane(PLAYER, &[("[game.exe+3010]", "Player"), ("[game.exe+3018]", "Player"), ("rcx", "Item")]);
    for t in ["Object Player [+3010]", "Object Player [+3018]", "Object Item"] {
        says(&h, t);
    }
    shot(&mut h, "classes-pane-tabs");
    let r = h.get_by_label("Object Player [+3018]").rect();
    click_at(&mut h, r.left_center() + vec2(12.0, 0.0), PointerButton::Secondary);
    settle(&mut h, 10);
    shot(&mut h, "classes-pane-tab-menu");
    click(&mut h, "Rename");
    settle(&mut h, 5);
    typed(&mut h, "Second");
    shot(&mut h, "classes-pane-tab-name");
    press(&mut h, Key::Enter);
    settle(&mut h, 10);
    assert_eq!(kept(&h).objects.iter().map(|o| &*o.name).collect::<Vec<_>>(), ["", "Second", ""]);
    // The first one is the only one left without a name, and needs no address any more.
    for t in ["Object Player", "Object Second", "Object Item"] {
        says(&h, t);
    }
    shot(&mut h, "classes-pane-tabs-named");
    // Escape leaves it as it was, and undoing takes the name back.
    let r = h.get_by_label("Object Second").rect();
    click_at(&mut h, r.left_center() + vec2(12.0, 0.0), PointerButton::Secondary);
    settle(&mut h, 10);
    click(&mut h, "Rename");
    settle(&mut h, 5);
    typed(&mut h, "Third");
    press(&mut h, Key::Escape);
    settle(&mut h, 10);
    assert_eq!(kept(&h).objects[1].name, "Second");
    act(&mut h, Act::Undo);
    settle(&mut h, 10);
    says(&h, "Object Player [+3018]");
    // The menu closes it as well.
    let r = h.get_by_label("Object Player [+3018]").rect();
    click_at(&mut h, r.left_center() + vec2(12.0, 0.0), PointerButton::Secondary);
    settle(&mut h, 10);
    click(&mut h, "Close");
    settle(&mut h, 10);
    assert_eq!(kept(&h).objects.len(), 2);
}
