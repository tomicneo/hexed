//! The real app with its views in panes. PNGs go to `shots/views-*.png`.
mod desk;
mod window;
use eframe::egui::{Context, MouseWheelUnit, Role, TouchPhase, Ui, ViewportId};
use egui_kittest::kittest::NodeT;
use hexed::{
    dbg::{Frame, Group, Launch, Reason, Register, Status, Thread},
    ui::{
        commands,
        debug::{Origin as Begun, StandIn},
        palette::Mode,
        panes::{Do, Hold, Host, Pane, Preset, Side, Stay},
    },
};
use window::*;

// ---------------------------------------------------------------- Helpers

fn shot(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/views-{name}.png")).unwrap();
}

/// As Windows reports the key.
const CTRL: Modifiers = Modifiers { ctrl: true, ..Modifiers::COMMAND };

fn file(byte: u8) -> Buffer {
    Buffer::from_vec(vec![byte; 4096])
}

/// Two files, 11 and 22, of which the first is the active one.
fn two() -> H {
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(file(0x11));
    h.state_mut().add(file(0x22));
    h.state_mut().active = 0;
    settle(&mut h, 40);
    h
}

fn act(h: &mut H, a: Action) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, a);
    h.run_steps(30);
}
fn does(h: &mut H, what: Do) {
    act(h, Action::Panes(what));
}

fn focused(h: &H) -> Pane {
    h.state().panes.focused().cloned().expect("a pane has the keyboard")
}
/// The room of a pane with its title.
fn rect(h: &H, pane: u64) -> Rect {
    h.state().panes.rect(pane).unwrap_or_else(|| panic!("{pane} is not on screen: {:?}", h.state().panes.layout())).1
}
fn seen(h: &H, v: View) -> bool {
    h.state().panes.rect(v.id()).is_some()
}
/// Where a view is taken to be moved. The file map has no title, only an edge at the top.
fn title(h: &H, v: View) -> Pos2 {
    rect(h, v.id()).min + if v == View::Map { vec2(20.0, 6.5) } else { vec2(40.0, 15.0) }
}

fn button_at(h: &mut H, p: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.step();
}
fn tap(h: &mut H, p: Pos2) {
    h.hover_at(p);
    h.run_steps(2);
    button_at(h, p, true);
    button_at(h, p, false);
    h.run_steps(30);
}
fn carry(h: &mut H, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(2);
    button_at(h, from, true);
    for i in 1..=6 {
        h.hover_at(from + (to - from) * i as f32 / 6.0);
        h.step();
    }
    h.run_steps(20);
}
fn drag(h: &mut H, from: Pos2, to: Pos2) {
    carry(h, from, to);
    button_at(h, to, false);
    h.run_steps(30);
}
fn keys(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(20);
}
fn write(h: &mut H, text: &str) {
    for c in text.chars() {
        h.event(Event::Text(c.to_string()));
        h.run_steps(2);
    }
}

fn patches(app: &App, i: usize) -> usize {
    app.docs[i].buffer.view().patches(99).len()
}
fn byte(app: &App, i: usize, at: u64) -> u8 {
    app.docs[i].buffer.view().byte(at).unwrap()
}

/// The middle of the bytes on a row of a grid.
fn cell(r: Rect) -> Pos2 {
    r.min + vec2(160.0, 80.0)
}

/// The bytes of the first file pinned on the right, and the second file active in the middle.
fn pinned_bytes() -> (H, u64) {
    let mut h = two();
    h.state_mut().panes.reveal(View::Bytes);
    does(&mut h, Do::Pin);
    let id = focused(&h).id;
    assert!(id >= 1000);
    does(&mut h, Do::Move(Side::Bottom));
    act(&mut h, Action::Activate(1));
    assert!(seen(&h, View::Bytes) && h.state().panes.rect(id).is_some());
    (h, id)
}

/// A made-up program that is stopped, or in whatever state is wanted.
fn program(status: Status) -> StandIn {
    let general = |name, value| Register { name, group: Group::General, value, size: 8, changed: false };
    let thread = |id, name: &str| Thread { id, name: name.into(), ip: 0x1_4000_1000, teb: 0, suspended: false, held: false, waits: None };
    let view = hexed::dbg::View {
        revision: 1,
        stop: 1,
        status,
        pid: 4242,
        program: "C:/samples/crackme.exe".into(),
        thread: 1,
        threads: vec![thread(1, "Main thread"), thread(2, "Worker")],
        registers: vec![general("rax", 0x48), general("rbx", 0x21B), general("rsp", 0x7_F000), general("rip", 0x1_4000_1000)].into(),
        frames: vec![Frame { ip: 0x1_4000_1000, sp: 0x7_F000, ..Default::default() }],
        ..Default::default()
    };
    StandIn::new(view, None)
}
fn start(app: &mut App, status: Status) {
    app.debug.state.origin = Some(Begun::Launch(Launch { program: "C:/samples/crackme.exe".into(), ..Default::default() }));
    app.debug.state.stand_in = Some(program(status));
}

/// The app with this program open and something to debug.
fn debugging() -> H {
    let mut h = app(Panel::Structure, own());
    start(h.state_mut(), Status::Stopped(Reason::Step));
    settle(&mut h, 60);
    h
}

fn quiet(h: &mut H, what: &str) {
    settle(h, 60);
    // Messages leave after a few seconds, and the blinking caret asks for a frame of its own.
    for _ in 0..400 {
        h.step();
    }
    for _ in 0..10 {
        h.step();
        let wait = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
        assert!(wait >= Duration::from_millis(200), "{what}: {wait:?} {:?}", h.ctx.repaint_causes());
    }
}

// ---------------------------------------------------------------- Every view

#[test]
fn it_looks_as_before() {
    let mut h = app(Panel::Structure, own());
    shot(&mut h, "default");
    let names = ["Structure", "Inspector", "Disassembly"].map(|n| h.get_by_role_and_label(Role::TitleBar, n).rect());
    assert!(names[0].left() < 300.0 && names[1].left() > 1000.0 && names[2].top() > names[1].top(), "{names:?}");
    start(h.state_mut(), Status::Stopped(Reason::Step));
    settle(&mut h, 60);
    shot(&mut h, "debugging");
    let below = |v: View| rect(&h, v.id()).top() > rect(&h, View::Bytes.id()).bottom() - 1.0;
    assert!(below(View::Registers) && below(View::Stack) && below(View::Calls));
}

/// Every view is moved, zoomed, pinned, made to fill the window, and put into a tab.
#[test]
fn every_view_goes_everywhere() {
    let mut h = debugging();
    for v in View::ALL.into_iter() {
        does(&mut h, Do::Apply(Preset::Debugging));
        h.state_mut().panes.edit(|l| {
            l.show(v);
            true
        });
        act(&mut h, Action::Reveal(v));
        assert_eq!(focused(&h).view, v);

        does(&mut h, Do::ZoomIn);
        assert_eq!(focused(&h).zoom, 1.1, "{v:?}");
        keys(&mut h, CTRL, Key::Num0);
        assert_eq!(focused(&h).zoom, 1.0, "{v:?} by key");

        does(&mut h, Do::Pin);
        let p = focused(&h);
        if v.kind() == hexed::ui::panes::Kind::Debug || matches!(v, View::Assistant | View::Classes) {
            assert!(p.id == v.id() && p.hold == Hold::Follow, "there is one of each");
        } else {
            assert!(p.view == v && p.id >= 1000 && p.hold != Hold::Follow, "{v:?}: {p:?}");
            assert!(h.state().panes.rect(p.id).is_some());
            does(&mut h, Do::Pin);
            assert_eq!(focused(&h).id, v.id());
        }

        for side in Side::ALL {
            does(&mut h, Do::Move(side));
            assert_eq!(focused(&h).view, v);
            assert!(seen(&h, v), "{v:?} moved {side:?}");
        }
        does(&mut h, Do::Fill);
        let r = rect(&h, v.id());
        shot(&mut h, &format!("fills-{}", v.label().to_lowercase().replace(' ', "-")));
        assert!(r.width() > 1200.0 && r.height() > 700.0, "{v:?} fills {r}");
        does(&mut h, Do::Fill);

        if v != View::Bytes {
            // Into the tabs of the bytes, and out again with the way back.
            let to = rect(&h, View::Bytes.id()).center();
            let from = title(&h, v);
            drag(&mut h, from, to);
            let g = h.state().panes.layout().find(v.id()).unwrap().1.clone();
            assert!(g.has_bytes(), "{v:?} is no tab beside the bytes");
            does(&mut h, Do::Undo);
            assert!(!h.state().panes.layout().find(v.id()).unwrap().1.has_bytes());
            does(&mut h, Do::Close);
            assert!(!seen(&h, v), "{v:?} is closed");
        }
    }
}

// ---------------------------------------------------------------- Whose file, whose place

#[test]
fn edits_go_to_the_file_of_the_pane() {
    let (mut h, id) = pinned_bytes();
    let (own, middle) = (rect(&h, id), rect(&h, View::Bytes.id()));
    // Typing in the pinned bytes.
    tap(&mut h, cell(own));
    assert_eq!(focused(&h).id, id);
    let at = h.state().view_of(id).unwrap().cursor;
    assert!(at > 0 && h.state().docs.iter().all(|d| d.view.cursor == 0), "a cursor of its own");
    write(&mut h, "7a");
    assert_eq!((byte(h.state(), 0, at), patches(h.state(), 1), h.state().active), (0x7A, 0, 1));
    shot(&mut h, "pinned-edit");
    // Moving there leaves both files where they are.
    keys(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert!(h.state().view_of(id).unwrap().cursor > at && h.state().docs.iter().all(|d| d.view.cursor == 0));
    // The active file has nothing to take back, the other one has.
    tap(&mut h, cell(middle));
    keys(&mut h, CTRL, Key::Z);
    assert_eq!((byte(h.state(), 0, at), patches(h.state(), 1)), (0x7A, 0));
    write(&mut h, "33");
    assert_eq!((patches(h.state(), 0), patches(h.state(), 1)), (1, 1));
    tap(&mut h, cell(own));
    keys(&mut h, CTRL, Key::Z);
    keys(&mut h, CTRL, Key::Z);
    assert_eq!((patches(h.state(), 0), patches(h.state(), 1)), (0, 1));
    // Copied is what is selected there.
    h.event(Event::Copy);
    h.step();
    let copied = h.output().platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None });
    assert_eq!(copied.as_deref(), Some("11"));
}

