//! The dialogs that take classes in and give them out, over the memory of a program made by hand.
//! PNGs go to `shots/know-exchange-*.png`.
mod window;
use egui_kittest::kittest::NodeT;
use hexed::{
    re::know::Project,
    ui::classes::{self, Act},
};
use std::path::{Path, PathBuf};
use window::{game::*, *};

const MINE: &str = "struct Vec {\n    float x, y, z;\n};\n\nstruct Player {\n    int64_t table;\n    int id; // who it is\n    Vec pos;\n};\n\nstruct Boss {\n    Player self;\n    int rage;\n};\n";

fn kept(h: &H) -> Project {
    h.state().settings.projects.get(Path::new("C:/samples/game.exe")).cloned().unwrap_or_default()
}

fn act(h: &mut H, a: Act) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Class(a));
}

/// A file of ReClass of this test's own.
struct Made(PathBuf);

impl Drop for Made {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn made(name: &str, wide: bool, inside: &str) -> Made {
    let path = std::env::temp_dir().join(format!("hexed-exchange-{}-{name}.rcnet", std::process::id()));
    std::fs::write(&path, format!("<reclass version=\"65537\" type=\"{}\">{inside}</reclass>", if wide { "x64" } else { "x86" })).unwrap();
    Made(path)
}

const FILE: &str = r#"<enums><enum name="State" size="4"><item name="Idle" value="0"/></enum></enums><classes>
<class uuid="p" name="Player" address="&lt;game.exe&gt;+3010"><node type="VTableNode" name="N00000000"/><node type="Int32Node" name="id"/><node type="ClassInstanceNode" name="pos" reference="v"/><node type="EnumNode" name="state" reference="State"/><node type="PointerNode" name="weapon"><node type="ClassInstanceNode" reference="w"/></node></class>
<class uuid="v" name="Vec"><node type="FloatNode" name="x"/><node type="FloatNode" name="y"/><node type="FloatNode" name="z"/></class>
<class uuid="w" name="Weapon"><node type="Int32Node" name="ammo"/><node type="HoloNode" name="scope"/></class></classes>"#;

#[derive(Debug)]
struct Dropped(PathBuf);

impl eframe::egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn drop_in(h: &mut H, path: &Path) {
    h.input_mut().dropped_files.push(std::sync::Arc::new(Dropped(path.into())));
    h.step();
}

/// Until this is so, or for a few seconds.
fn until(h: &mut H, what: &str, done: impl Fn(&H) -> bool) {
    for _ in 0..600 {
        h.step();
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("never: {what}, {:?}", h.state().messages());
}

fn shown(h: &H, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

fn open(h: &H) -> bool {
    h.state().classes.share.is_some()
}

#[test]
fn a_dropped_file_is_taken_in_as_one_step() {
    let (mut h, _) = program();
    let file = made("plain", true, FILE);
    drop_in(&mut h, &file.0);
    until(&mut h, "what is in it", |h| shown(h, "1 place in memory"));
    settle(&mut h, 20);
    assert!(shown(&h, "3 classes, 1 enum and 1 place in memory") && shown(&h, "HoloNode is not known here"));
    shot(&mut h, "exchange-import");
    let docs = h.state().docs.len();
    // No key reaches what is behind it.
    let (cursor, bytes) = (doc(&h).view.cursor, doc(&h).buffer.len());
    for k in [Key::ArrowDown, Key::PageDown, Key::F9, Key::Delete, Key::N, Key::Tab] {
        press(&mut h, k);
    }
    typed(&mut h, "4f");
    assert_eq!((doc(&h).view.cursor, doc(&h).buffer.len(), h.state().docs.len(), open(&h)), (cursor, bytes, docs, true));
    h.ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
    h.step();
    press(&mut h, Key::Enter);
    until(&mut h, "it closes", |h| !open(h));
    let p = kept(&h);
    assert!(p.source.contains("} Weapon;") && p.source.contains("Weapon *weapon;"), "{}", p.source);
    assert_eq!(p.objects.iter().map(|o| (&*o.ty, &*o.at)).collect::<Vec<_>>(), [("Player", "\"game.exe\"+0x3010")]);
    assert_eq!(h.state().classes.history.done.len(), 1, "one step for all of it");
    assert!(h.state().messages().iter().any(|m| *m == "Imported 3 classes, 1 enum and 1 place in memory"), "{:?}", h.state().messages());
    settle(&mut h, 5);
    assert_eq!(doc(&h).know.types.get("Player").map(|d| d.size), Some(36));
}

/// While the types of the program are on their way nothing can be checked. What was asked for comes after that.
#[test]
fn an_import_waits_for_the_types() {
    let (mut h, _) = program();
    let file = made("early", true, FILE);
    act(&mut h, Act::Append { doc: None, text: "struct Mine {\n    int a;\n};".into() });
    drop_in(&mut h, &file.0);
    until(&mut h, "what is in it", |h| shown(h, "3 classes"));
    assert!(doc(&h).describing(), "too late to see it wait");
    h.key_press(Key::Enter);
    h.step();
    h.step();
    assert!(doc(&h).describing() && open(&h) && !kept(&h).source.contains("Player"));
    assert!(shown(&h, "still being read"));
    until(&mut h, "it closes", |h| !open(h));
    let p = kept(&h);
    assert!(p.source.contains("Mine") && p.source.contains("Player"), "{}", p.source);
}

#[test]
fn names_that_are_taken_are_asked_about() {
    let (mut h, _) = program();
    act(&mut h, Act::Append { doc: None, text: MINE.into() });
    let file = made("clash", true, FILE);
    // The types are still on their way, so it waits for them.
    assert!(doc(&h).describing());
    drop_in(&mut h, &file.0);
    until(&mut h, "it asks", |h| shown(h, "These names are taken"));
    settle(&mut h, 20);
    // The one that is the same is not wanted twice, and the other gets a name of its own.
    assert!(shown(&h, "Player becomes Player_2"));
    shot(&mut h, "exchange-clash");
    click(&mut h, "Replace Player");
    until(&mut h, "the plan with it", |h| shown(h, "Boss holds one of them"));
    assert!(!shown(&h, "Player becomes"));
    settle(&mut h, 20);
    shot(&mut h, "exchange-replace");
    let was = kept(&h).source;
    click(&mut h, "Import");
    until(&mut h, "it closes", |h| !open(h));
    let p = kept(&h);
    assert_eq!((p.source.matches("Player {").count(), p.source.matches("Vec {").count(), p.source.matches("Boss {").count()), (1, 1, 1), "{}", p.source);
    settle(&mut h, 5);
    let size = |h: &H, n: &str| doc(h).know.types.get(n).map(|d| d.size);
    assert_eq!((size(&h, "Player"), size(&h, "Boss"), size(&h, "Weapon")), (Some(36), Some(40), Some(4)));
    let done = h.state().classes.history.done.len();
    assert_eq!(done, 2);
    // Undone it is what it was. The command for that is another's.
    let Some(classes::commit::Step::Said(step)) = h.state().classes.history.done.back().cloned() else { panic!() };
    assert!(step.iter().any(|(_, t)| matches!(t, classes::commit::Touched::Source(a, _) if *a == was)));
}

#[test]
fn classes_of_another_width_have_to_be_wanted() {
    let (mut h, _) = program();
    let file = made("narrow", false, FILE);
    drop_in(&mut h, &file.0);
    until(&mut h, "it says so", |h| shown(h, "These classes are for 32-bit programs"));
    settle(&mut h, 20);
    shot(&mut h, "exchange-width");
    click(&mut h, "Import");
    assert!(open(&h) && kept(&h).source.is_empty());
    click(&mut h, "Import them all the same");
    click(&mut h, "Import");
    until(&mut h, "it closes", |h| !open(h));
    assert!(kept(&h).source.contains("Player"));
}

#[test]
fn what_cannot_be_read_is_said() {
    let (mut h, _) = program();
    let path = std::env::temp_dir().join(format!("hexed-exchange-{}-bad.rcnet", std::process::id()));
    let file = Made(path);
    std::fs::write(&file.0, b"PK\x03\x04 and nothing else").unwrap();
    drop_in(&mut h, &file.0);
    until(&mut h, "it says so", |h| shown(h, "The file is damaged"));
    settle(&mut h, 20);
    shot(&mut h, "exchange-damaged");
    press(&mut h, Key::Escape);
    until(&mut h, "it closes", |h| !open(h));
    assert!(kept(&h).is_empty());
}

#[test]
fn classes_are_written_for_others() {
    let (mut h, _) = program();
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::ExportClasses);
    assert!(!open(&h) && h.state().messages().contains(&"There are no classes yet"), "{:?}", h.state().messages());
    act(&mut h, Act::Append { doc: None, text: MINE.into() });
    settle(&mut h, 5);
    h.state_mut().run(&ctx, Cmd::ExportClasses);
    until(&mut h, "it is written", |h| !h.query_all_by_label("Copy").next().is_none_or(|n| n.accesskit_node().is_disabled()));
    settle(&mut h, 20);
    shot(&mut h, "exchange-export");
    for (label, name) in [("C#", "cs"), ("Rust", "rust")] {
        click(&mut h, label);
        for _ in 0..40 {
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        shot(&mut h, &format!("exchange-export-{name}"));
    }
    // Without the largest nothing speaks of its rage.
    click(&mut h, "Boss");
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    press(&mut h, Key::Enter);
    let copied = h.state().messages().contains(&"Classes copied");
    assert!(copied && open(&h), "{:?}", h.state().messages());
    press(&mut h, Key::Escape);
    until(&mut h, "it closes", |h| !open(h));
}
