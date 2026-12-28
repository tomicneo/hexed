//! What the user left in a file: bookmarks, notes, names, breakpoints, and every byte that differs from the original.
use super::{common::*, symbols};
use crate::{
    core::buffer::Patch,
    dbg::{Breakpoint, Place, Then},
    re::sym::Source,
    ui::{
        anim,
        commands::{Cmd, keys_for},
        debug::{self, Space, lists},
        doc::{Action, Doc, Wait},
        look::Look,
        panes::{self, View},
        session,
        settings::Settings,
        source,
        theme::{self, *},
        themes::Mark,
        widgets::*,
    },
};
use eframe::egui::{self, Key, Margin, Rect, Role, Sense, TextEdit, Ui, WidgetInfo, pos2, vec2};
use rayon::prelude::*;
use std::sync::Arc;

const PATCH_LIMIT: usize = 50_000;

pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    let key = panes::id(("patches", doc.id));
    let cached = ui.data(|d| d.get_temp::<(u64, Arc<Vec<Patch>>)>(key)).filter(|c| c.0 == doc.buffer.generation);
    let patches = match cached {
        Some(c) => c.1,
        None => {
            let p = Arc::new(doc.buffer.view().patches(PATCH_LIMIT));
            ui.data_mut(|d| d.insert_temp(key, (doc.buffer.generation, p.clone())));
            p
        }
    };
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        bookmarks(ui, doc, actions);
        notes(ui, doc, actions);
        names(ui, doc, look, actions);
        breakpoints(ui, doc, look, actions);
        patch_list(ui, doc, &patches, actions);
        ui.add_space(16.0);
    });
}

/// The heading of a part, and how much is in it.
fn part(ui: &mut Ui, title: &str, count: usize, tools: impl FnOnce(&mut Ui)) {
    heading(ui, title, |ui| {
        let line = ui.max_rect();
        if count > 0 {
            let x = line.left() + galley(ui, title, medium(11.5), FAINT(), line.width()).size().x + 8.0;
            text_at(ui, pos2(x, line.center().y), &commas(count as u64), theme::ui(11.0), FAINT(), 80.0);
        }
        tools(ui);
    });
}

/// Where something is, as the rows of the document say it.
fn place(doc: &Doc, at: u64) -> String {
    format!("{:X}", doc.live.as_ref().and_then(|l| l.layout.address(at)).unwrap_or(at))
}

