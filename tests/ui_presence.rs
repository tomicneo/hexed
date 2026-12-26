//! Discord in the real app: what is told, what Preferences show, and that it costs no frames.
//! PNGs go to `shots/presence-*.png`.
use eframe::egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::buffer::Buffer,
    dbg::{Batch, Entry, Module, Reason, Spot, Status as Run, Thread, View, What},
    presence::{APP_ID, Presence, Status},
    ui::{
        App,
        commands::Cmd,
        debug::StandIn,
        dialogs::{Dialog, Part, turn_to},
        doc::Action,
        settings::Settings,
    },
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

mod fake_discord;
use fake_discord::*;

type H = Harness<'static, App>;

fn blank(size: [f32; 2]) -> H {
    let mut h = Harness::builder().with_size(vec2(size[0], size[1])).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400)
        .allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
    settle(&mut h, 4);
    h
}

/// Connected to `s`, once the settings say so.
fn app(s: &Server) -> H {
    let mut h = blank([1100.0, 760.0]);
    h.state_mut().presence = Presence::at(vec![s.path.clone()], quick());
    h
}

fn settle(h: &mut H, frames: usize) {
    for _ in 0..frames {
        h.step();
    }
    wait(LONG * 3, || {
        h.step();
        (!h.state().busy()).then_some(())
    })
    .expect("background work never finished");
    h.step();
}

fn shot(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    h.render().expect("render").save(format!("shots/presence-{name}.png")).unwrap();
}

fn switch_on(h: &mut H) {
    h.state_mut().settings.discord = true;
    h.step();
}

fn until(h: &mut H, s: Status) {
    wait(LONG, || (h.state().presence.status() == s).then_some(())).unwrap_or_else(|| panic!("{:?} instead of {s:?}", h.state().presence.status()));
    settle(h, 20);
}

fn text(a: &Value) -> (&str, &str) {
    (a["details"].as_str().unwrap_or(""), a["state"].as_str().unwrap_or(""))
}

// ----------------------------------------------------------------- Privacy

/// In every name, path and text that could give away what is being looked at.
const MARK: &str = "zqx";
const PLACE: u64 = 0x1_4DEA_DB00;

/// A folder of files whose names, contents and place all carry the mark.
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("{MARK}folder-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        exe.extend(b"\0zqxstring in the file\0");
        std::fs::write(dir.join("zqxfile.exe"), exe).unwrap();
        std::fs::write(dir.join("zqxother.bin"), b"zqxstring").unwrap();
        Self(dir)
    }
    fn open(&self, name: &str) -> Buffer {
        Buffer::open(&self.0.join(name)).unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn program(dir: &Folder, status: Run) -> Arc<View> {
    let path = dir.0.join("zqxprocess.exe");
    Arc::new(View {
        revision: 1,
        stop: 1,
        status,
        pid: 4_104_104,
        program: path.clone(),
        threads: vec![Thread { id: 4_204_204, name: "zqxthread".into(), ip: PLACE, teb: 0, suspended: false, held: false, waits: None }],
        thread: 4_204_204,
        modules: vec![Module { name: "zqxprocess.exe".into(), path, base: PLACE, size: 0x1000, build: None }].into(),
        ..Default::default()
    })
}

/// What the program said, which is nobody else's business.
fn told() -> Batch {
    Batch { entries: vec![Entry::of(1, Spot::bare(PLACE), What::Said("zqxlog".into()))], ..Default::default() }
}

/// Go through everything the app can be doing. Returns all that Discord was sent.
fn tour(names: bool) -> Vec<Value> {
    let dir = Folder::new();
    let mut s = Server::new();
    let mut h = app(&s);
    h.state_mut().settings.discord_names = names;
    switch_on(&mut h);
    let (mut c, hello) = s.welcome();
    let mut sent = vec![hello];
    let mut next = |h: &mut H, what: &str| {
        settle(h, 3);
        // A file is first seen without its structure, so what counts is where it ends up.
        let want = hexed::ui::presence::describe(&h.state().scene());
        loop {
            let a = c.update(LONG).unwrap_or_else(|| panic!("nothing was sent for {what}: {want:?}"));
            let done = text(&a) == (&*want.details, &*want.state);
            sent.push(a);
            if done {
                break;
            }
            h.step();
        }
    };
    next(&mut h, "the welcome screen");

    h.state_mut().add(dir.open("zqxfile.exe"));
    settle(&mut h, 3);
    let entry = h.state().doc().unwrap().image.as_ref().unwrap().entry.unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, Action::Rename(entry, "zqxsymbol".into()));
    h.state_mut().act(&ctx, Action::GotoAddress(entry));
    next(&mut h, "an executable");
    h.state_mut().doc_mut().unwrap().write(0x50, &[1, 2, 3], false, 0.0);
    next(&mut h, "a patched executable");
    h.state_mut().add(dir.open("zqxother.bin"));
    next(&mut h, "some file");
    h.state_mut().run(&ctx, Cmd::Compare);
    next(&mut h, "a comparison");
    for status in [Run::Starting, Run::Running, Run::Stopped(Reason::Exception { code: 5, name: "zqxexception".into(), detail: "zqxdetail".into(), first_chance: true })] {
        h.state_mut().debug.state.stand_in = Some(StandIn { batch: told(), ..StandIn::new(program(&dir, status), None) });
        next(&mut h, "a program");
    }
    h.state_mut().debug.state.stand_in = Some(StandIn::new(program(&dir, Run::Failed("zqxreason".into())), None));
    next(&mut h, "the files again");
    drop(h);
    while let Some((_, v)) = c.frame(LONG) {
        sent.push(v);
    }
    sent
}

