//! The Symbols panel, and what stands out in Types and Structure. Behaviour, plus PNGs in `shots/know-*.png`.
//!
//! The other surfaces that show names and types are in `ui_dock.rs`, `ui_panels.rs` and `ui.rs`.
#[cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod dll;
mod window;
use hexed::{
    core::ask::Template,
    dbg::{self, Batch, Breakpoint, Command, Entry, Frame, Group, Learn, Module, Place, Placed, Ran, Reason, Register, Spot, Status, Then, Thread, Trigger, What, Writer},
    re::{
        call::{self, Form},
        disasm::Flow,
        evidence,
        patch::Op,
        seen::{Folder, Kinds},
        smart::Probe,
    },
    ui::{debug::StandIn, offers},
};
use window::*;

#[test]
fn symbols_can_be_worked_from_the_keyboard() {
    let (mut h, _) = exe(Panel::Symbols);
    learn(&mut h, |k| k.image = Some(named_image(k.image.as_ref().unwrap())));
    h.ctx.memory_mut(|m| m.request_focus(Id::unique("symbol-filter")));
    h.step();
    typed(&mut h, "license");
    assert_eq!(doc(&h).symbols.shown.len(), 2);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    shot(&mut h, "symbols-keyboard");
    press(&mut h, Key::Enter);
    let img = doc(&h).image.clone().unwrap();
    let want = img.symbols.iter().find(|s| s.name.contains("load_from")).unwrap();
    assert_eq!(doc(&h).va(doc(&h).view.cursor), Some(want.va));
    press(&mut h, Key::F2);
    settle(&mut h, 10);
    assert!(matches!(&h.state().dialog, Some(Dialog::Rename { va, .. }) if *va == want.va));
    press(&mut h, Key::Escape);
    // With the keys of x64dbg it is another one, and F2 is not that.
    h.state_mut().settings.hands = Hands::X64dbg;
    for (key, renames) in [(Key::F2, false), (Key::F6, true)] {
        h.ctx.memory_mut(|m| m.request_focus(Id::unique("symbol-filter")));
        settle(&mut h, 3);
        press(&mut h, Key::ArrowDown);
        press(&mut h, Key::ArrowDown);
        press(&mut h, key);
        settle(&mut h, 10);
        assert_eq!(matches!(&h.state().dialog, Some(Dialog::Rename { va, .. }) if *va == want.va), renames, "{key:?}");
        press(&mut h, Key::Escape);
    }
    h.state_mut().settings.hands = Hands::Hexed;
    // The mangled name finds it too.
    h.ctx.memory_mut(|m| m.request_focus(Id::unique("symbol-filter")));
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    typed(&mut h, "QEAA_N");
    assert_eq!(doc(&h).symbols.shown.len(), 1);
    // Renaming from the menu, and by pointing and pressing F2.
    h.ctx.memory_mut(|m| m.surrender_focus(Id::unique("symbol-filter")));
    h.step();
    let r = h.get_by_label("app::License::check").rect();
    click_at(&mut h, r.center(), PointerButton::Secondary);
    shot(&mut h, "symbols-menu");
    click(&mut h, "Copy mangled name");
    assert!(matches!(last(&h).last(), Some(Action::CopyText(t, _)) if t.starts_with("?check@")));
    h.hover_at(r.center());
    settle(&mut h, 3);
    press(&mut h, Key::F2);
    assert!(matches!(&h.state().dialog, Some(Dialog::Rename { text, .. }) if text == "app::License::check"));
}

#[test]
fn names_can_be_filtered_by_source() {
    let (mut h, _) = exe(Panel::Symbols);
    learn(&mut h, |k| k.image = Some(named_image(k.image.as_ref().unwrap())));
    click(&mut h, "All sources");
    shot(&mut h, "symbols-sources");
    click(&mut h, "Worked out");
    let d = doc(&h);
    let img = d.image.clone().unwrap();
    assert!(!d.symbols.shown.is_empty() && d.symbols.shown.iter().all(|&i| img.symbols[i as usize].source == Source::Derived));
    let before = d.symbols.shown.len();
    shot(&mut h, "symbols-derived");
    // The list follows new names without being asked.
    learn(&mut h, |k| {
        let i = k.image.as_ref().unwrap();
        let named: std::collections::HashSet<u64> = i.symbols.iter().map(|s| s.va).collect();
        let va = (i.sections.iter().find(|s| s.exec).unwrap().va..).find(|va| !named.contains(va)).unwrap();
        k.image = Some(Arc::new(i.with_symbols(vec![symbol("sub_late", va, Source::Derived, "")])));
    });
    assert_eq!(doc(&h).symbols.shown.len(), before + 1);
}

#[test]
fn half_a_million_symbols_stay_smooth() {
    let (mut h, _) = exe(Panel::Symbols);
    h.state_mut().panes.edit(|l| l.close(View::Inspector.id()) | l.close(View::Disassembly.id()));
    const N: u64 = 500_000;
    learn(&mut h, |k| {
        let i = k.image.as_ref().unwrap();
        let text = i.sections.iter().find(|s| s.exec).unwrap().va;
        let more = (0..N).map(|n| symbol(&format!("game::render::Pass{}::submit_draw_{n}", n % 977), text + n, Source::Debug, "void (Frame &, int)")).collect();
        k.image = Some(Arc::new(i.with_symbols(more)));
    });
    let all = doc(&h).symbols.shown.len();
    assert!(all as u64 >= N, "{all}");
    h.ctx.memory_mut(|m| m.request_focus(Id::unique("symbol-filter")));
    h.step();
    let mut worst = Duration::ZERO;
    let mut frame = |h: &mut H| {
        let t = Instant::now();
        h.step();
        let t = t.elapsed();
        if t.as_millis() > 40 {
            println!("slowest so far {t:?}, list job {:?}, app busy {}", doc(h).symbols.job.is_some(), h.state().busy());
        }
        worst = worst.max(t);
    };
    let start = Instant::now();
    for c in "pass12::".chars() {
        h.event(Event::Text(c.to_string()));
        frame(&mut h);
    }
    while doc(&h).symbols.job.is_some() {
        frame(&mut h);
        assert!(start.elapsed().as_secs() < 30);
    }
    let took = start.elapsed();
    let some = doc(&h).symbols.shown.len();
    assert!(some > 0 && some < all / 100, "{some} of {all}");
    // Far down the list, rows still line up with whole pixels.
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    settle(&mut h, 4);
    let list = h.get_by_label("Hex view").rect().left() - 12.0;
    click_at(&mut h, pos2(list, 500.0), PointerButton::Primary);
    settle(&mut h, 30);
    shot(&mut h, "symbols-half-million");
    // Still among the made-up names: the test program's own come after them, and not all have a `::`.
    let rows: Vec<Rect> = h.get_all_by_label_contains("::").map(|n| n.rect()).filter(|r| r.left() < list - 100.0 && r.width() > 150.0).collect();
    assert!(rows.len() > 10);
    let mut tops: Vec<f32> = rows.iter().map(|r| r.top()).collect();
    tops.sort_by(f32::total_cmp);
    for w in tops.windows(2) {
        assert!((w[1] - w[0] - 38.0).abs() < 0.1, "uneven rows: {w:?}");
    }
    // The palette goes through the same names while you type.
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Palette);
    settle(&mut h, 12);
    let mut slow = Duration::ZERO;
    for c in "@draw4999".chars() {
        h.event(Event::Text(c.to_string()));
        let t = Instant::now();
        h.step();
        slow = slow.max(t.elapsed());
    }
    println!("palette over the same names: the slowest keystroke took {slow:?}");
    println!("filtered {all} names after 8 keystrokes in {took:?}; the slowest frame took {worst:?}");
    assert!(took.as_millis() < 5000, "{took:?}");
}

