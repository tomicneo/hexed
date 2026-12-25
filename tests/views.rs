//! Each pane goes its own way through one file. PNGs go to `shots/know-trails-*.png`.
#![cfg(windows)]
mod window;
use egui_kittest::kittest::NodeT;
use hexed::ui::{
    panes::{Do, Hold, Side},
    trail::{self, Hop},
};
use window::*;

fn act(h: &mut H, a: Action) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, a);
    settle(h, 30);
}

/// Parts of trails that are on screen in this pane.
fn trail_in(h: &H, pane: u64) -> Vec<String> {
    let r = h.state().panes.rect(pane).unwrap().1;
    let mut all: Vec<_> = h.query_all_by_label_contains("Trail: ").map(|n| (n.rect(), n.accesskit_node().label().unwrap())).filter(|(at, _)| r.contains_rect(*at)).collect();
    all.sort_by(|a, b| a.0.left().total_cmp(&b.0.left()));
    all.into_iter().map(|(_, l)| l.trim_start_matches("Trail: ").to_string()).collect()
}

fn version() -> (H, u64) {
    let file = std::fs::read(std::path::Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/version.dll")).unwrap();
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(Buffer::from_vec(file));
    settle(&mut h, 60);
    let exports = trail::landmarks(doc(&h)).iter().find(|l| l.0 == "version exports").unwrap().1;
    (h, exports)
}

fn cursor(h: &H, pane: u64) -> u64 {
    h.state().view_of(pane).unwrap_or(&doc(h).view).cursor
}

#[test]
fn every_pane_has_a_trail_of_its_own() {
    let (mut h, exports) = version();
    let main = View::Bytes.id();
    act(&mut h, Action::Goto(exports + 32));
    h.state_mut().panes.reveal(View::Bytes);
    act(&mut h, Action::Panes(Do::Pin));
    let pinned = h.state().panes.focused().unwrap().id;
    assert_ne!(pinned, main);
    act(&mut h, Action::Panes(Do::Move(Side::Bottom)));
    // The keys go to the pinned one, and only it walks.
    press(&mut h, Key::Enter);
    let names = cursor(&h, pinned);
    assert_eq!(trail_in(&h, pinned), ["version", "Export directory", "AddressOfNames"]);
    assert_eq!((cursor(&h, main), trail_in(&h, main)), (exports + 32, vec![]));
    press(&mut h, Key::Enter);
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(20);
    assert_eq!(trail_in(&h, pinned).last().unwrap(), "[1]");
    shot(&mut h, "trails-pinned");
    // The other goes somewhere else meanwhile.
    h.state_mut().panes.reveal(View::Bytes);
    act(&mut h, Action::Trail(Hop::Into(exports + 12)));
    let last = |t: Vec<String>| t.last().cloned().unwrap();
    assert_eq!((last(trail_in(&h, main)).as_str(), last(trail_in(&h, pinned)).as_str()), ("Name", "[1]"));
    // Back leads each to the number it followed.
    act(&mut h, Action::Trail(Hop::Back));
    assert_eq!(cursor(&h, main), exports + 12);
    assert_ne!(cursor(&h, pinned), names);
}

#[test]
fn a_pane_that_shows_the_other_end_goes_along() {
    let (mut h, exports) = version();
    act(&mut h, Action::Goto(exports + 32));
    act(&mut h, Action::Panes(Do::Leads));
    let id = h.state().panes.layout().groups().flat_map(|(_, g)| g.here()).find(|p| p.hold == Hold::Leads).unwrap().id;
    let there = |h: &H| {
        let d = doc(h);
        u32::from_le_bytes(d.buffer.view().slice(d.view.cursor..d.view.cursor + 4).as_ref().try_into().unwrap())
    };
    let rva = |h: &H| (doc(h).va(cursor(h, id)).unwrap() - doc(h).image.as_ref().unwrap().base) as u32;
    assert_eq!(rva(&h), there(&h));
    // Along the names, row by row.
    press(&mut h, Key::Enter);
    let mut seen = vec![];
    for _ in 0..4 {
        assert_eq!(rva(&h), there(&h));
        seen.push(rva(&h));
        for _ in 0..4 {
            press(&mut h, Key::ArrowRight);
        }
    }
    seen.dedup();
    assert_eq!(seen.len(), 4);
    // Where nothing leads anywhere it stays with what it has.
    let last = cursor(&h, id);
    act(&mut h, Action::Goto(exports));
    assert_eq!(cursor(&h, id), last);
}