#[test]
fn without_names_nothing_identifying_is_sent() {
    let sent = tour(false);
    let all = Value::from(sent.clone()).to_string().to_lowercase();
    assert!(!all.contains(MARK), "{all}");
    for hidden in [format!("{PLACE:x}"), PLACE.to_string(), "4104104".into(), "4204204".into(), ".exe".into(), ".bin".into(), "\\\\".into(), "temp".into()] {
        assert!(!all.contains(&hidden), "{hidden} in {all}");
    }
    // Not only free of what was looked for: these are all the words there are.
    for a in sent.iter().filter(|a| a.get("details").is_some()) {
        let (details, state) = text(a);
        let known = ["No file open", "Reversing an x64 executable", "Patching an x64 executable", "Viewing a file", "Comparing two files", "Debugging an x64 program"];
        // The machine that runs this may be another.
        assert!(known.contains(&&*details.replace("ARM64", "x64")), "{details}");
        let size = |s: &str| s.split_once(' ').is_some_and(|(n, u)| n.parse::<f64>().is_ok() && ["B", "KB", "MB"].contains(&u));
        assert!(["", "Starting", "Running", "Stopped"].contains(&state) || size(state.rsplit(", ").next().unwrap()), "{state}");
        assert_eq!(a.as_object().unwrap().keys().filter(|k| !["details", "state", "instance", "timestamps"].contains(&&***k)).count(), 0);
    }
    assert!(sent.len() >= 9, "{sent:#?}");
}

#[test]
fn with_names_only_the_file_name_is_added() {
    let sent = tour(true);
    let all = Value::from(sent.clone()).to_string();
    for part in ["zqxfolder", "zqxsymbol", "zqxstring", "zqxthread", "zqxlog", "zqxexception", "zqxdetail", "zqxreason", "\\\\"] {
        assert!(!all.contains(part), "{part} in {all}");
    }
    let has = |d: &str| assert!(sent.iter().any(|a| a["details"] == d), "no {d} in {all}");
    has("Reversing zqxfile.exe");
    has("Patching zqxfile.exe");
    has("Viewing zqxother.bin");
    has("Debugging zqxprocess.exe");
    assert!(sent.iter().any(|a| a["state"].as_str().is_some_and(|s| s.contains("zqxfile.exe and ") || s.contains(" and zqxfile.exe"))), "{all}");
}

