//! What the classes find out by themselves: who writes a field, what unknown bytes are, and other objects
//! like one. PNGs go to `shots/know-meaning-*.png`.
//!
//! The strip is drawn over the pane by hand here, so these tests need no rows.
mod window;
use hexed::{
    dbg::{Armed, Batch, Breakpoint, Command, Entry, Place, Spot, Status, Then, Trigger, View as State, What, Writer},
    re::{heap::Block, know::Project},
    ui::{
        classes::{self, Act, guess, model::Key as RowKey, who},
        shape_ui,
    },
};
use std::path::Path;
use window::{game::*, *};

const PLAYER: &str = "struct Player {\n    BYTE unknown_0[0x18];\n    int health;\n    BYTE unknown_1C[0x14];\n};\n";

/// The window, with what this part of the classes draws in their pane.
struct Both(App);

impl eframe::App for Both {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.0.ui(ui, frame);
        let Some((_, rect)) = self.0.panes.rect(View::Classes.id()) else { return };
        let app = &mut self.0;
        let mut pane = std::mem::take(&mut app.classes.pane);
        let mut actions = vec![];
        if let Some(d) = classes::subject(app).and_then(|id| app.docs.iter().find(|d| d.id == id)) {
            who::strip(ui, rect.with_min_y(rect.top() + 80.0), &mut pane, &app.debug.look(), d, &mut actions);
        }
        app.classes.pane = pane;
        let ctx = ui.ctx().clone();
        actions.into_iter().for_each(|a| self.0.act(&ctx, a));
    }
}

struct T {
    h: Harness<'static, Both>,
    memory: Arc<Fake>,
    /// Numbers for breakpoints, as the engine gives them out.
    next: u32,
    seq: u64,
}

