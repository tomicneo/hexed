//! Dock, palette and dialogs: behaviour, plus PNGs in `shots/` for review.
mod window;
use eframe::egui::{self, Event, Frame, Key, UiBuilder, Vec2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::{buffer::Buffer, inspect::Kind},
    re::{patch::Op, seen::Store},
    ui::{
        App,
        commands::Cmd,
        dialogs::{Dialog, Part, turn_to},
        doc::{Action, Doc},
        dock,
        look::Look,
        palette::Mode,
        settings::Settings,
        theme,
    },
};
use std::ops::Range;

type H = Harness<'static, App>;

fn app_with(buffer: Buffer) -> H {
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_pixels_per_point(1.5)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(400)
        .allow_missing_glyphs()
        .wgpu()
        .build_eframe(|cc| App::new(cc));
    h.state_mut().add(buffer);
    settle(&mut h, 30);
    h
}

/// This test binary, once its headers have been read.
fn exe() -> H {
    let mut h = app_with(Buffer::open(&std::env::current_exe().unwrap()).unwrap());
    let start = std::time::Instant::now();
    while doc(&h).image.is_none() {
        assert!(start.elapsed().as_secs() < 90, "headers were never read");
        settle(&mut h, 5);
    }
    h
}

fn settle<S>(h: &mut Harness<'_, S>, frames: usize) {
    for _ in 0..frames {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
}

fn shot<S>(h: &mut Harness<'_, S>, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    // The window clears to black; the capture leaves unpainted areas transparent.
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/dock-{name}.png")).unwrap();
}

fn doc(h: &H) -> &Doc {
    &h.state().docs[0]
}

fn go(h: &mut H, r: Range<u64>, select: bool) {
    let d = &mut h.state_mut().docs[0];
    let len = d.len();
    d.view.jump(r, select, len, 0.0);
    settle(h, 40);
}

fn entry(h: &H) -> u64 {
    let img = doc(h).image.as_ref().unwrap();
    img.va_to_offset(img.entry.unwrap()).unwrap()
}

fn section(h: &H, name: &str) -> Range<u64> {
    let img = doc(h).image.as_ref().unwrap();
    let s = img.sections.iter().find(|s| s.name == name).unwrap();
    s.offset..s.offset + s.size
}

fn typed(h: &mut H, s: &str) {
    for c in s.chars() {
        h.event(Event::Text(c.to_string()));
        h.step();
    }
    settle(h, 20);
}

fn press(h: &mut H, k: Key) {
    h.key_press(k);
    settle(h, 14);
}

fn ran(h: &H, cmd: Cmd) -> bool {
    h.state().actions.iter().any(|a| matches!(a, Action::Run(c) if *c == cmd))
}

// ------------------------------------------------------------- Behaviour

#[test]
fn inspector_writes_the_typed_value() {
    let mut h = app_with(Buffer::from_vec((0..64).collect()));
    go(&mut h, 8..9, false);
    h.get_by_label("u32: 185207048").click();
    settle(&mut h, 4);
    assert!(matches!(&h.state().docs[0].inspect_edit, Some((Kind::U32, _))));
    // The old value starts selected, so typing replaces it.
    typed(&mut h, "0xDEADBEEF");
    press(&mut h, Key::Enter);
    assert_eq!(&*doc(&h).buffer.view().slice(7..13), [7, 0xEF, 0xBE, 0xAD, 0xDE, 12]);
    assert!(doc(&h).inspect_edit.is_none());

    // Big endian, and Escape leaves the bytes alone.
    h.get_by_label("BE").click();
    settle(&mut h, 4);
    assert!(!doc(&h).little_endian);
    h.get_by_label_contains("u16: ").click();
    settle(&mut h, 4);
    typed(&mut h, "1");
    let before = doc(&h).buffer.generation;
    press(&mut h, Key::Escape);
    assert!(doc(&h).inspect_edit.is_none());
    assert_eq!(doc(&h).buffer.generation, before);
}

#[test]
fn invalid_value_stays_open_and_writes_nothing() {
    let mut h = app_with(Buffer::from_vec((0..64).collect()));
    let before = doc(&h).buffer.generation;
    h.get_by_label("u8: 0").click();
    settle(&mut h, 4);
    typed(&mut h, "300");
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).buffer.generation, before);
    assert!(doc(&h).inspect_edit.is_some());
    // Still has the keyboard: correct it and go.
    press(&mut h, Key::Backspace);
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).buffer.view().byte(0), Some(30));
}

#[test]
fn hovering_a_value_lights_its_bytes() {
    let mut h = app_with(Buffer::from_vec((0..64).collect()));
    go(&mut h, 4..5, false);
    h.get_by_label_contains("u32: ").hover();
    settle(&mut h, 4);
    assert_eq!(doc(&h).view.highlight, Some(4..8));
    h.hover_at(egui::pos2(700.0, 850.0));
    settle(&mut h, 4);
    assert_eq!(doc(&h).view.highlight, None);
}

#[test]
fn clicking_an_instruction_does_not_re_anchor() {
    let mut h = exe();
    let e = entry(&h);
    go(&mut h, e..e + 1, false);
    let anchor = doc(&h).disasm.anchor;
    let i = in_view(&h, 4);
    let label = format!("{:X} {}", i.va, i.text());
    h.get_by_label(&label).click();
    settle(&mut h, 20);
    assert_eq!(doc(&h).view.cursor, i.offset);
    assert_eq!(doc(&h).disasm.anchor, anchor);
    // Inside the same instruction, still anchored; far away, not.
    go(&mut h, i.offset + i.len - 1..i.offset + i.len, false);
    assert_eq!(doc(&h).disasm.anchor, anchor);
    let text = section(&h, ".text");
    go(&mut h, text.end - 0x200..text.end - 0x1FF, false);
    assert_ne!(doc(&h).disasm.anchor, anchor);
}

/// With data in the grid, a click in the listing is about the instruction and leaves the data there.
#[test]
fn an_instruction_is_picked_beside_the_data() {
    let mut h = exe();
    let e = entry(&h);
    go(&mut h, e..e + 1, false);
    let i = in_view(&h, 2);
    let data = section(&h, ".rdata").start + 0x40;
    go(&mut h, data..data + 1, false);
    assert!(h.query_by_label("Inspector, data").is_some());
    h.get_by_label(&format!("{:X} {}", i.va, i.text())).click();
    settle(&mut h, 20);
    let whole = i.offset..i.offset + i.len;
    assert_eq!((doc(&h).view.cursor, doc(&h).focus(), doc(&h).selected()), (data, i.offset..i.offset + 1, data..data + 1));
    assert!(h.query_by_label("Inspector, code").is_some());
    // The patch commands are about the instruction as well.
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Nop);
    settle(&mut h, 10);
    let slice = |h: &H, r: Range<u64>| doc(h).buffer.view().slice(r).into_owned();
    assert_eq!(slice(&h, whole), vec![0x90; i.len as usize]);
    // Going on in the grid makes it about the data again.
    go(&mut h, data + 8..data + 9, false);
    assert_eq!(doc(&h).focus(), data + 8..data + 9);
    assert_eq!(doc(&h).disasm.light.at, i.offset, "and never moves the listing");
}

#[test]
fn context_menu_acts_on_the_whole_instruction() {
    let mut h = exe();
    let e = entry(&h);
    go(&mut h, e..e + 1, false);
    let i = in_view(&h, 2);
    h.get_by_label(&format!("{:X} {}", i.va, i.text())).click_secondary();
    settle(&mut h, 20);
    assert_eq!((doc(&h).view.cursor, doc(&h).selected()), (i.offset, i.offset..i.offset + i.len));
    h.get_by_label("More").click();
    settle(&mut h, 20);
    h.get_by_label_contains("Replace with NOPs").click();
    settle(&mut h, 10);
    assert!(ran(&h, Cmd::Nop));
}

/// The `n`th instruction after the cursor.
fn in_view(h: &H, n: usize) -> hexed::re::disasm::Insn {
    let d = doc(h);
    let i = d.disasm.insns.iter().position(|i| i.offset == d.view.cursor).expect("cursor is on an instruction");
    d.disasm.insns[i + n].clone()
}

#[test]
fn branch_targets_are_links() {
    // jmp +0x10 over nops
    let mut code = vec![0x90u8; 256];
    code[0] = 0xEB;
    code[1] = 0x10;
    let mut h = app_with(Buffer::from_vec(code));
    h.state_mut().docs[0].disasm.arch = Some(hexed::re::image::Arch::X64);
    settle(&mut h, 10);
    h.get_by_label("Follow to 12").click();
    settle(&mut h, 10);
    assert_eq!(doc(&h).view.cursor, 0x12);
}

#[test]
fn palette_goes_to_a_virtual_address() {
    let mut h = exe();
    let e = entry(&h);
    let va = doc(&h).image.as_ref().unwrap().offset_to_va(e).unwrap();
    h.state_mut().palette.show_mode(Mode::Commands);
    settle(&mut h, 10);
    typed(&mut h, &format!(":va:{va:X}"));
    h.get_by_label(&format!("Go to {e:X}"));
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).view.cursor, e);
    assert!(!h.state().palette.open);
}

/// The listing draws only the end of an address, so a number may be that, an offset or the address itself.
#[test]
fn a_number_is_offered_in_every_way_it_can_be_read() {
    let mut h = exe();
    let e = entry(&h);
    let va = doc(&h).image.as_ref().unwrap().offset_to_va(e).unwrap();
    let ask = |h: &mut H, text: &str| {
        h.state_mut().palette.show_mode(Mode::Goto);
        settle(h, 10);
        typed(h, text);
        settle(h, 20);
    };
    // Exactly what the listing draws is the place that it is drawn at.
    let end = format!("{:X}", va & 0xFFFFFFF);
    ask(&mut h, &end);
    let chosen = |h: &H, label: &str| h.query_by(|n| n.toggled() == Some(egui::accesskit::Toggled::True) && n.label().is_some_and(|l| l == label)).is_some();
    assert!(chosen(&h, &format!("Address {va:X}")));
    h.get_by_label(&format!("Offset {end}"));
    shot(&mut h, "goto-readings");
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).view.cursor, e);
    // The arrow keys choose, and so does the mouse.
    ask(&mut h, &end);
    for _ in 0..3 {
        if chosen(&h, &format!("Offset {end}")) {
            break;
        }
        press(&mut h, Key::ArrowDown);
        settle(&mut h, 5);
    }
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).view.cursor, va & 0xFFFFFFF);
    assert!(!h.state().palette.open);
    go(&mut h, 0..1, true);
    ask(&mut h, &end);
    h.get_by_label(&format!("Offset {end}")).click();
    settle(&mut h, 10);
    assert_eq!(doc(&h).view.cursor, va & 0xFFFFFFF);
    // Where nothing speaks for an address, Enter does what it always did, which is to take a number for an offset.
    let d = doc(&h);
    let (img, starts) = (d.image.clone().unwrap(), d.know.starts.clone());
    let text = img.sections.iter().find(|s| s.name == ".text").unwrap();
    let named = |va: u64| img.name_at(va).is_some() || starts.binary_search(&va).is_ok();
    let short = |va: u64| format!("{:X}", va - img.base);
    let middle = (text.va + 1..text.va + 0x4000).find(|&va| !named(va)).unwrap();
    let start = (text.va + 1..text.va + 0x4000).find(|&va| named(va)).unwrap();
    go(&mut h, 0..1, true);
    ask(&mut h, &short(middle));
    assert!(chosen(&h, &format!("Offset {}", short(middle))));
    press(&mut h, Key::Escape);
    // A function begins there.
    ask(&mut h, &short(start));
    assert!(chosen(&h, &format!("Address {start:X}")), "{start:X}");
    press(&mut h, Key::Escape);
    // Somebody is in the listing.
    go(&mut h, e..e + 1, false);
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Reveal(hexed::ui::panes::View::Disassembly));
    settle(&mut h, 10);
    ask(&mut h, &short(middle));
    assert!(chosen(&h, &format!("Address {middle:X}")), "{middle:X}");
    press(&mut h, Key::Escape);
    // What can only be one thing is drawn as before.
    ask(&mut h, &format!("{va:X}"));
    h.get_by_label(&format!("Go to {e:X}"));
}

