//! Values worth keeping an eye on. They are expressions kept with the program's file, in hexed's words
//! or in those of the program. They stand in Variables, and below the flags in Registers while that
//! is not on screen.
use super::{
    State as Panel, Target,
    lists::free_register,
    names::{self, Eyes},
    panel::*,
    registers::hint_color,
};
use crate::{
    core::{
        ask::{Ask, Func, Named, Scope, Value},
        jobs::{self, Job},
    },
    dbg::{
        Breakpoint, Command, Place, Status, Trigger,
        moment::{Moment, When},
    },
    re::source::{
        holds::Thing,
        say::{Said, Say},
    },
    ui::{
        app::App,
        classes,
        commands::{Cmd, keys_for, shortcut_for},
        doc::{Action, Doc},
        look::{Look, Phase},
        panes, session,
        source::{
            say::{self, shown, stored},
            values::{self, Here as Call},
        },
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{Context, EventFilter, Id, Key, Rect, RichText, Sense, Ui, pos2, vec2};
use std::{collections::VecDeque, time::Duration};

/// Shown until more are asked for.
const FEW: usize = 3;
/// Stops of which the values are remembered, as many as can be looked back at.
const STOPS: usize = 500;
const ROW: f32 = 18.0;

type Known = Result<Value, String>;

impl State {
    /// Gives the keyboard to the row that waits for it, once there are so many.
    pub(super) fn hand_over(&mut self, ui: &Ui, rows: usize) {
        if ui.input(|i| i.pointer.any_pressed()) {
            self.next = None;
        }
        if let Some((id, _)) = self.next.take_if(|n| n.1 < rows) {
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}

#[derive(Default)]
pub struct State {
    /// The state of the program that `lines` are of: process, revision, stop, moment, call, names, and
    /// whether the text around it is known.
    pub key: Option<Key7>,
    pub lines: Vec<Line>,
    /// What they were at each stop. Most of memory is not kept, but this is little.
    seen: VecDeque<(u64, Vec<(String, Value)>)>,
    /// More than the first few are shown.
    all: bool,
    /// The one that the next `Action::Keep` takes the place of.
    instead: Option<String>,
    /// The row that gets the keyboard as soon as it is there, unless something else is clicked before.
    next: Option<(Id, usize)>,
    /// What is typed is in the words of the program.
    own: bool,
    /// The last frame in which Variables was drawn, where they stand then.
    pub elsewhere: Option<u64>,
    /// Reads them again while the program runs, and ends when one differs.
    watch: Option<Job<Vec<Known>>>,
}

pub struct Line {
    /// As it is kept.
    pub text: String,
    /// In the program's words, and what it is then.
    pub own: bool,
    pub thing: Option<Thing>,
    ask: Result<Ask, String>,
    /// Where the value lies, if it is one in memory that can be watched, and its size.
    place: Option<(Place, u8)>,
    address: Option<u64>,
    value: Known,
    pub changed: bool,
}

impl State {
    /// Whether they are drawn in Variables. The two can be drawn in any order.
    pub fn stands_elsewhere(&self, ctx: &Context) -> bool {
        self.elsewhere.is_some_and(|f| f + 1 >= ctx.cumulative_frame_nr())
    }
}

impl Line {
    /// Its name, or else what is asked.
    pub fn label(&self) -> String {
        let (text, _) = shown(&self.text);
        let (x, name) = split(&text);
        name.unwrap_or(x).into()
    }
    /// The value on one line, or why there is none.
    pub fn said(&self) -> Result<String, String> {
        match &self.value {
            Ok(Value::Number { v, .. }) => Ok(format!("{v:X}")),
            Ok(Value::Text(t)) => Ok(t.clone()),
            Ok(Value::Nothing) => Ok("not known".into()),
            Err(e) => Err(e.clone()),
        }
    }
    /// What is asked, in the program's words.
    pub fn question(&self) -> Option<String> {
        self.own.then(|| split(&shown(&self.text).0).0.to_string())
    }
}

type Key7 = (u32, u64, u64, When, usize, u64, bool);

/// The expression and the name it was given.
fn split(text: &str) -> (&str, Option<&str>) {
    text.rsplit_once(" as ").map_or((text.trim(), None), |(x, name)| (x.trim(), Some(name.trim())))
}

/// The address in an expression that reads one place in memory and does nothing else, and the size.
fn place(text: &str, pointer: u8) -> Option<(String, u8)> {
    let size = text.split('[').next()?.trim().to_ascii_lowercase();
    let size = if size.is_empty() { pointer } else { 1 << ["byte", "word", "dword", "qword"].iter().position(|s| *s == size)? };
    let inner = text[text.find('[')? + 1..].strip_suffix(']')?;
    let mut depth = 0;
    let whole = inner.chars().all(|c| {
        depth += (c == '[') as i32 - (c == ']') as i32;
        depth >= 0
    });
    (whole && depth == 0).then(|| (inner.trim().into(), size))
}

/// Whether a word can be a name, and is not a number, a register or a word with a meaning.
fn is_name(word: &str) -> bool {
    let stands_in = |a: Ask| a.lower(&|_| Some(Named::Number(1))).is_ok_and(|a| a.text() == "1");
    word.starts_with(|c: char| c.is_alphabetic() || c == '_') && word.chars().all(|c| c.is_alphanumeric() || c == '_') && Ask::parse(word, 64).is_ok_and(stands_in)
}

/// What is wrong with a text that is to be kept.
fn check(text: &str, bits: u32) -> Result<(), String> {
    let (typed, own) = shown(text);
    let (x, name) = split(&typed);
    if own {
        Say::parse(x).map_err(|m| m.text)?;
    } else {
        Ask::parse(x, bits).map_err(|m| m.text)?;
    }
    match name.filter(|n| !is_name(n)) {
        Some(n) => Err(format!("'{n}' cannot be a name")),
        None => Ok(()),
    }
}

/// A moment that knows its modules by name.
struct Here<'a>(&'a Moment);
impl Scope for Here<'_> {
    fn name(&self, name: &str) -> Option<Value> {
        let module = || self.0.view.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name));
        Scope::name(self.0, name).or_else(|| Some(Value::Number { v: module()?.base.into(), bytes: self.0.view.arch.ptr_size() as u8 }))
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        Scope::read(self.0, va, out)
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        self.0.call(what, x)
    }
    fn before(&self) -> Option<&dyn Scope> {
        self.0.before()
    }
}

