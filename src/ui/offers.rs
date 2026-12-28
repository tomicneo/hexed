//! What is worth doing next, given what the program is doing. A handful of chips at most, shown at
//! the top of the menu of the debugger's bar and in the palette under "At this stop".
use super::{
    app::App,
    commands::{Cmd, NEEDS},
    debug::{self, Space},
    doc::Action,
    learn, remark, session,
};
use crate::{
    core::ask::Template,
    dbg::{Armed, Breakpoint, Command, Entry, Place, Reason, Status, Then, Trigger, What, moment::{Moment, When}, story::Story},
    re::{
        disasm::{self, Flow, Insn},
        evidence::Evidence,
        image::Arch,
        seen::of_windows,
        smart::{self, Probe},
    },
};
use eframe::egui::Context;
use std::ops::Range;

pub struct Chip {
    pub label: String,
    pub act: Action,
}

/// Entries looked back through for the call that has just returned.
const RECENT: usize = 16;

/// At most four, best first. Only for the last stop: an earlier one cannot go on from where it is.
pub fn now(ev: &Evidence, story: Option<&Story>) -> Vec<Chip> {
    let Some(m) = ev.moment.filter(|m| m.when == When::Now) else { return vec![] };
    let Status::Stopped(reason) = &m.view.status else { return vec![] };
    let mut out: Vec<Chip> = vec![];
    let mut offer = |label: String, act: Action| out.push(Chip { label, act });
    if let Some(s) = story {
        if let Some(w) = &s.ask {
            offer("Where the bad value came from".into(), Action::WhereFrom(w.clone()));
        }
        if let Some(n) = s.blame.filter(|n| *n > 0 && *n != m.frame) {
            offer("Go to the call to look at".into(), Action::PickCall(n));
        }
    }
    if let Some((what, r)) = filled(ev, m) {
        offer(format!("Follow what {what} brought"), Action::Probe(Probe::Input(r)));
    }
    let here = m.view.ip().map(|ip| ip.wrapping_sub(ev.slide));
    if let Some((va, i)) = here.and_then(|va| Some((va, at(ev, va)?))) {
        let callee = (i.flow == Flow::Call).then(|| remark::callee(ev, &i)).flatten();
        let answered = ev.journal.rows().rev().take(RECENT).any(|e| matches!(e.what, What::Answered(_)) && Some(e.at.address(&ev.journal.modules)) == m.view.ip());
        if answered || callee.as_deref().is_some_and(|n| smart::debug_check(n, None).is_some()) {
            offer("Skip this check for a debugger".into(), Action::Probe(Probe::Skip(va)));
        }
        let logged = |b: &Armed| b.spec.enabled && b.spec.then == Then::Log && !b.spec.log.is_empty() && m.view.address(&b.spec.place) == m.view.ip();
        if let Some(n) = callee.filter(|n| smart::compares(n) && !m.view.breakpoints.iter().any(logged)) {
            offer(format!("Log what {n} compares here"), Action::Probe(Probe::LogBoth(va)));
        }
    }
    let own = || m.view.main().filter(|x| !of_windows(&x.path));
    match reason {
        Reason::NewCode => {
            let module = m.view.ip().is_some_and(|ip| m.view.module_at(ip).is_some());
            offer(format!("Open this {} as a file", if module { "module" } else { "memory" }), Action::Run(Cmd::ModuleAsFile));
            if module {
                offer("Compare with the file".into(), Action::Probe(Probe::CompareModule));
            }
        }
        Reason::Ready if ev.image.is_some_and(|i| own().is_some_and(|x| i.sections.iter().any(|s| s.exec && s.write && (x.base..x.base + x.size).contains(&s.va.wrapping_add(ev.slide))))) => {
            offer("Run to code that is not there yet".into(), Action::Probe(Probe::RunToNew))
        }
        _ => {}
    }
    for (b, base) in modules(ev) {
        if let Some(va) = ev.store.newest(b).map(|rva| base.wrapping_add(rva as u64)) {
            let name = ev.image.and_then(|i| i.name_at(va)).map_or_else(|| format!("sub_{va:X}"), str::to_string);
            offer(format!("Record {name}, new in this round"), Action::Probe(Probe::Record(va)));
            break;
        }
    }
    let nothing = modules(ev).all(|(b, _)| ev.store.get(b).is_none_or(|s| s.marks.is_empty()));
    if matches!(reason, Reason::Pause) && nothing {
        offer("Learn what runs from here".into(), Action::Probe(Probe::Learn));
    }
    out.truncate(4);
    out
}

