//! Drives the real app headlessly and writes PNGs to `shots/` for review.
mod window;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Rect, Shape, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::buffer::Buffer,
    ui::{
        App,
        commands::{Cmd, Hands},
        doc::{Action, Bookmark, Pane},
        panes::View,
        theme::LINK,
    },
};

type H = Harness<'static, App>;

fn blank(size: [f32; 2]) -> H {
    Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
        .allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc))
}

fn app(size: [f32; 2]) -> H {
    let mut h = blank(size);
    h.state_mut().add(Buffer::open(&std::env::current_exe().unwrap()).unwrap());
    settle(&mut h, 40);
    h
}

fn bytes(data: &[u8]) -> H {
    let mut h = blank([1500.0, 700.0]);
    h.state_mut().add(Buffer::from_vec(data.to_vec()));
    settle(&mut h, 30);
    h
}

/// Step frames, then keep going until background work is done, however busy the machine is.
fn settle(h: &mut H, frames: usize) {
    for _ in 0..frames {
        h.step();
    }
    let start = std::time::Instant::now();
    while h.state().busy() {
        assert!(start.elapsed().as_secs() < 60, "background work never finished");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    h.step();
}

fn shot(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    h.render().expect("render").save(format!("shots/{name}.png")).unwrap();
}

fn run(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    settle(h, 4);
}

fn content(h: &H) -> Vec<u8> {
    h.state().doc().unwrap().buffer.view().all().into_owned()
}

fn cursor(h: &H) -> u64 {
    h.state().doc().unwrap().view.cursor
}

#[test]
fn main_view() {
    let mut h = app([1440.0, 900.0]);
    shot(&mut h, "main");
    let entry = h.state().doc().unwrap().image.as_ref().unwrap().resolve("entry").unwrap();
    let d = h.state_mut().doc_mut().unwrap();
    let len = d.len();
    d.view.jump(entry..entry + 1, false, len, 0.0);
    d.view.anchor = Some(entry + 5);
    d.view.cursor = entry + 60;
    d.bookmarks.push(Bookmark { start: entry + 80, end: entry + 100, name: "check licence".into() });
    d.write(entry + 110, &[0x90; 6], false, 0.0);
    settle(&mut h, 60);
    shot(&mut h, "selection");
}

#[test]
fn welcome() {
    let mut h = blank([1200.0, 760.0]);
    settle(&mut h, 60);
    assert!(h.query_by_label("Open a running program").is_some());
    assert!(h.query_by_label_contains("Change: ").is_some());
    shot(&mut h, "welcome-first");
    h.state_mut().settings.recent = vec!["C:/samples/crackme.exe".into(), "C:/Windows/System32/a-very-long-folder-name/that/goes/on/kernel32.dll".into()];
    settle(&mut h, 20);
    h.hover_at(pos2(930.0, 560.0));
    settle(&mut h, 60);
    assert!(h.query_by_label_contains("Change: ").is_none(), "what was open before is of more use");
    shot(&mut h, "welcome");
}

/// Classes and the assistant are in no arrangement at first, so the rail leads to them and away again.
#[test]
fn the_rail_leads_to_classes_and_the_assistant() {
    let mut h = app([1200.0, 760.0]);
    let open = |h: &H| [View::Structure, View::Classes, View::Assistant].map(|v| h.state().panes.is_open(v));
    let press = |h: &mut H, label: &str| {
        // The panes have titles and menus of the same name. The rail is at the left edge.
        let r = h.get_all_by_label(label).map(|n| n.rect()).find(|r| r.right() < 60.0).unwrap();
        h.hover_at(r.center());
        h.step();
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: r.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        settle(h, 40);
    };
    assert_eq!(open(&h), [true, false, false]);
    press(&mut h, "Classes");
    assert_eq!(open(&h), [true, true, false]);
    shot(&mut h, "rail");
    // It slid out over the bytes here, and does not come back by the same click that sends it away.
    press(&mut h, "Classes");
    assert_eq!(open(&h), [true, false, false]);
    press(&mut h, "Assistant");
    assert_eq!(open(&h), [true, false, true]);
    shot(&mut h, "rail-assistant");
    press(&mut h, "Assistant");
    assert_eq!(open(&h), [true, false, false]);
    // With room for all of it they have places of their own.
    h.set_size(vec2(2000.0, 900.0));
    settle(&mut h, 30);
    for name in ["Classes", "Assistant"] {
        let before = open(&h);
        press(&mut h, name);
        assert_ne!(open(&h), before, "{name}");
        press(&mut h, name);
        assert_eq!(open(&h), before, "{name}");
    }
    shot(&mut h, "rail-wide");
    // In the lowest window nothing lies on something else.
    h.set_size(vec2(760.0, 480.0));
    settle(&mut h, 30);
    shot(&mut h, "rail-low");
    let mut all: Vec<_> = ["Structure", "Symbols", "Strings", "Search", "Marks", "Types", "Statistics", "Classes", "Assistant", "Keyboard shortcuts", "Preferences"]
        .iter()
        .map(|l| h.get_all_by_label(l).map(|n| n.rect()).find(|r| r.right() < 60.0).unwrap())
        .collect();
    all.sort_by(|a, b| a.top().total_cmp(&b.top()));
    assert!(all.windows(2).all(|w| w[0].bottom() <= w[1].top() + 0.5), "{all:?}");
}

#[test]
fn compare_two_files() {
    let mut h = app([1500.0, 800.0]);
    let mut other = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    for i in [0x48, 0x49, 0x4A, 0x90, 0x1F3, 0x9000] {
        other[i] ^= 0x55;
    }
    h.state_mut().add(Buffer::from_vec(other));
    // Without waiting for the analysis of both files: the message would be gone again by then.
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Compare);
    let start = std::time::Instant::now();
    while !h.state().messages().iter().any(|m| m.starts_with("4 differences")) {
        assert!(start.elapsed().as_secs() < 60, "{:?}", h.state().messages());
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    settle(&mut h, 60);
    shot(&mut h, "compare");
    assert_eq!(h.query_all_by_label("Counted from: offset").count(), 2, "each side has its own heading");
    run(&mut h, Cmd::NextDiff);
    assert_eq!(cursor(&h), 0x48);
    run(&mut h, Cmd::NextDiff);
    run(&mut h, Cmd::NextDiff);
    run(&mut h, Cmd::NextDiff);
    assert_eq!(cursor(&h), 0x9000);
    assert!(h.state().docs.iter().all(|d| d.view.cursor == 0x9000));
    run(&mut h, Cmd::EndCompare);
}

#[test]
fn narrow_window() {
    let mut h = app([800.0, 520.0]);
    shot(&mut h, "narrow");
    // There is no room beside the bytes, so the inspector comes over them when it is asked for.
    let out = |h: &H| h.state().panes.is_out(View::Inspector);
    assert!(!out(&h));
    run(&mut h, Cmd::ToggleRight);
    settle(&mut h, 30);
    assert!(out(&h));
    shot(&mut h, "narrow-inspector");
    run(&mut h, Cmd::ToggleRight);
    settle(&mut h, 30);
    assert!(!out(&h));
}

/// Each text drawn below `top`, and where.
fn texts(h: &H, top: f32) -> Vec<(String, Rect)> {
    fn walk(s: &Shape, clip: Rect, top: f32, out: &mut Vec<(String, Rect)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, top, out)),
            Shape::Text(t) => {
                let r = t.visual_bounding_rect().intersect(clip);
                if r.is_positive() && r.top() >= top {
                    out.push((t.galley.text().to_string(), r));
                }
            }
            _ => {}
        }
    }
    let mut out = vec![];
    for s in &h.output().shapes {
        walk(&s.shape, s.clip_rect, top, &mut out);
    }
    out.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    out
}

