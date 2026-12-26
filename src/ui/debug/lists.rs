//! The tabs that are lists: calls, breakpoints, threads, modules, memory and the log.
use super::{Part, State, Target, names::Eyes, panel::*, stack::until_returned};
use crate::{
    dbg::{Armed, Breakpoint, Command, Entry, Frame, Place, RegionKind, Then, Trigger, View, What, journal::Journal, moment::When},
    re::{call, eval::Naming, phrase::{self, Tone, Word}},
    ui::{
        anim,
        commands::{Cmd, NEEDS, keys_for},
        doc::Action,
        look::{self, Look, Phase},
        panels::common::contains,
        panes, source,
        theme::{self, *},
        themes::Mark,
        widgets::*,
    },
};
use eframe::egui::{self, Align2, Id, Key, Popup, Rect, Role, Sense, Stroke, TextEdit, Ui, WidgetInfo, pos2, vec2};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    time::{Duration, Instant},
};

const ROW: f32 = 20.0;

/// Which rows a filter leaves.
#[derive(Default)]
struct Filter {
    text: String,
    key: Option<([u64; 3], String)>,
    /// `None` while everything is shown. For the log these are always the numbers of its entries.
    rows: Option<VecDeque<u64>>,
    /// What is left to do for the log: entries that had a shorter text in them, and all before a number.
    maybe: VecDeque<u64>,
    left: u64,
}

/// How long a frame may search the log.
const PATIENCE: Duration = Duration::from_millis(4);

impl Lists {
    /// Another moment is shown, which may have the numbers of this one.
    pub(super) fn forget(&mut self) {
        self.calls_for = None;
    }
}

impl Filter {
    /// `of` changes whenever the list does.
    fn apply(&mut self, of: [u64; 3], n: usize, hit: impl Fn(usize, &str) -> bool) {
        let q = self.text.trim().to_ascii_lowercase();
        if self.key.as_ref().is_none_or(|k| k.0 != of || k.1 != q) {
            self.rows = (!q.is_empty()).then(|| (0..n).filter(|&i| hit(i, &q)).map(|i| i as u64).collect());
            self.key = Some((of, q));
        }
    }
    /// The same for the log, which grows at its end and is cut at its start. A hundred thousand lines
    /// are searched once, the newest first and for no longer than `patience` at a time, and then only
    /// what is new. Whether that is all.
    fn follow(&mut self, j: &Journal, eyes: Option<&Eyes>, patience: Duration) -> bool {
        let begun = Instant::now();
        let q = self.text.trim().to_ascii_lowercase();
        let end = j.rows().next_back().map_or(0, |e| e.seq + 1);
        let from = match &self.key {
            Some(([run, end, _], was)) if (*run, was) == (j.run as u64, &q) => *end,
            // A longer text is only where the shorter one was, or where nobody has looked yet.
            Some(([run, end, _], was)) if *run == j.run as u64 && q.contains(was.as_str()) => {
                self.maybe.extend(self.rows.take().unwrap_or_default());
                self.maybe.make_contiguous().sort_unstable();
                self.rows = Some(VecDeque::new());
                *end
            }
            _ => {
                (self.rows, self.maybe, self.left) = (Some(VecDeque::new()), VecDeque::new(), end);
                end
            }
        };
        // Under the names that are shown, and those that are always there.
        let has = |e: &Entry| q.is_empty() || contains(&j.line(e), &q) || contains(&phrase::plain(&words(j, e, eyes)), &q);
        if let Some(rows) = &mut self.rows {
            let first = j.row(0).map_or(0, |e| e.seq);
            let gone = rows.partition_point(|s| *s < first);
            rows.drain(..gone);
            self.maybe.drain(..self.maybe.partition_point(|s| *s < first));
            for e in j.since(from) {
                // The line of a call says how it ended, which is known only now.
                if let What::Return { call, .. } = e.what
                    && let Some(c) = j.get(call)
                {
                    if let Err(i) = rows.binary_search(&call)
                        && has(c)
                    {
                        rows.insert(i, call);
                    }
                } else if has(e) {
                    rows.push_back(e.seq);
                }
            }
            let mut find = |e: &Entry| {
                if !matches!(e.what, What::Return { .. })
                    && let Err(i) = rows.binary_search(&e.seq)
                    && has(e)
                {
                    rows.insert(i, e.seq);
                }
            };
            // Everything is in the empty text, which takes no time.
            let on = || q.is_empty() || begun.elapsed() < patience;
            while let Some(seq) = self.maybe.pop_back() {
                j.get(seq).into_iter().for_each(&mut find);
                if !on() {
                    break;
                }
            }
            if self.maybe.is_empty() && self.left > first {
                let mut older = j.rows().rev().skip_while(|e| e.seq >= self.left);
                self.left = loop {
                    let Some(e) = older.next() else { break first };
                    find(e);
                    if !on() {
                        break e.seq;
                    }
                };
            }
            self.left = self.left.max(first);
        }
        self.key = Some(([j.run as u64, end, 0], q));
        self.maybe.is_empty() && self.left <= j.row(0).map_or(0, |e| e.seq)
    }
    fn len(&self, n: usize) -> usize {
        self.rows.as_ref().map_or(n, VecDeque::len)
    }
    fn at(&self, i: usize) -> usize {
        self.rows.as_ref().map_or(i, |r| r[i] as usize)
    }
}

/// Tells one state of the program from another. An earlier stop has the revision of now.
fn which(v: &View) -> [u64; 3] {
    [v.pid.into(), v.revision, v.stop]
}

#[derive(Default)]
pub struct Lists {
    /// Of the names `State::here` was made from.
    pub(super) revision: u64,
    modules: Filter,
    memory: Filter,
    log: Filter,
    calls: Vec<Call>,
    calls_for: Option<([u64; 3], bool)>,
    /// Name and line of the calls that were seen, for when the program has ended.
    said: HashMap<u64, (Option<String>, Option<String>)>,
    /// Repeated calls are listed one by one.
    unrolled: bool,
}

/// A slim filter above a list, which doubles as its count.
fn filter_row(ui: &mut Ui, rect: Rect, id: &'static str, f: &mut Filter, hint: &str, total: usize, one: &str, many: &str) -> Rect {
    let r = Rect::from_min_size(rect.min, vec2(rect.width(), 24.0));
    let y = r.center().y;
    let shown = f.len(total) as u64;
    let count = if f.rows.is_some() && shown != total as u64 { format!("{} of {}", commas(shown), commas(total as u64)) } else { plural(total as u64, one, many) };
    let edge = text_right(ui, pos2(r.right() - PAD, y), &count, theme::ui(11.0), FAINT());
    let id = panes::id(("debug-filter", id));
    let focus = anim::toggle(ui.ctx(), id.with("focus"), ui.memory(|m| m.has_focus(id)), 0.15);
    ui.painter().text(pos2(r.left() + PAD, y), Align2::LEFT_CENTER, ph::FUNNEL_SIMPLE, icon(12.0), mix(FAINT(), LINK(), focus));
    let inner = Rect::from_min_max(pos2(r.left() + PAD + 18.0, r.top()), pos2(edge - 10.0, r.bottom()));
    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let hint = egui::RichText::new(hint).color(FAINT()).font(theme::ui(12.0));
    u.add(TextEdit::singleline(&mut f.text).id(id).font(theme::ui(12.0)).text_color(TEXT()).hint_text(hint).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).align(Align2::LEFT_CENTER).desired_width(inner.width()));
    ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, LINE()));
    if focus > 0.0 {
        let w = r.width() * focus;
        accent_rect(ui.painter(), Rect::from_min_size(pos2(r.center().x - w / 2.0, r.bottom() - 0.5), vec2(w, 1.0)), 0.0, 0.8);
    }
    rect.with_min_y(r.bottom() + 2.0)
}

