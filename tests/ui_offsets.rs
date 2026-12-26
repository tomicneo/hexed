//! Where numbers lead, in the window: walked with the keys alone and with the mouse alone.
//! PNGs go to `shots/offsets-*.png`.
#![cfg(windows)]
mod common;
mod window;
use egui_kittest::kittest::NodeT;
use hexed::{
    core::ask::{Ask, Func, Scope, Value},
    dbg::{self, FirstStop, Launch, Memory, Reason, Region, RegionKind, Status},
    re::{
        image::{self, Arch, Section},
        links,
        types::{read, recognise, win32},
    },
    ui::{
        commands::Cmd,
        debug::{Origin as Begun, StandIn},
        panes::Do,
        trail::{self, Hop},
    },
};
use std::sync::Mutex;
use window::*;

fn shot(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/offsets-{name}.png")).unwrap();
}

fn system(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32").join(name)).unwrap()
}

/// A file as the loader lays it out, at the address it was built for.
fn mapped(data: &[u8]) -> Vec<u8> {
    let image = image::parse(data).unwrap();
    let end = (image.span().unwrap().end - image.base) as usize;
    let mut out = vec![0; end];
    for s in &image.sections {
        let (from, at) = (s.offset as usize, (s.va - image.base) as usize);
        let n = (s.size.min(s.vsize) as usize).min(end - at);
        out[at..at + n].copy_from_slice(&data[from..from + n]);
    }
    out
}

fn open(data: Vec<u8>) -> H {
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(Buffer::from_vec(data));
    settle(&mut h, 60);
    h
}

/// kernel32 out of memory, with nothing left of its headers.
fn stripped() -> Vec<u8> {
    let file = system("kernel32.dll");
    let headers = image::parse(&file).unwrap().sections[0].size as usize;
    let mut data = mapped(&file);
    data[..headers].fill(0);
    data
}

fn bare() -> H {
    open(stripped())
}

fn landmark(h: &H, name: &str) -> u64 {
    trail::landmarks(doc(h)).iter().find(|l| l.0 == name).unwrap_or_else(|| panic!("no {name}")).1
}

/// Where the first digit of a byte is in the grid.
fn cell(h: &H, at: u64) -> Pos2 {
    let (d, r) = (doc(h), h.get_by_label("Hex view").rect());
    let size = h.state().settings.font_size;
    let cw = h.ctx.fonts_mut(|f| f.glyph_width(&theme::mono(size), '0'));
    let digits = if d.len() > 0xFFFF_FFFF { 12.0 } else { 8.0 };
    let (row, col) = (at / d.view.cols, at % d.view.cols);
    let x = r.left() + 20.0 + digits * cw + 26.0 + col as f32 * (cw * 2.95).round() + (col / 8) as f32 * (cw * 1.1).round();
    pos2(x + cw / 2.0, r.top() + 30.0 + (row as f64 - d.view.scroll + 0.5) as f32 * (size * 1.72).round())
}

fn act(h: &mut H, a: Action) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, a);
    settle(h, 30);
}


fn keys(h: &mut H, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    settle(h, 14);
}

const CTRL: Modifiers = Modifiers { ctrl: true, ..Modifiers::COMMAND };

fn ctrl_click(h: &mut H, p: Pos2) {
    h.event(Event::ModifiersChanged(CTRL));
    h.hover_at(p);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: CTRL });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    settle(h, 20);
}

fn cursor(h: &H) -> u64 {
    h.state().doc().unwrap().view.cursor
}

fn u32_at(h: &H, at: u64) -> u64 {
    u(&doc(h).buffer.view().slice(at..at + 4), 0, 4)
}

fn says(h: &H, at: u64, text: &str) -> bool {
    doc(h).buffer.view().slice(at..at + text.len() as u64 + 1).as_ref() == [text.as_bytes(), &[0]].concat()
}

/// The parts of the trail as they are read, and the one that the cursor is at.
fn parts(h: &H) -> Option<(String, String)> {
    let (all, here) = trail::parts(h.state().doc().unwrap())?;
    let here = all.iter().find(|p| p.1 == Some(here)).map_or(String::new(), |p| p.0.clone());
    Some((all.into_iter().map(|p| p.0).collect::<Vec<_>>().join(" > "), here))
}

fn quiet(h: &mut H, what: &str) {
    settle(h, 60);
    // Messages leave after a few seconds, and the blinking caret asks for a frame of its own.
    h.run_steps(400);
    for _ in 0..10 {
        h.step();
        let wait = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
        assert!(wait >= Duration::from_millis(200), "{what}: {wait:?} {:?}", h.ctx.repaint_causes());
    }
}

// ---------------------------------------------------------------- The walk

/// The function that this name leads to.
fn code_of(h: &H, name: &str) -> u64 {
    let i = doc(h).image.as_ref().unwrap();
    i.symbols.iter().find(|s| s.name == name).and_then(|s| i.va_to_offset(s.va)).unwrap()
}