fn cards(at: u64) -> Vec<Insight> {
    vec![
        Insight { id: "records", title: "24-byte records".into(), detail: "Bytes repeat every 24 for 140 rows; the first field counts up by one.".into(), range: Some(at..at + 0x400), confidence: 0.93, action: Some(("Show 24 columns".into(), Suggestion::Columns(24))) },
        Insight { id: "time", title: "Unix time".into(), detail: "2024-03-18 09:12:44 UTC".into(), range: Some(at..at + 4), confidence: 0.4, action: None },
    ]
}

#[test]
fn panels_at_every_width() {
    use Panel::*;
    for width in [240.0, 330.0, 480.0] {
        let mut h = sheet(Doc::new(1, own(), 0.0), &[Some(Structure), Some(Symbols), Some(Template)], width, 760.0);
        let nt = furnish(&mut h.state_mut().doc);
        h.state_mut().doc.view.cursor = nt + 6;
        h.state_mut().doc.insights = cards(nt);
        steps(&mut h, 60);
        shot(&mut h, &format!("width-{width}"));
        for n in h.get_all_by_role(egui::accesskit::Role::Button) {
            let b = n.rect();
            let column = (b.left() / (width + 1.0)).floor();
            assert!(b.right() <= column * (width + 1.0) + width + 0.5, "{n:?} sticks out at {width}");
        }
    }
}

#[test]
fn what_stands_out_is_said_beside_the_types() {
    let mut h = sheet(Doc::new(1, own(), 0.0), &[Some(Panel::Template)], 300.0, 760.0);
    let nt = furnish(&mut h.state_mut().doc);
    let at = nt + 0x200;
    let d = &mut h.state_mut().doc;
    d.view.cursor = at;
    d.insights = cards(at);
    let twin = Insight { id: "text", title: "UNICODE_STRING for a path".into(), detail: String::new(), range: Some(at..at + 16), confidence: 0.8, action: None };
    d.insights.push(twin);
    d.guesses = vec![mark(at, 16, named("UNICODE_STRING"), "", Origin::Guess, 0.82, "even length, 2 bytes less than the maximum")];
    steps(&mut h, 60);
    shot(&mut h, "insights");
    let y = |l: &str| h.get_by_label(l).rect().top();
    // The types first, then the rest by how sure it is, and what is about the same type is said once.
    assert!(y("Keep UNICODE_STRING. Likely") < y("24-byte records. Very likely") && y("24-byte records. Very likely") < y("Unix time. Possible"));
    assert!(h.query_by_label("UNICODE_STRING for a path. Likely").is_none());
    let fields = |h: &Harness<'static, Sheet>| h.get_by_label("Buffer").rect();
    let below = fields(&h);
    assert!(below.top() > y("Unix time. Possible"));
    // The fields keep their room where there is little, and the cards are a click away.
    h.set_size(vec2(301.0, 330.0));
    steps(&mut h, 60);
    shot(&mut h, "insights-low");
    assert!(h.query_by_label("24-byte records. Very likely").is_none() && fields(&h).bottom() < 330.0);
    h.get_by_label("Show 2 more").click();
    steps(&mut h, 60);
    shot(&mut h, "insights-low-all");
    h.get_by_label("24-byte records. Very likely");
    h.get_by_label("Show fewer").click();
    steps(&mut h, 60);
    assert!(h.query_by_label("24-byte records. Very likely").is_none());
}

#[test]
fn debug_info_in_every_state() {
    let states = [
        ("none", DebugState::None),
        ("missing", DebugState::Missing(pdb())),
        ("failed", DebugState::Failed { id: Some(pdb()), why: "it belongs to another build of this program: its ID ends in 41C0A2 and the file asks for 0430FA2".into() }),
        ("loaded", DebugState::Loaded { id: Some(pdb()), from: "C:/symbols/sample.pdb".into(), names: 48_211, types: 1_204 }),
    ];
    let mut h = sheet(Doc::new(1, own(), 0.0), &[Some(Panel::Symbols)], 292.0, 420.0);
    furnish(&mut h.state_mut().doc);
    for (name, s) in states {
        let d = &mut h.state_mut().doc;
        let mut k = (*d.know).clone();
        k.debug = s;
        d.know = Arc::new(k);
        d.revision += 1;
        steps(&mut h, 10);
        shot(&mut h, &format!("debug-{name}"));
    }
}

#[test]
fn the_whole_window() {
    let (mut h, nt) = exe(Panel::Template);
    learn(&mut h, |k| k.image = Some(named_image(k.image.as_ref().unwrap())));
    go(&mut h, nt + 4..nt + 5);
    shot(&mut h, "window");
}

