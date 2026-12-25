//! What the engine tells of an access that several breakpoints watch, which `who` counts once.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::dbg::{Breakpoint, Entry, Then, Trigger, What};

/// Address, size, value and base of every write, or of every access.
fn told(r: &Run, writes: bool) -> Vec<(Entry, u64, u8, u64, Option<(u8, i64)>)> {
    let one = |e: &Entry| match e.what {
        What::Access { write, address, size, new, base, .. } if write || !writes => Some((e.clone(), address, size, new, base)),
        _ => None,
    };
    r.journal().rows().filter_map(one).collect()
}

#[test]
fn several_that_watch_the_same_tell_it_one_after_the_other() {
    both(|f| {
        let on = |trigger| Breakpoint { trigger, ..Breakpoint::at(f.at("watched")) };
        let never = |trigger| Breakpoint { condition: "1 == 2".into(), ..on(trigger) };
        let quiet = Breakpoint { quiet: true, then: Then::Log, ..on(Trigger::ReadWrite(4)) };
        // A stop whose condition does not hold tells all the same.
        let r = Run::new(f, "watch", vec![never(Trigger::Write(4))]);
        assert_eq!(r.end(), 79);
        assert_eq!(told(&r, true).iter().map(|t| t.3).collect::<Vec<_>>(), [1, 2, 3, 77]);
        // With another one beside it every write is told twice, and every read once.
        let r = Run::new(f, "watch", vec![never(Trigger::Write(4)), quiet]);
        assert_eq!(r.end(), 79);
        let all = told(&r, false);
        assert_eq!(all.len(), 4 * 2 + 2, "{:#?}", r.log());
        let writes = told(&r, true);
        assert_eq!(writes.iter().map(|t| t.3).collect::<Vec<_>>(), [1, 1, 2, 2, 3, 3, 77, 77]);
        for two in writes.chunks(2) {
            let same = |t: &(Entry, u64, u8, u64, Option<(u8, i64)>)| (t.0.thread, t.0.at, t.1, t.2);
            assert_eq!(same(&two[0]), same(&two[1]));
            assert!(two[0].0.times == 1 && two[1].0.times == 1);
        }
    });
}

#[test]
fn a_write_over_two_of_them_has_one_base() {
    both(|f| {
        let half = |by| Breakpoint { trigger: Trigger::Write(4), then: Then::Log, quiet: true, ..Breakpoint::at(f.plus("ready", by)) };
        let r = Run::new(f, "wide", vec![half(0), half(4)]);
        r.end();
        let all = told(&r, true);
        if !f.name.contains("64") {
            // Each half is written by an instruction of its own.
            assert!(all.windows(2).all(|w| w[0].0.at != w[1].0.at), "{:#?}", r.log());
            return;
        }
        assert!(!all.is_empty() && all.len() % 2 == 0, "{:#?}", r.log());
        for two in all.chunks(2) {
            assert_eq!((two[0].0.thread, two[0].0.at, two[0].1 + 4), (two[1].0.thread, two[1].0.at, two[1].1));
            let from = |t: &(Entry, u64, u8, u64, Option<(u8, i64)>)| t.4.map(|(r, by)| (r, t.1.wrapping_sub(by as u64)));
            assert_eq!(from(&two[0]), from(&two[1]));
        }
    });
}
