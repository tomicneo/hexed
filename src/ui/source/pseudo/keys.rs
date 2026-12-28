//! Commands and keys in the pseudocode: steps by statement, breakpoints, names and types, finding.
use super::{
    super::{Of, find::{self, Find}, keys::{live, point}, pane, points},
    Edit, Over, Page, Shown, values,
};
use crate::{
    dbg::{Breakpoint, Command, Enter, moment::When},
    re::{
        decompile::{Kind, Mark, Means, Storage, is_general},
        call, evidence, know,
        types::Origin,
    },
    ui::{
        app::App,
        commands::{Cmd, NEEDS},
        debug::{self, Space},
        dialogs::Dialog,
        doc::{Action, Doc},
        panels::types::title,
        panes::View,
    },
};
use eframe::egui::{Context, Event, Key, Modifiers, Ui};
use std::sync::Arc;

// ---------------------------------------------------------------- Steps

/// Step until the program leaves the statement it is in, `into` calls or over them.
pub fn step(app: &mut App, into: bool) {
    let stop = app.debug.view().filter(|v| v.stopped()).map(|v| v.stop);
    match (steps(app, into), stop) {
        (Some(c), _) => app.send(c),
        (None, Some(stop)) if app.source.pseudo.shown.values().any(Shown::busy) => app.source.pseudo.waiting = Some((stop, into)),
        // As in the listing, where there is no text for the place.
        _ => app.send(if into { Command::StepInto } else { Command::StepOver }),
    }
}

/// Second half of it, once there is a text.
pub fn poll(app: &mut App) {
    if let Some((stop, into)) = app.source.pseudo.waiting.take()
        && app.debug.view().is_some_and(|v| v.stopped() && v.stop == stop)
    {
        step(app, into);
    }
}

fn steps(app: &App, into: bool) -> Option<Command> {
    let view = app.debug.view().filter(|v| v.stopped() && app.debug.past.when == When::Now)?;
    let ip = view.ip()?;
    let pages = &app.source.pseudo.pages;
    let (doc, page, va) = app.docs.iter().find_map(|d| {
        let va = Space::of(d, app.debug.memory_doc)?.find(ip, &view)?;
        let page = pages.iter().find(|p| p.key.doc == d.id && p.lines.contains(va))?;
        Some((d, page, va))
    })?;
    // By the statements that are seen, which are not the same in both forms.
    let page = page.form(app.settings.pseudo_graph);
    let slide = ip.wrapping_sub(va);
    let ranges = page.lines.code(page.line(va)?).map(|r| r.start.wrapping_add(slide)..r.end.wrapping_add(slide)).collect();
    let into = into.then(|| enter(doc, slide, &view, ip));
    Some(Command::StepWithin { ranges, into })
}

/// Where a step into a call stops: at the first instruction, in functions of the same module that are
/// not only a jump to another module, and in code that belongs to none.
fn enter(doc: &Doc, slide: u64, view: &crate::dbg::View, ip: u64) -> Enter {
    let (own, modules) = (view.module_at(ip).map(|m| m.base), view.modules.clone());
    let (image, snap) = (doc.image.clone(), doc.buffer.snapshot());
    Enter(Arc::new(move |mut to| {
        let image = image.as_ref()?;
        for _ in 0..4 {
            let va = to.wrapping_sub(slide);
            let Some(module) = modules.iter().find(|m| (m.base..m.base + m.size).contains(&to)) else { return Some(to) };
            if own.is_some_and(|own| own != module.base) || !image.section_of(va)?.exec {
                return None;
            }
            let mut b = [0; 5];
            evidence::bytes(image, &snap, va, &mut b);
            match b {
                [0xFF, 0x25, ..] => return None,
                [0xE9, a, b, c, d] => to = to.wrapping_add(5).wrapping_add(i32::from_le_bytes([a, b, c, d]) as i64 as u64),
                _ => break,
            }
        }
        Some(to)
    }))
}

// ---------------------------------------------------------------- Commands