#[test]
fn the_palette_and_the_dialogs_work_for_the_pane_they_came_from() {
    let (mut h, id) = pinned_bytes();
    let own = rect(&h, id);
    tap(&mut h, cell(own));
    keys(&mut h, CTRL, Key::G);
    assert!(h.state().palette.open);
    write(&mut h, "0x200");
    assert_eq!((patches(h.state(), 0), patches(h.state(), 1)), (0, 0), "typed into the palette only");
    keys(&mut h, Modifiers::NONE, Key::Enter);
    h.run_steps(20);
    assert_eq!(h.state().view_of(id).unwrap().cursor, 0x200);
    assert!(h.state().active == 1 && h.state().docs.iter().all(|d| d.view.cursor == 0));

    // A note goes to the file and the place it was asked for at, however the dialog was opened.
    let note = commands::all().into_iter().find(|d| d.cmd == Cmd::AddNote).unwrap().name;
    keys(&mut h, CTRL, Key::P);
    write(&mut h, note.trim_end_matches('…'));
    keys(&mut h, Modifiers::NONE, Key::Enter);
    assert!(matches!(h.state().dialog, Some(Dialog::Note { at: 0x200, .. })));
    write(&mut h, "mine");
    keys(&mut h, Modifiers::NONE, Key::Enter);
    keys(&mut h, Modifiers::NONE, Key::Escape);
    let notes = |h: &H, i: usize| h.state().docs[i].project.notes.values().any(|n| n == "mine");
    assert!(notes(&h, 0) && !notes(&h, 1));

    // Bytes are changed where they are selected.
    keys(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    keys(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    let ctx = h.ctx.clone();
    let transform = commands::all().into_iter().find(|d| d.cmd == Cmd::Transform).unwrap().name;
    keys(&mut h, CTRL, Key::P);
    write(&mut h, transform.trim_end_matches('…'));
    keys(&mut h, Modifiers::NONE, Key::Enter);
    assert!(matches!(h.state().dialog, Some(Dialog::Transform { .. })));
    // The file is closed while the question is open: nothing is left to change, least of all in another.
    h.state_mut().act(&ctx, Action::CloseTab(0));
    h.run_steps(20);
    if matches!(h.state().dialog, Some(Dialog::ConfirmClose { .. })) {
        h.state_mut().dialog = None;
        h.state_mut().docs[0].buffer.undo();
        h.run_steps(5);
    } else {
        assert!(h.state().dialog.is_none());
    }
    assert_eq!(patches(h.state(), h.state().docs.len() - 1), 0);
}

#[test]
fn searching_from_a_pinned_pane_searches_its_file() {
    let (mut h, id) = pinned_bytes();
    let own = rect(&h, id);
    tap(&mut h, cell(own));
    keys(&mut h, CTRL, Key::F);
    assert!(seen(&h, View::Search));
    write(&mut h, "11");
    settle(&mut h, 40);
    let s = |i: usize| h.state().docs[i].search.query.clone();
    assert_eq!((s(0), s(1)), ("11".into(), String::new()));
    assert_eq!(h.state().active, 0, "the views that follow show the file that is searched");
    assert_eq!((patches(h.state(), 0), patches(h.state(), 1)), (0, 0));
    shot(&mut h, "pinned-search");

    // A pinned search keeps its own file, and the command for searching is about the active one.
    does(&mut h, Do::Pin);
    let pinned = focused(&h).id;
    act(&mut h, Action::Activate(1));
    keys(&mut h, CTRL, Key::F);
    write(&mut h, "22");
    settle(&mut h, 40);
    let s = |i: usize| h.state().docs[i].search.query.clone();
    assert_eq!((s(0), s(1)), ("11".into(), "22".into()));
    assert!(h.state().panes.layout().pane(pinned).is_some());
}

#[test]
fn what_a_pinned_pane_asks_for_is_done_to_its_own_file() {
    let mut h = two();
    h.state_mut().docs[0].write(0x30, &[0xAA], false, 0.0);
    act(&mut h, Action::Reveal(View::Marks));
    does(&mut h, Do::Pin);
    let id = focused(&h).id;
    act(&mut h, Action::Activate(1));
    h.state_mut().docs[1].write(0x30, &[0xBB], false, 0.0);
    h.run_steps(30);
    assert!(h.state().panes.rect(id).is_some());
    // Its button to take a change back.
    let row = h.get_by_label("Patch at 30").rect().center();
    h.hover_at(row);
    h.run_steps(20);
    click(&mut h, "Revert patch");
    assert_eq!((byte(h.state(), 0, 0x30), byte(h.state(), 1, 0x30)), (0x11, 0xBB));
}

#[test]
fn the_menu_of_the_bytes_and_pasting_are_about_their_pane() {
    let (mut h, id) = pinned_bytes();
    let own = cell(rect(&h, id));
    tap(&mut h, own);
    let at = h.state().view_of(id).unwrap().cursor;
    h.event(Event::Paste("A1 B2".into()));
    h.run_steps(5);
    assert_eq!((byte(h.state(), 0, at), byte(h.state(), 0, at + 1)), (0xA1, 0xB2));
    // The keyboard is with the other bytes when the menu is called here.
    let middle = cell(rect(&h, View::Bytes.id()));
    tap(&mut h, middle);
    let own = own + vec2(0.0, 60.0);
    click_at(&mut h, own, PointerButton::Secondary);
    h.run_steps(20);
    shot(&mut h, "pinned-menu");
    let at = h.state().view_of(id).unwrap().cursor;
    click(&mut h, "Replace with NOPs");
    h.run_steps(20);
    assert_eq!((byte(h.state(), 0, at), patches(h.state(), 1)), (0x90, 0));
}

#[test]
fn typing_goes_to_the_pane_with_the_keyboard() {
    let mut h = two();
    let n = |h: &H| h.state().docs[0].buffer.generation;
    let grid = rect(&h, View::Bytes.id());
    tap(&mut h, cell(grid));
    let before = n(&h);
    let after = |h: &mut H, text: &str| {
        write(h, text);
        n(h)
    };
    keys(&mut h, CTRL, Key::F6);
    assert_eq!(focused(&h).view, View::Map);
    assert_eq!(after(&mut h, "a"), before, "the bytes changed with the keyboard elsewhere");
    act(&mut h, Action::Reveal(View::Structure));
    assert_eq!(after(&mut h, "a"), before);
    keys(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(n(&h), before);
    // Back in the bytes it goes on, without a click.
    keys(&mut h, CTRL, Key::F6);
    assert_eq!(focused(&h).view, View::Bytes);
    assert_ne!(after(&mut h, "a"), before);
    // A command that shows another view takes it from the bytes as well, and closing that gives it back.
    let before = n(&h);
    act(&mut h, Action::Run(Cmd::Show(Panel::Strings)));
    assert_eq!(after(&mut h, "b"), before, "the bytes changed with the keyboard in the view that was called");
    does(&mut h, Do::Close);
    assert_eq!(focused(&h).view, View::Bytes);
    assert_ne!(after(&mut h, "b"), before);
    // Escape goes back to them from any view.
    act(&mut h, Action::Reveal(View::Structure));
    keys(&mut h, Modifiers::NONE, Key::Escape);
    keys(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(focused(&h).view, View::Bytes);
}

/// How many pixels of a part of the window differ.
fn differing(a: &image::RgbaImage, b: &image::RgbaImage, r: Rect) -> usize {
    let (x, y) = ((r.left() * 1.5) as u32..(r.right() * 1.5) as u32, (r.top() * 1.5) as u32..(r.bottom() * 1.5) as u32);
    let far = |x, y| (0..3).any(|c| a.get_pixel(x, y).0[c].abs_diff(b.get_pixel(x, y).0[c]) > 8);
    y.flat_map(|y| x.clone().map(move |x| (x, y))).filter(|&(x, y)| far(x, y)).count()
}

#[test]
fn bytes_light_up_for_views_that_are_drawn_after_them() {
    let (mut h, _) = exe(Panel::Structure);
    for side in [Side::Left, Side::Right] {
        act(&mut h, Action::Reveal(View::Structure));
        does(&mut h, Do::Move(side));
        h.hover_at(pos2(700.0, 885.0));
        h.run_steps(30);
        let b = rect(&h, View::Bytes.id());
        let part = Rect::from_min_size(b.min + vec2(100.0, 40.0), vec2(280.0, b.height() - 80.0));
        let before = h.render().unwrap();
        // The linker decides where the others begin, which may be below what can be seen.
        let row = h.get_all_by_label_contains("DOS stub").next().unwrap().rect().center();
        h.hover_at(row);
        h.run_steps(30);
        shot(&mut h, "lit");
        let n = differing(&before, &h.render().unwrap(), part);
        assert!(n > 2000, "{side:?}: {n} pixels of the bytes changed");
    }
}

#[test]
fn a_pinned_inspector_and_listing_stay_where_they_were() {
    let mut h = app(Panel::Structure, own());
    let entry = entry(&h).1;
    go(&mut h, entry..entry + 1);
    act(&mut h, Action::Reveal(View::Disassembly));
    does(&mut h, Do::Pin);
    let listing = focused(&h).id;
    assert!(matches!(focused(&h).hold, Hold::Place(_, at) if at == entry));
    act(&mut h, Action::Reveal(View::Inspector));
    does(&mut h, Do::Pin);
    let inspector = focused(&h).id;
    does(&mut h, Do::Move(Side::Bottom));
    act(&mut h, Action::Reveal(View::Disassembly));
    go(&mut h, 0..1);
    settle(&mut h, 60);
    shot(&mut h, "pinned-place");
    for id in [listing, inspector] {
        assert_eq!(h.state().view_of(id).unwrap().cursor, entry);
    }
    assert_eq!(doc(&h).view.cursor, 0);
}

#[test]
fn the_banner_of_a_changed_file_is_answered_where_it_is() {
    let (mut h, id) = pinned_bytes();
    h.state_mut().docs[0].disk_warning = true;
    h.run_steps(20);
    shot(&mut h, "banner");
    let r = h.get_by_label("Ignore").rect();
    assert!(rect(&h, id).contains_rect(r), "only the pinned pane shows that file");
    click(&mut h, "Ignore");
    assert!(!h.state().docs[0].disk_warning && h.state().active == 1);
}

#[test]
fn closing_a_file_takes_its_pins_along() {
    let (mut h, id) = pinned_bytes();
    act(&mut h, Action::CloseTab(0));
    assert!(h.state().docs.len() == 1 && h.state().panes.layout().pane(id).is_none());
    assert_eq!(focused(&h).view, View::Bytes);
    write(&mut h, "77");
    assert_eq!(patches(h.state(), 0), 1);
    act(&mut h, Action::Reveal(View::Inspector));
    does(&mut h, Do::Pin);
    h.state_mut().docs[0].buffer.undo();
    act(&mut h, Action::CloseTab(0));
    assert!(h.state().docs.is_empty());
    shot(&mut h, "nothing-open");
    h.state_mut().add(file(0x33));
    settle(&mut h, 40);
    write(&mut h, "44");
    assert_eq!(patches(h.state(), 0), 1, "the keyboard is in the bytes of the new file");
}

#[test]
fn comparing_beside_a_pinned_pane() {
    let mut h = two();
    act(&mut h, Action::Reveal(View::Inspector));
    does(&mut h, Do::Pin);
    act(&mut h, Action::Reveal(View::Bytes));
    act(&mut h, Action::Run(Cmd::Compare));
    settle(&mut h, 60);
    shot(&mut h, "compare");
    // The keyboard goes with the click, and what is typed stays on that side.
    let r = rect(&h, View::Bytes.id());
    tap(&mut h, pos2(r.center().x + 160.0, r.top() + 100.0));
    write(&mut h, "55");
    let counts = (patches(h.state(), 0), patches(h.state(), 1));
    tap(&mut h, pos2(r.left() + 160.0, r.top() + 100.0));
    write(&mut h, "55");
    assert!(counts.0 + counts.1 == 1 && (patches(h.state(), 0), patches(h.state(), 1)) == (1, 1), "{counts:?}");
    // The button that began it is lit, and ends it.
    assert!(h.query_by_label("Compare with another file").is_none());
    click(&mut h, "Stop comparing");
    settle(&mut h, 20);
    assert!(seen(&h, View::Bytes) && h.query_by_label("Stop comparing").is_none() && h.query_by_label("Compare with another file").is_some());
}

// ---------------------------------------------------------------- Showing and putting away

#[test]
fn the_old_keys_put_views_away_and_bring_them_back() {
    let mut h = debugging();
    let before = h.state().panes.layout().clone();
    for (key, views) in [(Key::B, &[View::Structure][..]), (Key::I, &[View::Inspector, View::Disassembly]), (Key::J, &[View::Registers, View::Stack, View::Calls])] {
        keys(&mut h, CTRL, key);
        assert!(views.iter().all(|v| !seen(&h, *v)), "{key:?}");
        assert_eq!(focused(&h).view, View::Bytes);
        keys(&mut h, CTRL, key);
        assert!(views.iter().all(|v| seen(&h, *v)), "{key:?}");
        assert_eq!(focused(&h).view, View::Bytes, "the keyboard stays in the bytes");
        assert_eq!(h.state().panes.layout().main, before.main);
    }
}

/// The right end of the toolbar is the same with a program and without one, as far as there is room beside what
/// the debugger has to say.
#[test]
fn the_end_of_the_toolbar_stays_where_it_is() {
    let mut h = app(Panel::Structure, own());
    let names = ["Back", "Forward", "Go to address", "Find", "Pseudocode", "Side panel", "Debugger panel", "Inspector and code", "Layout"];
    // The rail and the panes have buttons of these names too.
    let at = |h: &H, name: &str| h.query_all_by_label(name).map(|n| n.rect()).find(|r| (42.0..80.0).contains(&r.center().y) && r.left() > 60.0);
    let status = |h: &H| h.get_all_by_role(Role::Status).map(|n| n.rect()).find(|r| (42.0..80.0).contains(&r.center().y)).expect("what the program does");
    let crash = || Status::Stopped(Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: "Reading 0 at 140001000, where there is nothing".into(), first_chance: true });
    for width in [1500.0, 1210.0, 1170.0, 760.0] {
        h.state_mut().debug.state.stand_in = None;
        h.set_size(vec2(width, 560.0));
        settle(&mut h, 40);
        shot(&mut h, &format!("tools-{width}"));
        let alone = names.map(|n| at(&h, n));
        assert!(alone[6].is_none() && alone[8].is_some() && alone[4].is_some(), "{width}: {alone:?}");
        for (what, s) in [("running", Status::Running), ("stopped", Status::Stopped(Reason::Step)), ("crash", crash())] {
            start(h.state_mut(), s);
            settle(&mut h, 60);
            shot(&mut h, &format!("tools-{width}-{what}"));
            let now = names.map(|n| at(&h, n));
            assert_eq!(now[8], alone[8], "{width}, {what}: Layout");
            // The one more button moves those before it, which is all that changes.
            for i in [0, 1, 2, 3, 4, 5, 7] {
                let by = if i < 6 { 28.0 } else { 0.0 };
                assert!(width < 1200.0 || now[i].is_none() || now[i].zip(alone[i]).is_some_and(|(a, b)| (b.left() - a.left() - by).abs() < 1.0), "{width}, {what}: {} at {:?}, not {:?}", names[i], now[i], alone[i]);
            }
            assert!(width > 1200.0 || now[..8].iter().all(Option::is_none), "{width}, {what}: {now:?}");
            // What it says ends before the first of them.
            let first = now.iter().flatten().map(|r| r.left()).fold(f32::INFINITY, f32::min);
            assert!(status(&h).right() <= first, "{width}, {what}");
            if width == 1500.0 {
                assert!(now[..8].iter().all(Option::is_some), "{what}: {now:?}");
            }
        }
    }
    // The switches are lit by what is open, and turn that off. Without the toolbar the way to them stays.
    h.set_size(vec2(1500.0, 900.0));
    start(h.state_mut(), Status::Stopped(Reason::Step));
    settle(&mut h, 40);
    for (name, v) in [("Debugger panel", View::Registers), ("Side panel", View::Structure), ("Inspector and code", View::Disassembly)] {
        assert!(seen(&h, v), "{name}");
        let p = at(&h, name).unwrap().center();
        tap(&mut h, p);
        assert!(!seen(&h, v), "{name}");
        tap(&mut h, p);
        assert!(seen(&h, v), "{name}");
    }
    let there = at(&h, "Layout");
    act(&mut h, Action::Run(Cmd::ToggleToolbar));
    settle(&mut h, 40);
    assert!(names[..8].iter().all(|n| at(&h, n).is_none()));
    assert!(there.is_some() && at(&h, "Layout") == there && status(&h).right() <= there.unwrap().left());
    tap(&mut h, there.unwrap().center());
    settle(&mut h, 20);
    shot(&mut h, "tools-none-layout");
    let row = h.query_all_by_label_contains("Debugger panel").map(|n| n.rect().center()).next().expect("the switch");
    tap(&mut h, row);
    assert!(!seen(&h, View::Registers));
}

/// What the row below the title bar has, by its name or the beginning of it.
fn tool(h: &H, name: &str) -> Option<Rect> {
    h.query_all_by_label_contains(name).filter(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(name))).map(|n| n.rect()).find(|r| (42.0..80.0).contains(&r.center().y) && r.left() > 50.0)
}
/// Whose row it is: that of the program which is debugged, or that of the file in front.
fn whose(h: &H) -> (bool, bool) {
    (tool(h, "Step over").is_some(), tool(h, "Start debugging").is_some())
}
const PROGRAMS: (bool, bool) = (true, false);
const FILES: (bool, bool) = (false, true);

/// `window::game`, stopped, with its memory in front.
fn game() -> H {
    let (mut h, _) = window::game::program();
    h.set_size(vec2(1440.0, 900.0));
    h.state_mut().debug.state.origin = Some(Begun::Launch(Launch { program: "C:/samples/game.exe".into(), ..Default::default() }));
    settle(&mut h, 40);
    assert_eq!(whose(&h), PROGRAMS);
    h
}
/// Go on with another view of the program.
fn change(h: &mut H, f: impl FnOnce(&mut hexed::dbg::View)) {
    let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
    let mut v = (*s.view).clone();
    v.revision += 1;
    f(&mut v);
    s.view = v.into();
    settle(h, 40);
}

/// With another program in front the toolbar and the keys are about that one. The one that is debugged goes on and
/// can be reached, also when its tab is closed.
#[test]
fn the_toolbar_is_about_the_program_in_front() {
    let mut h = game();
    h.state_mut().add(own());
    settle(&mut h, 40);
    shot(&mut h, "tools-elsewhere");
    assert_eq!(whose(&h), FILES);
    let own = h.state().doc().unwrap().buffer.path.clone().unwrap();
    let asks = |h: &mut H, what: &str| {
        settle(h, 20);
        assert!(matches!(&h.state().debug.start, Some(hexed::ui::debug::Start::Launch(l)) if l.program == own), "{what}: {:?}", h.state().debug.start);
        assert!(h.query_by_label("End the current one and run").is_some(), "{what}");
        press(h, Key::Escape);
        settle(h, 20);
        assert!(h.state().debug.start.is_none() && h.state().program.sent.is_empty(), "{what}: {:?}", h.state().program.sent);
    };
    // Also with a start that is known already, since it would end the other one.
    for known in [false, true] {
        if known {
            h.state_mut().settings.launches.insert(own.clone(), Launch { program: own.clone(), ..Default::default() });
        }
        for k in [Key::F5, Key::F10, Key::F11] {
            press(&mut h, k);
            asks(&mut h, &format!("{k:?}, {known}"));
        }
        let start = tool(&h, "Start debugging").unwrap().center();
        tap(&mut h, start);
        asks(&mut h, "the button");
    }

    // The way back, by its tab and by what the toolbar says of it.
    act(&mut h, Action::Activate(0));
    assert_eq!(whose(&h), PROGRAMS);
    act(&mut h, Action::Activate(1));
    assert_eq!(whose(&h), FILES);
    let there = tool(&h, "Show game.exe: Stopped after a step").expect("what the other one does").center();
    tap(&mut h, there);
    assert_eq!((h.state().active, whose(&h)), (0, PROGRAMS));

    // Its tab is closed, and opens again for whoever wants to see it.
    act(&mut h, Action::CloseTab(0));
    assert_eq!((h.state().docs.len(), whose(&h)), (1, FILES));
    assert!(h.state().debug.debugged(), "closing a tab ends nothing");
    let there = tool(&h, "Show game.exe").unwrap().center();
    tap(&mut h, there);
    assert!(h.state().doc().unwrap().live.is_some());
    assert_eq!(whose(&h), PROGRAMS);
    press(&mut h, Key::F5);
    assert!(matches!(h.state().program.sent[..], [hexed::dbg::Command::Continue]), "{:?}", h.state().program.sent);

    // How it ended is said as well, until nobody wants to know.
    change(&mut h, |v| (v.status, v.modules, v.regions, v.registers) = (Status::Exited(3), [].into(), [].into(), vec![]));
    assert_eq!((h.state().docs.len(), whose(&h)), (1, FILES));
    assert!(tool(&h, "Show game.exe: Exited with code 3").is_some());
    let close = tool(&h, "Close the debugger").unwrap().center();
    tap(&mut h, close);
    settle(&mut h, 40);
    assert!(!h.state().debug.active() && tool(&h, "Show game.exe").is_none());
    assert_eq!(whose(&h), FILES);
}

/// What is part of the program, may become part of it, or cannot run at all leaves the controls where they are.
#[test]
fn files_of_the_program_leave_its_controls_there() {
    let mut h = game();
    h.state_mut().add(file(0x11));
    settle(&mut h, 40);
    assert_eq!(whose(&h), PROGRAMS, "no program");

    // A library that is not loaded yet, in which one wants to stop.
    let mut bytes = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let nt = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
    bytes[nt + 23] |= 0x20;
    h.state_mut().add(Buffer::from_vec(bytes));
    settle(&mut h, 40);
    assert_eq!(whose(&h), PROGRAMS, "a library");

    // A program that was taken out of memory and is on no disk yet.
    h.state_mut().add(Buffer::from_vec(std::fs::read(std::env::current_exe().unwrap()).unwrap()));
    settle(&mut h, 40);
    assert_eq!(whose(&h), PROGRAMS, "without a path");

    h.state_mut().add(own());
    settle(&mut h, 40);
    assert_eq!(whose(&h), FILES);
    let path = h.state().doc().unwrap().buffer.path.clone().unwrap();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let module = hexed::dbg::Module { name, path: path.clone(), base: 0x7FF0_0000_0000, size: 0x10_0000, build: None };
    change(&mut h, |v| v.modules = v.modules.iter().cloned().chain([module]).collect());
    assert_eq!(whose(&h), PROGRAMS, "loaded into it");
    // It has ended, and is the file in front.
    change(&mut h, |v| (v.status, v.modules, v.regions, v.program) = (Status::Exited(0), [].into(), [].into(), path));
    assert!(tool(&h, "Run again").is_some() && tool(&h, "Start debugging").is_none());
}

/// Whoever has put the toolbar away still sees whom the keys are about, and gets rid of it again.
#[test]
fn without_a_toolbar_the_other_program_is_still_named() {
    let mut h = game();
    act(&mut h, Action::Run(Cmd::ToggleToolbar));
    assert_eq!(whose(&h), PROGRAMS);
    h.state_mut().add(own());
    settle(&mut h, 40);
    assert_eq!(whose(&h), FILES);
    assert!(tool(&h, "Show game.exe").is_some());
    for width in [1440.0, 1000.0, 760.0, 520.0] {
        h.set_size(vec2(width, 700.0));
        settle(&mut h, 40);
        shot(&mut h, &format!("tools-elsewhere-{width}"));
        let all: Vec<_> = h.get_all_by_role(Role::Button).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect())).filter(|b| b.1.top() >= 42.0 && b.1.bottom() <= 78.0 && b.1.left() >= 50.0).collect();
        assert!(all.iter().any(|b| b.0.starts_with("Show game.exe")), "{width}: {all:?}");
        for (i, a) in all.iter().enumerate() {
            assert!(a.1.right() <= width && all[..i].iter().all(|b| !b.1.shrink(0.5).intersects(a.1.shrink(0.5))), "{width}: {a:?} in {all:?}");
        }
    }
    h.set_size(vec2(1440.0, 900.0));
    act(&mut h, Action::Run(Cmd::DebugStop));
    assert!(matches!(h.state().program.sent[..], [hexed::dbg::Command::Stop]));
    change(&mut h, |v| (v.status, v.modules, v.regions) = (Status::Exited(1), [].into(), [].into()));
    let close = tool(&h, "Close the debugger").unwrap().center();
    tap(&mut h, close);
    settle(&mut h, 40);
    assert_eq!(whose(&h), (false, false));
}