/// A still window must not keep the app painting.
#[test]
fn everything_comes_to_rest() {
    let (mut h, nt) = exe(Panel::Template);
    for panel in [Panel::Template, Panel::Symbols, Panel::Structure] {
        bring(&mut h, panel);
        for at in [nt + 6, nt + 0x300] {
            go(&mut h, at..at + 1);
            settle(&mut h, 90);
            for _ in 0..20 {
                h.step();
                let wait = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
                assert!(wait >= Duration::from_millis(200), "{panel:?} at {at:X}: {wait:?} {:?}", h.ctx.repaint_causes());
            }
        }
    }
}

// ------------------------------------------------------------- What was seen

/// The open file, as the loader would list it.
fn module(h: &H) -> Module {
    let (i, path) = (doc(h).image.clone().unwrap(), doc(h).buffer.path.clone().unwrap());
    let end = i.sections.iter().map(|s| s.va + s.vsize).max().unwrap();
    Module { name: path.file_name().unwrap().to_string_lossy().into_owned(), path, base: i.base, size: end - i.base, build: i.build.clone() }
}

/// The program that the open file is, where the linker wanted it.
fn runs(h: &mut H, status: Status, ip: u64) {
    let m = module(h);
    let rip = Register { name: "rip", group: Group::General, value: ip as u128, size: 8, changed: false };
    let view = dbg::View {
        revision: 1,
        stop: 1,
        status,
        pid: 4242,
        program: m.path.clone(),
        thread: 1,
        threads: vec![Thread { id: 1, name: "Main thread".into(), ip, teb: 0, suspended: false, held: false, waits: None }],
        registers: vec![rip],
        frames: vec![Frame { ip, ..Default::default() }],
        modules: vec![m].into(),
        ..Default::default()
    };
    h.state_mut().debug.state.stand_in = Some(StandIn::new(view, None));
    settle(h, 10);
}

/// Hand over what a run would have told about the open file.
fn saw(h: &mut H, round: (u32, &str), b: Batch) {
    let (m, image, snap) = (module(h), doc(h).image.clone().unwrap(), doc(h).buffer.snapshot());
    let folder = Folder {
        modules: &[m],
        regions: &[],
        round,
        recorded: false,
        bytes: &|va, out| evidence::bytes(&image, &snap, va, out),
        failed: &|_, _| false,
        field: &|_| None,
        block: &|_| None,
    };
    let debug = &mut h.state_mut().debug;
    let changed = debug.told.store.fold(&b, &folder);
    debug.changed.extend(changed);
    settle(h, 90);
}

fn spot(h: &H, va: u64) -> Spot {
    Spot { module: 0, offset: va - doc(h).image.as_ref().unwrap().base }
}

/// Functions that begin for certain and have a name.
fn functions(h: &H, n: usize) -> Vec<u64> {
    let d = doc(h);
    let image = d.image.as_ref().unwrap();
    d.know.starts.iter().copied().filter(|va| image.name_at(*va).is_some()).step_by(37).take(n).collect()
}

fn round(h: &mut H, n: u32, name: &str, marked: &[u64], ran: &[u64], complete: bool) {
    let marked = marked.iter().map(|va| Placed { at: spot(h, *va), round: n, start: true }).collect();
    let ran = ran.iter().enumerate().map(|(i, va)| Ran { at: spot(h, *va), round: n, order: i as u32 }).collect();
    saw(h, (n, name), Batch { marked, ran, complete: complete.then_some(n), ..Default::default() });
}

fn sent(h: &mut H) -> Vec<Command> {
    std::mem::take(&mut h.state_mut().program.sent)
}

fn run(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    settle(h, 10);
}

/// Pick the first row that a filter leaves, with the keyboard.
fn pick(h: &mut H, filter: &str, text: &str) {
    // By clicking, which gives the pane the keyboard too.
    let field = h.ctx.read_response(Id::unique(filter)).unwrap().rect;
    click_at(h, field.center(), PointerButton::Primary);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    typed(h, text);
    settle(h, 30);
    press(h, Key::ArrowDown);
}

/// Where the program stops now, and on what.
fn stops(h: &H) -> Vec<(Place, Trigger, Then)> {
    h.state().debug.breakpoints.iter().map(|b| (b.place.clone(), b.trigger, b.then)).collect()
}

#[test]
fn f9_on_a_symbol_stops_there() {
    let (mut h, _) = exe(Panel::Symbols);
    let image = doc(&h).image.clone().unwrap();
    let (text, data) = (image.sections.iter().find(|s| s.exec).unwrap().va, image.sections.iter().find(|s| s.write && !s.exec && s.size > 0x100).unwrap().va);
    let read_only = image.sections.iter().find(|s| !s.write && !s.exec && s.va > image.base && s.size > 0x100).unwrap().va;
    learn(&mut h, |k| {
        let more = vec![
            symbol("know_code", text + 0x40, Source::Debug, ""),
            Symbol { size: 24, ..symbol("know_state", data + 0x40, Source::Debug, "") },
            symbol("know_table", read_only + 0x40, Source::Debug, ""),
            Symbol { kind: SymbolKind::Import, ..symbol("KnowImport", read_only + 0x80, Source::File, "Kernel32.dll (loaded late)") },
            Symbol { kind: SymbolKind::Import, raw: Some("?Open@Know@@QEAA_NXZ".into()), ..symbol("Know::Open", read_only + 0x88, Source::File, "know.dll") },
        ];
        k.image = Some(Arc::new(k.image.as_ref().unwrap().with_symbols(more)));
    });
    let name = module(&h).name.to_lowercase();
    let at = |va: u64| Place::Module(name.clone(), va - image.base);
    for (filter, place, trigger) in [
        ("know_code", at(text + 0x40), Trigger::Execute),
        // Three of the four debug registers are enough for its 24 bytes.
        ("know_state", at(data + 0x40), Trigger::Write(8)),
        ("know_table", at(read_only + 0x40), Trigger::ReadWrite(8)),
        ("Know::Open", Place::Export("know.dll".into(), "?Open@Know@@QEAA_NXZ".into()), Trigger::Execute),
        ("KnowImport", Place::Export("kernel32.dll".into(), "KnowImport".into()), Trigger::Execute),
    ] {
        pick(&mut h, "symbol-filter", filter);
        press(&mut h, Key::F9);
        let mut want = vec![(place, trigger, Then::Stop)];
        if filter == "know_state" {
            want.extend([0x48, 0x50].map(|o| (at(data + o), trigger, Then::Stop)));
        }
        assert_eq!(stops(&h), want, "{filter}");
        // The same key takes it away again.
        press(&mut h, Key::F9);
        assert_eq!(stops(&h), [], "{filter}");
    }
    // From the menu it is the same action, and it can log instead.
    let row = h.get_by_label("KnowImport").rect().center();
    click_at(&mut h, row, PointerButton::Secondary);
    shot(&mut h, "symbols-stop");
    click(&mut h, "Stop when it is called");
    let [Action::Stop { places, then: Then::Stop }] = last(&h) else { panic!("{:?}", last(&h).len()) };
    assert_eq!(places[..], [(Place::Export("kernel32.dll".into(), "KnowImport".into()), Trigger::Execute)]);
    click_at(&mut h, row, PointerButton::Secondary);
    click(&mut h, "Log it without stopping");
    assert!(matches!(last(&h), [Action::Stop { then: Then::Log, .. }]));
    // Without a row chosen the key belongs to the bytes, as everywhere.
    h.state_mut().debug.breakpoints.clear();
    go(&mut h, 0x400..0x401);
    pick(&mut h, "symbol-filter", "");
    press(&mut h, Key::Escape);
    press(&mut h, Key::F9);
    assert!(!stops(&h).iter().any(|s| matches!(s.0, Place::Export(..))));

    // What the user calls an import, its library does not know.
    let import = image.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.va != 0 && s.raw.is_none()).unwrap().clone();
    h.state_mut().debug.breakpoints.clear();
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Rename(import.va, "my_reader".into()));
    settle(&mut h, 120);
    pick(&mut h, "symbol-filter", "my_reader");
    press(&mut h, Key::F9);
    assert!(matches!(&stops(&h)[..], [(Place::Export(_, n), Trigger::Execute, Then::Stop)] if *n == import.name), "{:?}", stops(&h));
}

