//! What the call that is shown works with: what its line names, all its variables, and what the user
//! keeps an eye on. Values open into what they hold, as far as memory can be read.
use super::{State as Panel, kept, lists::free_register, names::Eyes, panel::*};
use crate::{
    dbg::{
        Command, Trigger,
        moment::{Moment, When},
    },
    re::{
        source::{Variable, Where, holds::{Holds, NO_MEMORY}, say::Said},
        types::{Kind, Prim, Type, Types, read},
    },
    ui::{
        anim, classes,
        commands::{Cmd, keys_for, shortcut_for},
        doc::{Action, Doc},
        look::{Look, Phase},
        panels::types::{self, Edit, caret},
        panes, session,
        source::{
            self, say,
            tree::{self, Line, Open, Root},
            values::{self, Here},
        },
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{Align2, Event, EventFilter, Id, Key, Rect, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};

const ROW: f32 = 20.0;
const INDENT: f32 = 14.0;
/// How many values are looked into to tell whether something in them has changed.
const LOOKS: usize = 20_000;

/// Process, revision, stop, moment, call, names, whether the text is known, and what is kept.
type Key8 = (u32, u64, u64, When, usize, u64, bool, u64);

#[derive(Default)]
pub struct State {
    key: Option<Key8>,
    rows: Vec<Row>,
    /// Those that hold more than a line, by function, since the same name is another value elsewhere.
    open: HashMap<String, Open>,
    function: String,
    /// What was there at the last stop in each function, and at the one before.
    seen: HashMap<String, Seen>,
    edit: Option<(String, String)>,
    /// The rows that the cursor is in, wherever it was put there, and what they were looked up for.
    under: Vec<usize>,
    under_for: Option<(Key8, u64)>,
}

#[derive(Default)]
struct Seen {
    stop: u64,
    now: HashMap<String, u64>,
    was: HashMap<String, u64>,
}

enum Row {
    Head(&'static str),
    /// Something to say where no values are.
    Says(String),
    Value(Held),
    /// One in hexed's words, by its number. It has no type to open.
    Kept(usize),
}

struct Held {
    line: Line,
    ty: String,
    /// The value once more, if it is a number that the listing shows in another way.
    number: String,
    /// Said instead of a value.
    why: Option<String>,
    /// A register it is in, with its size there.
    register: Option<(String, u64)>,
    changed: bool,
    kept: Option<usize>,
}

fn stamp(h: &Holds, l: &Line, left: &mut usize) -> u64 {
    let mut out = DefaultHasher::new();
    (&l.text, h.raw(&l.thing), &l.thing.bytes).hash(&mut out);
    // What is not on screen is looked at too, so that a closed one shows that something in it is new.
    if l.opens && !l.open && *left > 0 {
        for r in h.rows(&l.thing, 0, 64).list {
            (h.line(&r.thing), h.raw(&r.thing)).hash(&mut out);
            *left = left.saturating_sub(1);
        }
    }
    out.finish()
}

/// The register a variable is in, whole.
fn register(v: &Variable) -> Option<(String, u64)> {
    match &v.parts[..] {
        [p] if p.of == (0..v.size) && !p.maybe && !v.refers => match p.at {
            Where::Register(r) if r.is_gpr() => Some((format!("{:?}", r.full_register()).to_lowercase(), v.size as u64)),
            _ => None,
        },
        _ => None,
    }
}

/// A row to be, before it is known what is open in it.
enum Plan {
    Row(Row),
    Grow { root: Root, register: Option<(String, u64)>, kept: Option<usize>, changed: Option<bool> },
}

impl State {
    fn build(&mut self, here: Option<&Here>, m: &Moment, doc: &Doc, kept: &kept::State, key: Key8, stands: bool) {
        if self.key.is_none_or(|k| k.0 != key.0) {
            self.seen.clear();
        }
        self.key = Some(key);
        self.rows.clear();
        self.function = here.map_or(String::new(), Here::function);
        let mut plan = vec![];
        if let Some(here) = here {
            used(here, m.when != When::Now, &mut plan);
            plan.push(Plan::Row(Row::Head("Here")));
            let mut all: Vec<&Variable> = here.variables().collect();
            let gone = |v: &&Variable| here.of(v).is_err();
            // What the compiler did not keep stays in the list, at its end.
            all.sort_by_key(|v| (gone(v), !v.arg));
            if all.is_empty() {
                plan.push(Plan::Row(Row::Says("This function has no variables".into())));
            }
            for v in all {
                plan.push(match here.of(v) {
                    Ok(thing) => Plan::Grow { root: Root { key: v.name.clone(), name: v.name.clone(), say: Some(v.name.clone()), thing, open: v.name == "this" }, register: register(v), kept: None, changed: None },
                    Err(why) => Plan::Row(without(&v.name, Some(&v.ty), why, None)),
                });
            }
        } else {
            plan.push(Plan::Row(Row::Says("No source is known for this code, so nothing says what its variables are".into())));
        }
        plan.push(Plan::Row(Row::Head(KEPT)));
        for (i, l) in kept.lines.iter().enumerate() {
            plan.push(match (&l.thing, l.own) {
                (Some(t), _) => Plan::Grow { root: Root { key: format!("kept/{}", l.text), name: l.label(), say: l.question(), thing: t.clone(), open: false }, register: None, kept: Some(i), changed: Some(l.changed) },
                (None, true) => Plan::Row(without(&l.label(), None, l.said().unwrap_or_else(|e| e), Some(i))),
                (None, false) => Plan::Row(Row::Kept(i)),
            });
        }
        let open = self.open.entry(self.function.clone()).or_default().clone();
        let rust = here.is_some_and(Here::rust);
        let seen = self.seen.entry(self.function.clone()).or_default();
        let present = m.when == When::Now;
        // The same stop is read again when something was opened or changed.
        if present && seen.stop != key.2 {
            (seen.stop, seen.was) = (key.2, std::mem::take(&mut seen.now));
        }
        let rows = &mut self.rows;
        let mut left = LOOKS;
        values::reading(doc, m, |h| {
            for p in plan {
                let (root, register, kept, known) = match p {
                    Plan::Row(r) => {
                        rows.push(r);
                        continue;
                    }
                    Plan::Grow { root, register, kept, changed } => (root, register, kept, changed),
                };
                let mut lines = vec![];
                tree::grow(h, root, &open, rust, &mut lines);
                for mut l in lines {
                    let top = l.depth == 0;
                    let value = l.left == 0 && !l.stored();
                    if value {
                        l.text = values::short(h, doc, &l.thing);
                        // Only a part of the memory was kept, and the rest may be there now.
                        if let Some(t) = l.text.as_mut().filter(|t| !present && t.ends_with(NO_MEMORY)) {
                            *t = t.replace(NO_MEMORY, ", not known as it was then");
                        }
                    }
                    let mut changed = known.filter(|_| top).unwrap_or(false);
                    if present && value {
                        let mark = stamp(h, &l, &mut left);
                        // What was not looked at before counts by the bytes that the program has written.
                        let written = || {
                            let at = l.thing.at.and_then(|va| doc.live.as_ref()?.layout.offset(va));
                            at.is_some_and(|at| (at..at + h.types.size_of(&l.thing.ty).min(256)).any(|b| doc.changed(b)))
                        };
                        if known.is_none() || !top {
                            // What a line uses for the first time may have been listed among all of them.
                            let whole = l.key.strip_prefix("used/");
                            let was = seen.was.get(&l.key).or_else(|| seen.was.get(whole?));
                            changed = was.map_or_else(|| (!top || whole.is_some()) && !seen.was.is_empty() && written(), |w| *w != mark);
                        }
                        // While it runs they are those of no stop.
                        if stands {
                            seen.now.insert(l.key.clone(), mark);
                        }
                    }
                    let ty = if value { read::name(&l.thing.ty) } else { String::new() };
                    let number = if value { values::number_of(h, &l.thing).filter(|n| l.text.as_ref() != Some(n)).unwrap_or_default() } else { String::new() };
                    rows.push(Row::Value(Held { ty, number, why: None, register: register.clone().filter(|_| top), changed, kept: kept.filter(|_| top), line: l }));
                }
            }
        });
    }

    /// Finds what the cursor is in, as deep as the rows are open. Whether it was put there just now.
    fn find_cursor(&mut self, va: u64, types: &Types) -> bool {
        let Some(key) = self.key else { return false };
        if self.under_for == Some((key, va)) {
            return false;
        }
        let moved = self.under_for.is_none_or(|f| f.1 != va);
        self.under_for = Some((key, va));
        self.under.clear();
        let mut depth = 0;
        for (i, r) in self.rows.iter().enumerate() {
            let Row::Value(h) = r else { continue };
            let l = &h.line;
            let within = || l.thing.at.is_some_and(|at| (at..at.saturating_add(types.size_of(&l.thing.ty).max(1))).contains(&va));
            if l.left > 0 || h.why.is_some() || !within() {
                continue;
            }
            // A part of the one before says more than that one.
            if l.depth > depth && self.under.last().is_some_and(|u| self.rows[*u + 1..i].iter().all(|r| matches!(r, Row::Value(h) if h.line.depth > depth))) {
                self.under.pop();
            }
            depth = l.depth;
            self.under.push(i);
        }
        moved
    }

    fn open(&mut self) -> &mut Open {
        // Read again with the next frame, which a click has asked for.
        self.key = None;
        self.open.entry(self.function.clone()).or_default()
    }
}

/// What the line names where the program stands, and the one before it, in the way they name it.
fn used(here: &Here, past: bool, plan: &mut Vec<Plan>) {
    let first = plan.len();
    for name in here.used() {
        let own = here.variables().find(|v| v.name == *name);
        match here.said(name) {
            Ok(Said::Thing(thing)) => plan.push(Plan::Grow {
                root: Root { key: format!("used/{name}"), name: name.clone(), say: Some(name.clone()), thing, open: false },
                register: own.and_then(register),
                kept: None,
                changed: None,
            }),
            // What it was, if it is not known, is said here where nothing else does.
            Err(_) if past && own.is_none() => plan.push(Plan::Row(without(name, None, LOST, None))),
            // Only what has a value: the rest is said below, where all of them are.
            _ => continue,
        }
    }
    if plan.len() > first {
        plan.insert(first, Plan::Row(Row::Head("Used here")));
    }
}

fn without(name: &str, ty: Option<&Type>, why: impl Into<String>, kept: Option<usize>) -> Row {
    let line = Line::empty(name);
    Row::Value(Held { line, ty: ty.map(read::name).unwrap_or_default(), number: String::new(), why: Some(why.into()), register: None, changed: false, kept })
}

const KEPT: &str = "Watched";
const LOST: &str = "Not known as it was then";

/// Whether a value of this type can be typed over, by the rules of Types.
fn typed(types: &Types, ty: &Type) -> bool {
    (1..=8).contains(&types.size_of(ty))
        && match types.strip(ty) {
            Type::Prim(p) => !matches!(p, Prim::Void | Prim::Guid),
            Type::Pointer(_) => true,
            Type::Named(n) => types.get(n).is_some_and(|d| matches!(d.kind, Kind::Enum { .. })),
            _ => false,
        }
}

#[expect(clippy::too_many_arguments)]
pub(super) fn show(ui: &mut Ui, rect: Rect, eyes: &Eyes, look: &Look, s: &mut Panel, kept: &mut kept::State, on: bool, actions: &mut Vec<Action>) {
    let Some((doc, m)) = eyes.doc.zip(eyes.moment) else {
        return quiet(ui, rect, "No variables yet", "They show up when the program stops");
    };
    kept.elsewhere = Some(ui.ctx().cumulative_frame_nr());
    let mut st = std::mem::take(&mut s.variables);
    let here = Here::new(doc, m);
    let list_of = {
        let mut h = DefaultHasher::new();
        kept.lines.iter().for_each(|l| (&l.text, l.said()).hash(&mut h));
        h.finish()
    };
    let v = &m.view;
    let key = (v.pid, v.revision, v.stop, m.when, m.frame, doc.revision, here.is_some(), list_of);
    // The text around a new stop is read within a frame or two, and until then nothing jumps.
    let waits = here.is_none() && source::looking(doc, m) && st.key.is_some_and(|k| k.0 == key.0);
    if st.key != Some(key) && !waits {
        st.build(here.as_ref(), m, doc, kept, key, look.phase == Phase::Stopped);
    }
    if let Some(va) = doc.live.as_ref().and_then(|l| l.layout.address(doc.view.cursor))
        && st.find_cursor(va, &doc.know.types)
        && let Some(i) = st.under.last()
        && !st.under.iter().any(|i| ui.memory(|m| m.has_focus(list_id("variables").with(*i))))
    {
        bring_row(ui.ctx(), "variables", *i);
    }
    let typing = kept::typing(s);
    let new = typing.is_some_and(|i| i == kept.lines.len());
    if look.phase == Phase::Running {
        kept::follow(ui.ctx(), kept, kept.lines.len(), m);
    }
    let glow = anim::decay(ui.ctx(), s.stopped_at, 0.7);
    let room = rect.width();
    let name = |r: &Row| match r {
        Row::Value(h) => PAD + 12.0 + INDENT * h.line.depth as f32 + 7.0 * h.line.name.chars().count() as f32,
        Row::Kept(i) => PAD + 12.0 + 7.0 * kept.lines[*i].label().chars().count() as f32,
        _ => 0.0,
    };
    let column = st.rows.iter().take(500).map(name).fold(0.0, f32::max).clamp(60.0, (room * 0.42).max(60.0)) + 14.0;
    let mut todo = Todo::default();
    let n = st.rows.len() + new as usize;
    let mut u = child(ui, rect.with_min_y(rect.top() + 2.0), rect, "debug-variables");
    list(&mut u, "variables", ROW, n, false, |ui, r, id, i| {
        match st.rows.get(i) {
            None => kept::field(ui, r, kept.lines.len(), id, eyes, s, kept, actions),
            Some(Row::Head(title)) => {
                text_at(ui, pos2(r.left() + PAD, r.center().y + 1.0), title, medium(11.0), FAINT(), r.width());
                if *title == KEPT {
                    let b = Rect::from_center_size(pos2(r.right() - PAD - 6.0, r.center().y), vec2(20.0, ROW));
                    let resp = ui.interact(b, id, Sense::click());
                    ui.painter().text(b.center(), Align2::CENTER_CENTER, ph::PLUS, icon(11.0), mix(FAINT(), TEXT(), anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.has_focus())));
                    ring(ui, b, &resp);
                    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Watch a value"));
                    let enter = takes(ui, id, Key::Enter);
                    if resp.on_hover_text("Watch something, such as player->health").clicked() || enter {
                        kept::add(ui, s, kept);
                    }
                } else {
                    let resp = ui.interact(r, id, Sense::hover());
                    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, *title));
                    ring(ui, r.shrink2(vec2(3.0, 0.0)), &resp);
                }
            }
            Some(Row::Says(text)) => {
                text_at(ui, pos2(r.left() + PAD + 12.0, r.center().y), text, theme::ui(11.5), FAINT(), r.width() - 2.0 * PAD - 12.0);
            }
            Some(Row::Kept(k)) if typing == Some(*k) => kept::field(ui, r, *k, id, eyes, s, kept, actions),
            Some(Row::Kept(k)) => {
                let k = *k;
                kept::row(ui, r, id, column, k, eyes, look, s, kept, actions);
            }
            Some(Row::Value(h)) if h.kept.is_some() && h.kept == typing => kept::field(ui, r, h.kept.unwrap(), id, eyes, s, kept, actions),
            Some(Row::Value(h)) => {
                let at = Place { r, id, column, under: st.under.contains(&i), glow: if h.changed && m.when == When::Now { glow } else { 0.0 } };
                value(ui, at, h, &mut st.edit, eyes, look, doc, m, on, &mut todo, actions);
            }
        }
    });
    kept.hand_over(ui, kept.lines.len());
    if let Some((key, more)) = todo.flip {
        if more { st.open().more(&key) } else { st.open().flip(&key) }
        ui.ctx().request_repaint();
    }
    s.watching = todo.watching.or(s.watching);
    if todo.watching.is_some() {
        s.value = todo.value;
    }
    if let Some(i) = todo.change {
        kept::change(ui, s, kept, i);
    }
    if let Some(i) = todo.remove {
        kept::remove(kept, i, actions);
    }
    s.variables = st;
}

