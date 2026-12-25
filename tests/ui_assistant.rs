//! The assistant in the real window: a service of our own, a made-up program or none, and every way to say
//! yes and no. PNGs go to `shots/assistant-*.png`.
mod service;
mod window;
use hexed::{
    ai::{Kind, permit::{Preset, Rule, Rules}, tools},
    ui::assistant::{Config, Fate, Item, composer_id},
};
use serde_json::{Value, json};
use service::{Say, Service};
use window::*;

const CTRL: Modifiers = Modifiers { ctrl: true, ..Modifiers::COMMAND };

fn shot(h: &mut H, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    let mut image = h.render().expect("render");
    image.pixels_mut().for_each(|p| p.0[3] = 255);
    image.save(format!("shots/assistant-{name}.png")).unwrap();
}

/// This test program is open, and the assistant is ready to be asked.
fn ready(says: Vec<Say>, preset: Preset) -> (H, Service) {
    let s = Service::new(says);
    let mut h = app(Panel::Structure, own());
    let one = hexed::ai::Service { name: "Test".into(), kind: Kind::Chat, url: s.url.clone(), model: "test-1".into(), ..Default::default() };
    h.state_mut().assistant.config = Config { services: vec![one], rules: Rules::from(preset), ..Default::default() };
    run(&mut h, Cmd::Assistant);
    (h, s)
}

fn run(h: &mut H, cmd: Cmd) {
    let ctx = h.ctx.clone();
    h.state_mut().run(&ctx, cmd);
    h.run_steps(20);
}

fn write(h: &mut H, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_steps(2);
}

fn send(h: &mut H, text: &str) {
    write(h, text);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

#[track_caller]
fn until(h: &mut H, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed().as_secs() < 30, "never happened: {what}\n{:#?}\n{:?} {}", h.state().assistant.items, h.state().assistant.draft, h.ctx.memory(|m| m.has_focus(composer_id())));
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
}
#[track_caller]
fn asks(h: &mut H) -> String {
    until(h, "a question", |a| a.assistant.question().is_some());
    // The bubble has come up, and nobody answers before reading.
    h.run_steps(40);
    h.state().assistant.question().unwrap().title().to_string()
}
#[track_caller]
fn done(h: &mut H) {
    until(h, "the end", |a| !a.assistant.busy());
    h.run_steps(30);
}

fn fates(h: &H) -> Vec<Fate> {
    h.state().assistant.items.iter().filter_map(|i| if let Item::Did { fate, .. } = i { Some(*fate) } else { None }).collect()
}
fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(30);
}
/// Offset 0x400 and what is there.
fn byte(h: &H, at: u64) -> u8 {
    h.state().docs[0].buffer.view().byte(at).unwrap()
}

#[test]
fn a_question_is_answered_with_what_the_tools_say() {
    let text = "## This is an executable\n\nIt begins with `MZ`, see **0x140001000**:\n\n1. The header at `0x140000000`\n2. Then code\n   - in `.text`\n\n```c\nint main(void) {\n    return 0;\n}\n```\nNothing else *stands out*.";
    let (mut h, s) = ready(vec![Say::Do("Let me look.", vec![("read_memory", json!({"at": "offset:0", "count": 16})), ("file_info", json!({}))]), Say::Text(text)], Preset::AskFirst);
    shot(&mut h, "empty");
    send(&mut h, "What is this?");
    done(&mut h);
    assert_eq!(fates(&h), [Fate::Done, Fate::Done], "{:#?}", h.state().assistant.items);
    let r = s.results();
    assert!(r[0].contains("4D 5A 90 00") && r[1].contains(".text"), "{r:#?}");
    let asked = s.asked.lock().unwrap().clone();
    let first = asked[0]["messages"][1]["content"].as_str().unwrap();
    assert!(first.starts_with("<state>") && first.ends_with("What is this?") && first.contains("ui_assistant"), "{first}");
    assert_eq!(asked[0]["tools"].as_array().unwrap().len(), tools::ALL.len());
    assert!(asked[0]["messages"][0]["content"].as_str().unwrap().contains("hexed"));
    assert_eq!(h.state().assistant.used.input, 2400);
    shot(&mut h, "answer");
    // A call shows what came of it.
    click(&mut h, "Read the headers");
    shot(&mut h, "unfolded");
    let text = r[1].lines().next().unwrap();
    assert!(h.get_all_by_label_contains(text).count() == 1, "{text}");
}