fn body(ui: &mut Ui, rect: Rect, id: &str) -> Ui {
    child(ui, rect, ui.clip_rect().intersect(rect), ("debug-list-body", id))
}

// ---------------------------------------------------------------- Calls

#[derive(Clone, PartialEq, Debug)]
enum Call {
    Frame(usize),
    /// This many calls like the one above, left out.
    More(usize),
}

/// Rows for the call stack. Long runs of one function calling itself are folded.
fn fold(frames: &[Frame], unrolled: bool) -> Vec<Call> {
    if unrolled {
        return (0..frames.len()).map(Call::Frame).collect();
    }
    let mut out = vec![];
    let mut i = 0;
    while i < frames.len() {
        let run = frames[i..].iter().take_while(|f| f.ip == frames[i].ip).count();
        out.push(Call::Frame(i));
        if run >= 5 {
            out.push(Call::More(run - 2));
        } else {
            out.extend((i + 1..i + run - (run > 1) as usize).map(Call::Frame));
        }
        if run > 1 {
            out.push(Call::Frame(i + run - 1));
        }
        i += run;
    }
    out
}

pub(super) fn calls(ui: &mut Ui, rect: Rect, eyes: &Eyes, frame: usize, s: &mut State, on: bool, actions: &mut Vec<Action>) {
    let v = eyes.view;
    if v.frames.is_empty() {
        quiet(ui, rect, "No calls to show", "The stack could not be followed from here");
        return;
    }
    let key = (which(v), s.lists.unrolled);
    if s.lists.calls_for != Some(key) {
        s.lists.calls = fold(&v.frames, s.lists.unrolled);
        s.lists.calls_for = Some(key);
    }
    let (rows, mut said) = (std::mem::take(&mut s.lists.calls), std::mem::take(&mut s.lists.said));
    let folds = rows.len() < v.frames.len() || s.lists.unrolled;
    let depth = v.frames.len().to_string().len() as f32;
    let first = s.line.clone();
    // The innermost call stands where the bar says.
    let line = |f: &Frame, n: usize| first.as_ref().filter(|l| n == 0 && l.0 == f.ip).map(|l| l.1.clone()).or_else(|| eyes.line(f.ip, n));
    let mut u = body(ui, rect, "calls");
    list(&mut u, "calls", ROW, rows.len(), false, |ui, r, id, i| {
        let y = r.center().y;
        let x = r.left() + PAD + 2.0 + depth * 7.0 + 10.0;
        let &Call::Frame(n) = &rows[i] else {
            let Call::More(n) = rows[i] else { unreachable!() };
            let text = format!("{} like this", plural(n as u64, "more call", "more calls"));
            let resp = cell(ui, r, id, false, &text);
            text_at(ui, pos2(x, y), &text, theme::ui(11.5), mix(FAINT(), DIM(), resp.hovered() as u8 as f32), r.right() - x);
            if resp.on_hover_text("Click to list every one").clicked() {
                s.lists.unrolled = true;
            }
            return;
        };
        let f = &v.frames[n];
        let (name, at) = match said.get(&f.ip).filter(|_| eyes.doc.is_none()) {
            Some(s) => s.clone(),
            None => (eyes.name(f.ip), line(f, n)),
        };
        if eyes.doc.is_some() {
            said.insert(f.ip, (name.clone(), at.clone()));
        }
        let label = name.clone().unwrap_or_else(|| format!("{:X}", f.ip));
        let resp = cell(ui, r, id, n == frame, format!("Call {n} {label}"));
        text_right(ui, pos2(x - 10.0, y), &n.to_string(), mono(10.5), FAINT());
        // Only where it does not cost the name its room, and addresses for all of them or for none.
        let font = mono(11.5);
        let needs = label.chars().count() as f32 * 7.0 + 110.0;
        let place = at.or_else(|| (r.width() > 330.0).then(|| format!("{:X}", f.ip))).filter(|_| name.is_some() && r.right() - x > needs);
        let edge = place.map_or(r.right() - PAD, |p| text_right(ui, pos2(r.right() - PAD, y), &p, mono(11.0), FAINT()) - 8.0);
        let theirs = eyes.doc.is_some_and(|d| source::theirs(d, f.ip.wrapping_sub((n > 0) as u64)));
        text_at(ui, pos2(x, y), &label, font, if n == frame { TEXT() } else { mix(DIM(), TEXT(), if theirs { 0.0 } else { 0.6 }) }, edge - x);
        let resp = resp.on_hover_ui(|ui| {
            ui.label(egui::RichText::new(&label).font(mono(11.5)).color(TEXT()));
            let ret = if f.ret == 0 { String::new() } else { format!("\nreturns to {:X}", f.ret) };
            ui.label(egui::RichText::new(format!("at {:X}\nstack {:X}{ret}", f.ip, f.sp)).font(mono(11.0)).color(DIM()));
        });
        if resp.clicked() {
            s.pick = Some(n);
            actions.push(Action::GotoAddress(f.ip));
        }
        menu(&resp, |ui| {
            if item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go to this call", "", None) {
                s.pick = Some(n);
                actions.push(Action::GotoAddress(f.ip));
            }
            if item(ui, ph::STACK, "Go to its stack", "", None) {
                actions.push(Action::GotoAddress(f.sp));
            }
            if item(ui, ph::ARROW_LINE_RIGHT, "Run until it returns", "", if !on { Some(eyes.locked) } else { (f.ret == 0).then_some("Nothing is known to call this") }) {
                actions.extend(until_returned(v, n));
            }
            if item(ui, ph::COPY, "Copy address", "", None) {
                actions.push(Action::CopyText(eyes.doc.map_or_else(|| format!("{:X}", f.ip), |d| source::copied(d, f.ip)), "Address copied"));
            }
            if item(ui, ph::COPY_SIMPLE, "Copy the call stack", "", None) {
                let text: String = v.frames.iter().enumerate().take(10_000).map(|(i, f)| format!("{i:3}  {:016X}  {}{}\n", f.ip, eyes.name(f.ip).unwrap_or_default(), line(f, i).map_or(String::new(), |l| format!("  {l}")))).collect();
                actions.push(Action::CopyText(text, "Call stack copied"));
            }
            if folds && item(ui, ph::ROWS, if s.lists.unrolled { "Fold repeated calls" } else { "List every repeated call" }, "", None) {
                s.lists.unrolled = !s.lists.unrolled;
            }
        });
    });
    (s.lists.calls, s.lists.said) = (rows, said);
}

// ---------------------------------------------------------- Breakpoints

