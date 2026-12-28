//! "Find anything": what comes first, that nothing moves under the fingers, and that it never holds up a frame.
//! And whom the menus and the single keys mean.
mod window;
use hexed::ui::panes::{Do, Preset};
use egui::accesskit::Role;
use egui_kittest::kittest::NodeT;
use window::*;

/// This test binary with a few names of its own.
fn with(names: &[&str]) -> H {
    let (mut h, _) = exe(Panel::Structure);
    name(&mut h, 0x700, names);
    h
}

/// Names that somebody has given, from `at` in the code on.
fn name(h: &mut H, at: u64, names: &[&str]) {
    learn(h, |k| {
        let i = k.image.as_ref().unwrap();
        let text = i.sections.iter().find(|s| s.exec).unwrap().va;
        k.image = Some(Arc::new(i.with_symbols(names.iter().zip(0..).map(|(n, k)| symbol(n, text + at + k * 0x10, Source::User, "")).collect())));
    });
}

fn at(h: &H, name: &str) -> u64 {
    let i = doc(h).image.as_ref().unwrap();
    i.va_to_offset(i.symbols.iter().find(|s| s.name == name).unwrap().va).unwrap()
}

fn open(h: &mut H, text: &str) {
    h.state_mut().run(&egui::Context::default(), Cmd::Palette);
    settle(h, 14);
    typed(h, text);
}

/// The rows that are on screen from top to bottom, and which is chosen.
fn rows(h: &H) -> (Vec<String>, Option<String>) {
    let mut all: Vec<(f32, String, bool)> = h.get_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default(), n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let on = all.iter().find(|r| r.2).map(|r| r.1.clone());
    (all.into_iter().map(|r| r.1).collect(), on)
}

fn chosen(h: &H) -> String {
    rows(h).1.unwrap_or_else(|| panic!("nothing is chosen: {:?}", rows(h).0))
}

/// Where a title stands.
fn title(h: &H, name: &str) -> Option<f32> {
    h.query_all_by_label(name).filter(|n| n.accesskit_node().role() == Role::Label).map(|n| n.rect().top()).last()
}

fn top(h: &H, row: &str) -> f32 {
    h.get_all_by_role(Role::ListBoxOption).find(|n| n.accesskit_node().label().as_deref() == Some(row)).unwrap_or_else(|| panic!("{row}: {:?}", rows(h).0)).rect().top()
}

/// The texts that are drawn within a rectangle.
fn painted(h: &H, within: egui::Rect) -> Vec<String> {
    let texts = h.output().shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) if within.contains(t.pos) && s.clip_rect.intersects(within) => Some(t.galley.text().to_string()),
        _ => None,
    });
    texts.collect()
}

#[test]
fn a_name_never_loses_to_a_command_that_only_resembles_it() {
    let mut h = with(&["tgl", "tglx_begin", "app::rvrt_all", "_ndns"]);
    // Letters of "Toggle", "Revert to original bytes" and "endianness".
    for (text, name) in [("tgl", "tgl"), ("tglx", "tglx_begin"), ("rvrt", "app::rvrt_all"), ("ndns", "_ndns")] {
        open(&mut h, text);
        if text == "tgl" {
            shot(&mut h, "find-name-first");
        }
        assert_eq!(chosen(&h), name, "{text}: {:?}", rows(&h).0);
        press(&mut h, Key::Enter);
        assert_eq!(doc(&h).view.cursor, at(&h, name), "{text}");
    }
}

/// A symbol has the address here that it has in Symbols, and a string its offset, as in Strings.
#[test]
fn a_symbol_is_shown_with_its_address() {
    let mut h = with(&["tglx_begin"]);
    let to = at(&h, "tglx_begin");
    let va = format!("{:X}", doc(&h).va(to).unwrap());
    for text in ["tglx", "@tglx"] {
        open(&mut h, text);
        settle(&mut h, 20);
        shot(&mut h, if text == "tglx" { "find-address" } else { "find-address-symbols" });
        assert_eq!(chosen(&h), "tglx_begin");
        let row = h.get_all_by_role(Role::ListBoxOption).find(|n| n.accesskit_node().label().as_deref() == Some("tglx_begin")).unwrap().rect();
        assert!(painted(&h, row).iter().any(|t| *t == va), "{text}: {:?}, not {va}", painted(&h, row));
        press(&mut h, Key::Escape);
        press(&mut h, Key::Escape);
    }
}

