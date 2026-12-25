//! The assistant debugs a real program under the real debugger: every tool that runs, stops, reads and changes
//! it, called by a service of our own.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
mod service;
mod window;
use hexed::{
    ai::{Kind, permit::{Preset, Rules}},
    dbg::Launch,
    re::decompile::{Decompiler, serve},
    ui::assistant::{Config, Fate, Item},
};
use serde_json::{Value, json};
use service::{Say, Service};
use std::sync::LazyLock;
use window::*;

static CRASHES: LazyLock<Vec<common::Fixture>> = LazyLock::new(|| [64, 32].into_iter().filter_map(|b| common::build("crashes", b)).collect());

/// This program as the helper of the decompiler, since hexed itself does not run in tests.
#[test]
fn helper() {
    if std::env::var_os("HEXED_HELPER").is_some() {
        serve();
    }
}

/// The program is open and the assistant may do anything.
fn ready(f: &common::Fixture, says: Vec<Say>, preset: Preset) -> (H, Service) {
    let s = Service::new(says);
    let mut h = blank([1500.0, 940.0]);
    let l = Launch { program: f.path.clone(), windowless: true, ..Default::default() };
    h.state_mut().source.pseudo.decompiler = Arc::new(Decompiler::with(|| {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command.args(["--exact", "helper", "--nocapture"]).env("HEXED_HELPER", "1");
        Ok(command)
    }));
    h.state_mut().settings.launches.insert(f.path.clone(), l);
    h.state_mut().add(Buffer::open(&f.path).unwrap());
    settle(&mut h, 20);
    let one = hexed::ai::Service { name: "Test".into(), kind: Kind::Chat, url: s.url.clone(), model: "test-1".into(), ..Default::default() };
    h.state_mut().assistant.config = Config { services: vec![one], rules: Rules::from(preset), ..Default::default() };
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, Cmd::Assistant);
    h.run_steps(20);
    (h, s)
}

fn send(h: &mut H, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

#[track_caller]
fn until(h: &mut H, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed().as_secs() < 90, "never happened: {what}\n{:#?}", h.state().assistant.items);
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
}

fn shot(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/assistant-{name}.png")).unwrap();
}