fn find(ask: &Result<Ask, String>, m: &Moment) -> Known {
    ask.as_ref().map_err(Clone::clone)?.value(&Here(m))
}

/// Work them out for the moment that is shown. Called once per frame, and does something only when
/// that is another one.
pub(super) fn tick(look: &Look, doc: Option<&Doc>, st: &mut State) {
    let Some((m, d)) = look.moment.zip(doc) else { return };
    // The last values stay when the memory is gone.
    if look.phase == Phase::Ended {
        st.watch = None;
        return;
    }
    if look.phase == Phase::Stopped {
        st.watch = None;
    }
    let v = &m.view;
    let call = Call::new(d, m);
    let key = (v.pid, v.revision, v.stop, m.when, m.frame, d.revision, call.is_some());
    if st.key == Some(key) {
        return;
    }
    if st.key.is_some_and(|k| k.0 != v.pid) {
        st.seen.clear();
    }
    (st.key, st.watch) = (Some(key), None);
    let (ev, kept) = (look.on(d), &d.project.kept);
    // Names become numbers the way they do for a stop point that follows a path.
    let lowered = |text: &str| {
        let mut b = Breakpoint::at(Place::Path(text.into()));
        session::lower(&mut b, &ev, d).map_err(|m| m.text)?;
        b.lowered.place.ok_or_else(|| "There is nothing to read here".into())
    };
    let before = st.seen.iter().rev().find(|s| s.0 < v.stop);
    // An outer call may see other values in the same registers.
    let here = st.seen.iter().find(|s| s.0 == v.stop);
    let then = here.filter(|_| m.when != When::Now && m.frame == 0);
    let of = |s: Option<&(u64, Vec<(String, Value)>)>, text: &str| s?.1.iter().find(|k| k.0 == text).map(|k| k.1.clone());
    let lines: Vec<Line> = kept
        .iter()
        .map(|text| {
            if let (typed, true) = shown(text) {
                let said = match &call {
                    Some(c) => c.said(split(&typed).0),
                    None => Err("No source is known here".into()),
                };
                let line = |s: &Said| call.as_ref().unwrap().with(|h| if let Said::Thing(t) = s { values::short(h, d, t) } else { s.line(h) }).unwrap_or_default();
                let value = match &said {
                    // Its memory is not known any more, but what it was then is.
                    Err(_) if m.when != When::Now => of(then, text).ok_or_else(|| "not kept".into()),
                    said => said.as_ref().map(|s| Value::Text(line(s))).map_err(Clone::clone),
                };
                let changed = value.as_ref().ok().zip(of(before, text)).is_some_and(|(a, b)| *a != b && m.frame == 0);
                let thing = if let Ok(Said::Thing(t)) = said { Some(t) } else { None };
                // What always lies in one place is watched there. Another variable is only there for now.
                let size = thing.as_ref().map_or(0, |t| d.know.types.size_of(&t.ty));
                let place = thing.as_ref().and_then(|t| t.at).filter(|_| matches!(size, 1 | 2 | 4 | 8)).map(|va| (v.place(va), size as u8));
                return Line { text: text.clone(), own: true, address: thing.as_ref().and_then(|t| t.at), thing, ask: Err(String::new()), place, value, changed };
            }
            let ask = lowered(split(text).0);
            let place = place(split(text).0, v.arch.ptr_size() as u8);
            let value = match find(&ask, m) {
                Err(_) | Ok(Value::Nothing) if m.when != When::Now => of(then, text).ok_or_else(|| "not kept".into()),
                v => v,
            };
            let address = place.as_ref().and_then(|p| match find(&lowered(&p.0), m) {
                Ok(Value::Number { v, .. }) => Some(v as u64),
                _ => None,
            });
            // What was remembered is that of the innermost call. An outer one can be compared with it only
            // where both see the same.
            let alike = |a: &Value| m.frame == 0 || of(here, text).as_ref() == Some(a);
            let changed = value.as_ref().ok().zip(of(before, text)).is_some_and(|(a, b)| *a != b && alike(a));
            let place = place.map(|(path, size)| (Place::Path(path), size));
            Line { text: text.clone(), own: false, thing: None, ask, place, address, value, changed }
        })
        .collect();
    st.lines = lines;
    // While it runs they are those of no stop.
    if look.phase == Phase::Stopped && m.when == When::Now && m.frame == 0 && !st.lines.is_empty() {
        st.seen.retain(|s| s.0 != v.stop);
        if st.seen.len() == STOPS {
            st.seen.pop_front();
        }
        st.seen.push_back((v.stop, st.lines.iter().filter_map(|l| Some((l.text.clone(), l.value.clone().ok()?))).collect()));
    }
}