#[test]
fn nothing_in_the_status_bar_touches() {
    for width in [560.0, 640.0, 800.0, 1200.0] {
        let mut h = app([width, 520.0]);
        let ctx = h.ctx.clone();
        let entry = h.state().doc().unwrap().image.as_ref().unwrap().resolve("entry").unwrap();
        h.state_mut().act(&ctx, Action::Select(entry..entry + 0x1234));
        settle(&mut h, 60);
        shot(&mut h, &format!("status-{width}"));
        let bar = texts(&h, 520.0 - 26.0);
        assert!(bar.iter().any(|t| t.0 == "4,660 bytes selected (0x1234)"), "{width}: {bar:?}");
        assert!(bar.iter().any(|t| t.0 == "Overwrite"), "{width}: {bar:?}");
        for w in bar.windows(2) {
            assert!(w[1].1.left() - w[0].1.right() >= 4.0, "{width}: {w:?}");
        }
        // So few are the same in both.
        h.state_mut().act(&ctx, Action::Select(entry..entry + 9));
        settle(&mut h, 20);
        assert!(texts(&h, 520.0 - 26.0).iter().any(|t| t.0 == "9 bytes selected"), "{width}");
    }
}

#[test]
fn what_the_tab_key_reaches_is_seen() {
    let mut h = blank([900.0, 600.0]);
    settle(&mut h, 60);
    let ring = |h: &H| h.output().shapes.iter().filter(|s| matches!(&s.shape, Shape::Rect(r) if [(1.5, LINK()), (1.0, LINK())].contains(&(r.stroke.width, r.stroke.color)))).count();
    assert_eq!(ring(&h), 0);
    let mut seen = 0;
    for _ in 0..8 {
        h.key_press(Key::Tab);
        settle(&mut h, 4);
        seen += ring(&h);
        if seen == 3 {
            shot(&mut h, "tab-focus");
        }
    }
    assert_eq!(seen, 8, "one at each step");
}