/// Has the calls made one after the other, and returns what came of each, with whether it went well.
#[track_caller]
fn calls(f: &common::Fixture, all: Vec<(&'static str, Value)>, name: &str) -> (H, Vec<(String, bool)>) {
    let n = all.len();
    let says = all.into_iter().map(|c| Say::Do("", vec![c])).chain([Say::Text("That is all.")]).collect();
    let (mut h, s) = ready(f, says, Preset::Everything);
    send(&mut h, "Go");
    until(&mut h, "the end", |a| !a.assistant.busy());
    h.run_steps(30);
    shot(&mut h, name);
    let fates = h.state().assistant.items.iter().filter_map(|i| if let Item::Did { fate, .. } = i { Some(*fate == Fate::Done) } else { None });
    let r: Vec<_> = s.results().into_iter().zip(fates).collect();
    for (i, (t, ok)) in r.iter().enumerate() {
        println!("---- {i} {ok}\n{t}");
    }
    assert_eq!(r.len(), n);
    (h, r)
}

#[test]
fn it_finds_why_a_program_crashes() {
    for f in CRASHES.iter() {
        let (ip, sp) = if f.name.contains("32") || std::fs::read(&f.path).is_ok_and(|b| goblin::pe::PE::parse(&b).is_ok_and(|p| !p.is_64)) { ("eip", "esp") } else { ("rip", "rsp") };
        let all = vec![
            ("launch", json!({"stop_at": "entry", "seconds": 60})),
            ("set_breakpoint", json!({"at": "strike"})),
            ("breakpoints", json!({})),
            ("continue", json!({"seconds": 60})),
            ("step", json!({"how": "over", "count": 3})),
            ("decompile", json!({})),
            ("step", json!({"how": "out"})),
            ("registers", json!({})),
            ("stack", json!({"count": 8})),
            ("change_breakpoint", json!({"number": 1, "enabled": false})),
            ("continue", json!({"seconds": 60})),
            ("evaluate", json!({"expression": ip})),
            ("read_memory", json!({"at": sp, "count": 64})),
            ("modules", json!({"filter": "crashes"})),
            ("threads", json!({})),
            ("memory_map", json!({"filter": "stack"})),
            ("log", json!({"count": 20})),
            ("references", json!({"at": "strike"})),
            ("stop_program", json!({})),
        ];
        let (h, r) = calls(f, all, "crash");
        for (i, (t, ok)) in r.iter().enumerate() {
            assert!(ok, "{i}: {t}");
        }
        let has = |i: usize, t: &str| assert!(r[i].0.contains(t), "{i} has no {t}:\n{}", r[i].0);
        has(1, "strike");
        has(3, "strike");
        has(4, "3 of 3 steps");
        has(5, "strike");
        // For x64 `turn` jumps to `strike`, which then returns to whoever called `turn`.
        let caller = if ip == "rip" { "main" } else { "turn" };
        has(6, caller);
        has(7, if ip == "rip" { "rax" } else { "eax" });
        has(8, caller);
        has(10, "strike");
        assert!(r[10].0.to_lowercase().contains("access") || r[10].0.to_lowercase().contains("read"), "{}", r[10].0);
        has(17, "turn");
        assert!(h.state().debug.view().is_none_or(|v| !v.alive()));
    }
}

#[test]
fn it_changes_a_running_program() {
    let f = &CRASHES[0];
    let all = vec![
        ("set_breakpoint", json!({"at": "strike", "condition": "rcx != 0"})),
        ("launch", json!({"stop_at": "never", "seconds": 60})),
        // Player.strength, after a name of 16 bytes and the health.
        ("read_memory", json!({"at": "rcx", "count": 24})),
        ("write_memory", json!({"at": "rcx+14", "bytes": "09 00 00 00"})),
        ("evaluate", json!({"expression": "dword [rcx+14]"})),
        ("set_register", json!({"register": "rax", "value": "1234"})),
        ("evaluate", json!({"expression": "rax"})),
        ("set_breakpoint", json!({"at": "rcx+10", "kind": "write", "size": 4})),
        ("continue", json!({"seconds": 60})),
        ("remove_breakpoint", json!({"number": 2})),
        ("run_to", json!({"at": "turn"})),
        ("run_until", json!({"expression": "rax == 0"})),
        ("run_to_own_code", json!({})),
        ("set_register", json!({"register": "rax", "value": "11223344556677889900"})),
        ("restart", json!({"seconds": 60})),
        ("skip_instruction", json!({})),
        ("go_on_from", json!({"at": "strike"})),
        ("detach", json!({})),
    ];
    let (_h, r) = calls(f, all, "changes");
    let ok: Vec<bool> = r.iter().map(|r| r.1).collect();
    let has = |i: usize, t: &str| assert!(r[i].0.contains(t), "{i} has no {t}:\n{}", r[i].0);
    has(2, "Alice");
    has(4, "9");
    has(6, "1234");
    has(8, "turn");
    has(8, "→");
    assert!(!r[10].0.contains("→"), "that was the stop before");
    has(12, "your own code already");
    assert!(ok[..11].iter().all(|o| *o) && !ok[12] && !ok[13] && ok[14..].iter().all(|o| *o), "{ok:?}");
}

#[test]
fn the_question_names_what_will_happen() {
    let f = &CRASHES[0];
    let says = vec![
        Say::Do("I will start it and stop where it strikes.", vec![("set_breakpoint", json!({"at": "strike", "why": "The crash is probably in here"})), ("launch", json!({"stop_at": "never", "why": "To see it happen"}))]),
        Say::Do("The weapon is about to be used. A different health would tell us whether `turn` reads it.", vec![("write_memory", json!({"at": "rcx+10", "bytes": "FF 00 00 00", "why": "To see whether health matters here"}))]),
        Say::Text("### The weapon is missing\n\nIn round **3** `turn` calls `put_down`, which sets `weapon` to zero. `strike` then reads `weapon->damage` without a check:\n\n```c\nWeapon* w = p->weapon;   // 0\nreturn p->strength * *w->damage;\n```\n\n- The read is at `strike+4`\n- Player is `Alice`, with 255 health now\n\nA check for a missing weapon before `strike` would fix it."),
    ];
    let (mut h, s) = ready(f, says, Preset::AskFirst);
    let yes = |h: &mut H, name: &str| {
        until(h, "a question", |a| a.assistant.question().is_some());
        h.run_steps(40);
        shot(h, name);
        h.get_by_label("Allow").click();
        h.run_steps(5);
    };
    send(&mut h, "Why does this crash after a few rounds?");
    yes(&mut h, "asks-breakpoint");
    yes(&mut h, "asks-launch");
    until(&mut h, "a question", |a| a.assistant.question().is_some());
    let title = h.state().assistant.question().unwrap().title().to_string();
    assert!(title.starts_with("Write 4 bytes at"), "{title}");
    yes(&mut h, "asks-memory");
    until(&mut h, "the end", |a| !a.assistant.busy());
    h.run_steps(60);
    shot(&mut h, "debugged");
    assert_eq!(s.results().len(), 3);
}

/// With the Claude Code of this computer and the account it is signed in to, so only when asked for:
/// `cargo test --test assistant claude_code -- --ignored --nocapture`.
#[test]
#[ignore = "needs Claude Code and uses the account it is signed in to"]
fn claude_code_debugs_too() {
    let (mut h, _s) = ready(&CRASHES[0], vec![], Preset::AskFirst);
    h.state_mut().assistant.config.services = vec![hexed::ai::Service { name: "Claude Code".into(), kind: Kind::Claude, model: "haiku".into(), ..Default::default() }];
    let end = |h: &mut H, yes: &dyn Fn(&str) -> bool| {
        let start = Instant::now();
        while h.state().assistant.busy() {
            assert!(start.elapsed().as_secs() < 80, "{:#?}", h.state().assistant.items);
            std::thread::sleep(Duration::from_millis(10));
            h.step();
            if let Some(q) = h.state().assistant.question().map(|q| q.title().to_string()) {
                h.run_steps(40);
                println!("-- asks: {q}");
                shot(h, "claude-asks");
                h.get_by_label(if yes(&q) { "Allow" } else { "Deny" }).click();
                h.run_steps(5);
            }
        }
        h.run_steps(60);
        for i in &h.state().assistant.items {
            println!("{i:?}");
        }
        println!("== {:?}", h.state().assistant.used);
    };
    send(&mut h, "Set a breakpoint at `strike`, launch the program without stopping before it, and tell me the text that rcx points to. Use as few calls as you can.");
    end(&mut h, &|_| true);
    shot(&mut h, "claude");
    let said = |h: &H| h.state().assistant.items.iter().rev().find_map(|i| if let Item::Said(t) = i { Some(t.clone()) } else { None }).unwrap_or_default();
    assert!(said(&h).contains("Alice"), "{}", said(&h));
    // It goes on with the same conversation, and a no is a no.
    send(&mut h, "Set rax to 1. Afterwards tell me again the text you found before, without looking it up, and whether rax was changed.");
    end(&mut h, &|_| false);
    assert!(said(&h).contains("Alice"), "{}", said(&h));
    let last = h.state().assistant.items.iter().rev().find_map(|i| if let Item::Did { fate, .. } = i { Some(*fate) } else { None });
    assert_eq!(last, Some(Fate::Refused));
}