pub fn does(app: &mut App, ctx: &Context, s: &mut Shown, cmd: Cmd) -> bool {
    if cmd == Cmd::Pseudocode {
        app.act(ctx, Action::Reveal(View::Disassembly));
        return true;
    }
    if cmd == Cmd::Graph {
        app.settings.pseudo_graph = !app.settings.pseudo_graph;
        ctx.request_repaint();
        return true;
    }
    let Some(page) = s.page.clone() else { return false };
    let line = s.eye.caret.0;
    let at_caret = page.at_caret(s.eye.caret).cloned();
    match cmd {
        Cmd::Copy => {
            ctx.copy_text(s.eye.copied(&page.text));
            app.say(ctx, if s.eye.selection().is_some() { "Text copied" } else { "Line copied" }, false);
        }
        Cmd::SelectAll => {
            // Of blocks the one with the caret, as what stands in two of them does not follow each other.
            let all = if page.blocks.is_empty() { 1..page.text.count() + 1 } else { s.boxed.around(line) };
            (s.eye.anchor, s.eye.caret) = (Some((all.start, 0)), (all.end - 1, page.text.line(all.end - 1).len() as u32));
        }
        Cmd::Follow | Cmd::Definition => follow(app, ctx, s, &page, at_caret.as_ref(), cmd == Cmd::Definition),
        Cmd::FollowInTab | Cmd::FollowBeside => {
            // Without anything to follow the statement itself stays open there.
            let own = || at_caret.as_ref().and_then(|m| m.at).or_else(|| entry(&page, line)).unwrap_or(page.function);
            let to = app.doc().and_then(|d| {
                let va = at_caret.as_ref().and_then(|m| leads(d, &page, line, m)).unwrap_or_else(own);
                d.image.as_ref()?.va_to_offset(va)
            });
            match to {
                Some(at) => app.open_tab(at, cmd == Cmd::FollowBeside),
                None => app.say(ctx, OUTSIDE, true),
            }
        }
        Cmd::Rename => rename(app, ctx, s, &page, at_caret.as_ref()),
        Cmd::InterpretAs => return retype(app, ctx, s, &page, at_caret.as_ref()),
        Cmd::Untype => untype(app, ctx, &page, at_caret.as_ref()),
        Cmd::Xrefs => match at_caret.as_ref().map(|m| (&m.means, m)) {
            Some((Means::Function(va) | Means::Global(va), _)) => app.act(ctx, Action::FindRefs(*va)),
            // Of what lives in this function only, all places are in this text.
            Some((Means::Variable(_) | Means::Field(..), m)) => look_for(s, page.word(m)),
            _ => return false,
        },
        Cmd::Find => {
            find::open(&mut s.find, &s.eye, &page.text);
        }
        Cmd::FindNext | Cmd::FindPrev if s.find.is_some() => find::go_on(app, ctx, &s.find, &mut s.eye, &page.text, cmd == Cmd::FindNext),
        Cmd::ToggleBreakpoint => toggle(app, ctx, &page, line),
        Cmd::RunToCursor => {
            if !app.debug.view().is_some_and(|v| v.stopped()) {
                return false;
            }
            match entry(&page, line) {
                Some(va) => app.send(Command::RunTo(live(app, &[va])[0])),
                None => app.say(ctx, NO_CODE, true),
            }
        }
        Cmd::GoOnHere => {
            let Some(ip) = app.debug.view().filter(|v| v.stopped()).and_then(|v| v.ip()) else { return false };
            let slide = live(app, &[0]).first().copied().unwrap_or(0);
            match entry(&page, line) {
                Some(va) if page.lines.contains(ip.wrapping_sub(slide)) => app.send(Command::GoOn(va.wrapping_add(slide))),
                Some(_) => app.say(ctx, "The program can only go on in the function it is in", true),
                None => app.say(ctx, NO_CODE, true),
            }
        }
        Cmd::CopyOffset => {
            let Some(va) = at_caret.as_ref().and_then(address).or_else(|| entry(&page, line)) else { return false };
            ctx.copy_text(format!("{va:X}"));
            app.say(ctx, "Virtual address copied", false);
        }
        Cmd::AddNote => {
            let to = at_caret.as_ref().and_then(|m| m.at).or_else(|| entry(&page, line));
            let Some((d, at)) = app.doc().and_then(|d| Some((d, d.image.as_ref()?.va_to_offset(to?)?))) else { return false };
            let text = d.know.notes.get(&at).cloned().unwrap_or_default();
            app.dialog = Some(Dialog::Note { at, text });
        }
        // About an instruction, so that has to be the one at the cursor.
        Cmd::LogHere | Cmd::Condition | Cmd::Bookmark | Cmd::Explain => {
            if let Some((d, va)) = app.doc_mut().zip(entry(&page, line)) {
                point(d, &mut s.place, va);
            }
            return false;
        }
        _ => return false,
    }
    true
}