#[test]
fn f9_on_a_string_stops_when_it_is_read() {
    let mut h = app(Panel::Strings, own());
    settle(&mut h, 60);
    pick(&mut h, "string-filter", "this string is only here to be stopped at");
    let hit = doc(&h).strings.hits[doc(&h).strings.shown[0] as usize].clone();
    let at = doc(&h).va(hit.offset).unwrap();
    press(&mut h, Key::F9);
    // Too long for debug registers, so it says what that means.
    assert_eq!(stops(&h), []);
    click(&mut h, "Stop at them");
    settle(&mut h, 20);
    let place = Place::Module(module(&h).name.to_lowercase(), at - module(&h).base);
    let stop = (place, Trigger::Touch { write: false, len: hit.len as u32 }, Then::Stop);
    assert_eq!(stops(&h), [stop.clone()]);
    press(&mut h, Key::F9);
    assert_eq!(stops(&h), []);
    // Enter goes there.
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).view.cursor, hit.offset);
    let row = h.get_all_by_label_contains("only here to be stopped at").map(|n| n.rect()).min_by(|a, b| a.left().total_cmp(&b.left())).unwrap();
    click_at(&mut h, pos2(row.left() + 60.0, row.center().y), PointerButton::Secondary);
    click(&mut h, "Stop when it is read");
    let [Action::Stop { places, then: Then::Stop }] = last(&h) else { panic!() };
    assert_eq!(places[..], [(stop.0, stop.1)]);
}

#[test]
fn strings_say_that_they_were_used() {
    let mut h = app(Panel::Strings, own());
    settle(&mut h, 60);
    pick(&mut h, "string-filter", "this string is only here to be stopped at");
    assert!(h.query_by_label("Used 1").is_none(), "nothing ran");
    let hit = doc(&h).strings.hits[doc(&h).strings.shown[0] as usize].clone();
    let (code, at) = (functions(&h, 1)[0], doc(&h).va(hit.offset).unwrap());
    let what = What::Access { write: false, size: 4, address: at + 4, to: Some(spot(&h, at + 4)), base: None, frame: None, old: None, new: 0, writer: Writer::Known };
    let entry = Entry { times: 3, ..Entry::of(1, spot(&h, code), what) };
    saw(&mut h, (0, ""), Batch { entries: vec![entry], ..Default::default() });
    pick(&mut h, "string-filter", "");
    let all = doc(&h).strings.shown.len();
    assert!(all > 1000);
    click(&mut h, "Used 1");
    assert_eq!(doc(&h).strings.shown.iter().map(|i| doc(&h).strings.hits[*i as usize].offset).collect::<Vec<_>>(), [hit.offset]);
    shot(&mut h, "strings-used");
    click(&mut h, "Used 1");
    assert_eq!(doc(&h).strings.shown.len(), all);
}

#[test]
fn functions_are_listed_by_whether_they_ran() {
    let (mut h, _) = exe(Panel::Symbols);
    settle(&mut h, 60);
    assert!(h.query_by_label_contains("Ran ").is_none() && h.query_by_label_contains("Not seen yet").is_none(), "nobody has run it");
    let f = functions(&h, 4);
    round(&mut h, 0, "First round", &f, &[f[0]], false);
    let image = doc(&h).image.clone().unwrap();
    let shown = |h: &H| {
        let mut v: Vec<u64> = doc(h).symbols.shown.iter().map(|i| doc(h).symbols.image.as_ref().unwrap().symbols[*i as usize].va).collect();
        (v.sort_unstable(), v.dedup());
        v
    };
    assert!(image.symbols.len() > 4 && h.query_by_label_contains("Not seen yet").is_none(), "the round was not complete");
    h.state_mut().debug.learn.round = 1;
    h.state_mut().debug.learn.name = "Clicked Check".into();
    round(&mut h, 1, "Clicked Check", &f, &[f[1]], true);
    for (label, want) in [("Ran 2", &f[..2]), ("New in this round 1", &f[1..2]), ("Not seen yet 2", &f[2..])] {
        click(&mut h, label);
        settle(&mut h, 30);
        assert_eq!(shown(&h), want, "{label}");
        shot(&mut h, &format!("symbols-{}", label.split(' ').next().unwrap().to_lowercase()));
    }
    // Pressed again it lists everything.
    click(&mut h, "Not seen yet 2");
    settle(&mut h, 30);
    assert!(shown(&h).len() > 4);
    // The user had changed something in a round, which can be left out.
    let entries = vec![Entry { changed: true, ..Entry::of(1, spot(&h, f[2]), What::Branch { taken: true }) }];
    let ran = vec![Ran { at: spot(&h, f[2]), round: 2, order: 0 }];
    saw(&mut h, (2, "After a change"), Batch { entries, ran, ..Default::default() });
    assert!(h.query_by_label("Ran 3").is_some());
    click(&mut h, "Without your changes");
    settle(&mut h, 30);
    assert!(h.query_by_label("Ran 2").is_some());
}

