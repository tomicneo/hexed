//! The listing as boxes that lead into each other: how it is reached, moved in and what its rows do.
mod window;
use hexed::re::graph::{Graph, Way};
use hexed::ui::panes::{Do, Preset};
use window::*;

/// This test binary with the code in the middle, at a function with a choice and a loop that has as
/// many blocks as `of` says.
fn at_function(of: std::ops::Range<usize>) -> (H, Graph) {
    let mut h = app(Panel::Symbols, own());
    let start = Instant::now();
    while doc(&h).image.is_none() {
        assert!(start.elapsed().as_secs() < 90, "headers were never read");
        settle(&mut h, 5);
    }
    let d = doc(&h);
    let text = d.image.as_ref().unwrap().sections.iter().find(|s| s.exec).unwrap().range();
    let g = (0..4000u64)
        .filter_map(|k| Graph::read(d.buffer.view(), d.image.as_ref(), d.mode(), text.start + (text.end - text.start) / 4000 * k).ok())
        .find(|g| of.contains(&g.blocks.len()) && (5..=12).contains(&g.blocks[0].insns.len()) && g.blocks[0].out.len() == 2 && g.blocks.iter().enumerate().any(|(n, b)| b.out.iter().any(|o| o.0 <= n && o.1 != Way::Case)))
        .expect("a function with a loop");
    h.state_mut().act(&egui::Context::default(), Action::Panes(Do::Apply(Preset::Code)));
    settle(&mut h, 40);
    let first = g.blocks[g.first].insns[0].offset;
    go(&mut h, first..first + 1);
    (h, g)
}

fn listing(h: &mut H) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Reveal(View::Disassembly));
    settle(h, 10);
}

fn drawn(h: &H) -> bool {
    matches!(doc(h).disasm.graph, Some(Ok(_)))
}

#[test]
fn space_draws_the_function_and_lists_it_again() {
    let (mut h, g) = at_function(9..26);
    listing(&mut h);
    assert!(!drawn(&h));
    shot(&mut h, "graph-0-list");
    press(&mut h, Key::Space);
    assert!(h.state().settings.graph && drawn(&h));
    settle(&mut h, 30);
    shot(&mut h, "graph-1");
    // The keys go through the box, and on along its lines.
    let block = &g.blocks[g.first];
    for i in &block.insns[1..] {
        press(&mut h, Key::ArrowDown);
        assert_eq!(doc(&h).code(), i.offset);
    }
    press(&mut h, Key::ArrowDown);
    let on = block.out.iter().find(|o| o.1 == Way::Falls).unwrap().0;
    assert_eq!(doc(&h).code(), g.blocks[on].insns[0].offset);
    press(&mut h, Key::ArrowUp);
    assert!(g.blocks.iter().any(|b| b.insns.last().unwrap().offset == doc(&h).code()));
    press(&mut h, Key::End);
    assert_eq!(doc(&h).code(), g.blocks.last().unwrap().insns.last().unwrap().offset);
    settle(&mut h, 40);
    shot(&mut h, "graph-2-end");
    let at = doc(&h).code();
    press(&mut h, Key::Space);
    assert!(!h.state().settings.graph && !drawn(&h));
    assert_eq!(doc(&h).code(), at, "the cursor stays where it is");
}