/// While the program runs, look at what is shown ten times a second and draw a frame only if
/// something else is there.
pub(super) fn follow(ctx: &Context, st: &mut State, shown: usize, m: &Moment) {
    if let Some(values) = jobs::take(&mut st.watch) {
        st.lines.iter_mut().filter(|l| !l.own).zip(values).for_each(|(l, v)| l.value = v);
    }
    if st.watch.is_some() || shown == 0 {
        return;
    }
    // Variables are those of a stop.
    let all: Vec<_> = st.lines[..shown].iter().filter(|l| !l.own).map(|l| (l.ask.clone(), l.value.clone())).collect();
    if all.is_empty() {
        return;
    }
    let (m, ctx) = (m.clone(), ctx.clone());
    st.watch = Some(Job::spawn(
        move || ctx.request_repaint(),
        move |token| {
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let now: Vec<Known> = all.iter().map(|(ask, _)| find(ask, &m)).collect();
                if token.cancelled() || now.iter().zip(&all).any(|(a, b)| *a != b.1) {
                    return now;
                }
            }
        },
    ));
}

/// Start typing one more, in the words of the program where it has a text.
pub(super) fn add(ui: &Ui, s: &mut Panel, st: &mut State) {
    st.own = st.key.is_some_and(|k| k.6);
    begin(ui, s, Target::Kept(st.lines.len()), String::new());
}

