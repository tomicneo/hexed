//! The classes over a real program under the real debugger: found by its chain, changed while it runs, found
//! again in the next run, and left alone. Pictures go to `shots/journey-classes-*.png`.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod way;
mod window;

use egui_kittest::Node;
use hexed::{
    dbg::Trigger,
    re::{know::Project, source::amend::{Expect, New, Op}, types::{Kind, Types}},
    ui::classes::{Act, draw},
};
use std::sync::LazyLock;
use way::*;

static BUILT: LazyLock<Vec<Fixture>> = LazyLock::new(|| {
    let all: Vec<Fixture> = [64, 32].into_iter().filter_map(|bits| build("classes", bits)).collect();
    assert!(!all.is_empty(), "the x64 compiler");
    if all.len() < 2 {
        eprintln!("NOT TESTED: 32-bit programs, because there is no x86 compiler");
    }
    all
});

/// The fields of `Player` in the order of `layout`, with their types.
const FIELDS: [(&str, &str); 9] =
    [("id", "int"), ("speed", "float"), ("health", "int"), ("armor", "unsigned short"), ("level", "unsigned char"), ("x", "double"), ("target", "Player *"), ("on_hit", "void (*)(void)"), ("scores", "int[4]")];

/// The program with the pane beside it.
struct Pane {
    w: Window,
    f: &'static Fixture,
    ptr: u64,
}

impl Pane {
    /// It is open as a file, and nothing runs yet.
    fn new(f: &'static Fixture) -> Self {
        let mut w = Window::empty();
        w.h.state_mut().add(Buffer::open(&f.path).unwrap());
        w.settle();
        Self { w, f, ptr: if f.name.contains("64") { 8 } else { 4 } }
    }
    /// The same, started, and stopped at `marker`.
    fn started(f: &'static Fixture) -> Self {
        let mut p = Self::new(f);
        p.w.act(Action::Stop { places: vec![(f.at("marker"), Trigger::Execute)], then: Then::Stop });
        p.w.run("", FirstStop::Never);
        p.stands();
        p
    }
    #[track_caller]
    fn stands(&mut self) {
        self.w.until("it stands at marker", |w| w.view().stopped());
        self.w.settle();
        let v = self.w.view();
        assert_eq!((&v.status, v.ip()), (&Status::Stopped(Reason::Breakpoint(1)), Some(address(&v, &self.f.at("marker")))));
    }
    /// The way to a player as somebody would type it.
    fn chain(&self, n: u64) -> String {
        format!("[[{}+{:X}]+{:X}]", self.f.name, self.f.exports["world"], self.layout()[11] as u64 + n * self.ptr)
    }
    fn bytes<const N: usize>(&self, va: u64) -> [u8; N] {
        let mut b = [0; N];
        assert_eq!(self.w.h.state().debug.memory().unwrap().read(va, &mut b), N, "reading {va:X}");
        b
    }
    fn word(&self, va: u64) -> u64 {
        if self.ptr == 8 { u64::from_le_bytes(self.bytes(va)) } else { u32::from_le_bytes(self.bytes(va)) as u64 }
    }
    fn live(&self, name: &str) -> u64 {
        address(&self.w.view(), &self.f.at(name))
    }
    /// Where a player is, followed by hand.
    fn player(&self, n: u64) -> u64 {
        self.word(self.word(self.live("world")) + self.layout()[11] as u64 + n * self.ptr)
    }
    /// What the compiler says, from the file.
    fn layout(&self) -> [u32; 12] {
        let bytes = std::fs::read(&self.f.path).unwrap();
        let image = hexed::re::image::parse(&bytes).unwrap();
        let at = image.va_to_offset(image.base + self.f.exports["layout"]).unwrap() as usize;
        std::array::from_fn(|i| u32::from_le_bytes(bytes[at + i * 4..][..4].try_into().unwrap()))
    }
    fn offset(&self, field: &str) -> u32 {
        self.layout()[FIELDS.iter().position(|f| f.0 == field).unwrap()]
    }

    // ---- The keyboard, as somebody has it