#[test]
fn nothing_is_changed_without_a_yes() {
    let patch = |b: &str| ("patch_file", json!({"at": "offset:0x40", "bytes": b, "why": "to see whether it matters"}));
    let (mut h, s) = ready(vec![Say::Do("", vec![patch("90 90")]), Say::Do("", vec![patch("CC")]), Say::Do("", vec![patch("CC")]), Say::Text("Done.")], Preset::AskFirst);
    let before = [byte(&h, 0x40), byte(&h, 0x41)];
    send(&mut h, "Patch it");
    let title = asks(&mut h);
    assert!(title.starts_with("Change 2 bytes of ui_assistant"), "{title}");
    shot(&mut h, "asks");
    assert_eq!([byte(&h, 0x40), byte(&h, 0x41)], before);
    assert!(h.query_by_label_contains("It says: “to see whether it matters”").is_some());
    assert!(h.ctx.memory(|m| m.has_focus(composer_id())), "a bubble never takes the keyboard");
    click(&mut h, "Deny");
    asks(&mut h);
    assert_eq!([byte(&h, 0x40), byte(&h, 0x41)], before);
    assert!(s.results()[0].contains("said no"));
    // With words for it.
    click(&mut h, "More answers");
    shot(&mut h, "more-answers");
    h.get_by_label("What it should do instead").focus();
    h.run_steps(3);
    write(&mut h, "Try another place");
    h.key_press(Key::Enter);
    h.run_steps(10);
    asks(&mut h);
    assert!(s.results()[1].ends_with("Try another place"), "{:?}", s.results());
    click(&mut h, "Allow");
    done(&mut h);
    assert_eq!([byte(&h, 0x40), byte(&h, 0x41)], [0xCC, before[1]]);
    assert_eq!(fates(&h), [Fate::Refused, Fate::Refused, Fate::Done]);
    // And it can be taken back like anything typed.
    run(&mut h, Cmd::Undo);
    assert_eq!(byte(&h, 0x40), before[0]);
}

/// Types that stand on those of Windows or a PDB are read once these are there.
#[test]
fn types_wait_for_those_they_stand_on() {
    let types = json!({"source": "struct Node {\n    LIST_ENTRY links;\n    int id;\n};"});
    let (mut h, s) = ready(vec![Say::Do("", vec![("declare_types", types)]), Say::Text("Done.")], Preset::AskFirst);
    send(&mut h, "Declare it");
    asks(&mut h);
    // As if the names and types of the file were still being gathered for the first time.
    let ctx = h.ctx.clone();
    let d = doc_mut(&mut h);
    (d.know, d.revision) = (Arc::default(), d.revision + 1);
    d.learn(&ctx);
    assert!(d.describing() && d.know.types.libs.is_empty());
    h.state_mut().run(&ctx, Cmd::AllowOnce);
    done(&mut h);
    assert!(s.results()[0].starts_with("Declared"), "{:?}", s.results());
    assert_eq!(doc(&h).know.types.get("Node").map(|d| d.size), Some(24));
}