/// Builds of the user's own code in the document asked about, and where they begin in it.
fn modules<'a>(ev: &Evidence<'a>) -> impl Iterator<Item = (&'a crate::re::seen::Build, u64)> {
    let own = ev.image.and_then(|i| Some((i.build.as_ref()?, i.base)));
    let slide = ev.slide;
    let loaded = ev.modules.iter().filter(move |m| own.is_none() && !of_windows(&m.path)).filter_map(move |m| Some((m.build.as_ref()?, m.base.wrapping_sub(slide))));
    own.into_iter().chain(loaded)
}

fn at(ev: &Evidence, va: u64) -> Option<Insn> {
    let image = ev.image?;
    let mode = disasm::Mode { arch: image.arch, thumb: false };
    disasm::disassemble(ev.snap, Some(image), mode, image.va_to_offset(va)?, 1).pop()
}

/// The name of a function that has just returned with something from outside, and where it put that.
fn filled(ev: &Evidence, m: &Moment) -> Option<(String, Range<u64>)> {
    // The last thing the thread did, apart from stopping.
    let last = ev.journal.rows().rev().take(RECENT).find(|e| e.thread == m.view.thread && !matches!(e.what, What::Stopped(_)))?;
    let What::Return { call, value, .. } = last.what else { return None };
    let Entry { what: What::Call { name: Some(name), args, .. }, .. } = ev.journal.get(call)? else { return None };
    let bare = name.rsplit(['!', '.']).next().unwrap_or(name);
    let (value, whole) = (value as u32 as u64, |n: u64| Some(n).filter(|n| *n as i32 > 0));
    // The count that a function wrote where one of its arguments points to.
    let count = |at: u64| {
        let mut b = [0; 4];
        (at != 0 && m.memory.read(at, &mut b) == 4).then(|| u32::from_le_bytes(b) as u64)
    };
    let (buffer, len) = match bare {
        "ReadFile" | "InternetReadFile" | "WinHttpReadData" if value != 0 => (args[1], count(args[3]).unwrap_or(args[2] as u32 as u64)),
        "recv" | "recvfrom" | "_read" | "read" => (args[1], whole(value)?),
        "fread" => (args[0], value.checked_mul(args[1])?),
        "GetWindowTextA" => (args[1], value),
        "GetWindowTextW" => (args[1], value * 2),
        "GetDlgItemTextA" => (args[2], value),
        "GetDlgItemTextW" => (args[2], value * 2),
        _ => return None,
    };
    let end = buffer.checked_add(len.min(1 << 24)).filter(|_| buffer != 0 && len > 0)?;
    Some((bare.into(), buffer..end))
}