    fn chord(&mut self, m: Modifiers, k: Key) {
        self.w.h.key_press_modifiers(m, k);
        self.w.h.run_steps(4);
    }
    fn key(&mut self, k: Key) {
        self.chord(NONE, k);
    }
    fn text(&mut self, s: &str) {
        for c in s.chars() {
            let key = Key::from_name(&c.to_uppercase().to_string());
            let press = |pressed| key.map(|key| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: NONE });
            press(true).into_iter().for_each(|e| self.w.h.event(e));
            self.w.h.event(Event::Text(c.to_string()));
            self.w.h.step();
            press(false).into_iter().for_each(|e| self.w.h.event(e));
            self.w.h.step();
        }
        self.w.h.run_steps(4);
    }
    /// Ctrl+M, and an address in the field that is there or behind the plus.
    fn open(&mut self, at: &str) {
        self.chord(CTRL, Key::M);
        self.w.h.run_steps(20);
        if self.w.h.query_by_label("Address of the object").is_none() {
            self.w.h.get_by_label("Another object").click();
            self.w.h.run_steps(6);
        }
        self.text(at);
        self.key(Key::Enter);
        self.rest();
    }
    /// Click a tab by its title.
    fn tab(&mut self, title: &str) {
        let r = self.w.h.get_by_label(&format!("Object {title}")).rect();
        self.w.click(r.center());
        self.rest();
    }
    fn goto(&mut self, offset: u32) {
        self.text("g");
        self.text(&format!("{offset:x}"));
        self.key(Key::Enter);
        let k = self.w.h.state().classes.pane.focus.clone().unwrap_or_default();
        assert_eq!(k.0.trim_end_matches('>'), format!("{offset:X}"));
        assert!(self.w.h.ctx.memory(|m| m.has_focus(draw::row_id(&k))), "{k:?} has not got the keyboard");
    }
    /// Until names and types are put together and what the pane wants to know has come. A program that runs may
    /// ask for frames all the time.
    fn rest(&mut self) {
        self.w.settle();
        self.w.h.run_steps(20);
    }

    // ---- What is on screen

    /// Everything in the pane that has a name.
    fn labels(&self) -> Vec<String> {
        let r = self.w.h.state().panes.rect(Shown::Classes.id()).unwrap().1.expand(1.0);
        let name = |n: Node| n.accesskit_node().label().or(n.accesskit_node().value());
        self.w.h.query_all_by(|n| n.label().is_some() || n.value().is_some()).filter(|n| r.contains(n.rect().center())).filter_map(name).collect()
    }
    fn says(&self, text: &str) -> bool {
        self.labels().iter().any(|l| l.contains(text))
    }
    /// Whether something with these words is drawn in the pane.
    fn painted(&self, text: &str) -> bool {
        let r = self.w.h.state().panes.rect(Shown::Classes.id()).unwrap().1;
        fn of(s: &Shape, r: Rect, text: &str) -> bool {
            match s {
                Shape::Text(t) => r.contains(t.pos) && t.galley.text().contains(text),
                Shape::Vec(v) => v.iter().any(|s| of(s, r, text)),
                _ => false,
            }
        }
        self.w.h.output().shapes.iter().any(|s| of(&s.shape, r, text))
    }
    /// The value of a field, as its row has it.
    fn value(&self, field: &str) -> String {
        self.labels().into_iter().find_map(|l| Some(l.strip_prefix(field)?.strip_prefix(' ')?.to_string())).unwrap_or_else(|| panic!("no {field} in {:?}", self.labels()))
    }
    /// All of what a row says.
    #[track_caller]
    fn value_in(&self, key: &str) -> String {
        let r = self.w.h.ctx.read_response(draw::row_id(&hexed::ui::classes::model::Key(key.into()))).unwrap_or_else(|| panic!("no {key} on screen: {:?}", self.labels())).rect;
        let near = |n: &Node| (n.rect().center() - r.center()).length() < 1.0 && (n.rect().width() - r.width()).abs() < 1.0;
        self.w.h.query_all_by(|n| n.label().is_some()).filter(near).find_map(|n| n.accesskit_node().label()).unwrap_or_default()
    }
    /// What the tooltip of the address says of the place.
    fn facts(&mut self) -> String {
        let label = self.labels().into_iter().find(|l| l.starts_with("Address: ")).unwrap();
        let r = self.w.h.get_by_label(&label).rect();
        self.w.h.hover_at(r.center());
        self.w.h.run_steps(60);
        let all = self.w.painted().into_iter().find(|t| t.contains("Click to change the address")).unwrap_or_default();
        self.w.h.hover_at(pos2(2.0, 2.0));
        self.w.h.run_steps(6);
        all
    }
    /// As it is kept with the file of the program.
    fn kept(&self) -> &Project {
        let app = self.w.h.state();
        &app.docs.iter().find(|d| d.live.is_none() && d.buffer.path.as_deref() == Some(&*self.f.path)).expect("the file is open").project
    }
    fn messages(&self) -> Vec<&str> {
        self.w.h.state().messages()
    }
    fn shot(&mut self, name: &str) {
        self.w.shot(&format!("classes-{name}-{}", if self.ptr == 8 { "x64" } else { "x86" }));
    }
    fn end(mut self) {
        self.w.end();
    }
}