#[test]
fn a_command_with_the_word_comes_first_and_the_name_is_below_it() {
    let mut h = with(&["undo", "bookmarks"]);
    open(&mut h, "undo");
    let (all, on) = rows(&h);
    shot(&mut h, "find-command-first");
    assert_eq!((on.as_deref(), &all[0][..]), (Some("Undo"), "Undo"));
    let between = title(&h, "Symbols").expect("a title");
    assert!(top(&h, "Undo") < between && between < top(&h, "undo"), "{all:?}");
    press(&mut h, Key::Escape);
    // The word of another program is as good as the name.
    open(&mut h, "put code in the middle");
    assert_eq!(chosen(&h), "Layout: code in the middle");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().panes.focused().map(|p| p.view), Some(View::Disassembly));
}

/// What was typed and what was pressed belong together, however long the search takes.
#[test]
fn enter_and_the_arrows_wait_for_the_names() {
    let mut h = with(&["tgl", "tgl_two", "tgl_three"]);
    let key = |k| Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    for (downs, name) in [(0, "tgl"), (1, "tgl_two")] {
        h.state_mut().run(&egui::Context::default(), Cmd::Palette);
        settle(&mut h, 14);
        // All in one frame.
        h.event(Event::Text("tgl".into()));
        for _ in 0..downs {
            h.event(key(Key::ArrowDown));
        }
        h.event(key(Key::Enter));
        h.step();
        settle(&mut h, 20);
        assert!(!h.state().palette.open);
        assert_eq!(doc(&h).view.cursor, at(&h, name), "{name}");
    }
}

#[test]
fn the_chosen_row_stays_whatever_else_is_found() {
    let mut h = with(&["tgl_b", "tgl_c", "tgl_d"]);
    open(&mut h, "tgl");
    h.key_press(Key::ArrowDown);
    settle(&mut h, 4);
    let on = chosen(&h);
    assert_ne!(on, "tgl_b");
    name(&mut h, 0x900, &["tgl_a", "tgl"]);
    assert_eq!(chosen(&h), on, "{:?}", rows(&h).0);
    assert_eq!(rows(&h).0[0], "tgl", "the best is on top all the same");
}

#[test]
fn strings_come_late_and_below_everything_else() {
    let mut h = with(&["tgl"]);
    assert!(doc(&h).strings.generation.is_none(), "nobody has asked for them");
    h.state_mut().run(&egui::Context::default(), Cmd::Palette);
    settle(&mut h, 14);
    assert!(doc(&h).strings.generation.is_none(), "nothing was typed yet");
    let mut before = vec![];
    h.event(Event::Text("needs the debugger".into()));
    let start = Instant::now();
    loop {
        h.step();
        if h.query_by_label("Reading strings…").is_some() {
            before = rows(&h).0;
        } else if !h.state().palette.busy() && doc(&h).strings.read().is_some() {
            break;
        }
        assert!(start.elapsed().as_secs() < 60);
    }
    settle(&mut h, 6);
    let all = rows(&h).0;
    shot(&mut h, "find-strings");
    println!("while they were read: {before:?}");
    assert_eq!(all[..before.len()], before, "what was there has not moved");
    let strings = title(&h, "Strings").unwrap_or_else(|| panic!("{all:?}"));
    let one = all.iter().find(|r| r.contains("needs the debugger")).unwrap_or_else(|| panic!("{all:?}"));
    assert!(top(&h, one) > strings);
    // The part leads to all of them.
    press(&mut h, Key::Escape);
    open(&mut h, "error");
    // It is far down, and only what is on screen is there.
    for _ in 0..60 {
        if chosen(&h) == "All in Strings" {
            break;
        }
        press(&mut h, Key::ArrowDown);
    }
    assert_eq!(chosen(&h), "All in Strings");
    press(&mut h, Key::Enter);
    settle(&mut h, 20);
    assert_eq!(doc(&h).strings.filter, "error");
    assert!(h.state().panes.is_open(View::Strings));
    shot(&mut h, "find-all-strings");
}