#[test]
fn learning_tells_the_engine_what_to_mark() {
    let (mut h, _) = exe(Panel::Symbols);
    settle(&mut h, 60);
    let f = functions(&h, 200);
    let (base, name) = (module(&h).base, module(&h).name.to_lowercase());
    runs(&mut h, Status::Stopped(Reason::Pause), f[0]);
    sent(&mut h);
    run(&mut h, Cmd::Learn);
    settle(&mut h, 200);
    let told = |h: &mut H| sent(h).into_iter().filter_map(|c| if let Command::Learn(l) = c { Some(l) } else { None }).collect::<Vec<Learn>>();
    let l = told(&mut h).pop().unwrap();
    assert!(l.on && l.round == 0 && l.blocks.is_empty(), "blocks only of what has run");
    let starts: std::collections::HashSet<u64> = l.starts.iter().map(|p| if let Place::Module(n, at) = p && *n == name { base + at } else { panic!("{p:?}") }).collect();
    // Those that are sure, and what they call.
    assert!(starts.len() == l.starts.len() && starts.len() > doc(&h).know.starts.len());
    assert!(doc(&h).know.starts.iter().all(|s| starts.contains(s)));
    assert!(l.starts.contains(&Place::Module(name.clone(), f[3] - base)));
    // Calls through pointers, where only running shows the target.
    assert!(!l.calls.is_empty() && l.calls.len() <= 10_000);
    let image = doc(&h).image.clone().unwrap();
    for p in l.calls.iter().step_by(l.calls.len() / 50 + 1) {
        let Place::Module(_, rva) = p else { panic!("{p:?}") };
        let i = doc(&h).insn_at(image.va_to_offset(base + rva).unwrap()).unwrap();
        assert!(i.flow == Flow::Call && doc(&h).buffer.view().byte(i.offset) != Some(0xE8), "{}", i.text());
    }
    // Some of them have run, so what is inside them is worth marking.
    round(&mut h, 0, "First round", &f, &f, true);
    settle(&mut h, 120);
    let l = told(&mut h).pop().expect("it is told again");
    assert!(!l.blocks.is_empty() && l.round == 0);
    assert!(l.blocks.iter().all(|(p, b)| matches!(p, Place::Module(_, rva) if f.contains(&(base + rva))) && !b.is_empty()));
    // Nothing new, nothing said.
    settle(&mut h, 120);
    assert_eq!(told(&mut h).len(), 0);

    // A new round, named by the user.
    run(&mut h, Cmd::NewRound);
    settle(&mut h, 20);
    typed(&mut h, "Clicked Check");
    shot(&mut h, "round-name");
    press(&mut h, Key::Enter);
    settle(&mut h, 20);
    assert_eq!((h.state().debug.learn.round, h.state().debug.learn.name.as_str()), (1, "Clicked Check"));
    let l = told(&mut h);
    assert!(!l.is_empty() && l.iter().all(|l| l.round == 1));
    assert!(h.query_by_label("New in this round 0").is_some() && h.query_by_label("Nothing new yet").is_some());
    // It is about what happens from here on, so going on does not begin another.
    run(&mut h, Cmd::DebugRun);
    assert_eq!((h.state().debug.learn.round, h.state().debug.learn.name.as_str()), (1, "Clicked Check"));
    assert!(told(&mut h).is_empty());
    // Nothing has run in it, so at the next pause it only gets another name.
    let mut v = (*h.state().debug.view().unwrap()).clone();
    (v.stop, v.revision) = (v.stop + 1, v.revision + 1);
    h.state_mut().debug.state.stand_in.as_mut().unwrap().view = v.into();
    settle(&mut h, 20);
    run(&mut h, Cmd::NewRound);
    settle(&mut h, 20);
    typed(&mut h, "Clicked OK");
    press(&mut h, Key::Enter);
    settle(&mut h, 20);
    run(&mut h, Cmd::DebugRun);
    assert_eq!((h.state().debug.learn.round, h.state().debug.learn.name.as_str()), (1, "Clicked OK"));

    // Forgetting takes the marks back, and the log of this file with them.
    let b = module(&h).build.unwrap();
    run(&mut h, Cmd::Forget);
    settle(&mut h, 90);
    assert!(h.state().debug.told.store.get(&b).is_none());
    assert!(told(&mut h).iter().all(|l| l.round == 2 && l.blocks.is_empty()));
    assert!(h.query_by_label_contains("Ran ").is_none());
}

/// Nobody pressed Enter, and the field is out of sight.
#[test]
fn a_name_belongs_to_the_round_it_was_typed_for() {
    let (mut h, _) = exe(Panel::Symbols);
    settle(&mut h, 60);
    let f = functions(&h, 8);
    runs(&mut h, Status::Running, f[0]);
    run(&mut h, Cmd::Learn);
    round(&mut h, 0, "First round", &f, &f[..2], true);
    run(&mut h, Cmd::NewRound);
    settle(&mut h, 20);
    typed(&mut h, "Clicked");
    bring(&mut h, Panel::Strings);
    settle(&mut h, 30);
    let now = |h: &H| (h.state().debug.learn.round, h.state().debug.learn.name.clone());
    assert_eq!(now(&h), (1, "Clicked".into()));
    for n in 2..4 {
        runs(&mut h, Status::Stopped(Reason::Pause), f[0]);
        run(&mut h, Cmd::DebugRun);
        settle(&mut h, 20);
        assert_eq!(now(&h), (n, "After stop 1".into()));
        runs(&mut h, Status::Running, f[0]);
        h.state_mut().debug.learn.on = false;
        run(&mut h, Cmd::Learn);
    }
    // The next one can be named as ever.
    round(&mut h, 3, "After stop 1", &f, &f[2..4], true);
    run(&mut h, Cmd::NewRound);
    settle(&mut h, 20);
    typed(&mut h, "Closed");
    press(&mut h, Key::Enter);
    settle(&mut h, 20);
    assert_eq!(now(&h), (4, "Closed".into()));
}