/// Whether the statement at a line has a breakpoint.
pub(super) fn set(doc: &Doc, page: &Page, line: u32) -> bool {
    let Some(line) = page.lines.next(line) else { return false };
    doc.points.iter().any(|p| p.watch.is_none() && doc.va(p.at).is_some_and(|va| page.lines.code(line).any(|r| r.contains(&va))))
}

const NO_CODE: &str = "There is no code from this line on";

/// Where the statement at a line begins, or the next one that has code.
fn entry(page: &Page, line: u32) -> Option<u64> {
    page.lines.entry(page.lines.next(line)?)
}

fn address(m: &Mark) -> Option<u64> {
    match m.means {
        Means::Function(va) | Means::Global(va) => Some(va),
        _ => None,
    }
}

fn toggle(app: &mut App, ctx: &Context, page: &Page, line: u32) {
    let view = app.debug.view().filter(|v| v.alive());
    let Some(space) = app.doc().and_then(|d| Space::of(d, app.debug.memory_doc)) else { return };
    let Some(line) = page.lines.next(line) else { return app.say(ctx, NO_CODE, true) };
    let address = |b: &Breakpoint| debug::address(space, &b.place, view.as_deref());
    let entry = page.lines.entry(line).and_then(|va| debug::place(space, va, view.as_deref()));
    if view.as_ref().zip(entry.as_ref()).is_some_and(|(v, p)| v.only_looks_at(p)) {
        return app.program.refused = Some(NEEDS);
    }
    let there: Vec<_> = points::all(app).into_iter().filter(|p| p.spec.trigger.runs() && address(&p.spec).is_some_and(|va| page.lines.code(line).any(|r| r.contains(&va)))).collect();
    if !there.is_empty() {
        return there.iter().for_each(|p| points::remove(app, p));
    }
    match entry {
        Some(p) => points::add(app, Breakpoint::at(p)),
        None => app.no_place(ctx),
    }
}

// ---------------------------------------------------------------- Following

const OUTSIDE: &str = "This lies outside of what is open here";

/// The address that a part of the text leads to.
pub(super) fn leads(doc: &Doc, page: &Page, line: u32, m: &Mark) -> Option<u64> {
    match m.means {
        Means::Function(va) | Means::Global(va) | Means::Label(va) => Some(va),
        Means::Constant(n) if doc.image.as_ref().is_some_and(|i| i.va_to_offset(n).is_some()) => Some(n),
        Means::Type(_) => None,
        _ => went(doc, page, line, Some(m.at?)),
    }
}

/// Go to what the part at the caret means.
fn follow(app: &mut App, ctx: &Context, s: &mut Shown, page: &Page, m: Option<&Mark>, definition: bool) {
    let Some(d) = app.doc() else { return };
    let went = m.and_then(|m| m.at).filter(|_| m.is_some_and(|m| !matches!(m.means, Means::Function(_) | Means::Type(_)))).and_then(|at| went(d, page, s.eye.caret.0, Some(at)));
    let ty = m.and_then(|m| values::definition(d, page, m));
    let to = match m.map(|m| &m.means) {
        Some(Means::Label(va)) => {
            if let Some(line) = page.line(*va) {
                s.eye.go((line, 0), false);
            }
            return;
        }
        Some(Means::Function(va) | Means::Global(va)) => Some(*va),
        // Such as the text that a name leads to.
        Some(Means::Constant(n)) if d.image.as_ref().is_some_and(|i| i.va_to_offset(*n).is_some()) => Some(*n),
        _ => went,
    };
    match (to, ty) {
        (Some(va), _) if !definition || went.is_none() => match d.image.as_ref().and_then(|i| i.va_to_offset(va)) {
            Some(at) => app.act(ctx, Action::Goto(at)),
            None => app.say(ctx, OUTSIDE, true),
        },
        (_, Some(ty)) => app.act(ctx, Action::Definition(Of::Type(ty))),
        _ => {
            let what = m.map_or("this", |m| page.word(m));
            app.say(ctx, format!("{what} leads nowhere"), false);
        }
    }
}

