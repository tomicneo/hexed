//! The pane "Classes" over the memory of a program that is made by hand: its rows, what it says where there
//! are none, and what it costs. PNGs go to `shots/know-classes-pane-*.png`.
mod window;
use hexed::{
    dbg::{Armed, Breakpoint, Place, Status, Then, Trigger, View as State},
    re::know::Project,
    ui::classes::{Act, draw, model::Key as Row},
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
    // The bar goes on counting the seconds, and asks for frames of its own.
    let ours = |h: &H| h.ctx.repaint_causes().iter().any(|c| c.file.contains("classes") || c.file.ends_with("anim.rs") || c.file.contains("moving"));
    let (reads, start) = (memory.reads(), Instant::now());
    while start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
        assert!(!ours(&h), "{:?}", h.ctx.repaint_causes());
    }
    assert_eq!(memory.reads(), reads);
    // The program writes, and the row says so without anything being read here.
    memory.put(HEAP + 0x118, &77u32.to_le_bytes());
    let waited = |h: &mut H, what: &dyn Fn(&H) -> bool| {
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(5));
            h.step();
            if what(h) {
                return true;
            }
        }
        false
    };
    assert!(waited(&mut h, &|h| labels(h).iter().any(|l| l == "health 77")));
    assert_eq!(memory.reads(), reads);
    shot(&mut h, "classes-pane-glow");
    assert!(ours(&h), "it goes out over time");
    (0..120).for_each(|_| h.step());
    assert!(!ours(&h), "{:?}", h.ctx.repaint_causes());
    // The pointer that leads here changes, and the object is somewhere else.
    memory.put(DATA + 0x10, &(HEAP + 0x140).to_le_bytes());
    assert!(waited(&mut h, &|h| labels(h).iter().any(|l| l == "id 1")), "{:?}", labels(&h));
    assert!(h.state().classes.pane.memory.changed(&(DATA + 0x10..DATA + 0x18)).is_some());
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
