//! The marks in the grid that show where structures begin and end. PNGs in `shots/know-bounds-*.png`.
mod window;
use eframe::egui::CursorIcon;
use hexed::core::buffer::Buffer;
use hexed::ui::settings::Names;
use window::*;

fn whoami() -> H {
    let root = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    let mut h = app(Panel::Structure, Buffer::open(format!("{root}\\System32\\whoami.exe").as_ref()).unwrap());
    // Room beside the rows.
    h.state_mut().panes.edit(|l| l.close(View::Inspector.id()) | l.close(View::Disassembly.id()));
    settle(&mut h, 20);
    h
}

/// The other way round the second time.
fn on(h: &mut H) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::ToggleStructures);
    settle(h, 20);
}

fn beside(h: &mut H) {
    h.state_mut().settings.structure_names = Names::Beside;
    on(h);
}

fn find(h: &H, what: &str) -> Mark {
    doc(h).know.marks.all().iter().find(|m| m.name == what).unwrap_or_else(|| panic!("no {what}")).clone()
}

fn mark(range: std::ops::Range<u64>, ty: &str, name: &str, origin: Origin, confidence: f32) -> Mark {
    Mark { range, ty: Type::Named(ty.into()), name: name.into(), origin, confidence, why: String::new() }
}

/// Scroll without moving the cursor, as the wheel does.
fn scroll(h: &mut H, to: u64) {
    let v = &mut doc_mut(h).view;
    (v.target, v.scroll) = ((to / v.cols) as f64, (to / v.cols) as f64);
    settle(h, 4);
}

fn picture(h: &mut H) -> Vec<u8> {
    h.render().unwrap().into_raw()
}

#[test]
fn names_beside_a_real_program() {
    let mut h = whoami();
    assert!(!h.state().settings.structures);
    let (off, at) = (picture(&mut h), doc(&h).view.scroll);
    beside(&mut h);
    assert!(h.state().settings.structures);
    shot(&mut h, "bounds-headers");
    assert_ne!(off, picture(&mut h));
    assert_eq!(doc(&h).view.scroll, at);
    // A name selects what it names.
    let nt = find(&h, "NT headers");
    let r = h.get_by_label("Select NT headers").rect();
    h.hover_at(r.center());
    settle(&mut h, 40);
    shot(&mut h, "bounds-hover");
    click_at(&mut h, r.center(), PointerButton::Primary);
    let d = doc(&h);
    assert_eq!(d.view.selection(d.len()), Some(nt.range.clone()));
    h.key_press(Key::Escape);
    // Long tables, small ones, names.
    let table = doc(&h).know.marks.all().iter().find(|m| read_name(m).starts_with("RUNTIME_FUNCTION[")).unwrap().range.clone();
    scroll(&mut h, table.start.saturating_sub(64));
    shot(&mut h, "bounds-table");
    scroll(&mut h, table.start + 0x200);
    shot(&mut h, "bounds-inside");
    // The heading says what the view is in the middle of, and leads to its beginning.
    let head = h.get_by_label("Back to the start of Function table").rect();
    // A hand there, although the row it is in moves the pane.
    let mut icon = |p: Pos2| {
        h.event(Event::PointerMoved(p));
        h.run_steps(3);
        h.output().platform_output.cursor_icon
    };
    assert_eq!(icon(head.center()), CursorIcon::PointingHand);
    assert_eq!(icon(head.right_center() + vec2(150.0, 0.0)), CursorIcon::Grab);
    click_at(&mut h, head.center(), PointerButton::Primary);
    assert_eq!(doc(&h).view.cursor, table.start);
    let unwind = doc(&h).know.marks.all().iter().find(|m| read_name(m) == "UNWIND_INFO").unwrap().range.start;
    scroll(&mut h, unwind + 0x100);
    shot(&mut h, "bounds-dense");
    let names = doc(&h).know.marks.all().iter().find(|m| read_name(m) == "IMAGE_IMPORT_BY_NAME").unwrap().range.start;
    scroll(&mut h, names.saturating_sub(0x80));
    shot(&mut h, "bounds-names");
    // And off again, without a trace.
    let top = at as u64 * doc(&h).view.cols;
    scroll(&mut h, top);
    on(&mut h);
    settle(&mut h, 30);
    assert_eq!(h.query_all_by_label_contains("Select ").count(), 0);
}

