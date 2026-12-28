//! Run controls and what the program is doing, in plain words.
use super::{
    Controls, Origin,
    panel::{ago, calm, gap, item, ring},
};
use crate::{
    dbg::{
        Breakpoint, Command, Place, Reason, Status, Then, Trigger, View,
        moment::When,
        story::{self, Story},
    },
    re::{
        phrase::{self, Link, Tone, Word},
        smart::Probe,
    },
    ui::{
        anim,
        commands::{self, Cmd},
        doc::{Action, Doc},
        look::{self, Look},
        moments::{self, Moment},
        offers,
        panels::common::capital,
        panes,
        theme::{self, *},
        themes::{Mark, State as Mood},
        toolbar,
        widgets::*,
    },
};
use eframe::egui::{Align2, Color32, Context, CursorIcon, Id, Popup, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use std::ops::Range;

const BUTTON: f32 = 28.0;

/// What the program is doing, as a person would say it.
pub(in crate::ui) fn describe(v: &View, attached: bool) -> (String, Mood) {
    let name = v.program.file_name().map_or("the program".into(), |n| n.to_string_lossy().into_owned());
    match &v.status {
        // Nothing here is about to happen, so nothing moves.
        Status::Starting if v.looks => ("Opening it to look at it".into(), Mood::Quiet),
        Status::Running if v.looks => (format!("Looking at {name}"), Mood::Quiet),
        Status::Detached if v.looks => ("No longer looking. The program runs on by itself".into(), Mood::Quiet),
        Status::Failed(_) if v.looks => ("Could not look at it".into(), Mood::Bad),
        Status::Starting => (if attached { "Attaching".into() } else { format!("Starting {name}") }, Mood::Running),
        Status::Running => ("Running".into(), Mood::Running),
        Status::Stopped(r) => match r {
            Reason::Ready if attached => ("Attached and paused".into(), Mood::Stopped),
            Reason::Ready => ("Stopped at the start".into(), Mood::Stopped),
            Reason::Step => ("Stopped after a step".into(), Mood::Stopped),
            Reason::Pause => ("Paused".into(), Mood::Stopped),
            Reason::NewCode => ("Stopped in new code".into(), Mood::Stopped),
            Reason::Recorded(how) => (how.text(), Mood::Stopped),
            Reason::Until => ("Stopped where it was asked to".into(), Mood::Stopped),
            Reason::Trap if v.ip().is_some_and(|ip| story::theirs(v, ip)) => ("Stopped at a breakpoint inside Windows".into(), Mood::Stopped),
            Reason::Trap => ("Stopped at a breakpoint built into the program".into(), Mood::Stopped),
            Reason::Breakpoint(id) => {
                let trigger = v.breakpoints.iter().find(|b| b.id == *id).map(|b| b.spec.trigger);
                let what = match trigger {
                    Some(Trigger::Write(_) | Trigger::Touch { write: true, .. }) => "Stopped by a write to watched memory",
                    Some(Trigger::ReadWrite(_) | Trigger::Touch { .. }) => "Stopped by access to watched memory",
                    Some(Trigger::Throw(_)) => "Stopped at an exception",
                    Some(Trigger::Load) => "Stopped as a module loaded",
                    Some(Trigger::Thread) => "Stopped as a thread began",
                    Some(Trigger::Say) => "Stopped at a message of the program",
                    _ => "Stopped at breakpoint",
                };
                (what.into(), Mood::Stopped)
            }
            // Where it was stands beside it.
            Reason::Exception { name, detail, .. } if detail.is_empty() || detail.starts_with("at ") => (name.clone(), Mood::Bad),
            Reason::Exception { name, detail, .. } => (format!("{name} {detail}"), Mood::Bad),
        },
        Status::Exited(code) => (format!("Exited with code {}", exit_code(*code)), Mood::Quiet),
        Status::Detached => ("Detached. The program runs on by itself".into(), Mood::Quiet),
        Status::Failed(_) => (if attached { "Could not attach" } else { "Could not start" }.into(), Mood::Bad),
    }
}

/// Small codes as numbers, status codes as hex with their meaning.
fn exit_code(code: u32) -> String {
    let what = match code {
        0xC000_0005 => "access violation",
        0xC000_00FD => "stack overflow",
        0xC000_0409 => "the program ended itself after detecting corruption",
        0xC000_0374 => "heap corruption",
        0xC000_0094 => "division by zero",
        0xC000_001D => "illegal instruction",
        0xC000_0135 => "a DLL it needs was not found",
        0xC000_0139 => "a function it needs was not found in a DLL",
        0xC000_0142 => "a DLL failed to initialize",
        0xC000_013A => "closed with Ctrl C",
        0x8000_0003 => "breakpoint",
        _ if code < 0x1_0000 => return code.to_string(),
        _ if code > 0xFFFF_0000 => return (code as i32).to_string(),
        _ => return format!("{code:X}"),
    };
    format!("{code:X}, {what}")
}

/// Whether a command makes sense now, or why it does not. `when` is the moment that is shown.
pub fn allowed(cmd: Cmd, v: &View, attached: bool, when: When) -> Result<(), &'static str> {
    let ended = "The program is not running any more";
    match (cmd, &v.status) {
        // Both only stop looking. Nothing else has a debugger to do it.
        (Cmd::DebugStop | Cmd::DebugDetach, _) if v.looks && v.alive() => Ok(()),
        _ if v.looks && v.alive() => Err(commands::NEEDS),
        // In a recording these walk along its steps.
        (Cmd::DebugRun | Cmd::StepInto | Cmd::StepOver | Cmd::RunToCursor, _) if matches!(when, When::Step(_)) => Ok(()),
        // At an earlier stop their keys lead back to now, and do nothing else.
        (Cmd::DebugRun | Cmd::StepInto | Cmd::StepOver | Cmd::StepOut | Cmd::RunToCursor | Cmd::RunUntil | Cmd::Record | Cmd::RunOut | Cmd::RunToNew, _) if when != When::Now => Err("Go back to now first"),
        (Cmd::DebugRestart, _) if attached => Err("hexed did not start this program, so it cannot restart it"),
        (Cmd::DebugRestart, Status::Starting) => Err("The program is still starting"),
        (Cmd::DebugRestart, _) => Ok(()),
        (Cmd::DebugStop, _) if v.alive() => Ok(()),
        (Cmd::DebugDetach, Status::Running | Status::Stopped(_)) => Ok(()),
        (Cmd::DebugPause, Status::Running) => Ok(()),
        (Cmd::DebugPause, Status::Stopped(_)) => Err("The program is already paused"),
        (Cmd::Hold, Status::Running) => Ok(()),
        (_, Status::Stopped(_)) => Ok(()),
        (_, Status::Running) => Err("Pause the program first"),
        (_, Status::Starting) => Err("The program is still starting"),
        _ => Err(ended),
    }
}