/// Whether the selection can be watched, and with what size.
fn watchable(r: &Range<u64>, armed: &[Armed]) -> Result<u8, &'static str> {
    let n = r.end - r.start;
    if !matches!(n, 1 | 2 | 4 | 8) {
        return Err("Select 1, 2, 4 or 8 bytes to watch them");
    }
    if r.start % n != 0 {
        return Err("The processor can only watch bytes that start at a multiple of their size");
    }
    free_register(armed).map(|()| n as u8)
}

pub(in crate::ui) fn free_register(armed: &[Armed]) -> Result<(), &'static str> {
    let used = armed.iter().filter(|b| b.spec.enabled && b.spec.trigger.slot().is_some()).count();
    if used < 4 { Ok(()) } else { Err("All four hardware breakpoints are in use") }
}

/// What it waits for, empty for an instruction that is reached.
pub(in crate::ui) fn kind(t: Trigger) -> String {
    match t {
        Trigger::Execute => String::new(),
        Trigger::ExecuteHardware => "Hardware".into(),
        Trigger::Write(n) => format!("Writes to {}", plural(n as u64, "byte", "bytes")),
        Trigger::ReadWrite(n) => format!("Access to {}", plural(n as u64, "byte", "bytes")),
        Trigger::Touch { write, len } => format!("{} {}", if write { "Writes to" } else { "Access to" }, plural(len as u64, "byte", "bytes")),
        Trigger::Throw(0) => "Any exception".into(),
        Trigger::Throw(code) => format!("Exception {code:X}{}", exception(code).map_or(String::new(), |n| format!(", {n}"))),
        Trigger::Load => "A module loads".into(),
        Trigger::Thread => "A thread starts".into(),
        Trigger::Say => "The program prints a text".into(),
    }
}

fn exception(code: u32) -> Option<&'static str> {
    Some(match code {
        0xC000_0005 => "access violation",
        0xC000_00FD => "stack overflow",
        0xC000_0094 => "division by zero",
        0xC000_001D => "illegal instruction",
        0xE06D_7363 => "C++",
        0xE043_4352 => ".NET",
        0x406D_1388 => "name of a thread",
        0x8000_0003 => "breakpoint",
        _ => return None,
    })
}

/// Things that happen, rather than places that are reached.
fn event(t: Trigger) -> bool {
    matches!(t, Trigger::Throw(_) | Trigger::Load | Trigger::Thread | Trigger::Say)
}

impl Part {
    fn get(self, b: &Breakpoint) -> String {
        match (self, b.trigger) {
            (Part::Condition, _) => source::say::shown(&b.condition).0.into(),
            (Part::Log, _) => source::say::log_shown(&b.log).0.into(),
            (Part::Filter, Trigger::Throw(0)) => String::new(),
            (Part::Filter, Trigger::Throw(code)) => format!("{code:X}"),
            (Part::Filter, _) => b.filter.clone(),
        }
    }
    fn set(self, b: &mut Breakpoint, text: &str) -> Result<(), &'static str> {
        match (self, b.trigger) {
            (Part::Condition, _) => b.condition = source::say::stored(text, self.own(b)),
            (Part::Log, _) => b.log = source::say::log_stored(text, self.own(b)),
            (Part::Filter, Trigger::Throw(_)) => {
                let digits = text.trim_start_matches("0x");
                b.trigger = Trigger::Throw(if text.is_empty() { 0 } else { u32::from_str_radix(digits, 16).map_err(|_| "A code such as C0000005, or nothing for any")? });
            }
            (Part::Filter, _) => b.filter = text.into(),
        }
        Ok(())
    }
    /// Whether it is in the program's words: what is there stays in those it is in, and at a line the
    /// first is in those of its text.
    fn own(self, b: &Breakpoint) -> bool {
        let (text, own) = match self {
            Part::Condition => (&b.condition, source::say::shown(&b.condition).1),
            Part::Log => (&b.log, source::say::log_shown(&b.log).1),
            Part::Filter => return false,
        };
        own || text.is_empty() && b.line.is_some()
    }
    fn hint(self, t: Trigger) -> &'static str {
        match (self, t) {
            (Part::Condition, _) => "Stops only when this is true, such as rcx == 5 && [rsp+8] != 0",
            (Part::Log, _) => "What is written into the log, such as key = {text(rcx)}. Nothing means the arguments",
            (Part::Filter, Trigger::Throw(_)) => "The code of the exception, such as C0000005",
            (Part::Filter, Trigger::Load) => "Part of the name of the module",
            (Part::Filter, _) => "Part of the text",
        }
    }
}

pub(super) fn breakpoints(ui: &mut Ui, rect: Rect, v: &View, eyes: &Eyes, s: &mut State, picked: Option<Range<u64>>, actions: &mut Vec<Action>) {
    let alive = v.alive();
    let ended = (!alive).then_some("The program is not running any more");
    // ---- Adding ----
    let head = Rect::from_min_size(rect.min, vec2(rect.width(), 24.0));
    ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, LINE()));
    let g = ui.painter().layout_no_wrap("Add".into(), medium(11.5), TEXT());
    let b = Rect::from_min_size(pos2(head.right() - PAD - g.size().x - 22.0, head.top() + 1.0), vec2(g.size().x + 28.0, 22.0));
    let resp = ui.interact(b, panes::id("debug-add"), Sense::click());
    let c = mix(DIM(), TEXT(), anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.has_focus()));
    ui.painter().text(pos2(b.left() + 5.0, head.center().y), Align2::LEFT_CENTER, ph::PLUS, icon(11.0), c);
    ui.painter().galley_with_override_text_color(pos2(b.left() + 20.0, head.center().y - g.size().y / 2.0), g, c);
    ring(ui, b, &resp);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add a breakpoint"));
    let at = match &picked {
        Some(r) if r.end - r.start > 1 => format!("{} selected at {:X}", plural(r.end - r.start, "byte", "bytes"), r.start),
        Some(r) => format!("Cursor at {:X}", r.start),
        None => String::new(),
    };
    text_at(ui, pos2(head.left() + PAD, head.center().y), &at, theme::ui(11.5), FAINT(), b.left() - head.left() - PAD - 8.0);
    panes::zoom::steady(ui.ctx(), || Popup::menu(&resp).show(|ui| {
        ui.set_width(270.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let none = "Put the cursor on an address of the program first";
        let start = picked.as_ref().map(|r| r.start);
        let mut add = |t: Trigger| {
            if let Some(va) = start {
                actions.push(Action::Debug(Command::AddBreakpoint(Breakpoint { trigger: t, ..Breakpoint::at(v.place(va)) })));
            }
        };
        let gate = |r: Result<(), &'static str>| ended.or(start.is_none().then_some(none)).or(r.err());
        if item(ui, ph::RECORD, "Stop at the cursor", &keys_for(Cmd::ToggleBreakpoint), gate(Ok(()))) {
            add(Trigger::Execute);
        }
        if item(ui, ph::CPU, "Stop at the cursor, in hardware", "", gate(free_register(&v.breakpoints))) {
            add(Trigger::ExecuteHardware);
        }
        let watch = picked.as_ref().map_or(Err(none), |r| watchable(r, &v.breakpoints));
        let size = watch.unwrap_or(1);
        if item(ui, ph::PENCIL_SIMPLE_LINE, "Stop when these bytes are written", "", gate(watch.map(|_| ()))) {
            add(Trigger::Write(size));
        }
        if item(ui, ph::EYE, "Stop when these bytes are used", "", gate(watch.map(|_| ()))) {
            add(Trigger::ReadWrite(size));
        }
        gap(ui);
        let mut when = |t: Trigger, condition: String| actions.push(Action::Debug(Command::AddBreakpoint(Breakpoint { trigger: t, condition, ..Breakpoint::at(Place::Anywhere) })));
        if item(ui, ph::WARNING_CIRCLE, "Stop at every exception", "", ended) {
            when(Trigger::Throw(0), String::new());
        }
        if let Some(m) = start.and_then(|va| v.module_at(va)).or(v.main())
            && item(ui, ph::WARNING_CIRCLE, &format!("Stop at exceptions in {}", m.name), "", ended)
        {
            when(Trigger::Throw(0), format!("module(caller) == \"{}\"", m.name));
        }
        if item(ui, ph::PACKAGE, "Stop when a module loads", "", ended) {
            when(Trigger::Load, String::new());
        }
        if item(ui, ph::ARROWS_SPLIT, "Stop when a thread starts", "", ended) {
            when(Trigger::Thread, String::new());
        }
        if item(ui, ph::CHAT_TEXT, "Stop when the program prints a text", "", ended) {
            when(Trigger::Say, String::new());
        }
    }));

    let rect = rect.with_min_y(head.bottom() + 2.0);
    if v.breakpoints.is_empty() {
        quiet(ui, rect, "No breakpoints", &format!("{} sets one at the cursor", keys_for(Cmd::ToggleBreakpoint)));
        return;
    }
    let mut u = body(ui, rect, "breakpoints");
    list(&mut u, "breakpoints", 38.0, v.breakpoints.len(), false, |ui, r, id, i| breakpoint(ui, r, id, &v.breakpoints[i], eyes, s, ended, actions));
}

