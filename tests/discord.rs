//! The connection to Discord, against a stand-in that behaves well, badly or not at all.
use hexed::presence::{Activity, Presence, Status, Timing};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

mod fake_discord;
use fake_discord::*;

fn doing(details: &str) -> Option<(String, Activity)> {
    Some((ID.into(), Activity { details: details.into(), state: "Testing".into() }))
}

fn show(p: &mut Presence, details: &str) {
    p.update(doing(details), || {});
}

fn until(p: &Presence, s: Status) {
    wait(LONG, || (p.status() == s).then_some(())).unwrap_or_else(|| panic!("{:?} instead of {s:?}", p.status()));
}

/// Connected, with `first` on display.
fn connected(first: &str) -> (Presence, Server, Client) {
    let mut s = Server::new();
    let mut p = Presence::at(vec![s.path.clone()], quick());
    show(&mut p, first);
    let (mut c, _) = s.welcome();
    assert_eq!(c.update(LONG).unwrap()["details"], first);
    until(&p, Status::Connected);
    (p, s, c)
}

#[test]
fn handshake_then_activity() {
    let mut s = Server::new();
    let before = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let mut p = Presence::at(vec![s.path.clone()], quick());
    assert_eq!(p.status(), Status::Off);
    assert!(s.client(ms(150)).is_none(), "connected before being asked to");
    show(&mut p, "Reversing");
    let (mut c, hello) = s.welcome();
    assert_eq!(hello, json!({ "v": 1, "client_id": ID }));
    let a = c.update(LONG).unwrap();
    let start = a["timestamps"]["start"].as_u64().unwrap();
    assert!((before..before + 5).contains(&start));
    assert_eq!(a, json!({ "details": "Reversing", "state": "Testing", "instance": false, "timestamps": { "start": start } }));
    // The clock on the profile goes on through changes.
    show(&mut p, "Debugging");
    let b = c.update(LONG).unwrap();
    assert_eq!((&b["details"], &b["timestamps"]["start"]), (&json!("Debugging"), &json!(start)));
}

#[test]
fn only_changes_are_sent() {
    let (mut p, _s, mut c) = connected("one");
    show(&mut p, "one");
    assert_eq!(c.frame(ms(400)), None);
    // There and back again before anything was sent is no change either.
    show(&mut p, "two");
    show(&mut p, "one");
    assert_eq!(c.frame(ms(400)), None);
}

#[test]
fn rapid_changes_are_collected_and_the_latest_wins() {
    let (mut p, _s, mut c) = connected("start");
    let begin = Instant::now();
    let mut last = 0;
    let mut got: Vec<(Instant, String)> = vec![];
    while begin.elapsed() < ms(1000) {
        last += 1;
        show(&mut p, &format!("change {last}"));
        if let Some(a) = c.update(ms(1)) {
            got.push((Instant::now(), a["details"].as_str().unwrap().into()));
        }
    }
    while got.last().is_none_or(|g| g.1 != format!("change {last}")) {
        got.push((Instant::now(), c.update(LONG).expect("the last change was never sent")["details"].as_str().unwrap().into()));
    }
    assert!(last > 50, "{last} changes are not many");
    // Steady change must not keep updates from going out, nor let too many through.
    let most = got.last().unwrap().0.duration_since(begin).as_millis() as usize / 150 + 1;
    assert!((2..=most).contains(&got.len()), "{} updates, at most {most} expected", got.len());
    assert_eq!(c.frame(ms(300)), None);
}

#[test]
fn discord_can_be_started_later() {
    let path = place();
    let mut p = Presence::at(vec![path.clone()], quick());
    show(&mut p, "one");
    until(&p, Status::Missing);
    std::thread::sleep(ms(200));
    show(&mut p, "two");
    let mut s = Server::on(path);
    let (mut c, _) = s.welcome();
    assert_eq!(c.update(LONG).unwrap()["details"], "two");
    until(&p, Status::Connected);
}

#[test]
fn discord_can_be_restarted() {
    let (mut p, s, c) = connected("one");
    let path = s.path.clone();
    drop((s, c));
    until(&p, Status::Missing);
    let mut s = Server::on(path);
    let (mut c, _) = s.welcome();
    assert_eq!(c.update(LONG).unwrap()["details"], "one");
    until(&p, Status::Connected);
    // The same when it says goodbye first.
    c.send(2, &json!({ "code": 1000, "message": "" }));
    until(&p, Status::Missing);
    let (mut c, _) = s.welcome();
    show(&mut p, "two");
    // The old one may be sent first, if the change came just too late.
    let first = c.update(LONG).unwrap();
    assert!(first["details"] == "two" || c.update(LONG).unwrap()["details"] == "two");
}

#[test]
fn another_place_is_tried() {
    let mut s = Server::new();
    let mut p = Presence::at(vec![place(), place(), s.path.clone()], quick());
    show(&mut p, "one");
    let (mut c, _) = s.welcome();
    assert!(c.update(LONG).is_some());
}