#[test]
fn keyboard_edits_and_undo() {
    let mut h = bytes(&[0u8; 64]);
    for c in ["d", "e", "a", "d"] {
        h.event(Event::Text(c.into()));
        h.step();
    }
    assert_eq!(content(&h)[..3], [0xDE, 0xAD, 0]);
    assert!(h.state().doc().unwrap().buffer.dirty());
    settle(&mut h, 3);
    shot(&mut h, "typing");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    h.step();
    assert_eq!(content(&h)[..3], [0xDE, 0, 0]);
    h.key_press(Key::ArrowDown);
    h.step();
    assert_eq!(cursor(&h), 17);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    h.step();
    assert_eq!(h.state().doc().unwrap().selected(), 17..19);
    h.key_press(Key::Tab);
    h.step();
    assert_eq!(h.state().doc().unwrap().view.pane, Pane::Text);
    h.event(Event::Text("Hi".into()));
    h.step();
    assert_eq!(content(&h)[17..20], *b"Hi\0");
}

#[test]
fn mouse_selects_by_dragging() {
    let mut h = bytes(&[7u8; 400]);
    let grid = h.get_by_label("Hex view").rect();
    let (a, b) = (grid.min + vec2(170.0, 45.0), grid.min + vec2(250.0, 90.0));
    h.hover_at(a);
    h.step();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(button(a, true));
    h.step();
    let start = cursor(&h);
    h.hover_at(b);
    h.step();
    h.step();
    h.event(button(b, false));
    h.step();
    let s = h.state().doc().unwrap().selected();
    assert!(s.start == start && s.end > start + 16, "{s:?}");
}

#[test]
fn closing_unsaved_work_asks_first() {
    let mut h = bytes(&[1, 2, 3]);
    h.event(Event::Text("ff".into()));
    h.step();
    run(&mut h, Cmd::Close);
    assert!(h.state().dialog.is_some() && h.state().docs.len() == 1);
}