/// What is said of a player in the text, with every field where the compiler has it.
fn declared(p: &Pane) -> String {
    let (at, ptr) = (p.layout(), p.ptr as u32);
    let mut out = String::from("typedef struct Hero {\n    void **vtable;\n");
    let mut end = ptr;
    for ((name, ty), at) in FIELDS.iter().zip(at) {
        if at > end {
            out += &format!("    BYTE unknown_{end:X}[0x{:X}];\n", at - end);
        }
        let (ty, size) = match *name { "target" => ("Hero *target".into(), ptr), "on_hit" => ("void (*on_hit)(void)".into(), ptr), "scores" => ("int scores[4]".into(), 16), n => (format!("{ty} {n}"), match *ty { "double" => 8, "unsigned short" => 2, "unsigned char" => 1, _ => 4 }) };
        out += &format!("    {ty};\n");
        end = at + size;
    }
    out + "} Hero;\n"
}

impl Pane {
    /// Say what a player is, and open one as that.
    fn known(&mut self, n: u64) {
        let (text, at) = (declared(self), self.chain(n));
        self.w.act(Action::Class(Act::Append { doc: None, text }));
        self.w.act(Action::Class(Act::Open { at, ty: "Hero".into() }));
        self.chord(CTRL, Key::M);
        self.rest();
    }
    /// F5, and it runs.
    #[track_caller]
    fn goes_on(&mut self) {
        self.key(Key::F5);
        self.w.until("it runs", |w| w.view().status == Status::Running);
        self.w.h.run_steps(10);
    }
    /// Health goes down on screen, again and again, and nothing has stopped for it.
    #[track_caller]
    fn moves(&mut self) {
        let stop = self.w.view().stop;
        for _ in 0..3 {
            let was = self.value("health");
            let start = Instant::now();
            while self.value("health") == was {
                assert!(start.elapsed() < LIMIT, "health stays {was} on screen, and in the program it is {}: {:?}", i32::from_le_bytes(self.bytes(self.player(0) + self.offset("health") as u64)), self.labels());
                std::thread::sleep(Duration::from_millis(5));
                self.w.h.step();
            }
            let number = |t: &str| t.parse::<i64>().unwrap_or_else(|_| panic!("{t}"));
            assert!(number(&self.value("health")) < number(&was), "{was} became {}", self.value("health"));
        }
        assert_eq!((&self.w.view().status, self.w.view().stop), (&Status::Running, stop));
    }
    /// Ask who writes health. The function is named and counted, and nothing stops for it.
    #[track_caller]
    fn counts(&mut self) {
        let stop = self.w.view().stop;
        self.goto(self.offset("health"));
        self.text("w");
        let times = |p: &Self| p.labels().iter().find_map(|l| l.strip_prefix("hurt")?.split_once(' ')?.1.split(' ').next()?.parse::<u32>().ok()).unwrap_or(0);
        let start = Instant::now();
        while times(self) < 3 {
            assert!(start.elapsed() < LIMIT, "{:?} {:?} {:#?}", self.labels(), self.messages(), self.w.view().breakpoints);
            std::thread::sleep(Duration::from_millis(5));
            self.w.h.step();
        }
        assert_eq!((&self.w.view().status, self.w.view().stop), (&Status::Running, stop), "nothing has stopped for it");
        assert!(!self.says("at least"), "{:?}", self.labels());
        assert_eq!(self.w.view().breakpoints.iter().filter(|b| b.spec.quiet).count(), 1);
    }
    /// Type another value over that of a field.
    fn types(&mut self, field: &str, value: &str) {
        self.goto(self.offset(field));
        self.text("=");
        self.text(value);
        self.key(Key::Enter);
    }
    /// Values are written while it runs, one that it changes itself and one that nobody else does.
    #[track_caller]
    fn writes(&mut self) {
        let (stop, at) = (self.w.view().stop, self.player(0));
        let (health, armor) = (at + self.offset("health") as u64, at + self.offset("armor") as u64);
        self.types("health", "5000000");
        let start = Instant::now();
        while !(4_000_000..=5_000_000).contains(&i32::from_le_bytes(self.bytes(health))) {
            assert!(start.elapsed() < LIMIT, "{:?}", self.messages());
            std::thread::sleep(Duration::from_millis(5));
            self.w.h.step();
        }
        self.types("armor", "9");
        let is = |p: &mut Self, n: u16| {
            let start = Instant::now();
            while u16::from_le_bytes(p.bytes(armor)) != n || p.value("armor") != n.to_string() {
                assert!(start.elapsed() < LIMIT, "{} on screen, {} there: {:?}", p.value("armor"), u16::from_le_bytes(p.bytes(armor)), p.messages());
                std::thread::sleep(Duration::from_millis(5));
                p.w.h.step();
            }
        };
        is(self, 9);
        assert_eq!(self.bytes::<1>(armor + 2), [3], "nothing beside it was touched");
        // Long enough for somebody to have said that it is not there.
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(5));
            self.w.h.step();
        }
        assert!(!self.messages().iter().any(|m| m.contains("cannot be written")), "{:?}", self.messages());
        self.chord(CTRL, Key::Z);
        is(self, 2);
        assert_eq!((&self.w.view().status, self.w.view().stop), (&Status::Running, stop));
        let v: i64 = self.value("health").parse().unwrap();
        assert!((4_000_000..5_000_000).contains(&v), "{v}");
    }
}