/// Where a call on a line that does not say where it goes was seen to go: of the instruction `at`, or of
/// the only one.
pub fn went(doc: &Doc, page: &Page, line: u32, at: Option<u64>) -> Option<u64> {
    let seen = &doc.seen.as_ref()?.targets;
    // A pointer from the import table has the name of what it leads to, a table of functions has not.
    let named = |m: &Mark, to: u64| match m.means {
        Means::Function(_) => true,
        Means::Global(_) => doc.image.as_ref().and_then(|i| i.name_at(to)).is_some_and(|n| n.ends_with(page.word(m))),
        _ => false,
    };
    let of = |va: u64| seen.get(&va).copied().filter(|to| !page.on(line).iter().any(|m| m.at == Some(va) && named(m, *to)));
    at.and_then(of).or_else(|| page.on(line).iter().filter_map(|m| of(m.at?)).next())
}

// ---------------------------------------------------------------- Names and types

fn rename(app: &mut App, ctx: &Context, s: &mut Shown, page: &Page, m: Option<&Mark>) {
    match m.map(|m| (&m.means, m)) {
        Some((Means::Function(va) | Means::Global(va), _)) => app.act(ctx, Action::AskName(*va)),
        Some((Means::Variable(n), m)) => {
            if let Some(why) = fixed(page, *n) {
                return app.say(ctx, why, true);
            }
            let text = page.pseudo.variables[*n as usize].name.clone();
            begin(s, page.place(m), Over::Name(*n), text);
        }
        Some((Means::Field(ty, _) | Means::Type(ty), _)) => app.say(ctx, format!("This is a part of {ty}. Its definition says what it is called"), false),
        // Where nothing else has a name, the function that one reads is meant. The question says which one that is.
        _ => app.act(ctx, Action::AskName(page.function)),
    }
}

/// Returns whether that was meant.
fn retype(app: &mut App, ctx: &Context, s: &mut Shown, page: &Page, m: Option<&Mark>) -> bool {
    match m.map(|m| (&m.means, m)) {
        Some((Means::Variable(n), m)) => {
            if let Some(why) = fixed(page, *n) {
                app.say(ctx, why, true);
                return true;
            }
            let v = &page.pseudo.variables[*n as usize];
            begin(s, page.place(m), Over::Type(*n), declaration(&v.ty, &v.name));
        }
        Some((Means::Function(va), m)) if *va == page.function => {
            let Some(text) = head_with(page, None) else { return true };
            let (line, cols) = page.place(m);
            begin(s, (line, 0..cols.end), Over::Head, text);
        }
        Some((Means::Function(va), _)) => app.act(ctx, Action::AskName(*va)),
        // As a type for the bytes that are there.
        Some((Means::Global(va), _)) => {
            let (va, now) = (*va, ctx.input(|i| i.time));
            if let Some(d) = app.doc_mut() && let Some(at) = d.image.as_ref().and_then(|i| i.va_to_offset(va)) {
                d.jump(at..at + 1, true, now);
                s.place = Some(d.newest().0);
            }
            return false;
        }
        _ => app.say(ctx, "Put the caret on a variable or on the name of the function to say its type", false),
    }
    true
}