/// Carries out `Action::Probe`, which insights send as well.
pub fn act(app: &mut App, ctx: &Context, action: Action) {
    let Action::Probe(p) = action else { return };
    match p {
        Probe::Learn if app.debug.learn.on => {}
        Probe::Learn => app.run(ctx, Cmd::Learn),
        // Started first, it is offered again where the program begins.
        Probe::RunToNew if !app.debug.debugged() || app.elsewhere() => app.run(ctx, Cmd::DebugRun),
        Probe::RunToNew => app.run(ctx, Cmd::RunToNew),
        Probe::CompareModule => app.run(ctx, Cmd::CompareModule),
        Probe::Input(r) => app.act(ctx, Action::Input(r)),
        Probe::LogBoth(va) => log_both(app, ctx, va),
        Probe::Record(va) => match live(app, va) {
            Some(va) => learn::record_at(app, va),
            None => app.say(ctx, if app.debug.looks() { NEEDS } else { "Only a program that has stopped can be recorded" }, true),
        },
        Probe::RunPast(va) => run_past(app, ctx, va),
        Probe::Skip(va) => match live(app, va) {
            Some(va) if app.debug.view().is_some_and(|v| v.ip() == Some(va)) => app.run(ctx, Cmd::Skip),
            _ => app.say(ctx, if app.debug.looks() { NEEDS } else { "Only possible while the program has stopped right here" }, true),
        },
    }
}

/// An address of the active document in the program, if that has stopped.
fn live(app: &App, va: u64) -> Option<u64> {
    app.debug.view().filter(|v| v.stopped())?;
    let look = app.debug.look();
    let ev = look.on(app.doc()?);
    (!ev.modules.is_empty()).then(|| va.wrapping_add(ev.slide))
}

/// All that are set, or wait for the next program.
fn breakpoints(app: &App) -> Vec<Breakpoint> {
    match app.debug.view().filter(|v| v.debugged()) {
        Some(v) => v.breakpoints.iter().map(|b| b.spec.clone()).collect(),
        None => app.debug.breakpoints.clone(),
    }
}

/// Set a breakpoint at an address of the active document, unless there is one just like it. Says
/// whether it is there now.
fn add(app: &mut App, ctx: &Context, va: u64, make: impl FnOnce(Place) -> Breakpoint) -> bool {
    let view = app.debug.view().filter(|v| v.alive());
    let place = app.doc().and_then(|d| debug::place(Space::of(d, app.debug.memory_doc)?, va, view.as_deref()));
    let Some(b) = place.map(make) else {
        app.no_place(ctx);
        return false;
    };
    if session::out_of_reach(app, [&b.place].into_iter()) {
        return false;
    }
    let alike = |o: &Breakpoint| (&o.place, o.trigger, o.enabled, o.once, o.then, &o.log) == (&b.place, b.trigger, b.enabled, b.once, b.then, &b.log);
    if !breakpoints(app).iter().any(alike)
        && let Some(c) = app.debug.add(b)
    {
        app.send(c);
    }
    true
}

/// Let a loop that decrypts code do its work. What follows may be part of that, so nothing is written
/// there: a processor register waits for it.
fn run_past(app: &mut App, ctx: &Context, va: u64) {
    let watches = |b: &&Breakpoint| b.enabled && b.trigger.slot().is_some();
    if breakpoints(app).iter().filter(watches).count() >= 4 {
        return app.say(ctx, "All four hardware breakpoints are in use, and any other would damage what the loop decrypts", true);
    }
    if add(app, ctx, va, |at| Breakpoint { once: true, trigger: Trigger::ExecuteHardware, ..Breakpoint::at(at) }) {
        match live(app, va) {
            Some(_) => app.send(Command::Continue),
            None => app.say(ctx, "Stops behind the loop when the program runs", false),
        }
    }
}