/// A program that was let go is still ended with its test.
struct Left(std::os::windows::io::OwnedHandle);
impl Drop for Left {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        unsafe { windows_sys::Win32::System::Threading::TerminateProcess(self.0.as_raw_handle(), 1) };
    }
}

fn runs(pid: u32) -> bool {
    dbg::processes().iter().any(|p| p.pid == pid)
}

fn offset(types: &Types, class: &str, field: &str) -> Option<u32> {
    let Kind::Struct(fields) = &types.get(class)?.kind else { return None };
    fields.iter().find(|f| &*f.name == field).map(|f| f.offset)
}

#[test]
fn an_object_is_found_by_its_chain() {
    for f in &*BUILT {
        let mut p = Pane::started(f);
        for (n, class, size) in [(0, "Player", p.layout()[9]), (1, "Boss", p.layout()[10])] {
            p.open(&p.chain(n));
            let facts = p.facts();
            assert!(facts.contains(&format!(" → {:X}", p.player(n))) && facts.contains(&format!("\nClass {class} by its RTTI")), "{facts}");
            let block = facts.split_once("\nin use, heap block of 0x").and_then(|(_, t)| u32::from_str_radix(t.lines().next()?, 16).ok());
            assert!(block.is_some_and(|b| (size..size + 0x20).contains(&b)), "{size:X} bytes in {facts}");
        }
        assert_eq!(p.kept().objects.iter().map(|o| (&*o.at, o.pid)).collect::<Vec<_>>(), [(&*p.chain(0), None), (&*p.chain(1), None)]);
        assert!(p.kept().source.is_empty() && p.messages().is_empty(), "{:?}", p.messages());
        p.shot("raw");
        p.end();
    }
}

#[test]
fn a_class_agrees_with_the_compiler() {
    for f in &*BUILT {
        let mut p = Pane::started(f);
        p.open(&p.chain(0));
        // ---- By hand first, and then all the rest at once ----
        p.goto(p.offset("id"));
        p.text("n");
        p.text("id");
        p.key(Key::Enter);
        p.text("i");
        p.rest();
        let class = p.kept().objects[0].ty.clone();
        let rest = |p: &Pane| FIELDS[1..].iter().map(|(name, ty)| New { offset: p.offset(name), ty: ty.replace("Player", &class), name: (*name).into(), comment: String::new() }).collect();
        p.w.act(Action::Class(Act::Change { class: class.clone(), ops: vec![Op::Fields(rest(&p))], expect: Expect::default(), say: "" }));
        p.rest();
        assert!(p.messages().is_empty(), "{:?}\n{}", p.messages(), p.kept().source);
        p.shot("class");
        let types = p.w.doc().know.types.clone();
        let yours = types.get(&class).unwrap();
        for ((name, _), at) in FIELDS.iter().zip(p.layout()) {
            assert_eq!(offset(&types, &class, name), Some(at), "{name} in {}", p.kept().source);
        }
        assert!(yours.size >= p.layout()[9], "{}", p.kept().source);
        for (name, value) in [("id", "0"), ("speed", "1.5"), ("health", "1000000"), ("armor", "2"), ("level", "3"), ("x", "2.25"), ("target", "0")] {
            assert_eq!(p.value(name), value);
        }
        assert!(p.value("on_hit").contains("marker"), "{}", p.value("on_hit"));

        // ---- Written as it is in the source of the program ----
        let text = "struct Twin {\n    virtual int kind();\n    int id;\n    float speed;\n    int health;\n    unsigned short armor;\n    unsigned char level;\n    double x;\n    Twin *target;\n    void (__cdecl *on_hit)(void);\n    int scores[4];\n};\nstruct Giant : Twin {\n    int rage;\n};";
        p.w.act(Action::Class(Act::Append { doc: None, text: text.into() }));
        p.rest();
        let types = p.w.doc().know.types.clone();
        let ours: Vec<Option<u32>> = FIELDS.iter().map(|(name, _)| offset(&types, "Twin", name)).chain(["Twin", "Giant"].map(|n| types.get(n).map(|d| d.size))).collect();
        assert_eq!(ours, p.layout()[..11].iter().copied().map(Some).collect::<Vec<_>>(), "{:?}", p.messages());
        p.w.act(Action::Class(Act::Open { at: p.chain(1), ty: "Giant".into() }));
        p.rest();
        p.shot("giant");
        assert_eq!(p.value("rage"), "77");
        p.end();
    }
}