/// What takes back the type that the user has given what is at the caret, and what to say then. A name given with it
/// stays. Nothing if there is no such type.
pub(super) fn own_type(doc: &Doc, page: &Page, m: &Mark) -> Option<(Action, String)> {
    let (p, function) = (&doc.project, page.function);
    let declared = || p.protos.contains_key(&function).then(|| (Action::SetProto(function, String::new()), "The function takes and returns what hexed finds again".to_string()));
    match m.means {
        Means::Global(va) => {
            let own = doc.own_type_at(doc.image.as_ref()?.va_to_offset(va)?)?;
            Some((Action::ClearType(own.range.start), format!("These bytes are no longer read as {}", title(own))))
        }
        Means::Variable(n) => {
            let own = match page.pseudo.variables[n as usize].storage.clone()? {
                Storage::Stack(at) => p.slots.get(&(function, at)).filter(|s| !s.1.is_empty()).map(|s| Action::SetSlot { function, at, name: s.0.clone(), ty: String::new() }),
                at => p.vars.get(&function).and_then(|all| all.iter().find(|v| v.0 == at && !v.2.is_empty())).map(|v| Action::SetVar { function, at, name: v.1.clone(), ty: String::new() }),
            };
            // What the function takes is said with the function, all of it at once.
            let param = || page.pseudo.marks.iter().any(|m| m.kind == Kind::Parameter && m.means == Means::Variable(n));
            own.map(|a| (a, format!("{} has the type again that hexed finds", page.word(m)))).or_else(|| declared().filter(|_| param()))
        }
        Means::Function(va) if va == function => declared(),
        _ => None,
    }
}

fn untype(app: &mut App, ctx: &Context, page: &Page, m: Option<&Mark>) {
    match app.doc().zip(m).and_then(|(d, m)| own_type(d, page, m)) {
        Some((a, said)) => {
            app.act(ctx, a);
            app.say(ctx, said, false);
        }
        None => app.say(ctx, crate::ui::app::NO_TYPE, true),
    }
}

/// `char *` and `text` as `char *text`.
fn declaration(ty: &str, name: &str) -> String {
    if ty.ends_with('*') { format!("{ty}{name}") } else { format!("{ty} {name}") }
}

/// Why a variable cannot be told anything.
fn fixed(page: &Page, n: u32) -> Option<&'static str> {
    page.pseudo.variables[n as usize].storage.is_none().then_some("This one is kept in several places, so there is nothing a name could stay with")
}

fn begin(s: &mut Shown, at: (u32, std::ops::Range<u32>), what: Over, text: String) {
    s.eye.put((at.0, at.1.start), false);
    s.eye.again();
    s.eye.spot = Some(at);
    s.edit = Some(Edit { what, text, open: false });
}

/// What was typed, as what it changes, or what is wrong with it.
pub fn typed(doc: &Doc, page: &Page, e: &Edit) -> Result<Action, String> {
    let types = &doc.know.types;
    let known = |ty: &str| if ty.is_empty() { Ok(()) } else { crate::re::types::parse::expr(ty, types).map(|_| ()) };
    let (n, name, ty) = match e.what {
        Over::Head => {
            let text = e.text.trim();
            if !text.is_empty() {
                call::parse(text, types, doc.arch().0.ptr_size() as u32 * 8)?;
            }
            return Ok(Action::SetProto(page.function, text.into()));
        }
        Over::Name(n) => {
            let (name, ty) = debug::declared(&e.text)?;
            known(&ty)?;
            (n, name, ty)
        }
        Over::Type(n) => {
            let (mut name, mut ty) = debug::declared(&e.text)?;
            // A type alone, such as `int`, keeps the name.
            if ty.is_empty() && known(&name).is_ok() {
                (ty, name) = (name, page.pseudo.variables[n as usize].name.clone());
            }
            known(&ty)?;
            (n, name, ty)
        }
    };
    let (function, v) = (page.function, &page.pseudo.variables[n as usize]);
    if !name.is_empty() && page.pseudo.variables.iter().enumerate().any(|(i, v)| i != n as usize && v.name == name) {
        return Err(format!("{name} is already the name of another variable here"));
    }
    let param = page.pseudo.marks.iter().any(|m| m.kind == Kind::Parameter && m.means == Means::Variable(n));
    // Whoever calls the function is to see it too, so it is told of the function. But a name says nothing
    // of what the function takes, so with it alone that stays a guess if it is one.
    if param && (!ty.is_empty() || described(doc, function)) {
        return match head_with(page, Some((n, &name, &ty))) {
            Some(text) => {
                call::parse(&text, types, doc.arch().0.ptr_size() as u32 * 8)?;
                Ok(Action::SetProto(function, text))
            }
            None => Err("Its place among the parameters is not clear".into()),
        };
    }
    // The type that the user has given before stays if only the name is another.
    let before = |ty: String, old: Option<&String>| if ty.is_empty() && !name.is_empty() { old.cloned().unwrap_or_default() } else { ty };
    match v.storage.clone().ok_or("It is kept in several places")? {
        Storage::Stack(at) => Ok(Action::SetSlot { function, at, ty: before(ty, doc.know.slots.get(&(function, at)).map(|s| &s.1)), name: name.clone() }),
        at => {
            let old = doc.know.vars.get(&function).and_then(|all| all.iter().find(|v| v.0 == at)).map(|v| &v.2);
            Ok(Action::SetVar { function, ty: before(ty, old), at, name: name.clone() })
        }
    }
}