impl T {
    /// The program, with a player that is open as an object, and its pane.
    fn new() -> Self {
        let (mut first, memory) = program();
        let stand_in = first.state_mut().debug.state.stand_in.take();
        drop(first);
        let mut h: Harness<Both> = Harness::builder().with_size(vec2(1100.0, 860.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| Both(App::new(cc)));
        h.state_mut().0.panes.edit(|l| {
            l.show(View::Classes);
            l.close(View::Inspector.id()) | l.close(View::Disassembly.id())
        });
        h.state_mut().0.debug.state.stand_in = stand_in;
        let mut t = Self { h, memory, next: 10, seq: 0 };
        t.settle(20);
        t.act(Action::Class(Act::Append { doc: None, text: PLAYER.into() }));
        t.act(Action::Class(Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() }));
        t.act(Action::Rename(CODE, "hurt".into()));
        t.act(Action::Rename(CODE + 0x40, "turn".into()));
        t.settle(10);
        assert_eq!(t.kept().objects.len(), 1, "{:?}", t.app().messages());
        t
    }
    fn app(&self) -> &App {
        &self.h.state().0
    }
    fn settle(&mut self, frames: usize) {
        (0..frames).for_each(|_| self.h.step());
        let start = Instant::now();
        while self.app().busy() {
            assert!(start.elapsed().as_secs() < 60, "background work never finished");
            std::thread::sleep(Duration::from_millis(2));
            self.h.step();
        }
        (0..3).for_each(|_| self.h.step());
    }
    fn act(&mut self, a: Action) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().0.act(&ctx, a);
    }
    fn run(&mut self, cmd: Cmd) {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().0.run(&ctx, cmd);
    }
    fn kept(&self) -> Project {
        self.app().settings.projects.get(Path::new("C:/samples/game.exe")).cloned().unwrap_or_default()
    }
    fn focus(&mut self, key: &str) {
        self.h.state_mut().0.classes.pane.focus = Some(RowKey(key.into()));
    }
    /// What has been sent to the program since the last time, done as the engine does it.
    fn engine(&mut self) -> Vec<Command> {
        let sent = std::mem::take(&mut self.h.state_mut().0.program.sent);
        let player = self.player();
        for c in &sent {
            let c = c.clone();
            let id = self.next;
            self.change(|v| match c {
                Command::AddBreakpoint(b) => {
                    let address = if let Place::Path(_) = b.place { Some(player + 0x18) } else { v.address(&b.place) };
                    v.breakpoints.push(Armed { id, spec: b, address, hits: 0, error: String::new() });
                }
                Command::RemoveBreakpoint(id) => v.breakpoints.retain(|b| b.id != id),
                Command::ChangeBreakpoint(id, b) => v.breakpoints.iter_mut().filter(|x| x.id == id).for_each(|x| x.spec = b.clone()),
                _ => {}
            });
            self.next += 1;
        }
        sent
    }
    fn player(&self) -> u64 {
        let mut b = [0; 8];
        hexed::dbg::Memory::read(&*self.memory, DATA + 0x10, &mut b);
        u64::from_le_bytes(b)
    }
    fn change(&mut self, f: impl FnOnce(&mut State)) {
        let s = self.h.state_mut().0.debug.state.stand_in.as_mut().unwrap();
        let mut v = (*s.view).clone();
        v.revision += 1;
        f(&mut v);
        s.view = v.into();
    }
    /// The program tells that an instruction wrote or read somewhere.
    fn tell(&mut self, ip: u64, address: u64, write: bool, old: u64, new: u64, more: impl Fn(&mut Entry)) {
        let what = What::Access { write, size: 4, address, to: None, base: Some((1, 0x18)), frame: None, old: write.then_some(old), new, writer: Writer::Known };
        let mut e = Entry::of(self.seq, Spot::bare(ip), what);
        more(&mut e);
        self.seq += 1;
        self.h.state_mut().0.debug.state.stand_in.as_mut().unwrap().batch = Batch { entries: vec![e], ..Default::default() };
        self.h.step();
    }
    fn has(&self, text: &str) -> bool {
        self.h.query_by_label_contains(text).is_some()
    }
    fn click(&mut self, label: &str) {
        let p = self.h.get_by_label_contains(label).rect().center();
        self.h.hover_at(p);
        self.h.step();
        for pressed in [true, false] {
            self.h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            self.h.step();
        }
        self.settle(3);
    }
    fn shot(&mut self, name: &str) {
        self.settle(20);
        shot(&mut self.h, &format!("meaning-{name}"));
    }
}

fn adds(sent: &[Command]) -> Vec<(bool, Trigger, Then, Place)> {
    sent.iter().map(|c| if let Command::AddBreakpoint(b) = c { (b.quiet, b.trigger, b.then, b.place.clone()) } else { panic!("{sent:?}") }).collect()
}

const HEALTH: &str = "([game.exe+3010]) + 0x18";