/// A button of this bar.
fn tool(ui: &mut Ui, at: Rect, glyph: &str, name: &str, keys: Option<Cmd>, state: Result<(), &str>, color: Color32) -> Response {
    toolbar::tool(ui, at, Id::unique(("debug-tool", name)), glyph, name, keys, state, color)
}

/// What a click on one does, which is to say why if it cannot be used.
fn press(cmd: Cmd, may: Result<(), &'static str>, v: &View) -> Option<Action> {
    match may {
        Ok(()) => Some(Action::Run(cmd)),
        // Whoever steps quickly clicks once more before the last step is over.
        Err(_) if v.status == Status::Running && matches!(cmd, Cmd::StepOver | Cmd::StepInto | Cmd::StepOut) => None,
        // It says so itself, and offers to pause.
        Err(_) if v.status == Status::Running && cmd == Cmd::ShowNext => Some(Action::Run(cmd)),
        Err(why) => Some(Action::Error(why.into())),
    }
}

/// How long it has been running, at the pace of a clock.
fn elapsed(ctx: &Context, since: f64) -> String {
    let t = (ctx.input(|i| i.time) - since).max(0.0);
    ctx.request_repaint_after_secs((1.0 - t.fract()) as f32 + 0.01);
    let n = t as u64;
    match n {
        0..60 => format!("{n} s"),
        60..3600 => format!("{}:{:02}", n / 60, n % 60),
        _ => format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60),
    }
}