/// Whether somebody who should know says what a function takes.
fn described(doc: &Doc, function: u64) -> bool {
    let bits = doc.arch().0.ptr_size() as u32 * 8;
    let known = doc.know.sigs.get(&function).is_some_and(|s| s.origin >= Origin::Known);
    known || doc.image.as_ref().and_then(|i| know::symbol_at(i, function)).is_some_and(|s| know::described(s, &doc.know.types, bits).or_else(|| call::windows(&s.name, bits)).is_some())
}

/// The function as it is declared, with another name or type for one of its parameters.
fn head_with(page: &Page, other: Option<(u32, &str, &str)>) -> Option<String> {
    let (_, lines) = page.head()?;
    let marks: Vec<&Mark> = page.pseudo.marks.iter().filter(|m| lines.contains(&m.range.start)).collect();
    let text = &page.pseudo.text;
    let mut parts = vec![];
    if let Some((n, name, ty)) = other {
        let at = marks.iter().position(|m| m.means == Means::Variable(n))?;
        let begins = marks[..at].iter().rposition(|m| matches!(page.word(m), "(" | ","))?;
        let own = text[marks[begins].range.end as usize..marks[at].range.start as usize].trim();
        let (name, ty) = (if name.is_empty() { page.word(marks[at]) } else { name }, if ty.is_empty() { own } else { ty });
        parts.push((marks[begins].range.end..marks[at].range.end, format!(" {}", declaration(ty, name))));
    }
    // With a type that has a fraction it would be in another register than it is.
    for (i, m) in marks.iter().enumerate().filter(|(_, m)| m.kind == Kind::Type) {
        let register = match marks.get(i + 1).map(|m| &m.means) {
            Some(Means::Variable(n)) => match &page.pseudo.variables[*n as usize].storage {
                Some(Storage::Register(r, _)) => Some(r),
                _ => None,
            },
            _ if marks[i + 1..].iter().take_while(|m| page.word(m) != "(").any(|m| page.word(m) == "*") => None,
            _ => page.pseudo.returns.as_ref(),
        };
        let ty = match (page.word(m), register.is_some_and(|r| is_general(r))) {
            ("float", true) => "uint",
            ("double", true) => "ulonglong",
            // What the coprocessor returns.
            ("float10", _) => "double",
            _ => continue,
        };
        if parts.iter().all(|p| !p.0.contains(&m.range.start)) {
            parts.push((m.range.clone(), ty.into()));
        }
    }
    parts.sort_by_key(|p| p.0.start);
    let (mut out, mut done) = (String::new(), lines.start);
    for (range, new) in parts {
        out += &text[done as usize..range.start as usize];
        out += &new;
        done = range.end;
    }
    out += &text[done as usize..lines.end as usize];
    Some(out.split_whitespace().collect::<Vec<_>>().join(" "))
}

// ---------------------------------------------------------------- Finding

fn look_for(s: &mut Shown, word: &str) {
    s.find = Some(Find { text: word.into(), focus: false });
}

/// The whole text for another program, which says where it comes from.
pub fn copied(page: &Page) -> String {
    format!("// Written by hexed from the code at {:X}, not by its author.\n{}\n", page.function, page.pseudo.text.trim())
}

/// The keys that are not those of every text.
pub fn keyboard(ui: &mut Ui, s: &mut Shown, actions: &mut Vec<Action>) {
    pane::letters(ui, actions);
    for e in ui.input(|i| i.events.clone()) {
        match e {
            Event::Key { key: Key::Space, pressed: true, repeat: false, modifiers: Modifiers::SHIFT, .. } => actions.push(Action::Run(Cmd::Graph)),
            Event::Key { key: Key::Escape, pressed: true, .. } => s.find = None,
            _ => {}
        }
    }
}