#[test]
fn what_a_function_takes_can_be_kept() {
    let game = dll::Dll { base: dll::LIKES, ..dll::Dll::new("game.exe", 1, 0) };
    let mut h = app(Panel::Template, Buffer::from_vec(game.file.clone()));
    settle(&mut h, 60);
    let call = |seq| {
        let kinds = [Kinds::of(Kinds::TEXT), Kinds::UNKNOWN, Kinds::of(Kinds::HANDLE), Kinds::UNKNOWN, Kinds::UNKNOWN, Kinds::UNKNOWN];
        Entry::of(seq, dll::at(0, 0x1007), What::Call { to: dll::at(0, 0x1100), name: None, args: [0; 6], kinds, texts: Box::new([]) })
    };
    let debug = &mut h.state_mut().debug;
    let changed = dll::fold(&mut debug.told.store, &[&game], vec![call(1), call(2)]);
    debug.changed.extend(changed);
    settle(&mut h, 120);
    let va = dll::LIKES + 0x1100;
    let sig = |h: &H| doc(h).know.sigs.get(&va).map(|s| (s.origin, s.params.iter().map(|p| p.form.clone()).collect::<Vec<_>>()));
    // It is worked out in the background, which nobody is told of.
    let start = std::time::Instant::now();
    while sig(&h).is_none() && start.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    assert_eq!(sig(&h), Some((Origin::Seen, vec![Form::Text, Form::Any, Form::Handle])));
    go(&mut h, 0x1104..0x1105);
    settle(&mut h, 60);
    shot(&mut h, "insights-seen");
    assert!(h.query_by_label_contains("What sub_180001100 was called with").is_some());
    // Not in the function before it.
    go(&mut h, 0x1050..0x1051);
    assert!(h.query_by_label_contains("was called with").is_none());
    go(&mut h, 0x1100..0x1101);
    click(&mut h, "Keep");
    let proto = "uintptr_t sub_180001100(char *arg1, uintptr_t arg2, HANDLE arg3)";
    assert!(matches!(last(&h), [Action::SetProto(at, p)] if *at == va && p == proto), "{}", last(&h).len());
    settle(&mut h, 60);
    // Once such a line can be read, it is the user's word from now on.
    if call::parse(proto, &doc(&h).know.types, 64).is_ok() {
        assert_eq!(sig(&h).unwrap().0, Origin::User);
        assert!(h.query_by_label_contains("was called with").is_none());
    }
}

#[test]
fn enter_follows_where_a_call_went() {
    let (mut h, _) = exe(Panel::Symbols);
    settle(&mut h, 60);
    let (image, f) = (doc(&h).image.clone().unwrap(), functions(&h, 2));
    let text = image.sections.iter().find(|s| s.exec).unwrap().clone();
    let snap = doc(&h).buffer.snapshot();
    // `call rax`
    let at = (text.offset..text.offset + text.size).find(|o| *snap.slice(*o..*o + 2) == [0xFF, 0xD0] && doc(&h).insn_at(*o).is_some_and(|i| i.offset == *o && i.flow == Flow::Call)).unwrap();
    let from = image.offset_to_va(at).unwrap();
    go(&mut h, at..at + 1);
    run(&mut h, Cmd::Follow);
    assert_eq!(doc(&h).view.cursor, at, "nobody knows");
    let went = |to| Entry::of(1, spot(&h, from), What::Went { to: spot(&h, to), name: None });
    let (one, two) = (went(f[0]), went(f[1]));
    saw(&mut h, (0, ""), Batch { entries: vec![one], ..Default::default() });
    run(&mut h, Cmd::Follow);
    assert_eq!(doc(&h).va(doc(&h).view.cursor), Some(f[0]));
    // Of two places it is the one that the row names.
    go(&mut h, at..at + 1);
    saw(&mut h, (0, ""), Batch { entries: vec![two], ..Default::default() });
    let named = doc(&h).rows.target(at).unwrap();
    assert!([f[0], f[1]].contains(&named));
    run(&mut h, Cmd::Follow);
    assert_eq!(doc(&h).va(doc(&h).view.cursor), Some(named));
}

#[test]
fn offers_fit_the_moment() {
    let (mut h, _) = exe(Panel::Template);
    settle(&mut h, 60);
    let f = functions(&h, 6);
    let offered = |h: &H| {
        let app = h.state();
        offers::now(&app.debug.look().on(doc(h)), app.debug.look().story).into_iter().map(|c| c.act).collect::<Vec<_>>()
    };
    let probe = |v: &[Action], want: Probe| v.iter().any(|a| matches!(a, Action::Probe(p) if *p == want));
    assert!(offered(&h).is_empty(), "nothing runs");
    runs(&mut h, Status::Running, f[0]);
    assert!(offered(&h).is_empty(), "it does not stand still");
    runs(&mut h, Status::Stopped(Reason::Pause), f[0]);
    assert!(probe(&offered(&h), Probe::Learn));
    click(&mut h, "More");
    shot(&mut h, "offers");
    assert!(h.query_by_label_contains("Learn while it runs").is_none(), "it is the same");
    click(&mut h, "Learn what runs from here");
    assert!(h.state().debug.learn.on);
    // Something has been learned, so that offer is gone and what is new can be recorded.
    round(&mut h, 0, "First round", &f, &[f[0]], true);
    assert!(!probe(&offered(&h), Probe::Learn));
    round(&mut h, 1, "Round 2", &f, &[f[3], f[2]], true);
    assert!(probe(&offered(&h), Probe::Record(f[3])), "the first of them");
    runs(&mut h, Status::Stopped(Reason::NewCode), f[0]);
    assert!(probe(&offered(&h), Probe::CompareModule));
    assert!(offered(&h).len() <= 4);
}