/// What a row asked for, which is done once all are drawn.
#[derive(Default)]
struct Todo {
    flip: Option<(String, bool)>,
    change: Option<usize>,
    remove: Option<usize>,
    watching: Option<Id>,
    value: Option<(Id, String)>,
}

struct Place {
    r: Rect,
    id: Id,
    column: f32,
    /// The cursor is in its bytes.
    under: bool,
    glow: f32,
}

#[expect(clippy::too_many_arguments)]
fn value(ui: &mut Ui, at: Place, h: &Held, editing: &mut Option<(String, String)>, eyes: &Eyes, look: &Look, doc: &Doc, m: &Moment, on: bool, todo: &mut Todo, actions: &mut Vec<Action>) {
    let Place { r, id, column, under, glow } = at;
    let (l, types) = (&h.line, &doc.know.types);
    let y = r.center().y;
    let x = r.left() + PAD + INDENT * l.depth as f32;
    if l.left > 0 {
        let text = format!("{} more", commas(l.left));
        let enter = takes(ui, id, Key::Enter);
        let resp = cell(ui, r, id, false, &text);
        text_at(ui, pos2(x + 12.0, y), &text, theme::ui(11.5), mix(FAINT(), TEXT(), resp.hovered() as u8 as f32 * 0.6), r.width());
        if resp.clicked() || enter {
            todo.flip = Some((l.key.clone(), true));
        }
        return;
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        todo.watching = Some(id);
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { vertical_arrows: true, horizontal_arrows: true, ..Default::default() }));
    }
    let [enter, delete, left, right] = [Key::Enter, Key::Delete, Key::ArrowLeft, Key::ArrowRight].map(|k| takes(ui, id, k));
    let pressed = |cmd: Cmd| focused && shortcut_for(cmd).is_some_and(|k| ui.input_mut(|i| i.consume_shortcut(&k)));
    let (rename, stop) = (pressed(Cmd::Rename), pressed(Cmd::ToggleBreakpoint));
    let said = h.why.as_deref().or(l.text.as_deref()).unwrap_or_default();
    if focused {
        todo.value = h.kept.map(|_| String::new()).or_else(|| Some(say::stored(l.say.as_ref()?, true))).map(|t| (id, t));
    }
    let resp = cell(ui, r, id, under, format!("{} {said}", l.name));
    if glow > 0.0 {
        accent_rect(ui.painter(), r.shrink2(vec2(3.0, 1.0)), 4.0, 0.3 * glow);
    }

    // ---- What it is ----
    let hot = resp.contains_pointer() || focused;
    if l.opens {
        caret(ui, pos2(x + 3.0, y), anim::toggle(ui.ctx(), panes::id(("variable-open", &l.key)), l.open, 0.1), if hot { TEXT() } else { FAINT() });
    }
    let quiet = l.stored();
    let pink = |c| if h.changed { MOVED() } else { c };
    let value_x = r.left() + column;
    let name_room = if quiet || said.is_empty() { r.right() - x - 20.0 } else { value_x - x - 20.0 };
    let name = galley(ui, &l.name, if quiet { theme::ui(11.5) } else { mono(11.5) }, if quiet || h.why.is_some() { FAINT() } else { pink(mix(FAINT(), TEXT(), 0.72)) }, name_room);
    ui.painter().galley(pos2(x + 12.0, y - name.size().y / 2.0), name.clone(), DIM());
    let right_edge = r.right() - PAD;

    // ---- Its value ----
    if let Some((key, text)) = editing
        && *key == l.key
    {
        let slot = Rect::from_min_max(pos2(value_x - 7.0, r.top()), pos2((value_x + 220.0).min(right_edge), r.bottom()));
        ui.painter().rect_filled(slot, 5.0, BG());
        match types::edit_value(ui, value_id(), slot, text, types, &(l.thing.ty.clone(), None), true, false) {
            Edit::Open => return,
            Edit::Cancel => {}
            Edit::Write(b) => actions.extend(write(h, m, b)),
        }
        *editing = None;
        ui.memory_mut(|m| m.request_focus(id));
        return;
    }
    let mut end = value_x;
    let mut cut = name.elided;
    if !said.is_empty() {
        let (font, color) = if h.why.is_some() { (theme::ui(11.5), FAINT()) } else { (mono(11.5), pink(TEXT())) };
        let g = galley(ui, said, font, color, right_edge - value_x);
        ui.painter().galley(pos2(value_x, y - g.size().y / 2.0), g.clone(), color);
        (end, cut) = (value_x + g.size().x, cut || g.elided);
    }
    let g = galley(ui, &h.number, mono(11.5), FAINT(), 200.0);
    if !h.number.is_empty() && end + 10.0 + g.size().x < right_edge {
        ui.painter().galley(pos2(end + 10.0, y - g.size().y / 2.0), g.clone(), FAINT());
        end += 10.0 + g.size().x;
    }
    // The type only where the value leaves room for it.
    let g = galley(ui, &h.ty, theme::ui(11.0), FAINT(), (right_edge - end - 24.0).clamp(0.0, 260.0));
    let whole = !g.elided && end + 24.0 < right_edge;
    if whole {
        ui.painter().galley(pos2(right_edge - g.size().x, y - g.size().y / 2.0), g, FAINT());
    }
    let resp = if cut || !whole && !h.ty.is_empty() {
        resp.on_hover_ui(|ui| {
            ui.set_max_width(460.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(eframe::egui::RichText::new(&l.name).font(mono(11.5)).color(TEXT()));
            if !said.is_empty() {
                ui.label(eframe::egui::RichText::new(said).font(mono(11.5)).color(LINK()));
            }
            ui.label(eframe::egui::RichText::new(&h.ty).font(theme::ui(11.5)).color(FAINT()));
        })
    } else {
        resp
    };

    // ---- What can be done with it ----
    let size = types.size_of(&l.thing.ty);
    let fits = h.why.is_none() && l.thing.bits.is_none() && typed(types, &l.thing.ty);
    let cannot = if !fits {
        Some("Only a number, a letter, a name or an address can be typed over")
    } else if !on {
        Some(eyes.locked)
    } else if h.register.is_some() && m.frame > 0 {
        Some("Only the innermost call has registers that can be changed")
    } else if h.register.is_none() && l.thing.at.is_none() {
        Some("It is not in one place that could be changed")
    } else {
        None
    };
    let twice = resp.double_clicked();
    let mut change = rename || twice && fits || enter && !l.opens && fits;
    // Of what opens only the caret does so at once, so that the first click of two changes nothing.
    let on_caret = resp.interact_pointer_pos().is_some_and(|p| p.x < x + 12.0);
    let flips = l.opens && (enter || left && l.open || right && !l.open || resp.clicked() && on_caret || twice && !fits);
    if flips {
        todo.flip = Some((l.key.clone(), false));
    }
    let points = values::points(doc, m, &l.thing).filter(|_| h.why.is_none());
    let alive = eyes.view.alive();
    let place = l.thing.at.filter(|_| h.why.is_none() && size > 0).map(|va| eyes.view.place(va));
    let armed = place.as_ref().and_then(|p| eyes.view.breakpoints.iter().find(|b| !b.spec.quiet && !b.spec.trigger.runs() && b.spec.place == *p)).map(|b| b.id);
    if armed.is_some() {
        accent_rect(ui.painter(), Rect::from_center_size(pos2(r.left() + 5.0, y), vec2(5.0, 5.0)), 2.5, 1.0);
    }
    let watch = l.thing.at.map(|va| session::watch(true, va, size.max(1)));
    let no = match (&place, armed) {
        _ if !alive => Some("The program is not running any more"),
        (_, Some(_)) => None,
        (None, _) => Some("Only writes to memory can stop the program"),
        _ if matches!(watch, Some(Trigger::Write(_))) => free_register(&eyes.view.breakpoints).err(),
        _ => None,
    };
    let mut watched = stop;
    let mut remove = delete && h.kept.is_some();
    let mut copied = focused && ui.input_mut(|i| {
        let n = i.events.len();
        i.events.retain(|e| !matches!(e, Event::Copy));
        i.events.len() < n
    });
    menu(&resp, |ui| {
        change |= item(ui, ph::PENCIL_SIMPLE, "Change the value", &keys_for(Cmd::Rename), cannot);
        if let Some(va) = l.thing.at.filter(|_| h.why.is_none())
            && item(ui, ph::CROSSHAIR_SIMPLE, "Go to its bytes", "", None)
        {
            actions.push(Action::GotoAddress(va));
            // All of them are selected, so that what it is made of shows.
            let whole = doc.live.as_ref().and_then(|l| Some(l.layout.offset(va)?..l.layout.offset(va + size.max(1) - 1)? + 1));
            actions.extend(whole.filter(|r| r.end - r.start > 1 && r.end - r.start == size).map(Action::Select));
        }
        if let Some(va) = points
            && item(ui, ph::ARROW_BEND_DOWN_RIGHT, "Go where it points", "", None)
        {
            actions.push(Action::GotoAddress(va));
        }
        if let Some(va) = points {
            let ty = if let Type::Pointer(t) = types.strip(&l.thing.ty) && let Type::Named(n) = &**t { n.to_string() } else { String::new() };
            classes::offer(ui, look, Some(doc), classes::To { va, stored: l.thing.at, way: "", ty }, actions);
        }
        if let Some(shape) = values::shape(&l.thing.ty)
            && item(ui, ph::SHAPES, "Show its type", "", None)
        {
            actions.push(Action::Definition(source::Of::Type(shape)));
        }
        watched |= item(ui, ph::RECORD, if armed.is_some() { "No longer stop when it is written" } else { "Stop when it is written" }, &keys_for(Cmd::ToggleBreakpoint), no);
        match (h.kept, &l.say) {
            (Some(k), _) => {
                if item(ui, ph::TEXT_AA, "Change or name what is watched", "", None) {
                    todo.change = Some(k);
                }
                remove |= item(ui, ph::TRASH, "Watch it no longer", "Delete", None);
            }
            (None, Some(way)) => {
                if item(ui, ph::BINOCULARS, "Watch this value", "", None) {
                    actions.push(Action::Keep(say::stored(way, true)));
                }
            }
            _ => {}
        }
        copied |= item(ui, ph::COPY, "Copy value", "Ctrl+C", said.is_empty().then_some("It has no short form"));
    });
    if copied && !said.is_empty() {
        actions.push(Action::CopyText(said.into(), "Value copied"));
    }
    if watched {
        actions.extend(match (no, armed, place, watch) {
            (Some(why), ..) => Some(Action::Error(why.into())),
            (_, Some(id), ..) => Some(Action::Debug(Command::RemoveBreakpoint(id))),
            (_, _, Some(p), Some(t)) => Some(Action::Stop { places: vec![(p, t)], then: crate::dbg::Then::Stop }),
            _ => None,
        });
    }
    if remove {
        todo.remove = h.kept;
    }
    if change {
        match cannot {
            Some(why) => actions.push(Action::Error(why.into())),
            None => {
                let text = values::raw(doc, m, &l.thing).and_then(|v| types::spelled_bytes(types, &(l.thing.ty.clone(), None), v.to_le_bytes().get(..types.size_of(&l.thing.ty) as usize)?)).unwrap_or_default();
                types::begin(ui, value_id(), &text);
                *editing = Some((l.key.clone(), text));
            }
        }
    }
}

fn value_id() -> Id {
    panes::id("debug-value")
}

/// What puts new bytes where a value is.
fn write(h: &Held, m: &Moment, bytes: Vec<u8>) -> Option<Action> {
    if let Some((name, size)) = &h.register {
        // The rest of the register stays, but the processor clears the upper half with the lower.
        let whole = m.view.registers.iter().find(|r| r.name == name)?.value;
        let mask = if *size >= 8 { u64::MAX as u128 } else { (1u128 << (size * 8)) - 1 };
        let new = bytes.iter().rev().fold(0u128, |v, b| v << 8 | *b as u128);
        return Some(Action::Debug(Command::SetRegister(name.clone(), whole & !mask | new)));
    }
    Some(Action::Debug(Command::Write(h.line.thing.at?, bytes)))
}