/// Something else may have taken the first name.
#[test]
fn a_silent_first_place_does_not_block_the_next() {
    let (mut hung, mut s) = (Server::new(), Server::new());
    let mut p = Presence::at(vec![hung.path.clone(), s.path.clone()], Timing { answer: ms(1000), ..quick() });
    show(&mut p, "one");
    let _c = hung.client(LONG).unwrap();
    let (mut c, _) = s.welcome();
    assert!(c.update(LONG).is_some());
    until(&p, Status::Connected);
}

#[test]
fn a_hung_discord_is_given_up_and_tried_again() {
    let mut s = Server::new();
    // It shows as silent only until the next attempt, which a busy machine must not miss.
    let mut p = Presence::at(vec![s.path.clone()], Timing { answer: ms(1000), retry: (ms(1000), ms(1000)), ..quick() });
    show(&mut p, "one");
    // Never answers the handshake.
    let mut c = s.client(LONG).unwrap();
    assert!(c.frame(LONG).is_some());
    until(&p, Status::Silent);
    assert!(c.leaves(LONG));
    // Answers that, but not the update.
    let (mut c, _) = s.welcome();
    until(&p, Status::Connected);
    assert!(c.frame(LONG).is_some());
    until(&p, Status::Silent);
    assert!(c.leaves(LONG));
    let (mut c, _) = s.welcome();
    assert!(c.update(LONG).is_some());
    until(&p, Status::Connected);
}

/// A full pipe makes writing wait too. The UI must not notice, and neither must leaving.
#[test]
fn one_that_does_not_even_read_holds_nothing_up() {
    let mut s = Server::new();
    let mut p = Presence::at(vec![s.path.clone()], Timing { answer: Duration::from_secs(30), ..quick() });
    let long = "x".repeat(400);
    show(&mut p, &long);
    let (_c, _) = s.welcome();
    until(&p, Status::Connected);
    std::thread::sleep(ms(300));
    let t = Instant::now();
    for i in 0..1000 {
        show(&mut p, &format!("{long}{i}"));
    }
    assert!(t.elapsed() < ms(200), "{:?}", t.elapsed());
    let t = Instant::now();
    drop(p);
    assert!(t.elapsed() < ms(600), "{:?}", t.elapsed());
}

#[test]
fn a_wrong_id_is_reported_and_not_tried_again() {
    let replies = [
        (2, json!({ "code": 4000, "message": "Invalid Client ID" })),
        (1, json!({ "cmd": "DISPATCH", "evt": "ERROR", "data": { "code": 4007, "message": "Invalid Client ID" } })),
    ];
    for (op, reply) in replies {
        let mut s = Server::new();
        let mut p = Presence::at(vec![s.path.clone()], quick());
        show(&mut p, "one");
        let mut c = s.client(LONG).unwrap();
        c.frame(LONG).unwrap();
        c.send(op, &reply);
        until(&p, Status::Refused);
        assert!(c.leaves(LONG));
        show(&mut p, "two");
        assert!(s.client(ms(400)).is_none(), "tried the same ID again");
        assert_eq!(p.status(), Status::Refused);
        // Another ID is worth a try.
        p.update(Some(("876543210987654321".into(), Activity { details: "ab".into(), state: String::new() })), || {});
        let (mut c, hello) = s.welcome();
        assert_eq!(hello["client_id"], "876543210987654321");
        assert_eq!(c.update(LONG).unwrap()["details"], "ab");
        until(&p, Status::Connected);
    }
}

#[test]
fn an_id_being_typed_is_not_tried_digit_by_digit() {
    let mut s = Server::new();
    let mut p = Presence::at(vec![s.path.clone()], Timing { settle: ms(300), ..quick() });
    for n in 17..=18 {
        p.update(Some((ID[..n].into(), Activity::default())), || {});
        std::thread::sleep(ms(30));
    }
    assert_eq!(s.welcome().1["client_id"], ID);
}

#[test]
fn switching_off_clears_and_disconnects() {
    let (mut p, mut s, mut c) = connected("one");
    p.update(None, || {});
    until(&p, Status::Off);
    assert_eq!(c.update(LONG), Some(Value::Null));
    assert_eq!(c.frame(LONG).unwrap().0, 2);
    assert!(c.leaves(LONG));
    assert!(s.client(ms(300)).is_none(), "came back while switched off");
    show(&mut p, "two");
    let (mut c, _) = s.welcome();
    assert_eq!(c.update(LONG).unwrap()["details"], "two");
}

#[test]
fn leaving_clears_and_is_prompt() {
    let (p, _s, mut c) = connected("one");
    let t = Instant::now();
    drop(p);
    assert!(t.elapsed() < ms(400), "{:?}", t.elapsed());
    assert_eq!(c.update(LONG), Some(Value::Null));
    assert_eq!(c.frame(LONG).unwrap().0, 2);
    assert!(c.leaves(LONG));

    // Also between two attempts to connect.
    let mut p = Presence::at(vec![place()], Timing::default());
    show(&mut p, "one");
    until(&p, Status::Missing);
    let t = Instant::now();
    drop(p);
    assert!(t.elapsed() < ms(200), "{:?}", t.elapsed());
}