#[test]
fn palette_runs_the_chosen_command_and_never_edits() {
    let mut h = app_with(Buffer::from_vec((0..64).collect()));
    let (before, cursor) = (doc(&h).buffer.generation, doc(&h).view.cursor);
    h.state_mut().palette.show_mode(Mode::Commands);
    h.step();
    h.event(Event::Text("a".into()));
    settle(&mut h, 10);
    typed(&mut h, "nness");
    for k in [Key::ArrowDown, Key::ArrowUp, Key::PageDown, Key::PageUp, Key::Home, Key::End] {
        press(&mut h, k);
    }
    press(&mut h, Key::Enter);
    assert!(ran(&h, Cmd::ToggleEndian), "{:?}", h.state().actions);
    assert!(!h.state().palette.open);
    assert_eq!((doc(&h).buffer.generation, doc(&h).view.cursor), (before, cursor));
    // The grid has the keyboard again.
    press(&mut h, Key::ArrowRight);
    assert_eq!(doc(&h).view.cursor, cursor + 1);

    // Recently used comes first now.
    h.state_mut().palette.show_mode(Mode::Commands);
    settle(&mut h, 10);
    h.state_mut().actions.clear();
    press(&mut h, Key::Enter);
    assert!(ran(&h, Cmd::ToggleEndian));
    h.state_mut().palette.show_mode(Mode::Commands);
    settle(&mut h, 10);
    press(&mut h, Key::Escape);
    assert!(!h.state().palette.open);
}

#[test]
fn transform_is_one_undo_step() {
    let mut h = app_with(Buffer::from_vec((0..64).collect()));
    go(&mut h, 0..32, true);
    h.state_mut().dialog = Some(Dialog::Transform { op: Op::Xor, key: String::new() });
    settle(&mut h, 14);
    typed(&mut h, "zz");
    press(&mut h, Key::Enter);
    assert!(h.state().dialog.is_some(), "a bad key must not apply");
    press(&mut h, Key::Backspace);
    press(&mut h, Key::Backspace);
    typed(&mut h, "ff");
    press(&mut h, Key::Enter);
    settle(&mut h, 14);
    assert!(h.state().dialog.is_none());
    let all: Vec<u8> = (0..64).map(|b| if b < 32 { !b } else { b }).collect();
    assert_eq!(&*doc(&h).buffer.view().slice(0..64), all);
    h.state_mut().docs[0].undo(false, 0.0);
    assert_eq!(&*doc(&h).buffer.view().slice(0..64), (0..64).collect::<Vec<u8>>());
}

#[test]
fn dialogs_keep_keys_from_the_grid() {
    let mut h = app_with(Buffer::from_vec((0..64).collect()));
    let before = (doc(&h).buffer.generation, doc(&h).view.cursor);
    h.state_mut().dialog = Some(Dialog::ConfirmClose { tab: 0, name: "a.exe".into() });
    h.step();
    h.event(Event::Text("a".into()));
    settle(&mut h, 14);
    typed(&mut h, "ab");
    press(&mut h, Key::ArrowRight);
    assert_eq!((doc(&h).buffer.generation, doc(&h).view.cursor), before);
    press(&mut h, Key::Escape);
    assert!(h.state().dialog.is_none());
    press(&mut h, Key::ArrowRight);
    assert_eq!(doc(&h).view.cursor, before.1 + 1);
}

#[test]
fn preferences_apply_at_once() {
    let mut h = app_with(Buffer::from_vec((0..64).collect()));
    h.state_mut().dialog = Some(Dialog::Preferences);
    settle(&mut h, 14);
    h.get_by_label("Larger text").scroll_to_me();
    settle(&mut h, 14);
    h.get_by_label("Larger text").click();
    settle(&mut h, 4);
    h.get_by_label("Bytes and code").click();
    settle(&mut h, 14);
    h.get_by_label("32").click();
    settle(&mut h, 6);
    let s = &h.state().settings;
    assert_eq!((s.font_size, s.columns), (14.0, 32));
}

// ----------------------------------------------------------------- Images

#[test]
fn shots_dock() {
    let mut h = exe();
    let e = entry(&h);
    go(&mut h, e..e + 1, false);
    shot(&mut h, "entry");
    let i = in_view(&h, 3);
    h.get_by_label(&format!("{:X} {}", i.va, i.text())).hover();
    settle(&mut h, 10);
    shot(&mut h, "hover-insn");
    h.get_by_label("Show instruction bytes").click();
    // Of code only the numbers are listed.
    assert!(h.query_by_label("More types").is_none());
    let data = section(&h, ".rdata");
    go(&mut h, data.start + 0x40..data.start + 0x41, false);
    h.get_by_label("More types").click();
    settle(&mut h, 30);
    shot(&mut h, "more-types");
    let text = section(&h, ".text");
    go(&mut h, text.start + 0x4321..text.start + 0x4322, false);
    shot(&mut h, "bytes-more");
    h.get_by_label(&{
        let d = doc(&h);
        let c = d.disasm.insns.iter().find(|i| i.offset <= d.view.cursor && d.view.cursor < i.offset + i.len).unwrap();
        format!("{:X} {}", c.va, c.text())
    })
    .click_secondary();
    settle(&mut h, 14);
    shot(&mut h, "menu");
}

#[test]
fn shots_dock_data() {
    let mut h = exe();
    let r = section(&h, ".rdata");
    let at = {
        let v = doc(&h).buffer.view();
        let b = v.slice(r.clone());
        r.start + b.windows(24).position(|w| w.iter().all(|c| c.is_ascii_alphabetic() || *c == b' ')).unwrap() as u64
    };
    go(&mut h, at..at + 1, false);
    shot(&mut h, "string");
    h.get_by_label_contains("u32: ").click();
    settle(&mut h, 10);
    shot(&mut h, "edit");
    typed(&mut h, "99999999999");
    shot(&mut h, "edit-invalid");
}