#[test]
fn who_writes_a_field_is_counted_quietly() {
    let mut t = T::new();
    t.run(Cmd::WhoWrites);
    assert!(t.app().program.sent.is_empty() && t.app().messages().last().unwrap().contains("Choose a field"));
    t.focus("18");
    t.run(Cmd::WhoWrites);
    let sent = t.engine();
    assert_eq!(adds(&sent), [(true, Trigger::Write(4), Then::Log, Place::Path(HEALTH.into()))]);
    let Command::AddBreakpoint(b) = &sent[0] else { unreachable!() };
    assert!(b.lowered.place.is_some(), "the engine can follow it");
    t.settle(5);
    assert!(t.engine().is_empty(), "once is enough");
    t.shot("who-nothing");
    assert!(t.has("Nothing has written it yet") && t.has("Let the program run"));
    // Now it runs, and two places write. Somebody writes elsewhere, and reads it.
    t.change(|v| v.status = Status::Running);
    let at = HEAP + 0x118;
    t.tell(CODE + 5, at, true, 100, 95, |_| {});
    t.tell(CODE + 5, at, true, 95, 80, |e| e.times = 13);
    t.tell(CODE + 0x4B, at, true, 80, 100, |_| {});
    t.tell(CODE + 5, at + 4, true, 1, 2, |_| {});
    t.tell(CODE, at, false, 0, 100, |_| {});
    t.shot("who-writes");
    assert!(t.has("14 times") && !t.has("at least") && t.has("turn+B 1 time"));
    t.h.set_size(vec2(1900.0, 860.0));
    t.shot("who-wide");
    t.h.set_size(vec2(1100.0, 860.0));
    t.settle(5);
    // What somebody else has not counted makes all of it a lower bound.
    t.tell(CODE + 5, at, true, 80, 75, |e| e.at_least = true);
    assert!(t.has("at least 15 times"));
    // A click leads to the instruction.
    t.click("hurt+5");
    assert_eq!(t.app().docs[0].va(t.app().docs[0].view.cursor), Some(CODE + 5));
    // The register that it was reached by is said to have it.
    t.click("rcx is a Player in hurt");
    t.settle(5);
    let holds = &t.app().docs[0].project.holds;
    assert!(!holds.is_empty() && holds.values().flatten().all(|h| h.1 == "Player"), "{holds:?} {:?}", t.app().messages());
    assert!(!t.has("rcx is a Player in hurt"), "it is known now");
    t.shot("who-said");
    // Closing it takes away what it needed.
    t.engine();
    t.click("Close, and watch it no longer");
    let sent = t.engine();
    assert!(matches!(sent[..], [Command::RemoveBreakpoint(_)]), "{sent:?}");
    t.settle(5);
    assert!(t.engine().is_empty() && t.app().classes.pane.who.is_none());
    assert!(t.app().debug.view().unwrap().breakpoints.is_empty());
}

/// Nothing of the user's is touched, before or after.
#[test]
fn a_stop_of_the_user_stays_one() {
    let mut t = T::new();
    let own = Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(Place::Address(HEAP + 0x118)) };
    let armed = |id| Armed { id, spec: own.clone(), address: Some(HEAP + 0x118), hits: 0, error: String::new() };
    t.change(|v| v.breakpoints = vec![armed(1)]);
    t.settle(5);
    t.focus("18");
    t.run(Cmd::WhoWrites);
    t.settle(5);
    assert!(t.engine().is_empty(), "it tells enough");
    t.tell(CODE + 5, HEAP + 0x118, true, 100, 95, |_| {});
    t.shot("who-stops");
    assert!(t.has("The program stops each time, because you stop when it changes") && t.has("1 time"));
    t.click("Close, and watch it no longer");
    assert!(t.engine().is_empty());
    let there = |t: &T| t.app().debug.view().unwrap().breakpoints.iter().any(|b| b.id == 1 && b.spec == own);
    assert!(there(&t) && t.app().debug.breakpoints == [own.clone()]);
    // The other way round: the quiet one was first, and goes as soon as the user has one there.
    t.change(|v| v.breakpoints.clear());
    t.run(Cmd::WhoWrites);
    assert_eq!(adds(&t.engine()).len(), 1);
    t.settle(3);
    t.change(|v| v.breakpoints.push(armed(1)));
    t.settle(3);
    let sent = t.engine();
    assert!(matches!(sent[..], [Command::RemoveBreakpoint(id)] if id != 1), "{sent:?}");
    // Without it the question needs its own again.
    t.settle(3);
    t.change(|v| v.breakpoints.clear());
    t.settle(3);
    assert_eq!(adds(&t.engine()), [(true, Trigger::Write(4), Then::Log, Place::Path(HEALTH.into()))]);
    t.settle(3);
    // What the user changes in the list is his from then on, and closing leaves it.
    let id = t.app().debug.view().unwrap().breakpoints[0].id;
    t.change(|v| v.breakpoints[0].spec.then = Then::Stop);
    t.settle(3);
    match &t.engine()[..] {
        [Command::ChangeBreakpoint(n, b)] => assert_eq!((*n, b.quiet, b.then), (id, false, Then::Stop)),
        sent => panic!("{sent:?}"),
    }
    t.settle(3);
    t.click("Close, and watch it no longer");
    assert!(t.engine().is_empty());
    let kept = &t.app().debug.breakpoints;
    assert!(kept.len() == 1 && kept[0].then == Then::Stop && !kept[0].quiet, "{kept:?}");
}