/// Run controls and status, drawn into the space the app gives them.
pub(super) fn bar(ui: &mut Ui, rect: Rect, look: &Look, own: &mut Controls, eyes: Option<&super::names::Eyes>, front: Option<&Doc>, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let Some(v) = calm(look, own.state, &ctx) else { return };
    if v.looks {
        return looking(ui, rect, &v, own, actions);
    }
    let attached = own.state.attached();
    let y = rect.center().y;
    let past = look.moment.filter(|m| m.when != When::Now);
    let when = past.map_or(When::Now, |m| m.when);
    let exception = match &v.status {
        Status::Stopped(Reason::Exception { first_chance, code, .. }) if past.is_none() => Some((*code, *first_chance)),
        _ => None,
    };
    let story = look.story.filter(|_| v.stopped() && past.is_none());

    // It is two points high, which is too little to hit. Buttons reach down there and come after it, so
    // what is on them goes to them.
    let track_at = rect.with_min_y(rect.bottom() - 7.0);
    let walked = if let When::Step(n) = when { look.recording.map(|r| (n, r, ui.interact(track_at, Id::unique("debug-track"), Sense::click_and_drag()))) } else { None };

    // ---- Buttons, always in the same places ----
    let mut x = rect.left() + 8.0;
    let mut slot = |gap: f32| {
        let r = Rect::from_min_size(pos2(x, y - BUTTON / 2.0), vec2(BUTTON, BUTTON));
        x += BUTTON + gap;
        r
    };
    let (glyph, name, cmd) = match v.status {
        Status::Running => (ph::PAUSE, "Pause", Cmd::DebugPause),
        _ if !v.alive() && !attached => (ph::PLAY, "Run again", Cmd::DebugRestart),
        _ if exception.is_some() => (ph::PLAY, "Continue and ignore the exception", Cmd::DebugRun),
        _ => (ph::PLAY, "Continue", Cmd::DebugRun),
    };
    let may = allowed(cmd, &v, attached, when);
    if tool(ui, slot(2.0), glyph, name, Some(cmd), may, TEXT()).clicked() {
        actions.extend(press(cmd, may, &v));
    }
    let (over, into) = if own.state.by_line { ("Step over the line", "Step into the line") } else { ("Step over", "Step into") };
    for (glyph, name, cmd, gap) in [
        (ph::ARROW_ARC_RIGHT, over, Cmd::StepOver, 0.0),
        (ph::ARROW_LINE_DOWN, into, Cmd::StepInto, 0.0),
        (ph::ARROW_LINE_UP, "Step out", Cmd::StepOut, 0.0),
        (ph::CROSSHAIR_SIMPLE, "Go to the current instruction", Cmd::ShowNext, 8.0),
        (ph::ARROW_CLOCKWISE, if v.alive() { "Restart" } else { "Run again" }, Cmd::DebugRestart, 0.0),
        (ph::STOP, "Stop the program", Cmd::DebugStop, 0.0),
    ] {
        let may = allowed(cmd, &v, attached, when);
        if tool(ui, slot(gap), glyph, name, Some(cmd), may, mix(DIM(), TEXT(), 0.4)).clicked() {
            actions.extend(press(cmd, may, &v));
        }
    }
    let more = tool(ui, slot(0.0), ph::DOTS_THREE, "More", None, Ok(()), DIM());
    more_menu(&more, own, &v, exception.map(|e| e.0), look, front, story, attached, when, actions);
    let left = x + 10.0;

    // ---- From the right: what can be done about the stop ----
    let mut right = rect.right() - 8.0;
    if !v.alive() {
        let r = Rect::from_min_size(pos2(right - BUTTON, y - BUTTON / 2.0), vec2(BUTTON, BUTTON));
        if tool(ui, r, ph::X, "Close the debugger", None, Ok(()), DIM()).clicked() {
            actions.push(Action::Run(Cmd::DebugStop));
        }
        right = r.left() - 8.0;
    }

    // ---- State ----
    let (text, mood) = describe(&v, attached);
    let (text, mood) = match past.map(|m| (m, m.when)) {
        Some((_, When::Step(n))) if let Some(r) = look.recording => (format!("{} of {}", commas(n as u64 + 1), commas(r.len() as u64)), Mood::Quiet),
        Some((m, _)) => (ago(m), Mood::Quiet),
        // Its code is only the one that hexed gave it.
        None if matches!(v.status, Status::Exited(_)) && own.state.ended == Some(v.pid) => ("Stopped by you".into(), mood),
        None => (text, mood),
    };
    let dot = pos2(left + 3.0, y);
    let since = ui.input(|i| i.time) - moments::state(ui.ctx()).1;
    world().mark(ui.painter(), dot, Mark::State(mood, since as f32));
    let crash = moments::shown(ui.ctx(), Moment::Crash);
    if crash > 0.0 {
        world().ring(ui.painter(), Rect::from_center_size(dot, vec2(7.0, 7.0)), Moment::Crash, crash);
    }
    // Who is being debugged is rarely in question, so it is asked of the dot.
    if v.alive() && v.pid != 0 {
        let name = v.program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let thread = v.threads.iter().find(|t| t.id == v.thread).filter(|t| !t.name.is_empty()).map_or(String::new(), |t| format!(", {}", t.name));
        let who = format!("{name}, process {}{}", v.pid, if v.thread != 0 { format!("\nThread {}{thread}", v.thread) } else { String::new() });
        let r = ui.interact(Rect::from_center_size(dot, vec2(20.0, rect.height())), Id::unique("debug-who"), Sense::hover());
        r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &who));
        r.on_hover_text(&who);
    }
    let x = left + 14.0;
    if past.is_some() {
        right = text_button(ui, right, y, "Now", "Back to now", "Show the program as it is", || actions.push(Action::Look(When::Now))) - 6.0;
        for (glyph, name, cmd) in [(ph::FAST_FORWARD, "Look ahead", Cmd::LookAhead), (ph::REWIND, "Look back", Cmd::LookBack)] {
            let r = Rect::from_min_size(pos2(right - BUTTON, y - BUTTON / 2.0), vec2(BUTTON, BUTTON));
            if tool(ui, r, glyph, name, Some(cmd), Ok(()), DIM()).clicked() {
                actions.push(Action::Run(cmd));
            }
            right = r.left();
        }
        right -= 6.0;
        if let Some((n, r, resp)) = &walked {
            track(ui, rect, resp, *n, r.len(), look.past.reached.as_slice(), actions);
        }
    }
    // The way out of an exception always gets its room first.
    if let Some((_, first)) = exception {
        let tip = if first {
            "Continue hands nothing to the program: it never learns about the exception. This runs the program's own handler instead"
        } else {
            "The program did not handle this exception. Passing it on ends the program"
        };
        let name = "Pass the exception to the program";
        let act = Action::Debug(Command::ContinueWithException);
        if right - x < 420.0 {
            let r = Rect::from_min_size(pos2(right - BUTTON, y - BUTTON / 2.0), vec2(BUTTON, BUTTON));
            if tool(ui, r, ph::ARROW_FAT_LINE_RIGHT, name, None, Ok(()), TEXT()).on_hover_text(tip).clicked() {
                actions.push(act);
            }
            right = r.left() - 4.0;
        } else {
            let label = if right - x < 640.0 { "Pass on" } else { "Pass to the program" };
            right = text_button(ui, right, y, label, name, tip, || actions.push(act)) - 8.0;
        }
    }
    // And at most one more, for what most people would do next.
    if let Some((code, true)) = exception
        && ignored(&v, code).is_none()
        && right - x > 520.0
    {
        let tip = "Exceptions with this code go to the program from now on. A row in Breakpoints says so, and takes it back";
        right = text_button(ui, right, y, "Not again", "Do not stop for this exception again", tip, || actions.push(ignore(code))) - 10.0;
    } else if exception.is_none() && out_of_windows(&v, story) && right - x > 330.0 {
        let tip = "Leaves the libraries of Windows and stops where your own code goes on";
        right = text_button(ui, right, y, "Run back to your code", "Run back to your code", tip, || actions.push(Action::Run(Cmd::RunOut))) - 10.0;
    }

    // ---- What happened, where, and where that came from ----
    let shown = past.map_or(&v, |m| &m.view);
    let small = theme::ui(11.5);
    let mut cause: Vec<Word> = match story {
        Some(s) if !s.cause.is_empty() => s.cause.clone(),
        _ => vec![Word::new(&*text, Tone::Plain)],
    };
    // What is watched on the stack has the name of the variable.
    for w in &mut cause {
        if let Some(Link::Address(va)) = w.link
            && w.text == format!("{va:X}")
            && let Some(name) = eyes.and_then(|e| e.variable(va))
        {
            w.text = name;
        }
    }
    let told = phrase::plain(&cause);
    let strong = |w: &Word| match w.tone {
        Tone::Bad => mix(ERROR(), TEXT(), 0.35),
        Tone::Plain if mood == Mood::Bad && story.is_none_or(|s| s.cause.is_empty()) => mix(ERROR(), TEXT(), 0.35),
        Tone::Quiet => mix(DIM(), TEXT(), 0.3),
        Tone::Name => LINK(),
        _ => TEXT(),
    };
    let ip = shown.ip().filter(|_| v.stopped());
    let place = ip.map(|ip| {
        let named = own.state.here.as_ref().filter(|h| h.0 == ip && !h.1.is_empty()).map(|h| h.1.clone());
        let line = own.state.line.as_ref().filter(|l| l.0 == ip).map(|l| l.1.clone());
        (ip, line.or(named).or_else(|| shown.module_at(ip).map(|m| format!("{}+{:X}", m.name, ip - m.base))).unwrap_or_else(|| format!("{ip:X}")))
    });
    let origin = story.map_or(&[][..], |s| &s.origin);
    let room = right - x;
    let whole: f32 = cause.iter().map(|w| galley(ui, &w.text, medium(12.5), TEXT(), f32::INFINITY).size().x).sum();
    own.state.wants = rect.width() - room + whole + if place.is_some() { 90.0 } else { 12.0 };
    // The cause gets what it needs, and leaves a little for the place where there is any.
    let keep = if room > 300.0 && place.is_some() { 90.0 } else { 0.0 };
    let mut cut = false;
    let mut end = x;
    let status = ui.interact(Rect::from_min_max(pos2(x, rect.top()), pos2(right.max(x), rect.bottom())), Id::unique("debug-status"), Sense::hover());
    for (i, w) in cause.iter().enumerate() {
        let left = right - keep - end;
        if left < 10.0 {
            cut = true;
            break;
        }
        let c = strong(w);
        let g = galley(ui, &w.text, medium(12.5), c, left);
        cut |= g.elided;
        let r = Rect::from_min_size(pos2(end, y - g.size().y / 2.0), g.size());
        ui.painter().galley(r.min, g, c);
        if let Some(l) = &w.link
            && link(ui, r, Id::unique(("debug-cause", i)), &w.text, c)
        {
            actions.push(look::follow(l));
        }
        end = r.right();
    }
    end += 12.0;
    if let (Status::Running, Some(since)) = (&v.status, own.state.running_since)
        && right - end > 40.0
    {
        end = text_at(ui, pos2(end, y), &elapsed(&ctx, since), small.clone(), FAINT(), right - end) + 12.0;
    }
    // Where it stopped, which is also the way back there.
    if let Some((ip, place)) = &place {
        let room = right - end;
        if room > 60.0 {
            let g = galley(ui, place, mono(11.5), DIM(), room.min(420.0));
            let b = Rect::from_min_size(pos2(end - 5.0, y - 11.0), g.size() + vec2(10.0, 0.0)).with_max_y(y + 11.0);
            let r = ui.interact(b, Id::unique("debug-here"), Sense::click());
            let t = anim::hover(&ctx, r.id, r.hovered() || r.has_focus());
            ui.painter().rect_filled(b, 5.0, fade(HOVER(), t));
            ui.painter().galley_with_override_text_color(pos2(end, y - g.size().y / 2.0), g.clone(), mix(DIM(), TEXT(), t));
            ring(ui, b, &r);
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, if past.is_some() { "Show that instruction" } else { "Show the next instruction" }));
            if r.on_hover_text(format!("{place} at {ip:X}. Click to go there")).clicked() {
                actions.push(Action::GotoAddress(*ip));
            }
            end += g.size().x + 14.0;
        }
    }
    // Remarks are there as a whole or in the tooltip, since half of one says nothing.
    let comma = [Word::new(", ", Tone::Quiet)];
    for (i, remark) in story.iter().flat_map(|s| s.remarks()).enumerate() {
        let wide = |words: &[Word]| words.iter().map(|w| galley(ui, &w.text, if code(w) { mono(11.5) } else { small.clone() }, DIM(), f32::INFINITY).size().x).sum::<f32>();
        let gap = if i > 0 { wide(&comma) } else { 0.0 };
        let needs = wide(remark);
        if gap + needs > right - end {
            cut = true;
            break;
        }
        if i > 0 {
            // More than its width, or `phrase` finds no room worth using.
            phrase(ui, Id::unique("debug-origin-comma"), pos2(end, y), &comma, 11.5, 2.0 * 11.5);
        }
        if let Some(l) = phrase(ui, Id::unique(("debug-origin", i)), pos2(end + gap, y), remark, 11.5, needs + 1.0) {
            actions.push(look::follow(l));
        }
        end += gap + needs;
    }
    // Learning puts marks into the code, also in the next run, so it says that it is on. Everything else comes first.
    if look.learn.on && v.alive() && !cut {
        let g = galley(ui, "Learning", small.clone(), DIM(), f32::INFINITY);
        let r = Rect::from_min_max(pos2(right - g.size().x - 30.0, y - 11.0), pos2(right, y + 11.0));
        if r.left() > end + 4.0 {
            let resp = ui.interact(r, Id::unique("debug-learning"), Sense::click());
            let t = anim::hover(&ctx, resp.id, resp.hovered() || resp.has_focus());
            ui.painter().rect_filled(r, 5.0, fade(HOVER(), t));
            let color = mix(DIM(), TEXT(), t);
            ui.painter().text(pos2(r.left() + 6.0, y), Align2::LEFT_CENTER, ph::GRADUATION_CAP, icon(13.0), color);
            ui.painter().galley_with_override_text_color(pos2(r.left() + 24.0, y - g.size().y / 2.0), g, color);
            ring(ui, r, &resp);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Learning"));
            if resp.on_hover_text("Notes what runs. Programs that check their own bytes notice. Click to stop learning").clicked() {
                actions.push(Action::Run(Cmd::Learn));
            }
        }
    }
    let all = if origin.is_empty() { told.clone() } else { format!("{told}{}{}", if told.is_empty() { "" } else { "\n" }, phrase::plain(origin)) };
    status.widget_info(|| WidgetInfo::labeled(Role::Status, true, &all));
    if cut {
        status.on_hover_text(all);
    }
}