/// In their place, about a program that is only looked at. There the ones that are kept do nothing, and nothing
/// happens to them.
pub(super) fn waiting(ui: &Ui, rect: Rect, v: &View, kept: usize) {
    let n = plural(kept as u64, "breakpoint", "breakpoints");
    match (v.alive(), kept) {
        (true, 0) => quiet(ui, rect, "No breakpoints", NEEDS),
        (true, _) => quiet(ui, rect, &format!("{n} waiting"), "Nothing stops a program that is only looked at. Attach to it to use them"),
        (false, 0) => quiet(ui, rect, "No breakpoints", "The program was only looked at"),
        (false, _) => quiet(ui, rect, &format!("{n} waiting"), "They are as they were. The program was only looked at"),
    }
}

#[expect(clippy::too_many_arguments)]
fn breakpoint(ui: &mut Ui, r: Rect, id: Id, b: &Armed, eyes: &Eyes, s: &mut State, ended: Option<&str>, actions: &mut Vec<Action>) {
    let on = ended.is_none();
    let change = |f: &dyn Fn(&mut Breakpoint)| {
        let mut spec = b.spec.clone();
        f(&mut spec);
        Action::Debug(Command::ChangeBreakpoint(b.id, spec))
    };
    let flip = change(&|p| p.enabled = !p.enabled);
    let edit_it = |ui: &Ui, s: &mut State, part: Part| begin(ui, s, Target::Breakpoint(b.id, part), part.get(&b.spec));
    let editing = s.edit.as_ref().and_then(|e| if let Target::Breakpoint(id, part) = e.what { Some(part).filter(|_| id == b.id) } else { None });
    let trigger = b.spec.trigger;
    let (y1, y2) = (r.top() + 11.0, r.top() + 27.0);
    let label = match (b.address, &b.spec.place) {
        _ if let Some(l) = &b.spec.line => source::short(&l.path, l.line),
        (Some(a), place) => eyes.variable(a).or_else(|| eyes.name(a)).unwrap_or_else(|| if let Place::Path(text) = place { text.clone() } else { format!("{a:X}") }),
        (None, Place::Module(m, rva)) => format!("{m}+{rva:X}"),
        (None, Place::Address(a)) => format!("{a:X}"),
        (None, Place::Export(m, name)) => format!("{m}!{name}"),
        (None, Place::Path(text)) => text.clone(),
        (None, Place::Anywhere) => kind(trigger),
    };
    let keys = [takes(ui, id, Key::Enter), takes(ui, id, Key::Delete), takes(ui, id, Key::Space)];
    let resp = cell(ui, r, id, false, format!("Breakpoint {label}"));

    // ---- Enable ----
    let dot = Rect::from_center_size(pos2(r.left() + PAD + 6.0, y1), vec2(20.0, 20.0));
    let t = ui.interact(dot, id.with("on"), if on { Sense::click() } else { Sense::hover() });
    let lit = anim::toggle(ui.ctx(), id.with("lit").with(b.id), b.spec.enabled, 0.14);
    let broken = !b.error.is_empty();
    // The engine only knows that it could not be read.
    let why = || source::say::wrong(eyes.doc.filter(|_| source::say::shown(&b.spec.condition).1)?, &b.spec.place, &source::say::shown(&b.spec.condition).0, false);
    let error = if broken { why().unwrap_or_else(|| b.error.clone()) } else { String::new() };
    world().mark(ui.painter(), dot.center(), Mark::Switch { lit, hovered: t.hovered(), broken });
    t.widget_info(|| WidgetInfo::selected(Role::CheckBox, on, b.spec.enabled, format!("Enable {label}")));
    if t.on_hover_text(if b.spec.enabled { "Turn off" } else { "Turn on" }).clicked() || (keys[2] && on) {
        actions.push(flip.clone());
    }

    // ---- First line: where, how often ----
    let left = r.left() + PAD + 22.0;
    let bin = Rect::from_center_size(pos2(r.right() - PAD - 8.0, y1 + 1.0), vec2(20.0, 20.0));
    let remove = ui.interact(bin, id.with("delete"), if on { Sense::click() } else { Sense::hover() });
    let near = resp.contains_pointer() || resp.has_focus() || remove.has_focus();
    let mut edge = r.right() - PAD;
    if near {
        ui.painter().text(bin.center(), Align2::CENTER_CENTER, ph::TRASH, icon(13.0), if remove.hovered() && on { TEXT() } else { FAINT() });
    }
    edge -= 22.0;
    remove.widget_info(|| WidgetInfo::labeled(Role::Button, on, format!("Delete {label}")));
    if remove.on_hover_text(ended.unwrap_or("Delete")).clicked() || (keys[1] && on) {
        actions.push(Action::Debug(Command::RemoveBreakpoint(b.id)));
    }
    if b.hits > 0 {
        edge = text_right(ui, pos2(edge, y1), &plural(b.hits, "hit", "hits"), theme::ui(11.0), FAINT()) - 8.0;
    }
    let x = text_at(ui, pos2(left, y1), &label, mono(11.5), if b.spec.enabled { TEXT() } else { FAINT() }, edge - left);
    if let Some(a) = b.address
        && edge - x > 110.0
        && label != format!("{a:X}")
    {
        text_at(ui, pos2(x + 10.0, y1), &format!("{a:X}"), mono(11.0), FAINT(), 110.0);
    }

    // ---- Second line: what it waits for ----
    let line = Rect::from_min_max(pos2(left, r.top() + 18.0), pos2(r.right() - PAD, r.bottom() - 1.0));
    if let Some(part) = editing {
        let text = &mut s.edit.as_mut().unwrap().text;
        let mut spec = b.spec.clone();
        let own = part.own(&b.spec);
        let wrong = part.set(&mut spec, text.trim()).err().map(String::from);
        let wrong = wrong.or_else(|| source::say::wrong(eyes.doc.filter(|_| own && !text.trim().is_empty())?, &b.spec.place, text, part == Part::Log));
        let hint = match part {
            Part::Condition if own => "In the program's words, where 12 is decimal, such as i == 12",
            Part::Log if own => "In the program's words, such as pass {i}. Nothing means the arguments",
            _ => part.hint(trigger),
        };
        match edit(ui, line.expand2(vec2(5.0, 0.0)), text, 11.5, wrong.as_deref(), hint) {
            Typed::More => {}
            Typed::Cancel => s.edit = None,
            Typed::Enter => {
                if spec != b.spec {
                    actions.push(Action::Debug(Command::ChangeBreakpoint(b.id, spec)));
                }
                s.edit = None;
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        return;
    }
    let mut x = left;
    let what = if b.spec.lost { "Its line has changed".into() } else if b.spec.place == Place::Anywhere { String::new() } else { kind(trigger) };
    let small = theme::ui(11.5);
    let then = match b.spec.then {
        Then::Stop => "",
        Then::Log => "Logs",
        Then::Pass => "Passed to the program",
    };
    for word in [what.as_str(), if b.spec.once { "Once" } else { "" }, then] {
        if !word.is_empty() {
            x = text_at(ui, pos2(x, y2), word, small.clone(), DIM(), line.right() - x) + 10.0;
        }
    }
    let has = !b.spec.condition.is_empty();
    // Each of the texts can be clicked and typed over. What is not there yet is offered on the row
    // under the pointer.
    let parts = [
        (Part::Log, b.spec.then == Then::Log, "", "the arguments", "Log text of"),
        (Part::Filter, event(trigger) && trigger != Trigger::Thread, if matches!(trigger, Trigger::Throw(_)) { "code " } else { "with " }, if matches!(trigger, Trigger::Throw(_)) { "Only one code" } else { "Only with a name" }, "Filter of"),
        (Part::Condition, true, "if ", "Add a condition", "Condition of"),
    ];
    let parts = parts.map(|p| if p.0 == Part::Filter && trigger == Trigger::Say { (p.0, p.1, p.2, "Only with a text", p.4) } else { p });
    let mut any = false;
    // The menu is that of the whole row, whatever part of it is under the pointer.
    let mut all = resp.clone();
    for (part, there, before, prompt, name) in parts {
        let text = part.get(&b.spec);
        let last = part == Part::Condition;
        // The code of an exception is in its name already.
        let said = !text.is_empty() && !(part == Part::Filter && matches!(trigger, Trigger::Throw(_)));
        let shown = said || part == Part::Log || on && near && text.is_empty() && !broken || last && broken;
        let room = if broken && has { line.width() * 0.5 - (x - left) } else { line.right() - x };
        if !there || !shown || room < 24.0 {
            continue;
        }
        any = true;
        let words = if said { text.as_str() } else if last && broken { "" } else { prompt };
        let x1 = if said { text_at(ui, pos2(x, y2), before, small.clone(), FAINT(), 40.0) } else { x };
        let g = galley(ui, words, if said { mono(11.0) } else { small.clone() }, FAINT(), (room - (x1 - x)).max(10.0));
        let end = if last { line.right() } else { x1 + g.size().x };
        let click = ui.interact(Rect::from_min_max(pos2(x, line.top()), pos2(end.max(x), line.bottom())), id.with(name), if on { Sense::click() } else { Sense::hover() });
        let c = if click.hovered() && on { TEXT() } else if said { DIM() } else { FAINT() };
        ui.painter().galley_with_override_text_color(pos2(x1, y2 - g.size().y / 2.0), g.clone(), c);
        click.widget_info(|| WidgetInfo::labeled(Role::Button, on, format!("{name} {label}")));
        let tip = match part {
            Part::Condition if broken => error.as_str(),
            Part::Condition => ended.unwrap_or("Stops only when the condition is true. Click to change it"),
            _ => ended.unwrap_or(part.hint(trigger)),
        };
        all |= click.clone();
        if click.on_hover_text(tip).clicked() {
            edit_it(ui, s, part);
        }
        x = x1 + g.size().x + if words.is_empty() { 0.0 } else { 10.0 };
    }
    if broken {
        text_at(ui, pos2(x, y2), &error, small.clone(), ERROR(), line.right() - x);
    } else if !any && x == left {
        let say = match (&b.spec.place, b.address) {
            (Place::Anywhere, _) | (_, Some(_)) => "Stops every time",
            (Place::Path(_), None) => "Its path leads nowhere yet",
            _ => "Waits for its module to load",
        };
        text_at(ui, pos2(x, y2), say, small.clone(), FAINT(), line.right() - x);
    }

    if keys[0] && on {
        edit_it(ui, s, Part::Condition);
    } else if resp.clicked()
        && let Some(a) = b.address
    {
        actions.push(Action::GotoAddress(a));
    }
    menu(&all, |ui| {
        if item(ui, ph::PENCIL_SIMPLE, if has { "Change condition" } else { "Add a condition" }, "Enter", ended) {
            edit_it(ui, s, Part::Condition);
        }
        let ways = [(Then::Stop, ph::HAND_PALM, "Stop here"), (Then::Log, ph::SCROLL, "Log and go on"), (Then::Pass, ph::ARROW_FAT_LINE_RIGHT, "Pass to the program")];
        for (then, glyph, what) in ways {
            if then != b.spec.then && (then != Then::Pass || matches!(trigger, Trigger::Throw(_))) && item(ui, glyph, what, "", ended) {
                actions.push(change(&|p| p.then = then));
            }
        }
        if item(ui, ph::POWER, if b.spec.enabled { "Turn off" } else { "Turn on" }, "Space", ended) {
            actions.push(flip.clone());
        }
        if item(ui, ph::NUMBER_CIRCLE_ONE, if b.spec.once { "Keep after the first hit" } else { "Remove after the first hit" }, "", ended) {
            actions.push(change(&|p| p.once = !p.once));
        }
        if let Some(a) = b.address
            && item(ui, ph::COPY, "Copy address", "", None)
        {
            actions.push(Action::CopyText(format!("{a:X}"), "Address copied"));
        }
        if item(ui, ph::TRASH, "Delete", "Delete", ended) {
            actions.push(Action::Debug(Command::RemoveBreakpoint(b.id)));
        }
    });
}

// ----------------------------------------------- Threads, modules, memory

pub(super) fn threads(ui: &mut Ui, rect: Rect, v: &View, eyes: &Eyes, actions: &mut Vec<Action>) {
    let on = v.stopped();
    // Where a thread is now can only be told while it stands. Without the debugger there is where it began.
    let began = v.looks;
    if v.threads.is_empty() {
        quiet(ui, rect, "No threads yet", "They are listed as they start");
        return;
    }
    let mut u = body(ui, rect, "threads");
    list(&mut u, "threads", ROW, v.threads.len(), false, |ui, r, id, i| {
        let t = &v.threads[i];
        let y = r.center().y;
        // None is looked at where none stands.
        let here = t.id == v.thread && !began;
        let resp = cell(ui, r, id, here, format!("Thread {}", t.id));
        text_at(ui, pos2(r.left() + PAD, y), &t.id.to_string(), mono(11.5), if here { TEXT() } else { mix(DIM(), TEXT(), 0.6) }, 60.0);
        let mut edge = r.right() - PAD;
        // Said in the row, since it is why nothing goes on.
        let state = match t.waits {
            _ if t.held => ("Held".into(), LINK()),
            Some(id) => (format!("Waits for {id}"), WARN()),
            None if t.suspended => ("Suspended".into(), FAINT()),
            None => (String::new(), FAINT()),
        };
        if !state.0.is_empty() {
            edge = text_right(ui, pos2(edge, y), &state.0, theme::ui(11.0), state.1) - 10.0;
        }
        let mut x = r.left() + PAD + 56.0;
        if !t.name.is_empty() {
            x = text_at(ui, pos2(x, y), &t.name, theme::ui(12.0), if here { TEXT() } else { mix(DIM(), TEXT(), 0.4) }, (edge - x) * 0.6) + 10.0;
        }
        let place = eyes.name(t.ip).unwrap_or_else(|| format!("{:X}", t.ip));
        text_at(ui, pos2(x, y), &place, mono(11.0), if t.name.is_empty() { DIM() } else { FAINT() }, edge - x);
        let resp = resp.on_hover_text(if began { "Where it began. Click to go there" } else if on { "Click to look at this thread" } else { "Pause the program to look at this thread" });
        if resp.clicked() && (on || began) {
            if !here && on {
                actions.push(Action::Debug(Command::SelectThread(t.id)));
            }
            actions.push(Action::GotoAddress(t.ip));
        }
        menu(&resp, |ui| {
            if item(ui, ph::ARROW_BEND_DOWN_RIGHT, if began { "Go to where it began" } else { "Go to its instruction" }, "", None) {
                actions.push(Action::GotoAddress(t.ip));
            }
            let ended = (!v.alive()).then_some("The program is not running any more");
            if !began && item(ui, if t.held { ph::PLAY } else { ph::HAND_PALM }, if t.held { "Let this thread run again" } else { "Hold this thread" }, "", ended) {
                actions.push(Action::Debug(Command::Hold(t.id, !t.held)));
            }
            if let Some(id) = t.waits.filter(|_| !began)
                && item(ui, ph::ARROWS_SPLIT, &format!("Look at thread {id}, which it waits for"), "", (!on).then_some("Pause the program first"))
            {
                actions.push(Action::Debug(Command::SelectThread(id)));
            }
            if item(ui, ph::DATABASE, "Go to its TEB", "", (t.teb == 0).then_some("Its address is not known")) {
                actions.push(Action::GotoAddress(t.teb));
            }
            if item(ui, ph::COPY, "Copy thread id", "", None) {
                actions.push(Action::CopyText(t.id.to_string(), "Thread id copied"));
            }
        });
    });
}

pub(super) fn modules(ui: &mut Ui, rect: Rect, v: &View, s: &mut State, actions: &mut Vec<Action>) {
    if v.modules.is_empty() {
        quiet(ui, rect, "No modules yet", "They are listed as they load");
        return;
    }
    let ip = v.ip().unwrap_or(0);
    let f = &mut s.lists.modules;
    f.apply(which(v), v.modules.len(), |i, q| contains(&v.modules[i].name, q) || contains(&v.modules[i].path.to_string_lossy(), q));
    let rect = filter_row(ui, rect, "modules", f, "Filter by name or folder", v.modules.len(), "module", "modules");
    let mut u = body(ui, rect, "modules");
    list(&mut u, "modules", ROW, f.len(v.modules.len()), false, |ui, r, id, i| {
        let m = &v.modules[f.at(i)];
        let y = r.center().y;
        let here = (m.base..m.base + m.size).contains(&ip);
        let resp = cell(ui, r, id, false, format!("Module {}", m.name));
        let mut edge = text_right(ui, pos2(r.right() - PAD, y), &size(m.size), theme::ui(11.0), FAINT()).min(r.right() - PAD - 52.0) - 8.0;
        edge = text_right(ui, pos2(edge, y), &format!("{:X}", m.base), mono(11.0), DIM()) - 10.0;
        let x = r.left() + PAD;
        let x = text_at(ui, pos2(x, y), &m.name, theme::ui(12.0), if here { TEXT() } else { mix(DIM(), TEXT(), 0.55) }, edge - x) + 12.0;
        if edge - x > 90.0 {
            let folder = m.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
            text_at(ui, pos2(x, y), &folder, theme::ui(11.0), FAINT(), edge - x);
        }
        let resp = resp.on_hover_text(m.path.display().to_string());
        if resp.clicked() {
            actions.push(Action::GotoAddress(m.base));
        }
        menu(&resp, |ui| {
            if item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go to its start", "", None) {
                actions.push(Action::GotoAddress(m.base));
            }
            if item(ui, ph::FILE, "Open the file", "", m.path.as_os_str().is_empty().then_some("Its file is not known")) {
                actions.push(Action::Open(m.path.clone()));
            }
            if item(ui, ph::COPY, "Copy address", "", None) {
                actions.push(Action::CopyText(format!("{:X}", m.base), "Address copied"));
            }
            if item(ui, ph::COPY_SIMPLE, "Copy path", "", None) {
                actions.push(Action::CopyText(m.path.display().to_string(), "Path copied"));
            }
        });
    });
}

fn owner(v: &View, i: usize, sp: u64) -> (&'static str, String) {
    let r = &v.regions[i];
    let kind = match r.kind {
        RegionKind::Image => "Image",
        RegionKind::Mapped => "Mapped",
        RegionKind::Private => "Private",
        RegionKind::Stack if r.range.contains(&sp) => "This stack",
        RegionKind::Stack => "Stack",
        RegionKind::Heap => "Heap",
    };
    let name = if r.kind == RegionKind::Image { v.module_at(r.range.start).map(|m| m.name.clone()) } else { None };
    (kind, name.unwrap_or_default())
}

pub(super) fn memory(ui: &mut Ui, rect: Rect, v: &View, s: &mut State, actions: &mut Vec<Action>) {
    if v.regions.is_empty() {
        quiet(ui, rect, "No memory map yet", if v.looks { "It is being read" } else { "It is read when the program stops" });
        return;
    }
    let sp = v.sp().unwrap_or(0);
    let access = |i: usize| {
        let r = &v.regions[i];
        [(r.read, 'r'), (r.write, 'w'), (r.exec, 'x')].map(|(on, c)| if on { c } else { '-' }).iter().collect::<String>()
    };
    let f = &mut s.lists.memory;
    f.apply(which(v), v.regions.len(), |i, q| {
        let (kind, name) = owner(v, i, sp);
        let r = &v.regions[i];
        // An address finds the region it is in.
        let inside = u64::from_str_radix(q.trim_start_matches("0x"), 16).is_ok_and(|a| r.range.contains(&a));
        inside || contains(kind, q) || contains(&name, q) || access(i).contains(q) || format!("{:x}", r.range.start).starts_with(q)
    });
    let rect = filter_row(ui, rect, "memory", f, "Filter by module, kind, access or address", v.regions.len(), "region", "regions");
    let digits = if v.arch.ptr_size() == 8 { 12 } else { 8 };
    let mut u = body(ui, rect, "memory");
    list(&mut u, "memory", ROW, f.len(v.regions.len()), false, |ui, row, id, i| {
        let n = f.at(i);
        let r = &v.regions[n];
        let y = row.center().y;
        let resp = cell(ui, row, id, false, format!("Region {:X}", r.range.start));
        let x = text_at(ui, pos2(row.left() + PAD, y), &format!("{:0digits$X}", r.range.start), mono(11.5), mix(DIM(), TEXT(), 0.6), 120.0) + 12.0;
        // Memory that can be written and run is where unpacked code turns up.
        let risky = r.write && r.exec;
        for (k, c) in access(n).chars().enumerate() {
            let color = if c == '-' { mix(FAINT(), BG(), 0.5) } else if risky { WARN() } else { DIM() };
            ui.painter().text(pos2(x + k as f32 * 7.0, y), Align2::LEFT_CENTER, c, mono(11.5), color);
        }
        let x = x + 34.0;
        let edge = text_right(ui, pos2(row.right() - PAD, y), &size(r.range.end - r.range.start), theme::ui(11.0), FAINT()) - 10.0;
        let (kind, name) = owner(v, n, sp);
        let x = text_at(ui, pos2(x, y), if name.is_empty() { kind } else { &name }, theme::ui(12.0), if name.is_empty() { DIM() } else { mix(DIM(), TEXT(), 0.5) }, edge - x) + 8.0;
        if r.guard && edge - x > 40.0 {
            text_at(ui, pos2(x, y), "Guard", theme::ui(11.0), FAINT(), edge - x);
        }
        let resp = resp.on_hover_ui(|ui| {
            ui.label(egui::RichText::new(format!("{:X} to {:X}", r.range.start, r.range.end)).font(mono(11.5)).color(TEXT()));
            if risky {
                ui.label(egui::RichText::new("Can be written and run: unpacked or generated code often lives in memory like this").font(theme::ui(11.5)).color(DIM()));
            }
        });
        if resp.clicked() {
            actions.push(Action::GotoAddress(r.range.start));
        }
        menu(&resp, |ui| {
            if item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go to its start", "", None) {
                actions.push(Action::GotoAddress(r.range.start));
            }
            if item(ui, ph::COPY, "Copy address", "", None) {
                actions.push(Action::CopyText(format!("{:X}", r.range.start), "Address copied"));
            }
        });
    });
}