/// While the program runs it stands nowhere, and what helps is offered.
#[test]
fn a_running_program_is_paused_first() {
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(file(1));
    start(h.state_mut(), Status::Running);
    h.run_steps(40);
    let at = h.get_by_label_contains("Go to the current instruction").rect().center();
    tap(&mut h, at);
    h.run_steps(20);
    assert_eq!(h.state().messages().last().copied(), Some("Pause the program first"));
    assert!(h.query_by_label("Pause it").is_some(), "nothing is offered");
}

/// The popup of the toolbar says which of the two arrangements it changes, and can make them one.
#[test]
fn a_layout_is_for_one_of_two_situations() {
    let mut h = app(Panel::Structure, own());
    let open = |h: &mut H| {
        click(h, "Layout");
        settle(h, 10);
    };
    open(&mut h);
    shot(&mut h, "layouts");
    assert!(h.query_by_label("Without a program").is_some() && h.query_by_label("Debugger panel").is_none());
    // A switch leaves it open, so that others can be turned as well.
    let there = h.state().panes.is_open(View::Map);
    h.get_by_role_and_label(Role::Button, "File map").click();
    settle(&mut h, 30);
    assert_eq!(h.state().panes.is_open(View::Map), !there);
    shot(&mut h, "layouts-map");
    press(&mut h, Key::Escape);

    start(h.state_mut(), Status::Stopped(Reason::Step));
    settle(&mut h, 60);
    let a = |h: &H| (h.state().panes.arrangements.normal.main.clone(), h.state().panes.arrangements.debugging.as_ref().unwrap().main.clone());
    act(&mut h, Action::Panes(Do::Apply(Preset::Code)));
    assert_ne!(a(&h).0, a(&h).1);
    h.set_size(vec2(760.0, 560.0));
    settle(&mut h, 30);
    open(&mut h);
    shot(&mut h, "layouts-small");
    assert!(h.query_by_label("While a program runs").is_some() && h.query_all_by_label("Debugger panel").count() > 0);
    click(&mut h, "Use this one in both");
    settle(&mut h, 10);
    assert_eq!(a(&h).0, a(&h).1);
    assert_eq!(h.state().messages().last(), Some(&"This layout is used without a program too now"));
    // It can be undone where it was changed.
    h.state_mut().debug.state.stand_in = None;
    h.set_size(vec2(1440.0, 900.0));
    settle(&mut h, 60);
    does(&mut h, Do::Undo);
    assert_ne!(a(&h).0, a(&h).1);
}

