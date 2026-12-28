//! Whatever is pressed does something or says why not. And the bar with what is used most.
use eframe::egui::{Shape, accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use hexed::{
    core::buffer::Buffer,
    ui::{
        App,
        commands::{self, Cmd},
        doc::Action,
        panes::View,
    },
};

type H = Harness<'static, App>;

fn blank(size: [f32; 2]) -> H {
    Harness::builder().with_size(vec2(size[0], size[1])).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc))
}

/// Without a graphics device, for tests that only read what would be drawn.
fn unseen(size: [f32; 2]) -> H {
    Harness::builder().with_size(vec2(size[0], size[1])).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().build_eframe(|cc| App::new(cc))
}

fn settle(h: &mut H, frames: usize) {
    h.run_steps(frames);
    let start = std::time::Instant::now();
    while h.state().busy() {
        assert!(start.elapsed().as_secs() < 60, "background work never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.step();
    }
    h.step();
}

fn run(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    settle(h, 20);
}

fn said(h: &H) -> String {
    h.state().messages().last().copied().unwrap_or_default().to_string()
}

/// Whatever one can tell a difference by: the text on screen, the cursor, the settings, messages.
fn seen(h: &H) -> String {
    fn walk(s: &Shape, out: &mut String) {
        match s {
            Shape::Text(t) => *out += &format!("{} {:?} {:?}\n", t.galley.text(), t.pos.round(), t.override_text_color.or(t.galley.job.sections.first().map(|s| s.format.color))),
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    h.output().shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    let a = h.state();
    let d = a.doc().map(|d| (d.view.cursor, d.view.anchor, d.view.insert, d.little_endian, d.len(), d.bookmarks.len()));
    out + &format!("{d:?} {} {:?} {}", a.docs.len(), a.messages(), serde_json::to_string(&a.settings).unwrap())
}

/// Those that open a dialog of Windows.
const ASKS_WINDOWS: [Cmd; 7] = [Cmd::Open, Cmd::Save, Cmd::SaveAs, Cmd::LoadSymbols, Cmd::SaveSelection, Cmd::Compare, Cmd::ImportClasses];

/// Every `of`th command from `from` on, with this file or none.
fn all_answer(file: Option<&[u8]>, from: usize, of: usize) {
    let mut silent = vec![];
    for d in commands::all().into_iter().skip(from).step_by(of).filter(|d| !ASKS_WINDOWS.contains(&d.cmd)) {
        let mut h = unseen([1200.0, 700.0]);
        h.state_mut().settings.reduce_motion = true;
        if let Some(b) = file {
            h.state_mut().add(Buffer::from_vec(b.to_vec()));
        }
        settle(&mut h, 12);
        let before = seen(&h);
        run(&mut h, d.cmd);
        if seen(&h) == before {
            silent.push(d.name);
        }
    }
    assert!(silent.is_empty(), "these do nothing and do not say why: {silent:?}");
}

const PDB: &[u8] = b"Microsoft C/C++ MSF 7.00\r\n\x1ADS\0\0\0\0\x02\0\0\x01\0\0\0\x03\0\0\0";

#[test]
fn every_command_answers_without_a_file_1() {
    all_answer(None, 0, 2);
}
#[test]
fn every_command_answers_without_a_file_2() {
    all_answer(None, 1, 2);
}
#[test]
fn every_command_answers_in_an_empty_file_1() {
    all_answer(Some(&[]), 0, 2);
}
#[test]
fn every_command_answers_in_an_empty_file_2() {
    all_answer(Some(&[]), 1, 2);
}
#[test]
fn every_command_answers_in_a_pdb_1() {
    all_answer(Some(PDB), 0, 2);
}
#[test]
fn every_command_answers_in_a_pdb_2() {
    all_answer(Some(PDB), 1, 2);
}

fn click(h: &mut H, label: &str) {
    h.get_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("no button {label}")).click();
    settle(h, 20);
}

/// The icons above the listing look the same afterwards when there is nothing for them to show.
#[test]
fn the_icons_of_the_disassembly_answer() {
    let mut h = blank([1500.0, 900.0]);
    h.state_mut().add(Buffer::from_vec(PDB.to_vec()));
    settle(&mut h, 40);
    click(&mut h, "Disassemble from the cursor");
    assert_eq!(said(&h), "The disassembly starts at the cursor already");
    click(&mut h, "Show pseudocode");
    assert!(said(&h).starts_with("A PDB has names and types but no code"), "{}", said(&h));
    let mut h = blank([1500.0, 900.0]);
    h.state_mut().add(Buffer::open(&std::env::current_exe().unwrap()).unwrap());
    settle(&mut h, 40);
    // Nothing in the headers has a line.
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Goto(0));
    settle(&mut h, 20);
    click(&mut h, "Show source lines");
    assert!(said(&h).contains("none is known"), "{}", said(&h));
}

/// What a button brings up it puts away again, wherever that button is.
#[test]
fn what_a_button_shows_it_also_hides() {
    let mut h = blank([1500.0, 900.0]);
    h.state_mut().add(Buffer::open(&std::env::current_exe().unwrap()).unwrap());
    settle(&mut h, 40);
    let ctx = h.ctx.clone();
    let entry = h.state().doc().unwrap().image.as_ref().map(|i| i.va_to_offset(i.entry.unwrap()).unwrap()).unwrap();
    h.state_mut().act(&ctx, Action::Goto(entry));
    settle(&mut h, 40);
    let open = |h: &H| View::ALL.into_iter().filter(|v| h.state().panes.is_open(*v)).collect::<Vec<_>>();
    for name in ["Pseudocode", "Side panel", "Inspector and code"] {
        let before = open(&h);
        click(&mut h, name);
        settle(&mut h, 30);
        assert_ne!(open(&h), before, "{name} does nothing");
        click(&mut h, name);
        settle(&mut h, 30);
        assert_eq!(open(&h), before, "{name} a second time");
    }
    // The one above the listing, with the pseudocode beside that.
    click(&mut h, "Show pseudocode");
    if open(&h).contains(&View::Disassembly) {
        click(&mut h, "Hide pseudocode");
    } else {
        click(&mut h, "Pseudocode");
    }
    assert!(!open(&h).contains(&View::Pseudo) && open(&h).contains(&View::Disassembly), "{:?}", open(&h));
}

/// A PDB leads to the program beside it.
#[test]
fn a_pdb_offers_its_program() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("beside-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.pdb"), PDB).unwrap();
    std::fs::copy(std::env::current_exe().unwrap(), dir.join("a.exe")).unwrap();
    let mut h = blank([1500.0, 900.0]);
    h.state_mut().add(Buffer::open(&dir.join("a.pdb")).unwrap());
    settle(&mut h, 40);
    run(&mut h, Cmd::Pseudocode);
    click(&mut h, "Open it");
    settle(&mut h, 40);
    assert_eq!(h.state().doc().unwrap().name, "a.exe");
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