#[test]
fn probes_are_carried_out() {
    let (mut h, _) = exe(Panel::Template);
    settle(&mut h, 60);
    let f = functions(&h, 6);
    let act = |h: &mut H, p: Probe| {
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Probe(p));
        settle(h, 5);
    };
    // Before the program runs, what is wanted waits for it.
    act(&mut h, Probe::RunPast(f[2]));
    let past = |b: &Breakpoint, h: &H| b.once && b.trigger == Trigger::ExecuteHardware && b.place == Place::Module(module(h).name.to_lowercase(), f[2] - module(h).base);
    assert!(past(&h.state().debug.breakpoints[0], &h), "a byte written there would be decrypted with the rest");
    act(&mut h, Probe::RunPast(f[2]));
    assert_eq!(h.state().debug.breakpoints.len(), 1, "once is enough");
    // The processor watches four places, and hexed does not make do with something harmful.
    h.state_mut().debug.breakpoints = (3..7).map(|n| Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(Place::Address(n * 0x1000)) }).collect();
    act(&mut h, Probe::RunPast(f[2]));
    assert_eq!(h.state().debug.breakpoints.len(), 4);
    assert!(h.state().messages().last().unwrap().starts_with("All four hardware breakpoints are in use"));
    h.state_mut().debug.breakpoints.clear();
    act(&mut h, Probe::LogBoth(f[1]));
    let b = h.state().debug.breakpoints[0].clone();
    assert_eq!((b.then, b.log.as_str()), (Then::Log, ""), "a function is logged with its arguments");
    // At a call of something that compares, both texts.
    let image = doc(&h).image.clone().unwrap();
    let text = image.sections.iter().find(|s| s.exec).unwrap().clone();
    let at = (text.offset..text.offset + text.size).find(|o| doc(&h).buffer.view().byte(*o) == Some(0xE8) && doc(&h).insn_at(*o).is_some_and(|i| i.offset == *o && i.flow == Flow::Call)).unwrap();
    act(&mut h, Probe::LogBoth(image.offset_to_va(at).unwrap()));
    let b = h.state().debug.breakpoints[1].clone();
    assert!(b.log.ends_with(r#"("{text(rcx)}", "{text(rdx)}")"#) && Template::parse(&b.log, 64).is_ok(), "{}", b.log);
    // While it runs, all of it means the program.
    runs(&mut h, Status::Stopped(Reason::Pause), f[0]);
    sent(&mut h);
    act(&mut h, Probe::RunPast(f[2]));
    assert!(matches!(&sent(&mut h)[..], [Command::AddBreakpoint(b), Command::Continue] if past(b, &h)));
    act(&mut h, Probe::Record(f[2]));
    assert!(sent(&mut h).iter().any(|c| matches!(c, Command::RunTo(va) if *va == f[2])));
    // It stands elsewhere, so there is nothing to skip.
    act(&mut h, Probe::Skip(f[2]));
    assert!(sent(&mut h).is_empty());
}

/// A chip that stayed would set the same breakpoint again with every click.
#[test]
fn an_offer_that_was_taken_is_gone() {
    let (mut h, _) = exe(Panel::Template);
    settle(&mut h, 60);
    let image = doc(&h).image.clone().unwrap();
    let text = image.sections.iter().find(|s| s.exec).unwrap().clone();
    let at = (text.offset..text.offset + text.size).find(|o| doc(&h).buffer.view().byte(*o) == Some(0xE8) && doc(&h).insn_at(*o).is_some_and(|i| i.offset == *o && i.flow == Flow::Call)).unwrap();
    let (va, to) = (image.offset_to_va(at).unwrap(), doc(&h).insn_at(at).unwrap().target.unwrap());
    learn(&mut h, |k| k.image = Some(Arc::new(k.image.as_ref().unwrap().with_symbols(vec![symbol("memcmp", to, Source::User, "")]))));
    runs(&mut h, Status::Stopped(Reason::Breakpoint(1)), va);
    sent(&mut h);
    let label = "Log what memcmp compares here";
    click(&mut h, "More");
    click(&mut h, label);
    let [Command::AddBreakpoint(b)] = &sent(&mut h)[..] else { panic!() };
    // The engine has it now.
    let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
    let mut v = (*s.view).clone();
    (v.revision, v.breakpoints) = (2, vec![dbg::Armed { id: 1, spec: b.clone(), address: None, hits: 0, error: String::new() }]);
    s.view = Arc::new(v);
    settle(&mut h, 10);
    click(&mut h, "More");
    assert!(h.query_by_label("Run to cursor").is_some() && h.query_by_label(label).is_none());
    press(&mut h, Key::Escape);
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Probe(Probe::LogBoth(va)));
    // The one it has may learn which line of the source it is on.
    let again = sent(&mut h);
    assert!(!again.iter().any(|c| matches!(c, Command::AddBreakpoint(_))), "there is one like it: {again:?}");
    // A chip clicked twice does not take back what it did.
    for _ in 0..2 {
        h.state_mut().act(&ctx, Action::Probe(Probe::Learn));
    }
    assert!(h.state().debug.learn.on);
}

#[test]
fn an_insight_says_what_running_it_would_tell() {
    let (mut h, _) = exe(Panel::Template);
    settle(&mut h, 60);
    let image = doc(&h).image.clone().unwrap();
    let text = image.sections.iter().find(|s| s.exec).unwrap().clone();
    // `jne` with a short distance, as at the end of a loop.
    let at = (text.offset..text.offset + text.size).find(|o| doc(&h).buffer.view().byte(*o) == Some(0x75) && doc(&h).insn_at(*o).is_some_and(|i| i.offset == *o && i.flow == Flow::Cond)).unwrap();
    go(&mut h, at..at + 1);
    let undo = Suggestion::Decode { range: 0..16, op: Op::Xor, key: vec![0x5A] };
    doc_mut(&mut h).insights = vec![
        Insight { id: "code.xorloop", title: "Self-decrypting loop, key 5A".into(), detail: "It rewrites a buffer in place, 16 bytes from 0x0".into(), range: Some(at - 6..at + 2), confidence: 0.93, action: Some(("Decrypt it".into(), undo)) },
        Insight { id: "survey.packed", title: "Packed code in .text".into(), detail: "98% of this executable section is random-looking data, not instructions".into(), range: None, confidence: 0.92, action: Some(("Go there".into(), Suggestion::Goto(at))) },
    ];
    steps(&mut h, 60);
    shot(&mut h, "insights-running");
    assert!(h.query_by_label("Run to new code").is_some());
    assert!(h.query_by_label("Decrypt it").is_some(), "the file alone is still enough for that");
    click(&mut h, "Run past it");
    let after = image.offset_to_va(at + 2).unwrap();
    assert!(h.state().debug.breakpoints.iter().any(|b| b.once && b.place == Place::Module(module(&h).name.to_lowercase(), after - image.base)));
    steps(&mut h, 60);
    assert!(h.query_by_label("Run past it").is_none() && h.query_by_label("Decrypt it").is_some());
}