fn read_name(m: &Mark) -> String {
    hexed::re::types::read::name(&m.ty)
}

/// Yours, certain, guessed; nested, adjacent and shorter than a row; and what follows a change at once.
#[test]
fn all_kinds_at_once() {
    kinds(Names::Inside);
    kinds(Names::Beside);
}

fn kinds(names: Names) {
    let mut h = app(Panel::Structure, Buffer::from_vec((0..8192u32).map(|i| (i.wrapping_mul(2654435761) >> 22) as u8).collect()));
    h.state_mut().panes.edit(|l| l.close(View::Inspector.id()) | l.close(View::Disassembly.id()));
    let marks = vec![
        mark(0x10..0x78, "Outer", "g_state", Origin::User, 1.0),
        mark(0x18..0x50, "Inner", "", Origin::Known, 1.0),
        mark(0x20..0x30, "Deep", "", Origin::Known, 1.0),
        mark(0x24..0x28, "Deeper", "", Origin::Known, 1.0),
        mark(0x78..0x80, "Small", "", Origin::Guess, 0.9),
        mark(0x80..0x90, "GUID", "", Origin::Guess, 0.93),
        mark(0x90..0xA0, "GUID", "", Origin::Guess, 0.93),
        mark(0xA0..0xA1, "Byte", "one byte", Origin::User, 1.0),
        mark(0x100..0x1000, "Large", "Large one", Origin::Known, 1.0),
        mark(0x1000..0x2000, "Last", "", Origin::Guess, 0.8),
    ];
    learn(&mut h, |k| k.marks = Marks::new(marks));
    h.state_mut().settings.structure_names = names;
    on(&mut h);
    shot(&mut h, &format!("bounds-kinds-{names:?}"));
    for l in ["Select g_state", "Select one byte", "Select Large one"] {
        h.get_by_label(l);
    }
    scroll(&mut h, 0x800);
    shot(&mut h, "bounds-middle");
    h.get_by_label("Back to the start of Large one");
    // Up to the very end of the file.
    scroll(&mut h, 0x2000);
    settle(&mut h, 30);
    shot(&mut h, "bounds-end");
    learn(&mut h, |k| k.marks = Marks::default());
    assert_eq!(h.query_all_by_label_contains("Back to the start of").count(), 0);
}

/// As the window is when nothing was moved.
#[test]
fn the_usual_views() {
    let root = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    let mut h = app(Panel::Structure, Buffer::open(format!("{root}\\System32\\whoami.exe").as_ref()).unwrap());
    on(&mut h);
    shot(&mut h, "bounds-usual");
    // Not even room for names, but the heading still says where one is.
    scroll(&mut h, 0x15200);
    h.get_by_label("Back to the start of Function table");
    shot(&mut h, "bounds-usual-inside");
    // On a screen of the size most have.
    h.set_size(vec2(1920.0, 1040.0));
    settle(&mut h, 40);
    shot(&mut h, "bounds-usual-large");
}

/// Without room beside the rows, in any number of columns, with nothing in the file.
#[test]
fn small_and_empty() {
    let mut h = whoami();
    on(&mut h);
    for (columns, font) in [(8, 9.0), (32, 24.0), (0, 9.0), (24, 13.5)] {
        (h.state_mut().settings.columns, h.state_mut().settings.font_size) = (columns, font);
        settle(&mut h, 30);
        for at in [0, 0x1F3, 0x10C08] {
            scroll(&mut h, at);
        }
        shot(&mut h, &format!("bounds-columns-{columns}"));
    }
    let mut h = app(Panel::Structure, Buffer::from_vec(vec![]));
    on(&mut h);
    // A window can be as small as this.
    let mut h = blank([620.0, 420.0]);
    h.state_mut().add(Buffer::from_vec((0..4096u32).map(|i| i as u8).collect()));
    settle(&mut h, 20);
    on(&mut h);
}