/// What a line of the log says, with what can be followed in it, and how loud it is.
fn words(j: &Journal, e: &Entry, eyes: Option<&Eyes>) -> Vec<Word> {
    let tone = match e.what {
        What::Call { to, .. } => {
            let sig = eyes.and_then(|x| x.ev?.sig(to.address(&j.modules)));
            return call::say(e, j.returned(e.seq), sig.as_deref(), false);
        }
        What::Threw { .. } => Tone::Bad,
        What::Module { .. } | What::Thread { .. } | What::Stopped(_) => Tone::Quiet,
        _ => Tone::Plain,
    };
    let line = j.line(e);
    let at = e.at.address(&j.modules);
    // The name of the place, where the line itself is not a text of the program. It is no link of its
    // own, since the whole row leads there.
    if !matches!(e.what, What::Logged { .. } | What::Said(_) | What::Module { .. })
        && let Some((before, after)) = line.split_once(&e.at.text(&j.modules))
        && let Some(name) = eyes.filter(|_| at != 0).and_then(|x| x.name(at))
    {
        let words = [Word::new(before, tone), Word::new(name, Tone::Name), Word::new(after, tone)];
        return words.into_iter().filter(|w| !w.text.is_empty()).collect();
    }
    vec![Word::new(line, tone)]
}