/// The same for a program that is only looked at. None of the controls could do anything, so they are not there:
/// one can stop looking, or begin to debug.
fn looking(ui: &mut Ui, rect: Rect, v: &View, own: &mut Controls, actions: &mut Vec<Action>) {
    let y = rect.center().y;
    let square = |x: f32| Rect::from_min_size(pos2(x, y - BUTTON / 2.0), vec2(BUTTON, BUTTON));
    let alive = v.alive();
    let mut left = rect.left() + 8.0;
    let mut right = rect.right() - 8.0;
    if alive {
        if tool(ui, square(left), ph::EYE_SLASH, "Stop looking", Some(Cmd::DebugStop), Ok(()), mix(DIM(), TEXT(), 0.4)).clicked() {
            actions.push(Action::Run(Cmd::DebugStop));
        }
        left += BUTTON + 10.0;
        if v.status == Status::Running {
            let tip = "Attaches the debugger, which pauses the program. What is open here stays";
            right = text_button(ui, right, y, "Debug it", "Debug it", tip, || actions.push(Action::Attach(v.pid)));
        }
    } else {
        left += 6.0;
        right -= BUTTON;
        if tool(ui, square(right), ph::X, "Close", None, Ok(()), DIM()).clicked() {
            actions.push(Action::Run(Cmd::DebugStop));
        }
        // It is still there, so one can come back to it.
        if v.status == Status::Detached && let Some(again) = own.state.again() {
            right = text_button(ui, right - 8.0, y, "Look again", "Look again", "Look at the same program once more", || actions.push(again));
        }
    }
    right -= 12.0;

    let (text, mood) = describe(v, true);
    let dot = pos2(left + 3.0, y);
    let since = ui.input(|i| i.time) - moments::state(ui.ctx()).1;
    world().mark(ui.painter(), dot, Mark::State(mood, since as f32));
    let x = left + 14.0;
    let aside = match v.status {
        Status::Running if v.readonly => "Windows does not let hexed write to it",
        Status::Running => "It runs on and is not debugged",
        _ => "",
    };
    let c = if mood == Mood::Bad { mix(ERROR(), TEXT(), 0.35) } else { TEXT() };
    let resp = ui.interact(Rect::from_min_max(pos2(x, rect.top()), pos2(right.max(x), rect.bottom())), Id::unique("debug-status"), Sense::hover());
    own.state.wants = rect.width() - (right - x) + galley(ui, &text, medium(12.5), c, f32::INFINITY).size().x + 12.0;
    let end = text_at(ui, pos2(x, y), &text, medium(12.5), c, right - x) + 12.0;
    if right - end > 60.0 {
        text_at(ui, pos2(end, y), aside, theme::ui(11.5), FAINT(), right - end);
    }
    let all = if aside.is_empty() { text } else { format!("{text}\n{aside}") };
    resp.widget_info(|| WidgetInfo::labeled(Role::Status, true, &all));
    if alive && v.pid != 0 {
        resp.on_hover_text(format!("{all}\nProcess {}", v.pid));
    }
}