/// Only the dock, at its narrowest and widest.
#[test]
fn shots_dock_widths() {
    for w in [280.0, 560.0] {
        let buffer = Buffer::open(&std::env::current_exe().unwrap()).unwrap();
        let state = (Doc::new(1, buffer, 0.0), false);
        let mut h = Harness::builder().with_size(Vec2::new(w, 860.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
        .allow_missing_glyphs().wgpu().build_ui_state(
            |ui, (doc, ready): &mut (Doc, bool)| {
                if !*ready {
                    theme::install(ui.ctx());
                    *ready = true;
                    return;
                }
                let ctx = ui.ctx().clone();
                doc.poll(&ctx, &Store::default());
                egui::CentralPanel::default().frame(Frame::NONE.inner_margin(8.0).fill(theme::BG())).show(ui, |ui| {
                    let mut lower = ui.max_rect();
                    lower.min.y = lower.center().y;
                    let upper = ui.max_rect().with_max_y(lower.top() - 8.0);
                    ui.scope_builder(UiBuilder::new().max_rect(upper), |ui| {
                        ui.set_clip_rect(upper);
                        dock::inspector(ui, doc, &Look::empty(), &mut vec![]);
                    });
                    ui.scope_builder(UiBuilder::new().max_rect(lower), |ui| dock::disassembly(ui, doc, &Look::empty(), &Settings::default(), &mut vec![]));
                });
            },
            state,
        );
        let start = std::time::Instant::now();
        while h.state().0.image.is_none() {
            assert!(start.elapsed().as_secs() < 60, "the headers were never read");
            settle(&mut h, 5);
        }
        let d = &mut h.state_mut().0;
        let img = d.image.clone().expect("headers");
        let e = img.va_to_offset(img.entry.unwrap()).unwrap();
        let len = d.len();
        d.view.jump(e..e + 1, false, len, 0.0);
        settle(&mut h, 40);
        shot(&mut h, &format!("width-{w}"));
    }
}

#[test]
fn shots_palette() {
    let mut h = exe();
    let e = entry(&h);
    go(&mut h, e..e + 1, false);
    h.state_mut().palette.show_mode(Mode::Commands);
    settle(&mut h, 4);
    shot(&mut h, "palette-opening");
    settle(&mut h, 20);
    shot(&mut h, "palette");
    typed(&mut h, "br");
    shot(&mut h, "palette-query");
    typed(&mut h, "zzqq");
    shot(&mut h, "palette-none");
    h.state_mut().palette.show_mode(Mode::Goto);
    settle(&mut h, 20);
    shot(&mut h, "goto-help");
    typed(&mut h, ".text+4321");
    shot(&mut h, "goto");
    typed(&mut h, "(");
    shot(&mut h, "goto-error");
    h.state_mut().palette.show_mode(Mode::Symbols);
    settle(&mut h, 20);
    shot(&mut h, "symbols");
    typed(&mut h, "file");
    shot(&mut h, "symbols-query");
}

#[test]
fn shots_dialogs() {
    let mut h = exe();
    let e = entry(&h);
    go(&mut h, e..e + 48, true);
    let all = [
        ("transform", Dialog::Transform { op: Op::Xor, key: "5A C3".into() }),
        ("transform-bad", Dialog::Transform { op: Op::Add, key: "5".into() }),
        ("transform-swap", Dialog::Transform { op: Op::Swap32, key: String::new() }),
        ("preferences", Dialog::Preferences),
        ("shortcuts", Dialog::Shortcuts),
        ("close", Dialog::ConfirmClose { tab: 0, name: "firmware.bin".into() }),
        ("quit", Dialog::ConfirmQuit { count: 3 }),
        ("reload", Dialog::ConfirmReload { name: "firmware.bin".into() }),
    ];
    for (name, d) in all {
        h.state_mut().dialog = Some(d);
        settle(&mut h, 20);
        shot(&mut h, name);
    }
    h.state_mut().dialog = Some(Dialog::Shortcuts);
    settle(&mut h, 14);
    typed(&mut h, "find");
    shot(&mut h, "shortcuts-filter");
    // The keys of the classes are others on purpose, and stand under their own title.
    h.state_mut().dialog = None;
    settle(&mut h, 14);
    h.state_mut().dialog = Some(Dialog::Shortcuts);
    settle(&mut h, 14);
    typed(&mut h, "in classes");
    shot(&mut h, "shortcuts-classes");
    for (part, name) in [(Part::Appearance, "appearance"), (Part::Bytes, "bytes"), (Part::Programs, "programs"), (Part::General, "general")] {
        turn_to(&h.ctx, part);
        h.state_mut().dialog = Some(Dialog::Preferences);
        for (size, tail) in [([760.0, 560.0], "-small"), ([1440.0, 900.0], "")] {
            h.set_size(vec2(size[0], size[1]));
            settle(&mut h, 20);
            shot(&mut h, &format!("preferences-{name}{tail}"));
        }
    }
}

/// Names in the listing and the inspector.
mod names {
    use crate::window::*;

    #[test]
    fn f2_renames_the_label_under_the_pointer() {
        let (mut h, _) = exe(Panel::Symbols);
        let (va, at) = entry(&h);
        go(&mut h, at..at + 1);
        let auto = doc(&h).image.as_ref().unwrap().name_at(va).unwrap().to_string();
        let r = h.get_by_label(&format!("Label {auto}")).rect();
        h.hover_at(r.center());
        settle(&mut h, 3);
        let keep = doc(&h).disasm.anchor;
        h.key_press(Key::F2);
        settle(&mut h, 20);
        assert!(matches!(&h.state().dialog, Some(Dialog::Rename { va: v, text }) if *v == va && *text == auto));
        shot(&mut h, "dialog-rename");
        // The old name starts selected, so typing replaces it.
        typed(&mut h, "start_here");
        press(&mut h, Key::Enter);
        settle(&mut h, 20);
        assert!(h.state().dialog.is_none());
        assert_eq!(doc(&h).image.as_ref().unwrap().name_at(va), Some("start_here"));
        h.get_by_label("Label start_here");
        assert_eq!(doc(&h).disasm.anchor, keep, "a new name must not move the listing");
        assert!(!doc(&h).buffer.dirty());

        // Back to the automatic name.
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::Rename);
        settle(&mut h, 20);
        if h.query_by_label("Use automatic name").is_none() {
            // Without the pointer on the label, F2 names a branch target instead.
            press(&mut h, Key::Escape);
            h.state_mut().dialog = Some(Dialog::Rename { va, text: "start_here".into() });
            settle(&mut h, 20);
        }
        click(&mut h, "Use automatic name");
        settle(&mut h, 20);
        assert_eq!(doc(&h).image.as_ref().unwrap().name_at(va), Some(&*auto));
        assert!(doc(&h).project.names.is_empty());
    }

    #[test]
    fn notes_appear_beside_the_code() {
        let (mut h, _) = exe(Panel::Symbols);
        let (_, at) = entry(&h);
        go(&mut h, at..at + 1);
        press(&mut h, Key::F4);
        settle(&mut h, 10);
        typed(&mut h, "checks the licence");
        shot(&mut h, "dialog-note");
        press(&mut h, Key::Enter);
        settle(&mut h, 20);
        assert_eq!(doc(&h).know.notes.get(&at).map(|s| &**s), Some("checks the licence"));
        shot(&mut h, "listing-note");
    }

    /// Code that loads a string and calls a named function, an address and a GUID in plain data.
    #[test]
    fn the_listing_names_what_it_refers_to() {
        let mut b = own();
        let img = hexed::re::image::parse(&b.view().all()).unwrap();
        let text = img.sections.iter().find(|s| s.exec).unwrap().clone();
        let data = img.sections.iter().find(|s| s.name == ".rdata").unwrap().clone();
        let skip = (data.size / 2) & !0xFFF;
        let (code, near) = (text.offset + 0x2000, text.va + 0x2000);
        b.overwrite(data.offset + skip, b"licence.dat\0", false);
        let rel = |to: u64, end: u64| (to.wrapping_sub(end) as u32).to_le_bytes();
        let mut c = vec![0x48, 0x8D, 0x0D];
        c.extend(rel(data.va + skip, near + 7));
        c.push(0xE8);
        c.extend(rel(text.va + 0x100, near + 12));
        c.extend([0xC3, 0xCC, 0xCC, 0xCC, 0xCC]);
        b.overwrite(code - 32, &[0xCC; 32], false);
        b.overwrite(code, &c, false);
        // IID_IUnknown, and a pointer to the string for the field tree.
        b.overwrite(data.offset + skip + 0x40, &[0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46], false);
        b.overwrite(data.offset + skip + 0x60, &[22, 0, 24, 0, 0, 0, 0, 0], false);
        b.overwrite(data.offset + skip + 0x68, &(data.va + skip).to_le_bytes(), false);
        let mut h = app(Panel::Template, b);
        let at = data.offset + skip + 0x60;
        learn(&mut h, |k| {
            k.image = Some(named_image(k.image.as_ref().unwrap()));
            k.types = Types { libs: vec![Arc::new(lib())] };
            k.marks = Marks::new(vec![mark(at, 16, named("UNICODE_STRING"), "", Origin::Known, 1.0, "")]);
        });
        go(&mut h, code..code + 1);
        let call = h.get_by_label(&format!("Follow to {:X}", text.offset + 0x100)).rect();
        h.hover_at(call.center());
        settle(&mut h, 50);
        assert!(doc(&h).disasm.insns.iter().any(|i| i.comment.as_deref() == Some("\"licence.dat\"")));
        shot(&mut h, "listing-hover");
        h.key_press(Key::F2);
        settle(&mut h, 20);
        assert!(matches!(&h.state().dialog, Some(Dialog::Rename { va, text: t }) if *va == text.va + 0x100 && t == "app::License::check"));
        typed(&mut h, "check_licence");
        press(&mut h, Key::Enter);
        settle(&mut h, 20);
        assert_eq!(doc(&h).image.as_ref().unwrap().name_at(text.va + 0x100), Some("check_licence"));
        h.get_by_label_contains("call check_licence");

        go(&mut h, data.offset + skip + 0x40..data.offset + skip + 0x41);
        assert!(h.query_all_by_label_contains("IUnknown").count() > 0);

        // A pointer in the field tree leads to what it points at.
        learn(&mut h, |k| k.marks = Marks::new(vec![mark(at, 16, named("UNICODE_STRING"), "", Origin::Known, 1.0, "")]));
        go(&mut h, at..at + 1);
        let r = h.get_by_label_contains("Buffer = ").rect();
        shot(&mut h, "panel-pointer");
        click_at(&mut h, r.right_center() - vec2(20.0, 0.0), PointerButton::Primary);
        assert_eq!(doc(&h).view.cursor, data.offset + skip);
    }

    #[test]
    fn numbers_say_what_they_mean() {
        let mut b = own();
        let img = hexed::re::image::parse(&b.view().all()).unwrap();
        let data = img.sections.iter().find(|s| s.name == ".rdata").unwrap().clone();
        let text = img.sections.iter().find(|s| s.exec).unwrap().clone();
        // A pointer to a string, one to code, a status code and a well-known GUID, side by side.
        // In the middle of some text, as tables of any kind have names of their own.
        let text_at = |at: &u64| b.view().slice(*at..*at + 0x80).iter().all(|c| c.is_ascii_graphic() || *c == b' ');
        let at = (data.offset..data.offset + data.size - 0x80).step_by(16).find(text_at).unwrap();
        let skip = at - data.offset;
        b.overwrite(at + 0x40, b"licence.dat\0", false);
        b.overwrite(at, &(data.va + skip + 0x40).to_le_bytes(), false);
        b.overwrite(at + 8, &(text.va + 0x105).to_le_bytes(), false);
        b.overwrite(at + 0x10, &0xC000_0022u32.to_le_bytes(), false);
        let mut h = sheet(Doc::new(1, b, 0.0), &[None], 344.0, 700.0);
        let nt = furnish(&mut h.state_mut().doc);
        for (name, pos) in [("string", at), ("code", at + 8), ("status", at + 0x10), ("field", nt + 5)] {
            h.state_mut().doc.view.cursor = pos;
            steps(&mut h, 40);
            shot(&mut h, &format!("inspector-{name}"));
            match name {
                "string" => _ = h.get_by_label("Points to \"licence.dat\""),
                "code" => {
                    let r = h.get_by_label("Points to app::License::check+5").rect();
                    h.hover_at(r.center());
                    steps(&mut h, 40);
                    shot(&mut h, "inspector-preview");
                    h.hover_at(pos2(2.0, 690.0));
                }
                "field" => _ = h.get_by_label("In IMAGE_FILE_HEADER.Machine"),
                _ => {}
            }
        }
    }
}

/// The listing, the inspector and the card with a program that is made up: a file with four small
/// functions, laid out in memory as the loader would.
mod stops {
    use crate::window::{View as Shown, *};
    use eframe::egui::{Shape, accesskit::Role};
    use egui_kittest::kittest::NodeT;
    use hexed::{
        dbg::{
            moment::{Moment, When},
            recording::{Ended, Recording, StepOf},
            View, *,
        },
        re::{
            call::{self, Form, Sig},
            disasm::Insn,
            evidence::Evidence,
            image::{self, Arch},
            phrase::plain,
            seen::Kinds,
        },
        ui::{
            card,
            debug::{Debugger, StandIn},
            remark,
        },
    };

    const FILE: u64 = 0x1_4000_0000;
    const BASE: u64 = 0x7FF6_1234_0000;
    const STACK: u64 = 0x2F_F000_0000;
    const SP: u64 = STACK + 0x800;
    const PLAYER: u64 = 0x21B_60A4_0040;

    // Offsets from the base.
    const MAIN: u64 = 0x1000;
    const LOAD: u64 = 0x1019;
    const TEST: u64 = 0x1023;
    const JE: u64 = 0x1026;
    const HITS: u64 = 0x102E;
    const HEALTH: u64 = 0x1031;
    const JMP: u64 = 0x1034;
    const END: u64 = 0x1038;
    const RET: u64 = 0x103C;
    const FN_LOAD: u64 = 0x1080;
    const FN_HIT: u64 = 0x10A0;
    /// `call [loader]`, where `loader` is a pointer to `load` once the program runs.
    const FN_THROUGH: u64 = 0x10C0;
    const LOADER: u64 = 0x13200;
    const TEXT: (u64, u64) = (0x1000, 0x12000);
    const DATA: (u64, u64) = (0x13000, 0x1000);

    /// A program for Windows with nothing in it but this.
    fn program() -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(0, b"MZ");
        put(0x3C, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0\x64\x86\x02\0");
        put(0x88, &0x6612_3456u32.to_le_bytes());
        put(0x94, &[0xF0, 0, 0x22, 0]);
        let opt = 0x98;
        put(opt, &[0x0B, 2]);
        put(opt + 16, &(MAIN as u32).to_le_bytes());
        put(opt + 20, &(TEXT.0 as u32).to_le_bytes());
        put(opt + 24, &FILE.to_le_bytes());
        put(opt + 32, &0x1000u32.to_le_bytes());
        put(opt + 36, &0x200u32.to_le_bytes());
        put(opt + 40, &[6, 0, 0, 0, 0, 0, 0, 0, 6]);
        put(opt + 56, &0x14000u32.to_le_bytes());
        put(opt + 60, &0x400u32.to_le_bytes());
        put(opt + 68, &[3, 0]);
        put(opt + 108, &16u32.to_le_bytes());
        let mut file = 0x400;
        for (n, (name, (rva, size), flags)) in [(".text", TEXT, 0x6000_0020u32), (".data", DATA, 0xC000_0040)].into_iter().enumerate() {
            let at = opt + 0xF0 + n * 40;
            put(at, name.as_bytes());
            for (i, v) in [size as u32, rva as u32, size as u32, file].into_iter().enumerate() {
                put(at + 8 + i * 4, &v.to_le_bytes());
            }
            put(at + 36, &flags.to_le_bytes());
            file += size as u32;
        }
        let mut code = vec![0xCC; TEXT.1 as usize];
        let main: &[&[u8]] = &[
            &[0x48, 0x83, 0xEC, 0x38],                   // 1000 sub rsp,38h
            &[0x48, 0x8D, 0x0D, 0xF5, 0x1F, 0x01, 0],    // 1004 lea rcx,[13000h]
            &[0xBA, 5, 0, 0, 0],                         // 100B mov edx,5
            &[0x41, 0xB8, 1, 0, 0, 0],                   // 1010 mov r8d,1
            &[0x45, 0x33, 0xC9],                         // 1016 xor r9d,r9d
            &[0xE8, 0x62, 0, 0, 0],                      // 1019 call load
            &[0x48, 0x89, 0x44, 0x24, 0x28],             // 101E mov [rsp+28h],rax
            &[0x48, 0x85, 0xC0],                         // 1023 test rax,rax
            &[0x74, 0x0E],                               // 1026 je 1036
            &[0x48, 0x8B, 0x03],                         // 1028 mov rax,[rbx]
            &[0x48, 0x8B, 0xCB],                         // 102B mov rcx,rbx
            &[0xFF, 0x50, 0x18],                         // 102E call [rax+18h]
            &[0x8B, 0x43, 0x08],                         // 1031 mov eax,[rbx+8]
            &[0xEB, 0x02],                               // 1034 jmp 1038
            &[0x33, 0xC0],                               // 1036 xor eax,eax
            &[0x48, 0x83, 0xC4, 0x38],                   // 1038 add rsp,38h
            &[0xC3],                                     // 103C ret
        ];
        let main = main.concat();
        code[..main.len()].copy_from_slice(&main);
        for (at, c) in [(FN_LOAD, &[0xB8, 0x24, 0x01, 0, 0, 0xC3][..]), (FN_HIT, &[0x29, 0x51, 0x08, 0xC3]), (FN_THROUGH, &[0xFF, 0x15, 0x3A, 0x21, 0x01, 0, 0xC3]), (TEXT.0 + TEXT.1 - 6, &[0xE8, 0xFB, 0xFF, 0xFF, 0xFF, 0xC3])] {
            let at = (at - TEXT.0) as usize;
            code[at..at + c.len()].copy_from_slice(c);
        }
        b.extend(code);
        let mut data = vec![0; DATA.1 as usize];
        data[..11].copy_from_slice(b"player.sav\0");
        b.extend(data);
        b
    }

    fn named_parts() -> Arc<Image> {
        let img = image::parse(&program()).expect("a valid file");
        Arc::new(img.with_symbols([("main", MAIN), ("load", FN_LOAD), ("Player::hit", FN_HIT), ("through", FN_THROUGH), ("loader", LOADER)].map(|(n, at)| symbol(n, FILE + at, Source::User, "")).to_vec()))
    }

    struct Laid {
        file: Vec<u8>,
        image: Arc<Image>,
    }

    impl Memory for Laid {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            for (i, b) in out.iter_mut().enumerate() {
                let va = va + i as u64;
                let of = |v: u64, o: u64| v.to_le_bytes()[o as usize];
                *b = match va {
                    PLAYER..0x21B_60A4_0048 => of(BASE + DATA.0 + 0x100, va - PLAYER),
                    0x21B_60A4_0048..0x21B_60A4_0050 => of(95, va - PLAYER - 8),
                    // What `main` keeps where it puts the result of `load`.
                    KEPT..KEPT_END => of(PLAYER, va - KEPT),
                    STACK..0x2F_F000_1000 => 0,
                    va if (BASE + LOADER..BASE + LOADER + 8).contains(&va) => of(BASE + FN_LOAD, va - BASE - LOADER),
                    BASE.. if va < BASE + 0x14000 => match self.image.va_to_offset(va - BASE + FILE) {
                        Some(o) => self.file[o as usize],
                        None => 0,
                    },
                    _ => return i,
                };
            }
            out.len()
        }
    }

    fn laid() -> SharedMemory {
        Arc::new(Laid { file: program(), image: named_parts() })
    }

    const REGISTERS: [&str; 18] = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "rip", "rflags"];

    fn registers(ip: u64, zero: bool) -> [u64; 18] {
        let flags = if zero { 0x246 } else { 0x206 };
        [0x1A4, BASE + DATA.0, 5, PLAYER, SP, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, BASE + ip, flags]
    }

    fn view(stop: u64, ip: u64, zero: bool) -> View {
        let named = REGISTERS.into_iter().zip(registers(ip, zero));
        let region = |a: u64, n: u64, kind, write, exec| Region { range: a..a + n, kind, read: true, write, exec, guard: false };
        View {
            revision: stop,
            stop,
            status: Status::Stopped(Reason::Step),
            pid: 4,
            arch: Arch::X64,
            program: "C:/samples/game.exe".into(),
            thread: 1,
            registers: named.map(|(name, v)| Register { name, group: if name == "rflags" { Group::Flags } else { Group::General }, value: v as u128, size: 8, changed: false }).collect(),
            frames: vec![Frame { ip: BASE + ip, sp: SP, ..Default::default() }],
            modules: modules(),
            regions: vec![
                region(STACK, 0x1000, RegionKind::Stack, true, false),
                region(PLAYER & !0xFFF, 0x1000, RegionKind::Heap, true, false),
                region(BASE + TEXT.0, TEXT.1, RegionKind::Image, false, true),
                region(BASE + DATA.0, DATA.1, RegionKind::Image, true, false),
            ]
            .into(),
            ..Default::default()
        }
    }

    fn modules() -> Arc<[Module]> {
        vec![Module { name: "game.exe".into(), path: "C:/samples/game.exe".into(), base: BASE, size: 0x14000, build: named_parts().build.clone() }].into()
    }

    fn spot(rva: u64) -> Spot {
        Spot { module: 0, offset: rva }
    }

    /// What several rounds told: the branch went one way three times, the virtual call led to the same
    /// function each time, and the call before them returned.
    fn told() -> Batch {
        let mut n = 0;
        let mut out = vec![];
        let mut tell = |at, what| {
            out.push(Entry::of(n, spot(at), what));
            n += 1;
            n - 1
        };
        for value in [0x120, 0x1A4] {
            let kinds = [Kinds::of(Kinds::TEXT), Kinds::of(Kinds::SMALL), Kinds::of(Kinds::SMALL), Kinds::of(Kinds::ZERO), Kinds::UNKNOWN, Kinds::UNKNOWN];
            let args = [BASE + DATA.0, 5, 1, 0, 0, 0];
            let call = tell(LOAD, What::Call { to: spot(FN_LOAD), name: None, args, kinds, texts: vec![(0, "player.sav".into())].into() });
            tell(LOAD, What::Return { call, value, kind: Kinds::of(Kinds::SMALL), error: 0 });
        }
        for _ in 0..3 {
            tell(JE, What::Branch { taken: false });
            tell(HITS, What::Went { to: spot(FN_HIT), name: None });
        }
        let access = |write, old, new| What::Access { write, size: 4, address: PLAYER + 8, to: None, base: Some((3, 8)), frame: None, old, new, writer: Writer::Known };
        tell(FN_HIT, access(true, Some(100), 95));
        let marked = [MAIN, 0x1028, 0x1036, END, FN_LOAD, FN_HIT].map(|at| Placed { at: spot(at), round: 0, start: at == MAIN || at >= FN_LOAD });
        let ran = [MAIN, 0x1028, END, FN_LOAD, FN_HIT].map(|at| Ran { at: spot(at), round: 0, order: 0 });
        Batch { entries: out, marked: marked.to_vec(), ran: ran.to_vec(), complete: Some(0), modules: modules(), ..Default::default() }
    }

    /// What the four parameters of `load` are called.
    fn signature() -> Sig {
        let params = [("name", Form::Text), ("mode", Form::Number), ("share", Form::Number), ("security", Form::Any)];
        let params = params.map(|(n, form)| call::Arg { name: n.into(), form, ty: None, out: false }).to_vec();
        Sig { name: "load".into(), ret: Form::Number, returns: None, params, last_error: false, bits32: Default::default(), origin: Origin::User }
    }

    // ------------------------------------------------------------- Only the two surfaces

    /// The inspector above the listing, as they stand in the dock.
    struct Stage {
        doc: Doc,
        d: Debugger,
        settings: Settings,
        actions: Vec<Action>,
        ready: bool,
        frames: usize,
    }

    type S = Harness<'static, Stage>;
    const ABOVE: f32 = 316.0;

    fn stage(width: f32) -> S {
        // Some look for the shapes of this theme.
        let settings = Settings { theme: "hexed".into(), ..Settings::default() };
        let stage = Stage { doc: Doc::new(1, Buffer::from_vec(program()), 0.0), d: Debugger::default(), settings, actions: vec![], ready: false, frames: 0 };
        let mut h = Harness::builder().with_size(vec2(width, 830.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_ui_state(
            |ui, s: &mut Stage| {
                if !std::mem::replace(&mut s.ready, true) {
                    theme::install(ui.ctx());
                    return;
                }
                s.frames += 1;
                let ctx = ui.ctx().clone();
                theme::dress(&ctx, &s.settings);
                s.d.observe(&ctx, &|_, _| None);
                let all = ui.ctx().content_rect();
                ui.painter().rect_filled(all, 0.0, theme::BG());
                let look = s.d.look();
                let part = |ui: &mut egui::Ui, r: Rect, n: u32| {
                    let mut u = ui.new_child(UiBuilder::new().id_salt(n).max_rect(r.shrink2(vec2(8.0, 0.0))));
                    u.set_clip_rect(r);
                    u
                };
                dock::inspector(&mut part(ui, all.with_max_y(ABOVE), 0), &mut s.doc, &look, &mut s.actions);
                dock::disassembly(&mut part(ui, all.with_min_y(ABOVE + 14.0), 1), &mut s.doc, &look, &s.settings, &mut s.actions);
            },
            stage,
        );
        h.step();
        let d = &mut h.state_mut().doc;
        d.image = Some(named_parts());
        d.know = Arc::new(Knowledge { image: d.image.clone(), sigs: Arc::new([(FILE + FN_LOAD, Arc::new(signature()))].into()), ..Default::default() });
        d.revision += 1;
        d.name = "game.exe".into();
        look_at(&mut h, MAIN);
        h
    }

    fn off(rva: u64) -> u64 {
        named_parts().va_to_offset(FILE + rva).unwrap()
    }

    fn look_at(h: &mut S, rva: u64) {
        let d = &mut h.state_mut().doc;
        d.show(off(rva)..off(rva) + 1, false, 0.0);
        h.run_steps(40);
    }

    /// The program stands at `rva`. `zero` is the flag that branches are taken by.
    fn stop(h: &mut S, n: u64, rva: u64, zero: bool, batch: Batch) {
        let s = h.state_mut();
        s.d.state.stand_in = Some(StandIn { batch, ..StandIn::new(view(n, rva, zero), Some(laid())) });
        s.doc.next = Some(off(rva));
        look_at(h, rva);
    }

    fn running(h: &mut S) {
        let v = View { status: Status::Running, revision: 99, ..view(1, JE, false) };
        h.state_mut().d.state.stand_in = Some(StandIn::new(v, Some(laid())));
        h.state_mut().doc.next = None;
        h.run_steps(30);
    }

    fn step_of(ip: u64, rax: u64) -> StepOf {
        let mut registers = registers(ip, false);
        registers[0] = rax;
        StepOf { ip: BASE + ip, registers, wide: vec![], reads: vec![], writes: vec![], blind: None }
    }

    /// Two rounds through `main`, looked at in the first, where it reads the health.
    fn past(h: &mut S) {
        let mut steps = vec![];
        for (round, health) in [(0, 100), (1, 95), (2, 90), (3, 85), (4, 80), (5, 75), (6, 70)] {
            steps.push(step_of(LOAD, 1));
            steps.push(StepOf { writes: vec![(SP + 0x28, vec![0; 8].into(), (0x1A4u64 + round).to_le_bytes().into())], ..step_of(0x101E, 0x1A4 + round) });
            steps.extend([TEST, JE, 0x1028, 0x102B].map(|ip| step_of(ip, 0x1A4 + round)));
            steps.push(step_of(HITS, BASE + DATA.0 + 0x100));
            steps.push(StepOf { reads: vec![(PLAYER + 8, health, 4)], ..step_of(HEALTH, 0) });
            steps.push(step_of(JMP, health));
            steps.push(step_of(END, health));
        }
        let s = h.state_mut();
        s.d.told.recording = None;
        s.d.state.stand_in = Some(StandIn { recording: Some(Arc::new(Recording::of(Arch::X64, modules(), 1, steps, Ended::Asked))), ..StandIn::new(view(2, RET, false), Some(laid())) });
        s.doc.next = Some(off(RET));
        h.run_steps(5);
        let then = Moment { when: When::Step(7), known: Some(vec![]), ..Moment::now(Arc::new(view(1, HEALTH, false)), laid()) };
        h.state_mut().d.told.moment = Some(then);
        look_at(h, HEALTH);
    }

    fn undo(h: &mut S) {
        h.state_mut().doc.buffer.undo();
        h.run_steps(5);
    }

    fn insn(h: &S, rva: u64) -> Insn {
        h.state().doc.insn_at(off(rva)).unwrap()
    }

    fn row(h: &S, rva: u64) -> Rect {
        let n = name(&insn(h, rva));
        h.query_by_label(&n).unwrap_or_else(|| panic!("no row for {n}, only {:?}", texts(h))).rect()
    }

    fn name(i: &Insn) -> String {
        format!("{:X} {}", i.va, i.text())
    }

    fn with<R>(h: &S, f: impl FnOnce(&Evidence) -> R) -> R {
        let s = h.state();
        f(&s.d.look().on(&s.doc))
    }

    fn remark(h: &S, rva: u64, next: bool) -> String {
        let i = insn(h, rva);
        with(h, |ev| remark::of(ev, &i, next)).map_or(String::new(), |r| plain(&r.words))
    }

    fn card(h: &S, rva: u64) -> Vec<String> {
        let i = insn(h, rva);
        let lines = with(h, |ev| card::of(ev, &i, None));
        assert!(lines.len() <= 6, "{lines:?}");
        lines.iter().map(|l| plain(l)).collect()
    }

    fn save<T>(h: &mut Harness<'_, T>, name: &str) {
        std::fs::create_dir_all("shots").unwrap();
        let mut image = h.render().expect("render");
        image.pixels_mut().for_each(|p| p.0[3] = 255);
        image.save(format!("shots/dock-{name}.png")).unwrap();
    }

    /// Every text on screen, and where it begins.
    fn texts<T>(h: &Harness<'_, T>) -> Vec<(String, Pos2)> {
        fn add(s: &Shape, out: &mut Vec<(String, Pos2)>) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|s| add(s, out)),
                Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
                _ => {}
            }
        }
        let mut out = vec![];
        h.output().shapes.iter().for_each(|s| add(&s.shape, &mut out));
        out
    }

    /// Where the text of the instruction in a row begins.
    fn x_of(h: &S, rva: u64) -> f32 {
        let (r, i) = (row(h, rva), insn(h, rva));
        let first = i.tokens[0].1.clone();
        let all = texts(h);
        let found = all.iter().find(|(t, p)| r.contains(*p + vec2(0.0, 4.0)) && t.starts_with(&first));
        found.unwrap_or_else(|| panic!("{first} in {r:?} of {all:?}")).1.x
    }

    #[test]
    fn four_states_at_every_width() {
        for w in [280.0, 344.0, 600.0, 1100.0] {
            let mut h = stage(w);
            save(&mut h, &format!("state-none-{w}"));
            stop(&mut h, 1, JE, false, told());
            save(&mut h, &format!("state-stopped-{w}"));
            running(&mut h);
            save(&mut h, &format!("state-running-{w}"));
            past(&mut h);
            save(&mut h, &format!("state-past-{w}"));
        }
    }

    #[test]
    fn a_remark_never_moves_the_instruction() {
        let mut h = stage(600.0);
        let bare = x_of(&h, LOAD);
        stop(&mut h, 1, JE, false, told());
        assert_eq!(remark(&h, LOAD, false), "= 1A4", "it has one now");
        for at in [MAIN, LOAD, JE, HITS, RET] {
            assert_eq!(x_of(&h, at), bare, "{at:X}");
        }
        // Addresses get a digit more on the way through the section, and the text stays where it is.
        look_at(&mut h, TEXT.0 + TEXT.1 - 6);
        assert_eq!(x_of(&h, TEXT.0 + TEXT.1 - 6), bare);
    }

    #[test]
    fn the_inspector_keeps_its_height() {
        let mut h = stage(344.0);
        let last = |h: &S| h.get_by_label_contains("i64: ").rect().top();
        let calls = last(&h);
        for at in [RET, 0x100B, LOAD, HITS, JE, TEXT.0 + 0x900] {
            look_at(&mut h, at);
            assert_eq!(last(&h), calls, "{at:X}");
        }
        stop(&mut h, 1, LOAD, false, told());
        assert_eq!(last(&h), calls);
        assert!(last(&h) + 21.0 <= ABOVE, "all of it fits");
        // The four arguments have the names of the parameters.
        for n in ["name", "mode", "share", "security"] {
            assert!(h.query_by_label_contains(n).is_some(), "{n}");
        }
        save(&mut h, "arguments");
        look_at(&mut h, HEALTH);
        stop(&mut h, 2, HEALTH, false, Batch::default());
        h.hover_at(h.get_by_label_contains("[rbx+8] = ").rect().center());
        h.run_steps(60);
        save(&mut h, "operand");
    }

    /// In the window itself the listing begins at the same place whatever the cursor is on.
    #[test]
    fn the_listing_stays_where_it_is() {
        let mut h = app(Panel::Symbols, Buffer::from_vec(program()));
        let mut tops = vec![];
        for at in [RET, 0x100B, LOAD, DATA.0] {
            go(&mut h, off(at)..off(at) + 1);
            let first = h.get_all_by_role(Role::List).find(|n| n.accesskit_node().label().as_deref() == Some("Instructions")).unwrap().rect();
            tops.push(first.top());
        }
        assert!(tops.windows(2).all(|w| w[0] == w[1]), "{tops:?}");
    }

    #[test]
    fn a_branch_shows_which_way_it_goes() {
        let mut h = stage(344.0);
        stop(&mut h, 1, JE, false, told());
        let dashes = |h: &S| {
            let r = row(h, JE).union(row(h, 0x1036));
            h.output().shapes.iter().filter(|s| matches!(&s.shape, Shape::LineSegment { points, .. } if points.iter().all(|p| r.contains(*p) && p.x < r.left() + 24.0))).count()
        };
        assert!(dashes(&h) > 8, "not taken is dashed");
        save(&mut h, "branch-falls");
        stop(&mut h, 2, JE, true, Batch::default());
        assert_eq!(dashes(&h), 0, "taken is one line");
        save(&mut h, "branch-jumps");
    }

    #[test]
    fn one_remark_the_first_that_applies() {
        let mut h = stage(600.0);
        assert_eq!([LOAD, JE, HITS].map(|at| remark(&h, at, false)), ["", "", ""], "nothing was seen");
        stop(&mut h, 1, TEST, false, told());
        assert_eq!(remark(&h, JE, false), "0 taken, 3 not");
        assert_eq!(remark(&h, LOAD, false), "= 1A4");
        assert_eq!(remark(&h, LOAD, true), "", "the program goes on here, and that is said above");
        // A note comes first, also there.
        let d = &mut h.state_mut().doc;
        Arc::make_mut(&mut d.know).notes.insert(off(LOAD), "opens the save".into());
        d.revision += 1;
        h.run_steps(5);
        assert_eq!([false, true].map(|next| remark(&h, LOAD, next)), ["opens the save"; 2]);
        past(&mut h);
        // The value of the step that is looked at.
        assert_eq!(remark(&h, HEALTH, false), "= 64  100");
        assert_eq!(remark(&h, JE, false), "not taken");
    }

    #[test]
    fn what_touched_the_input_is_underlined() {
        let mut h = stage(600.0);
        past(&mut h);
        let lines = |h: &S, at| {
            let r = row(h, at);
            h.output().shapes.iter().filter(|s| matches!(&s.shape, Shape::LineSegment { points, stroke } if stroke.color == theme::DIM() && points.iter().all(|p| r.contains(*p)))).count()
        };
        assert_eq!(lines(&h, HEALTH), 0);
        h.state_mut().d.past.reached = vec![7..8];
        h.run_steps(5);
        assert_eq!([HEALTH, JMP].map(|at| lines(&h, at)), [1, 0]);
    }

    #[test]
    fn slots_of_the_stack_have_their_names() {
        let mut h = stage(600.0);
        let d = &mut h.state_mut().doc;
        // 28 above the stack pointer, which is 38 below where the function found it.
        Arc::make_mut(&mut d.know).slots.insert((FILE + MAIN, -0x10), ("handle".into(), "u64".into()));
        d.revision += 1;
        h.run_steps(5);
        assert!(texts(&h).iter().any(|t| t.0.contains("[rsp+handle]")), "{:?}", texts(&h));
        assert!(!insn(&h, 0x101E).text().contains("handle"), "copies have the number");
    }

    const KEPT: u64 = SP + 0x28;
    const KEPT_END: u64 = KEPT + 8;
    const NOWHERE: [u64; 0] = [];

    fn with_a_name(width: f32) -> S {
        let mut h = stage(width);
        let d = &mut h.state_mut().doc;
        Arc::make_mut(&mut d.know).slots.insert((FILE + MAIN, -0x10), ("handle".into(), "Player*".into()));
        d.revision += 1;
        h.run_steps(5);
        h
    }

    /// The middle of `what` in the row of an instruction.
    fn on(h: &S, rva: u64, what: &str) -> Pos2 {
        let r = row(h, rva);
        let all = texts(h);
        let (t, p) = all.iter().find(|(t, p)| r.contains(*p + vec2(0.0, 4.0)) && t.contains(what)).unwrap_or_else(|| panic!("{what} in {r:?} of {all:?}"));
        let cw = h.ctx.fonts_mut(|f| f.glyph_width(&theme::mono(12.0), '0'));
        let from = t[..t.find(what).unwrap()].chars().count() as f32;
        pos2(p.x + (from + what.chars().count() as f32 / 2.0) * cw, r.center().y)
    }

    fn touch(h: &mut S, at: Pos2, modifiers: egui::Modifiers) -> Vec<u64> {
        h.state_mut().actions.clear();
        h.hover_at(at);
        h.run_steps(3);
        for pressed in [true, false] {
            h.event_modifiers(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers }, modifiers);
            h.step();
        }
        h.run_steps(4);
        h.state().actions.iter().filter_map(|a| if let Action::GotoAddress(to) = a { Some(*to) } else { None }).collect()
    }

    /// Where something is lit, by the instruction in whose row it is.
    fn lit(h: &S) -> usize {
        h.output().shapes.iter().filter(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == theme::fade(theme::LINK(), 0.2))).count()
    }

    #[test]
    fn a_name_leads_to_what_it_holds_and_the_brackets_to_where_it_is() {
        let mut h = with_a_name(600.0);
        // Not the instruction the program is at, but in the same function.
        stop(&mut h, 1, HEALTH, false, Batch::default());
        let none = egui::Modifiers::NONE;
        let at = on(&h, 0x101E, "handle");
        assert_eq!(touch(&mut h, at, none), [PLAYER]);
        assert_eq!(h.state().doc.view.cursor, off(0x101E), "the way back leads to the instruction");
        save(&mut h, "part-name");
        let at = on(&h, 0x101E, "[");
        assert_eq!(touch(&mut h, at, none), [KEPT]);
        // What `rax` was back then is not known, and so nothing is said about it.
        let at = on(&h, 0x101E, "rax");
        assert_eq!(touch(&mut h, at, egui::Modifiers::COMMAND), NOWHERE);
        // Of the next instruction everything is.
        let at = on(&h, HEALTH, "rbx");
        assert_eq!(touch(&mut h, at, none), NOWHERE, "it only lights up");
        assert_eq!(touch(&mut h, at, egui::Modifiers::COMMAND), [PLAYER]);
        let at = on(&h, HEALTH, "[");
        assert_eq!(touch(&mut h, at, none), [PLAYER + 8]);
    }

    #[test]
    fn nothing_is_made_up_about_other_functions() {
        let mut h = with_a_name(600.0);
        let none = egui::Modifiers::NONE;
        let at = on(&h, 0x101E, "handle");
        assert_eq!(touch(&mut h, at, none), NOWHERE, "there is no program");
        assert_eq!(lit(&h), 1);
        stop(&mut h, 1, FN_HIT, false, Batch::default());
        look_at(&mut h, 0x101E);
        let at = on(&h, 0x101E, "handle");
        assert_eq!(touch(&mut h, at, none), NOWHERE, "the stack pointer is that of another function");
        assert_eq!(h.state().doc.disasm.light.at, off(0x101E));
    }

    /// What a right click offers there.
    fn offered(h: &mut S, at: Pos2) -> Vec<String> {
        h.hover_at(at);
        h.run_steps(3);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
            h.step();
        }
        h.run_steps(20);
        let all = texts(h).into_iter().map(|t| t.0).filter(|t| t.starts_with("Go to ")).collect();
        h.key_press(egui::Key::Escape);
        h.run_steps(20);
        all
    }

    /// The place of a pointer that no register has a part in is always known, wherever the program is, and
    /// the name of it offers the same as the brackets around it.
    #[test]
    fn a_call_through_a_pointer_always_leads_there() {
        let mut h = stage(600.0);
        let none = egui::Modifiers::NONE;
        look_at(&mut h, FN_THROUGH);
        for what in ["loader", "["] {
            let at = on(&h, FN_THROUGH, what);
            assert_eq!(offered(&mut h, at), ["Go to where loader is"], "{what}, no program");
            touch(&mut h, at, none);
            assert!(h.state().actions.iter().any(|a| matches!(a, Action::Goto(o) if *o == off(LOADER))), "{what}: {:?}", h.state().actions);
        }
        // In the function itself, and in another one.
        for ip in [FN_THROUGH, HEALTH, FN_HIT] {
            stop(&mut h, ip, ip, false, Batch::default());
            look_at(&mut h, FN_THROUGH);
            for (what, to) in [("loader", FN_LOAD), ("[", LOADER)] {
                let at = on(&h, FN_THROUGH, what);
                assert_eq!(offered(&mut h, at), ["Go to what loader holds", "Go to where loader is"], "{what}, stopped at {ip:X}");
                assert_eq!(touch(&mut h, at, none), [BASE + to], "{what}, stopped at {ip:X}");
            }
        }
    }

    #[test]
    fn a_register_lights_up_wherever_it_is_used() {
        let mut h = with_a_name(600.0);
        let none = egui::Modifiers::NONE;
        let at = on(&h, HEALTH, "eax");
        touch(&mut h, at, none);
        let seen = lit(&h);
        // mov [..],rax; test rax,rax; mov rax,[rbx]; call [rax+18h]; mov eax,[rbx+8]; xor eax,eax
        assert_eq!(seen, 8, "with all its parts, and only in this function");
        save(&mut h, "part-register");
        let at = row(&h, 0x1010).left_center() + vec2(60.0, 0.0);
        touch(&mut h, at, none);
        assert_eq!(lit(&h), 0, "a click elsewhere ends it");
    }

    #[test]
    fn a_part_has_its_card_and_its_menu() {
        let mut h = with_a_name(600.0);
        stop(&mut h, 1, HEALTH, false, Batch::default());
        let at = on(&h, 0x101E, "handle");
        h.hover_at(at);
        h.run_steps(60);
        let said: Vec<String> = texts(&h).into_iter().map(|t| t.0).collect();
        for want in ["Player*", "As it is now, not when this ran", "Click the name for what it holds, the brackets for where it is"] {
            assert!(said.iter().any(|t| t == want), "{want} in {said:?}");
        }
        save(&mut h, "part-card");
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
            h.step();
        }
        h.run_steps(20);
        save(&mut h, "part-menu");
        h.state_mut().actions.clear();
        h.get_by_label("Stop when it is written").click();
        h.run_steps(5);
        let set = h.state().actions.iter().any(|a| matches!(a, Action::Stop { places, .. } if places[..] == [(Place::Address(KEPT), Trigger::Write(8))]));
        assert!(set, "{:?}", h.state().actions);
    }

    #[test]
    fn a_seen_target_becomes_part_of_the_instruction() {
        let mut h = stage(600.0);
        assert!(texts(&h).iter().any(|t| t.0 == "call [rax+0x18]" || t.0 == "call [rax+18h]" || t.0.starts_with("call [rax+")), "{:?}", texts(&h));
        stop(&mut h, 1, TEST, false, told());
        look_at(&mut h, HITS);
        assert!(texts(&h).iter().any(|t| t.0.starts_with("call [rax+") && t.0.ends_with(" → Player::hit")));
        assert!(insn(&h, HITS).text().contains("qword ptr"), "copies have all of it");
        assert_eq!(h.state().doc.follow_target(), Some(off(FN_HIT)));
        h.get_by_label(&format!("Follow to {:X}", off(FN_HIT))).click();
        h.run_steps(4);
        assert!(h.state().actions.iter().any(|a| matches!(a, Action::Goto(o) if *o == off(FN_HIT))));
        // Other bytes there mean that nothing was seen at them.
        let d = &mut h.state_mut().doc;
        d.buffer.overwrite(off(HITS) + 2, &[0x20], false);
        h.run_steps(5);
        assert_eq!(h.state().doc.follow_target(), None);
    }

    #[test]
    fn the_card_says_the_rest() {
        let mut h = stage(600.0);
        let c = card(&h, LOAD);
        assert!(c[0].starts_with(&format!("{:X}", FILE + LOAD)), "{c:?}");
        stop(&mut h, 1, HEALTH, false, told());
        let c = card(&h, HEALTH);
        assert!(c[0].starts_with(&format!("{:X}", BASE + HEALTH)), "{c:?}");
        assert!(c.iter().any(|l| l.contains("5F")), "{c:?}");
        assert!(c.iter().any(|l| l == "Last written by Player::hit"), "{c:?}");
        let c = card(&h, HITS);
        assert!(c.iter().any(|l| l == "Seen 3 times"), "{c:?}");
        // The code around it is another, while the instruction itself still is what it was.
        let d = &mut h.state_mut().doc;
        d.buffer.overwrite(off(HEALTH) + 2, &[0x0C], false);
        assert!(card(&h, HITS).iter().any(|l| l == "Seen before the code around it was changed"));
        undo(&mut h);
        past(&mut h);
        let c = card(&h, HEALTH);
        assert!(c.iter().any(|l| l == "64, 5F, 5A, 55, 50, 2 more"), "{c:?}");
        // What is in memory now explains nothing about then, and says so.
        let i = insn(&h, HEALTH);
        let operands: Vec<Vec<String>> = with(&h, |ev| (0..4).map(|n| card::of(ev, &i, Some(n)).iter().map(|l| plain(l)).collect()).collect());
        assert!(operands.iter().flatten().any(|l| l == "In memory now, not then"), "{operands:?}");
    }

    #[test]
    fn every_row_has_a_spoken_name() {
        let mut h = stage(344.0);
        stop(&mut h, 1, JE, false, told());
        for i in &h.state().doc.disasm.insns {
            if i.va < FILE + 0x103D {
                assert!(h.query_by_label(&name(i)).is_some(), "{}", name(i));
            }
        }
        let label = name(&insn(&h, JE));
        let next = h.get_by_label(&label);
        let said = next.accesskit_node().data().description().unwrap_or_default().to_string();
        assert!(!said.is_empty(), "what it is about to do is read out");
        let label = name(&insn(&h, LOAD));
        let call = h.get_by_label(&label);
        assert_eq!(call.accesskit_node().data().description(), Some("= 1A4"));
        for n in h.get_all_by_role(Role::Button) {
            assert!(n.accesskit_node().label().is_some_and(|l| !l.is_empty()), "{n:?}");
        }
    }

    #[test]
    fn a_breakpoint_that_only_logs_is_a_diamond() {
        let mut h = stage(344.0);
        let place = || Place::Module("game.exe".into(), HITS);
        for then in [Then::Stop, Then::Log] {
            let mut v = view(1, JE, false);
            v.revision = 1 + (then == Then::Log) as u64;
            v.breakpoints = vec![Armed { id: 1, spec: Breakpoint { then, ..Breakpoint::at(place()) }, address: Some(BASE + HITS), hits: 0, error: String::new() }];
            let s = h.state_mut();
            s.d.state.stand_in = Some(StandIn::new(v, Some(laid())));
            s.doc.points = vec![hexed::ui::doc::Point { at: off(HITS), watch: None, on: true, conditional: false, logs: then == Then::Log }];
            look_at(&mut h, JE);
            let r = row(&h, HITS);
            let diamond = h.output().shapes.iter().any(|s| matches!(&s.shape, Shape::Path(p) if p.closed && p.points.len() == 4 && p.points.iter().all(|q| r.contains(*q))));
            assert_eq!(diamond, then == Then::Log);
        }
        save(&mut h, "logging");
    }

    /// A card opens for whoever points, not for code that moves under the pointer.
    #[test]
    fn a_card_waits_for_the_pointer() {
        let mut h = stage(900.0);
        stop(&mut h, 1, TEST, false, told());
        let shown = |h: &S| texts(h).iter().any(|t| t.0.starts_with("Seen 3 times"));
        h.hover_at(row(&h, HITS).center());
        h.run_steps(60);
        assert!(shown(&h));
        save(&mut h, "card");
        stop(&mut h, 2, JE, false, Batch::default());
        h.run_steps(60);
        assert!(!shown(&h), "nobody pointed at it since");
        h.hover_at(row(&h, HITS).center() + vec2(9.0, 0.0));
        h.run_steps(60);
        assert!(shown(&h));
    }

    #[test]
    fn a_thousand_quick_stops_leave_nothing_moving() {
        let mut h = stage(344.0);
        for n in 1..=1000 {
            let at = [MAIN, 0x100B, LOAD, JE, HITS, RET][n as usize % 6];
            let s = h.state_mut();
            s.d.state.stand_in = Some(StandIn::new(view(n, at, false), Some(laid())));
            s.doc.next = Some(off(at));
            s.doc.pick(off(at)..off(at) + 1);
            h.step();
        }
        // The marker is where the program is, without a slide.
        let rest = h.run_ok();
        assert!(rest.is_some_and(|n| n < 30), "{rest:?}");
        let calm = |h: &S| h.output().viewport_output.values().all(|v| v.repaint_delay > Duration::from_secs(1));
        assert!(calm(&h), "nothing asks for another frame");
    }

    // ------------------------------------------------------------- In the window

    fn open() -> H {
        let mut b = Buffer::from_vec(program());
        b.path = Some("C:/samples/game.exe".into());
        let mut h = app(Panel::Symbols, b);
        learn(&mut h, |k| k.image = Some(named_parts()));
        go(&mut h, off(MAIN)..off(MAIN) + 1);
        h
    }

    /// A made-up program, with the file in front.
    fn begin(h: &mut H, program: StandIn) {
        h.state_mut().debug.state.stand_in = Some(program);
        settle(h, 20);
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Activate(0));
        settle(h, 20);
    }

    fn listed(h: &H, rva: u64) -> Rect {
        h.get_by_label(&name(&doc(h).insn_at(off(rva)).unwrap())).rect()
    }

    fn bytes_at(h: &H, rva: u64, n: u64) -> Vec<u8> {
        doc(h).buffer.view().slice(off(rva)..off(rva) + n).into_owned()
    }

    /// Rows of the menu that is open.
    fn menu(h: &H) -> Vec<String> {
        h.get_all_by_role(Role::Button).filter(|n| (n.rect().width() - 270.0).abs() < 14.0 && n.rect().height() < 30.0).filter_map(|n| n.accesskit_node().label()).filter(|l| !l.starts_with("Stack ")).collect()
    }

    #[test]
    fn the_menu_is_short_in_every_state() {
        for state in ["none", "stopped", "running", "past"] {
            let mut h = open();
            if state != "none" {
                let past = Past { stop: 1, thread: 1, reason: Reason::Step, registers: view(1, LOAD, false).registers, frames: [].into(), stack: (SP, [0; 64].into()), modules: modules(), regions: view(1, LOAD, false).regions };
                let batch = Batch { stops: [past].into(), ..told() };
                begin(&mut h, StandIn { batch, ..StandIn::new(view(2, JE, false), Some(laid())) });
            }
            match state {
                "running" => begin(&mut h, StandIn::new(View { status: Status::Running, ..view(3, JE, false) }, Some(laid()))),
                "past" => {
                    let ctx = h.ctx.clone();
                    h.state_mut().act(&ctx, Action::Look(When::Stop(1)));
                    settle(&mut h, 20);
                    assert_eq!(h.state().debug.told.moment.as_ref().unwrap().when, When::Stop(1));
                }
                _ => {}
            }
            for at in [MAIN, LOAD, JE, HITS] {
                let r = listed(&h, at);
                click_at(&mut h, r.center(), PointerButton::Secondary);
                settle(&mut h, 20);
                let m = menu(&h);
                assert!((3..=12).contains(&m.len()), "{state} {at:X}: {m:?}");
                let has = |label: &str| m.iter().any(|l| l == label);
                assert_eq!(has("Follow target"), at != MAIN && (at != HITS || state != "none"), "{state} {at:X}: {m:?}");
                // What the program is about to do has yet to leave anything to keep.
                let about = match state {
                    "stopped" => JE,
                    "past" => LOAD,
                    _ => 0,
                };
                assert_eq!(has("Keep as note"), state != "none" && at != about && (at == LOAD || at == JE), "{state} {at:X}: {m:?}");
                if at == JE {
                    shot(&mut h, &format!("listing-menu-{state}"));
                }
                if at == LOAD && state == "stopped" {
                    click(&mut h, "Keep as note");
                    assert!(last(&h).iter().any(|a| matches!(a, Action::KeepNote(va, s) if *va == FILE + LOAD && s == "= 1A4")), "{:?}", last(&h));
                } else {
                    press(&mut h, Key::Escape);
                }
                assert!(menu(&h).is_empty(), "closed again");
            }
        }
    }

    #[test]
    fn the_listing_is_a_place_to_work_in() {
        let mut h = open();
        let ctx = h.ctx.clone();
        let before = doc(&h).buffer.generation;
        h.state_mut().act(&ctx, Action::Reveal(Shown::Disassembly));
        settle(&mut h, 10);
        let at = |h: &H| doc(h).view.cursor;
        press(&mut h, Key::ArrowDown);
        assert_eq!(at(&h), off(0x1004), "by instruction, not by byte");
        press(&mut h, Key::ArrowDown);
        press(&mut h, Key::ArrowUp);
        assert_eq!(at(&h), off(0x1004));
        press(&mut h, Key::End);
        assert!(at(&h) >= off(RET) && at(&h) < off(FN_LOAD), "{:X}", at(&h));
        press(&mut h, Key::Home);
        assert_eq!(at(&h), off(MAIN));
        press(&mut h, Key::PageDown);
        assert!(at(&h) > off(0x1010));
        press(&mut h, Key::PageUp);
        assert_eq!(at(&h), off(MAIN));
        // Digits write nothing here, and the function before is one key away.
        typed(&mut h, "90");
        assert_eq!(doc(&h).buffer.generation, before);
        go(&mut h, off(LOAD)..off(LOAD) + 1);
        press(&mut h, Key::Enter);
        assert_eq!(at(&h), off(FN_LOAD));
        press(&mut h, Key::ArrowUp);
        assert_eq!(at(&h), off(FN_LOAD) - 1);
        // A click leaves the keys here for who had them here, and Shift+Tab gives them to the bytes.
        go(&mut h, off(MAIN)..off(MAIN) + 1);
        let r = listed(&h, LOAD);
        click_at(&mut h, r.center(), PointerButton::Primary);
        press(&mut h, Key::ArrowDown);
        assert_eq!(at(&h), off(0x101E));
        h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
        settle(&mut h, 14);
        press(&mut h, Key::ArrowRight);
        assert_eq!(at(&h), off(0x101E) + 1);
        // Also who worked in the bytes is where the click was, and the keys go by instruction there.
        let r = listed(&h, LOAD);
        click_at(&mut h, r.center(), PointerButton::Primary);
        press(&mut h, Key::ArrowDown);
        assert_eq!(at(&h), off(0x101E));
    }

    #[test]
    fn an_instruction_is_typed_anew_in_its_row() {
        let mut h = open();
        go(&mut h, off(JE)..off(JE) + 1);
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::Rewrite);
        settle(&mut h, 10);
        shot(&mut h, "listing-rewrite");
        let before = bytes_at(&h, JE, 5);
        typed(&mut h, "no such thing");
        shot(&mut h, "listing-rewrite-error");
        press(&mut h, Key::Enter);
        assert_eq!(bytes_at(&h, JE, 5), before);
        press(&mut h, Key::Backspace);
        press(&mut h, Key::Escape);
        h.get_by_label(&name(&doc(&h).insn_at(off(JE)).unwrap()));
        assert_eq!(bytes_at(&h, JE, 5), before);
    }

    /// The boxes show what the list shows at a stop, and an instruction can be typed anew in them too.
    #[test]
    fn a_stop_is_shown_in_the_graph() {
        let mut h = open();
        h.state_mut().settings.graph = true;
        go(&mut h, off(JE)..off(JE) + 1);
        begin(&mut h, StandIn { batch: told(), ..StandIn::new(view(1, JE, false), Some(laid())) });
        settle(&mut h, 40);
        assert!(matches!(h.state().doc().unwrap().disasm.graph, Some(Ok(_))));
        shot(&mut h, "graph-stopped");
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::Rewrite);
        settle(&mut h, 10);
        typed(&mut h, "jne 0");
        shot(&mut h, "graph-rewrite");
        press(&mut h, Key::Escape);
        assert!(matches!(h.state().doc().unwrap().disasm.graph, Some(Ok(_))));
    }

    #[test]
    fn the_map_has_a_lane_for_what_ran() {
        let mut h = open();
        let lane = |h: &H| {
            let map = h.state().panes.rect(Shown::Map.id()).unwrap().1;
            h.output().shapes.iter().filter(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == theme::DIM() && (r.rect.width() - 3.0).abs() < 0.01 && map.contains(r.rect.center()))).count()
        };
        assert_eq!(lane(&h), 0);
        begin(&mut h, StandIn { batch: told(), ..StandIn::new(view(1, JE, false), Some(laid())) });
        assert!(lane(&h) > 0);
        shot(&mut h, "listing-stopped");
    }

    fn put(h: &mut S, rva: u64, code: &[u8]) {
        h.state_mut().doc.buffer.overwrite(off(rva), code, false);
        h.run_steps(3);
    }

    /// The program stands at `rva`, with this code in its file and in its memory.
    fn stop_in(h: &mut S, rva: u64, code: &[(u64, &[u8])], batch: Batch) {
        let mut file = program();
        for (at, c) in code {
            put(h, *at, c);
            file[off(*at) as usize..][..c.len()].copy_from_slice(c);
        }
        let mem: SharedMemory = Arc::new(Laid { file, image: named_parts() });
        let s = h.state_mut();
        s.d.state.stand_in = Some(StandIn { batch, ..StandIn::new(view(1, rva, false), Some(mem)) });
        s.doc.next = Some(off(rva));
        look_at(h, rva);
    }

    /// Lines in the margin beside these rows that are drawn from end to end.
    fn lines_beside<'a>(h: &'a S, r: Rect) -> impl Iterator<Item = &'a Vec<Pos2>> {
        h.output().shapes.iter().filter_map(move |s| match &s.shape {
            Shape::Path(p) if !p.closed && p.points.iter().any(|q| r.contains(*q)) && p.points.iter().all(|q| q.x < r.left() + 24.0) => Some(&p.points),
            _ => None,
        })
    }

    #[test]
    fn rows_beside_a_step_are_of_its_round() {
        let mut h = stage(344.0);
        past(&mut h);
        // Step 7 is in the first round. The step nearest to it is the call of the second.
        assert_eq!([LOAD, 0x101E, TEST, JE].map(|at| remark(&h, at, false)), ["= 1A4  420", "= 1A4  420", "= 1A4  420", "not taken"]);
        let mut early = h.state_mut().d.told.moment.take().unwrap();
        early.when = When::Step(3);
        h.state_mut().d.told.moment = Some(early);
        h.run_steps(5);
        assert_eq!(remark(&h, HEALTH, false), "", "that has yet to run");
    }

    #[test]
    fn an_earlier_stop_knows_nothing_of_what_came_after() {
        let mut h = stage(600.0);
        let past = |n: u64, ip| Past { stop: n, thread: 1, reason: Reason::Step, registers: view(n, ip, false).registers, frames: [].into(), stack: (SP, [0; 64].into()), modules: modules(), regions: view(n, ip, false).regions };
        let call = || What::Call { to: spot(FN_LOAD), name: None, args: [0; 6], kinds: [Kinds::UNKNOWN; 6], texts: vec![].into() };
        let back = |call, value| What::Return { call, value, kind: Kinds::of(Kinds::SMALL), error: 0 };
        let told = |stop, seq, what| Entry { stop, ..Entry::of(seq, spot(LOAD), what) };
        // The second call is made before the second stop and returns before the third.
        let stops = [vec![told(1, 0, call()), told(1, 1, back(0, 0x120))], vec![told(2, 2, call())], vec![told(3, 3, back(2, 0x1A4))]];
        for (n, entries) in (1..).zip(stops) {
            stop(&mut h, n, 0x101E, false, Batch { entries, stops: [past(n, 0x101E)].into(), modules: modules(), ..Default::default() });
        }
        assert_eq!(remark(&h, LOAD, false), "= 1A4");
        assert!(h.state_mut().d.look_at(When::Stop(1)));
        h.run_steps(5);
        assert_eq!(remark(&h, LOAD, false), "= 120");
        assert!(!card(&h, LOAD).iter().any(|l| l.contains("1A4")), "{:?}", card(&h, LOAD));
        assert!(h.state_mut().d.look_at(When::Stop(2)));
        h.run_steps(5);
        assert!(!remark(&h, LOAD, false).contains("1A4"), "{}", remark(&h, LOAD, false));
    }

    #[test]
    fn rows_change_with_the_processor() {
        let mut h = stage(600.0);
        for arch in [Arch::Arm64, Arch::X86] {
            h.state_mut().doc.disasm.arch = Some(arch);
            h.run_steps(10);
            let i = h.state().doc.disasm.insns[1].text();
            assert!(texts(&h).iter().any(|t| t.0 == i), "no {i} in {:?}", texts(&h));
        }
    }

    /// Enter goes where the call went, not to the pointer it went through.
    #[test]
    fn a_call_through_a_pointer_leads_to_the_function() {
        let mut h = stage(600.0);
        let slot = DATA.0 + 0x200;
        let mut c = vec![0xFF, 0x15];
        c.extend(((slot as i64 - (HITS as i64 + 6)) as i32).to_le_bytes());
        c.extend([0x90; 3]);
        stop_in(&mut h, TEST, &[(HITS, &c)], told());
        look_at(&mut h, HITS);
        assert_eq!(h.state().doc.follow_target(), Some(off(FN_HIT)));
        let r = row(&h, HITS);
        for (label, to) in [("the function", FN_HIT), ("the pointer", slot)] {
            assert!(h.query_by_label(&format!("Follow to {:X}", off(to))).is_some(), "{label} can be clicked");
        }
        h.state_mut().actions.clear();
        let at = pos2(r.right() - 40.0, r.center().y);
        h.hover_at(at);
        for pressed in [true, false, true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        assert!(h.state().actions.iter().any(|a| matches!(a, Action::Goto(o) if *o == off(FN_HIT))), "{:?}", h.state().actions);
    }

    /// The file with one more function, from `from` to `to`, of `mov eax,1` with a `ret` at the end.
    fn long(h: &mut H, from: u64, to: u64) {
        let n = (to - from) as usize;
        let mut code: Vec<u8> = [0xB8, 1, 0, 0, 0].into_iter().cycle().take((n - 1) / 5 * 5).collect();
        code.resize(n - 1, 0x90);
        code.push(0xC3);
        h.state_mut().docs[0].buffer.overwrite(off(from), &code, false);
        settle(h, 20);
        learn(h, |k| {
            let names = [("main", MAIN), ("long", from), ("after", to)].map(|(n, at)| symbol(n, FILE + at, Source::User, ""));
            k.image = Some(Arc::new(image::parse(&program()).unwrap().with_symbols(names.to_vec())));
        });
    }

    #[test]
    fn keys_reach_what_is_not_loaded() {
        let mut h = open();
        let (from, to) = (0x2000, 0x6000);
        long(&mut h, from, to);
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Reveal(Shown::Disassembly));
        go(&mut h, off(from)..off(from) + 1);
        let at = |h: &H| doc(h).view.cursor;
        press(&mut h, Key::End);
        assert_eq!(at(&h), off(to) - 1, "the end of the function, not of what is loaded");
        listed(&h, to - 1);
        // Beyond the furthest that decoding looks back for a function.
        let middle = from + 5 * 1500;
        go(&mut h, off(middle)..off(middle) + 1);
        press(&mut h, Key::Home);
        assert_eq!(at(&h), off(from));
        listed(&h, from);
        go(&mut h, off(middle)..off(middle) + 1);
        press(&mut h, Key::PageUp);
        let up = off(middle) - at(&h);
        assert!(up >= 25 && up.is_multiple_of(5), "a page of whole instructions, not {up} bytes");
        press(&mut h, Key::PageDown);
        assert_eq!(at(&h), off(middle));
        // From the start of a function into the one before.
        go(&mut h, off(to)..off(to) + 1);
        press(&mut h, Key::PageUp);
        assert!(at(&h) < off(to) - 5 && at(&h) >= off(from), "{:X}", at(&h));
        go(&mut h, off(MAIN)..off(MAIN) + 1);
        press(&mut h, Key::PageUp);
        assert_eq!(at(&h), off(MAIN), "there is no code before the first section");
    }

    #[test]
    fn keys_go_on_behind_the_longest_listing() {
        let mut h = app(Panel::Symbols, Buffer::from_vec(vec![0x90; 60_000]));
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Reveal(Shown::Disassembly));
        settle(&mut h, 5);
        // As someone leaves it who has scrolled for long.
        let d = doc_mut(&mut h);
        d.disasm.insns = hexed::re::disasm::disassemble(d.buffer.view(), None, d.mode(), 0, 19_990);
        d.pick(19_980..19_981);
        d.disasm.scroll_to = Some(19_980);
        settle(&mut h, 60);
        for n in 1..=30 {
            press(&mut h, Key::ArrowDown);
            assert_eq!(doc(&h).view.cursor, 19_980 + n);
        }
        assert!(doc(&h).disasm.insns.len() <= 20_000, "it does not grow for ever");
        let row = h.get_by_role_and_label(Role::Button, "4E2A nop").rect();
        assert!(h.state().panes.rect(Shown::Disassembly.id()).unwrap().1.contains(row.center()), "it is in sight");
    }

    fn wheel(h: &mut H, at: Pos2, y: f32) {
        h.hover_at(at);
        h.event(Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE });
        settle(h, 40);
    }

    /// Where fields are that hold this text.
    fn fields(h: &H, text: &str) -> Vec<Rect> {
        h.query_all_by_role(Role::TextInput).filter(|n| n.accesskit_node().value().is_some_and(|v| v.contains(text))).map(|n| n.rect()).collect()
    }

    #[test]
    fn a_field_opens_where_nothing_was_in_sight() {
        for hidden in [false, true] {
            let mut h = open();
            go(&mut h, off(JE)..off(JE) + 1);
            let r = listed(&h, JE);
            let ctx = h.ctx.clone();
            if hidden {
                h.state_mut().panes.edit(|l| l.close(Shown::Disassembly.id()));
                settle(&mut h, 20);
            } else {
                wheel(&mut h, r.center(), -2400.0);
            }
            assert!(h.query_by_label(&name(&doc(&h).insn_at(off(JE)).unwrap())).is_none(), "out of sight");
            h.state_mut().run(&ctx, Cmd::Rewrite);
            settle(&mut h, 40);
            let f = fields(&h, "je");
            let pane = h.state().panes.rect(Shown::Disassembly.id()).unwrap().1;
            assert!(f.len() == 1 && pane.contains_rect(f[0]), "hidden {hidden}: {f:?} in {pane:?}");
            typed(&mut h, "nop");
            assert_eq!(fields(&h, "nop").len(), 1, "and has the keyboard");
        }
    }

    #[test]
    fn scrolling_leaves_the_field_open() {
        let mut h = open();
        go(&mut h, off(JE)..off(JE) + 1);
        let r = listed(&h, JE);
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::Rewrite);
        settle(&mut h, 10);
        typed(&mut h, "jmp 1400");
        wheel(&mut h, r.center() + vec2(0.0, 60.0), -2400.0);
        let pane = h.state().panes.rect(Shown::Disassembly.id()).unwrap().1;
        assert!(!pane.intersects(fields(&h, "jmp 1400")[0]), "scrolled away");
        // Whoever types on sees what is typed.
        typed(&mut h, "01000");
        settle(&mut h, 40);
        assert!(pane.contains_rect(fields(&h, "jmp 140001000")[0]));
        press(&mut h, Key::Escape);
        assert!(fields(&h, "jmp").is_empty());
    }

    #[test]
    fn a_field_opens_in_the_listing_that_was_asked() {
        use hexed::ui::panes::{Do, Side};
        let mut h = open();
        go(&mut h, off(JE)..off(JE) + 1);
        let ctx = h.ctx.clone();
        let act = |h: &mut H, a: Action| {
            h.state_mut().act(&ctx, a);
            settle(h, 20);
        };
        act(&mut h, Action::Reveal(Shown::Disassembly));
        act(&mut h, Action::Panes(Do::Pin));
        let pinned = h.state().panes.focused().unwrap().id;
        act(&mut h, Action::Panes(Do::Move(Side::Left)));
        act(&mut h, Action::Reveal(Shown::Disassembly));
        let other = h.state().panes.layout().follower(Shown::Disassembly).unwrap().id;
        for id in [pinned, other, pinned] {
            let r = h.state().panes.rect(id).unwrap().1;
            // Beside the rows, which gives the listing the keyboard.
            click_at(&mut h, r.min + vec2(40.0, 10.0), PointerButton::Primary);
            h.key_press_modifiers(Modifiers::SHIFT, Key::F2);
            settle(&mut h, 20);
            let f = fields(&h, "je");
            assert!(f.len() == 1 && r.contains(f[0].center()), "asked in {id} at {r:?}, field at {f:?}");
            press(&mut h, Key::Escape);
        }
    }

    #[test]
    fn a_breakpoint_that_only_logs_looks_it_before_the_start() {
        let mut h = open();
        h.state_mut().settings.theme = "hexed".into();
        let at = Place::Module("game.exe".into(), HITS);
        h.state_mut().debug.breakpoints.push(Breakpoint { then: Then::Log, ..Breakpoint::at(at) });
        settle(&mut h, 10);
        let r = listed(&h, HITS);
        assert!(h.output().shapes.iter().any(|s| matches!(&s.shape, Shape::Path(p) if p.closed && p.points.len() == 4 && p.points.iter().all(|q| r.contains(*q)))));
    }

    /// The name of a slot, if `code` at the start of `main` reaches it with its last instruction.
    fn slot(code: &[u8], at: i32) -> bool {
        let mut h = stage(600.0);
        put(&mut h, MAIN, code);
        let d = &mut h.state_mut().doc;
        Arc::make_mut(&mut d.know).slots.insert((FILE + MAIN, at), ("handle".into(), "u64".into()));
        d.revision += 1;
        h.run_steps(5);
        texts(&h).iter().any(|t| t.0.contains("handle"))
    }

    #[test]
    fn a_slot_has_a_name_only_where_the_pointer_is_known() {
        // push rbp; mov rbp,rsp; and rsp,-20h; sub rsp,40h; then mov [rsp+20h],rax or mov [rbp-8],rax
        let round = [0x55, 0x48, 0x89, 0xE5, 0x48, 0x83, 0xE4, 0xE0, 0x48, 0x83, 0xEC, 0x40];
        assert!(!slot(&[&round[..], &[0x48, 0x89, 0x44, 0x24, 0x20]].concat(), -0x28), "nobody knows where a rounded pointer is");
        assert!(slot(&[&round[..], &[0x48, 0x89, 0x45, 0xF8]].concat(), -0x10), "the frame pointer is where it was");
        // push rbp; mov rbp,rsp; pop rbp; mov [rbp-8],rax
        assert!(!slot(&[0x55, 0x48, 0x89, 0xE5, 0x5D, 0x48, 0x89, 0x45, 0xF8], -0x10), "it is the caller's again");
        // sub rsp,28h; add rsp,28h; ret; mov [rsp+20h],rax
        assert!(slot(&[0x48, 0x83, 0xEC, 0x28, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0x48, 0x89, 0x44, 0x24, 0x20], -8), "behind a return the frame is there again");
        // je over the frame: test rcx,rcx; je +9; sub rsp,28h; add rsp,28h; ret; mov [rsp+8],rcx
        assert!(slot(&[0x48, 0x85, 0xC9, 0x74, 9, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0x48, 0x89, 0x4C, 0x24, 8], 8), "unless a jump came here before there was one");
    }

    /// Functions are walked through once, not for each of their rows at each stop.
    #[test]
    fn names_of_slots_cost_nothing_far_down_a_function() {
        let time = |slots: bool| {
            let mut h = stage(344.0);
            // 60 KB of mov [rsp+28h],rax
            let code: Vec<u8> = [0x48, 0x89, 0x44, 0x24, 0x28].into_iter().cycle().take(0xF000).collect();
            put(&mut h, 0x2000, &code);
            let d = &mut h.state_mut().doc;
            let names = [("main", MAIN), ("long", 0x2000)].map(|(n, at)| symbol(n, FILE + at, Source::User, ""));
            let img = Arc::new(image::parse(&program()).unwrap().with_symbols(names.to_vec()));
            d.image = Some(img.clone());
            let k = Arc::make_mut(&mut d.know);
            k.image = Some(img);
            if slots {
                k.slots.insert((FILE + 0x2000, 0x28), ("handle".into(), "u64".into()));
            }
            d.revision += 1;
            let at = |n: u64| 0x2000 + 5 * (12_000 + n % 20);
            stop(&mut h, 1, at(1), false, Batch::default());
            assert_eq!(texts(&h).iter().any(|t| t.0.contains("handle")), slots);
            let mut times: Vec<_> = (2..62)
                .map(|n| {
                    let s = h.state_mut();
                    s.d.state.stand_in = Some(StandIn::new(view(n, at(n), false), Some(laid())));
                    s.doc.next = Some(off(at(n)));
                    s.doc.pick(off(at(n))..off(at(n)) + 1);
                    let start = Instant::now();
                    h.step();
                    start.elapsed()
                })
                .collect();
            times.sort();
            times[30]
        };
        let (without, with) = (time(false), time(true));
        println!("a frame with a new stop takes {without:?}, with names {with:?}");
        assert!(with < without * 2, "{without:?}, with names {with:?}");
    }

    #[test]
    fn a_branch_out_of_the_listing_shows_which_way_it_goes() {
        let mut h = stage(600.0);
        // jne, far ahead or back to what is not loaded
        for (n, to) in [(0u64, 0x9000i32), (1, 0x1040)] {
            let mut c = vec![0x0F, 0x85];
            c.extend((to - 0x3006).to_le_bytes());
            put(&mut h, 0x3000, &c);
            for zero in [false, true] {
                stop(&mut h, 1 + n * 2 + zero as u64, 0x3000, zero, Batch::default());
                let r = row(&h, 0x3000).union(row(&h, 0x3006));
                let whole = lines_beside(&h, r).filter(|l| l.len() > 2).map(|l| l.last().unwrap().y).collect::<Vec<_>>();
                let tick = h.output().shapes.iter().any(|s| matches!(&s.shape, Shape::LineSegment { points, stroke } if stroke.color == theme::LINK() && points[0].x == points[1].x && points.iter().all(|p| r.contains(*p) && p.x < r.left() + 24.0)));
                assert_eq!(tick, zero, "to {to:X}: the row below comes next");
                if !zero {
                    assert!(whole.len() == 1 && (whole[0] > r.bottom()) == (to > 0x3000), "to {to:X}: {whole:?} from {r:?}");
                }
                save(&mut h, &format!("far-{to:X}-{zero}"));
            }
        }
    }

    #[test]
    fn a_seen_jump_has_an_arrow() {
        let mut h = stage(600.0);
        let went = || Batch { entries: vec![Entry::of(0, spot(JMP), What::Went { to: spot(END), name: None })], modules: modules(), ..Default::default() };
        // jmp rax, and nothing else that could have an arrow there
        let code: [(u64, &[u8]); 2] = [(JMP, &[0xFF, 0xE0]), (JE, &[0x90, 0x90])];
        for (at, batch) in [(TEST, went()), (JMP, Batch::default())] {
            stop_in(&mut h, at, &code, batch);
            let r = row(&h, JMP).union(row(&h, END));
            let n = lines_beside(&h, r).filter(|l| l.iter().all(|q| r.contains(*q))).count();
            assert_eq!(n, (at == TEST) as usize, "at {at:X}: where the program stands, rax says where it goes, and that is not here");
        }
        save(&mut h, "seen-jump");
    }

    /// Whoever listens hears each row that the keys come to.
    #[test]
    fn moving_through_the_listing_is_read_out() {
        let mut h = open();
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Reveal(Shown::Disassembly));
        settle(&mut h, 10);
        for at in [0x1004, 0x100B, 0x1010] {
            press(&mut h, Key::ArrowDown);
            let i = doc(&h).insn_at(off(at)).unwrap();
            let said: Vec<_> = h.query_all_by(|n| n.is_focused()).filter_map(|n| n.accesskit_node().label()).collect();
            assert_eq!(said, [name(&i)]);
        }
    }
}