#[test]
fn pings_are_answered() {
    let (_p, _s, mut c) = connected("one");
    c.send(3, &json!({ "seq": 5 }));
    assert_eq!(c.frame(LONG), Some((4, json!({ "seq": 5 }))));
}

#[test]
fn a_refused_update_does_not_end_the_connection() {
    let (mut p, _s, mut c) = connected("one");
    show(&mut p, "two");
    let (_, v) = c.frame(LONG).unwrap();
    c.send(1, &json!({ "cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": v["nonce"], "data": { "code": 4000, "message": "no" } }));
    assert_eq!(c.frame(ms(400)), None);
    show(&mut p, "three");
    assert_eq!(c.update(LONG).unwrap()["details"], "three");
    assert_eq!(p.status(), Status::Connected);
}

#[test]
fn nonsense_ends_the_connection_quietly() {
    let word = |n: u32| n.to_le_bytes();
    let bad: [Vec<u8>; 5] = [
        [word(1), word(u32::MAX)].concat(),
        [word(77), word(2)].concat(),
        [&word(1)[..], &word(3), b"{{{"].concat(),
        [&word(1)[..], &word(4), &[0xFF; 4]].concat(),
        // Deep enough to overflow the stack of a careless parser.
        [&word(1)[..], &word(60_000), &[b'['; 60_000]].concat(),
    ];
    for raw in bad {
        let (p, mut s, mut c) = connected("one");
        c.send_raw(&raw);
        assert!(c.leaves(LONG), "{:?}", &raw[..8]);
        let (mut c, _) = s.welcome();
        assert!(c.update(LONG).is_some());
        until(&p, Status::Connected);
    }
}

#[test]
fn a_flood_ends_the_connection() {
    let (_p, _s, mut c) = connected("one");
    for _ in 0..200 {
        c.send(1, &json!({ "evt": "NOISE" }));
    }
    assert!(c.leaves(LONG));
}

#[test]
fn an_answer_in_pieces_is_put_together() {
    let mut s = Server::new();
    let mut p = Presence::at(vec![s.path.clone()], quick());
    show(&mut p, "one");
    let mut c = s.client(LONG).unwrap();
    c.frame(LONG).unwrap();
    let ready = br#"{"evt":"READY"}"#;
    for b in [&1u32.to_le_bytes()[..], &(ready.len() as u32).to_le_bytes(), ready].concat() {
        c.send_raw(&[b]);
        std::thread::sleep(ms(1));
    }
    assert!(c.update(LONG).is_some());
}

/// With nobody looking at the status, nothing may cause a frame.
#[test]
fn wakes_only_while_watched() {
    let mut s = Server::new();
    let path = s.path.clone();
    let mut p = Presence::at(vec![path.clone()], quick());
    let wakes = Arc::new(AtomicUsize::new(0));
    let n = wakes.clone();
    p.update(doing("one"), move || _ = n.fetch_add(1, Ordering::SeqCst));
    let (mut c, _) = s.welcome();
    c.update(LONG).unwrap();
    until(&p, Status::Connected);
    drop((s, c));
    until(&p, Status::Missing);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    assert!(p.watch(true) && !p.watch(true));
    // Trying again and failing again is no news.
    std::thread::sleep(ms(300));
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    let mut s = Server::on(path);
    let _c = s.welcome();
    wait(LONG, || (wakes.load(Ordering::SeqCst) == 1).then_some(())).unwrap();
    assert_eq!(p.status(), Status::Connected);
}

#[test]
fn attempts_become_rarer() {
    let mut s = Server::new();
    let mut p = Presence::at(vec![s.path.clone()], Timing { retry: (ms(100), ms(100_000)), ..quick() });
    show(&mut p, "one");
    let mut count = 0;
    let end = Instant::now() + ms(1000);
    while Instant::now() < end {
        // Accept and hang up: 100, 200, 400 and 800 ms apart.
        count += s.client(ms(20)).is_some() as u32;
    }
    assert!((2..=5).contains(&count), "{count} attempts in a second");
}

/// The real Discord may be running on the computer that runs the tests. Only the program itself
/// may ask for it, and no test runs that.
#[test]
fn only_main_reaches_for_the_real_one() {
    fn look(dir: &std::path::Path, found: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if e.is_dir() {
                look(&e, found);
            } else if e.extension().is_some_and(|x| x == "rs") && std::fs::read_to_string(&e).unwrap().contains(concat!("Presence::", "discord(")) {
                found.push(e.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    let mut found = vec![];
    for dir in ["src", "tests", "examples"] {
        look(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), &mut found);
    }
    assert_eq!(found, ["main.rs"]);
}