fn code(w: &Word) -> bool {
    matches!(w.tone, Tone::Name | Tone::Number | Tone::Text)
}

/// A word that leads somewhere.
fn link(ui: &Ui, r: Rect, id: Id, text: &str, color: Color32) -> bool {
    let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, text));
    if resp.hovered() || resp.has_focus() {
        ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, color));
    }
    resp.clicked()
}

/// Where in the recording the moment is, along the bottom of the bar. Dragging it goes through all steps.
fn track(ui: &mut Ui, bar: Rect, resp: &Response, step: u32, len: usize, reached: &[Range<u32>], actions: &mut Vec<Action>) {
    let last = len.saturating_sub(1).max(1) as f32;
    let r = Rect::from_min_max(pos2(bar.left(), bar.bottom() - 2.0), bar.max);
    let grow = anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.dragged() || resp.has_focus());
    let r = r.with_min_y(r.top() - 2.0 * grow);
    ui.painter().rect_filled(r, 0.0, LINE_STRONG());
    let at = |s: f32| r.left() + r.width() * (s / last).clamp(0.0, 1.0);
    // Steps that worked with the input.
    for s in reached {
        let b = Rect::from_x_y_ranges(at(s.start as f32)..=at(s.end as f32).max(at(s.start as f32) + 1.0), r.y_range());
        ui.painter().rect_filled(b, 0.0, DIM());
    }
    let x = at(step as f32);
    accent_rect(ui.painter(), r.with_max_x(x), 0.0, 1.0);
    ui.painter().rect_filled(Rect::from_center_size(pos2(x, r.center().y), vec2(3.0, r.height())), 0.0, TEXT());
    resp.widget_info(|| WidgetInfo::slider(true, step as f64 + 1.0, "Step of the recording"));
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
        let to = ((p.x - r.left()) / r.width().max(1.0) * last).round().clamp(0.0, last.min(len as f32 - 1.0)) as u32;
        if to != step {
            actions.push(Action::Look(When::Step(to)));
        }
    }
}