/// It rests when nobody does anything, and costs little while scrolling through the densest of it.
#[test]
fn it_is_cheap() {
    let mut h = app(Panel::Structure, Buffer::from_vec(vec![7; 1 << 20]));
    h.state_mut().panes.edit(|l| l.close(View::Inspector.id()) | l.close(View::Disassembly.id()));
    learn(&mut h, |k| k.marks = Marks::new((0..1 << 17).map(|i| mark(i * 8..i * 8 + 8, "Eight", "", Origin::Guess, 0.9)).collect()));
    let time = |h: &mut H| {
        let mut all: Vec<Duration> = (0..60)
            .map(|i| {
                let v = &mut doc_mut(h).view;
                (v.target, v.scroll) = (100.0 + i as f64 * 3.0, 100.0 + i as f64 * 3.0);
                let t = Instant::now();
                h.step();
                t.elapsed()
            })
            .collect();
        all.sort();
        all[all.len() / 2]
    };
    let off = time(&mut h);
    on(&mut h);
    let with = time(&mut h);
    println!("a frame: {off:?} without, {with:?} with 8 bytes each");
    assert!(with < off + Duration::from_millis(12), "{off:?} {with:?}");
    settle(&mut h, 60);
    let soon = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(soon > Duration::from_millis(300), "{soon:?}");
}

/// The names stand among the bytes, which make room for them.
#[test]
fn names_inside_a_real_program() {
    let mut h = whoami();
    on(&mut h);
    shot(&mut h, "bounds-in-headers");
    let nt = find(&h, "NT headers");
    let r = h.get_by_label("Select NT headers").rect();
    click_at(&mut h, r.center(), PointerButton::Primary);
    let d = doc(&h);
    assert_eq!(d.view.selection(d.len()), Some(nt.range.clone()));
    shot(&mut h, "bounds-in-selected");
    let r = h.get_by_label("Go to the start of NT headers").rect();
    click_at(&mut h, r.center(), PointerButton::Primary);
    assert_eq!((doc(&h).view.cursor, doc(&h).view.anchor), (nt.range.start, None));
    for (name, at) in [("table", 0x14FC0), ("inside", 0x15200), ("unwind", 0x11F00), ("imports", 0x12F00), ("addresses", 0x10A80)] {
        scroll(&mut h, at);
        shot(&mut h, &format!("bounds-in-{name}"));
    }
    // Two files next to each other keep their rows together.
    let ctx = h.ctx.clone();
    let root = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    h.state_mut().add(Buffer::open(format!("{root}\\System32\\where.exe").as_ref()).unwrap());
    settle(&mut h, 20);
    h.state_mut().act(&ctx, Action::CompareWith(0));
    settle(&mut h, 40);
    shot(&mut h, "bounds-in-compare");
}

fn striped() -> H {
    let mut h = app(Panel::Structure, Buffer::from_vec((0..0x4000u32).map(|i| (i >> 4) as u8).collect()));
    learn(&mut h, |k| k.marks = Marks::new((0..0x40).map(|i| mark(0x2000 + i * 0x28..0x2000 + i * 0x28 + 0x24, "Entry", &format!("Entry {i}"), Origin::Known, 1.0)).collect()));
    on(&mut h);
    h
}