#[test]
fn a_question_needs_registers_and_its_object() {
    let mut t = T::new();
    let own = |id: u32, by| Armed { id, spec: Breakpoint { trigger: Trigger::Write(4), ..Breakpoint::at(Place::Address(HEAP + 0x2000 + by)) }, address: Some(HEAP + 0x2000 + by), hits: 0, error: String::new() };
    t.change(|v| v.breakpoints = (0..4).map(|i| own(i, i as u64 * 8)).collect());
    t.settle(3);
    t.focus("18");
    t.run(Cmd::WhoWrites);
    t.settle(3);
    assert!(t.engine().is_empty() && t.app().classes.pane.who.is_none());
    assert_eq!(t.app().messages().last().map(|m| &**m), Some("All four hardware breakpoints are in use"));
    // With one free it works, and another question takes the place of the first.
    t.change(|v| _ = v.breakpoints.pop());
    t.run(Cmd::WhoWrites);
    assert_eq!(adds(&t.engine()).len(), 1);
    t.settle(3);
    t.focus("18");
    t.run(Cmd::WhoUses);
    t.settle(3);
    let sent = t.engine();
    assert!(matches!(&sent[..], [Command::RemoveBreakpoint(_), Command::AddBreakpoint(b)] if b.quiet && b.trigger == Trigger::ReadWrite(4)), "{sent:?}");
    // The program goes on in another place of memory.
    t.settle(3);
    t.change(|v| v.status = Status::Running);
    t.memory.put(DATA + 0x10, &(HEAP + 0x140).to_le_bytes());
    std::thread::sleep(Duration::from_millis(300));
    t.settle(5);
    t.shot("who-moved");
    assert!(t.has("It watches the old place"));
    t.click("Watch the new place");
    let sent = t.engine();
    assert!(matches!(&sent[..], [Command::RemoveBreakpoint(_), Command::AddBreakpoint(_)]), "{sent:?}");
    t.settle(5);
    assert!(t.app().debug.view().unwrap().breakpoints.iter().any(|b| b.address == Some(HEAP + 0x158)));
    assert!(!t.has("Watch the new place"));
    // The tab goes, and the question with it.
    let was = t.kept().objects[0].clone();
    t.act(Action::Class(Act::Object { n: 0, was, now: None }));
    t.settle(3);
    assert!(matches!(t.engine()[..], [Command::RemoveBreakpoint(_)]) && t.app().classes.pane.who.is_none());
    // So does the pane.
    t.act(Action::Class(Act::Open { at: "[game.exe+3010]".into(), ty: "Player".into() }));
    t.run(Cmd::WhoWrites);
    assert_eq!(adds(&t.engine()).len(), 1);
    t.settle(3);
    t.h.state_mut().0.panes.edit(|l| l.close(View::Classes.id()));
    t.settle(3);
    assert!(matches!(t.engine()[..], [Command::RemoveBreakpoint(_)]) && t.app().classes.pane.who.is_none());
}

/// A field that no registers can watch is the user's to decide, as it slows the program down.
#[test]
fn a_large_field_is_asked_about() {
    let mut t = T::new();
    t.act(Action::Class(Act::Append { doc: None, text: "struct Large {\n    char title[0x40];\n};\n".into() }));
    t.act(Action::Class(Act::Open { at: "game.exe+3100".into(), ty: "Large".into() }));
    t.settle(5);
    t.focus("0");
    t.run(Cmd::WhoWrites);
    t.settle(3);
    assert!(matches!(&t.app().dialog, Some(Dialog::ConfirmTouch { points, .. }) if points.len() == 1 && !points[0].quiet && points[0].then == Then::Log), "{:?}", t.app().messages());
    assert!(t.engine().is_empty());
}