#[test]
fn a_yes_lasts_as_long_as_it_says() {
    let mark = |n: u64| ("bookmark", json!({"at": format!("offset:{n:#x}"), "name": "here"}));
    let says = vec![Say::Do("", vec![mark(1), mark(2)]), Say::Text("Done."), Say::Do("", vec![mark(3)]), Say::Text("Again."), Say::Do("", vec![mark(4)]), Say::Text("Third.")];
    let (mut h, _s) = ready(says, Preset::AskFirst);
    send(&mut h, "Mark it");
    asks(&mut h);
    click(&mut h, "More answers");
    click(&mut h, "Allow in this chat: set a bookmark");
    done(&mut h);
    send(&mut h, "Again");
    done(&mut h);
    assert_eq!((fates(&h), h.state().docs[0].bookmarks.len()), (vec![Fate::Done; 3], 3));
    assert_eq!(h.state().assistant.config.rules, Rules::default());
    // Another conversation asks again, and always is for good.
    click(&mut h, "New conversation");
    assert!(h.state().assistant.items.is_empty());
    send(&mut h, "Mark it");
    asks(&mut h);
    click(&mut h, "More answers");
    click(&mut h, "Always allow: all names and notes");
    done(&mut h);
    let kept = Config::load(&h.state().settings.assistant);
    assert_eq!(kept.rules.of(tools::find("rename").unwrap()), Rule::Allow);
    assert_eq!(kept.rules.of(tools::find("patch_file").unwrap()), Rule::Ask);
}

#[test]
fn nobody_agrees_by_accident() {
    let patch = |b: &str| ("patch_file", json!({"at": "offset:0x40", "bytes": b}));
    let (mut h, _s) = ready(vec![Say::Do("", vec![patch("11"), patch("22")]), Say::Text("Done.")], Preset::AskFirst);
    let before = byte(&h, 0x40);
    send(&mut h, "Patch it");
    until(&mut h, "a question", |a| a.assistant.question().is_some());
    // The keys were on their way before the question came up.
    let yes = |h: &mut H| h.key_press_modifiers(CTRL | Modifiers::SHIFT, Key::Y);
    yes(&mut h);
    h.run_steps(8);
    assert!(h.state().assistant.question().is_some() && byte(&h, 0x40) == before);
    h.run_steps(40);
    // Held down it answers one question and not those behind it.
    h.key_down_modifiers(CTRL | Modifiers::SHIFT, Key::Y);
    h.run_steps(60);
    assert_eq!((byte(&h, 0x40), h.state().assistant.question().is_some()), (0x11, true));
    h.key_up_modifiers(CTRL | Modifiers::SHIFT, Key::Y);
    h.run_steps(40);
    h.key_press_modifiers(CTRL | Modifiers::SHIFT, Key::N);
    done(&mut h);
    assert_eq!((byte(&h, 0x40), fates(&h)), (0x11, vec![Fate::Done, Fate::Refused]));
}