#[test]
fn values_move_while_it_runs() {
    for f in &*BUILT {
        let mut p = Pane::started(f);
        p.known(0);
        p.shot("stands");
        assert_eq!(p.value("health"), "1000000");
        assert!(p.painted("Player::") && p.painted("vftable"), "the table has a name: {:?}", p.w.painted());
        p.goes_on();
        p.moves();
        p.shot("runs");

        p.counts();
        p.shot("who");
        p.w.h.get_by_label("Close, and watch it no longer").click();
        p.w.until("nothing is watched", |w| w.view().breakpoints.iter().all(|b| !b.spec.quiet));
        p.writes();
        p.shot("written");

        // ---- And it stops there once the user wants that ----
        p.goto(p.offset("health"));
        p.key(Key::F9);
        p.w.until("it stops", |w| w.view().stopped());
        p.rest();
        p.shot("stopped");
        let v = p.w.view();
        let (hurt, ip) = (p.live("hurt"), v.ip().unwrap());
        assert!(matches!(v.status, Status::Stopped(Reason::Breakpoint(n)) if n != 1) && (hurt..hurt + 16).contains(&ip), "{:?} at {ip:X}, hurt is at {hurt:X}", v.status);
        let at = p.player(0);
        assert_eq!(p.value("health"), i32::from_le_bytes(p.bytes(at + p.offset("health") as u64)).to_string());
        // A value typed now is in the bytes at once, and in the program. The rows read that in the background.
        let armor = at + p.offset("armor") as u64;
        p.types("armor", "7");
        let d = p.w.doc();
        let there = d.live.as_ref().unwrap().layout.offset(armor).unwrap();
        assert_eq!(&*d.buffer.view().slice(there..there + 2), &[7, 0][..]);
        let start = Instant::now();
        while p.value("armor") != "7" {
            assert!(start.elapsed() < LIMIT, "the row still says {}", p.value("armor"));
            std::thread::sleep(Duration::from_millis(5));
            p.w.h.step();
        }
        p.w.until("it is written", |w| {
            let mut b = [0; 2];
            w.h.state().debug.memory().unwrap().read(armor, &mut b) == 2 && b == [7, 0]
        });
        p.goto(p.offset("health"));
        p.key(Key::F9);
        p.w.until("it no longer stops there", |w| w.view().breakpoints.len() == 1);
        p.goes_on();
        p.moves();
        assert_eq!((p.value("armor"), p.bytes(armor)), ("7".into(), [7, 0]));
        p.end();
    }
}