/// Start typing over one.
pub(super) fn change(ui: &Ui, s: &mut Panel, st: &mut State, i: usize) {
    let (text, own) = shown(&st.lines[i].text);
    st.own = own;
    begin(ui, s, Target::Kept(i), text.into());
}

/// Which of them is typed over, if one is.
pub(super) fn typing(s: &Panel) -> Option<usize> {
    if let Some(super::Edit { what: Target::Kept(i), .. }) = s.edit { Some(i) } else { None }
}

pub(super) fn remove(st: &mut State, i: usize, actions: &mut Vec<Action>) {
    st.instead = Some(st.lines[i].text.clone());
    actions.push(Action::Keep(String::new()));
}

/// Draw them where `ui` is, each in a row like that of a register.
pub(super) fn show(ui: &mut Ui, eyes: &Eyes, look: &Look, s: &mut Panel, st: &mut State, actions: &mut Vec<Action>) {
    if st.stands_elsewhere(ui.ctx()) {
        return;
    }
    let n = st.lines.len();
    let open = st.all || n <= FEW || typing(s).is_some_and(|i| i >= FEW);
    let shown = if open { n } else { FEW };
    if look.phase == Phase::Running
        && let Some(m) = look.moment
    {
        follow(ui.ctx(), st, shown, m);
    }
    let slot = |ui: &mut Ui| ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover()).0;
    if n > 0 || typing(s).is_some() {
        ui.add_space(4.0);
        let y = ui.cursor().top();
        ui.painter().hline(ui.max_rect().left() + PAD..=ui.max_rect().right() - PAD, y - 2.0, eframe::egui::Stroke::new(1.0, LINE()));
    }
    let width = ui.available_width();
    // All values begin at one place, as far as their names leave room.
    let longest = st.lines[..shown].iter().map(|l| l.label().chars().count()).max().unwrap_or(0) as f32;
    let column = PAD + (longest * 7.0 + 12.0).clamp(30.0, width * 0.5);
    for i in 0..shown {
        let r = slot(ui);
        if typing(s) == Some(i) {
            field(ui, r, i, panes::id(("debug-kept", i)), eyes, s, st, actions);
        } else {
            row(ui, r, panes::id(("debug-kept", i)), column, i, eyes, look, s, st, actions);
        }
    }
    if typing(s) == Some(n) {
        let r = slot(ui);
        field(ui, r, n, panes::id(("debug-kept", n)), eyes, s, st, actions);
    }
    st.hand_over(ui, shown);
    if n > FEW {
        let r = slot(ui);
        let text = if open { "Show fewer".into() } else { format!("{} more", n - FEW) };
        let resp = cell(ui, r, panes::id("debug-kept-more"), false, if open { "Show fewer watched values".into() } else { format!("{text} watched values") });
        text_at(ui, pos2(r.left() + PAD, r.center().y), &text, theme::ui(11.5), mix(FAINT(), TEXT(), resp.hovered() as u8 as f32 * 0.6), r.width());
        if resp.clicked() {
            st.all = !open;
        }
    }
}