#[test]
fn hiding_names_again_takes_them_back() {
    let dir = Folder::new();
    let mut s = Server::new();
    let mut h = app(&s);
    h.state_mut().add(dir.open("zqxother.bin"));
    h.state_mut().settings.discord_names = true;
    switch_on(&mut h);
    let (mut c, _) = s.welcome();
    assert_eq!(text(&c.update(LONG).unwrap()).0, "Viewing zqxother.bin");
    h.state_mut().settings.discord_names = false;
    h.step();
    assert_eq!(text(&c.update(LONG).unwrap()).0, "Viewing a file");
}

// ---------------------------------------------------------------- Settings

struct Stored(String);
impl eframe::Storage for Stored {
    fn get_string(&self, _: &str) -> Option<String> {
        Some(self.0.clone())
    }
    fn set_string(&mut self, _: &str, value: String) {
        self.0 = value;
    }
    fn remove_string(&mut self, _: &str) {}
    fn flush(&mut self) {}
}

#[test]
fn off_and_nameless_by_default_also_in_old_settings() {
    let old = eframe::get_value::<Settings>(&Stored("(font_size:20.0,minimap:false)".into()), "hexed").expect("old settings no longer load");
    assert_eq!((old.font_size, old.interface), (20.0, 1.0));
    for s in [old, Settings::default()] {
        assert!(!s.discord && !s.discord_names);
    }
    let mut s = Settings::default();
    (s.discord, s.discord_names) = (true, true);
    let mut store = Stored(String::new());
    eframe::set_value(&mut store, "hexed", &s);
    let s = eframe::get_value::<Settings>(&store, "hexed").unwrap();
    assert!(s.discord && s.discord_names);
}

/// An app as every other test builds it, with everything switched on, still has nowhere to go.
#[test]
fn an_app_under_test_reaches_no_discord() {
    let mut h = blank([900.0, 700.0]);
    switch_on(&mut h);
    wait(LONG, || (h.state().presence.status() == Status::Missing).then_some(())).unwrap();
    std::thread::sleep(ms(1500));
    assert_eq!(h.state().presence.status(), Status::Missing);
}

// -------------------------------------------------------------- Preferences

#[track_caller]
fn labelled(h: &H, label: &str) {
    h.get_by_label(label);
}

/// The themes come first in Preferences, and this comes last.
fn to_the_end(h: &mut H) {
    h.event(Event::PointerMoved(h.ctx.content_rect().center()));
    h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, -2000.0), phase: TouchPhase::Move, source: MouseWheelSource::Wheel, modifiers: Modifiers::NONE });
    settle(h, 40);
}

#[test]
fn preferences_from_off_to_connected() {
    let mut s = Server::new();
    let mut h = app(&s);
    turn_to(&h.ctx, Part::General);
    h.state_mut().dialog = Some(Dialog::Preferences);
    settle(&mut h, 20);
    labelled(&h, "Off. Nothing is sent to Discord");
    assert!(h.query_by_label("Show file names").is_none());
    to_the_end(&mut h);
    shot(&mut h, "off");

    h.get_by_label("Show activity in Discord").click();
    settle(&mut h, 3);
    shot(&mut h, "opening");
    settle(&mut h, 20);
    to_the_end(&mut h);
    labelled(&h, "Connecting");
    shot(&mut h, "connecting");
    let (mut c, hello) = s.welcome();
    assert_eq!(hello["client_id"], APP_ID);
    c.update(LONG).unwrap();
    until(&mut h, Status::Connected);
    labelled(&h, "Connected");
    shot(&mut h, "connected");

    h.get_by_label("Show file names").click();
    settle(&mut h, 20);
    assert!(h.state().settings.discord_names);
    h.key_press(Key::Tab);
    settle(&mut h, 20);
    shot(&mut h, "names");

    h.get_by_label("Show activity in Discord").click();
    settle(&mut h, 20);
    labelled(&h, "Off. Nothing is sent to Discord");
    while let Some((_, v)) = c.frame(LONG) {
        assert!(v["args"]["activity"].is_null(), "{v}");
    }
}