#[test]
fn from_nothing_to_a_function_with_the_keys_alone() {
    let mut h = bare();
    assert_eq!(cursor(&h), 0);
    keys(&mut h, CTRL, Key::P);
    typed(&mut h, "kernel32 exports");
    press(&mut h, Key::Enter);
    let exports = landmark(&h, "kernel32 exports");
    assert_eq!(cursor(&h), exports);
    // AddressOfNames is two rows further down.
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    let names = cursor(&h);
    assert_eq!(names, u32_at(&h, exports + 32));
    assert_eq!(parts(&h).unwrap(), ("kernel32 > Export directory > AddressOfNames".into(), "AddressOfNames".into()));
    // The next names, without going back to the table.
    press(&mut h, Key::Enter);
    let first = cursor(&h);
    let mut i = 0;
    while !says(&h, cursor(&h), "AddAtomA") {
        keys(&mut h, Modifiers::ALT, Key::ArrowDown);
        i += 1;
        assert!(i < 20);
    }
    assert_eq!(parts(&h).unwrap().1, format!("[{i}]"));
    // Back goes to where the turning began, not through each.
    keys(&mut h, Modifiers::ALT, Key::ArrowUp);
    keys(&mut h, Modifiers::ALT, Key::ArrowDown);
    assert!(says(&h, cursor(&h), "AddAtomA"));
    keys(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(cursor(&h), first);
    keys(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(cursor(&h), names);
    keys(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(cursor(&h), exports + 32);

    // Its ordinal is a number of the table of functions, and that leads to code.
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::Enter);
    assert_eq!(cursor(&h), u32_at(&h, exports + 36));
    for _ in 0..2 * i {
        press(&mut h, Key::ArrowRight);
    }
    press(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    assert_eq!(cursor(&h), code_of(&h, "AddAtomA"));
    assert_eq!(parts(&h).unwrap().0, format!("kernel32 > Export directory > AddressOfNameOrdinals > [{i}] > AddAtomA"));
    println!("{}", trail::text(doc(&h), Hop::CopyC).unwrap());
    let kept = trail::text(doc(&h), Hop::Keep).unwrap();
    assert!(kept.ends_with(" as AddAtomA"), "{kept}");
    shot(&mut h, "code-of");
    quiet(&mut h, "after a walk");
    for _ in 0..20 {
        keys(&mut h, Modifiers::ALT, Key::ArrowLeft);
    }
    assert_eq!(cursor(&h), 0);
    assert_eq!(parts(&h), None);
}

/// Of all with this label the one that is furthest to the left, or right.
fn click_link(h: &mut H, label: &str, last: bool) {
    let mut all: Vec<Rect> = h.query_all_by_label(label).map(|n| n.rect()).collect();
    all.sort_by(|a, b| a.left().total_cmp(&b.left()));
    let r = if last { all.last() } else { all.first() }.unwrap_or_else(|| panic!("no {label}"));
    click_at(h, r.center(), PointerButton::Primary);
    settle(h, 20);
}

#[test]
fn from_nothing_to_a_function_with_the_mouse_alone() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    click(&mut h, "Export directory");
    assert_eq!(doc(&h).selected().start, exports);
    click(&mut h, "Types");
    settle(&mut h, 30);
    let field = h.query_all_by_label_contains("AddressOfNames = ").next().expect("the field").rect();
    click_at(&mut h, field.center(), PointerButton::Primary);
    settle(&mut h, 30);
    let names = cursor(&h);
    assert_eq!(names, u32_at(&h, exports + 32));
    click_link(&mut h, "Go to AddAtomA", false);
    assert!(says(&h, cursor(&h), "AddAtomA"));
    assert_eq!(parts(&h).unwrap(), ("kernel32 > Export directory > AddressOfNames > [5]".into(), "[5]".into()));
    shot(&mut h, "name-of");
    click(&mut h, "Trail: AddressOfNames");
    assert_eq!(cursor(&h), names);
    assert_eq!(parts(&h).unwrap(), ("kernel32 > Export directory > AddressOfNames > [5]".into(), "AddressOfNames".into()), "what comes after stays, to go there again");
    click_link(&mut h, "Go to AddAtomA", true);
    assert_eq!(cursor(&h), code_of(&h, "AddAtomA"));
    // The buttons beside the thumb go back.
    let p = cell(&h, cursor(&h)) + vec2(0.0, 40.0);
    for _ in 0..12 {
        click_at(&mut h, p, PointerButton::Extra1);
    }
    assert_eq!(cursor(&h), 0);

    // The same with Ctrl in the bytes, where one stays in them.
    act(&mut h, Action::Goto(exports));
    let p = cell(&h, exports + 32 + 2);
    ctrl_click(&mut h, p);
    assert_eq!(cursor(&h), names);
    // Where nothing leads anywhere it is a click like any other.
    act(&mut h, Action::Goto(exports));
    let p = cell(&h, exports);
    ctrl_click(&mut h, p);
    assert_eq!(cursor(&h), exports);
}

// ---------------------------------------------------------------- The trail as text

/// The module at another address, as after a restart.
struct Elsewhere {
    base: u64,
    data: Vec<u8>,
}

impl Scope for Elsewhere {
    fn name(&self, name: &str) -> Option<Value> {
        (name == "kernel32").then_some(Value::Number { v: self.base.into(), bytes: 8 })
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let Some(at) = va.checked_sub(self.base).map(|a| a as usize).filter(|a| *a < self.data.len()) else { return 0 };
        let n = out.len().min(self.data.len() - at);
        out[..n].copy_from_slice(&self.data[at..at + n]);
        n
    }
    fn call(&self, _: &Func, _: &Value) -> Option<Value> {
        None
    }
}

#[test]
fn a_kept_trail_is_read_again_at_another_base() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    let there = Elsewhere { base: 0x7FFA_1234_0000, data: stripped() };
    let value = |text: &str| match Ask::parse(text, 64).unwrap_or_else(|e| panic!("{text}: {e:?}")).value(&there).unwrap() {
        Value::Number { v, .. } => v as u64 - there.base,
        v => panic!("{v:?}"),
    };
    let rva = |h: &H| doc(h).va(cursor(h)).unwrap() - doc(h).image.as_ref().unwrap().base;
    // Names, ordinals to functions, imports, and an instruction.
    let ordinals = u32_at(&h, exports + 36);
    let imports = landmark(&h, "kernel32 imports");
    for way in [vec![exports + 32, u32_at(&h, exports + 32) + 20], vec![exports + 36, ordinals + 10], vec![imports, u32_at(&h, imports)], vec![imports + 16], vec![exports + 12]] {
        act(&mut h, Action::Goto(0));
        for at in &way {
            act(&mut h, Action::Trail(Hop::Into(*at)));
        }
        let text = trail::text(doc(&h), Hop::CopyExpression).unwrap();
        println!("{} = {text}\n    kept as {}", parts(&h).unwrap().0, trail::text(doc(&h), Hop::Keep).unwrap());
        assert_eq!(value(&text), rva(&h), "{text}");
        let kept = trail::text(doc(&h), Hop::Keep).unwrap();
        Ask::parse(kept.rsplit_once(" as ").map_or(&*kept, |k| k.0), 64).unwrap();
        assert!(text.contains('['), "{text}");
    }
    let c = trail::text(doc(&h), Hop::CopyC).unwrap();
    assert_eq!(c, format!("uint8_t *kernel32 = (uint8_t *)GetModuleHandleA(\"KERNEL32.dll\");\nuint8_t *Name = kernel32 + *(uint32_t *)(kernel32 + 0x{:X});\n", exports + 12));
    // What is on the way is kept and copied from the strip too.
    click(&mut h, "Watch this trail");
    assert!(last(&h).iter().any(|a| matches!(a, Action::Trail(Hop::Keep))));
    click(&mut h, "Copy this trail");
    click(&mut h, "Copy as C");
    assert!(last(&h).iter().any(|a| matches!(a, Action::Trail(Hop::CopyC))));
}

// ---------------------------------------------------------------- Looking

#[test]
fn space_shows_the_other_end_for_as_long_as_it_is_held() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    go(&mut h, exports + 32..exports + 33);
    let before = doc(&h).buffer.generation;
    h.key_down(Key::Space);
    h.event(Event::Text(" ".into()));
    h.run_steps(5);
    assert!(h.query_by_label("Looking at 1698 names").is_some());
    shot(&mut h, "peek");
    // On to the third name, and further into nothing.
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::Enter);
    assert!(h.query_by_label_contains("Looking at Export name").is_some());
    shot(&mut h, "peek-on");
    press(&mut h, Key::Enter);
    press(&mut h, Key::ArrowLeft);
    assert!(h.query_by_label("Looking at 1698 names").is_some());
    // What is typed goes nowhere, and the cursor is where it was.
    typed(&mut h, "ab");
    h.key_up(Key::Space);
    h.run_steps(5);
    assert!(h.query_by_label_contains("Looking at").is_none());
    assert_eq!((cursor(&h), doc(&h).buffer.generation), (exports + 32, before));
    assert_eq!(parts(&h), None);
    quiet(&mut h, "after a look");
    // In the text it is a character.
    press(&mut h, Key::Tab);
    h.key_down(Key::Space);
    h.event(Event::Text(" ".into()));
    h.run_steps(3);
    h.key_up(Key::Space);
    h.run_steps(3);
    assert_eq!(doc(&h).buffer.view().byte(exports + 32), Some(b' '));
}