/// The field for one of them, the last being a new one.
#[expect(clippy::too_many_arguments)]
pub(super) fn field(ui: &mut Ui, r: Rect, i: usize, back: Id, eyes: &Eyes, s: &mut Panel, st: &mut State, actions: &mut Vec<Action>) {
    let old = st.lines.get(i).map(|l| l.text.clone());
    // Whose words are read decides what 420 is. That can be changed where there is a choice.
    let language = eyes.doc.zip(eyes.view.ip()).and_then(|(d, ip)| say::language(d, &eyes.view.place(ip)));
    let r = r.shrink2(vec2(PAD - 6.0, 0.0));
    let mut inner = r;
    if let Some(l) = language {
        let (words, tip) = if st.own { (l, format!("{l} words, 420 is decimal")) } else { ("hexed", "hexed's words, 420 is hexadecimal".into()) };
        let g = galley(ui, words, theme::ui(11.0), DIM(), 60.0);
        let b = Rect::from_min_max(pos2(r.right() - g.size().x - 10.0, r.top()), r.max);
        inner.max.x = b.left() - 2.0;
        let resp = ui.interact(b, panes::id("debug-kept-words"), Sense::click());
        ui.painter().galley_with_override_text_color(pos2(b.left() + 5.0, b.center().y - g.size().y / 2.0), g, if resp.hovered() { TEXT() } else { DIM() });
        resp.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, &tip));
        let tab = takes(ui, super::field_id(), Key::Tab);
        if resp.on_hover_text(format!("{tip}. Tab changes it")).clicked() || tab {
            st.own = !st.own;
            ui.memory_mut(|m| m.request_focus(super::field_id()));
        }
    }
    let text = &mut s.edit.as_mut().unwrap().text;
    let kept = stored(text.trim(), st.own);
    let wrong = check(&kept, eyes.view.arch.ptr_size() as u32 * 8).err().filter(|_| !text.trim().is_empty());
    let such = if st.own { "Such as player->health, or that as health" } else { "Such as [[game.exe+12340]+18]+40 as health" };
    let typed = edit(ui, inner, text, 11.5, wrong.as_deref(), such);
    if language.is_some() {
        // Tab stays here, as it changes the words.
        let all = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(super::field_id(), all));
    }
    match typed {
        Typed::More => return,
        Typed::Cancel => {}
        // An empty one is taken away.
        Typed::Enter => {
            if old.is_some() || !text.trim().is_empty() {
                actions.push(Action::Keep(kept));
                st.instead = old;
            }
        }
    }
    s.edit = None;
    // A new one is worked out first.
    st.next = Some((back, i));
}

/// The breakpoint that waits for one of them to change.
fn watched(eyes: &Eyes, l: &Line) -> Option<u32> {
    let (place, _) = l.place.as_ref()?;
    eyes.view.breakpoints.iter().find(|b| !b.spec.quiet && matches!(b.spec.trigger, Trigger::Write(_)) && b.spec.place == *place).map(|b| b.id)
}