#[test]
fn types_addresses_and_nothing_at_all() {
    let mut h = with(&[]);
    open(&mut h, "unicode_str");
    assert_eq!(chosen(&h), "UNICODE_STRING");
    shot(&mut h, "find-type");
    press(&mut h, Key::Enter);
    assert!(h.state().palette.open, "it asks how to read it");
    shot(&mut h, "find-type-then");
    assert!(doc(&h).project.types.is_empty() && !doc(&h).buffer.dirty(), "and changes nothing by itself");
    press(&mut h, Key::Escape);

    open(&mut h, "0x1A40");
    assert_eq!(chosen(&h), "Go to 0x1A40");
    shot(&mut h, "find-address");
    press(&mut h, Key::Enter);
    if h.state().palette.open {
        press(&mut h, Key::Enter);
    }
    assert!(!h.state().palette.open && doc(&h).view.cursor != 0);

    let nothing = "qz".repeat(5);
    open(&mut h, &nothing);
    assert!(title(&h, "Nothing is called that").is_some());
    assert_eq!(rows(&h), (vec!["Search the bytes for this text".to_string()], Some("Search the bytes for this text".into())));
    shot(&mut h, "find-nothing");
    press(&mut h, Key::Enter);
    settle(&mut h, 20);
    assert_eq!((doc(&h).search.mode, &doc(&h).search.query), (hexed::core::search::Mode::Text, &nothing));
    assert!(h.state().panes.is_open(View::Search));
}

#[test]
fn asking_for_a_panel_never_puts_it_away() {
    let mut h = with(&[]);
    for _ in 0..2 {
        open(&mut h, "show strings");
        press(&mut h, Key::Enter);
        settle(&mut h, 10);
        assert!(h.state().panes.is_open(View::Strings));
    }
    // Its key still does both.
    h.state_mut().run(&egui::Context::default(), Cmd::Show(Panel::Strings));
    settle(&mut h, 10);
    assert!(!h.state().panes.is_open(View::Strings));
}

/// In a small window, and in a light theme.
#[test]
fn it_fits_a_small_window() {
    let mut h = with(&["undo", "undo_all_of_it", "app::undo::Stack::push", "undo_c", "undo_d", "undo_e", "undo_f"]);
    h.set_size(vec2(760.0, 560.0));
    h.state_mut().settings.theme = "filings".into();
    settle(&mut h, 20);
    for (n, text) in ["undo", "str", "read"].into_iter().enumerate() {
        open(&mut h, text);
        shot(&mut h, &format!("find-small-{n}"));
        press(&mut h, Key::Escape);
    }
}

/// 100 MB with hundreds of thousands of strings, and as many symbols.
#[test]
fn it_never_holds_up_a_frame() {
    let mut data = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let mut n = 0u32;
    while data.len() < 100 << 20 {
        data.extend_from_slice(format!("\0\u{1}line {n} of a very long log that says little\0\0").as_bytes());
        data.extend_from_slice(&[0x90; 64]);
        n += 1;
    }
    let mut h = app(Panel::Structure, Buffer::from_vec(data));
    learn(&mut h, |k| {
        let i = k.image.as_ref().unwrap();
        let text = i.sections.iter().find(|s| s.exec).unwrap().va;
        k.image = Some(Arc::new(i.with_symbols((0..400_000).map(|n| symbol(&format!("game::render::Pass{}::submit_draw_{n}", n % 977), text + n, Source::Debug, "")).collect())));
    });
    h.state_mut().run(&egui::Context::default(), Cmd::Palette);
    settle(&mut h, 14);
    let (mut worst, mut late, start) = (Duration::ZERO, 0, Instant::now());
    let mut frame = |h: &mut H| {
        let t = Instant::now();
        h.step();
        let t = t.elapsed();
        worst = worst.max(t);
        late += (t.as_millis() > 100) as usize;
    };
    for c in "submit_draw_4999".chars() {
        h.event(Event::Text(c.to_string()));
        frame(&mut h);
        frame(&mut h);
    }
    let mut found = None;
    while h.state().palette.busy() || doc(&h).strings.job.is_some() {
        frame(&mut h);
        std::thread::sleep(Duration::from_millis(4));
        if found.is_none() && rows(&h).1.is_some_and(|r| r.ends_with("submit_draw_4999")) {
            found = Some(start.elapsed());
        }
        assert!(start.elapsed().as_secs() < 60);
    }
    println!("{n} strings and 400,000 symbols: slowest frame {worst:?}, {late} above 100 ms, names after {found:?}, all after {:?}", start.elapsed());
    settle(&mut h, 4);
    shot(&mut h, "find-large");
    assert!(rows(&h).0[0].ends_with("submit_draw_4999"), "{:?}", rows(&h).0);
    assert!(doc(&h).strings.read().is_some_and(|s| s.len() > 300_000));
    assert!(late <= 2 && worst.as_millis() < 500, "{late} slow frames, the slowest {worst:?}");
}