/// Whether it stopped in a library of Windows that the user's own code has called.
fn out_of_windows(v: &View, story: Option<&Story>) -> bool {
    story.and_then(|s| s.blame).is_some_and(|n| n > 0) && v.ip().is_some_and(|ip| story::theirs(v, ip))
}

/// The row in Breakpoints that passes exceptions with this code on.
fn ignored(v: &View, code: u32) -> Option<u32> {
    v.breakpoints.iter().find(|b| b.spec.trigger == Trigger::Throw(code) && b.spec.then == Then::Pass && b.spec.enabled).map(|b| b.id)
}

fn ignore(code: u32) -> Action {
    Action::Debug(Command::AddBreakpoint(Breakpoint { trigger: Trigger::Throw(code), then: Then::Pass, ..Breakpoint::at(Place::Anywhere) }))
}

/// A small outlined button that ends at `right`; returns where it begins.
fn text_button(ui: &mut Ui, right: f32, y: f32, label: &str, name: &str, tip: &str, act: impl FnOnce()) -> f32 {
    let g = ui.painter().layout_no_wrap(label.into(), medium(11.5), TEXT());
    let size = g.size() + vec2(20.0, 8.0);
    let r = Rect::from_min_size(pos2(right - size.x, y - size.y / 2.0), size);
    let resp = ui.interact(r, Id::unique(("debug-text", name)), Sense::click());
    let t = anim::hover(ui.ctx(), resp.id, resp.hovered());
    ui.painter().rect(r, 7.0, fade(HOVER(), t), Stroke::new(1.0, mix(LINE_STRONG(), FAINT(), t)), StrokeKind::Inside);
    ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT());
    ring(ui, r, &resp);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if resp.on_hover_text(tip).clicked() {
        act();
    }
    r.left()
}