/// Log a function with what goes in and comes out, or, at a call of one that compares two texts,
/// both of them.
fn log_both(app: &mut App, ctx: &Context, va: u64) {
    let look = app.debug.look();
    let log = app.doc().and_then(|d| {
        let ev = look.on(d);
        let i = at(&ev, va).filter(|i| i.flow == Flow::Call)?;
        let (a, b) = if ev.image?.arch == Arch::X86 { ("[esp]", "[esp+4]") } else { ("rcx", "rdx") };
        // Brackets in a name would be questions.
        let name = remark::callee(&ev, &i).filter(|n| !n.contains(['{', '}'])).unwrap_or_else(|| "Compared".into());
        Some(format!("{name}(\"{{text({a})}}\", \"{{text({b})}}\")"))
    });
    let log = log.unwrap_or_default();
    debug_assert!(log.is_empty() || Template::parse(&log, 64).is_ok());
    // The stop that is set there would still be one. From now on it only tells.
    let stop = app.debug.view().zip(live(app, va)).and_then(|(v, at)| v.breakpoints.iter().find(|b| b.spec.trigger == Trigger::Execute && b.spec.then == Then::Stop && v.address(&b.spec.place) == Some(at)).cloned());
    if let Some(b) = stop {
        app.send(Command::ChangeBreakpoint(b.id, Breakpoint { then: Then::Log, log, ..b.spec }));
        return app.say(ctx, "Logs both sides each time it gets there, and no longer stops", false);
    }
    if add(app, ctx, va, |at| Breakpoint { then: Then::Log, log, ..Breakpoint::at(at) }) {
        app.say(ctx, "Logs both sides each time it gets there", false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::buffer::Snapshot,
        dbg::{Batch, Memory, Spot, View, journal::Journal},
        re::{
            know::Knowledge,
            seen::{Kinds, Store},
        },
    };
    use std::sync::Arc;

    /// Everywhere the number 5, as a count that was written.
    struct Fives;
    impl Memory for Fives {
        fn read(&self, _: u64, out: &mut [u8]) -> usize {
            out.fill(0);
            out[0] = 5;
            out.len()
        }
    }

    #[test]
    fn what_came_from_outside_is_found_where_it_was_put() {
        let (know, store, snap) = (Knowledge::default(), Store::default(), Snapshot::from_vec(vec![]));
        let m = Moment::now(Arc::new(View { status: Status::Stopped(Reason::Step), ..Default::default() }), Arc::new(Fives));
        let after = |name: &str, args: [u64; 4], value: u64| {
            let args = [args[0], args[1], args[2], args[3], 0, 0];
            let at = Spot { module: 0, offset: 0 };
            let mut journal = Journal::default();
            let call = Entry::of(0, at, What::Call { to: at, name: Some(name.into()), args, kinds: Default::default(), texts: Box::new([]) });
            let back = Entry::of(1, at, What::Return { call: 0, value, kind: Kinds::UNKNOWN, error: 0 });
            journal.push(&Batch { entries: vec![call, back], ..Default::default() });
            filled(&Evidence { know: &know, image: None, snap: &snap, slide: 0, moment: Some(&m), modules: &[], journal: &journal, recording: None, store: &store }, &m)
        };
        let some = |name: &str, r: Range<u64>| Some((name.to_string(), r));
        // As many as were read, which the function wrote behind its fourth argument, or as asked for.
        assert_eq!(after("kernel32!ReadFile", [4, 0x1000, 64, 0x9000], 1), some("ReadFile", 0x1000..0x1005));
        assert_eq!(after("ReadFile", [4, 0x1000, 64, 0], 1), some("ReadFile", 0x1000..0x1040));
        assert_eq!(after("ReadFile", [4, 0x1000, 64, 0x9000], 0), None, "it failed");
        assert_eq!(after("ws2_32.dll!recv", [4, 0x1000, 64, 0], 12), some("recv", 0x1000..0x100C));
        assert_eq!(after("recv", [4, 0x1000, 64, 0], 0xFFFF_FFFF), None);
        assert_eq!(after("GetWindowTextW", [4, 0x1000, 64, 0], 3), some("GetWindowTextW", 0x1000..0x1006));
        assert_eq!(after("GetWindowTextW", [4, 0x1000, 64, 0], 0), None, "nothing was typed");
        assert_eq!(after("CloseHandle", [4, 0x1000, 64, 0], 1), None);
        assert_eq!(after("fread", [0x1000, 4, 9, 0], 3), some("fread", 0x1000..0x100C));
    }
}