/// The same place in every theme, and nothing in it on top of something else.
#[test]
fn the_toolbar_has_what_is_used_most() {
    let mut h = blank([1440.0, 860.0]);
    settle(&mut h, 10);
    assert!(h.query_by_label("Start debugging").is_none(), "nothing to start yet");
    h.state_mut().add(Buffer::open(&std::env::current_exe().unwrap()).unwrap());
    for (theme, _) in hexed::ui::themes::skin::names("") {
        h.state_mut().settings.theme = theme.clone();
        settle(&mut h, 60);
        h.render().unwrap().save(format!("shots/toolbar-{theme}.png")).unwrap();
    }
    for width in [1440.0, 1000.0, 760.0, 520.0] {
        h.set_size(vec2(width, 860.0));
        settle(&mut h, 30);
        let all: Vec<_> = h.get_all_by_role(Role::Button).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect())).filter(|b| b.1.top() >= 42.0 && b.1.bottom() <= 78.0 && b.1.left() >= 50.0).collect();
        assert!(all.iter().any(|b| b.0 == "Start debugging"), "{width}: {all:?}");
        assert!(all.iter().all(|b| b.1.right() <= width), "{width}: {all:?}");
        for (i, a) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|b| !b.1.shrink(0.5).intersects(a.1.shrink(0.5))), "{width}: {a:?}");
        }
        h.render().unwrap().save(format!("shots/toolbar-{width}.png")).unwrap();
    }
    h.set_size(vec2(1440.0, 860.0));
    settle(&mut h, 20);
    click(&mut h, "Pseudocode");
    assert!(h.state().panes.is_open(View::Pseudo) || !said(&h).is_empty());
    click(&mut h, "Start debugging");
    h.render().unwrap().save("shots/toolbar-start.png").unwrap();
    assert!(h.query_by_label("Open a running program").is_some());
    run(&mut h, Cmd::ToggleToolbar);
    assert!(h.query_by_label("Open a running program").is_none());
}