/// Which row a click, the keys and the end of the file lead to.
#[test]
fn everything_still_hits_its_byte() {
    let mut h = striped();
    // The very bytes that names stand between, by where they are drawn.
    scroll(&mut h, 0x2000);
    let label = |h: &H, i: u32| h.get_by_label(&format!("Select Entry {i}")).rect();
    for i in 0..8u64 {
        let r = label(&h, i as u32);
        // The byte is right below its flag.
        click_at(&mut h, pos2(r.left() - 2.0, r.center().y + 20.0), PointerButton::Primary);
        assert_eq!(doc(&h).view.cursor, 0x2000 + i * 0x28, "entry {i}");
        assert_eq!(doc(&h).view.anchor, None);
        scroll(&mut h, 0x2000);
    }
    // The caret stays in view on every way through.
    let grid = h.get_by_label("Hex view").rect();
    doc_mut(&mut h).view.move_to(0x1F00, false, 0x4000);
    settle(&mut h, 20);
    let seen = |h: &H, what: &str| {
        let v = &doc(h).view;
        let row = (v.cursor / v.cols) as f64;
        assert!(row >= v.scroll - 0.01 && row <= v.scroll + v.rows_visible - 0.99, "{what}: {row} is not in {} + {}", v.scroll, v.rows_visible);
    };
    h.get_by_label("Hex view").focus();
    for (key, times) in [(Key::ArrowDown, 70), (Key::ArrowUp, 60), (Key::PageDown, 9), (Key::PageUp, 7)] {
        for i in 0..times {
            h.key_press(key);
            settle(&mut h, 40);
            seen(&h, &format!("{key:?} {i}"));
        }
    }
    for at in [0x2390, 0x2010, 0x2800, 0x100, 0x2A00, 0x3FFF, 0x2400] {
        go(&mut h, at..at + 1);
        seen(&h, &format!("{at:X}"));
    }
    // Dragging selects what it passes.
    scroll(&mut h, 0x2000);
    let (a, b) = (label(&h, 1), label(&h, 6));
    h.hover_at(pos2(a.left() - 2.0, a.center().y + 20.0));
    h.step();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(button(pos2(a.left() - 2.0, a.center().y + 20.0), true));
    for i in 0..=20 {
        h.hover_at(pos2(a.left() - 2.0, a.center().y + 20.0).lerp(pos2(b.left() - 2.0, b.center().y + 20.0), i as f32 / 20.0));
        h.step();
    }
    h.event(button(pos2(b.left() - 2.0, b.center().y + 20.0), false));
    settle(&mut h, 10);
    assert_eq!(doc(&h).view.selection(0x4000), Some(0x2028..0x20F1));
    shot(&mut h, "bounds-in-drag");
    // To the end with the wheel, and there it rests.
    h.hover_at(grid.center());
    for _ in 0..60 {
        h.event(Event::MouseWheel { source: egui::MouseWheelSource::Wheel, unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -60.0), phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE });
        h.step();
    }
    settle(&mut h, 60);
    let v = &doc(&h).view;
    assert_eq!(v.scroll, v.max_scroll(0x4000));
}

/// Back and forth between both, from the palette's commands.
#[test]
fn names_change_places() {
    let mut h = striped();
    let ctx = h.ctx.clone();
    let now = |h: &mut H, cmd| {
        h.state_mut().run(&ctx, cmd);
        settle(h, 20);
        h.state().settings.marked()
    };
    assert_eq!(now(&mut h, Cmd::StructureNames), Some(Names::Beside));
    assert_eq!(now(&mut h, Cmd::ToggleStructures), None);
    assert_eq!(now(&mut h, Cmd::ToggleStructures), Some(Names::Beside));
    assert_eq!(now(&mut h, Cmd::StructureNames), Some(Names::Inside));
    assert_eq!(now(&mut h, Cmd::ToggleStructures), None);
    // When it is off, asking for the names switches it on.
    assert_eq!(now(&mut h, Cmd::StructureNames), Some(Names::Inside));
    hexed::ui::dialogs::turn_to(&h.ctx, hexed::ui::dialogs::Part::Bytes);
    now(&mut h, Cmd::Preferences);
    shot(&mut h, "bounds-preferences");
}

/// The trail lies above the heading, and both can be read.
#[test]
fn a_trail_and_the_heading() {
    let root = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    let mut h = app(Panel::Structure, Buffer::open(format!("{root}\\System32\\whoami.exe").as_ref()).unwrap());
    on(&mut h);
    let ctx = h.ctx.clone();
    // From the header to the directory, and on to the table of functions.
    h.state_mut().act(&ctx, Action::Goto(0x3C));
    settle(&mut h, 20);
    h.state_mut().act(&ctx, Action::Trail(hexed::ui::trail::Hop::Into(0x3C)));
    settle(&mut h, 30);
    let table = doc(&h).know.marks.all().iter().find(|m| read_name(m).starts_with("RUNTIME_FUNCTION[")).unwrap().range.clone();
    let nt = doc(&h).view.cursor;
    let entry = nt + 24 + 112 + 3 * 8;
    h.state_mut().act(&ctx, Action::Trail(hexed::ui::trail::Hop::Into(entry)));
    settle(&mut h, 30);
    assert_eq!(doc(&h).view.cursor, table.start);
    scroll(&mut h, table.start + 0x100);
    let head = h.get_by_label("Back to the start of Function table").rect();
    let strip = h.get_by_label("Watch this trail").rect();
    assert!(!head.intersects(strip), "{head:?} {strip:?}");
    shot(&mut h, "bounds-trail");
}
