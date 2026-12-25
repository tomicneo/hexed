//! Following numbers in a window of its own, beside the main one.
#![cfg(windows)]
mod desk;
mod window;
use hexed::ui::{
    panes::{Do, Hold},
    trail::{self, Hop},
};
use window::*;

type Two = desk::Two<App>;

fn two() -> (Two, u64) {
    let file = std::fs::read(std::path::Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/version.dll")).unwrap();
    let ctx = egui::Context::default();
    let app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let mut t = Two::over(ctx, app, |app, ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest()));
    t.demo.add(Buffer::from_vec(file));
    rest(&mut t);
    let exports = trail::landmarks(&t.demo.docs[0]).iter().find(|l| l.0 == "version exports").unwrap().1;
    (t, exports)
}

fn rest(t: &mut Two) {
    t.step(40);
    let start = Instant::now();
    while t.demo.busy() {
        assert!(start.elapsed().as_secs() < 60, "background work never finished");
        std::thread::sleep(Duration::from_millis(2));
        t.step(1);
    }
    t.step(30);
}

fn act(t: &mut Two, a: Action) {
    let ctx = t.ctx.clone();
    t.demo.act(&ctx, a);
    t.step(20);
}

fn cursor(t: &Two, pane: u64) -> u64 {
    t.demo.view_of(pane).unwrap_or(&t.demo.docs[0].view).cursor
}

#[test]
fn numbers_are_followed_in_a_window_of_their_own() {
    let (mut t, exports) = two();
    act(&mut t, Action::Goto(exports + 32));
    act(&mut t, Action::Reveal(View::Bytes));
    act(&mut t, Action::Panes(Do::Out));
    let w = t.others()[0];
    let pane = t.demo.panes.layout().windows[0].node.groups()[0].panes[0].id;
    assert_eq!(cursor(&t, pane), exports + 32);
    let d = &t.demo.docs[0];
    let names = d.image.as_ref().unwrap();
    let names = names.va_to_offset(names.base + u32::from_le_bytes(d.buffer.view().slice(exports + 32..exports + 36).as_ref().try_into().unwrap()) as u64).unwrap();
    t.key(w, Modifiers::NONE, Key::Enter);
    assert_eq!((cursor(&t, pane), cursor(&t, View::Bytes.id())), (names, exports + 32), "only the window walks");
    t.key(w, Modifiers::NONE, Key::Enter);
    let first = cursor(&t, pane);
    t.key(w, Modifiers::ALT, Key::ArrowDown);
    assert!(cursor(&t, pane) > first);
    for _ in 0..3 {
        t.key(w, Modifiers::ALT, Key::ArrowLeft);
    }
    assert_eq!(cursor(&t, pane), exports + 32);
    // The main window has walked nowhere, and can.
    assert!(trail::parts(&t.demo.docs[0]).is_none());
    let main = t.demo.panes.rect(View::Bytes.id()).unwrap().1;
    let at = t.on(0, main.center());
    t.click(0, at);
    act(&mut t, Action::Trail(Hop::Into(exports + 32)));
    assert_eq!((cursor(&t, pane), cursor(&t, View::Bytes.id())), (exports + 32, names));
}

#[test]
fn the_other_end_can_be_in_a_window_of_its_own() {
    let (mut t, exports) = two();
    act(&mut t, Action::Goto(exports + 32));
    act(&mut t, Action::Panes(Do::Leads));
    let id = t.demo.panes.layout().groups().flat_map(|(_, g)| g.here()).find(|p| p.hold == Hold::Leads).unwrap().id;
    let first = cursor(&t, id);
    let title = t.demo.panes.rect(id).unwrap().1.min + vec2(60.0, 15.0);
    let at = t.on(0, title);
    t.click(0, at);
    act(&mut t, Action::Panes(Do::Out));
    let w = t.others()[0];
    assert_eq!(t.demo.panes.rect(id).unwrap().0, w);
    assert_eq!(cursor(&t, id), first);
    // It goes along with the cursor of the main window.
    act(&mut t, Action::Goto(exports + 36));
    t.step(20);
    assert_ne!(cursor(&t, id), first);
    t.desk.borrow_mut().windows.get_mut(&w).unwrap().close = true;
    t.step(20);
    assert!(t.others().is_empty());
}