/// Whoever gets the keys while it is held, the look is over.
#[test]
fn a_look_ends_when_the_keys_go_elsewhere() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    bring(&mut h, Panel::Strings);
    let looking = |h: &H| h.query_by_label_contains("Looking at").is_some();
    for palette in [false, true] {
        go(&mut h, exports + 32..exports + 33);
        let p = cell(&h, exports + 32);
        click_at(&mut h, p, PointerButton::Primary);
        h.key_down(Key::Space);
        h.run_steps(5);
        assert!(looking(&h));
        if palette {
            h.key_press_modifiers(CTRL, Key::P);
        } else {
            let field = h.get_by_role(egui::accesskit::Role::TextInput).rect();
            click_at(&mut h, field.center(), PointerButton::Primary);
        }
        h.run_steps(5);
        assert!(!looking(&h), "palette {palette}");
        h.key_up(Key::Space);
        h.run_steps(20);
        assert!(!looking(&h), "palette {palette}");
        press(&mut h, Key::Escape);
    }
}

/// Beside the row it is about, inside of its pane.
#[test]
fn a_look_fits_its_pane() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    act(&mut h, Action::Goto(exports + 32));
    act(&mut h, Action::Panes(Do::Leads));
    settle(&mut h, 60);
    for size in [[1440.0, 900.0], [1440.0, 560.0], [760.0, 700.0], [560.0, 460.0]] {
        h.set_size(vec2(size[0], size[1]));
        settle(&mut h, 60);
        let grid = h.query_all_by_label("Hex view").map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
        for up in [0, 6] {
            act(&mut h, Action::Goto(exports + 32));
            let v = &mut doc_mut(&mut h).view;
            v.target = ((exports + 32) / v.cols - up.min((exports + 32) / v.cols)) as f64;
            settle(&mut h, 60);
            let (v, line) = (&doc(&h).view, (h.state().settings.font_size * 1.72).round());
            let row = grid.top() + 30.0 + ((v.cursor / v.cols) as f64 - v.scroll) as f32 * line;
            h.key_down(Key::Space);
            h.run_steps(5);
            let look = h.get_by_label_contains("Looking at").rect();
            shot(&mut h, &format!("peek-{}-{}-{up}", size[0], size[1]));
            assert!(grid.expand(0.5).contains_rect(look), "{size:?} {up}: {look:?} in {grid:?}");
            assert!(look.top() >= row + line || look.bottom() <= row, "{size:?} {up}: {look:?} over the row at {row}");
            // Its second column too, which is a long one.
            let beyond = |s: &egui::Shape| matches!(s, egui::Shape::Text(t) if t.galley.job.text.contains("NTDLL.Rtl") && t.visual_bounding_rect().right() > look.right());
            assert!(!h.output().shapes.iter().any(|s| beyond(&s.shape)), "{size:?} {up}");
            h.key_up(Key::Space);
            h.run_steps(5);
        }
    }
}

#[test]
fn a_card_says_where_a_number_leads() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    go(&mut h, exports..exports + 1);
    let p = cell(&h, exports + 33);
    h.hover_at(p);
    h.run_steps(60);
    let said = "AddressOfNames  ·  A85B0 from the base of kernel32  →  1698 names";
    let numbers = u32_at(&h, exports + 32);
    assert!(h.query_by_label(&said.replace("A85B0", &format!("{numbers:X}"))).is_some());
    shot(&mut h, "card");
}

/// Lines under numbers help only while there are few.
#[test]
fn pages_of_real_files_stay_calm() {
    let mut most = (0, String::new());
    for name in ["version.dll", "kernel32.dll", "notepad.exe", "ws2_32.dll"] {
        let mut h = open(system(name));
        let len = doc(&h).len();
        let (mut marked, mut pages) = (0, 0);
        for i in 0..200 {
            let at = (len / 200 * i) & !0xF;
            let page = at..(at + 35 * 16).min(len);
            let lines = trail::underlined(doc_mut(&mut h), &page).iter().filter(|l| l.1).count();
            marked += lines;
            pages += 1;
            if lines > most.0 {
                most = (lines, format!("{name} at {at:X}"));
            }
        }
        println!("{name}: {:.1} lines on a page", marked as f32 / pages as f32);
        assert!(marked < pages * 4, "{name}");
    }
    println!("at most {} in {}", most.0, most.1);
    assert!(most.0 <= 35, "more than a line in each row");
    let mut h = open(system(most.1.split(' ').next().unwrap()));
    let at = u64::from_str_radix(most.1.rsplit(' ').next().unwrap(), 16).unwrap();
    go(&mut h, at..at + 1);
    shot(&mut h, "busiest");
}

/// Each of the three tables of exports has a line, however far one has scrolled into it, and what
/// scrolls along keeps its own.
#[test]
fn every_table_has_a_line() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    let lines = |h: &mut H, page: std::ops::Range<u64>| trail::underlined(doc_mut(h), &page).iter().filter(|l| l.1).map(|l| l.0.start).collect::<Vec<_>>();
    for field in [28, 32, 36] {
        let table = u32_at(&h, exports + field);
        for by in [-0x40i64, 0, 0x10, 0x200] {
            let top = table.saturating_add_signed(by) & !0xF;
            let first = trail::underlined(doc_mut(&mut h), &(top..top + 0x200)).iter().map(|l| l.0.start).find(|a| *a >= table).unwrap();
            assert!(lines(&mut h, top..top + 0x200).contains(&first), "{field} from {by}");
        }
    }
    // Only the first row may have others than it had further down.
    let mut was: Option<(u64, Vec<u64>)> = None;
    for top in (exports - 0x800..exports + 0x3000).step_by(16) {
        let now = lines(&mut h, top..top + 0x200);
        if let Some((_, was)) = &was {
            let both = |v: &[u64]| v.iter().copied().filter(|a| (top + 0x10..top + 0x1F0).contains(a)).collect::<Vec<_>>();
            assert_eq!(both(was), both(&now), "at {top:X}");
        }
        was = Some((top, now));
    }
    let far = u32_at(&h, exports + 32) + 0x400;
    go(&mut h, far..far + 1);
    shot(&mut h, "tables");
}