#[expect(clippy::too_many_arguments)]
pub(super) fn row(ui: &mut Ui, r: Rect, id: Id, column: f32, i: usize, eyes: &Eyes, look: &Look, s: &mut Panel, st: &mut State, actions: &mut Vec<Action>) {
    let Line { text, place, address, value, changed, .. } = &st.lines[i];
    let line = &st.lines[i];
    let label = line.label();
    let y = r.center().y;
    let said = match value {
        Ok(Value::Number { v, .. }) => format!("{v:X}"),
        Ok(Value::Text(t)) if line.own => t.clone(),
        Ok(Value::Text(t)) => format!("\"{}\"", t.replace(['\t', '\n', '\r'], " ")),
        Ok(Value::Nothing) => "not known".into(),
        Err(e) => e.clone(),
    };
    let on = look.now.is_some_and(|v| matches!(v.status, Status::Stopped(_) | Status::Running));
    let [enter, delete] = [Key::Enter, Key::Delete].map(|k| takes(ui, id, k));
    if ui.memory(|m| m.has_focus(id)) {
        s.watching = Some(id);
        s.value = Some((id, String::new()));
    }
    let stop = s.watching == Some(id) && shortcut_for(Cmd::ToggleBreakpoint).is_some_and(|k| ui.input_mut(|i| i.consume_shortcut(&k)));
    let resp = cell(ui, r, id, false, format!("{label} {said}"));

    let armed = watched(eyes, line);
    if armed.is_some() {
        accent_rect(ui.painter(), Rect::from_center_size(pos2(r.left() + 5.0, y), vec2(5.0, 5.0)), 2.5, 1.0);
    }
    let font = mono(11.5);
    let pink = |c| if *changed { MOVED() } else { c };
    text_at(ui, pos2(r.left() + PAD, y), &label, font.clone(), pink(mix(FAINT(), DIM(), 0.6)), column - PAD - 8.0);
    let x = r.left() + column;
    let room = r.right() - x - 6.0;
    let mut hint = None;
    let mut cut = false;
    if let Ok(Value::Number { v, .. }) = value {
        let end = hex(ui, x, y, *v, 1, &font, pink(mix(DIM(), TEXT(), 0.75))) + 10.0;
        hint = u64::try_from(*v).ok().and_then(|v| s.names.hint(eyes, v));
        if let Some(h) = &hint {
            let room = r.right() - 6.0 - end;
            cut = room < 34.0;
            if !cut {
                let g = galley(ui, &h.text, mono(11.0), hint_color(h), room);
                cut = g.elided;
                ui.painter().galley(pos2(end, y - g.size().y / 2.0), g, DIM());
            }
        }
    } else {
        let good = matches!(value, Ok(Value::Text(_)));
        let g = galley(ui, &said, if good { mono(11.0) } else { theme::ui(11.0) }, if good { pink(mix(DIM(), TEXT(), 0.65)) } else { FAINT() }, room);
        cut = g.elided;
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, DIM());
    }

    let points = if let Ok(Value::Number { v, .. }) = value { u64::try_from(*v).ok().filter(|v| names::region_at(eyes.view, *v).is_some()) } else { None };
    let resp = resp.on_hover_ui(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(&*shown(text).0).font(mono(11.5)).color(TEXT()));
        if cut {
            ui.label(RichText::new(hint.as_ref().map_or(&said, |h| &h.text)).font(mono(11.5)).color(TEXT()));
        }
        let go = match (points, address) {
            (Some(_), _) => "Click to go where it points. ",
            (_, Some(_)) => "Click to go there. ",
            _ => "",
        };
        ui.label(RichText::new(format!("{go}Double-click to change what is shown")).font(theme::ui(11.5)).color(DIM()));
    });
    let no = match (place, armed) {
        _ if !on => Some("The program is not running any more"),
        (_, Some(_)) => None,
        (None, _) if line.own => Some("Only writes to 1, 2, 4 or 8 bytes in memory can stop the program"),
        (None, _) => Some("Only writes to memory can stop the program, such as to [game.exe+12340]"),
        _ => free_register(&eyes.view.breakpoints).err(),
    };
    // It is found again by its path after every restart, and follows it.
    let flip = match (armed, place) {
        (Some(id), _) => Some(Action::Debug(Command::RemoveBreakpoint(id))),
        (None, Some((path, size))) => Some(Action::Debug(Command::AddBreakpoint(Breakpoint { trigger: Trigger::Write(*size), ..Breakpoint::at(path.clone()) }))),
        _ => None,
    };
    if stop {
        actions.extend(no.map_or(flip.clone(), |why| Some(Action::Error(why.into()))));
    }
    let mut change = enter || resp.double_clicked();
    let mut remove = delete;
    if resp.clicked()
        && !change
        && let Some(va) = points.or(*address)
    {
        actions.push(Action::GotoAddress(va));
    }
    menu(&resp, |ui| {
        if item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go where it points", "", points.is_none().then_some("This value is not an address in the program")) {
            actions.extend(points.map(Action::GotoAddress));
        }
        if let Some(va) = points {
            classes::offer(ui, look, eyes.doc, classes::To { va, stored: *address, way: split(text).0, ..Default::default() }, actions);
        }
        if let Some(at) = address
            && item(ui, ph::CROSSHAIR_SIMPLE, "Go to where it is stored", "", None)
        {
            actions.push(Action::GotoAddress(*at));
        }
        if item(ui, ph::RECORD, if armed.is_some() { "No longer stop when it is written" } else { "Stop when it is written" }, &keys_for(Cmd::ToggleBreakpoint), no) {
            actions.extend(flip);
        }
        if item(ui, ph::COPY, "Copy value", "", None) {
            actions.push(Action::CopyText(said.clone(), "Value copied"));
        }
        if item(ui, ph::COPY_SIMPLE, "Copy expression", "", None) {
            actions.push(Action::CopyText(split(&shown(text).0).0.into(), "Expression copied"));
        }
        change |= item(ui, ph::PENCIL_SIMPLE, "Change or name it", "Enter", None);
        remove |= item(ui, ph::TRASH, "Watch it no longer", "Delete", None);
    });
    if change {
        self::change(ui, s, st, i);
    } else if remove {
        self::remove(st, i, actions);
    }
}

