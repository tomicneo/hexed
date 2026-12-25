//! The limits of watching pages, which take too long to reach for a program.
use super::*;
use crate::dbg::{Command as Do, Then, backend::Message};
use common::*;
use std::sync::mpsc;

#[path = "../../../tests/common/mod.rs"]
mod common;

fn with<T: Send + 'static>(r: &Run, f: impl FnOnce(&mut Engine) -> T + Send + 'static) -> T {
    let (answer, there) = mpsc::channel();
    let _ = r.session.commands.send(Message::With(Box::new(move |e| {
        let _ = answer.send(f(e));
    })));
    there.recv_timeout(LIMIT).expect("the debug loop answers")
}

/// Nothing new comes: after a minute it says so, and the program has its pages back.
#[test]
fn the_search_for_new_code_ends() {
    both(|f| {
        let r = Run::new(f, "wait", vec![]);
        r.wait_for_flag(f, "ready");
        r.next(Do::Pause);
        r.session.send(Do::RunToNew);
        let (hunting, covered) = with(&r, |e| (e.pages.hunting(), e.pages.hunt.as_ref().map_or(0, |h| h.pages.len())));
        assert!(hunting && covered > 0, "{}: {covered}", f.name);
        with(&r, |e| e.pages.hunt.as_mut().unwrap().since = Instant::now().checked_sub(PATIENCE).unwrap());
        let start = Instant::now();
        while with(&r, |e| e.pages.hunting()) {
            assert!(start.elapsed() < LIMIT);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(r.log().iter().any(|l| l.contains("No new code has run for 60 seconds")), "{:#?}", r.log());
        let left = with(&r, |e| parts(&e.shared.remote, 0..if e.wow() { 1 << 32 } else { 1 << 47 }).into_iter().filter(|p| e.shared.remote.covers(p.0.start)).count());
        assert_eq!(left, 0, "{}", f.name);
        r.session.send(Do::Stop);
    });
}

/// A program that hexed did not start is told about the risk, once.
#[test]
fn an_attached_program_is_warned_about_once() {
    let mut child = undebugged(&WIDE, "wait");
    let r = Run::attach(child.0.id(), vec![]);
    r.first();
    let point = crate::dbg::Breakpoint { trigger: Trigger::Touch { write: true, len: 0x80 }, then: Then::Log, ..crate::dbg::Breakpoint::at(WIDE.at("buffer")) };
    for _ in 0..2 {
        r.session.send(Do::AddBreakpoint(point.clone()));
    }
    r.set(Do::RunToNew);
    with(&r, |e| assert!(e.pages.watching()));
    assert_eq!(r.log().iter().filter(|l| l.contains("ended by force")).count(), 1, "{:#?}", r.log());
    r.session.send(Do::Detach);
    r.until("it is let go", |v| !v.alive());
    std::thread::sleep(Duration::from_millis(50));
    assert!(child.0.try_wait().unwrap().is_none(), "it goes on");
}