#[test]
fn fields_are_worked_out_and_chosen() {
    let mut t = T::new();
    t.focus("18");
    // Somebody was seen at the player, which leads to all of `hurt`.
    t.tell(CODE, HEAP + 0x118, false, 0, 100, |_| {});
    let job = guess::work_out(t.app(), "Player", HEAP + 0x100).unwrap();
    let found = wait(&job);
    let list: Vec<(u32, &str)> = found.iter().map(|n| (n.offset, &*n.ty)).collect();
    assert_eq!(list, [(0, "void *"), (0xC, "float"), (0x20, "Player *")], "health is known, and zeroes say nothing");
    assert!(guess::work_out(t.app(), "Nobody", HEAP).is_err());
    t.run(Cmd::WorkOutFields);
    t.settle(5);
    let start = Instant::now();
    while !t.has("3 fields found in Player") && !t.has("Take 3 fields") {
        assert!(start.elapsed().as_secs() < 20);
        std::thread::sleep(Duration::from_millis(5));
        t.h.step();
    }
    t.shot("fields");
    t.click("C float");
    assert!(t.has("Take 2 fields"));
    t.shot("fields-chosen");
    t.click("Take 2 fields");
    t.settle(5);
    let source = t.kept().source;
    assert!(source.contains("Player *") && !source.contains("float") && source.contains("int health"), "{source}");
    assert!(!t.has("fields"));
    assert_eq!(t.app().classes.history.done.len(), 2, "all of them are one step");
    // Of an object that nobody has named there is a class to make.
    t.act(Action::Class(Act::Open { at: "game.exe+3010".into(), ty: String::new() }));
    t.focus("0");
    t.run(Cmd::WorkOutFields);
    let start = Instant::now();
    while !t.has("Take 1 field") {
        assert!(start.elapsed().as_secs() < 20, "{:?}", t.app().messages());
        std::thread::sleep(Duration::from_millis(5));
        t.h.step();
    }
}

fn wait<X: Send + 'static>(job: &hexed::core::jobs::Job<X>) -> X {
    let start = Instant::now();
    loop {
        match job.poll() {
            hexed::core::jobs::Poll::Ready(v) => return v,
            hexed::core::jobs::Poll::Failed => panic!("it failed"),
            hexed::core::jobs::Poll::Pending => assert!(start.elapsed().as_secs() < 20, "it never ended"),
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_place_and_others_like_it() {
    let mut t = T::new();
    let facts = |t: &T, va| wait(&guess::facts(t.app(), va).unwrap());
    let f = facts(&t, HEAP + 0x100);
    assert_eq!((f.class, f.block, &*f.place), (None, Some(Block::Unknown), "in a heap"));
    assert_eq!(facts(&t, DATA + 0x10).place, "in game.exe");
    // The table gets a name, and so does the class.
    t.act(Action::Rename(DATA + 0x100, "Hero::vftable".into()));
    t.settle(5);
    assert_eq!(facts(&t, HEAP + 0x100).class.as_deref(), Some("Hero"));
    // All eight have the table.
    let ctx = t.h.ctx.clone();
    let app = &mut t.h.state_mut().0;
    let i = app.active;
    let mut d = std::mem::replace(&mut app.docs[i], Doc::new(99, Buffer::from_vec(vec![]), 0.0));
    let any = shape_ui::alike_at(&ctx, &mut d, &app.debug.look(), HEAP + 0x100, None);
    let nothing = shape_ui::alike_at(&ctx, &mut d, &app.debug.look(), HEAP + 0x3000, None);
    app.docs[i] = d;
    assert!(any && !nothing);
    app.panes.edit(|l| {
        l.show(View::Search);
        true
    });
    t.settle(20);
    let n = &t.app().docs[0].narrow;
    assert_eq!((n.title.as_str(), n.left.as_ref().map(|l| l.len())), ("Objects of class Hero", Some(8)));
    t.shot("alike");
}