/// Ctrl+I is about the inspector and the code. The classes and the assistant have buttons of their own.
#[test]
fn classes_and_the_assistant_are_left_alone() {
    let mut h = app(Panel::Structure, own());
    h.set_size(vec2(2200.0, 1000.0));
    settle(&mut h, 20);
    act(&mut h, Action::Reveal(View::Classes));
    act(&mut h, Action::Reveal(View::Assistant));
    for _ in 0..2 {
        keys(&mut h, CTRL, Key::I);
        assert!(!h.state().panes.is_open(View::Inspector) && !h.state().panes.is_open(View::Disassembly));
        assert!(h.state().panes.is_open(View::Classes) && h.state().panes.is_open(View::Assistant));
        keys(&mut h, CTRL, Key::I);
        assert!([View::Inspector, View::Disassembly, View::Classes, View::Assistant].iter().all(|v| h.state().panes.is_open(*v)));
    }
}

/// A program that was just opened is not shown as code where it has none.
#[test]
fn the_headers_are_no_code() {
    let code = |h: &H| doc(h).disasm.light.at;
    for graph in [false, true] {
        let mut h = app(Panel::Structure, own());
        h.state_mut().settings.graph = graph;
        settle(&mut h, 30);
        let entry = entry(&h).1;
        shot(&mut h, &format!("headers-{graph}"));
        assert!(h.query_by_label("No code here").is_some() && h.query_by_label("These are the headers of the file").is_some());
        // The keys do nothing but lead on.
        act(&mut h, Action::Reveal(View::Disassembly));
        for k in [Key::PageDown, Key::End, Key::Space, Key::ArrowUp] {
            keys(&mut h, Modifiers::NONE, k);
        }
        assert_eq!((code(&h), h.state().settings.graph, focused(&h).view), (0, graph, View::Disassembly));
        keys(&mut h, Modifiers::NONE, Key::Tab);
        assert_eq!(focused(&h).view, View::Bytes);
        // In a low window every way out can still be seen.
        h.set_size(vec2(1170.0, 560.0));
        settle(&mut h, 30);
        shot(&mut h, &format!("headers-{graph}-low"));
        let r = rect(&h, View::Disassembly.id());
        for name in ["No code here", "Go to the entry point", "Show it as code anyway"] {
            assert!(r.contains_rect(h.get_by_label(name).rect()), "{name}");
        }
        h.set_size(vec2(1440.0, 900.0));
        settle(&mut h, 30);
        // The way to the code takes no mouse.
        act(&mut h, Action::Reveal(View::Disassembly));
        keys(&mut h, Modifiers::NONE, Key::ArrowDown);
        keys(&mut h, Modifiers::NONE, Key::Enter);
        assert!(doc(&h).image.as_ref().unwrap().section_at(code(&h)).is_some_and(|s| s.exec), "{:X}", code(&h));
        // The cursor leads there as it did, and the headers do not take the listing away from it.
        go(&mut h, entry..entry + 1);
        settle(&mut h, 30);
        assert!(h.query_by_label("No code here").is_none() && code(&h) == entry);
        go(&mut h, 0..1);
        settle(&mut h, 30);
        assert!(h.query_by_label("No code here").is_none() && code(&h) == entry);

        let mut h = app(Panel::Structure, own());
        h.state_mut().settings.graph = graph;
        settle(&mut h, 30);
        click(&mut h, "Go to the entry point");
        settle(&mut h, 30);
        assert!(code(&h) == entry && h.query_by_label("No code here").is_none());

        let mut h = app(Panel::Structure, own());
        h.state_mut().settings.graph = graph;
        settle(&mut h, 30);
        click(&mut h, "Show it as code anyway");
        settle(&mut h, 30);
        assert!(code(&h) == 0 && h.query_by_label("No code here").is_none() && !doc(&h).disasm.insns.is_empty());
    }
    // Who pins the listing to a place wants that place, and other files have no headers that hexed knows.
    let mut h = app(Panel::Structure, own());
    act(&mut h, Action::Reveal(View::Disassembly));
    does(&mut h, Do::Pin);
    settle(&mut h, 30);
    assert!(h.query_by_label("No code here").is_none());
    let mut h = two();
    act(&mut h, Action::Reveal(View::Disassembly));
    assert!(h.query_by_label("No code here").is_none());
}