/// Without a card and a hand it is a click like any other. Enter goes there and says that it guesses.
#[test]
fn a_guess_is_followed_by_enter_only() {
    let mut data = system("version.dll");
    let image = image::parse(&data).unwrap();
    let s = image.sections.iter().find(|s| s.name == ".data").unwrap();
    let at = s.offset + 0x800;
    data[at as usize..at as usize + 4].copy_from_slice(&((image.entry.unwrap() - image.base) as u32).to_le_bytes());
    let mut h = open(data);
    go(&mut h, at + 0x20..at + 0x21);
    let p = cell(&h, at);
    ctrl_click(&mut h, p);
    assert_eq!((cursor(&h), parts(&h)), (at, None));
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).va(cursor(&h)), image.entry);
    let why = links::at(&doc(&h).links(), at)[0].why.clone();
    assert!(h.query_by_label_contains("Trail: +").unwrap().accesskit_node().label().unwrap().ends_with('?'));
    println!("{why}");
    shot(&mut h, "guess");
}

// ---------------------------------------------------------------- Bases

#[test]
fn the_left_column_counts_from_a_place() {
    let mut h = open(system("version.dll"));
    let counted = |h: &H, at: u64| trail::counting(doc(h)).and_then(|c| c.row(doc(h), at));
    go(&mut h, 0x1430..0x1431);
    typed(&mut h, ".");
    assert_eq!(doc(&h).trail.base, Some(0x1430));
    assert_eq!((counted(&h, 0x1440), counted(&h, 0x1420)), (Some(0x10), Some(-0x10)));
    assert!(trail::base(doc(&h)).is_some_and(|b| b.starts_with("from ")));
    shot(&mut h, "from-here");
    typed(&mut h, ".");
    assert_eq!(doc(&h).trail.base, None);
    // The heading has them all.
    let head = h.query_all_by_label_contains("Counted from:").next().unwrap().rect();
    click_at(&mut h, head.center(), PointerButton::Primary);
    shot(&mut h, "bases");
    // With its key beside it.
    let entry = h.get_by_label("From the cursor").rect();
    assert!(h.output().shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "." && entry.contains(t.visual_bounding_rect().center()))));
    click(&mut h, "From the start of version");
    assert_eq!(doc(&h).trail.base, Some(0));
    assert_eq!(trail::base(doc(&h)).as_deref(), Some("from version"));
    // In a file the sections are not where they will be.
    let i = doc(&h).image.clone().unwrap();
    let last = i.sections.iter().rfind(|s| s.size > 0).unwrap();
    assert_eq!(counted(&h, last.offset), Some((last.va - i.base) as i64));
    go(&mut h, last.offset..last.offset + 1);
    shot(&mut h, "from-module");
}

/// A number that nobody has a type for.
#[test]
fn the_inspector_says_what_a_number_may_mean() {
    let mut data = system("version.dll");
    let image = image::parse(&data).unwrap();
    // A place in .data that is all zeroes says where the entry point is.
    let s = image.sections.iter().find(|s| s.name == ".data").unwrap();
    let at = s.offset + 0x800;
    let rva = (image.entry.unwrap() - image.base) as u32;
    data[at as usize..at as usize + 4].copy_from_slice(&rva.to_le_bytes());
    let mut h = open(data);
    go(&mut h, at..at + 1);
    let all = links::at(&doc(&h).links(), at);
    println!("{:?}", all.iter().map(|l| (&l.say, l.sure, &l.why)).collect::<Vec<_>>());
    assert!(all[0].sure < links::CERTAIN);
    let row = h.query_all_by_label_contains(&format!("version + {rva:X} leads to")).next().expect("a row").rect();
    h.hover_at(row.center());
    h.run_steps(10);
    shot(&mut h, "ways");
    click(&mut h, "Always read it like this");
    settle(&mut h, 40);
    assert!(links::at(&doc(&h).links(), at)[0].sure >= links::CERTAIN);
    assert!(h.query_by_label_contains("leads to").is_none(), "what is certain is said once");
    press(&mut h, Key::Enter);
    assert_eq!(doc(&h).va(cursor(&h)), image.entry);
}

// ---------------------------------------------------------------- Tables and lists

#[test]
fn a_table_is_filtered_and_followed() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    bring(&mut h, Panel::Template);
    go(&mut h, exports + 32..exports + 33);
    press(&mut h, Key::Enter);
    assert!(h.query_by_label_contains("Entry 0: ").is_some());
    // Only what can be seen is there.
    assert!(h.query_by_label_contains("Entry 400: ").is_none());
    shot(&mut h, "table");
    let field = h.get_by_role(egui::accesskit::Role::TextInput).rect();
    click_at(&mut h, field.center(), PointerButton::Primary);
    typed(&mut h, "createfile");
    settle(&mut h, 30);
    let start = Instant::now();
    while h.query_by_label_contains("Entry 0: ").is_some() {
        assert!(start.elapsed().as_secs() < 60);
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    shot(&mut h, "filtered");
    click_link(&mut h, "Go to CreateFileW", false);
    assert!(says(&h, cursor(&h), "CreateFileW"));
    assert!(parts(&h).unwrap().0.starts_with("kernel32 > Export directory > AddressOfNames > ["));
}

/// Three modules as the loader lists them, in memory of a program.
fn listed() -> (H, u64, [u64; 3]) {
    const BASE: u64 = 0x20_0000;
    let types = Types { libs: vec![win32::lib(8), recognise::lib(8)] };
    let mut d = vec![0u8; 0x3000];
    let mut put = |at: u64, v: u64| d[at as usize..at as usize + 8].copy_from_slice(&v.to_le_bytes());
    let head = 0x110;
    let all = [0x1000u64, 0x1400, 0x1800];
    let ring = [head, all[0], all[1], all[2], head];
    for w in ring.windows(2) {
        put(w[0], BASE + w[1]);
        put(w[1] + 8, BASE + w[0]);
    }
    for (i, at) in all.iter().enumerate() {
        put(at + 0x30, 0x7FF0_0000_0000 + i as u64 * 0x10_0000);
        put(at + 0x58, 0x1A_0018);
        put(at + 0x60, BASE + 0x2000 + i as u64 * 0x40);
    }
    for (i, name) in ["first.dll\0\0\0\0", "second.dll\0\0\0", "third.dll\0\0\0\0"].iter().enumerate() {
        for (k, c) in name.encode_utf16().enumerate() {
            d[0x2000 + i * 0x40 + k * 2..][..2].copy_from_slice(&c.to_le_bytes());
        }
    }
    let known = |at, ty: &str| mark(at, types.get(ty).unwrap().size as u64, named(ty), "", Origin::Known, 1.0, "");
    let marks = [known(0x100, "PEB_LDR_DATA")].into_iter().chain(all.map(|at| known(at, "LDR_DATA_TABLE_ENTRY")));
    let marks = Marks::new(marks.collect());
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(Buffer::from_vec(d));
    bring(&mut h, Panel::Template);
    settle(&mut h, 30);
    let section = Section { name: "heap".into(), size: 0x3000, vsize: 0x3000, va: BASE, read: true, write: true, ..Default::default() };
    learn(&mut h, |k| {
        k.image = Some(Arc::new(Image::live(Arch::X64, 0, None, vec![section], vec![])));
        k.types = types.clone();
        k.marks = marks;
    });
    (h, head, all)
}