/// The loop also decrypts the bytes right behind it, where a breakpoint would be written.
#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn running_past_a_loop_leaves_what_it_decrypts_alone() {
    use common::{Run, build, launch};
    let f = build("decrypts", 64).expect("the x64 compiler");
    let behind = f.plus("stub", 0x16);
    // As far as the program goes from the points that the button set.
    let gets_there = |r: Run, stops: u64| {
        let v = r.until("behind the loop", |v| v.stop > stops || !v.alive());
        assert!(v.stopped() && v.ip() == v.address(&behind), "{:?} at {:X?}", v.status, v.ip());
        assert!(v.breakpoints.is_empty(), "it was for once");
        assert_eq!(r.read::<6>(v.ip().unwrap()), [0xB8, 42, 0, 0, 0, 0xC3]);
        assert_eq!(r.finish(), 42);
    };
    let mut h = app(Panel::Template, Buffer::open(&f.path).unwrap());
    settle(&mut h, 60);
    let at = doc(&h).image.as_ref().map(|i| i.va_to_offset(i.base + f.exports["stub"]).unwrap()).unwrap();
    go(&mut h, at + 12..at + 13);
    settle(&mut h, 120);
    click(&mut h, "Run past it");
    gets_there(Run::new(&f, "", h.state().debug.breakpoints.clone()), 0);

    // From a stop it is set in the program, which then goes on.
    let r = Run::start(dbg::Launch { first_stop: dbg::FirstStop::Entry, ..launch(&f, "") }, vec![]);
    r.first();
    h.state_mut().debug.breakpoints.clear();
    let ip = doc(&h).image.as_ref().unwrap().entry.unwrap();
    runs(&mut h, Status::Stopped(Reason::Ready), ip);
    sent(&mut h);
    let ctx = h.ctx.clone();
    let va = doc(&h).va(at + 0x16).unwrap();
    h.state_mut().act(&ctx, Action::Probe(Probe::RunPast(va)));
    for c in sent(&mut h) {
        r.session.send(c);
    }
    gets_there(r, 1);
}

/// Watched functions and strings that were used, and nothing keeps the window painting.
#[test]
fn what_was_seen_comes_to_rest() {
    let (mut h, _) = exe(Panel::Symbols);
    settle(&mut h, 60);
    let f = functions(&h, 6);
    runs(&mut h, Status::Stopped(Reason::Pause), f[0]);
    run(&mut h, Cmd::Learn);
    round(&mut h, 0, "First round", &f, &f[..3], true);
    for panel in [Panel::Symbols, Panel::Strings, Panel::Template, Panel::Structure] {
        bring(&mut h, panel);
        settle(&mut h, 200);
        for _ in 0..20 {
            h.step();
            let wait = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
            assert!(wait >= Duration::from_millis(200), "{panel:?}: {wait:?} {:?}", h.ctx.repaint_causes());
        }
    }
}

/// Every second there can be a new list for the engine, and four times as often one for the panel.
#[test]
fn learning_from_a_large_library_stays_smooth() {
    let Ok(file) = Buffer::open(std::path::Path::new("C:/Windows/System32/mshtml.dll")) else { return };
    let mut h = app(Panel::Symbols, file);
    settle(&mut h, 60);
    let starts: Vec<u64> = doc(&h).know.starts.iter().copied().take(100_000).collect();
    assert!(starts.len() > 50_000);
    // Not of Windows, for this once.
    let m = Module { path: "C:/games/big.dll".into(), ..module(&h) };
    let view = dbg::View { revision: 1, stop: 1, status: Status::Running, pid: 4242, program: m.path.clone(), modules: vec![m.clone()].into(), ..Default::default() };
    h.state_mut().debug.state.stand_in = Some(StandIn::new(view, None));
    run(&mut h, Cmd::Learn);
    let (image, snap, base) = (doc(&h).image.clone().unwrap(), doc(&h).buffer.snapshot(), m.base);
    let folder = Folder { modules: &[m], regions: &[], round: (0, "First round"), recorded: false, bytes: &|va, out| evidence::bytes(&image, &snap, va, out), failed: &|_, _| false, field: &|_| None, block: &|_| None };
    let at = |va: &u64| Spot { module: 0, offset: va - base };
    let tell = |h: &mut H, b: Batch| {
        let changed = h.state_mut().debug.told.store.fold(&b, &folder);
        h.state_mut().debug.changed.extend(changed);
        let mut worst = Duration::ZERO;
        for _ in 0..90 {
            let t = Instant::now();
            h.step();
            worst = worst.max(t.elapsed());
            std::thread::sleep(Duration::from_millis(2));
        }
        worst
    };
    tell(&mut h, Batch { marked: starts.iter().map(|va| Placed { at: at(va), round: 0, start: true }).collect(), complete: Some(0), ..Default::default() });
    // Other work on the computer hits some of them. The window would be late in all.
    let parts = 0..6;
    let mut frame = |n: usize| tell(&mut h, Batch { ran: starts.iter().skip(n).step_by(6).map(|va| Ran { at: at(va), round: 0, order: 0 }).collect(), ..Default::default() });
    let worst: Vec<Duration> = parts.map(&mut frame).collect();
    println!("slowest frames {worst:?}");
    assert!(worst.iter().min().unwrap() < &Duration::from_millis(25), "{worst:?}");
    // And it all got there.
    settle(&mut h, 120);
    assert!(h.query_by_label(&format!("Ran {}", hexed::ui::widgets::commas(starts.len() as u64))).is_some());
    let last = sent(&mut h).into_iter().filter_map(|c| if let Command::Learn(l) = c { Some(l) } else { None }).last().unwrap();
    assert!(last.starts.len() >= starts.len() && last.blocks.len() > starts.len() / 4);
}