#[test]
fn it_is_moved_by_hand_and_comes_back() {
    let (mut h, g) = at_function(30..70);
    listing(&mut h);
    press(&mut h, Key::Space);
    settle(&mut h, 30);
    shot(&mut h, "graph-3-large");
    let r = h.get_by_label("Instructions").rect();
    let spot = pos2(r.left() + 14.0, r.bottom() - 14.0);
    let before = h.render().unwrap();
    h.hover_at(spot);
    h.step();
    h.event(Event::PointerButton { pos: spot, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    for n in 1..=10 {
        h.hover_at(spot + vec2(n as f32 * 12.0, n as f32 * -20.0));
        h.step();
    }
    h.event(Event::PointerButton { pos: spot + vec2(120.0, -200.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    settle(&mut h, 40);
    shot(&mut h, "graph-4-moved");
    assert_ne!(before.as_raw(), h.render().unwrap().as_raw(), "nothing moved");
    let first = g.blocks[g.first].insns[0].offset;
    assert_eq!(doc(&h).code(), first, "moving it does not move the cursor");
    listing(&mut h);
    press(&mut h, Key::ArrowDown);
    settle(&mut h, 40);
    shot(&mut h, "graph-5-back");
    // The overview leads anywhere.
    let map = h.get_by_label("Overview of the graph").rect();
    click_at(&mut h, pos2(map.center().x, map.bottom() - 12.0), PointerButton::Primary);
    settle(&mut h, 40);
    shot(&mut h, "graph-6-overview");
    assert_eq!(doc(&h).code(), g.blocks[g.first].insns[1].offset, "what lies below the overview is not clicked");
}

#[test]
fn a_click_in_a_box_picks_the_instruction() {
    let (mut h, g) = at_function(9..26);
    listing(&mut h);
    press(&mut h, Key::Space);
    settle(&mut h, 30);
    let third = &g.blocks[g.first].insns[2];
    let row = h.get_all_by_label_contains(&third.text()).next().expect("its row").rect();
    click_at(&mut h, row.center(), PointerButton::Primary);
    assert_eq!(doc(&h).code(), third.offset);
}

/// Data has no function, so there the list stays, also when boxes are asked for.
#[test]
fn where_there_is_no_function_there_is_a_list() {
    let mut h = app(Panel::Symbols, own());
    let start = Instant::now();
    while doc(&h).image.is_none() {
        assert!(start.elapsed().as_secs() < 90, "headers were never read");
        settle(&mut h, 5);
    }
    // The headers show no code at all, neither as a list nor as boxes.
    let data = doc(&h).image.as_ref().unwrap().sections.iter().find(|s| s.name == ".rdata").unwrap().offset;
    go(&mut h, data..data + 1);
    listing(&mut h);
    press(&mut h, Key::Space);
    assert!(h.state().settings.graph, "it is not switched on");
    assert!(!drawn(&h), "drawn at {:X}", doc(&h).code());
    settle(&mut h, 20);
    shot(&mut h, "graph-7-none");
}

/// A click on a line leads to its other end, and at the upper one to the jump, not into the middle of it.
#[test]
fn a_line_leads_to_an_instruction_at_either_end() {
    let (mut h, g) = at_function(9..26);
    listing(&mut h);
    press(&mut h, Key::Space);
    settle(&mut h, 60);
    let first = &g.blocks[g.first];
    let row = |h: &H, i: &hexed::re::disasm::Insn| h.query_all_by_label_contains(&format!("{:X} ", i.va)).map(|n| n.rect()).find(|r| r.width() > 60.0);
    let below = row(&h, first.insns.last().unwrap()).unwrap_or_else(|| panic!("the end of the first box, with {} instructions, is out of sight", first.insns.len()));
    let lower = first.out.iter().filter_map(|o| row(&h, &g.blocks[o.0].insns[0])).filter(|r| r.top() > below.bottom()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("the next box");
    // Close to the lower box the upper one is farther, and the other way round.
    let (jump, begins) = (first.insns.last().unwrap().offset, |at: u64| g.blocks.iter().any(|b| b.insns[0].offset == at));
    for (y, x, back) in [(lower.top() - 12.0, lower.center().x, true), (below.bottom() + 12.0, below.center().x, false)] {
        let line = (-20..20).map(|n| pos2(x + n as f32 * 3.0, y)).find(|p| {
            h.hover_at(*p);
            h.run_steps(2);
            h.output().platform_output.cursor_icon == egui::CursorIcon::PointingHand
        });
        click_at(&mut h, line.expect("a line between them"), PointerButton::Primary);
        settle(&mut h, 40);
        let to = doc(&h).code();
        assert!(if back { to == jump } else { to != first.insns[0].offset && begins(to) }, "{to:X}, and the jump is at {jump:X}");
        go(&mut h, first.insns[0].offset..first.insns[0].offset + 1);
        press(&mut h, Key::Space);
        press(&mut h, Key::Space);
        settle(&mut h, 60);
    }
}

/// Memory can stop being code while it is looked at. Then the keys belong to the list again.
#[test]
fn the_keys_come_back_to_the_list_where_code_was() {
    let (mut h, _) = at_function(9..26);
    listing(&mut h);
    press(&mut h, Key::Space);
    assert!(drawn(&h));
    let at = doc(&h).code();
    let mut image = (**doc(&h).image.as_ref().unwrap()).clone();
    image.sections.iter_mut().for_each(|s| s.exec = !s.range().contains(&at));
    learn(&mut h, |k| k.image = Some(Arc::new(image)));
    assert!(!drawn(&h) && doc(&h).code() == at);
    listing(&mut h);
    press(&mut h, Key::ArrowDown);
    assert!(doc(&h).code() > at, "still at {at:X}");
}