#[expect(clippy::too_many_arguments)]
fn more_menu(resp: &Response, own: &mut Controls, v: &View, exception: Option<u32>, look: &Look, front: Option<&Doc>, story: Option<&Story>, attached: bool, when: When, actions: &mut Vec<Action>) {
    let menu = || Popup::menu(resp).show(|ui| {
        ui.set_width(270.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        // About this stop, which is what the menu is opened for if there is something.
        if let Some(want) = story.and_then(|s| s.ask.clone())
            && item(ui, ph::ARROW_BEND_UP_LEFT, "Where the bad value came from", "", None)
        {
            actions.push(Action::WhereFrom(want));
        }
        let learns = look.learn.on;
        let more = front.map(|d| offers::now(&look.on(d), look.story)).unwrap_or_default();
        let mut more = more.into_iter().filter(|c| !matches!(c.act, Action::WhereFrom(_)) && !(learns && matches!(c.act, Action::Probe(Probe::Learn)))).peekable();
        let some = more.peek().is_some();
        let mut learnable = false;
        for c in more {
            learnable |= matches!(c.act, Action::Probe(Probe::Learn));
            if item(ui, ph::LIGHTBULB, &c.label, "", None) {
                actions.push(c.act);
            }
        }
        if let Some(code) = exception {
            if item(ui, ph::ARROW_FAT_LINE_RIGHT, "Pass the exception to the program", "", None) {
                actions.push(Action::Debug(Command::ContinueWithException));
            }
            match ignored(v, code) {
                None if item(ui, ph::BELL_SLASH, "Do not stop for this again", "", None) => actions.push(ignore(code)),
                Some(id) if item(ui, ph::BELL, "Stop for this again", "", None) => actions.push(Action::Debug(Command::RemoveBreakpoint(id))),
                _ => {}
            }
        }
        if some || exception.is_some() {
            gap(ui);
        }
        let all = commands::all();
        let mut offer = |ui: &mut Ui, cmds: &[Cmd]| {
            for d in cmds.iter().filter_map(|c| all.iter().find(|d| d.cmd == *c)) {
                let name = commands::switch(d.cmd, learns, Some(v), false).map_or_else(|| capital(d.name.trim_start_matches("Debug: ")), Into::into);
                if item(ui, d.icon, &name, &d.keys(), allowed(d.cmd, v, attached, when).err()) {
                    actions.push(Action::Run(d.cmd));
                }
            }
        };
        offer(ui, &[Cmd::RunToCursor, Cmd::RunOut, Cmd::RunUntil, Cmd::RunToNew]);
        gap(ui);
        offer(ui, &[Cmd::Record, Cmd::LookBack, Cmd::LookAhead]);
        gap(ui);
        // The same as what is offered above, where that is there.
        offer(ui, if learnable { &[Cmd::NewRound, Cmd::Hold] } else { &[Cmd::Learn, Cmd::NewRound, Cmd::Hold] });
        gap(ui);
        offer(ui, &[Cmd::ModuleAsFile, Cmd::DebugDetach]);
        if let Some(Origin::Launch(l)) = own.state.origin.clone()
            && item(ui, ph::SLIDERS_HORIZONTAL, "Change how it starts…", "", None)
        {
            *own.start = Some(super::Start::Launch(l));
        }
    });
    panes::zoom::steady(&resp.ctx, menu);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_in_plain_words() {
        let say = |status| describe(&View { status, program: "C:/x/demo.exe".into(), ..Default::default() }, false).0;
        assert_eq!(say(Status::Starting), "Starting demo.exe");
        assert_eq!(say(Status::Exited(0)), "Exited with code 0");
        assert_eq!(say(Status::Exited(0xC000_0005)), "Exited with code C0000005, access violation");
        assert_eq!(say(Status::Exited(u32::MAX)), "Exited with code -1");
        assert_eq!(say(Status::Stopped(Reason::Breakpoint(9))), "Stopped at breakpoint");
        // Only one of these was built into the program.
        let module = |path: &str, base| crate::dbg::Module { path: path.into(), base, size: 0x1000, ..Default::default() };
        let trap = |ip| {
            let rip = crate::dbg::Register { name: "rip", group: crate::dbg::Group::General, value: ip, size: 8, changed: false };
            let modules = [module("C:/x/demo.exe", 0x1000), module("C:/Windows/System32/ntdll.dll", 0x8000)].into();
            describe(&View { status: Status::Stopped(Reason::Trap), registers: vec![rip], modules, ..Default::default() }, false).0
        };
        assert_eq!((trap(0x1010).as_str(), trap(0x8010).as_str()), ("Stopped at a breakpoint built into the program", "Stopped at a breakpoint inside Windows"));
        let e = Reason::Exception { code: 0xC000_0005, name: "Access violation".into(), detail: "reading address 0".into(), first_chance: true };
        assert_eq!(say(Status::Stopped(e)), "Access violation reading address 0");
        assert!(!say(Status::Failed("x".into())).contains('x'), "the reason is shown beside it");
    }

    #[test]
    fn only_sensible_commands_are_offered() {
        let v = |status| View { status, ..Default::default() };
        let ok = |cmd, s| allowed(cmd, &v(s), false, When::Now).is_ok();
        assert!(ok(Cmd::DebugPause, Status::Running) && !ok(Cmd::DebugPause, Status::Stopped(Reason::Step)));
        assert!(ok(Cmd::StepInto, Status::Stopped(Reason::Step)) && !ok(Cmd::StepInto, Status::Running));
        assert!(ok(Cmd::DebugStop, Status::Starting) && !ok(Cmd::DebugStop, Status::Exited(0)));
        assert!(ok(Cmd::DebugRestart, Status::Exited(0)) && ok(Cmd::DebugRestart, Status::Failed("".into())));
        assert!(allowed(Cmd::DebugRestart, &v(Status::Running), true, When::Now).is_err());
        // At an earlier stop nothing moves the program, but it can still be ended.
        let at = |cmd, when| allowed(cmd, &v(Status::Stopped(Reason::Step)), false, when).is_ok();
        let past = |cmd| at(cmd, When::Stop(3));
        assert!([Cmd::DebugRun, Cmd::StepInto, Cmd::StepOver, Cmd::StepOut, Cmd::RunToCursor].iter().all(|c| !past(*c)));
        assert!([Cmd::LookBack, Cmd::LookAhead, Cmd::ShowNext, Cmd::DebugStop, Cmd::DebugDetach].iter().all(|c| past(*c)));
        // Its keys walk along the steps of a recording.
        assert!([Cmd::DebugRun, Cmd::StepInto, Cmd::StepOver].iter().all(|c| at(*c, When::Step(5))) && !at(Cmd::StepOut, When::Step(5)));
        assert!(ok(Cmd::Hold, Status::Running), "a thread can be held at any time");
    }
}