#[test]
fn preferences_when_something_is_wrong() {
    let mut s = Server::new();
    let mut h = app(&s);
    h.state_mut().presence = Presence::at(vec![place()], quick());
    turn_to(&h.ctx, Part::General);
    h.state_mut().dialog = Some(Dialog::Preferences);
    switch_on(&mut h);
    until(&mut h, Status::Missing);
    labelled(&h, "Discord is not running");
    shot(&mut h, "missing");

    h.state_mut().presence = Presence::at(vec![s.path.clone()], quick());
    h.step();
    let mut c = s.client(LONG).unwrap();
    c.frame(LONG).unwrap();
    c.send(2, &json!({ "code": 4000, "message": "Invalid Client ID" }));
    until(&mut h, Status::Refused);
    labelled(&h, "Discord did not accept hexed");
    shot(&mut h, "refused");

    h.state_mut().presence = Presence::at(vec![s.path.clone()], hexed::presence::Timing { answer: ms(50), retry: (LONG, LONG), ..quick() });
    h.step();
    let _c = s.client(LONG).unwrap();
    until(&mut h, Status::Silent);
    labelled(&h, "Discord is not answering");
}

/// The smallest window there is still shows all of it.
#[test]
fn preferences_fit_the_smallest_window() {
    let mut h = blank([760.0, 480.0]);
    turn_to(&h.ctx, Part::General);
    h.state_mut().dialog = Some(Dialog::Preferences);
    switch_on(&mut h);
    until(&mut h, Status::Missing);
    shot(&mut h, "small");
    let last = h.get_by_label("Discord is not running");
    last.scroll_to_me();
    settle(&mut h, 30);
    shot(&mut h, "small-end");
    let r = h.get_by_label("Discord is not running").rect();
    assert!(r.top() > 0.0 && r.bottom() < 480.0, "{r:?}");
}

// ------------------------------------------------------------------ At rest

#[test]
fn draws_nothing_at_rest() {
    let mut s = Server::new();
    let mut h = app(&s);
    // The background of others moves for a while after the last input.
    h.state_mut().settings.theme = "hexed".into();
    h.state_mut().add(Buffer::from_vec((0..=255).collect()));
    switch_on(&mut h);
    let (mut c, _) = s.welcome();
    c.update(LONG).unwrap();
    settle(&mut h, 120);
    let quiet = |h: &mut H| {
        for _ in 0..30 {
            h.step();
            let wait = h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
            assert!(wait >= ms(200), "{wait:?} {:?}", h.ctx.repaint_causes());
        }
    };
    quiet(&mut h);

    // From here on nobody draws, and whatever asks for a frame is counted.
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    h.ctx.set_request_repaint_callback(move |_| _ = n.fetch_add(1, Ordering::SeqCst));
    let path = s.path.clone();
    drop((s, c));
    let is = |h: &H, s| wait(LONG, || (h.state().presence.status() == s).then_some(())).unwrap();
    is(&h, Status::Missing);
    std::thread::sleep(ms(300));
    let mut s = Server::on(path);
    let (mut c, _) = s.welcome();
    c.update(LONG).unwrap();
    is(&h, Status::Connected);
    c.send(3, &json!({}));
    assert_eq!(c.frame(LONG).unwrap().0, 4);
    assert_eq!(c.frame(ms(500)), None);
    assert_eq!(asked.load(Ordering::SeqCst), 0, "asked for a frame with nothing to show");

    // With Preferences open the news is worth one, and then it is quiet again.
    turn_to(&h.ctx, Part::General);
    h.state_mut().dialog = Some(Dialog::Preferences);
    // The card of the running theme moves until nobody has touched anything for a while.
    settle(&mut h, 1400);
    quiet(&mut h);
    asked.store(0, Ordering::SeqCst);
    drop((s, c));
    wait(LONG, || (asked.load(Ordering::SeqCst) > 0).then_some(())).expect("the status on screen is out of date");
    std::thread::sleep(ms(300));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    settle(&mut h, 2);
    labelled(&h, "Discord is not running");
}