#[test]
fn what_is_switched_off_stays_off() {
    let (mut h, s) = ready(vec![Say::Do("", vec![("patch_file", json!({"at": "offset:0", "bytes": "00"})), ("fly", json!({})), ("read_memory", json!({"count": "many"})), ("go_to", json!({"at": "no_such_name"}))]), Say::Text("I see.")], Preset::LookOnly);
    send(&mut h, "Patch it");
    done(&mut h);
    assert_eq!((byte(&h, 0), fates(&h)), (b'M', vec![Fate::Refused, Fate::Failed, Fate::Failed, Fate::Failed]));
    let offered: Vec<Value> = s.asked.lock().unwrap()[0]["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].clone()).collect();
    assert!(offered.contains(&json!("disassemble")) && !offered.contains(&json!("patch_file")) && !offered.contains(&json!("launch")));
    shot(&mut h, "switched-off");
}

#[test]
fn it_can_be_stopped_at_any_moment() {
    // While it speaks, and while it asks.
    let (mut h, s) = ready(vec![Say::Hang("I am still"), Say::Do("", vec![("patch_file", json!({"at": "offset:0", "bytes": "00"}))]), Say::Text("Fine.")], Preset::AskFirst);
    send(&mut h, "One");
    until(&mut h, "words", |a| a.assistant.items.iter().any(|i| matches!(i, Item::Said(t) if t.contains("still"))));
    click(&mut h, "Stop the assistant");
    assert!(!h.state().assistant.busy());
    send(&mut h, "Two");
    asks(&mut h);
    write(&mut h, "Three");
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert_eq!(h.state().assistant.next.as_deref(), Some("Three"));
    click(&mut h, "Stop the assistant");
    assert!(h.state().assistant.question().is_none() && fates(&h) == [Fate::Stopped]);
    // What was to come next is back where it was typed.
    assert_eq!(h.state().assistant.draft, "Three");
    h.get_by_label("Send").click();
    until(&mut h, "the third request", |_| s.count() == 3);
    done(&mut h);
    let last = s.asked.lock().unwrap().last().unwrap()["messages"].clone();
    let last = last.as_array().unwrap();
    assert!(last.iter().any(|m| m["role"] == "assistant" && m["content"].as_str().is_some_and(|t| t.contains("I am still"))), "{last:#?}");
    // It is told that nothing came of the call.
    assert!(last.iter().any(|m| m["role"] == "tool" && m["content"].as_str().is_some_and(|t| t.contains("stopped this"))), "{last:#?}");
    assert_eq!(byte(&h, 0), b'M');
}

#[test]
fn a_service_that_fails_says_why() {
    let (mut h, _s) = ready(vec![Say::Fail(401, "Incorrect API key provided"), Say::Text("Now it works.")], Preset::AskFirst);
    send(&mut h, "Hello");
    done(&mut h);
    assert!(h.state().assistant.items.iter().any(|i| matches!(i, Item::Note { text, error: true } if text.contains("Incorrect API key"))), "{:#?}", h.state().assistant.items);
    shot(&mut h, "failed");
    send(&mut h, "Hello again");
    done(&mut h);
    assert!(matches!(h.state().assistant.items.last(), Some(Item::Said(t)) if t.contains("works")));
}

#[test]
fn it_ends_after_so_many_calls() {
    let look = || Say::Do("", vec![("evaluate", json!({"expression": "1+1"}))]);
    let (mut h, s) = ready(vec![look(), look(), look(), Say::Text("Enough.")], Preset::Everything);
    h.state_mut().assistant.config.limit = 2;
    send(&mut h, "Count");
    done(&mut h);
    assert_eq!(fates(&h), [Fate::Done, Fate::Done, Fate::Refused]);
    assert!(s.results()[2].contains("limit of 2"));
}

#[test]
fn it_cannot_go_on_for_ever() {
    let says = (0..30).map(|_| Say::Do("", vec![("evaluate", json!({"expression": "1+1"}))])).collect();
    let (mut h, s) = ready(says, Preset::Everything);
    h.state_mut().assistant.config.limit = 2;
    send(&mut h, "Count");
    done(&mut h);
    h.run_steps(30);
    // Two that may be, one that is told so, and two more chances to say something.
    assert_eq!(s.count(), 5, "every request costs the user");
    assert!(matches!(h.state().assistant.items.last(), Some(Item::Note { error: true, .. })));
}

#[test]
fn what_was_done_before_a_stop_is_known() {
    let patch = |at: &str| ("patch_file", json!({"at": at, "bytes": "11"}));
    let (mut h, s) = ready(vec![Say::Do("", vec![patch("offset:40"), patch("offset:41")]), Say::Text("Fine.")], Preset::AskFirst);
    send(&mut h, "Patch it");
    asks(&mut h);
    click(&mut h, "Allow");
    asks(&mut h);
    click(&mut h, "Stop the assistant");
    assert_eq!((byte(&h, 0x40), byte(&h, 0x41)), (0x11, 0x1F));
    send(&mut h, "Go on");
    until(&mut h, "the next request", |_| s.count() == 2);
    let r = s.results();
    assert!(r.len() == 2 && r[0].starts_with("Changed") && r[1].contains("before it was carried out"), "{r:#?}");
}

#[test]
fn nothing_strange_gets_through() {
    let far = json!({"skip": u64::MAX});
    let says = vec![
        Say::Do("", vec![("symbols", far.clone()), ("strings", far), ("search", json!({"pattern": "4D 5A", "skip": u64::MAX}))]),
        Say::Do("", vec![("set_breakpoint", json!({"at": "0x140001000", "condition": "rcx == 5"})), ("set_breakpoint", json!({"at": "0x140001000"})), ("set_breakpoint", json!({"at": "0x140001000", "condition": "rcx == 5"}))]),
        Say::Text("Done."),
    ];
    let (mut h, s) = ready(says, Preset::Everything);
    send(&mut h, "Go");
    done(&mut h);
    let r = s.results();
    assert!(r[3].starts_with("Set:") && r[4].contains("another breakpoint") && r[4].contains("rcx == 5") && r[5].contains("already"), "{r:#?}");
    assert_eq!(h.state().debug.breakpoints.len(), 1);
    // An argument far to the right is seen as well.
    let (mut h, _s) = ready(vec![Say::Do("", vec![("launch", json!({"arguments": format!("--help{}--real", " ".repeat(400))}))])], Preset::AskFirst);
    send(&mut h, "Run it");
    asks(&mut h);
    assert!(h.query_all_by_label_contains("--help (400 spaces) --real").next().is_some());
    shot(&mut h, "asks-hidden");
}

#[test]
fn everything_can_be_set_up_by_hand() {
    let mut h = app(Panel::Structure, own());
    run(&mut h, Cmd::Assistant);
    shot(&mut h, "before");
    click(&mut h, "Set up a service");
    shot(&mut h, "setup-none");
    click(&mut h, "OpenRouter");
    shot(&mut h, "setup-service");
    click(&mut h, "What it may do");
    shot(&mut h, "setup-rules");
    click(&mut h, "Debug freely");
    click(&mut h, "Never: Breakpoints");
    click(&mut h, "Run and step");
    shot(&mut h, "setup-tools");
    click(&mut h, "Ask: continue the program");
    h.key_press(Key::Escape);
    h.run_steps(30);
    assert!(h.state().assistant.setup.is_none());
    let kept = Config::load(&h.state().settings.assistant);
    assert_eq!(kept, h.state().assistant.config);
    assert_eq!((kept.services.len(), kept.rules.of(tools::find("set_breakpoint").unwrap()), kept.rules.of(tools::find("continue").unwrap()), kept.rules.of(tools::find("step").unwrap())), (1, Rule::Never, Rule::Ask, Rule::Allow));
    // What cannot be read loses nothing else.
    let odd = Config::load(r#"{"services": [{"name": "A"}, 7, {"name": "B", "kind": "Telepathy"}], "pick": 9, "limit": 0}"#);
    assert_eq!((odd.services.len(), odd.pick, odd.limit, odd.rules), (1, 0, 1, Rules::default()));
    assert_eq!(Config::load("nonsense"), Config::default());
}

#[test]
fn the_question_is_in_the_corner_without_the_pane() {
    let (mut h, _s) = ready(vec![Say::Do("", vec![("patch_file", json!({"at": "offset:0x40", "assembly": "xor eax, eax; ret"}))]), Say::Text("Done.")], Preset::AskFirst);
    send(&mut h, "Patch it");
    h.state_mut().panes.edit(|l| {
        l.close(View::Assistant.id());
        true
    });
    asks(&mut h);
    let r = h.get_by_label("Allow").rect();
    assert!(r.left() > 900.0 && r.top() > 600.0, "{r}");
    shot(&mut h, "corner");
    click(&mut h, "Allow");
    done(&mut h);
    assert_eq!([byte(&h, 0x40), byte(&h, 0x41), byte(&h, 0x42)], [0x31, 0xC0, 0xC3]);
}

#[test]
fn it_explains_what_is_at_the_cursor() {
    let (mut h, s) = ready(vec![Say::Text("A header.")], Preset::AskFirst);
    go(&mut h, 0..64);
    run(&mut h, Cmd::Explain);
    done(&mut h);
    let asked = s.asked.lock().unwrap()[0]["messages"][1]["content"].as_str().unwrap().to_string();
    assert!(asked.contains("Explain the 0x40 selected bytes") && asked.contains("4D 5A"), "{asked}");
}