/// The same behind a pointer that was unfolded, and there the program stops when the user wants that.
#[test]
fn what_a_pointer_leads_to_moves_as_well() {
    for f in &*BUILT {
        let mut p = Pane::started(f);
        p.known(1);
        let target = p.offset("target");
        p.goto(target);
        p.key(Key::ArrowRight);
        p.rest();
        p.shot("behind");
        p.goes_on();
        let inner = format!("{target:X}>/{:X}", p.offset("health"));
        let health = |p: &Pane, k: &str| p.value_in(k).strip_prefix("health ").and_then(|t| t.parse::<i64>().ok()).unwrap_or_else(|| panic!("{} in {:?}", p.value_in(k), p.labels()));
        for _ in 0..3 {
            let was = health(&p, &inner);
            let start = Instant::now();
            while health(&p, &inner) >= was {
                assert!(start.elapsed() < LIMIT, "{was} stays: {:?}", p.labels());
                std::thread::sleep(Duration::from_millis(5));
                p.w.h.step();
            }
        }
        assert_eq!(p.value("health"), "1000000", "nobody hurts the one that points there");

        // ---- By itself in a tab, and who writes that ----
        p.text("o");
        p.rest();
        assert_eq!(p.kept().objects.iter().map(|o| (&*o.ty, o.pid)).collect::<Vec<_>>(), [("Hero", None); 2], "{:?} {:?}", p.kept().objects, p.messages());
        p.moves();
        p.counts();
        p.shot("opened");
        p.end();
    }
}

#[test]
fn the_next_run_has_them_again() {
    for f in &*BUILT {
        let mut p = Pane::started(f);
        p.known(0);
        let (heap, clock) = (format!("{:X}", p.player(2)), format!("{:X}", p.live("ticking")));
        p.open(&heap);
        p.open(&clock);
        let clock = format!("\"{}\"+0x{:X}", f.name, f.exports["ticking"]);
        let pid = p.w.view().pid;
        assert_eq!(p.kept().objects.iter().map(|o| (&*o.at, o.pid)).collect::<Vec<_>>(), [(&*p.chain(0), None), (&*heap, Some(pid)), (&*clock, None)]);
        // Something that only counts is there when it ends.
        p.tab("Hero");
        p.goto(p.offset("health"));
        p.text("w");
        p.w.until("something counts", |w| w.view().breakpoints.iter().any(|b| b.spec.quiet));
        p.goes_on();
        p.moves();
        p.w.act(Action::Run(Cmd::DebugRestart));
        p.w.until("another program", |w| w.view().pid != pid);
        p.stands();
        p.rest();
        p.shot("again");
        assert_eq!((p.value("health"), p.value("speed")), ("1000000".into(), "1.5".into()));
        let v = p.w.view();
        assert!(v.breakpoints.len() == 1 && !v.breakpoints[0].spec.quiet && p.w.h.state().classes.pane.who.is_none(), "{:#?}", v.breakpoints);
        assert_eq!(p.w.h.state().debug.breakpoints.len(), 1);

        p.tab(&clock);
        assert_eq!(p.labels().iter().filter(|l| l.starts_with("0 07 00 00 00")).count(), 1, "{:?}", p.labels());
        p.tab(&heap);
        p.shot("earlier");
        assert!(p.says("This address was of an earlier run") && p.says("Look anyway"), "{:?}", p.labels());
        p.end();
    }
}

#[test]
fn it_lives_on_without_hexed() {
    for f in &*BUILT {
        let mut p = Pane::started(f);
        p.known(0);
        let heap = format!("{:X}", p.player(0));
        p.open(&heap);
        p.goes_on();
        let pid = p.w.view().pid;
        let _left = Left(open(pid));
        p.w.act(Action::Run(Cmd::DebugDetach));
        p.w.until("it was let go", |w| !w.view().alive());
        p.rest();
        assert_eq!(p.w.view().status, Status::Detached);
        for tab in [&heap, "Hero"] {
            p.tab(tab);
            assert!(p.says("Detached. The program runs on by itself") && !p.says("cannot be read"), "{:?}", p.labels());
        }
        // What is known of the class stays, and no value that is none any more.
        assert!(p.labels().iter().any(|l| l == "health"), "{:?}", p.labels());
        p.shot("detached");
        std::thread::sleep(Duration::from_millis(200));
        assert!(runs(pid));
        p.end();
        assert!(runs(pid), "it is nobody's any more");
    }
}

#[test]
fn a_program_that_ran_already() {
    for f in &*BUILT {
        let child = undebugged(f, "wait");
        let mut p = Pane::new(f);
        p.w.act(Action::Attach(child.0.id()));
        p.w.until("attached", |w| w.view().stopped());
        p.rest();
        p.known(0);
        p.goes_on();
        p.moves();
        p.writes();
        p.shot("attached");
        // ---- And it ends, which is something else than being let go ----
        p.w.act(Action::Run(Cmd::DebugStop));
        p.w.until("the end", |w| !w.view().alive());
        p.rest();
        assert!(p.says("The program has ended") && !p.says("cannot be read"), "{:?}", p.labels());
        p.end();
    }
}