/// Icons at the right of a row, shown while the pointer is over it.
fn row_tools(ui: &mut Ui, rect: egui::Rect, tools: impl FnOnce(&mut Ui)) -> f32 {
    if !ui.rect_contains_pointer(rect) {
        return rect.right() - PAD;
    }
    let mut c = ui.new_child(egui::UiBuilder::new().id_salt("tools").max_rect(rect.shrink2(vec2(4.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    c.spacing_mut().item_spacing.x = 0.0;
    tools(&mut c);
    c.min_rect().left() - 4.0
}

fn bookmarks(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    part(ui, "Bookmarks", doc.bookmarks.len(), |ui| {
        // The same command takes one away that is there already.
        let at = doc.focus().start;
        if !doc.bookmarks.iter().any(|b| b.start == at) && link(ui, "Add", false).clicked() {
            actions.push(Action::Run(Cmd::Bookmark));
        }
    });
    if doc.bookmarks.is_empty() {
        note(ui, &format!("Select bytes and press {} to keep your place here.", keys_for(Cmd::Bookmark)), FAINT());
        return;
    }
    // Notes and names go to the file that the memory came from, these do not.
    if doc.live.is_some() {
        note(ui, "Those in a file that is open stay in it. The others are gone when the program ends.", FAINT());
    }
    let places: Vec<String> = doc.bookmarks.iter().map(|b| place(doc, b.start)).collect();
    let edit_key = panes::id(("bookmark-edit", doc.id));
    let mut editing: Option<(usize, String)> = ui.data(|d| d.get_temp(edit_key)).filter(|e: &(usize, String)| e.0 < doc.bookmarks.len());
    let mut delete = None;
    let cursor = doc.view.cursor;
    let view = &mut doc.view;
    let marks = &mut doc.bookmarks;
    inline_rows(ui, "bookmarks", 28.0, marks.len(), |ui, i| {
        let b = &mut marks[i];
        let r = b.start..b.end;
        if let Some((_, text)) = editing.as_mut().filter(|e| e.0 == i) {
            let id = panes::id("bookmark-name");
            let rect = ui.max_rect();
            accent_outline(ui.painter(), rect.shrink(1.0), 6.0, 1.0, BG());
            let inner = rect.shrink2(vec2(PAD + 14.0, 5.0));
            let resp = ui.put(inner, TextEdit::singleline(text).id(id).font(theme::ui(12.5)).text_color(TEXT()).frame(egui::Frame::NONE).margin(Margin::ZERO).desired_width(inner.width()));
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                editing = None;
            } else if resp.lost_focus() {
                if !text.trim().is_empty() {
                    b.name = text.trim().into();
                }
                editing = None;
            } else if !resp.has_focus() {
                resp.request_focus();
            }
            return;
        }
        let (rect, resp) = named_row(ui, 28.0, r.contains(&cursor), &b.name);
        let y = rect.center().y;
        world().mark(ui.painter(), pos2(rect.left() + PAD + 3.0, y), Mark::Bookmark);
        let edge = row_tools(ui, rect, |ui| {
            if icon_button(ui, ph::TRASH, "Delete bookmark", 24.0).clicked() {
                delete = Some(i);
            }
            if icon_button(ui, ph::PENCIL_SIMPLE, "Rename bookmark", 24.0).clicked() {
                editing = Some((i, b.name.clone()));
            }
        });
        let edge = text_right(ui, pos2(edge, y), &places[i], mono(11.0), FAINT());
        text_at(ui, pos2(rect.left() + PAD + 14.0, y), &b.name, theme::ui(12.5), TEXT(), edge - rect.left() - 32.0);
        span(&resp, r.clone(), view);
        if resp.double_clicked() {
            editing = Some((i, b.name.clone()));
        } else if goes(&resp) {
            actions.push(if r.end - r.start > 1 { Action::Select(r) } else { Action::Goto(r.start) });
        }
    });
    if let Some(i) = delete {
        doc.bookmarks.remove(i);
        editing = None;
    }
    ui.data_mut(|d| match editing {
        Some(e) => {
            d.insert_temp(edit_key, e);
        }
        None => d.remove::<(usize, String)>(edit_key),
    });
}

/// What was written at places, by the first line. In memory those on code that only exists while it runs are among them.
fn notes(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    let all: Vec<(u64, &str, String)> = doc.project.notes.iter().map(|(at, t)| (*at, t.trim().lines().next().unwrap_or_default(), place(doc, *at))).collect();
    part(ui, "Notes", all.len(), |_| {});
    if all.is_empty() {
        note(ui, &format!("Press {} to write a note.", keys_for(Cmd::AddNote)), FAINT());
        return;
    }
    let cursor = doc.view.cursor;
    let view = &mut doc.view;
    inline_rows(ui, "notes", 28.0, all.len(), |ui, i| {
        let (at, text, place) = &all[i];
        let (rect, resp) = named_row(ui, 28.0, cursor == *at, &format!("Note: {text}"));
        let y = rect.center().y;
        let mut edit = resp.double_clicked();
        let edge = row_tools(ui, rect, |ui| {
            if icon_button(ui, ph::TRASH, "Delete note", 24.0).clicked() {
                actions.push(Action::Note(*at, String::new()));
            }
            edit |= icon_button(ui, ph::PENCIL_SIMPLE, "Edit note", 24.0).clicked();
        });
        let edge = text_right(ui, pos2(edge, y), place, mono(11.0), FAINT());
        text_at(ui, pos2(rect.left() + PAD, y), text, theme::ui(12.5), TEXT(), edge - rect.left() - PAD - 10.0);
        span(&resp, *at..*at + 1, view);
        if edit || goes(&resp) {
            actions.push(Action::Goto(*at));
        }
        if edit {
            actions.push(Action::Run(Cmd::AddNote));
        }
    });
}

/// The names the user gave to functions and data. Those that come from elsewhere are in Symbols.
fn names(ui: &mut Ui, doc: &mut Doc, look: &Look, actions: &mut Vec<Action>) {
    let Some(img) = doc.image.clone() else { return };
    // There can be hundreds of thousands to look through, so that is done once for all that is known.
    let (key, of) = (panes::id(("names", doc.id)), (doc.revision, Arc::as_ptr(&img) as usize));
    let kept = ui.data(|d| d.get_temp::<((u64, usize), Arc<Vec<u32>>)>(key)).filter(|k| k.0 == of);
    let yours = kept.map_or_else(|| Arc::new((0..img.symbols.len() as u32).into_par_iter().filter(|&i| img.symbols[i as usize].source == Source::User).collect::<Vec<_>>()), |k| k.1);
    ui.data_mut(|d| d.insert_temp(key, (of, yours.clone())));
    part(ui, "Names", yours.len(), |_| {});
    if yours.is_empty() {
        note(ui, &format!("Press {} to name what is at the cursor.", keys_for(Cmd::Rename)), FAINT());
        return;
    }
    let here = img.offset_to_va(doc.view.cursor);
    inline_rows(ui, "names", symbols::ROW, yours.len(), |ui, i| {
        let y = &img.symbols[yours[i] as usize];
        symbols::symbol(ui, doc, look, &img, y, (here == Some(y.va), false), actions);
    });
}

/// Those that wait for a program. One that is debugged has its own, and a pane where they are changed.
fn breakpoints(ui: &mut Ui, doc: &Doc, look: &Look, actions: &mut Vec<Action>) {
    if let Some(v) = look.now.filter(|v| v.debugged()) {
        let n = v.breakpoints.iter().filter(|b| !b.spec.quiet).count();
        part(ui, "Breakpoints", 0, |ui| {
            if link(ui, &if n == 0 { "In Breakpoints".into() } else { format!("{n} in Breakpoints") }, false).on_hover_text("Those of the program that is debugged").clicked() {
                actions.push(Action::Reveal(View::Breakpoints));
            }
        });
        return;
    }
    // Nothing can stop in a file that is no program.
    if doc.image.is_none() {
        return;
    }
    part(ui, "Breakpoints", doc.waiting.len(), |_| {});
    if doc.waiting.is_empty() {
        note(ui, &format!("Press {} to stop there.", keys_for(Cmd::ToggleBreakpoint)), FAINT());
        return;
    }
    let looks = look.looks_here(Some(doc));
    if looks {
        note(ui, "Nothing stops a program that is only looked at.", FAINT());
    }
    let space = Space::of(doc, doc.live.as_ref().map(|_| doc.id));
    let view = look.now.filter(|v| v.alive()).map(|v| &**v);
    inline_rows(ui, "waiting", 38.0, doc.waiting.len(), |ui, i| {
        let b = &doc.waiting[i];
        let va = space.and_then(|s| debug::address(s, &b.place, view)).or_else(|| session::slot(doc.image.as_ref()?, &b.place));
        waiting(ui, doc, b, va, looks, actions);
    });
}

fn waiting(ui: &mut Ui, doc: &Doc, b: &Breakpoint, va: Option<u64>, looks: bool, actions: &mut Vec<Action>) {
    let label = match &b.place {
        _ if let Some(l) = &b.line => source::short(&l.path, l.line),
        Place::Export(m, name) => format!("{m}!{name}"),
        Place::Path(text) => text.clone(),
        Place::Anywhere => lists::kind(b.trigger),
        place => match (va, place) {
            (Some(va), _) => doc.image.as_ref().and_then(|i| i.locate(va)).unwrap_or_else(|| format!("{va:X}")),
            (None, Place::Module(m, rva)) => format!("{m}+{rva:X}"),
            (None, Place::Address(a)) => format!("{a:X}"),
            _ => String::new(),
        },
    };
    let here = va.is_some_and(|va| doc.va(doc.view.cursor) == Some(va));
    let (rect, resp) = named_row(ui, 38.0, here, &format!("Breakpoint {label}"));
    let (y1, y2) = (rect.top() + 11.0, rect.top() + 27.0);
    let mut act = |what| actions.push(Action::Waiting(b.clone(), what));

    let dot = Rect::from_center_size(pos2(rect.left() + PAD + 6.0, y1), vec2(20.0, 20.0));
    let ring = ui.interact(dot, ui.scope_id().with("on"), Sense::click());
    let lit = anim::toggle(ui.ctx(), ring.id.with("lit"), b.enabled, 0.14);
    world().mark(ui.painter(), dot.center(), Mark::Switch { lit, hovered: ring.hovered(), broken: false });
    focus_ring(ui, dot, 5.0, &ring);
    ring.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, b.enabled, format!("Enable {label}")));
    if ring.on_hover_text(if b.enabled { "Turn off" } else { "Turn on" }).clicked() {
        act(Wait::Turn);
    }
    let edge = row_tools(ui, rect, |ui| {
        if icon_button(ui, ph::TRASH, "Delete breakpoint", 24.0).clicked() {
            act(Wait::Remove);
        }
        // Whether it holds could only be asked of the debugger.
        if !looks && icon_button(ui, ph::FUNNEL_SIMPLE, "Condition…", 24.0).clicked() {
            act(Wait::Condition);
        }
    });
    let left = rect.left() + PAD + 22.0;
    // Of a long name the end is cut off, which is what tells two places in one function apart.
    let at = va.and_then(|va| if doc.live.is_some() { Some(va) } else { doc.image.as_ref()?.va_to_offset(va) }).map(|at| format!("{at:X}")).filter(|at| *at != label);
    let first = at.map_or(edge, |at| text_right(ui, pos2(edge, y1), &at, mono(11.0), FAINT()) - 10.0);
    text_at(ui, pos2(left, y1), &label, mono(11.5), if b.enabled { TEXT() } else { FAINT() }, first - left);

    let kind = if b.place == Place::Anywhere { String::new() } else { lists::kind(b.trigger) };
    let then = match b.then {
        Then::Stop => "",
        Then::Log => "Logs",
        Then::Pass => "Passed to the program",
    };
    let small = theme::ui(11.5);
    let mut x = left;
    for word in [if b.lost { "Its line has changed" } else { &kind }, if b.once { "Once" } else { "" }, then] {
        if !word.is_empty() {
            x = text_at(ui, pos2(x, y2), word, small.clone(), DIM(), edge - x) + 10.0;
        }
    }
    for (before, text) in [("", b.log.as_str()), ("with", &b.filter), ("if", &source::say::shown(&b.condition).0)] {
        if text.is_empty() || edge - x < 24.0 {
            continue;
        }
        if !before.is_empty() {
            x = text_at(ui, pos2(x, y2), before, small.clone(), FAINT(), edge - x) + 5.0;
        }
        x = text_at(ui, pos2(x, y2), text, mono(11.0), DIM(), edge - x) + 10.0;
    }
    if x == left {
        text_at(ui, pos2(x, y2), "Stops every time", small, FAINT(), edge - x);
    }
    if resp.clicked() && let Some(va) = va {
        // In a file it is a place in that file, also while a program is there that has it elsewhere.
        actions.push(match doc.image.as_ref().filter(|_| doc.live.is_none()).map(|i| i.va_to_offset(va)) {
            None => Action::GotoAddress(va),
            Some(Some(at)) => Action::Goto(at),
            Some(None) => Action::Error("The file has no bytes for this place. It is only there while the program runs".into()),
        });
    }
}

fn patch_list(ui: &mut Ui, doc: &mut Doc, patches: &[Patch], actions: &mut Vec<Action>) {
    part(ui, "Patches", patches.len(), |ui| {
        if !patches.is_empty() && link(ui, "Copy list", false).clicked() {
            actions.push(Action::Run(Cmd::ExportPatches));
        }
    });
    if patches.is_empty() {
        note(ui, "Bytes you change are listed here, beside what they were.", FAINT());
        return;
    }
    let bytes: u64 = patches.iter().map(|p| p.new.len() as u64).sum();
    let more = if patches.len() == PATCH_LIMIT { "First " } else { "" };
    note(ui, &format!("{more}{} in {}", plural(bytes, "byte", "bytes"), plural(patches.len() as u64, "place", "places")), DIM());
    let resized = patches.iter().any(|p| p.old.len() != p.new.len());
    if resized {
        note(ui, "The file changed length, so original bytes no longer line up. Use undo to go back.", FAINT());
    }
    ui.add_space(4.0);
    let view = &mut doc.view;
    inline_rows(ui, "patches", 40.0, patches.len(), |ui, i| {
        let p = &patches[i];
        let r = p.offset..p.offset + p.new.len() as u64;
        let (rect, resp) = named_row(ui, 40.0, r.contains(&view.cursor), &format!("Patch at {:X}", p.offset));
        let (l, a, b) = (rect.left() + PAD, rect.top() + 13.0, rect.top() + 28.0);
        let edge = row_tools(ui, rect, |ui| {
            if p.old.len() == p.new.len() && icon_button(ui, ph::CLOCK_COUNTER_CLOCKWISE, "Revert patch", 26.0).clicked() {
                actions.push(Action::Write(p.offset, p.old.clone(), "Patch reverted"));
            }
        });
        let x = text_at(ui, pos2(l, a), &format!("{:X}", p.offset), mono(11.0), DIM(), 100.0) + 10.0;
        text_at(ui, pos2(x, a), &plural(p.new.len() as u64, "byte", "bytes"), theme::ui(11.0), FAINT(), edge - x);
        // Old and new share the line equally, so a long patch shows the start of both.
        let half = (edge - l - 20.0) / 2.0;
        let mut x = l;
        if !p.old.is_empty() {
            x = text_at(ui, pos2(x, b), &hex_fit(ui, &p.old, half), mono(12.0), FAINT(), half) + 6.0;
            ui.painter().text(pos2(x, b), egui::Align2::LEFT_CENTER, ph::ARROW_RIGHT, icon(10.0), FAINT());
            x += 15.0;
        }
        text_at(ui, pos2(x, b), &hex_fit(ui, &p.new, edge - x), mono(12.0), EDIT(), edge - x);
        span(&resp, r.clone(), view);
        if goes(&resp) {
            actions.push(if p.new.len() > 1 { Action::Select(r) } else { Action::Goto(p.offset) });
        }
    });
}