// ---------------------------------------------------------------- Whom it is about

/// A call or a jump without a name, to code of this file.
fn branch(h: &H, call: bool) -> hexed::re::disasm::Insn {
    use hexed::re::disasm::{Flow, disassemble};
    let d = doc(h);
    let i = d.image.as_ref().unwrap();
    let text = i.sections.iter().find(|s| s.exec).unwrap().range();
    let want = |f: Flow| if call { f == Flow::Call } else { f == Flow::Jump };
    (text.start..text.end).step_by(0x400).flat_map(|o| disassemble(d.buffer.view(), d.image.as_ref(), d.mode(), o, 200)).skip(400).find(|n| want(n.flow) && i.name_at(n.va).is_none() && n.target.is_some_and(|t| i.va_to_offset(t).is_some())).expect("a branch")
}

fn asked(h: &H) -> Option<u64> {
    let s = &doc(h).search;
    s.refs_job.as_ref().map(|j| j.0).or(s.refs.as_ref().map(|r| r.0))
}

#[test]
fn references_and_names_mean_the_target_of_a_call_and_a_line_with_a_name_itself() {
    let mut h = with(&[]);
    h.state_mut().act(&egui::Context::default(), Action::Panes(Do::Apply(Preset::Code)));
    settle(&mut h, 20);
    let (call, jump) = (branch(&h, true), branch(&h, false));
    let run = |h: &mut H, c| {
        h.state_mut().run(&egui::Context::default(), c);
        settle(h, 10);
    };
    go(&mut h, call.offset..call.offset + 1);
    run(&mut h, Cmd::Xrefs);
    assert_eq!(asked(&h), call.target);
    go(&mut h, jump.offset..jump.offset + 1);
    run(&mut h, Cmd::Xrefs);
    assert_eq!(asked(&h), jump.target);
    // A function that only leads on to another one is meant itself, once it is known as one.
    learn(&mut h, |k| k.image = Some(Arc::new(k.image.as_ref().unwrap().with_symbols(vec![symbol("leads_on", jump.va, Source::User, "")]))));
    go(&mut h, jump.offset..jump.offset + 1);
    run(&mut h, Cmd::Xrefs);
    assert_eq!(asked(&h), Some(jump.va));
    // N is the same as F2, and ; and Y are F4 and Ctrl+K.
    h.state_mut().act(&egui::Context::default(), Action::Reveal(View::Disassembly));
    settle(&mut h, 10);
    for letter in ["n", ";", "y"] {
        h.event(Event::Text(letter.into()));
        settle(&mut h, 14);
        match (&h.state().dialog, letter) {
            (Some(Dialog::Rename { va, .. }), "n") => assert_eq!(*va, jump.va),
            (Some(Dialog::Note { at, .. }), ";") => assert_eq!(*at, jump.offset),
            (None, "y") => assert!(h.state().palette.open),
            _ => panic!("{letter} leads somewhere else"),
        }
        press(&mut h, Key::Escape);
        settle(&mut h, 14);
    }
    assert!(doc(&h).bookmarks.is_empty());
    h.event(Event::Text("m".into()));
    settle(&mut h, 10);
    assert_eq!(doc(&h).bookmarks.len(), 1);
}

fn menu(h: &mut H, at: Pos2) -> Vec<(String, Rect)> {
    click_at(h, at, PointerButton::Secondary);
    settle(h, 20);
    let more = h.get_by_label("More").rect();
    let mut all: Vec<_> = h.get_all_by_role(Role::Button).filter(|n| (n.rect().left() - more.left()).abs() < 1.0 && n.rect().height() < 30.0).filter_map(|n| Some((n.accesskit_node().label()?, n.rect()))).collect();
    all.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    all
}