#[test]
fn sizes_by_the_wheel() {
    let mut h = two();
    let turn = |h: &mut H, p: Pos2, modifiers| {
        h.hover_at(p);
        h.step();
        h.event_modifiers(
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, 60.0), phase: TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers },
            modifiers,
        );
        h.run_steps(60);
    };
    let zoom = |h: &H, v: View| h.state().panes.layout().follower(v).unwrap().zoom;
    for v in [View::Bytes, View::Structure, View::Map] {
        let p = rect(&h, v.id()).center();
        turn(&mut h, p, CTRL);
        assert!(zoom(&h, v) > 1.0, "{v:?}");
    }
    assert_eq!((zoom(&h, View::Inspector), h.state().settings.interface), (1.0, 1.0));
    shot(&mut h, "zoomed");
    let p = rect(&h, View::Bytes.id()).center();
    turn(&mut h, p, CTRL | Modifiers::SHIFT);
    let size = h.state().settings.interface;
    assert!(size > 1.0 && (h.ctx.zoom_factor() - size).abs() < 0.01, "everything is larger, and that is a preference: {size}");
}

#[test]
fn layouts_by_name() {
    let mut h = two();
    act(&mut h, Action::Reveal(View::Structure));
    does(&mut h, Do::Move(Side::Right));
    let mine = h.state().panes.layout().main.clone();
    does(&mut h, Do::SaveAs);
    write(&mut h, "Mine");
    keys(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!((patches(h.state(), 0), patches(h.state(), 1)), (0, 0), "the name is not typed into a file");
    does(&mut h, Do::Apply(Preset::Default));
    assert_ne!(h.state().panes.layout().main, mine);
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Palette);
    h.step();
    write(&mut h, "Layout: Mine");
    shot(&mut h, "layouts");
    keys(&mut h, Modifiers::NONE, Key::Enter);
    h.run_steps(30);
    assert!(h.state().panes.layout().follower(View::Structure).is_some());
    assert!(rect(&h, View::Structure.id()).left() > rect(&h, View::Bytes.id()).left());
    // The names of panes are there as well.
    h.state_mut().palette.show_mode(Mode::Commands);
    h.step();
    write(&mut h, "Show file map");
    keys(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(focused(&h).view, View::Map);
}

// ---------------------------------------------------------------- A program

#[test]
fn a_program_comes_and_goes_while_panes_are_moved() {
    let mut h = app(Panel::Structure, own());
    act(&mut h, Action::Reveal(View::Inspector));
    does(&mut h, Do::Pin);
    let pin = focused(&h).id;
    let everyday = h.state().panes.arrangements.normal.main.clone();
    let stages = [Status::Starting, Status::Running, Status::Stopped(Reason::Step), Status::Exited(0)];
    for held in [View::Structure, View::Map] {
        let from = title(&h, held);
        for s in &stages {
            let (from, to) = (if seen(&h, held) { title(&h, held) } else { from }, pos2(700.0, 500.0));
            carry(&mut h, from, to);
            start(h.state_mut(), s.clone());
            h.run_steps(30);
            assert!(!h.state().panes.is_lifted() || seen(&h, View::Bytes));
            keys(&mut h, Modifiers::NONE, Key::Escape);
            button_at(&mut h, to, false);
            h.run_steps(20);
            assert!(!h.state().panes.is_lifted(), "{s:?}");
        }
        assert!(seen(&h, View::Registers) && h.state().panes.rect(pin).is_some());
        h.state_mut().debug.state.stand_in = None;
        settle(&mut h, 60);
        assert!(!seen(&h, View::Registers));
        assert_eq!(h.state().panes.arrangements.normal.main, everyday, "what is moved while debugging stays there");
    }
    // One that cannot start leaves the everyday arrangement, with the reason above it. Another file in front only
    // says that it could not.
    start(h.state_mut(), Status::Failed("Access is denied.".into()));
    settle(&mut h, 60);
    shot(&mut h, "failed-elsewhere");
    assert!(h.query_by_label("Try again").is_none() && tool(&h, "Show crackme.exe: Could not start").is_some());
    let path = doc(&h).buffer.path.clone().unwrap();
    change(&mut h, |v| v.program = path);
    settle(&mut h, 60);
    shot(&mut h, "failed");
    assert!(h.query_by_label("Try again").is_some() && !seen(&h, View::Registers));
}

#[test]
fn a_program_without_a_file() {
    let mut h = blank([1440.0, 900.0]);
    start(h.state_mut(), Status::Stopped(Reason::Step));
    settle(&mut h, 60);
    shot(&mut h, "program-only");
    assert!(seen(&h, View::Registers) && h.query_by_label("rbx 21B").is_some());
    act(&mut h, Action::Reveal(View::Stack));
    does(&mut h, Do::Move(Side::Left));
    quiet(&mut h, "a program and no file");
    start(h.state_mut(), Status::Exited(0));
    settle(&mut h, 30);
    h.state_mut().debug.state.stand_in = None;
    settle(&mut h, 60);
    assert!(!seen(&h, View::Registers));
}

#[test]
fn nothing_is_drawn_at_rest() {
    let (mut h, _) = pinned_bytes();
    act(&mut h, Action::Reveal(View::Map));
    quiet(&mut h, "pinned");
    does(&mut h, Do::Fill);
    quiet(&mut h, "filled");
    let mut h = debugging();
    act(&mut h, Action::Reveal(View::Disassembly));
    does(&mut h, Do::Move(Side::Left));
    act(&mut h, Action::Reveal(View::Structure));
    does(&mut h, Do::Hide);
    act(&mut h, Action::Reveal(View::Bytes));
    quiet(&mut h, "a program");
}

// ---------------------------------------------------------------- Restart

/// What eframe keeps between two starts.
#[derive(Clone, Default)]
struct Stored(String);
impl eframe::Storage for Stored {
    fn get_string(&self, _: &str) -> Option<String> {
        Some(self.0.clone())
    }
    fn set_string(&mut self, _: &str, value: String) {
        self.0 = value;
    }
    fn remove_string(&mut self, _: &str) {}
    fn flush(&mut self) {}
}

fn begin(stored: &Stored) -> H {
    let stored: &'static Stored = Box::leak(Box::new(stored.clone()));
    Harness::builder().with_size(vec2(1440.0, 900.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| {
        cc.storage = Some(stored);
        App::new(cc)
    })
}
fn end(h: &mut H) -> Stored {
    let mut s = Stored::default();
    eframe::App::save(h.state_mut(), &mut s);
    s
}

/// A file of its own, gone when dropped.
struct Temp(std::path::PathBuf);
impl Temp {
    fn new(name: &str, byte: u8) -> Self {
        let p = std::env::temp_dir().join(format!("hexed-views-{}-{name}", std::process::id()));
        std::fs::write(&p, vec![byte; 4096]).unwrap();
        Self(p)
    }
    fn open(&self) -> Buffer {
        Buffer::open(&self.0).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

#[test]
fn everything_is_where_it_was_after_a_restart() {
    let f = Temp::new("restart.bin", 0x11);
    let mut h = begin(&Stored::default());
    h.state_mut().add(f.open());
    settle(&mut h, 40);
    act(&mut h, Action::Goto(0x340));
    act(&mut h, Action::Reveal(View::Inspector));
    does(&mut h, Do::Pin);
    let pin = focused(&h).id;
    does(&mut h, Do::Move(Side::Bottom));
    does(&mut h, Do::ZoomIn);
    act(&mut h, Action::Shown(View::Map, false));
    act(&mut h, Action::Reveal(View::Strings));
    h.state_mut().settings.interface = 1.1;
    h.run_steps(5);
    let was = h.state().panes.arrangements.save();
    let stored = end(&mut h);

    let mut h = begin(&stored);
    assert_eq!(h.state().panes.arrangements.save(), was);
    assert_eq!(h.state().settings.interface, 1.1);
    // Until its file is open there is nothing to show in it.
    h.state_mut().add(file(0x22));
    settle(&mut h, 40);
    assert!(h.state().panes.rect(pin).is_none());
    h.state_mut().add(f.open());
    h.state_mut().active = 0;
    settle(&mut h, 40);
    shot(&mut h, "restart");
    assert!(h.state().panes.rect(pin).is_some() && !seen(&h, View::Map) && seen(&h, View::Strings));
    assert_eq!(h.state().view_of(pin).unwrap().cursor, 0x340);
    // Kept for the next time also by someone who never touched it.
    let was = h.state().panes.arrangements.save();
    assert_eq!(begin(&end(&mut h)).state().panes.arrangements.save(), was);
}

#[test]
fn settings_of_the_version_before_keep_their_panels() {
    let old = |s: &str| {
        let mut h = begin(&Stored(s.into()));
        h.state_mut().add(file(0x11));
        settle(&mut h, 40);
        h
    };
    let h = old("(font_size:15.0,panel:Some(Strings),panel_width:330.0,dock:true,dock_width:410.0,minimap:false)");
    let width = |h: &H, v: View| rect(h, v.id()).width();
    assert!(seen(&h, View::Strings) && !seen(&h, View::Structure) && !seen(&h, View::Map));
    assert!((width(&h, View::Strings) - 330.0).abs() <= 2.0 && (width(&h, View::Inspector) - 410.0).abs() <= 2.0, "{} {}", width(&h, View::Strings), width(&h, View::Inspector));
    assert_eq!(h.state().settings.font_size, 15.0);
    let h = old("(panel:None,dock:false)");
    assert!(!seen(&h, View::Structure) && !seen(&h, View::Inspector) && !seen(&h, View::Disassembly) && seen(&h, View::Map));
    // Saved by this version, they are not asked again.
    let mut h = h;
    act(&mut h, Action::Reveal(View::Marks));
    let h = begin(&end(&mut h));
    assert!(h.state().panes.is_open(View::Marks) || h.state().panes.layout().follower(View::Marks).unwrap().stay == Stay::Here);
}

#[test]
fn broken_settings_never_prevent_a_start() {
    let mut now = begin(&Stored::default());
    now.state_mut().settings.font_size = 17.0;
    now.state_mut().add(file(0x11));
    settle(&mut now, 10);
    let good = end(&mut now).0;
    let panes = |text: &str| {
        let mut s = Settings { font_size: 17.0, ..Default::default() };
        s.panes = text.into();
        let mut kept = Stored::default();
        eframe::set_value(&mut kept, "hexed", &s);
        kept.0
    };
    let saved = now.state().panes.arrangements.save();
    let cases = [
        ("cut", good[..good.len() / 2].to_string(), false),
        ("nonsense", "\u{0}(((".into(), false),
        ("empty", String::new(), false),
        ("a list", "[1,2,3]".into(), false),
        ("from later", good.replacen('(', "(something_new:Some(Fancy(3)),", 1), true),
        ("no arrangement", panes("{"), true),
        ("another arrangement", panes("[]"), true),
        ("a view of later", panes(&saved.replace("Structure", "Hologram")), true),
        ("no bytes", panes(&saved.replace("Bytes", "Hologram")), true),
        ("half an arrangement", panes(&saved[..saved.len() / 2]), true),
        ("wild sizes", panes(&saved.replace("300", "-1e30")), true),
        ("the size of everything", good.replace("interface:1.0", "interface:NaN"), true),
        ("far too large", good.replace("interface:1.0", "interface:1e30"), true),
        ("an old wild width", "(font_size:17.0,panel_width:NaN,dock_width:-5.0,debug_height:Some(inf))".into(), true),
        ("an old unknown panel", "(font_size:17.0,panel:Some(Hologram))".into(), false),
    ];
    for (what, text, keeps) in cases {
        let mut h = begin(&Stored(text));
        h.state_mut().add(file(0x11));
        settle(&mut h, 20);
        assert!(seen(&h, View::Bytes), "{what}");
        assert!((0.5..=2.5).contains(&h.ctx.zoom_factor()), "{what}: {}", h.ctx.zoom_factor());
        if keeps {
            assert_eq!(h.state().settings.font_size, 17.0, "{what}");
        }
        write(&mut h, "77");
        assert_eq!(patches(h.state(), 0), 1, "{what}");
    }
}

// ---------------------------------------------------------------- One file in two panes

const NONE: Modifiers = Modifiers::NONE;

/// The bytes of a file pinned below those of the same file, which have the keyboard.
fn twice(data: Vec<u8>) -> (H, u64) {
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(Buffer::from_vec(data));
    settle(&mut h, 40);
    act(&mut h, Action::Reveal(View::Bytes));
    does(&mut h, Do::Pin);
    let id = focused(&h).id;
    does(&mut h, Do::Move(Side::Bottom));
    act(&mut h, Action::Reveal(View::Bytes));
    (h, id)
}
fn put(h: &mut H, at: u64) {
    let d = doc_mut(h);
    let len = d.len();
    d.view.move_to(at, false, len);
    settle(h, 20);
}
/// Go somewhere with the pane that has the keyboard, by key.
fn go_to(h: &mut H, at: &str) {
    keys(h, CTRL, Key::G);
    write(h, at);
    keys(h, NONE, Key::Enter);
    settle(h, 20);
}
/// Everything that says something, and where.
fn labels(h: &H) -> Vec<(String, Rect)> {
    h.root().children_recursive().filter_map(|n| Some((n.accesskit_node().label()?, n.rect()))).collect()
}

#[test]
fn a_file_that_gets_shorter_in_another_pane_keeps_the_cursor_inside() {
    let (mut h, id) = twice(vec![0x11; 256]);
    let (own, middle) = (rect(&h, id), rect(&h, View::Bytes.id()));
    tap(&mut h, cell(middle));
    keys(&mut h, CTRL, Key::End);
    keys(&mut h, NONE, Key::ArrowRight);
    write(&mut h, "aabbccdd");
    assert_eq!((doc(&h).len(), doc(&h).view.cursor), (260, 260));
    tap(&mut h, cell(own));
    (0..4).for_each(|_| keys(&mut h, CTRL, Key::Z));
    assert_eq!((doc(&h).len(), doc(&h).view.cursor), (256, 256));
    // Whatever uses the cursor goes on, and typing appends again.
    act(&mut h, Action::Reveal(View::Bytes));
    let ctx = h.ctx.clone();
    for c in [Cmd::Copy, Cmd::CopyOffset, Cmd::Bookmark, Cmd::Signature, Cmd::Nop, Cmd::Revert, Cmd::Follow, Cmd::ExportPatches] {
        h.state_mut().run(&ctx, c);
        h.run_steps(5);
    }
    write(&mut h, "ee");
    assert_eq!((doc(&h).len(), byte(h.state(), 0, 256)), (257, 0xEE));
}

/// The bytes that follow are where one is taken, also when a pinned tab hides them.
#[test]
fn the_bytes_come_out_from_behind_a_pinned_tab() {
    let mut h = two();
    put(&mut h, 0x320);
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Bookmark);
    put(&mut h, 0);
    act(&mut h, Action::Reveal(View::Bytes));
    does(&mut h, Do::Pin);
    let hide = |h: &mut H| {
        if seen(h, View::Bytes) {
            act(h, Action::Reveal(View::Bytes));
            does(h, Do::PreviousTab);
        }
        assert!(!seen(h, View::Bytes));
        act(h, Action::Reveal(View::Marks));
    };
    hide(&mut h);
    let row = labels(&h).into_iter().find(|l| l.0.contains("Bookmark 1")).expect("its row").1;
    tap(&mut h, row.center());
    assert!(seen(&h, View::Bytes) && focused(&h).id == View::Bytes.id(), "by a click in a list");
    assert_eq!(doc(&h).view.cursor, 0x320);
    hide(&mut h);
    go_to(&mut h, "0x200");
    assert!(seen(&h, View::Bytes) && focused(&h).id == View::Bytes.id(), "by a place that was typed");
    assert_eq!(doc(&h).view.cursor, 0x200);
    hide(&mut h);
    keys(&mut h, CTRL, Key::Tab);
    assert!(seen(&h, View::Bytes) && focused(&h).id == View::Bytes.id(), "by another file");
    // Escape in the pinned bytes is no reason to leave them.
    act(&mut h, Action::Reveal(View::Bytes));
    does(&mut h, Do::PreviousTab);
    keys(&mut h, NONE, Key::Escape);
    assert!(!seen(&h, View::Bytes));
}

#[test]
fn a_listing_reads_the_file_anew_after_a_reload() {
    for from_pinned in [false, true] {
        let t = Temp::new(&format!("anew-{from_pinned}.bin"), 0x90);
        let mut h = blank([1440.0, 900.0]);
        h.state_mut().add(t.open());
        settle(&mut h, 40);
        act(&mut h, Action::Reveal(View::Disassembly));
        does(&mut h, Do::Pin);
        let id = focused(&h).id;
        does(&mut h, Do::Move(Side::Bottom));
        act(&mut h, Action::Reveal(View::Disassembly));
        act(&mut h, Action::Reveal(View::Bytes));
        settle(&mut h, 60);
        let count = |h: &H, what: &str| {
            let own = rect(h, id);
            let (a, b): (Vec<_>, Vec<_>) = labels(h).into_iter().filter(|l| l.0.contains(what)).partition(|l| own.contains(l.1.center()));
            (a.len(), b.len())
        };
        let (a, b) = count(&h, "nop");
        assert!(a > 0 && b > 0, "both show it: {a} {b}");
        std::fs::write(&t.0, [0xCC; 4096]).unwrap();
        if from_pinned {
            let own = rect(&h, id);
            tap(&mut h, own.min + vec2(60.0, 60.0));
            assert_eq!(focused(&h).id, id);
            keys(&mut h, CTRL, Key::P);
            write(&mut h, "Reload from disk");
            keys(&mut h, NONE, Key::Enter);
        } else {
            act(&mut h, Action::Run(Cmd::Reload));
        }
        settle(&mut h, 100);
        assert_eq!(byte(h.state(), 0, 0), 0xCC);
        let (a, b) = count(&h, "int3");
        assert!(count(&h, "nop") == (0, 0) && a > 0 && b > 0, "from the pinned one: {from_pinned}, {a} {b}");
    }
}

/// A program of the system, with things to recognise in it, and where its header is.
fn hostname() -> (Vec<u8>, u64) {
    let b = std::fs::read("C:/Windows/System32/hostname.exe").unwrap();
    let nt = u32::from_le_bytes(b[0x3C..0x40].try_into().unwrap());
    (b, nt as u64)
}

#[test]
fn types_are_guessed_for_the_pane_that_asks() {
    let (data, nt) = hostname();
    let (mut h, id) = twice(data);
    settle(&mut h, 60);
    let own = rect(&h, id);
    let typed = |h: &H, at: u64| {
        let d = doc(h);
        d.know.marks.at(at).iter().any(|m| m.origin == Origin::User && m.range.start == at)
    };
    // The other cursor is at something that is recognised, and this one is not.
    put(&mut h, nt);
    assert!(!doc(&h).guesses.is_empty());
    tap(&mut h, cell(own));
    go_to(&mut h, "0x400");
    assert_eq!(h.state().view_of(id).unwrap().cursor, 0x400);
    keys(&mut h, CTRL, Key::K);
    shot(&mut h, "guesses-pinned");
    keys(&mut h, NONE, Key::Enter);
    settle(&mut h, 40);
    assert!(!typed(&h, nt), "at the place of the other pane");
    // The other way round it is offered.
    keys(&mut h, CTRL, Key::Z);
    put(&mut h, 0x400);
    go_to(&mut h, &format!("{nt:#x}"));
    assert_eq!((h.state().view_of(id).unwrap().cursor, doc(&h).view.cursor), (nt, 0x400));
    keys(&mut h, CTRL, Key::K);
    keys(&mut h, NONE, Key::Enter);
    settle(&mut h, 40);
    assert!(typed(&h, nt), "the best guess for its own place");
}

#[test]
fn the_status_line_does_not_speak_of_the_other_cursor() {
    let (mut h, id) = twice(vec![0x11; 4096]);
    let (own, middle) = (rect(&h, id), rect(&h, View::Bytes.id()));
    let said = |h: &H| labels(h).iter().any(|l| l.0 == "Show what this may be");
    let say = |h: &mut H| {
        doc_mut(h).insights = vec![Insight { id: "test", title: "A pointer".into(), detail: String::new(), confidence: 0.9, action: None, range: None }];
        h.run_steps(20);
    };
    say(&mut h);
    assert!(said(&h));
    tap(&mut h, cell(own));
    say(&mut h);
    assert!(focused(&h).id == id && !said(&h));
    tap(&mut h, cell(middle));
    say(&mut h);
    assert!(said(&h));
}

#[test]
fn half_a_byte_does_not_join_the_edit_of_another_pane() {
    let (mut h, id) = twice(vec![0x11; 256]);
    let (own, middle) = (rect(&h, id), rect(&h, View::Bytes.id()));
    tap(&mut h, cell(middle));
    let a = doc(&h).view.cursor;
    write(&mut h, "7");
    tap(&mut h, cell(own) + vec2(0.0, 60.0));
    let b = h.state().view_of(id).unwrap().cursor;
    write(&mut h, "55");
    while focused(&h).id != View::Bytes.id() {
        does(&mut h, Do::Next);
    }
    write(&mut h, "a");
    let now = |h: &H| (byte(h.state(), 0, a), byte(h.state(), 0, b));
    assert_eq!(now(&h), (0x7A, 0x55));
    keys(&mut h, CTRL, Key::Z);
    assert_eq!(now(&h), (0x71, 0x55), "the last digit alone");
    keys(&mut h, CTRL, Key::Z);
    assert_eq!(now(&h), (0x71, 0x11));
    keys(&mut h, CTRL, Key::Z);
    assert_eq!(now(&h), (0x11, 0x11));
}

/// Who has the keyboard gets the keys, however it came to have it.
#[test]
fn the_keys_leave_a_field_with_the_keyboard() {
    let ways: [(&str, fn(&mut H)); 5] = [
        ("the next file", |h| keys(h, CTRL, Key::Tab)),
        ("by name", |h| act(h, Action::Reveal(View::Bytes))),
        ("the next pane", |h| {
            for _ in 0..12 {
                keys(h, CTRL, Key::F6);
                if focused(h).view == View::Bytes {
                    break;
                }
            }
        }),
        ("the palette", |h| {
            keys(h, CTRL, Key::P);
            write(h, "Show bytes");
            keys(h, NONE, Key::Enter);
        }),
        ("a new file", |h| {
            h.state_mut().add(file(0x33));
            h.run_steps(20);
        }),
    ];
    for (name, way) in ways {
        let mut h = two();
        keys(&mut h, CTRL, Key::F);
        write(&mut h, "aa");
        assert_eq!((focused(&h).view, doc(&h).search.query.as_str()), (View::Search, "aa"));
        way(&mut h);
        assert_eq!(focused(&h).view, View::Bytes, "{name}");
        write(&mut h, "77");
        let app = h.state();
        let queries: Vec<&str> = app.docs.iter().map(|d| d.search.query.as_str()).collect();
        assert!(byte(app, app.active, 0) == 0x77 && queries.iter().all(|q| q.is_empty() || *q == "aa"), "{name}: {queries:?}");
    }
}

#[test]
fn references_come_up_beside_the_bytes() {
    let (data, _) = hostname();
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(Buffer::from_vec(data));
    settle(&mut h, 60);
    put(&mut h, 0x400);
    act(&mut h, Action::Reveal(View::Bytes));
    write(&mut h, "x");
    settle(&mut h, 30);
    assert!(seen(&h, View::Search) && focused(&h).view == View::Bytes);
    keys(&mut h, NONE, Key::ArrowDown);
    assert!(doc(&h).view.cursor > 0x400, "the arrows go on");
    // Folded into the edge it comes out, and is there for as long as it has the keyboard.
    act(&mut h, Action::Reveal(View::Search));
    does(&mut h, Do::Hide);
    act(&mut h, Action::Reveal(View::Bytes));
    h.run_steps(30);
    assert!(!h.state().panes.is_open(View::Search));
    write(&mut h, "x");
    settle(&mut h, 40);
    assert!(h.state().panes.is_open(View::Search));
}

// ---------------------------------------------------------------- What can be read

/// How bright the brightest point of each column of pixels in `r` is.
fn columns(h: &mut H, r: Rect) -> Vec<u8> {
    let image = h.render().expect("render");
    let k = h.ctx.pixels_per_point();
    let at = |v: f32| (v * k).round() as u32;
    (at(r.left())..at(r.right())).map(|x| (at(r.top())..at(r.bottom())).map(|y| image.get_pixel(x, y).0[..3].iter().copied().max().unwrap()).max().unwrap_or(0)).collect()
}

#[test]
fn the_side_panels_keep_their_distances() {
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(file(0x11));
    act(&mut h, Action::Reveal(View::Search));
    settle(&mut h, 40);
    // From the kinds of search to the field, and from there to the chip.
    let of = |name: &str| h.get_by_label(name).rect();
    assert_eq!(of("Ignore case").center().y - of("Hex").center().y, 14.0 + 6.0 + 32.0 + 6.0 + 12.0);
}

#[test]
fn pinned_panes_say_what_they_are_pinned_to() {
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(own());
    settle(&mut h, 60);
    let code = doc(&h).image.as_ref().unwrap().sections.iter().find(|s| s.exec).unwrap().range().start;
    let named = |h: &H, at: u64| {
        let d = doc(h);
        d.image.as_ref().unwrap().locate(d.va(at).unwrap()).unwrap()
    };
    let start = (code..code + 0x4000).find(|at| doc(&h).va(*at).is_some_and(|va| doc(&h).image.as_ref().unwrap().name_at(va).is_some())).unwrap();
    let mut pins = vec![];
    for at in [0, start, start + 5] {
        put(&mut h, at);
        act(&mut h, Action::Reveal(View::Disassembly));
        does(&mut h, Do::Pin);
        pins.push(focused(&h));
    }
    pins.rotate_left(1);
    let title = |h: &H, i: usize| h.state().title(&pins[i]);
    assert_eq!(title(&h, 0).short, named(&h, start));
    assert!(named(&h, start + 5).ends_with("+5"), "{}", named(&h, start + 5));
    assert_eq!(title(&h, 1).text, format!("Disassembly: {}", named(&h, start + 5)), "one file needs no name");
    let va = doc(&h).va(0).unwrap();
    assert_eq!(title(&h, 2).short, format!("{va:X}"), "an address where nothing has a name");
    // Data under the cursor does not take the listing away from its code, so that is what gets pinned.
    put(&mut h, 0);
    act(&mut h, Action::Reveal(View::Disassembly));
    does(&mut h, Do::Pin);
    assert_eq!(h.state().title(&focused(&h)).short, named(&h, start + 5));
    does(&mut h, Do::Close);
    // Tabs behind say it as well where there is room.
    let width = |h: &H, i: usize| h.ctx.read_response(Id::unique(("pane-tab", pins[i].id))).expect("a tab").rect.width();
    // Without much room it is only a part of that.
    assert!((30.0..110.0).contains(&width(&h, 0)), "{}", width(&h, 0));
    let to = rect(&h, View::Bytes.id()).center();
    for i in [2, 1] {
        let from = h.ctx.read_response(Id::unique(("pane-tab", pins[i].id))).expect("a tab").rect.center();
        drag(&mut h, from, to);
        h.run_steps(30);
    }
    shot(&mut h, "pinned-tabs");
    // A long name keeps its end, where the offset is, and one behind is shortened before it becomes an icon.
    assert!(width(&h, 1) < 200.0, "{}", width(&h, 1));
    h.set_size(vec2(1470.0, 900.0));
    h.run_steps(60);
    let all = width(&h, 2);
    h.set_size(vec2(1360.0, 900.0));
    h.run_steps(60);
    shot(&mut h, "pinned-tabs-narrow");
    assert!((60.0..all - 40.0).contains(&width(&h, 2)), "{} of {all}", width(&h, 2));
    h.state_mut().add(file(0x11));
    h.run_steps(20);
    assert!(title(&h, 1).text.ends_with(&format!(", {}", doc(&h).name)));
}

/// Eight columns are the least that is offered while something else can make way for them.
#[test]
fn narrow_windows_leave_the_bytes_their_columns() {
    for stopped in [false, true] {
        let mut h = if stopped { debugging() } else { app(Panel::Structure, own()) };
        for width in [1200.0, 1100.0, 1000.0, 900.0, 800.0, 760.0] {
            h.set_size(vec2(width, 700.0));
            h.run_steps(60);
            assert_eq!(doc(&h).view.cols, 8, "{width} wide, a program: {stopped}");
            for v in [View::Registers, View::Stack] {
                assert!(!seen(&h, v) || rect(&h, v.id()).width() >= 254.0, "{v:?} at {width}: {}", rect(&h, v.id()));
            }
        }
        shot(&mut h, if stopped { "narrow-debugging" } else { "narrow" });
    }
}

#[test]
fn what_goes_on_beyond_an_edge_fades() {
    let mut h = app(Panel::Structure, own());
    h.state_mut().panes.zoom_to(View::Structure.id(), 1.75);
    h.hover_at(pos2(2.0, 2.0));
    h.run_steps(120);
    let r = rect(&h, View::Structure.id());
    let edge = |x: f32| Rect::from_min_max(pos2(x, r.top() + 40.0), pos2(x + 3.0, r.bottom() - 10.0));
    shot(&mut h, "zoomed-in");
    assert!(columns(&mut h, edge(r.right() - 5.0)).iter().all(|c| *c < 60), "more to the right");
    // Moved to the end, the other edge fades.
    h.hover_at(r.center());
    h.step();
    for _ in 0..10 {
        h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(-60.0, 0.0), phase: TouchPhase::Move, modifiers: NONE, source: egui::MouseWheelSource::Unknown });
        h.run_steps(4);
    }
    h.hover_at(pos2(2.0, 2.0));
    h.run_steps(60);
    assert!(columns(&mut h, edge(r.left() + 2.0)).iter().all(|c| *c < 60), "more to the left");
}

#[test]
fn panes_are_found_by_the_words_of_other_programs() {
    let ask = |word: &str| {
        let mut h = two();
        act(&mut h, Action::Reveal(View::Inspector));
        keys(&mut h, CTRL, Key::P);
        write(&mut h, word);
        h.run_steps(5);
        keys(&mut h, NONE, Key::Enter);
        h.run_steps(20);
        h
    };
    for word in ["detach", "undock", "float", "pop out"] {
        assert_eq!(ask(word).state().panes.layout().windows.len(), 1, "{word}");
    }
    assert!(ask("split").state().panes.is_lifted());
    assert!(focused(&ask("pin")).hold != Hold::Follow);
}

#[test]
fn a_title_uses_the_room_of_hidden_buttons() {
    let mut h = blank([1000.0, 700.0]);
    h.state_mut().add(own());
    h.hover_at(pos2(2.0, 2.0));
    settle(&mut h, 60);
    let r = rect(&h, View::Disassembly.id());
    let head = Rect::from_min_size(r.min + vec2(12.0, 6.0), vec2(r.width() - 20.0, 18.0));
    let font = theme::medium(13.0);
    let want = h.ctx.fonts_mut(|f| f.layout_no_wrap("Disassembly".into(), font, egui::Color32::WHITE).size().x);
    // The last letter is there, as bright as the others.
    let at = head.left() + 4.0 + want;
    shot(&mut h, "title-narrow");
    let y = columns(&mut h, Rect::from_x_y_ranges(at - 6.0..=at, head.y_range()));
    assert!(y.iter().any(|c| *c > 200), "{y:?}");
}

// ---------------------------------------------------------------- From one arrangement to another

/// Every pane that leaves its place while others glide is drawn once more. No part of it may be there twice.
#[test]
fn nothing_is_drawn_twice_on_the_way() {
    use View::*;
    let changes = [
        vec![Do::Move(Side::Left), Do::Undo],
        vec![Do::Move(Side::Bottom), Do::Apply(Preset::Default), Do::Undo, Do::Undo],
        vec![Do::Move(Side::Left), Do::Apply(Preset::Code), Do::Apply(Preset::Debugging)],
        vec![Do::Pin, Do::Apply(Preset::Default), Do::Undo],
        vec![Do::Pin, Do::Move(Side::Right), Do::Apply(Preset::Debugging), Do::Apply(Preset::Default)],
    ];
    let mut bad = vec![];
    for (stopped, views) in [(true, vec![Registers, Stack, Calls, Breakpoints, Log]), (false, vec![Bytes, Map, Structure, Inspector, Disassembly])] {
        for v in views {
            for list in &changes {
                let r = std::panic::catch_unwind(|| {
                    let mut h = two();
                    if stopped {
                        start(h.state_mut(), Status::Stopped(Reason::Step));
                        settle(&mut h, 40);
                    }
                    act(&mut h, Action::Reveal(v));
                    for d in list {
                        does(&mut h, d.clone());
                    }
                });
                if r.is_err() {
                    bad.push((v, list));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

// ---------------------------------------------------------------- Windows of their own

type Two = desk::Two<App>;

fn draw(app: &mut App, ui: &mut Ui) {
    eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest());
}

impl Two {
    /// The files 11 and 22, the first of them active.
    fn new() -> Self {
        let ctx = Context::default();
        let app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let mut t = Self::over(ctx, app, draw);
        t.demo.add(file(0x11));
        t.demo.add(file(0x22));
        t.demo.active = 0;
        t.rest();
        t
    }

    fn rest(&mut self) {
        let start = Instant::now();
        self.step(30);
        while self.demo.busy() {
            assert!(start.elapsed().as_secs() < 60, "background work never finished");
            std::thread::sleep(Duration::from_millis(2));
            self.step(1);
        }
        self.step(30);
    }

    fn act(&mut self, a: Action) {
        let ctx = self.ctx.clone();
        self.demo.act(&ctx, a);
        self.step(20);
    }

    /// Open the pane with the keyboard in a window of its own.
    fn out(&mut self) -> u64 {
        let before = self.others();
        self.act(Action::Panes(Do::Out));
        self.others().into_iter().find(|w| !before.contains(w)).expect("a new window")
    }

    fn write(&mut self, w: u64, text: &str) {
        for c in text.chars() {
            self.desk.borrow_mut().windows.get_mut(&w).unwrap().events.push(Event::Text(c.to_string()));
            self.step(2);
        }
    }

    /// A place in the pane, on the desktop.
    fn inside(&self, pane: u64, by: egui::Vec2) -> Pos2 {
        let (w, r) = self.demo.panes.rect(pane).expect("the pane is seen");
        self.on(w, r.min + by)
    }
}

#[test]
fn every_view_works_in_a_window_of_its_own() {
    let mut t = Two::new();
    start(&mut t.demo, Status::Stopped(Reason::Step));
    t.rest();
    for v in View::ALL.into_iter().filter(|v| *v != View::Bytes) {
        t.act(Action::Reveal(v));
        let w = t.out();
        assert_eq!(t.demo.panes.rect(v.id()).map(|r| r.0), Some(w), "{v:?}");
        t.key(w, CTRL, Key::Plus);
        assert_eq!(t.demo.panes.layout().follower(v).unwrap().zoom, 1.1, "{v:?}");
        // Keys of the program work from there, and what is typed changes no file.
        t.demo.actions.clear();
        t.key(w, Modifiers::NONE, Key::F10);
        assert!(t.demo.actions.iter().any(|a| matches!(a, Action::Run(Cmd::StepOver))), "{v:?}: {:?}", t.demo.actions);
        t.write(w, "7");
        t.key(w, Modifiers::NONE, Key::Delete);
        assert_eq!((patches(&t.demo, 0), patches(&t.demo, 1)), (0, 0), "{v:?}");
        t.desk.borrow_mut().windows.get_mut(&w).unwrap().close = true;
        t.step(20);
        assert!(t.others().is_empty() && t.demo.panes.layout().find(v.id()).unwrap().0 == 0, "{v:?} came back");
    }
}

#[test]
fn a_window_of_its_own_edits_its_own_file() {
    let mut t = Two::new();
    t.act(Action::Reveal(View::Bytes));
    let w = t.out();
    let pane = t.demo.panes.layout().windows[0].node.groups()[0].panes[0].clone();
    assert!(pane.view == View::Bytes && pane.hold != Hold::Follow, "the bytes that follow stay: {pane:?}");
    t.act(Action::Activate(1));
    let at = t.inside(pane.id, vec2(160.0, 80.0));
    t.click(w, at);
    t.write(w, "7a");
    assert_eq!((patches(&t.demo, 0), patches(&t.demo, 1), t.demo.active), (1, 0, 1));
    // The main window has its own keyboard.
    let main = t.inside(View::Bytes.id(), vec2(160.0, 80.0));
    t.click(0, main);
    t.write(0, "33");
    assert_eq!((patches(&t.demo, 0), patches(&t.demo, 1)), (1, 1));
    t.click(w, at);
    t.key(w, CTRL, Key::Z);
    t.key(w, CTRL, Key::Z);
    assert_eq!((patches(&t.demo, 0), patches(&t.demo, 1)), (0, 1));

    // The palette opens where the keyboard is and is about that pane.
    t.key(w, CTRL, Key::G);
    assert!(t.demo.palette.open);
    t.write(w, "0x200");
    t.key(w, Modifiers::NONE, Key::Enter);
    assert_eq!(t.demo.view_of(pane.id).unwrap().cursor, 0x200);
    assert_eq!((patches(&t.demo, 0), patches(&t.demo, 1), t.demo.active), (0, 1, 1));
    // While it is open there, the main window takes no keys for its bytes.
    t.key(w, CTRL, Key::P);
    t.write(0, "99");
    t.key(0, Modifiers::NONE, Key::Delete);
    assert_eq!((patches(&t.demo, 0), patches(&t.demo, 1)), (0, 1));
    t.key(w, Modifiers::NONE, Key::Escape);
    assert!(!t.demo.palette.open && t.others() == [w]);

    // Searching from there brings the search of that file to the main window.
    t.key(w, CTRL, Key::F);
    t.rest();
    assert_eq!(t.demo.active, 0);
    assert_eq!(t.demo.panes.rect(View::Search.id()).unwrap().0, 0);
    t.write(t.demo.panes.front(), "11");
    t.rest();
    assert_eq!((t.demo.docs[0].search.query.as_str(), t.demo.docs[1].search.query.as_str()), ("11", ""));
    assert_eq!((patches(&t.demo, 0), patches(&t.demo, 1)), (0, 1));

    // Its file goes, and the window with it.
    t.act(Action::CloseTab(0));
    t.step(20);
    assert!(t.others().is_empty() && t.demo.docs.len() == 1);
}

#[test]
fn a_file_is_pulled_out_of_the_title_bar() {
    let mut t = Two::new();
    let name = t.demo.docs[1].name.clone();
    assert!(!name.is_empty());
    // The second tab, wherever the title bar has put it.
    let r = t.demo.panes.rect(View::Bytes.id()).unwrap().1;
    let mut x = 155.0;
    while t.demo.active != 1 {
        x += 10.0;
        assert!(x < 400.0, "no tab for the second file");
        let p = t.on(0, pos2(x, 20.0));
        t.click(0, p);
    }
    let from = t.on(0, pos2(x + 10.0, 20.0));
    t.act(Action::Activate(0));
    let to = t.on(0, pos2(r.right() - 40.0, r.center().y));
    t.drag(0, from, to);
    assert!(t.demo.panes.is_lifted());
    t.mouse(0, to, false);
    t.step(20);
    let l = t.demo.panes.layout();
    let p = l.groups().flat_map(|(_, g)| g.here()).find(|p| p.view == View::Bytes && p.hold != Hold::Follow).expect("a second view of bytes").clone();
    assert!(matches!(&p.hold, Hold::File(d) if d.id == t.demo.docs[1].id), "{p:?}");
    assert_eq!(t.demo.active, 0, "the file in the middle is the one before");
    // Out of the window altogether.
    let from = t.inside(p.id, vec2(300.0, 12.0));
    let out = pos2(2500.0, 500.0);
    t.drag(0, from, out);
    t.mouse(0, out, false);
    t.step(20);
    assert_eq!(t.others().len(), 1);
}

#[test]
fn several_windows_rest_as_well() {
    let mut t = Two::new();
    t.act(Action::Reveal(View::Structure));
    let a = t.out();
    t.act(Action::Reveal(View::Bytes));
    let b = t.out();
    t.step(600);
    for id in [ViewportId::ROOT, ViewportId(Id::unique(("panes-window", a))), ViewportId(Id::unique(("panes-window", b)))] {
        assert!(!t.ctx.has_requested_repaint_for(&id), "{id:?} {:?}", t.ctx.repaint_causes());
    }
}

#[test]
fn a_program_ends_while_its_views_are_in_windows() {
    let mut t = Two::new();
    let everyday = t.demo.panes.layout().main.clone();
    start(&mut t.demo, Status::Stopped(Reason::Step));
    t.rest();
    t.act(Action::Reveal(View::Registers));
    let a = t.out();
    let from = t.on(a, t.demo.panes.rect(View::Registers.id()).unwrap().1.min + vec2(40.0, 15.0));
    t.drag(a, from, pos2(700.0, 500.0));
    t.demo.debug.state.stand_in = None;
    t.step(40);
    t.demo.debug.state.stand_in = Some(program(Status::Exited(1)));
    t.step(10);
    t.demo.debug.state.stand_in = None;
    t.rest();
    if t.others().contains(&a) {
        t.mouse(a, pos2(700.0, 500.0), false);
    }
    t.step(20);
    assert!(t.others().is_empty(), "{:?}", t.others());
    assert_eq!(t.demo.panes.layout().main, everyday);
    assert!(!t.demo.panes.is_lifted());
    start(&mut t.demo, Status::Running);
    t.rest();
    assert!(t.demo.panes.rect(View::Registers.id()).is_some(), "found again where it was");
}

/// Here the window is drawn inside of the main one, which is what egui does without a system to ask.
#[test]
fn a_picture_of_a_window_of_its_own() {
    let mut h = debugging();
    act(&mut h, Action::Reveal(View::Disassembly));
    does(&mut h, Do::Out);
    shot(&mut h, "window");
    assert_eq!(h.state().panes.layout().windows.len(), 1);
}