/// Carries out `Action::Keep`, which adds to `Project::kept`, or changes the one that was being typed
/// over.
pub fn act(app: &mut App, ctx: &Context, action: Action) {
    if let Action::Keep(text) = action {
        keep(app, ctx, text);
    }
}

/// The same. `false`: it cannot be kept, and the user has heard why.
pub(super) fn keep(app: &mut App, ctx: &Context, text: String) -> bool {
    let old = app.debug.kept.instead.take();
    // They belong to the program, whichever of its modules is looked at.
    let program = app.debug.view().and_then(|v| v.main().map(|m| m.path.clone()));
    let Some(path) = program.or_else(|| app.doc()?.buffer.path.clone()) else {
        app.say(ctx, "Open the program first", true);
        return false;
    };
    let bits = app.debug.view().map_or(64, |v| v.arch.ptr_size() as u32 * 8);
    if let Some(e) = check(&text, bits).err().filter(|_| !text.is_empty()) {
        app.say(ctx, e, true);
        return false;
    }
    let kept = app.project_of(&path).map_or(&[][..], |p| &p.kept);
    if old.as_ref() == Some(&text) || old.is_none() && (text.is_empty() || kept.contains(&text)) {
        return true;
    }
    app.edit_file(ctx, &path, |p| match old.and_then(|o| p.kept.iter().position(|k| *k == o)) {
        Some(i) if text.is_empty() => drop(p.kept.remove(i)),
        Some(i) => p.kept[i] = text,
        None => p.kept.push(text),
    });
    app.debug.kept.all = true;
    if let Some(l) = app.docs.iter_mut().find_map(|d| d.live.as_mut()) {
        l.outdated();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_places_are_told_from_the_text() {
        assert_eq!(split("[[game.exe+12340]+18]+40 as health"), ("[[game.exe+12340]+18]+40", Some("health")));
        assert_eq!(split(" rax "), ("rax", None));
        assert_eq!(place("[rbx+18]", 8), Some(("rbx+18".into(), 8)));
        assert_eq!(place("dword [[game.exe+10]+4]", 8), Some(("[game.exe+10]+4".into(), 4)));
        // Neither of these is one place.
        assert_eq!((place("[rbx]+[rcx]", 8), place("rbx+18", 8), place("5+[rbx]", 8)), (None, None, None));
        assert_eq!(["health", "x2", "dead", "rax", "result", "a b", "5a", ""].map(is_name), [true, true, false, false, false, false, false, false]);
        assert!(check("[rax] as health", 64).is_ok());
        assert_eq!(check("[rax] as rax", 64), Err("'rax' cannot be a name".into()));
        assert!(check("[rax as x", 64).is_err());
    }
}