/// The run by time. `eyes` is `None` when the program is gone for good.
pub(super) fn log(ui: &mut Ui, rect: Rect, look: &Look, eyes: Option<&Eyes>, s: &mut State, actions: &mut Vec<Action>) {
    let j = look.journal;
    if j.is_empty() {
        if look.looks() {
            return quiet(ui, rect, "Nothing logged", NEEDS);
        }
        quiet(ui, rect, "Nothing logged yet", "Debug messages, loaded modules and exceptions show up here");
        return;
    }
    let f = &mut s.lists.log;
    let all = f.follow(j, eyes, PATIENCE);
    if !all {
        ui.ctx().request_repaint();
    }
    let n = f.len(0);
    let entry = |f: &Filter, i: usize| j.get(*f.rows.as_ref()?.get(i)?);
    let searched = !f.text.trim().is_empty();
    // Lines that only end a call are not shown, so nobody knows how many there are in all.
    let rect = filter_row(ui, rect, "log", f, "Filter the log", n, "line", "lines");
    if n == 0 {
        quiet(ui, rect, if all { "No line has this in it" } else { "Searching" }, "");
        return;
    }
    let shown = look.moment.filter(|m| m.when != When::Now).map(|m| m.view.stop);
    let mut u = body(ui, rect, "log");
    // Follows the newest line until the user scrolls up.
    list(&mut u, "log", 18.0, n, true, |ui, r, id, i| {
        let Some(e) = entry(f, i) else { return };
        let words = words(j, e, eyes);
        let text = phrase::plain(&words);
        let y = r.center().y;
        let resp = cell(ui, r, id, false, text.as_str());
        if shown == Some(e.stop) {
            // The moment that everything else shows.
            ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(1.0, 1.0), vec2(1.5, r.height() - 2.0)), 0.0, LINK());
        }
        let mut edge = r.right() - PAD;
        if e.times > 1 || e.at_least {
            edge = text_right(ui, pos2(edge, y), &format!("{} times{}", commas(e.times as u64), if e.at_least { " or more" } else { "" }), theme::ui(11.0), FAINT()) - 8.0;
        }
        let left = r.left() + PAD;
        let known = eyes.is_some();
        if let Some(link) = phrase(ui, id.with("words"), pos2(left, y), &words, 11.0, edge - left).filter(|_| known) {
            actions.push(look::follow(link));
        }
        let place = e.at.address(&j.modules);
        // Said by hexed itself, or by nobody in particular.
        let somewhere = place != 0;
        let stopped = look.phase == Phase::Stopped;
        let when = (stopped && look.past.stops.iter().any(|p| p.stop == e.stop)).then_some(When::Stop(e.stop));
        let resp = resp.on_hover_ui(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(egui::RichText::new(&text).font(mono(11.5)).color(TEXT()));
            let secs = e.micros as f64 / 1e6;
            let mut about = vec![format!("{secs:.3} s after the start")];
            if e.thread != 0 {
                about.push(format!("thread {}", e.thread));
            }
            if somewhere {
                about.push(eyes.and_then(|x| x.name(place)).unwrap_or_else(|| e.at.text(&j.modules)));
            }
            ui.label(egui::RichText::new(about.join(", ")).font(theme::ui(11.5)).color(DIM()));
            if known && somewhere {
                let go = if when.is_some() { "Click to go there and to that moment" } else { "Click to go there" };
                ui.label(egui::RichText::new(go).font(theme::ui(11.5)).color(DIM()));
            }
        });
        let no = if !known { Some("The program is gone") } else { (!somewhere).then_some("It belongs to no place") };
        if resp.clicked() && no.is_none() {
            actions.push(Action::GotoSpot(e.at, when));
        }
        menu(&resp, |ui| {
            if item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go to its place", "", no) {
                actions.push(Action::GotoSpot(e.at, None));
            }
            if item(ui, ph::CLOCK_COUNTER_CLOCKWISE, "Go to that moment", "", when.is_none().then_some(if stopped { "That stop is no longer known" } else { "Pause the program first" })) {
                actions.extend(when.map(Action::Look));
            }
            if item(ui, ph::NOTE_PENCIL, "Keep as note", "", no) {
                actions.push(Action::KeepNote(place, text.clone()));
            }
            if item(ui, ph::COPY, "Copy line", "", None) {
                actions.push(Action::CopyText(text.clone(), "Line copied"));
            }
            if item(ui, ph::COPY_SIMPLE, if searched { "Copy matching lines" } else { "Copy the whole log" }, "", (!all).then_some("Still searching")) {
                let line = |i| entry(f, i).map(|e| format!("{}\n", j.line(e)));
                actions.push(Action::CopyText((0..n).filter_map(line).collect(), "Log copied"));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbg::{Batch, Entry, Spot};

    #[test]
    fn recursion_is_folded() {
        let f = |ip| Frame { ip, ..Default::default() };
        let deep: Vec<Frame> = std::iter::once(f(1)).chain((0..5000).map(|_| f(2))).chain([f(3), f(4), f(4)]).collect();
        assert_eq!(fold(&deep, false), [Call::Frame(0), Call::Frame(1), Call::More(4998), Call::Frame(5000), Call::Frame(5001), Call::Frame(5002), Call::Frame(5003)]);
        assert_eq!(fold(&deep, true).len(), deep.len());
        assert_eq!(fold(&[f(1), f(1), f(1)], false), [Call::Frame(0), Call::Frame(1), Call::Frame(2)]);
        assert!(fold(&[], false).is_empty());
    }

    /// Rows of the log are found again when it grows, is cut, or starts over with the same numbers.
    #[test]
    fn a_filter_follows_the_log() {
        let batch = |first: u64, lines: &[&str]| Batch { entries: (first..).zip(lines).map(|(i, l)| Entry::of(i, Spot::bare(0), What::Said(l.to_string()))).collect(), ..Default::default() };
        let mut j = Journal::default();
        let mut f = Filter { text: "key".into(), ..Default::default() };
        let mut rows = |j: &Journal| {
            assert!(f.follow(j, None, Duration::MAX));
            f.rows.clone().unwrap()
        };
        j.push(&batch(0, &["a key", "a door", "another key"]));
        assert_eq!(rows(&j), [0, 2]);
        j.push(&batch(3, &["a lock", "last key"]));
        assert_eq!(rows(&j), [0, 2, 4]);
        // The next run may have as many entries as this one had.
        j.started();
        j.push(&batch(0, &["a door", "the key", "a door", "a door", "a door"]));
        assert_eq!(rows(&j), [1]);
        j.push(&batch(5, &vec!["key"; 100_000]));
        assert_eq!((rows(&j).len(), rows(&j)[0]), (100_000, 5));
        // How a call ended is part of its line.
        let call = What::Call { to: Spot::bare(0), name: Some("open".into()), args: [0; 6], kinds: Default::default(), texts: [].into() };
        let returned = What::Return { call: 200_000, value: 0xBAD, kind: Default::default(), error: 0 };
        let mut f = Filter { text: "bad".into(), ..Default::default() };
        j.push(&Batch { entries: vec![Entry::of(200_000, Spot::bare(0), call)], ..Default::default() });
        f.follow(&j, None, Duration::MAX);
        j.push(&Batch { entries: vec![Entry::of(200_001, Spot::bare(0), returned)], ..Default::default() });
        f.follow(&j, None, Duration::MAX);
        // So the call is the one line there is, and the return none of its own.
        assert_eq!(f.rows.unwrap(), [200_000]);
    }

    #[test]
    fn a_long_log_is_searched_bit_by_bit() {
        let mut j = Journal::default();
        let say = |i: u64| Entry::of(i, Spot::bare(0), What::Said(if i % 10 == 3 { format!("key {i}") } else { format!("door {i}") }));
        j.push(&Batch { entries: (0..50_000).map(say).collect(), ..Default::default() });
        let mut f = Filter::default();
        assert!(f.follow(&j, None, Duration::ZERO) && f.len(0) == 50_000, "without a text there is nothing to search");
        // The newest come first, and new ones are found while the old ones are still searched.
        f.text = "ke".into();
        for _ in 0..200 {
            assert!(!f.follow(&j, None, Duration::ZERO));
        }
        let some = f.rows.clone().unwrap();
        assert!(some.len() == 20 && some[0] > 49_700, "{some:?}");
        j.push(&Batch { entries: (50_000..50_010).map(say).collect(), ..Default::default() });
        f.follow(&j, None, Duration::ZERO);
        assert_eq!(f.rows.as_ref().unwrap().back(), Some(&50_003));
        // Typing on keeps what was done, and in the end nothing is missing.
        f.text = "key 4".into();
        let before = f.left;
        assert!(!f.follow(&j, None, Duration::ZERO) && f.left == before && !f.maybe.is_empty());
        let mut frames = 0;
        while !f.follow(&j, None, Duration::from_millis(4)) {
            frames += 1;
        }
        let right: Vec<u64> = (0..50_010).filter(|i| i % 10 == 3 && i.to_string().starts_with('4')).collect();
        assert!(f.rows.clone().unwrap() == right && frames > 0);
        // Taking letters away finds more, and starts again.
        f.text = "ke".into();
        assert!(f.follow(&j, None, Duration::MAX) && f.len(0) == 5_001);
    }

    #[test]
    fn what_can_be_watched() {
        let armed = |n| (0..n).map(|i| Armed { id: i, spec: Breakpoint { trigger: Trigger::Write(1), ..Breakpoint::at(Place::Address(0)) }, address: None, hits: 0, error: String::new() }).collect::<Vec<_>>();
        assert_eq!(watchable(&(0x100..0x104), &[]), Ok(4));
        assert_eq!(watchable(&(0x101..0x102), &armed(3)), Ok(1));
        assert!(watchable(&(0x102..0x106), &[]).is_err(), "misaligned");
        assert!(watchable(&(0x100..0x103), &[]).is_err());
        assert!(watchable(&(0x100..0x101), &armed(4)).is_err());
    }
}