/// Bytes and listing have the same groups in the same order, and all of it can be reached in a small window.
#[test]
fn the_menus_agree_and_fit() {
    let mut h = with(&[]);
    h.state_mut().act(&egui::Context::default(), Action::Panes(Do::Apply(Preset::Code)));
    settle(&mut h, 20);
    let call = branch(&h, true);
    go(&mut h, call.offset..call.offset + 1);
    let order = ["Follow", "Find references", "Show pseudocode", "Add note", "Add bookmark", "Explain", "Breakpoint", "More"];
    for (size, tail) in [([1440.0, 900.0], ""), ([760.0, 560.0], "-small"), ([760.0, 420.0], "-low")] {
        h.set_size(vec2(size[0], size[1]));
        settle(&mut h, 20);
        for (name, view) in [("listing", View::Disassembly), ("bytes", View::Bytes)] {
            h.state_mut().act(&egui::Context::default(), Action::Reveal(view));
            settle(&mut h, 20);
            let r = h.state().panes.rect(view.id()).unwrap().1;
            let all = menu(&mut h, r.center());
            shot(&mut h, &format!("menu-{name}{tail}"));
            let labels: Vec<&str> = all.iter().map(|a| &*a.0).collect();
            println!("{name}{tail}: {labels:?}");
            let mut wanted = order.to_vec();
            if name == "listing" {
                assert!((8..=12).contains(&all.len()), "{labels:?}");
            } else {
                assert_eq!(labels[..3], ["Copy", "Copy as", "Paste"]);
                for l in ["Read as a type…", "Open as a class", "Transform selection…"] {
                    assert!(labels.contains(&l), "{l}: {labels:?}");
                }
            }
            // Some are only where they apply.
            wanted.retain(|o| !["Follow", "Show pseudocode"].contains(o) || labels.iter().any(|l| l.starts_with(o)));
            let places: Vec<_> = wanted.iter().map(|o| labels.iter().position(|l| l.starts_with(o)).unwrap_or_else(|| panic!("{o}: {labels:?}"))).collect();
            assert!(places.is_sorted(), "{labels:?}");
            if size[1] > 500.0 {
                assert!(all.iter().all(|a| a.1.top() >= 0.0 && a.1.bottom() <= size[1]), "{size:?} {all:?}");
            }
            // What is rare opens beside it.
            h.get_by_label("More").scroll_to_me();
            settle(&mut h, 20);
            let more = h.get_by_label("More").rect();
            assert!(more.top() >= 0.0 && more.bottom() <= size[1], "{more:?}");
            h.hover_at(more.center());
            settle(&mut h, 30);
            shot(&mut h, &format!("menu-{name}-more{tail}"));
            let there = h.get_by_label("Show definition").rect();
            assert!(there.left() >= 0.0 && there.right() <= size[0], "{there:?}");
            press(&mut h, Key::Escape);
            press(&mut h, Key::Escape);
            settle(&mut h, 14);
        }
    }
}

/// Without a program, a function of a library is where the file keeps its address, and one of the file is in it.
#[test]
fn a_library_before_the_name_narrows_what_is_found() {
    let mut h = with(&["HeapAlloc_of_mine"]);
    let (slot, own) = {
        let i = doc(&h).image.as_ref().unwrap();
        let slot = i.symbols.iter().find(|s| s.name == "HeapAlloc" && s.detail.eq_ignore_ascii_case("kernel32.dll")).unwrap();
        (i.va_to_offset(slot.va).unwrap(), doc(&h).name.clone())
    };
    for text in ["kernel32.dll!HeapAlloc", "KERNEL32!heapalloc"] {
        open(&mut h, text);
        press(&mut h, Key::Enter);
        settle(&mut h, 20);
        assert_eq!(doc(&h).view.cursor, slot, "{text}: {:?}", h.state().messages());
        h.state_mut().act(&egui::Context::default(), Action::Goto(0));
    }
    let to = at(&h, "HeapAlloc_of_mine");
    open(&mut h, &format!("{own}!HeapAlloc_of"));
    assert_eq!(chosen(&h), "HeapAlloc_of_mine");
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).view.cursor, to);

    bring(&mut h, Panel::Symbols);
    settle(&mut h, 20);
    for (text, names) in [("kernel32.dll!heapall", &["HeapAlloc"][..]), ("kernel32!heapalloc", &["HeapAlloc"]), ("user32.dll!heapalloc", &[])] {
        h.ctx.memory_mut(|m| m.request_focus(Id::unique("symbol-filter")));
        h.step();
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        typed(&mut h, text);
        settle(&mut h, 10);
        let s = &doc(&h).symbols;
        let all: Vec<_> = s.shown.iter().map(|i| &*s.image.as_ref().unwrap().symbols[*i as usize].name).collect();
        assert_eq!(all, names, "{text}");
    }
    shot(&mut h, "find-library");
}