#[test]
fn a_list_is_a_table_and_its_steps_are_one() {
    let (mut h, head, all) = listed();
    go(&mut h, head..head + 1);
    click(&mut h, "Show the list");
    settle(&mut h, 20);
    assert!(h.query_by_label_contains("Entry 2: ").is_some());
    assert!(h.query_by_label_contains("Entry 3: ").is_none(), "the head is none of them");
    shot(&mut h, "list");
    let row = h.query_all_by_label_contains("Entry 1: ").next().unwrap().rect();
    click_at(&mut h, row.left_center() + vec2(12.0, 0.0), PointerButton::Primary);
    assert_eq!(cursor(&h), all[1]);
    assert!(h.query_by_label_contains("Entry 2: ").is_some(), "the list stays while one goes through it");
    let beside = h.get_by_label("Not this").rect();
    let turn = h.get_by_label("Show the fields").rect();
    assert!(!turn.expand(4.0).intersects(beside), "{turn:?} {beside:?}");
    assert!(turn.right() <= row.right() - 6.0, "{turn:?} {row:?}");
    click(&mut h, "Show the fields");
    assert!(h.query_by_label_contains("Entry 2: ").is_none());

    go(&mut h, head..head + 1);
    press(&mut h, Key::Enter);
    assert_eq!(cursor(&h), all[0]);
    keys(&mut h, Modifiers::ALT, Key::ArrowDown);
    keys(&mut h, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(cursor(&h), all[2]);
    let (text, here) = parts(&h).unwrap();
    assert_eq!((text.matches('[').count(), &*here), (1, "[2]"), "{text}");
    println!("{text}: {}", trail::text(doc(&h), Hop::CopyExpression).unwrap());
    keys(&mut h, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(cursor(&h), all[2], "the end is said, not gone beyond");
    keys(&mut h, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(cursor(&h), all[1]);
    keys(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(cursor(&h), all[0]);
    keys(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(cursor(&h), head);
}

/// Everything stays inside of what little room there is.
#[test]
fn small_windows_have_it_too() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    bring(&mut h, Panel::Template);
    for size in [[760.0, 480.0], [480.0, 360.0]] {
        h.set_size(vec2(size[0], size[1]));
        settle(&mut h, 60);
        act(&mut h, Action::Goto(exports + 36));
        act(&mut h, Action::Trail(Hop::Into(exports + 36)));
        let ordinals = u32_at(&h, exports + 36);
        act(&mut h, Action::Trail(Hop::Into(ordinals + 10)));
        shot(&mut h, &format!("small-{}", size[0]));
        h.key_down(Key::Space);
        h.run_steps(5);
        shot(&mut h, &format!("small-{}-peek", size[0]));
        h.key_up(Key::Space);
        h.run_steps(5);
    }
}

// ---------------------------------------------------------------- The other end beside it

#[test]
fn another_pane_goes_where_the_number_leads() {
    let mut h = bare();
    let exports = landmark(&h, "kernel32 exports");
    go(&mut h, exports + 32..exports + 33);
    act(&mut h, Action::Panes(Do::Leads));
    settle(&mut h, 60);
    let there = |h: &H| h.state().panes.layout().groups().flat_map(|(_, g)| g.here()).filter(|p| p.hold == hexed::ui::panes::Hold::Leads).map(|p| p.id).collect::<Vec<_>>();
    let [id] = there(&h)[..] else { panic!("one pane") };
    let at = |h: &H| h.state().view_of(id).unwrap().cursor;
    assert_eq!(at(&h), u32_at(&h, exports + 32));
    assert_eq!(h.state().panes.focused().unwrap().view, View::Bytes);
    assert_eq!(h.state().panes.focused().unwrap().id, View::Bytes.id(), "the keys stay where they were");
    shot(&mut h, "leads");
    for _ in 0..4 {
        press(&mut h, Key::ArrowRight);
    }
    assert_eq!(at(&h), u32_at(&h, exports + 36));
    // Twice is one.
    act(&mut h, Action::Panes(Do::Leads));
    assert_eq!(there(&h), [id]);
    quiet(&mut h, "with the other end beside it");
}

// ---------------------------------------------------------------- In a program

/// Memory that somebody else changes.
struct Moving(Mutex<Vec<(u64, Vec<u8>)>>);

impl Memory for Moving {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let all = self.0.lock().unwrap();
        let Some((at, d)) = all.iter().find(|(at, d)| (*at..at + d.len() as u64).contains(&va)) else { return 0 };
        let d = &d[(va - at) as usize..];
        let n = d.len().min(out.len());
        out[..n].copy_from_slice(&d[..n]);
        n
    }
}

const HEAP: u64 = 0x21B_0000_0000;
const HIDDEN: u64 = 0x21B_4000_0000;

fn program(status: Status, parts: &[(u64, u64)]) -> dbg::View {
    let region = |&(s, n): &(u64, u64)| Region { range: s..s + n, kind: RegionKind::Private, read: true, write: true, exec: s != HEAP, guard: false };
    dbg::View { revision: 1, stop: 1, status, pid: 14212, arch: Arch::X64, program: "C:/samples/sample.exe".into(), regions: parts.iter().map(region).collect(), ..Default::default() }
}

fn watching(memory: Arc<Moving>) -> H {
    let parts: Vec<(u64, u64)> = memory.0.lock().unwrap().iter().map(|p| (p.0, p.1.len() as u64)).collect();
    let mut h = blank([1440.0, 900.0]);
    let dbg = &mut h.state_mut().debug;
    dbg.state.origin = Some(Begun::Attach(14212));
    dbg.state.stand_in = Some(StandIn::new(program(Status::Stopped(Reason::Step), &parts), Some(memory)));
    settle(&mut h, 60);
    assert!(h.state().doc().is_some_and(|d| d.live.is_some()));
    h
}

#[test]
fn bytes_move_while_the_program_runs() {
    let mut data = vec![0u8; 0x3000];
    data[0x20..0x24].copy_from_slice(&[1, 2, 3, 4]);
    let memory = Arc::new(Moving(Mutex::new(vec![(HEAP, data)])));
    let set = |at: usize, v: u8| memory.0.lock().unwrap()[0].1[at] = v;
    let mut h = watching(memory.clone());
    let now = |h: &H, at: u64| hexed::ui::moving::bytes(doc(h), at..at + 1)[0];
    assert_eq!(now(&h, 0x20), 1);
    set(0x21, 0x77);
    h.run_steps(5);
    assert_eq!(now(&h, 0x21), 2, "nothing is read while it stands");
    let parts = [(HEAP, 0x3000)];
    let run = |h: &mut H, v: dbg::View| {
        let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
        s.view = Arc::new(v);
        h.run_steps(5);
    };
    run(&mut h, dbg::View { revision: 2, ..program(Status::Running, &parts) });
    assert_eq!(now(&h, 0x21), 0x77);
    assert_eq!(doc(&h).buffer.view().byte(0x21), Some(2), "the bytes of the stop are not touched");
    assert!(doc(&h).moving.glows.iter().any(|g| g.0 == (0x21..0x22)));
    // The clock of the run is drawn each second anyway. Beside that, still bytes ask for nothing.
    let frames = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    settle(&mut h, 200);
    let n = frames.clone();
    h.ctx.set_request_repaint_callback(move |i| if i.delay.is_zero() { n.fetch_add(1, std::sync::atomic::Ordering::SeqCst); });
    std::thread::sleep(Duration::from_millis(400));
    let still = frames.load(std::sync::atomic::Ordering::SeqCst);
    // Off the screen nobody looks.
    set(0x2FF0, 9);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!((still, frames.load(std::sync::atomic::Ordering::SeqCst)), (0, 0));
    set(0x22, 0x99);
    std::thread::sleep(Duration::from_millis(400));
    assert!(frames.load(std::sync::atomic::Ordering::SeqCst) > 0, "what changes is shown");
    h.step();
    assert_eq!(now(&h, 0x22), 0x99);
    shot(&mut h, "moving");
    // The same byte shines at most once a second, however often it changes.
    let t = doc(&h).moving.glows.iter().find(|g| g.0.contains(&0x22)).unwrap().1;
    for i in 0..30 {
        set(0x22, i);
        h.step();
        assert_eq!(doc(&h).moving.glows.iter().find(|g| g.0.contains(&0x22)).unwrap().1, t);
    }
    // The next stop has bytes of its own.
    run(&mut h, dbg::View { revision: 3, stop: 2, ..program(Status::Stopped(Reason::Step), &parts) });
    assert!(doc(&h).moving.glows.is_empty());
    assert_eq!(doc(&h).buffer.view().byte(0x22), Some(29));
}

/// Bytes that move ask for frames only as long as somebody sees them.
#[test]
fn nobody_watches_what_is_not_on_screen() {
    let memory = Arc::new(Moving(Mutex::new(vec![(HEAP, vec![0u8; 0x3000])])));
    let set = |v: u8| memory.0.lock().unwrap()[0].1[0x22] = v;
    let mut h = watching(memory.clone());
    let now = |h: &H| hexed::ui::moving::bytes(doc(h), 0x22..0x23)[0];
    let run = |h: &mut H, v: dbg::View| {
        h.state_mut().debug.state.stand_in.as_mut().unwrap().view = Arc::new(v);
        h.run_steps(5);
    };
    run(&mut h, dbg::View { revision: 2, ..program(Status::Running, &[(HEAP, 0x3000)]) });
    set(1);
    h.run_steps(5);
    assert_eq!(now(&h), 1);
    // Another file comes in front of it.
    h.state_mut().add(Buffer::from_vec(vec![0; 64]));
    settle(&mut h, 200);
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = asked.clone();
    h.ctx.set_request_repaint_callback(move |i| if i.delay.is_zero() { n.fetch_add(1, std::sync::atomic::Ordering::SeqCst); });
    let mut frames = 0;
    for v in 0..20 {
        set(v + 10);
        std::thread::sleep(Duration::from_millis(60));
        if asked.swap(0, std::sync::atomic::Ordering::SeqCst) > 0 {
            frames += 1;
            h.step();
        }
    }
    assert!(frames <= 1, "{frames} frames for bytes that nobody sees");
    // It is watched again as soon as it is back.
    h.state_mut().active = 0;
    h.run_steps(5);
    assert_eq!(now(&h), 29);
    // What was read out of sight is no part of the next stop.
    h.state_mut().active = 1;
    h.run_steps(5);
    set(99);
    h.state_mut().debug.state.stand_in.as_mut().unwrap().view = Arc::new(dbg::View { revision: 3, stop: 2, ..program(Status::Stopped(Reason::Step), &[(HEAP, 0x3000)]) });
    h.run_steps(5);
    h.state_mut().active = 0;
    h.run_steps(5);
    assert_eq!((now(&h), doc(&h).buffer.view().byte(0x22)), (99, Some(99)));
}

/// What everybody starts from is a word in the palette.
#[test]
fn the_blocks_of_a_program_are_landmarks() {
    const TEB: u64 = 0x7F_F000;
    const PEB: u64 = 0x7F_C000;
    let mut blocks = vec![0u8; 0x5000];
    let mut put = |va: u64, v: u64| blocks[(va - PEB) as usize..][..8].copy_from_slice(&v.to_le_bytes());
    put(TEB + 0x30, TEB);
    put(TEB + 0x60, PEB);
    put(PEB + 0x30, HEAP);
    let memory = Arc::new(Moving(Mutex::new(vec![(PEB, blocks), (HEAP, vec![0; 0x2000])])));
    let parts = [(PEB, 0x5000), (HEAP, 0x2000)];
    let mut h = blank([1440.0, 900.0]);
    let dbg = &mut h.state_mut().debug;
    dbg.state.origin = Some(Begun::Attach(14212));
    let thread = dbg::Thread { id: 7, teb: TEB, ..Default::default() };
    let view = dbg::View { threads: vec![thread], thread: 7, ..program(Status::Stopped(Reason::Step), &parts) };
    dbg.state.stand_in = Some(StandIn::new(view, Some(memory)));
    settle(&mut h, 60);
    let start = Instant::now();
    while trail::landmarks(doc(&h)).is_empty() {
        assert!(start.elapsed().as_secs() < 60, "nobody looked");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    let at = |va: u64| doc(&h).image.as_ref().unwrap().va_to_offset(va).unwrap();
    let (teb, peb, heap) = (at(TEB), at(PEB), at(HEAP));
    assert_eq!((landmark(&h, "teb"), landmark(&h, "peb"), landmark(&h, "heap")), (teb, peb, heap));
    keys(&mut h, CTRL, Key::P);
    typed(&mut h, "teb");
    press(&mut h, Key::Enter);
    assert_eq!(cursor(&h), teb);
    // It has its type, so its numbers lead on by name.
    act(&mut h, Action::Trail(Hop::Into(teb + 0x60)));
    assert_eq!(cursor(&h), peb);
    act(&mut h, Action::Trail(Hop::Into(peb + 0x30)));
    assert_eq!(cursor(&h), heap);
    assert_eq!(self::parts(&h).unwrap().0, "Thread block > ProcessEnvironmentBlock > ProcessHeap");
    assert_eq!(trail::text(doc(&h), Hop::CopyExpression).unwrap(), "[[teb+60]+30]");
    let c = trail::text(doc(&h), Hop::CopyC).unwrap();
    assert!(c.contains("*(uint8_t **)((uint8_t *)NtCurrentTeb() + 0x60)"), "{c}");
    shot(&mut h, "blocks");
}

/// A module that was loaded by hand and wiped its headers, among the memory of a program.
#[test]
fn a_hidden_module_is_offered_and_taken() {
    let memory = Arc::new(Moving(Mutex::new(vec![(HEAP, vec![0; 0x2000]), (HIDDEN, moved(HIDDEN))])));
    let mut h = watching(memory);
    let at = |h: &H, rva: u64| doc(h).image.as_ref().unwrap().va_to_offset(HIDDEN + rva).unwrap();
    let inside = at(&h, 0x20000);
    act(&mut h, Action::Goto(inside));
    let start = Instant::now();
    while h.query_by_label("Take it as one").is_none() {
        assert!(start.elapsed().as_secs() < 60, "nobody found it");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    shot(&mut h, "offer");
    click(&mut h, "Take it as one");
    let start = Instant::now();
    while trail::landmarks(doc(&h)).iter().all(|l| l.0 != "kernel32 exports") {
        assert!(start.elapsed().as_secs() < 60, "{:?}", trail::landmarks(doc(&h)));
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    settle(&mut h, 30);
    assert_eq!(landmark(&h, "kernel32"), at(&h, 0));
    let exports = landmark(&h, "kernel32 exports");
    act(&mut h, Action::Trail(Hop::Into(exports + 32)));
    shot(&mut h, "taken");
    assert_eq!(parts(&h).unwrap().0, "kernel32 > Export directory > AddressOfNames");
    let names = cursor(&h);
    act(&mut h, Action::Trail(Hop::Into(names + 20)));
    assert!(says(&h, cursor(&h), "AddAtomA"));
    quiet(&mut h, "in a program that stands");
}

/// Memory that somebody looked at in vain before a module was unpacked into it.
#[test]
fn a_module_that_comes_later_is_found() {
    let module = moved(HIDDEN);
    let memory = Arc::new(Moving(Mutex::new(vec![(HEAP, vec![0; 0x2000]), (HIDDEN, vec![0; module.len()])])));
    let parts = [(HEAP, 0x2000), (HIDDEN, module.len() as u64)];
    let mut h = watching(memory.clone());
    let at = doc(&h).image.as_ref().unwrap().va_to_offset(HIDDEN + 0x20000).unwrap();
    act(&mut h, Action::Goto(at));
    let offered = |h: &mut H, secs| {
        let start = Instant::now();
        while h.query_by_label("Take it as one").is_none() && start.elapsed().as_secs() < secs {
            std::thread::sleep(Duration::from_millis(5));
            h.step();
        }
        h.query_by_label("Take it as one").is_some()
    };
    assert!(!offered(&mut h, 4));
    memory.0.lock().unwrap()[1].1 = module;
    h.state_mut().debug.state.stand_in.as_mut().unwrap().view = Arc::new(dbg::View { revision: 2, stop: 2, ..program(Status::Stopped(Reason::Step), &parts) });
    assert!(offered(&mut h, 60));
}

/// What the inspector says of bytes that are others by now steps back, as registers do.
#[test]
fn the_inspector_steps_back_when_its_bytes_move() {
    let memory = Arc::new(Moving(Mutex::new(vec![(HEAP, vec![0x11; 0x3000])])));
    let mut h = watching(memory.clone());
    bring(&mut h, Panel::Template);
    h.state_mut().panes.reveal(View::Inspector);
    act(&mut h, Action::Goto(0x20));
    let pixels = |h: &mut H| {
        let (left, low) = (h.get_by_label("More types").rect().left(), h.get_by_label("More types").rect().top());
        let image = h.render().expect("render");
        let within = |x: u32, y: u32| x as f32 > left * 1.5 && (170.0..low * 1.5).contains(&(y as f32));
        image.enumerate_pixels().filter(|(x, y, p)| within(*x, *y) && p.0[..3].iter().any(|c| *c > 0xC0)).count()
    };
    let view = |status, revision, stop| Arc::new(dbg::View { revision, stop, ..program(status, &[(HEAP, 0x3000)]) });
    let set = |h: &mut H, v| {
        h.state_mut().debug.state.stand_in.as_mut().unwrap().view = v;
        h.run_steps(60);
    };
    set(&mut h, view(Status::Running, 2, 1));
    let still = pixels(&mut h);
    memory.0.lock().unwrap()[0].1[0x20] = 0x77;
    h.run_steps(60);
    let moved = pixels(&mut h);
    shot(&mut h, "inspector-behind");
    set(&mut h, view(Status::Stopped(Reason::Step), 3, 2));
    let stopped = pixels(&mut h);
    println!("bright pixels: {still} still, {moved} moved, {stopped} stopped");
    assert!(moved * 2 < still && moved * 2 < stopped);
}

/// The document of the program that is being debugged, once that has stopped at `counted`.
fn stopped(f: &common::Fixture) -> H {
    let mut h = blank([1440.0, 900.0]);
    h.state_mut().add(Buffer::open(&f.path).unwrap());
    settle(&mut h, 60);
    let i = doc(&h).image.clone().unwrap();
    let at = i.va_to_offset(i.base + f.exports["counted"]).unwrap();
    go(&mut h, at..at + 1);
    press(&mut h, Key::F9);
    let l = Launch { program: f.path.clone(), arguments: "calls".into(), first_stop: FirstStop::Never, windowless: true, ..Default::default() };
    let path = doc(&h).buffer.path.clone().unwrap();
    h.state_mut().settings.launches.insert(path, l);
    press(&mut h, Key::F5);
    settle(&mut h, 60);
    press(&mut h, Key::Enter);
    wait(&mut h, "the breakpoint", |h| h.state().debug.view().is_some_and(|v| v.stopped()));
    wait(&mut h, "landmarks", |h| h.state().doc().is_some_and(|d| d.live.is_some() && trail::landmarks(d).iter().any(|l| l.0 == "kernel32 exports")));
    settle(&mut h, 60);
    h
}

#[track_caller]
fn wait(h: &mut H, what: &str, done: impl Fn(&H) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < common::LIMIT, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(2));
        h.step();
    }
}

/// The fixture itself, with nothing said about its memory by hand.
#[test]
fn a_real_program_can_be_walked() {
    common::both(|f| {
        let mut h = stopped(f);
        let live = |h: &H, name: &str| trail::landmarks(h.state().doc().unwrap()).iter().find(|l| l.0 == name).unwrap().1;
        let num = |h: &H, at: u64, n: usize| u(&h.state().doc().unwrap().buffer.view().slice(at..at + n as u64), 0, n);
        // Memory is described in the background, more than once after a stop.
        let sure = |h: &mut H, at: u64| wait(h, "a certain number", |h| trail::goes(h.state().doc().unwrap(), at));
        let into = |h: &mut H, at: u64| {
            sure(h, at);
            act(h, Action::Trail(Hop::Into(at)));
            cursor(h)
        };
        // Every module there is, by any place in it.
        let (d, v) = (h.state().doc().unwrap(), h.state().debug.view().unwrap());
        let mut places = 0;
        for s in &d.image.as_ref().unwrap().sections {
            if let Some(m) = v.modules.iter().find(|m| (m.base..m.base + m.size).contains(&s.va)) {
                let of = links::module::of(&d.env(), s.va + s.vsize / 2);
                assert_eq!(of.map(|m| m.range.start), Some(m.base), "{} at {:X}", m.name, s.va);
                places += 1;
            }
        }
        println!("{}: {} modules, {places} places, {} marks", f.name, v.modules.len(), d.know.marks.all().len());

        let (ptr, module) = (v.arch.ptr_size() as usize, live(&h, "kernel32"));
        act(&mut h, Action::Goto(module));
        let i = h.state().active;
        sure(&mut h, module + 0x3C);
        assert!(trail::underlined(&mut h.state_mut().docs[i], &(module..module + 0x200)).iter().any(|l| l.0 == (module + 0x3C..module + 0x40)));
        let nt = into(&mut h, module + 0x3C);
        let exports = into(&mut h, nt + 24 + if ptr == 8 { 112 } else { 96 });
        assert_eq!(exports, live(&h, "kernel32 exports"));
        let names = into(&mut h, exports + 32);
        into(&mut h, names + 20);
        shot(&mut h, &format!("program-names-{ptr}"));
        assert_eq!(parts(&h).unwrap().0, "kernel32 > e_lfanew > Export directory > AddressOfNames > [5]");

        // From the process block to the modules, one after the other.
        let peb = live(&h, "peb");
        act(&mut h, Action::Goto(peb + 3 * ptr as u64));
        sure(&mut h, peb + 3 * ptr as u64);
        h.key_down(Key::Space);
        h.run_steps(5);
        assert!(h.query_by_label("Looking at PEB_LDR_DATA").is_some());
        h.key_up(Key::Space);
        h.run_steps(5);
        let ldr = into(&mut h, peb + 3 * ptr as u64);
        let known = |h: &H, at: u64| h.state().doc().unwrap().know.marks.innermost(at).map(|m| read::name(&m.ty));
        assert_eq!(known(&h, ldr).as_deref(), Some("PEB_LDR_DATA"));
        into(&mut h, ldr + if ptr == 8 { 0x10 } else { 0xC });
        // Those of 64 bits in a program of 32 are not in there.
        for m in v.modules.iter().filter(|m| !m.name.ends_with("(64-bit)")).take(3) {
            let at = cursor(&h);
            assert_eq!(num(&h, at + 6 * ptr as u64, ptr), m.base, "{}: {}", f.name, m.name);
            assert_eq!(known(&h, at).as_deref(), Some("LDR_DATA_TABLE_ENTRY"));
            keys(&mut h, Modifiers::ALT, Key::ArrowDown);
        }
        assert_eq!(parts(&h).unwrap().0, "Process block > Ldr > [3]");
        // It stays known when everything is described anew, and the list is one in Types too.
        let ctx = h.ctx.clone();
        h.state_mut().docs[i].edit_project(&ctx, |_| {});
        settle(&mut h, 60);
        assert_eq!(known(&h, ldr).as_deref(), Some("PEB_LDR_DATA"));
        bring(&mut h, Panel::Template);
        act(&mut h, Action::Goto(ldr + if ptr == 8 { 0x10 } else { 0xC }));
        click(&mut h, "Show the list");
        settle(&mut h, 20);
        assert!(h.query_by_label_contains("Entry 2: ").is_some());
        shot(&mut h, &format!("program-modules-{ptr}"));
        act(&mut h, Action::Run(Cmd::DebugStop));
        wait(&mut h, "the end", |h| h.state().debug.view().is_none_or(|v| !v.alive()));
    });
}

/// The module without its headers at another address, with every pointer in it moved along.
fn moved(base: u64) -> Vec<u8> {
    let file = system("kernel32.dll");
    let image = image::parse(&file).unwrap();
    let mut data = stripped();
    let mapped = mapped(&file);
    let nt = u(&mapped, 0x3C, 4);
    let (mut at, size) = (u(&mapped, nt + 24 + 112 + 5 * 8, 4), u(&mapped, nt + 24 + 116 + 5 * 8, 4));
    let end = at + size;
    while at + 8 <= end {
        let (page, len) = (u(&data, at, 4), u(&data, at + 4, 4).max(8));
        for i in (at + 8..at + len).step_by(2) {
            let v = u(&data, i, 2);
            if v >> 12 == 10 {
                let p = page + (v & 0xFFF);
                let new = u(&data, p, 8).wrapping_sub(image.base).wrapping_add(base);
                data[p as usize..p as usize + 8].copy_from_slice(&new.to_le_bytes());
            }
        }
        at += len;
    }
    data.resize(data.len().next_multiple_of(0x1000), 0);
    data
}

/// The list of references knows offsets too: nothing in the file has the address of the exports' names.
#[test]
fn references_are_offsets_as_well() {
    let mut h = open(system("kernel32.dll"));
    let exports = landmark(&h, "kernel32 exports");
    let names = h.state().doc().unwrap().image.clone().unwrap();
    let list = names.base + u32_at(&h, exports + 32);
    let first = names.base + u32_at(&h, names.va_to_offset(list).unwrap());
    for (to, from) in [(list, exports + 32), (first, names.va_to_offset(list).unwrap())] {
        act(&mut h, Action::FindRefs(to));
        for _ in 0..600 {
            h.step();
            if h.state().doc().unwrap().search.refs.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let refs = &h.state().doc().unwrap().search.refs.as_ref().expect("an answer").1;
        assert!(refs.iter().any(|x| x.offset == from && x.len == 4 && x.text == "Offset in data" && !x.code), "{to:X} from {from:X}: {refs:?}");
    }
    settle(&mut h, 20);
    h.get_by_label_contains("Reference at");
    shot(&mut h, "references");
}