#[test]
fn saving_backs_up_and_writes() {
    let dir = std::env::temp_dir().join(format!("hexed-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("t.bin");
    std::fs::write(&f, [1, 2, 3]).unwrap();
    let mut h = blank([900.0, 600.0]);
    h.state_mut().add(Buffer::open(&f).unwrap());
    settle(&mut h, 10);
    h.event(Event::Text("ff".into()));
    h.step();
    run(&mut h, Cmd::Save);
    assert_eq!(std::fs::read(&f).unwrap(), [0xFF, 2, 3]);
    assert_eq!(std::fs::read(dir.join("t.bin.bak")).unwrap(), [1, 2, 3]);
    assert!(!h.state().doc().unwrap().buffer.dirty());
    assert_eq!(h.state().messages(), ["Saved t.bin"]);
    shot(&mut h, "saved");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn context_menu_opens_and_acts() {
    let mut h = app([1300.0, 860.0]);
    let at = h.get_by_label("Hex view").rect().min + vec2(300.0, 200.0);
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    settle(&mut h, 15);
    shot(&mut h, "context");
    h.get_by_label("Add bookmark").click();
    settle(&mut h, 6);
    assert_eq!(h.state().doc().unwrap().bookmarks.len(), 1);
}

#[test]
fn empty_file_can_be_typed_into() {
    let mut h = bytes(&[]);
    shot(&mut h, "empty");
    h.event(Event::Text("4d5a".into()));
    h.step();
    assert_eq!(content(&h), b"MZ");
}

/// Nothing moves, so nothing should be drawn: this is what keeps the app quiet on battery.
#[test]
fn goes_idle() {
    let mut h = app([1440.0, 900.0]);
    settle(&mut h, 120);
    let mut causes = vec![];
    for _ in 0..30 {
        h.step();
        let wait = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
        if wait < std::time::Duration::from_millis(200) {
            causes.push(format!("{wait:?} {:?}", h.ctx.repaint_causes()));
        }
    }
    assert!(causes.is_empty(), "{} of 30 frames asked for another: {}", causes.len(), causes[0]);
}

#[test]
fn keys_typed_while_the_palette_opens_never_edit() {
    let mut h = bytes(&[0u8; 64]);
    for same_frame in [true, false] {
        h.key_press_modifiers(Modifiers::COMMAND, Key::P);
        if !same_frame {
            h.step();
        }
        h.event(Event::Text("a".into()));
        settle(&mut h, 12);
        assert!(h.state().palette.open);
        assert!(!h.state().doc().unwrap().buffer.dirty(), "same frame: {same_frame}");
        h.key_press(Key::Escape);
        settle(&mut h, 12);
        assert!(!h.state().palette.open);
    }
}

/// `test eax, eax; je +5; call; ret` as raw x64 bytes.
const CODE: [u8; 10] = [0x85, 0xC0, 0x74, 0x05, 0xE8, 1, 0, 0, 0, 0xC3];

fn code() -> H {
    let mut h = bytes(&CODE);
    h.state_mut().doc_mut().unwrap().disasm.arch = Some(hexed::re::image::Arch::X64);
    go(&mut h, 2..3);
    h
}

fn go(h: &mut H, r: std::ops::Range<u64>) {
    let d = h.state_mut().doc_mut().unwrap();
    let len = d.len();
    d.view.jump(r.clone(), r.end - r.start > 1, len, 0.0);
    settle(h, 10);
}

#[test]
fn branches_are_patched_and_reverted() {
    let mut h = code();
    run(&mut h, Cmd::InvertBranch);
    assert_eq!(content(&h)[2..4], [0x75, 5]);
    run(&mut h, Cmd::ForceBranch);
    assert_eq!(content(&h)[2..4], [0xEB, 5]);
    go(&mut h, 2..4);
    run(&mut h, Cmd::Revert);
    assert_eq!(content(&h), CODE);
    go(&mut h, 4..5);
    run(&mut h, Cmd::Nop);
    assert_eq!(content(&h)[4..], [0x90, 0x90, 0x90, 0x90, 0x90, 0xC3]);
    run(&mut h, Cmd::Undo);
    assert_eq!(content(&h), CODE);
    // Not a branch: say so, change nothing.
    run(&mut h, Cmd::InvertBranch);
    assert_eq!(content(&h), CODE);
    assert!(h.state().messages().contains(&"There is no conditional branch here"));
}

#[test]
fn follow_goes_to_the_branch_target_and_back() {
    let mut h = code();
    h.key_press(Key::Enter);
    settle(&mut h, 4);
    assert_eq!(cursor(&h), 9);
    run(&mut h, Cmd::Back);
    assert_eq!(cursor(&h), 2);
}

#[test]
fn find_from_the_keyboard() {
    let mut h = bytes(b"....needle....needle....");
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    settle(&mut h, 20);
    let search = &mut h.state_mut().doc_mut().unwrap().search;
    search.mode = hexed::core::search::Mode::Text;
    h.event(Event::Text("needle".into()));
    settle(&mut h, 30);
    assert_eq!(h.state().doc().unwrap().search.matches.len(), 2);
    assert!(!h.state().doc().unwrap().buffer.dirty());
    run(&mut h, Cmd::FindNext);
    let first = h.state().doc().unwrap().selected();
    run(&mut h, Cmd::FindNext);
    let second = h.state().doc().unwrap().selected();
    assert!(first != second && [&first, &second].into_iter().all(|r| *r == (4..10) || *r == (14..20)), "{first:?} {second:?}");
}

#[test]
fn unsaved_tab_can_be_kept_or_discarded() {
    let mut h = bytes(&[1, 2, 3]);
    h.event(Event::Text("ff".into()));
    h.step();
    run(&mut h, Cmd::Close);
    settle(&mut h, 20);
    h.key_press(Key::Escape);
    settle(&mut h, 20);
    assert!(h.state().dialog.is_none() && h.state().docs.len() == 1);
    run(&mut h, Cmd::Close);
    settle(&mut h, 20);
    h.get_by_label("Discard changes").click();
    settle(&mut h, 20);
    assert!(h.state().docs.is_empty());
}

#[test]
fn the_window_has_its_icon() {
    let icon = hexed::ui::chrome::window_icon();
    assert_eq!((icon.width, icon.height, icon.rgba.len()), (128, 128, 128 * 128 * 4));
}

#[test]
fn keys_can_be_those_of_x64dbg() {
    let mut h = app([1200.0, 900.0]);
    run(&mut h, Cmd::Preferences);
    settle(&mut h, 20);
    shot(&mut h, "preferences");
    h.get_by_label("Bytes and code").click();
    settle(&mut h, 20);
    h.get_by_label("x64dbg").click();
    settle(&mut h, 4);
    assert_eq!(h.state().settings.hands, Hands::X64dbg);
    h.key_press(Key::Escape);
    settle(&mut h, 20);
    run(&mut h, Cmd::Shortcuts);
    settle(&mut h, 20);
    shot(&mut h, "shortcuts-x64dbg");
    assert!(h.query_by_label_contains("x64dbg").is_some(), "the sheet says whose keys these are");
    h.key_press(Key::Escape);
    settle(&mut h, 20);
    // F2 sets a breakpoint there, and F6 is what F2 is here.
    let entry = h.state().doc().unwrap().image.as_ref().unwrap().resolve("entry").unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Goto(entry));
    settle(&mut h, 4);
    h.key_press(Key::F2);
    settle(&mut h, 4);
    assert_eq!(h.state().debug.breakpoints.len(), 1);
    h.state_mut().settings.hands = Hands::Hexed;
    settle(&mut h, 2);
    h.key_press(Key::F9);
    settle(&mut h, 4);
    assert!(h.state().debug.breakpoints.is_empty());
}

/// The type palette, and the dialogs about names.
mod names {
    use crate::window::*;

    #[test]
    fn a_type_is_chosen_from_the_keyboard() {
        let (mut h, nt) = exe(Panel::Template);
        go(&mut h, nt..nt + 1);
        h.key_press_modifiers(Modifiers::COMMAND, Key::K);
        settle(&mut h, 14);
        assert!(h.state().palette.open);
        shot(&mut h, "palette-types");
        typed(&mut h, "unicstr");
        shot(&mut h, "palette-types-query");
        press(&mut h, Key::Enter);
        assert!(!h.state().palette.open);
        let d = doc(&h);
        assert_eq!(d.project.types.get(&nt).map(|t| &*t.0), Some("UNICODE_STRING"));
        let m = d.know.marks.at(nt);
        assert!(m.iter().any(|m| m.origin == Origin::User && m.ty == named("UNICODE_STRING")), "{m:?}");
        // The panel shows it, and it can be taken back.
        h.get_by_label("UNICODE_STRING");
        h.get_by_label("Buffer");
        shot(&mut h, "panel-yours");
        click(&mut h, "Remove");
        assert!(doc(&h).project.types.is_empty());
    }

    #[test]
    fn a_selection_of_several_becomes_an_array_and_expressions_are_types() {
        let mut h = app(Panel::Template, Buffer::from_vec((0..=255).cycle().take(4096).collect()));
        learn(&mut h, |k| k.types = Types { libs: vec![Arc::new(lib())] });
        go(&mut h, 0x40..0x40 + 48);
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::Palette);
        settle(&mut h, 12);
        typed(&mut h, "#LIST_EN");
        press(&mut h, Key::Enter);
        assert_eq!(doc(&h).project.types[&0x40].0, "LIST_ENTRY[3]");
        go(&mut h, 0x200..0x201);
        h.state_mut().run(&ctx, Cmd::InterpretAs);
        settle(&mut h, 12);
        typed(&mut h, "LIST_ENTRY *");
        shot(&mut h, "palette-types-expression");
        press(&mut h, Key::Enter);
        assert_eq!(doc(&h).project.types[&0x200].0, "LIST_ENTRY *");
        assert!(!doc(&h).buffer.dirty(), "typing a name must never reach the file");
    }

    #[test]
    fn guesses_come_first_in_the_palette() {
        let mut h = app(Panel::Template, Buffer::from_vec(vec![0; 4096]));
        go(&mut h, 0x108..0x109);
        guess(&mut h, vec![mark(0x100, 16, named("LIST_ENTRY"), "", Origin::Guess, 0.7, "both pointers lead back here")]);
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::InterpretAs);
        settle(&mut h, 12);
        shot(&mut h, "palette-guess");
        press(&mut h, Key::Enter);
        // A guess knows where it starts, which is not where the cursor is.
        assert_eq!(doc(&h).project.types.get(&0x100).map(|t| &*t.0), Some("LIST_ENTRY"));
    }

    #[test]
    fn a_name_already_in_use_is_pointed_out() {
        let (mut h, _) = exe(Panel::Symbols);
        let (va, _) = entry(&h);
        let img = doc(&h).image.clone().unwrap();
        let other = img.symbols.iter().find(|s| s.va != 0 && s.va != va).unwrap();
        h.state_mut().dialog = Some(Dialog::Rename { va, text: String::new() });
        settle(&mut h, 20);
        h.get_by_label("Leave it empty for the automatic name");
        typed(&mut h, &other.name);
        h.get_by_label_contains(&format!("Also the name of {:X}", other.va));
        shot(&mut h, "dialog-rename-taken");
        press(&mut h, Key::Escape);
        assert!(h.state().dialog.is_none() && doc(&h).project.names.is_empty());
    }

    #[test]
    fn the_download_dialog_says_what_is_sent() {
        let (mut h, _) = exe(Panel::Symbols);
        learn(&mut h, |k| k.debug = DebugState::Missing(pdb()));
        click(&mut h, "Download");
        settle(&mut h, 20);
        let server = h.state().settings.symbol_server.clone();
        for l in ["Name: sample.pdb".to_string(), format!("ID: {}", pdb().key), format!("Server: {server}")] {
            h.get_by_label(&l);
        }
        shot(&mut h, "dialog-download");
        // Nothing is fetched by looking.
        press(&mut h, Key::Escape);
        assert!(h.state().dialog.is_none() && doc(&h).download.is_none());
    }

    /// Whatever is typed as the address of the server is only that, and what cannot be one is said there and
    /// when it is needed.
    #[test]
    fn the_symbol_server_and_the_folders_can_be_set() {
        let (mut h, _) = exe(Panel::Symbols);
        learn(&mut h, |k| k.debug = DebugState::Missing(pdb()));
        let ctx = h.ctx.clone();
        for (typed_in, note, why) in [
            ("", "Without one, nothing can be downloaded", "No symbol server is set"),
            ("srv*C:\\cache", "The symbol server's address must start with https:// or http://", "The symbol server's address must start with https:// or http://"),
            ("https://", "This is not the address of a symbol server", "This is not the address of a symbol server"),
        ] {
            h.state_mut().run(&ctx, Cmd::Preferences);
            settle(&mut h, 14);
            click(&mut h, "Programs");
            ctx.memory_mut(|m| m.request_focus(Id::unique("symbol-server")));
            h.step();
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.key_press(Key::Backspace);
            settle(&mut h, 4);
            typed(&mut h, typed_in);
            assert_eq!(h.state().settings.symbol_server, typed_in);
            assert!(h.query_by_label(note).is_some() && h.query_by_label("Use Microsoft's").is_some(), "{typed_in}");
            shot(&mut h, &format!("preferences-server-{}", typed_in.len()));
            press(&mut h, Key::Escape);
            settle(&mut h, 14);
            assert!(h.state().dialog.is_none());
            // It says so instead of asking whether to download.
            h.state_mut().run(&ctx, Cmd::DownloadSymbols);
            settle(&mut h, 14);
            assert!(h.state().dialog.is_none() && doc(&h).download.is_none() && h.state().messages().contains(&why), "{:?}", h.state().messages());
        }
        // The message leads there, as does the button at the left edge.
        shot(&mut h, "preferences-offered");
        h.get_all_by_label("Preferences").max_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().click();
        settle(&mut h, 14);
        click(&mut h, "Use Microsoft's");
        assert_eq!(h.state().settings.symbol_server, Settings::default().symbol_server);
        assert!(h.query_by_label("Use Microsoft's").is_none() && doc(&h).download.is_none());
        // What is open looks into the folders from then on.
        h.state_mut().settings.symbol_folders = vec!["C:\\one".into(), "C:\\two".into()];
        settle(&mut h, 4);
        shot(&mut h, "preferences-folders");
        assert!(h.query_by_label("C:\\one").is_some());
        h.state_mut().act(&ctx, Action::SymbolFolders(Some(0)));
        settle(&mut h, 4);
        assert_eq!(h.state().settings.symbol_folders, [std::path::PathBuf::from("C:\\two")]);
        assert_eq!(doc(&h).symbols_from.folders, h.state().settings.symbol_folders);
    }
}
